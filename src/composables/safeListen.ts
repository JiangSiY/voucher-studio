/**
 * 服务端事件订阅（SSE）：`GET /api/events`（center-server，`text/event-stream`）。
 *
 * 桌面壳退役后，事件不再由 Tauri 事件总线发，而由服务端广播
 * （`crates/center-server/src/sse.rs`，帧格式 `event: <name>\ndata: <json>\n\n`）。
 * 本模块把服务端事件统一成「事件名 + `{ payload }`」的形状，调用点一行都不用改：
 *
 * - 服务端事件名（`progress` / `backup:done` / `backup:failed`）原样投递；
 * - 旧壳的进度事件名（`ocr:progress` / `enhance:progress`）由 `progress` 按 `phase`
 *   映射：payload 统一是 `{ done, total }`（`percent` → `done`、`total = 100`）。
 *
 * 断线策略（方案 §7.3 / C1-8）：`EventSource` 自带重连但间隔不可控，这里主动
 * `close()` 后按 **1s → 2s → 5s** 退避重连；连续 3 次仍连不上就**停止重连**
 * （`degraded`），回退到「发起方 HTTP 响应收尾」这一既有路径——该路径不会
 * 再发任何新请求，所以不存在「轮询 + SSE 双触发同一任务」。
 *
 * 心跳：服务端每 15s 发一条 `: keep-alive` 注释行（`sse.rs` `HEARTBEAT_SECS = 15`）；
 * `EventSource` 忽略注释行，收到即说明链路还活着，无需前端计时。
 */

/** 注销函数：与 Tauri `listen` 的返回值同形，调用点用 `unlisten?.()` 清理 */
export type UnlistenFn = () => void;

interface Subscription {
  event: string;
  handler: (e: { payload: unknown }) => void;
}

const EVENTS_URL = "/api/events";
/** 重连退避（毫秒）：用尽即放弃重连（degraded） */
const BACKOFF_MS = [1000, 2000, 5000] as const;

const subscriptions = new Set<Subscription>();
let source: EventSource | null = null;
let connectTimer: ReturnType<typeof setTimeout> | null = null;
/** 当前连接上已挂的监听（事件名 → 处理函数），断开时逐个摘掉 */
const attached = new Map<string, (ev: globalThis.Event) => void>();
/** 连续失败次数（连接成功即清零） */
let failures = 0;
/** 连续失败用尽退避后置真：不再重连，等订阅者全部注销后复位 */
let degraded = false;

/** 旧壳事件名 → 服务端 SSE 事件名（只有进度类需要映射） */
function serverEventFor(event: string): string {
  if (event === "ocr:progress" || event === "enhance:progress" || event === "progress") {
    return "progress";
  }
  return event;
}

/** 解析 `data:` 行：服务端发的是 JSON，万一是纯文本也照原样给出去 */
function payloadOf(ev: MessageEvent): unknown {
  try {
    return JSON.parse(ev.data);
  } catch {
    return ev.data;
  }
}

function dispatch(name: string, payload: unknown): void {
  for (const sub of subscriptions) {
    if (sub.event !== name) continue;
    try {
      sub.handler({ payload });
    } catch (e) {
      // 单个处理函数抛错不能打断其它订阅者（原 safeListen 的「注册失败只告警」同旨）
      console.warn(`事件处理失败（${name}）`, e);
    }
  }
}

/** `progress`：先原样投递，再按 phase 映射成旧事件名（payload 统一 {done,total}） */
function onProgress(ev: MessageEvent): void {
  const data = payloadOf(ev) as { phase?: string; percent?: number; message?: string } | null;
  dispatch("progress", data);
  const percent = Math.max(0, Math.min(100, Math.round(data?.percent ?? 0)));
  if (data?.phase === "ocr") dispatch("ocr:progress", { done: percent, total: 100 });
  if (data?.phase === "enhance") dispatch("enhance:progress", { done: percent, total: 100 });
}

function attach(es: EventSource, name: string): void {
  if (attached.has(name)) return;
  const handler = (ev: globalThis.Event) => {
    if (name === "progress") onProgress(ev as MessageEvent);
    else dispatch(name, payloadOf(ev as MessageEvent));
  };
  attached.set(name, handler);
  es.addEventListener(name, handler);
}

function teardown(es: EventSource | null): void {
  if (connectTimer !== null) {
    clearTimeout(connectTimer);
    connectTimer = null;
  }
  if (!es) return;
  es.onopen = null;
  es.onerror = null;
  for (const [name, handler] of attached) es.removeEventListener(name, handler);
  attached.clear();
  es.close();
  if (source === es) source = null;
}

function scheduleReconnect(es: EventSource): void {
  teardown(es);
  // 页面已经没人订阅了（切页/卸载）：不必重连，等下次注册从头来
  if (subscriptions.size === 0) return;
  if (failures >= BACKOFF_MS.length) {
    degraded = true;
    console.warn(
      `实时进度事件连续 ${failures} 次未连上，已停止重连：长任务仍按请求返回收尾，不会重复触发`,
    );
    return;
  }
  const delay = BACKOFF_MS[failures];
  failures += 1;
  connectTimer = setTimeout(connect, delay);
}

function connect(): void {
  connectTimer = null;
  if (source || degraded) return;
  if (typeof window === "undefined" || typeof EventSource === "undefined") {
    degraded = true;
    console.warn("当前环境没有 EventSource：进度事件不可用（长任务结果仍由请求返回收尾）");
    return;
  }
  const es = new EventSource(EVENTS_URL);
  source = es;
  attached.clear();
  es.onopen = () => {
    failures = 0;
  };
  es.onerror = () => scheduleReconnect(es);
  // 只挂当前有人订阅的事件名；后续新订阅会补挂在同一连接上
  for (const sub of subscriptions) attach(es, serverEventFor(sub.event));
}

/**
 * 安全的事件订阅：注册失败只告警，不打断后续注册（2026-09-23 审计 B15）。
 *
 * 返回值可能是 `null`——调用方清理时用 `unlisten?.()` 即可。
 */
export async function safeListen<T>(
  event: string,
  handler: (e: { payload: T }) => void,
): Promise<UnlistenFn | null> {
  const sub: Subscription = { event, handler: handler as (e: { payload: unknown }) => void };
  subscriptions.add(sub);
  // 有新的订阅者进来 = 用户又在等进度了：把"退避用尽"的状态放开，再给一次机会
  // （典型场景：断网时打开页面 → degraded，恢复网络后切到 OCR 页重新订阅）
  if (degraded) {
    degraded = false;
    failures = 0;
  }
  if (source) {
    attach(source, serverEventFor(event));
  } else {
    connect();
  }
  return () => {
    subscriptions.delete(sub);
    if (subscriptions.size > 0) return;
    // 最后一个订阅者走了：断开并复位退避状态（下次注册重新按 1s/2s/5s 起步）
    teardown(source);
    failures = 0;
    degraded = false;
  };
}

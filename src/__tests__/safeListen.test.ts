// @vitest-environment jsdom
/**
 * SSE 客户端契约（方案 §7.3 / C1-8）：`safeListen` 连 `GET /api/events`，
 * 把服务端 `progress{phase,percent}` 映射成旧壳的 `ocr:progress` / `enhance:progress`
 * `{done,total}`，断线按 1s/2s/5s 退避，连续失败后停止重连且**不重发任务**。
 *
 * 用假 `EventSource` 替身（jsdom 不实现 EventSource）+ 假定时器，只看前端行为。
 */
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { safeListen, type UnlistenFn } from "../composables/safeListen";

type Listener = (ev: { data: string }) => void;

class FakeEventSource {
  static instances: FakeEventSource[] = [];
  readonly url: string;
  closed = false;
  onopen: (() => void) | null = null;
  onerror: (() => void) | null = null;
  private readonly listeners = new Map<string, Set<Listener>>();

  constructor(url: string) {
    this.url = url;
    FakeEventSource.instances.push(this);
  }

  addEventListener(name: string, h: Listener): void {
    const set = this.listeners.get(name) ?? new Set<Listener>();
    set.add(h);
    this.listeners.set(name, set);
  }

  removeEventListener(name: string, h: Listener): void {
    this.listeners.get(name)?.delete(h);
  }

  close(): void {
    this.closed = true;
  }

  /** 模拟连接建立 */
  open(): void {
    this.onopen?.();
  }

  /** 模拟断线（EventSource 的 error） */
  fail(): void {
    this.onerror?.();
  }

  /** 模拟服务端推一帧 `event: name` + `data: json` */
  emit(name: string, payload: unknown): void {
    for (const h of this.listeners.get(name) ?? []) h({ data: JSON.stringify(payload) });
  }

  static latest(): FakeEventSource {
    const es = FakeEventSource.instances.at(-1);
    if (!es) throw new Error("还没有建立 EventSource");
    return es;
  }
}

const unlistens: UnlistenFn[] = [];

async function listen<T>(event: string, h: (e: { payload: T }) => void): Promise<void> {
  const off = await safeListen(event, h);
  if (off) unlistens.push(off);
}

beforeEach(() => {
  FakeEventSource.instances = [];
  vi.stubGlobal("EventSource", FakeEventSource);
  vi.useFakeTimers();
});

afterEach(() => {
  // 逐个注销：全部注销后 safeListen 会断开连接并复位退避状态
  while (unlistens.length) unlistens.pop()?.();
  vi.useRealTimers();
  vi.unstubAllGlobals();
});

describe("safeListen：SSE 通道", () => {
  it("订阅即连 /api/events，且不额外发请求（无轮询、无重发）", async () => {
    const fetchSpy = vi.fn();
    vi.stubGlobal("fetch", fetchSpy);

    await listen("backup:done", () => {});

    expect(FakeEventSource.instances).toHaveLength(1);
    expect(FakeEventSource.latest().url).toBe("/api/events");
    // 只建流，不发任何业务请求：避免「SSE + 轮询」双触发同一任务
    expect(fetchSpy).not.toHaveBeenCalled();
  });

  it("progress(phase=ocr) 映射成 ocr:progress {done,total}", async () => {
    const got: unknown[] = [];
    await listen("ocr:progress", (e) => got.push(e.payload));
    FakeEventSource.latest().open();

    FakeEventSource.latest().emit("progress", {
      taskId: "run_ocr_pending",
      phase: "ocr",
      percent: 42,
      message: "识别中",
    });
    // 别的相位不串台
    FakeEventSource.latest().emit("progress", {
      taskId: "re_enhance_all",
      phase: "enhance",
      percent: 80,
      message: "",
    });

    expect(got).toEqual([{ done: 42, total: 100 }]);
  });

  it("progress(phase=enhance) 映射成 enhance:progress，percent 取整并夹在 0-100", async () => {
    const got: unknown[] = [];
    await listen("enhance:progress", (e) => got.push(e.payload));
    const es = FakeEventSource.latest();
    es.open();
    es.emit("progress", { taskId: "re_enhance_all", phase: "enhance", percent: 33.6, message: "" });
    es.emit("progress", { taskId: "re_enhance_all", phase: "enhance", percent: 250, message: "" });

    expect(got).toEqual([
      { done: 34, total: 100 },
      { done: 100, total: 100 },
    ]);
  });

  it("服务端原样事件（backup:done / backup:failed）直投 payload", async () => {
    const done: unknown[] = [];
    const failed: unknown[] = [];
    await listen("backup:done", (e) => done.push(e.payload));
    await listen("backup:failed", (e) => failed.push(e.payload));
    // 两条订阅共用同一条连接（不重复建流）
    expect(FakeEventSource.instances).toHaveLength(1);
    const es = FakeEventSource.latest();
    es.open();

    es.emit("backup:done", { fileName: "voucher-20261125.zip", attachmentCount: 3 });
    es.emit("backup:failed", { message: "磁盘已满" });

    expect(done).toEqual([{ fileName: "voucher-20261125.zip", attachmentCount: 3 }]);
    expect(failed).toEqual([{ message: "磁盘已满" }]);
  });

  it("断线按 1s / 2s / 5s 退避重连，用尽后退避停止且不发任何请求", async () => {
    const fetchSpy = vi.fn();
    vi.stubGlobal("fetch", fetchSpy);
    await listen("backup:done", () => {});
    FakeEventSource.latest().open();

    // 第 1 次断线 → 1s 后重连
    FakeEventSource.latest().fail();
    expect(FakeEventSource.instances).toHaveLength(1);
    await vi.advanceTimersByTimeAsync(999);
    expect(FakeEventSource.instances).toHaveLength(1);
    await vi.advanceTimersByTimeAsync(1);
    expect(FakeEventSource.instances).toHaveLength(2);

    // 第 2 次 → 2s
    FakeEventSource.latest().fail();
    await vi.advanceTimersByTimeAsync(1999);
    expect(FakeEventSource.instances).toHaveLength(2);
    await vi.advanceTimersByTimeAsync(1);
    expect(FakeEventSource.instances).toHaveLength(3);

    // 第 3 次 → 5s
    FakeEventSource.latest().fail();
    await vi.advanceTimersByTimeAsync(4999);
    expect(FakeEventSource.instances).toHaveLength(3);
    await vi.advanceTimersByTimeAsync(1);
    expect(FakeEventSource.instances).toHaveLength(4);

    // 第 4 次失败：退避用尽 → 停止重连（回退到「请求返回收尾」，不重发任务）
    FakeEventSource.latest().fail();
    await vi.advanceTimersByTimeAsync(60_000);
    expect(FakeEventSource.instances).toHaveLength(4);
    expect(fetchSpy).not.toHaveBeenCalled();
  });

  it("连接成功后退避计数清零（后续断线重新从 1s 起步）", async () => {
    await listen("backup:done", () => {});
    FakeEventSource.latest().fail();
    await vi.advanceTimersByTimeAsync(1000);
    expect(FakeEventSource.instances).toHaveLength(2);

    FakeEventSource.latest().open(); // 这次连上了
    FakeEventSource.latest().fail();
    await vi.advanceTimersByTimeAsync(999);
    expect(FakeEventSource.instances).toHaveLength(2);
    await vi.advanceTimersByTimeAsync(1);
    expect(FakeEventSource.instances).toHaveLength(3);
  });

  it("退避用尽（degraded）后，新订阅者进来会重新给一次机会", async () => {
    await listen("backup:done", () => {});
    // 连续 4 次失败 → 退避用尽，停止重连
    for (let i = 0; i < 4; i += 1) {
      FakeEventSource.latest().fail();
      await vi.advanceTimersByTimeAsync(5000);
    }
    const before = FakeEventSource.instances.length;
    // 用户切到 OCR 页重新订阅：应当重新连一次，而不是永久静默
    await listen("ocr:progress", () => {});
    expect(FakeEventSource.instances.length).toBe(before + 1);
    expect(FakeEventSource.latest().url).toBe("/api/events");
  });

  it("最后一个订阅者注销即断开并复位，重新订阅从新流起步", async () => {
    await listen("backup:done", () => {});
    const es = FakeEventSource.latest();

    unlistens.pop()?.(); // 注销唯一订阅者
    expect(es.closed).toBe(true);

    // 页面已无人订阅：不应再重连（切页/卸载后不留下幽灵连接）
    await vi.advanceTimersByTimeAsync(10_000);
    expect(FakeEventSource.instances).toHaveLength(1);

    // 重新订阅：从头建立一条新流
    await listen("backup:done", () => {});
    expect(FakeEventSource.instances).toHaveLength(2);
    expect(FakeEventSource.latest().url).toBe("/api/events");
  });
});

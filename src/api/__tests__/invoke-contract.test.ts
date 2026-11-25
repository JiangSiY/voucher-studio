// @vitest-environment node
/**
 * invoke 名一致性快照（体检报告第一批 #7；纯 Web 后改为对服务端 dispatch 表）
 *
 * 目的：消灭最高频回归——`src/api/client.ts` 里 invoke 的后端命令名，
 * 与后端真正实现的命令不同步。桌面壳退役后，命令的真源是
 * `crates/voucher-api/src/lib.rs` 的 `dispatch()`（`POST /api/cmd/{cmd}` 直接进它），
 * 不再是 `src-tauri/src/main.rs` 的 `generate_handler!`。
 *
 * 只读对比，不依赖任何运行时：
 * - client.ts：抽取所有 `invoke<T>("命令名", ...)` 字面量；
 * - lib.rs：抽取 `dispatch()` 里 `"命令名" =>` 的分支；
 * 断言「前端调用的每条命令都能被 dispatch 接住」，反向差集只允许服务端内部命令。
 */
import { describe, expect, it } from "vitest";
import { readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import path from "node:path";

const projectRoot = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "../../..");

function extractClientInvokeNames(): string[] {
  const clientSrc = readFileSync(path.join(projectRoot, "src", "api", "client.ts"), "utf8");
  // 只匹配调用点 `invoke<...>("name", ...)` 或 `invoke("name", ...)`，第一个参数必须是字符串字面量。
  // 有意排除本地声明 `function invoke<T>(cmd: string, ...)`（generic 后跟 cmd，不是引号）。
  const names: string[] = [];
  const re = /invoke(?:<[^>]*>)?\s*\(\s*["']([A-Za-z0-9_]+)["']/g;
  for (const m of clientSrc.matchAll(re)) {
    names.push(m[1]);
  }
  return [...new Set(names)].sort();
}

/**
 * 服务端有、浏览器不调的命令（反向差集白名单）。三类：
 * 1. `capabilities` 由 center-server 自己拼；`wps_p2_scan` / `wps_p2_status` 只给 CLI 与扫描任务用；
 * 2. `archive_rename_preview`：存量迁移干跑，只有 CLI 用，没有界面入口；
 * 3. 扫描增强的 9 条命令：前端入口（设置→扫描矫正、查看器命中埋点）已在批一随
 *    「扫描增强退场」删除，后端命令保留到批二一并下线——这里登记为过渡态。
 */
const SERVER_ONLY = [
  "capabilities",
  "wps_p2_scan",
  "wps_p2_status",
  "archive_rename_preview",
  // 批二下线（前端入口已无）
  "re_enhance_all",
  "enhance_status",
  "clear_enhance_cache",
  "enhance_status_v2",
  "clear_enhance_cache_v2",
  "delete_enhanced_one",
  "recent_enhanced",
  "enhance_hit_trend",
  "record_viewer_hit",
];

function extractServerCommands(): string[] {
  const libSrc = readFileSync(
    path.join(projectRoot, "crates", "voucher-api", "src", "lib.rs"),
    "utf8",
  );
  const start = libSrc.indexOf("pub fn dispatch");
  if (start < 0) {
    throw new Error("lib.rs 中找不到 pub fn dispatch");
  }
  // 只认 dispatch 体内行首的命令分支 `"name" =>`，避免把错误码等字符串当命令
  const names: string[] = [];
  for (const m of libSrc.slice(start).matchAll(/^\s*"([a-z0-9_]+)"\s*=>/gm)) {
    names.push(m[1]);
  }
  return [...new Set(names)].sort();
}

describe("前后端 invoke 契约", () => {
  it("client.ts 的 invoke 名全部能被服务端 dispatch 接住（两侧差集可读）", () => {
    const client = extractClientInvokeNames();
    const server = extractServerCommands();

    const onlyClient = client.filter((n) => !server.includes(n));
    const onlyServer = server.filter((n) => !client.includes(n) && !SERVER_ONLY.includes(n));

    const lines: string[] = [];
    lines.push(`client.ts invoke 数：${client.length}`);
    lines.push(`dispatch 分支数：${server.length}`);
    if (onlyClient.length) {
      lines.push(
        `仅在 client.ts（dispatch 没有该分支，调用会返回 unknown_command）：${onlyClient.join(", ")}`,
      );
    }
    if (onlyServer.length) {
      lines.push(`仅在 dispatch（前端未封装，功能不可达）：${onlyServer.join(", ")}`);
    }
    expect(onlyClient, lines.join("\n")).toEqual([]);
    expect(onlyServer, lines.join("\n")).toEqual([]);
  });
});

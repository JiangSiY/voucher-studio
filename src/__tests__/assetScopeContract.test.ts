// @vitest-environment node
/**
 * 附件路径与资源服务守卫（**纯 Web 形态**，2026-11-25 桌面壳退役后改写）。
 *
 * 历史（2026-09-17 → 2026-09-23）：桌面壳时代靠 Tauri `assetProtocol.scope` 放行
 * `$DATA/<app>/attachments/**`。scope 写成 Windows 形态（多了 `data` 一层）时，
 * macOS 上匹配不到任何附件 → 所有 `convertFileSrc` 请求被拒 → 缩略图/预览**全站空白**。
 * 那份平台配置随桌面壳（`src-tauri/`）退役，本测试不再读 `tauri.conf.json`。
 *
 * 纯 Web 后放行边界改由服务端把守，因此断言改为三件仍成立的事：
 * 1. `/api/asset`、`/api/download` 只允许读**数据目录内**的文件（`resolve_in_data_dir`）；
 * 2. 附件根仍是 macOS 形态 `$DATA/<app>/attachments`，**不得**多出 `data` 一层；
 * 3. 前端一律消费后端下发的绝对路径，不得自行拼附件目录或分隔符。
 */
import { existsSync, readdirSync } from "node:fs";
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";
import { repoFile } from "./helpers/designGuard";

const pathsSrc = repoFile("crates/voucher-core/src/utils/paths.rs");
const filesSrc = repoFile("crates/center-server/src/files.rs");
const httpSrc = repoFile("crates/center-server/src/http.rs");

/** 从 paths.rs 提取 ProjectDirs::from 的应用名（附件目录的根段） */
function projectDirName(): string {
  const m = pathsSrc.match(/ProjectDirs::from\(\s*"[^"]*"\s*,\s*"[^"]*"\s*,\s*"([^"]+)"\s*\)/);
  if (!m) throw new Error("paths.rs 里找不到 ProjectDirs::from(...)");
  return m[1];
}

const app = projectDirName();

describe("资源服务边界 ↔ 附件目录形态（纯 Web）", () => {
  it("服务端只放行数据目录内的路径（resolve_in_data_dir 是唯一入口）", () => {
    // 守的具体实现：越界判定函数必须存在，且 /api/asset 走它
    expect(filesSrc).toContain("pub fn resolve_in_data_dir");
    expect(filesSrc).toMatch(/fn resolve_in_data_dir\([\s\S]*?starts_with/);
    // M5：数据目录内还要再收一层白名单，config/db 不得被资源接口读走
    expect(filesSrc).toContain("pub enum DataScope");
    expect(filesSrc).toMatch(/DataScope::Asset[\s\S]*attachments[\s\S]*exports/);
    expect(filesSrc).toMatch(/DataScope::Download[\s\S]*backups[\s\S]*temp/);
    // 两条路径型接口在路由表里都必须存在（否则「走守卫」这件事无从谈起）
    expect(httpSrc).toContain('"/api/asset"');
    expect(httpSrc).toContain('"/api/download"');
  });

  it("附件根 = $DATA/<app>/attachments（不得回退为多一层 data）", () => {
    expect(app).toBe("VoucherStudio");
    // paths.rs 只有这一处拼附件根，形态即 macOS/Linux 的 <app>/attachments
    expect(pathsSrc).toMatch(/attachments:\s*base\.join\("attachments"\)/);
    expect(pathsSrc).not.toMatch(/attachments:\s*base\.join\("data"\)/);
    expect(pathsSrc).not.toMatch(/attachments:\s*base\.join\("data"\)\.join\("attachments"\)/);
  });

  it("前端一律消费后端下发的绝对路径（不得自行拼分隔符）", () => {
    const sources = [
      "src/components/voucher/AttachmentPanel.vue",
      "src/pages/DataPage.vue",
      "src/pages/PrintCenterPage.vue",
      "src/composables/useAttachmentFallback.ts",
    ];
    for (const rel of sources) {
      const s = repoFile(rel);
      // 已废弃的「前端拼附件目录」写法不得回归
      expect(s, rel).not.toContain("attachmentsDir");
      // 历史上的 / → \ 替换（macOS 上拼出不存在路径的元凶）
      expect(s, rel).not.toMatch(/replace\(\/\\?\//);
      expect(s, rel).toContain("Abs");
    }
  });

  it("Windows 平台遗留不得回归（v0.17.0 起只支持 macOS）", () => {
    const repoRoot = fileURLToPath(new URL("../../", import.meta.url));
    // 平台覆盖配置随桌面壳退役；这里断言的是「即使壳还在，也不许有 Windows 形态」
    expect(existsSync(`${repoRoot}src-tauri/tauri.windows.conf.json`)).toBe(false);
    expect(existsSync(`${repoRoot}src-tauri/tauri.macos.conf.json`)).toBe(false);
    // Windows 开发环境脚本（曾被 AGENTS.md 引用过，删了必须同步改文档）
    expect(existsSync(`${repoRoot}activate-dev.ps1`)).toBe(false);
    // 常见落点不得再出现 .ps1（不做全仓递归——那会白扫 node_modules/target）
    const dirs = [
      repoRoot,
      `${repoRoot}spikes`,
      `${repoRoot}spikes/ocr-poc`,
      `${repoRoot}spikes/print-poc`,
    ];
    const ps1 = dirs
      .filter((d) => existsSync(d))
      .flatMap((d) =>
        readdirSync(d)
          .map((f) => String(f))
          .filter((f) => f.endsWith(".ps1"))
          .map((f) => `${d}${f}`),
      );
    expect(ps1, `不应存在 Windows 脚本：${ps1.join(", ")}`).toEqual([]);
  });
});

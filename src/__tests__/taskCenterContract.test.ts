// @vitest-environment node
/**
 * 任务中心契约（用户 2026-10-16：「再然后做任务中心」；规范 §1.5 要求「任务中心（全局浮层，可最小化）」）。
 *
 * 锁三件容易悄悄退化的东西：
 *   1. 浮层挂在 `App.vue`（任何页面都可见），且**可最小化**（规范明文要求）；
 *   2. 长任务真的接了线——导入（`App.vue`，按上传请求的生命周期）、生成导出
 *      （`PrintCenterPage`）、批量识别（`OcrTab` + `ocr:progress`）；自动备份结果由服务端
 *      SSE 广播告警。扫描增强（`EnhanceTab` + `enhance:progress`）已在批一随增强面退役删除。
 *   3. 不跟 toast 抢角落：右下角归 toast，任务中心在内容区左下。
 */
import { existsSync, readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";

const read = (rel: string) => readFileSync(new URL(`../../${rel}`, import.meta.url), "utf8");

const app = read("src/App.vue");
const center = read("src/components/TaskCenter.vue");
const store = read("src/stores/tasks.ts");
const print = read("src/pages/PrintCenterPage.vue");
const ocr = read("src/components/settings/OcrTab.vue");
const baseCss = read("src/styles/base.css");

describe("任务中心", () => {
  it("浮层挂在 App.vue，且任何页面都可见（不是某个页面内部的进度条）", () => {
    expect(app).toContain('import TaskCenter from "./components/TaskCenter.vue"');
    expect(app).toMatch(/<TaskCenter \/>/);
    expect(app).toContain("useTaskStore");
  });

  it("可最小化：头部就是开关，带 aria-expanded 且收起后仍在", () => {
    expect(center).toContain("store.toggleCollapsed()");
    expect(center).toMatch(/:aria-expanded="!store\.collapsed"/);
    expect(center).toContain('aria-controls="task-center-list"');
    expect(center).toMatch(/v-show="!store\.collapsed"/);
    expect(store).toContain("function toggleCollapsed()");
    expect(store).toMatch(
      /collapsed\.value = false; \/\/ 有新任务就展开|collapsed\.value = false;/,
    );
  });

  it("进度条：有总量才画确定态，不知道进度走不确定态（不假装卡在 0%）", () => {
    expect(center).toMatch(/t\.total <= 0/);
    expect(center).toContain('role="progressbar"');
    expect(center).toContain("is-indeterminate");
  });

  it("不跟 toast 抢角落：toast 在右上角，任务中心在内容区左下（无侧栏偏移）", () => {
    // 规范 §1.5：通知条在右上角（2026-10-16 按规范改正，见 toastSpecContract）
    expect(baseCss).toMatch(
      /\.toast-host \{[\s\S]{0,400}?top: var\(--s-5\);[\s\S]{0,80}right: var\(--s-5\)/,
    );
    const css = center.slice(center.indexOf("<style scoped>"));
    expect(css).toMatch(/\.task-center \{[\s\S]{0,160}left: var\(--s-5\)/);
    expect(css).not.toContain("--sidebar-w");
    expect(css).toMatch(/@media \(max-width: 760px\)/);
    // z-index 必须低于 toast（1000），结果提示永远压在上面
    expect(css).toMatch(/z-index: 900/);
  });

  it("导入按上传请求的生命周期接进任务中心（不再依赖桌面壳事件）", () => {
    // 浏览器拖放 → /api/upload → 一张凭证/张：请求前 start、返回后 finish、抛错时 fail
    expect(app).toMatch(/taskStore\.start\("import"/);
    expect(app).toContain("uploadDroppedFiles");
    expect(app).toMatch(/taskStore\.finish\(task,/);
    expect(app).toMatch(/taskStore\.fail\(task,/);
    // 桌面壳的 import:* / backup:closing 事件已随壳退役：不得残留监听
    expect(app).not.toContain('"import:started"');
    expect(app).not.toContain('"import:done"');
    expect(app).not.toContain('"backup:closing"');
  });

  it("自动备份结果走服务端 SSE（backup:done / backup:failed）", () => {
    expect(app).toContain('"backup:done"');
    expect(app).toContain('"backup:failed"');
    // 副本不完整的告警必须能被用户看到（3-2-1 备份口径）
    expect(app).toContain("warnings");
  });

  it("生成导出 / 批量识别都上报进度与终态", () => {
    expect(print).toMatch(/taskStore\.start\("export"/);
    expect(print).toMatch(/taskStore\.finish\(taskId/);
    expect(print).toMatch(/taskStore\.fail\(taskId/);

    expect(ocr).toMatch(/taskStore\.start\("ocr"/);
    expect(ocr).toMatch(/ocr:progress"[\s\S]{0,300}taskStore\.progress\(ocrTaskId/);
    expect(ocr).toMatch(/taskStore\.finish\(taskId/);
  });

  it("扫描增强面已退役：没有增强 Tab，也不残留 enhance:* 监听", () => {
    expect(
      existsSync(new URL("../../src/components/settings/EnhanceTab.vue", import.meta.url)),
    ).toBe(false);
    const settings = read("src/pages/SettingsPage.vue");
    expect(settings).not.toContain("EnhanceTab");
    const appSrc = read("src/App.vue");
    expect(appSrc).not.toContain("enhance:progress");
  });

  it("store 自身具备运行时/已完成/汇总三个观察面（组件不自己算）", () => {
    for (const k of ["running", "finished", "runningCount", "summary", "trim"]) {
      expect(store, `store 缺少 ${k}`).toContain(k);
    }
    expect(existsSync(new URL("../../src/stores/tasks.ts", import.meta.url))).toBe(true);
  });
});

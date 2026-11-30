// @vitest-environment node
/**
 * UI-H1：数据表在 768–1440 下的响应式契约（jsdom 不跑媒体查询，这里做源码静态断言；
 * 断点行为由 scripts/visual 的 5 档截图验证）。
 */
import { describe, expect, it } from "vitest";
import { repoFile } from "../../__tests__/helpers/designGuard";

const page = repoFile("src/pages/DataPage.vue");
const base = repoFile("src/styles/base.css");

describe("数据表响应式", () => {
  it("1000px 以下用卡片，表格外层有横向滚动容器", () => {
    expect(page).toMatch(/@media \(max-width: 1000px\)/);
    expect(page).toContain("data-table-scroll");
    expect(page).toMatch(/\.data-table-scroll\s*\{[^}]*overflow-x:\s*auto/);
  });

  it("列有语义类，日期/编号/金额/状态不逐字换行", () => {
    for (const cls of ["data-no", "data-date", "data-party", "data-desc", "data-amount"]) {
      expect(page, `cellClass 应接上 ${cls}`).toContain(`"${cls}"`);
    }
    expect(page).toMatch(/\.data-table td\[data-col="日期"\][\s\S]{0,200}white-space:\s*nowrap/);
    expect(page).toMatch(/\.data-table td\[data-col="编号"\][\s\S]{0,200}white-space:\s*nowrap/);
    expect(page).toMatch(/\.data-table td\[data-col="金额"\][\s\S]{0,200}white-space:\s*nowrap/);
  });

  it("深链支持 dateFrom / dateTo（工作台下钻）", () => {
    expect(page).toContain("q.dateFrom");
    expect(page).toContain("q.dateTo");
  });

  it("两组 chip 有可见组名，两个「全部」不再混排", () => {
    expect(page).toContain("data-chip-label");
    expect(page).toContain("全部类型");
    expect(page).toContain("全部状态");
  });

  it("数据页用满宽度：`.content > .page` 的 1180 限制不能压过 page--wide", () => {
    expect(base).toMatch(/\.content > \.page--wide\s*\{[^}]*max-width:\s*none/);
  });
});

// @vitest-environment jsdom
/** UI-M1/M2：工作台图表可读/可切换指标，时间窗驱动同一批 API。 */
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { flushPromises, mount } from "@vue/test-utils";

const h = vi.hoisted(() => ({
  push: vi.fn(),
  overview: vi.fn(),
  monthly: vi.fn(),
  top: vi.fn(),
  tags: vi.fn(),
}));
const { push, overview, monthly, top, tags } = h;

vi.mock("../../stores/inbox", () => ({
  useInboxStore: () => ({ todos: {}, refresh: vi.fn().mockResolvedValue(undefined) }),
}));
vi.mock("vue-router", () => ({ useRouter: () => ({ push }) }));
vi.mock("../../composables/useModalRoute", () => ({ useModalRoute: () => ({ open: vi.fn() }) }));
vi.mock("../../stores/toast", () => ({ toastError: vi.fn() }));
vi.mock("../../api/client", () => ({
  api: {
    dashboardOverview: h.overview,
    monthlySummary: h.monthly,
    topCounterparties: h.top,
    tagStats: h.tags,
    dataHealth: vi.fn().mockResolvedValue({
      total: 0,
      noImage: 0,
      noImageRequired: 0,
      noImageOptional: 0,
      ocrPending: 0,
      unlinked: 0,
    }),
    listVouchers: vi.fn().mockResolvedValue({ items: [], total: 0, thumbs: {}, meta: {} }),
    listExportBatches: vi.fn().mockResolvedValue([]),
    exportCoverage: vi.fn().mockResolvedValue({ exported: 0 }),
  },
}));

import WorkbenchPage from "../WorkbenchPage.vue";

function months() {
  return Array.from({ length: 12 }, (_, i) => {
    const m = String(i + 1).padStart(2, "0");
    return {
      month: `2026-${m}`,
      count: i + 1,
      amountCents: (i + 1) * (i + 1) * 100_00,
      draft: 0,
      reviewed: 0,
      exported: 0,
      archived: 0,
    };
  });
}

beforeEach(() => {
  overview.mockResolvedValue({
    dateFrom: null,
    dateTo: null,
    status: null,
    count: 2,
    amountCents: 300_00,
    prevAmountCents: 100_00,
    prevCount: 1,
    byStatus: [],
    total: 0,
    attachments: 0,
    thisMonth: 0,
  });
  monthly.mockResolvedValue(months());
  top.mockResolvedValue([]);
  tags.mockResolvedValue([]);
});

afterEach(() => {
  vi.clearAllMocks();
  document.body.replaceChildren();
});

async function mountPage() {
  const wrapper = mount(WorkbenchPage, { attachTo: document.body });
  await flushPromises();
  return wrapper;
}

describe("工作台图表与时间窗", () => {
  it("12 个可聚焦点 + 数据表 12 行 + 指标切换", async () => {
    const wrapper = await mountPage();
    expect(wrapper.findAll(".wb-chart-hit")).toHaveLength(12);
    const first = wrapper.find(".wb-chart-hit");
    expect(first.attributes("aria-label")).toContain("2026-01");
    expect(wrapper.findAll(".wb-chart-table tbody tr")).toHaveLength(12);
    expect(wrapper.find(".wb-chart-table").text()).toContain("100.00");

    const before = wrapper.find(".wb-chart svg path[fill='none']").attributes("d");
    await wrapper.findAll(".wb-chart-metrics button")[1].trigger("click");
    await flushPromises();
    const after = wrapper.find(".wb-chart svg path[fill='none']").attributes("d");
    expect(after).not.toBe(before);
    expect(wrapper.findAll(".wb-chart-metrics button")[1].attributes("aria-pressed")).toBe("true");
  });

  it("切到近 3 月：dashboardOverview/top/tag 使用同一日期区间", async () => {
    const wrapper = await mountPage();
    const rangeButtons = wrapper.findAll(".wb-range button");
    await rangeButtons[1].trigger("click");
    await flushPromises();

    const now = new Date();
    const first = new Date(now.getFullYear(), now.getMonth() - 2, 1);
    const last = new Date(now.getFullYear(), now.getMonth() + 1, 0);
    const ymd = (d: Date) =>
      `${d.getFullYear()}-${String(d.getMonth() + 1).padStart(2, "0")}-${String(d.getDate()).padStart(2, "0")}`;
    expect(overview).toHaveBeenLastCalledWith(ymd(first), ymd(last), null);
    expect(top).toHaveBeenLastCalledWith(0, 5, ymd(first), ymd(last));
    expect(tags).toHaveBeenLastCalledWith(0, 5, ymd(first), ymd(last));
    expect(wrapper.text()).toContain("近 3 月条目");
  });

  it("点图表数据点下钻到该月数据页", async () => {
    const wrapper = await mountPage();
    await wrapper.findAll(".wb-chart-hit")[0].trigger("click");
    expect(push).toHaveBeenCalledWith("/data?dateFrom=2026-01-01&dateTo=2026-01-31");
  });
});

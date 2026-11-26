// @vitest-environment jsdom
/**
 * 核算页（P2）单测：三段式结构、三条聚合命令的取数与口径、未挂合计的显式暴露、详情抽屉与下钻。
 *
 * 这些用例守的是「不合并、不推导」：项目毛利表的行只能来自 `project_pl_list`，
 * 电费只在电站表出现；页面上的金额都是后端字段的格式化结果，前端不重算。
 */
import { flushPromises, mount } from "@vue/test-utils";
import { beforeEach, describe, expect, it, vi } from "vitest";

import type { AggregateTotals, ArapRow, PlRow, StationRow } from "../../api/client";

const mocks = vi.hoisted(() => ({
  counterpartyArapList: vi.fn(),
  projectPlList: vi.fn(),
  stationCashList: vi.fn(),
  aggregateTotals: vi.fn(),
  bizTypeList: vi.fn(),
  push: vi.fn(),
}));

vi.mock("../../api/client", () => ({
  api: {
    counterpartyArapList: mocks.counterpartyArapList,
    projectPlList: mocks.projectPlList,
    stationCashList: mocks.stationCashList,
    aggregateTotals: mocks.aggregateTotals,
    bizTypeList: mocks.bizTypeList,
  },
}));

vi.mock("vue-router", () => ({
  useRouter: () => ({ push: mocks.push }),
}));

import AccountingViewsPage from "../AccountingViewsPage.vue";

const ARAP: ArapRow = {
  partyCode: "08-001",
  partyName: "蒋永辉",
  category: "08",
  receivableCents: 120000,
  receivableAdjCents: 0,
  receivedCents: 100000,
  receivableUnsettledCents: 20000,
  receivableDocs: 2,
  receivableOpenDocs: 1,
  payableCents: 0,
  payableAdjCents: 0,
  paidCents: 0,
  payableUnsettledCents: 0,
  payableDocs: 0,
  payableOpenDocs: 0,
  netUnsettledCents: 20000,
  periodReceivableCents: 120000,
  periodReceivedCents: 100000,
  periodPayableCents: 0,
  periodPaidCents: 0,
};

const PL: PlRow = {
  projectCode: "GY-2026-001",
  projectName: "安国市津桓商贸有限公司",
  type: "GY",
  typeLabel: "工商业",
  year: 2026,
  revenueCents: 1000000,
  revenueAdjCents: 0,
  costCents: 600000,
  costAdjCents: 0,
  grossProfitCents: 400000,
  marginBp: 4000,
  revenueDocs: 1,
  costDocs: 2,
  contractAmountCents: 1200000,
};

/** 收入为 0 的项目：后端给 `marginBp: null`，界面必须显示「—」而不是 0.00% */
const PL_EMPTY: PlRow = {
  ...PL,
  projectCode: "GY-2026-002",
  projectName: "空项目",
  revenueCents: 0,
  costCents: 50000,
  grossProfitCents: -50000,
  marginBp: null,
  contractAmountCents: null,
  revenueDocs: 0,
};

const STATION: StationRow = {
  projectCode: "GY-2026-001",
  projectName: "安国市津桓商贸有限公司",
  type: "GY",
  typeLabel: "工商业",
  capacityKw: 120,
  electricityReceivableCents: 5555,
  electricityReceivedCents: 1111,
  electricityUnsettledCents: 4444,
  electricityDocs: 1,
  cashInCents: 1111,
  cashOutCents: 0,
  projectCostCents: 600000,
  paybackBp: null,
};

const TOTALS: AggregateTotals = {
  receivableUnsettledCents: 20000,
  payableUnsettledCents: 0,
  netUnsettledCents: 20000,
  unassignedReceivableDocs: 3,
  unassignedPayableDocs: 2,
  unassignedProjectDocs: 5,
};

const ZERO_TOTALS: AggregateTotals = {
  receivableUnsettledCents: 0,
  payableUnsettledCents: 0,
  netUnsettledCents: 0,
  unassignedReceivableDocs: 0,
  unassignedPayableDocs: 0,
  unassignedProjectDocs: 0,
};

function seed(over: Partial<Record<"arap" | "pl" | "station" | "totals", unknown>> = {}) {
  mocks.counterpartyArapList.mockResolvedValue(over.arap ?? [ARAP]);
  mocks.projectPlList.mockResolvedValue(over.pl ?? [PL]);
  mocks.stationCashList.mockResolvedValue(over.station ?? [STATION]);
  mocks.aggregateTotals.mockResolvedValue(over.totals ?? TOTALS);
}

async function mountPage() {
  const wrapper = mount(AccountingViewsPage);
  await flushPromises();
  return wrapper;
}

async function clickTab(wrapper: Awaited<ReturnType<typeof mountPage>>, label: string) {
  const tab = wrapper.findAll('[role="tab"]').find((t) => t.text() === label);
  expect(tab, `找不到页签「${label}」`).toBeTruthy();
  await tab!.trigger("click");
  await flushPromises();
}

beforeEach(() => {
  vi.clearAllMocks();
  seed();
});

describe("核算页：取数与三段式结构", () => {
  it("默认落在「往来应收应付」，一次拉齐四条聚合命令（金额只在后端算）", async () => {
    const wrapper = await mountPage();
    expect(mocks.counterpartyArapList).toHaveBeenCalledTimes(1);
    expect(mocks.projectPlList).toHaveBeenCalledTimes(1);
    expect(mocks.stationCashList).toHaveBeenCalledTimes(1);
    expect(mocks.aggregateTotals).toHaveBeenCalledTimes(1);

    const body = wrapper.text();
    expect(body).toContain("蒋永辉");
    expect(body).toContain("08-001");
    // 120000 分 → 1,200.00；未收 20000 分 → 200.00
    expect(body).toContain("1,200.00");
    expect(body).toContain("200.00");
    // 筛选条 + 表格 + 抽屉容器三者都在（三段式）
    expect(wrapper.find(".av-filters").exists()).toBe(true);
    expect(wrapper.find(".av-table").exists()).toBe(true);

    // 期间默认「全部」：不下发 period（只看余额）
    expect(mocks.counterpartyArapList.mock.calls[0][0]).toMatchObject({
      period: undefined,
      limit: 500,
    });
  });

  it("切到「项目毛利」只渲染 projectPlList 的行，电费金额一个都不出现", async () => {
    const wrapper = await mountPage();
    await clickTab(wrapper, "项目毛利");

    const text = wrapper.text();
    expect(text).toContain("安国市津桓商贸有限公司");
    expect(text).toContain("10,000.00"); // 收入 1000000 分
    expect(text).toContain("6,000.00"); // 成本 600000 分
    expect(text).toContain("4,000.00"); // 毛利 400000 分
    expect(text).toContain("40.00%"); // marginBp 4000 → 40.00%
    // 电费 5555/1111/4444 分只属于电站表，毛利表不得出现
    expect(text).not.toContain("55.55");
    expect(text).not.toContain("11.11");
    expect(text).not.toContain("44.44");
    expect(text).toContain("电费不进这里");
  });

  it("切到「电站电费」才出现电费列与回本率占位（P2 恒「—」）", async () => {
    const wrapper = await mountPage();
    await clickTab(wrapper, "电站电费");

    const text = wrapper.text();
    expect(text).toContain("电费应收");
    expect(text).toContain("55.55");
    expect(text).toContain("44.44");
    expect(text).toContain("120"); // capacityKw 原样展示
    // paybackBp = null → 「—」
    const pctCells = wrapper.findAll("td.num").map((c) => c.text());
    expect(pctCells).toContain("—");
  });

  it("毛利率为 null（收入 0）时显示「—」并带说明 title", async () => {
    seed({ pl: [PL, PL_EMPTY] });
    const wrapper = await mountPage();
    await clickTab(wrapper, "项目毛利");

    const cells = wrapper.findAll("td.num");
    const dash = cells.find((c) => c.text() === "—");
    expect(dash, "收入为 0 的毛利率应为「—」").toBeTruthy();
    expect(dash!.attributes("title")).toContain("分母为 0");
  });

  it("期间切「本月」时把闭开区间传给后端（from = 当月 1 日）", async () => {
    const wrapper = await mountPage();
    const monthChip = wrapper.findAll(".av-chip").find((c) => c.text() === "本月")!;
    await monthChip.trigger("click");
    await flushPromises();

    const arg = mocks.counterpartyArapList.mock.calls.at(-1)![0] as {
      period?: { from?: string; to?: string };
    };
    expect(arg.period?.from).toMatch(/^\d{4}-\d{2}-01$/);
    expect(arg.period?.to).toMatch(/^\d{4}-\d{2}-01$/);
    // 有期间后表格多出「本期应收/本期已收」两列
    expect(wrapper.text()).toContain("本期应收");
    expect(wrapper.text()).toContain("本期发生额≠余额变动");
  });
});

describe("核算页：未挂对象的显式暴露与空态", () => {
  it("底部固定显示未挂往来对象/未挂项目的张数（不隐藏、不用「—」糊）", async () => {
    const wrapper = await mountPage();
    const totals = wrapper.find(".av-totals").text();
    expect(totals).toContain("3 张应收");
    expect(totals).toContain("2 张应付");
    expect(totals).toContain("未挂项目的单据");
    expect(totals).toContain("5 张");
    expect(totals).toContain("200.00"); // netUnsettledCents 20000
  });

  it("全为 0 时仍显示「0 张」，并给出「还没有单据」空态", async () => {
    seed({ arap: [], pl: [], station: [], totals: ZERO_TOTALS });
    const wrapper = await mountPage();
    const totals = wrapper.find(".av-totals").text();
    expect(totals).toContain("0 张应收");
    expect(totals).toContain("0 张应付");
    expect(wrapper.text()).toContain("还没有单据");
    expect(wrapper.find(".av-table").exists()).toBe(false);
  });

  it("加载失败：显示后端原文 + 重试按钮，不渲染表格", async () => {
    mocks.counterpartyArapList.mockRejectedValue({ message: "数据库被锁住了" });
    const wrapper = await mountPage();
    const alert = wrapper.find('[role="alert"]');
    expect(alert.exists()).toBe(true);
    expect(alert.text()).toContain("数据库被锁住了");
    expect(alert.text()).toContain("重试");
    expect(wrapper.find(".av-table").exists()).toBe(false);
  });
});

describe("核算页：抽屉与下钻", () => {
  it("点行打开右侧抽屉（role=dialog），标题是对象名，关闭后消失", async () => {
    const wrapper = await mountPage();
    await wrapper.find(".av-table tbody tr").trigger("click");
    await flushPromises();

    const dialog = wrapper.find('[role="dialog"]');
    expect(dialog.exists()).toBe(true);
    expect(dialog.attributes("aria-modal")).toBe("true");
    expect(dialog.text()).toContain("蒋永辉");
    expect(dialog.text()).toContain("应收（含调整）");

    await wrapper.find(".dd-close").trigger("click");
    await flushPromises();
    expect(wrapper.find('[role="dialog"]').exists()).toBe(false);
  });

  it("往来对象下钻带 counterparty（精确），项目下钻带 keyword（模糊）", async () => {
    const wrapper = await mountPage();
    await wrapper.find(".av-table tbody tr").trigger("click");
    await flushPromises();
    const drill = wrapper.findAll(".av-drawer-foot button")[0];
    await drill.trigger("click");
    expect(mocks.push).toHaveBeenLastCalledWith({
      path: "/data",
      query: { counterparty: "蒋永辉" },
    });

    // 换到项目毛利 tab：抽屉里下钻走 keyword
    await wrapper.find(".dd-close").trigger("click");
    await clickTab(wrapper, "项目毛利");
    await wrapper.find(".av-table tbody tr").trigger("click");
    await flushPromises();
    expect(wrapper.find('[role="dialog"]').text()).toContain("电费不计入项目收入");
    await wrapper.findAll(".av-drawer-foot button")[0].trigger("click");
    expect(mocks.push).toHaveBeenLastCalledWith({
      path: "/data",
      query: { keyword: "安国市津桓商贸有限公司" },
    });
  });

  it("页内查找只过滤已取回的行，不重发请求", async () => {
    seed({ arap: [ARAP, { ...ARAP, partyCode: "05-002", partyName: "张三" }] });
    const wrapper = await mountPage();
    const before = mocks.counterpartyArapList.mock.calls.length;

    await wrapper.find(".av-search").setValue("张三");
    await flushPromises();

    expect(wrapper.findAll(".av-table tbody tr")).toHaveLength(1);
    expect(wrapper.text()).not.toContain("蒋永辉");
    expect(mocks.counterpartyArapList.mock.calls.length).toBe(before);
  });

  it("类别/只看未结清作为查询参数下发后端（前端不自己筛金额）", async () => {
    const wrapper = await mountPage();
    await wrapper.find('select[aria-label="类别"]').setValue("05");
    await flushPromises();
    expect(mocks.counterpartyArapList.mock.calls.at(-1)![0]).toMatchObject({ category: "05" });

    const check = wrapper.find('.av-check input[type="checkbox"]');
    await check.setValue(true);
    await flushPromises();
    expect(mocks.counterpartyArapList.mock.calls.at(-1)![0]).toMatchObject({
      onlyUnsettled: true,
    });
  });
});

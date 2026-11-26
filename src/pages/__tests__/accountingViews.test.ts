// @vitest-environment jsdom
/**
 * 核算页（P2）单测：三段式结构、三条聚合命令的取数与口径、未挂合计的显式暴露、详情抽屉与下钻。
 *
 * 这些用例守的是「不合并、不推导」：项目毛利表的行只能来自 `project_pl_list`，
 * 电费只在电站表出现；页面上的金额都是后端字段的格式化结果，前端不重算。
 */
import { flushPromises, mount } from "@vue/test-utils";
import { beforeEach, describe, expect, it, vi } from "vitest";

import type { AggregateTotals, ArapRow, MeterPeriodRow, PlRow, StationRow } from "../../api/client";

const mocks = vi.hoisted(() => ({
  counterpartyArapList: vi.fn(),
  projectPlList: vi.fn(),
  stationCashList: vi.fn(),
  meterPeriodList: vi.fn(),
  aggregateTotals: vi.fn(),
  bizTypeList: vi.fn(),
  partyCategoryList: vi.fn(),
  projectTypeList: vi.fn(),
  push: vi.fn(),
}));

vi.mock("../../api/client", () => ({
  api: {
    counterpartyArapList: mocks.counterpartyArapList,
    projectPlList: mocks.projectPlList,
    stationCashList: mocks.stationCashList,
    meterPeriodList: mocks.meterPeriodList,
    aggregateTotals: mocks.aggregateTotals,
    bizTypeList: mocks.bizTypeList,
    partyCategoryList: mocks.partyCategoryList,
    projectTypeList: mocks.projectTypeList,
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
  categoryLabel: "职员",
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

/** 后端字典（`party_category_list` / `project_type_list`）——下拉选项的唯一来源 */
const CATEGORY_DICT = [
  { code: "01", label: "工商业客户-企业" },
  { code: "02", label: "工商业客户-个人" },
  { code: "03", label: "施工" },
  { code: "04", label: "业务" },
  { code: "05", label: "供应商" },
  { code: "06", label: "资方/品牌方" },
  { code: "07", label: "电网公司" },
  { code: "08", label: "职员" },
  { code: "09", label: "户用EPC分包" },
  { code: "10", label: "其他" },
  { code: "11", label: "银行/金融机构" },
];

const TYPE_DICT = [
  { code: "GY", label: "工商业安装" },
  { code: "ZC", label: "自持项目" },
  { code: "CQ", label: "电站长期经营权" },
  { code: "DQ", label: "电站短期经营权" },
  { code: "DL", label: "户用代理" },
  { code: "HZ", label: "合资项目" },
  { code: "XM", label: "项目公司" },
];

/** 计量侧一行：电量 600、电费 360.00 元、分成 144.00 元（都是后端视图原值） */
const METER: MeterPeriodRow = {
  meterNo: "2026-01",
  projectCode: "GY-2026-001",
  period: "2026-11",
  prevReading: 1000,
  currReading: 1600,
  ratio: 1,
  price: 0.6,
  quantity: 600,
  amountCents: 36000,
  shareRatio: 0.4,
  shareCents: 14400,
};

function seed(
  over: Partial<Record<"arap" | "pl" | "station" | "meters" | "totals", unknown>> = {},
) {
  mocks.counterpartyArapList.mockResolvedValue(over.arap ?? [ARAP]);
  mocks.projectPlList.mockResolvedValue(over.pl ?? [PL]);
  mocks.stationCashList.mockResolvedValue(over.station ?? [STATION]);
  mocks.meterPeriodList.mockResolvedValue(over.meters ?? [METER]);
  mocks.aggregateTotals.mockResolvedValue(over.totals ?? TOTALS);
  mocks.partyCategoryList.mockResolvedValue(CATEGORY_DICT);
  mocks.projectTypeList.mockResolvedValue(TYPE_DICT);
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
    expect(mocks.counterpartyArapList.mock.calls[0][0]).toMatchObject({ period: undefined });
    // 不下发 limit：聚合行数不设静默上限（同类「500 条截断」缺陷不再留第三处）
    expect(mocks.counterpartyArapList.mock.calls[0][0].limit).toBeUndefined();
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

  it("电站电费段接 meter_period_list 真数据：表号/期间/电量/电费/分成，并写明与单据的关系", async () => {
    const wrapper = await mountPage();
    await clickTab(wrapper, "电站电费");

    // 切 tab 会重载一次（watch），这里只要求确实取过读数、且期间参数跟着走
    expect(mocks.meterPeriodList).toHaveBeenCalled();
    const table = wrapper.find(".av-meter-table");
    expect(table.exists(), "电站电费段应有「电表读数（计量侧）」表").toBe(true);
    const text = table.text();
    expect(text).toContain("2026-01"); // 表号
    expect(text).toContain("2026-11"); // 期间
    expect(text).toContain("600"); // 电量（视图原值，前端不重算）
    expect(text).toContain("360.00"); // 电费 36000 分
    expect(text).toContain("144.00"); // 分成 14400 分

    // 两侧关系必须写明：读数=计量侧、单据=应收侧、同一笔电费不再进项目毛利
    const note = wrapper.find(".av-meters").text();
    expect(note).toContain("计量侧");
    expect(note).toContain("应收侧");
    expect(note).toContain("不会");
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

describe("核算页：字典来自后端（B2/B3）与筛选键名（B1）", () => {
  it("类别下拉的选项与后端 party_category_list 一致（11 项 + 全部类别）", async () => {
    const wrapper = await mountPage();
    expect(mocks.partyCategoryList).toHaveBeenCalledTimes(1);

    const options = wrapper.findAll('select[aria-label="类别"] option');
    expect(options).toHaveLength(CATEGORY_DICT.length + 1);
    expect(options[0].text()).toBe("全部类别");
    // 标签就是后端给的那一份，不在前端拼
    expect(options.map((o) => o.text())).toContain("02 工商业客户-个人");
    expect(options.map((o) => o.text())).toContain("05 供应商");
    // 手抄时代错得最狠的两条（02 写成「供应商」、11 写成「其他」）不得再出现
    expect(options.map((o) => o.text())).not.toContain("02 供应商");
    expect(options.map((o) => o.text())).not.toContain("11 其他");
  });

  it("项目类型下拉的选项与后端 project_type_list 一致（7 项 + 全部类型，CQ/DQ/DL 用真义）", async () => {
    const wrapper = await mountPage();
    await clickTab(wrapper, "项目毛利");

    const options = wrapper.findAll('select[aria-label="项目类型"] option');
    expect(options).toHaveLength(TYPE_DICT.length + 1);
    const labels = options.map((o) => o.text());
    expect(labels).toContain("CQ 电站长期经营权");
    expect(labels).toContain("DQ 电站短期经营权");
    expect(labels).toContain("DL 户用代理");
    expect(labels).not.toContain("CQ 村企");
    expect(mocks.projectTypeList).toHaveBeenCalledTimes(1);
  });

  it("选 02 只发 category='02'（不夹带别的键）", async () => {
    const wrapper = await mountPage();
    await wrapper.find('select[aria-label="类别"]').setValue("02");
    await flushPromises();

    const arg = mocks.counterpartyArapList.mock.calls.at(-1)![0] as Record<string, unknown>;
    expect(arg.category).toBe("02");
    expect(arg).not.toHaveProperty("typeCode");
    expect(arg).not.toHaveProperty("type");
  });

  it("选 GY 只发 typeCode='GY'（B1：不再发会被静默丢弃的 type）", async () => {
    const wrapper = await mountPage();
    await clickTab(wrapper, "项目毛利");
    await wrapper.find('select[aria-label="项目类型"]').setValue("GY");
    await flushPromises();

    const pl = mocks.projectPlList.mock.calls.at(-1)![0] as Record<string, unknown>;
    expect(pl.typeCode).toBe("GY");
    expect(pl).not.toHaveProperty("type");

    const station = mocks.stationCashList.mock.calls.at(-1)![0] as Record<string, unknown>;
    expect(station.typeCode).toBe("GY");
    expect(station).not.toHaveProperty("type");
  });

  it("行内与抽屉的类别名用后端 categoryLabel（不再拿码去猜标签）", async () => {
    const wrapper = await mountPage();
    const row = wrapper.find(".av-table tbody tr");
    expect(row.find(".av-cat").text()).toBe("职员");

    await row.trigger("click");
    await flushPromises();
    expect(wrapper.find('[role="dialog"]').text()).toContain("类别 职员");
  });

  it("字典取不到时下拉禁用并说明原因，绝不退回手抄词表", async () => {
    mocks.partyCategoryList.mockRejectedValue({ message: "字典命令不可用" });
    mocks.projectTypeList.mockRejectedValue({ message: "字典命令不可用" });
    const wrapper = await mountPage();

    const select = wrapper.find('select[aria-label="类别"]');
    expect(select.attributes("disabled")).toBeDefined();
    expect(select.attributes("title")).toContain("字典命令不可用");
    expect(wrapper.findAll('select[aria-label="类别"] option')).toHaveLength(1);
    expect(wrapper.findAll('select[aria-label="类别"] option')[0].text()).toBe("类别字典未取到");
    // 字典失败不影响聚合数据：表格照常
    expect(wrapper.find(".av-table").exists()).toBe(true);
  });
});

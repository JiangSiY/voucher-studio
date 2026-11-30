// @vitest-environment jsdom
/**
 * 数据页 doc_kind（批一）：筛选走服务端 + 列声明来自服务端 + 类型化渲染。
 *
 * 能证什么：
 * - 点 chip 后请求体里带 `docKinds`（服务端筛选，不在前端过滤当前页），
 *   未分类用 `[""]`、全部不带该字段；
 * - 表头来自 `doc_kind_list.displayColumns`（不是前端写死的列）+ 固定插入的「单据状态」（P1），未知/空 doc_kind 不崩；
 * - 分页条显示服务端 `total`（前端不自算条数）；
 * - doc_kind 专有列（电表/月度）的取值走 `biz_fields_batch`（一页一次），按契约 mock。
 * 不能证什么：真实后端对 `doc_kinds` / `biz_fields_batch` 的 SQL 语义（另见批三契约测试）。
 */
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { flushPromises, mount } from "@vue/test-utils";
import { createPinia, setActivePinia } from "pinia";
import type { Voucher } from "../../api/client";
import { api } from "../../api/client";
import DataPage from "../DataPage.vue";

vi.mock("../../api/client", () => ({
  api: {
    listVouchers: vi.fn(),
    getVoucher: vi.fn(),
    listImportBatches: vi.fn(),
    setLedgerBooked: vi.fn(),
    docKindList: vi.fn(),
    bizFieldsBatch: vi.fn(),
  },
}));

vi.mock("vue-router", () => ({
  useRoute: () => ({ query: {} }),
  useRouter: () => ({ push: vi.fn(), replace: vi.fn() }),
}));

const mockApi = vi.mocked(api);

/** 七类与 `doc_kind_list` 的真实报文同形（列名逐字取自 Rust `doc_kind.rs` 的 SPECS） */
const DOC_KINDS = {
  kinds: [
    { code: "receivable", display: "应收" },
    { code: "payable", display: "应付" },
    { code: "utility", display: "电费" },
    { code: "contract", display: "合同" },
    { code: "invoice", display: "发票" },
    { code: "receipt", display: "收款" },
    { code: "payment", display: "付款" },
  ],
  requiredFields: [
    { code: "receivable", fields: ["凭证日期", "金额", "对方", "单据类型", "分类"] },
    { code: "payable", fields: ["凭证日期", "金额", "对方", "单据类型", "分类"] },
    {
      code: "utility",
      fields: ["凭证日期", "金额", "对方", "单据类型", "分类", "电费月度", "电表号"],
    },
    { code: "contract", fields: ["对方", "项目", "签约日期（凭证日期）"] },
    { code: "invoice", fields: ["发票号（专票）", "方向", "票据类型", "开票日期", "对方", "项目"] },
    { code: "receipt", fields: ["凭证日期", "金额", "对方", "单据类型", "分类", "账户"] },
    { code: "payment", fields: ["凭证日期", "金额", "对方", "单据类型", "分类", "账户"] },
  ],
  displayColumns: [
    {
      code: "receivable",
      columns: ["编号", "日期", "客户", "项目", "摘要", "金额", "凭证", "状态", "入账"],
    },
    {
      code: "payable",
      columns: ["编号", "日期", "对方", "项目", "摘要", "金额", "凭证", "状态", "入账"],
    },
    { code: "utility", columns: ["编号", "日期", "电表", "月度", "金额", "凭证", "状态"] },
    {
      code: "contract",
      columns: ["编号", "日期", "对方", "项目", "摘要", "金额", "合同期限", "凭证", "状态"],
    },
    {
      code: "invoice",
      columns: [
        "发票号",
        "日期",
        "方向",
        "票据类型",
        "对方",
        "项目",
        "价税合计",
        "税额",
        "凭证",
        "状态",
      ],
    },
    {
      code: "receipt",
      columns: ["编号", "日期", "客户", "项目", "账户", "金额", "凭证", "状态", "入账"],
    },
    {
      code: "payment",
      columns: ["编号", "日期", "对方", "项目", "账户", "金额", "凭证", "状态", "入账"],
    },
  ],
  namingTemplates: [],
};

function v(over: Partial<Voucher> = {}): Voucher {
  return {
    id: 1,
    voucherNo: "记-2026-08-020",
    voucherDate: "2026-08-05",
    description: "8 月电费",
    counterparty: "供电所",
    amountCents: 123_456,
    status: "draft",
    tags: [],
    note: "",
    createdAt: "2026-08-05T10:00:00",
    updatedAt: "2026-08-05T10:00:00",
    ...over,
  } as Voucher;
}

function listResult() {
  return {
    items: [v()],
    total: 3,
    thumbs: {},
    // docKind 由服务端派生（t31 契约）；这里给 utility 表示这张是电费单
    meta: { 1: { booked: false, batchId: null, attachmentRequired: true, docKind: "utility" } },
  };
}

async function mountPage() {
  const pinia = createPinia();
  setActivePinia(pinia);
  const wrapper = mount(DataPage, {
    global: { plugins: [pinia], stubs: { VoucherEditor: true } },
  });
  await flushPromises();
  return wrapper;
}

function lastQuery() {
  const calls = mockApi.listVouchers.mock.calls;
  return calls[calls.length - 1][0];
}

/** 表头文本（去掉必填星标，只留列名） */
function headers(wrapper: Awaited<ReturnType<typeof mountPage>>): string[] {
  return wrapper.findAll("th[data-col]").map((th) => th.text().replace(/[*▲▼]/g, ""));
}

/**
 * 服务端声明的列 + 前端固定插入的「单据状态」（P1）。
 *
 * 「单据状态」不在 `doc_kind_list.displayColumns` 里：它来自 `documents` 表（一张凭证最多挂一张
 * 单据），与 doc_kind 无关，所以由 `DataPage.withDocStatus` 固定插在「状态」之后。
 * 其余列的名称与顺序仍逐字照服务端声明——本断言就是在守这条边界。
 */
function declaredWithDocStatus(columns: string[]): string[] {
  const at = columns.indexOf("状态");
  return at < 0
    ? [...columns, "单据状态"]
    : [...columns.slice(0, at + 1), "单据状态", ...columns.slice(at + 1)];
}

/** 带必填星标的列名 */
function requiredHeaders(wrapper: Awaited<ReturnType<typeof mountPage>>): string[] {
  return wrapper
    .findAll("th[data-col]")
    .filter((th) => th.find(".col-req").exists())
    .map((th) => th.attributes("data-col") ?? "");
}

beforeEach(() => {
  vi.clearAllMocks();
  mockApi.getVoucher.mockResolvedValue(null as never);
  mockApi.listImportBatches.mockResolvedValue([]);
  mockApi.docKindList.mockResolvedValue(DOC_KINDS as never);
  // 批三：一页一次批量命令（key 是 voucher id 的字符串形式）
  mockApi.bizFieldsBatch.mockResolvedValue({
    "1": {
      voucherId: 1,
      docKind: "utility",
      missing: [],
      archiveName: "20260805-表-01-抄202608-1234",
      archiveError: "",
      fields: { meterNo: "表-01", meterMonth: "2026-08" },
    },
  } as never);
  mockApi.listVouchers.mockResolvedValue(listResult() as never);
});

afterEach(() => {
  vi.restoreAllMocks();
});

describe("doc_kind 筛选走服务端", () => {
  it("默认不带 docKinds（全部类），列退回既有 10 列（+ 单据状态）", async () => {
    const wrapper = await mountPage();
    expect(lastQuery().docKinds).toBeUndefined();
    expect(headers(wrapper)).toEqual([
      "编号",
      "日期",
      "客户",
      "摘要",
      "类别",
      "金额",
      "凭证",
      "状态",
      "单据状态",
      "入账",
    ]);
  });

  it("点「电费」→ 请求体带 docKinds:['utility']，表头换成服务端声明的列", async () => {
    const wrapper = await mountPage();
    const chips = wrapper.findAll("[data-kind-chips] .chip");
    const utility = chips.find((c) => c.text() === "电费");
    expect(utility, "chip 列表应含服务端下发的「电费」").toBeTruthy();
    await utility!.trigger("click");
    await flushPromises();

    expect(lastQuery().docKinds).toEqual(["utility"]);
    expect(headers(wrapper)).toEqual([
      "编号",
      "日期",
      "电表",
      "月度",
      "金额",
      "凭证",
      "状态",
      "单据状态",
    ]);
    // 条数用服务端 total，不在前端自算
    expect(wrapper.find(".data-pager").text()).toContain("共 3 条");
  });

  it("点「未分类」→ docKinds:['']，列退回既有列（未知 doc_kind 不崩）", async () => {
    const wrapper = await mountPage();
    const chips = wrapper.findAll("[data-kind-chips] .chip");
    const none = chips.find((c) => c.text() === "未分类");
    await none!.trigger("click");
    await flushPromises();

    expect(lastQuery().docKinds).toEqual([""]);
    expect(headers(wrapper)).toContain("客户");
    expect(wrapper.findAll(".data-row").length).toBe(1);
  });

  it("七类各渲染一次不报错：表头＝服务端声明列 + 单据状态", async () => {
    const wrapper = await mountPage();
    for (const kind of DOC_KINDS.kinds) {
      const chips = wrapper.findAll("[data-kind-chips] .chip");
      const chip = chips.find((c) => c.text() === kind.display);
      expect(chip, `缺少「${kind.display}」chip`).toBeTruthy();
      await chip!.trigger("click");
      await flushPromises();
      const declared = DOC_KINDS.displayColumns.find((d) => d.code === kind.code)!.columns;
      expect(headers(wrapper), `${kind.display} 的列声明被前端改写了`).toEqual(
        declaredWithDocStatus(declared),
      );
      // 行仍渲染（金额/日期类型化后不崩），且请求带的是这一类的 code
      expect(lastQuery().docKinds).toEqual([kind.code]);
      expect(wrapper.findAll(".data-row").length).toBe(1);
    }
  });

  it("chip 两排并存：既有 7 个视图 chip + 全部/七类/未分类", async () => {
    const wrapper = await mountPage();
    const viewChips = wrapper.findAll('[role="group"][aria-label="视图"] .chip');
    expect(viewChips.length).toBe(7);
    const kindChips = wrapper.findAll("[data-kind-chips] .chip").map((c) => c.text());
    expect(kindChips).toEqual([
      "全部类型",
      "应收",
      "应付",
      "电费",
      "合同",
      "发票",
      "收款",
      "付款",
      "未分类",
    ]);
  });

  it("必填星标来自后端 requiredFields（电费：日期/电表/月度/金额）", async () => {
    const wrapper = await mountPage();
    const chips = wrapper.findAll("[data-kind-chips] .chip");
    await chips.find((c) => c.text() === "电费")!.trigger("click");
    await flushPromises();
    expect(requiredHeaders(wrapper)).toEqual(["日期", "电表", "月度", "金额"]);
  });

  it("doc_kind 专有列一页一次 biz_fields_batch 并渲染（电表/月度）", async () => {
    const wrapper = await mountPage();
    const chips = wrapper.findAll("[data-kind-chips] .chip");
    await chips.find((c) => c.text() === "电费")!.trigger("click");
    await flushPromises();

    // 批三契约：整页只发一条批量请求，不再逐行 get_biz_fields
    expect(mockApi.bizFieldsBatch).toHaveBeenCalledTimes(1);
    expect(mockApi.bizFieldsBatch).toHaveBeenCalledWith([1]);
    const rowText = wrapper.find(".data-row").text();
    expect(rowText).toContain("表-01");
    expect(rowText).toContain("2026-08");
    // 日期列本地化
    expect(rowText).toContain("2026年8月5日");
    // 金额列：千分位 + 两位小数（123456 分 = 1234.56 元），与全仓 fmtAmount 同口径
    expect(rowText).toContain("¥1,234.56");
  });
});

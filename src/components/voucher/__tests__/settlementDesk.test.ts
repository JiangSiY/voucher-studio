// @vitest-environment jsdom
/**
 * 核销台（P1）组件：候选单据、自动匹配、超额红字、落库调用与撤销核销。
 *
 * 能证什么：界面渲染与命令包装的**接线**——候选只列同方向未结清的单据、
 * 「自动匹配」按本次金额从早到晚填计划、超额时红字并把可核销余额算对、
 * 「确认核销」把分配交给 `payment_create`（收款 → `in`）、「撤销核销」调 `settlement_delete`。
 * 另证「一张凭证最多挂一笔收付款」：本凭证已有收付款时不再新建，改用 `settlement_create`
 * 在那笔款上追加核销（唯一索引 `idx_payments_voucher`，后端会拒第二笔）。
 * 不能证什么：上限/重复对/方向这些业务判定在 Rust 服务层（`settlements`/`payments` 的用例），
 * 这里 mock 掉 api，只验前端不重算阈值、不另写文案。
 */
import { beforeEach, describe, expect, it, vi } from "vitest";
import { flushPromises, mount } from "@vue/test-utils";

import type {
  DocumentDetail,
  DocumentFilter,
  DocumentView,
  PaymentView,
  Voucher,
} from "../../../api/client";
import { api } from "../../../api/client";
import SettlementDesk from "../SettlementDesk.vue";
import { resetBizTypes } from "../../../composables/bizTypes";

vi.mock("../../../api/client", () => ({
  api: {
    documentList: vi.fn(),
    documentGet: vi.fn(),
    documentCreate: vi.fn(),
    documentUpdate: vi.fn(),
    documentUpdateAdj: vi.fn(),
    paymentList: vi.fn(),
    paymentCreate: vi.fn(),
    settlementCreate: vi.fn(),
    settlementDelete: vi.fn(),
    bizTypeList: vi.fn(),
  },
}));

const mockApi = vi.mocked(api);

/** 后端 `biz_type_list` 的 21 值（顺序＝`schema.rs` 的 `BIZ_TYPES`，按角色分组排好）与 5 个库存子类型 */
const BIZ_TYPES_21 = [
  "工商业安装款",
  "并网款",
  "运维服务",
  "材料",
  "施工外包",
  "上料",
  "业务费",
  "运费",
  "合作方分成",
  "自持电站建设",
  "并网费用",
  "电站运维成本",
  "电站租金",
  "职工薪酬",
  "业务招待",
  "车辆费用",
  "施工意外险",
  "其他报销",
  "电费",
  "往来款",
  "未分类",
];
const STOCK_SUB_TYPES_5 = ["领用出库", "采购入库", "退货入库", "盘亏", "盘盈"];

/**
 * 角色字典（后端 `biz_type_list` 的 `bizTypeRoles` / `roleLabels`）。
 * 21 个值全部有角色，才能走「七组 optgroup」分支；缺一个就该退回平铺。
 */
const BIZ_TYPE_ROLES: Record<string, string> = {
  工商业安装款: "revenue",
  并网款: "revenue",
  运维服务: "revenue",
  材料: "cost",
  施工外包: "cost",
  上料: "cost",
  业务费: "cost",
  运费: "cost",
  合作方分成: "cost",
  自持电站建设: "investment",
  并网费用: "expense",
  电站运维成本: "expense",
  电站租金: "expense",
  职工薪酬: "expense",
  业务招待: "expense",
  车辆费用: "expense",
  施工意外险: "expense",
  其他报销: "expense",
  电费: "electricity",
  往来款: "transfer",
  未分类: "unclassified",
};
const ROLE_LABELS: Record<string, string> = {
  revenue: "收入",
  cost: "项目成本",
  investment: "投资",
  expense: "期间费用",
  electricity: "电费",
  transfer: "不进损益",
  unclassified: "未分类",
};

/** 选业务类型（默认不预填，必须显式选；空值后端白名单会拒） */
async function pickBizType(
  wrapper: Awaited<ReturnType<typeof mountDesk>>,
  value: string,
): Promise<void> {
  await wrapper.find('select[data-field="biz-type"]').setValue(value);
}

function voucher(over: Partial<Voucher> = {}): Voucher {
  return {
    id: 1,
    voucherNo: "记-2026-11-001",
    voucherDate: "2026-11-26",
    description: "收工程款",
    counterparty: "甲方",
    amountCents: 100_000,
    status: "draft",
    tags: [],
    note: "",
    createdAt: "2026-11-26T10:00:00",
    updatedAt: "2026-11-26T10:00:00",
    ...over,
  };
}

function docView(
  doc: Partial<DocumentView["document"]> = {},
  extra: Partial<DocumentView> = {},
): DocumentView {
  return {
    document: {
      id: "DOC-2026-001",
      direction: "receivable",
      bizType: "工程款",
      subType: null,
      docDate: "2026-11-01",
      dueDate: null,
      partyCode: "",
      projectCode: "",
      amountCents: 100_000,
      adjCents: 0,
      adjReason: "",
      invoiceNo: "",
      invoiceDate: null,
      ticketType: "",
      quantity: null,
      unit: "",
      materialName: "",
      glVoucherNo: "",
      archiveStatus: "",
      archiveDate: null,
      archiveLocation: "",
      voucherId: null,
      sourceDocRef: "",
      note: "",
      createdAt: "2026-11-01T10:00:00Z",
      updatedAt: "2026-11-01T10:00:00Z",
      ...doc,
    },
    settledCents: 0,
    unsettledCents: 100_000,
    status: "未结清",
    statusCode: "open",
    ...extra,
  };
}

function detailOf(
  row: DocumentView,
  settlements: DocumentDetail["settlements"] = [],
): DocumentDetail {
  return {
    ...row,
    settlements,
  };
}

function paymentView(over: Partial<PaymentView["payment"]> = {}): PaymentView {
  return {
    payment: {
      id: "PAY-1",
      direction: "in",
      payDate: "2026-11-26",
      account: "",
      amountCents: 100_000,
      partyCode: "",
      projectCode: "",
      voucherId: 1,
      note: "",
      createdAt: "2026-11-26T10:00:00Z",
      updatedAt: "2026-11-26T10:00:00Z",
      ...over,
    },
    allocatedCents: 0,
    availableCents: 100_000,
  };
}

async function mountDesk(v: Voucher = voucher()) {
  const wrapper = mount(SettlementDesk, { props: { voucher: v } });
  await flushPromises();
  return wrapper;
}

/**
 * 装一个按入参分流的 `document_list` 假实现（与真实服务端一致）：
 * 带 `voucherId` 的只回本凭证那张；不带的回「未结清」候选池。
 * 这样「本凭证」永远来自 voucherId 过滤，而不是整表里碰运气找到的那一行。
 */
function mockDocs(rows: DocumentView[]): void {
  mockApi.documentList.mockImplementation((filter?: DocumentFilter) => {
    if (filter?.voucherId != null) {
      return Promise.resolve(
        rows.filter((d) => d.document.voucherId === filter.voucherId) as never,
      );
    }
    return Promise.resolve(
      rows.filter((d) => d.statusCode === "open" || d.statusCode === "rounding") as never,
    );
  });
}

function button(wrapper: Awaited<ReturnType<typeof mountDesk>>, text: string) {
  const hit = wrapper.findAll("button").find((b) => b.text() === text);
  expect(hit, `缺少按钮「${text}」`).toBeTruthy();
  return hit!;
}

beforeEach(() => {
  vi.clearAllMocks();
  resetBizTypes();
  mockDocs([]);
  mockApi.documentGet.mockResolvedValue(null as never);
  mockApi.documentUpdate.mockResolvedValue(null as never);
  mockApi.documentUpdateAdj.mockResolvedValue(null as never);
  mockApi.paymentList.mockResolvedValue([] as never);
  mockApi.paymentCreate.mockResolvedValue({
    payment: { id: "P1" },
    settlements: [{ id: "S1" }],
  } as never);
  mockApi.settlementCreate.mockResolvedValue({ id: "S-NEW" } as never);
  mockApi.bizTypeList.mockResolvedValue({
    bizTypes: BIZ_TYPES_21,
    stockSubTypes: STOCK_SUB_TYPES_5,
  } as never);
});

describe("候选单据", () => {
  it("只列同方向、未结清/待抹零的单据，带未结金额与状态文案", async () => {
    mockDocs([
      docView({ id: "RECV-1" }),
      docView(
        { id: "RECV-SETTLED" },
        { statusCode: "settled", status: "已结清", unsettledCents: 0 },
      ),
      docView({ id: "PAY-1", direction: "payable" }),
      docView({ id: "RECV-ROUND" }, { statusCode: "rounding", status: "待抹零" }),
    ]);

    const wrapper = await mountDesk();
    const text = wrapper.text();
    expect(text).toContain("RECV-1");
    expect(text).toContain("RECV-ROUND");
    expect(text).not.toContain("RECV-SETTLED");
    expect(text).not.toContain("PAY-1");
    expect(text).toContain("未结清");
    expect(text).toContain("待抹零");
    expect(wrapper.find(".sd-caption").text()).toContain("候选单据（2）");
  });

  it("本凭证没建单据时显示「未建单据」，没有核销记录也不报错", async () => {
    mockDocs([docView()]);
    const wrapper = await mountDesk();
    expect(wrapper.find(".sd-own").text()).toContain("未建单据");
    expect(wrapper.text()).toContain("本凭证还没建单据，暂无核销记录");
    expect(mockApi.documentGet).not.toHaveBeenCalled();
  });

  it("本凭证已有单据时取详情并标「本凭证」，按钮改为不可再建单", async () => {
    const own = docView({ id: "OWN-1", voucherId: 1, amountCents: 100_000 });
    mockDocs([own]);
    mockApi.documentGet.mockResolvedValue(detailOf(own) as never);

    const wrapper = await mountDesk();
    expect(mockApi.documentGet).toHaveBeenCalledWith("OWN-1");
    expect(wrapper.find(".sd-own").text()).toContain("单据 OWN-1");
    expect(wrapper.find(".tag.tag-muted").text()).toBe("本凭证");
    expect(button(wrapper, "新建单据并核销").attributes("disabled")).toBeDefined();
  });

  it("付款方向（tags 含「支出」）默认只列应付单", async () => {
    mockDocs([docView({ id: "RECV-1" }), docView({ id: "PAY-1", direction: "payable" })]);
    const wrapper = await mountDesk(voucher({ tags: ["支出"] }));
    expect(wrapper.text()).toContain("PAY-1");
    expect(wrapper.text()).not.toContain("RECV-1");
  });
});

describe("自动匹配与超额", () => {
  it("按单据日期从早到晚填计划，余额归零", async () => {
    mockDocs([
      docView({ id: "LATE", docDate: "2026-11-20" }, { unsettledCents: 100_000 }),
      docView({ id: "EARLY", docDate: "2026-11-02" }, { unsettledCents: 60_000 }),
    ]);

    const wrapper = await mountDesk(); // 本次收款 1000 元
    await button(wrapper, "自动匹配").trigger("click");

    const cells = wrapper.findAll(".sd-alloc").map((i) => (i.element as HTMLInputElement).value);
    expect(cells).toEqual(["600", "400"]);
    expect(wrapper.find(".sd-balance").text()).toContain("已分配 ¥1,000.00");
    expect(wrapper.find(".sd-balance").text()).toContain("可核销余额 ¥0.00");
    expect(wrapper.find(".sd-balance-bad").exists()).toBe(false);
  });

  it("候选未结合计不够时提示还差多少", async () => {
    mockDocs([docView({ id: "ONLY" }, { unsettledCents: 30_000 })]);
    const wrapper = await mountDesk();
    await button(wrapper, "自动匹配").trigger("click");
    expect(wrapper.find(".sd-msg").text()).toContain("还有 ¥700.00 没匹配到");
  });

  it("分配超额即红字，并显示可核销余额为负", async () => {
    mockDocs([docView({ id: "BIG" }, { unsettledCents: 200_000 })]);
    const wrapper = await mountDesk();
    await wrapper.find(".sd-alloc").setValue("1200");

    expect(wrapper.find(".sd-balance-bad").exists()).toBe(true);
    expect(wrapper.find(".sd-balance").text()).toContain("可核销余额 ¥-200.00");
    expect(wrapper.find(".sd-over").text()).toContain("超额");
  });

  it("超额时「确认核销」不发请求（先拦在前端，服务端仍会兜底）", async () => {
    mockDocs([docView({ id: "BIG" }, { unsettledCents: 200_000 })]);
    const wrapper = await mountDesk();
    await wrapper.find(".sd-alloc").setValue("1200");
    await button(wrapper, "确认核销").trigger("click");
    await flushPromises();
    expect(mockApi.paymentCreate).not.toHaveBeenCalled();
    expect(wrapper.find(".sd-msg-bad").text()).toContain("超额");
  });
});

describe("落库与撤销", () => {
  it("确认核销：收款方向传 in + 分配明细，落库后重取并通知宿主", async () => {
    mockDocs([
      docView({ id: "DOC-A" }, { unsettledCents: 60_000 }),
      docView({ id: "DOC-B" }, { unsettledCents: 40_000 }),
    ]);

    const wrapper = await mountDesk();
    await button(wrapper, "自动匹配").trigger("click");
    await button(wrapper, "确认核销").trigger("click");
    await flushPromises();

    expect(mockApi.paymentCreate).toHaveBeenCalledTimes(1);
    const [input, allocations] = mockApi.paymentCreate.mock.calls[0];
    expect(input).toMatchObject({
      direction: "in",
      amountCents: 100_000,
      voucherId: 1,
      payDate: "2026-11-26",
    });
    expect(allocations).toEqual([
      { documentId: "DOC-A", amountCents: 60_000, note: "核销台分配" },
      { documentId: "DOC-B", amountCents: 40_000, note: "核销台分配" },
    ]);
    expect(wrapper.find(".sd-msg-ok").text()).toContain("核销 1 笔");
    expect(wrapper.emitted("changed")).toBeTruthy();
    // 落库后重新取列表（状态/未结余额会变）
    expect(mockApi.documentList.mock.calls.length).toBeGreaterThan(1);
  });

  it("新建单据并核销：建单（挂本凭证）后全额核销", async () => {
    const created = docView({ id: "NEW-1", voucherId: 1, amountCents: 100_000 });
    mockApi.documentCreate.mockResolvedValue(detailOf(created) as never);

    const wrapper = await mountDesk();
    await pickBizType(wrapper, "工商业安装款");
    await button(wrapper, "新建单据并核销").trigger("click");
    await flushPromises();

    expect(mockApi.documentCreate).toHaveBeenCalledWith(
      expect.objectContaining({
        direction: "receivable",
        bizType: "工商业安装款",
        amountCents: 100_000,
        voucherId: 1,
        docDate: "2026-11-26",
      }),
    );
    expect(mockApi.paymentCreate).toHaveBeenCalledWith(expect.anything(), [
      { documentId: "NEW-1", amountCents: 100_000, note: "新建单据并核销" },
    ]);
    expect(wrapper.find(".sd-msg-ok").text()).toContain("已建单 NEW-1");
  });

  it("已核销明细列出收付款与金额，撤销调 settlement_delete（带原因）并显示回到的状态", async () => {
    const own = docView(
      { id: "OWN-2", voucherId: 1 },
      { statusCode: "settled", status: "已结清", unsettledCents: 0 },
    );
    mockDocs([own]);
    mockApi.documentGet.mockResolvedValue(
      detailOf(own, [
        {
          id: "S-9",
          documentId: "OWN-2",
          paymentId: "P-9",
          amountCents: 100_000,
          settledAt: "2026-11-26T10:00:00Z",
          note: "首款",
        },
      ]) as never,
    );
    mockApi.settlementDelete.mockResolvedValue({
      documentId: "OWN-2",
      amountCents: 100_000,
      adjCents: 0,
      settledCents: 0,
      unsettledCents: 100_000,
      status: "未结清",
      statusCode: "open",
    } as never);

    const wrapper = await mountDesk();
    expect(wrapper.text()).toContain("P-9");
    expect(wrapper.text()).toContain("¥1,000.00");

    await button(wrapper, "撤销核销").trigger("click");
    await flushPromises();

    expect(mockApi.settlementDelete).toHaveBeenCalledWith(
      "S-9",
      expect.stringContaining("核销台撤销"),
    );
    expect(wrapper.find(".sd-msg-ok").text()).toContain("已撤销核销 ¥1,000.00");
    expect(wrapper.find(".sd-msg-ok").text()).toContain("未结清");
    expect(wrapper.emitted("changed")).toBeTruthy();
  });

  it("后端报错原文透出（不吞错、不改写文案）", async () => {
    mockDocs([docView({ id: "DOC-X" })]);
    mockApi.paymentCreate.mockRejectedValue({
      code: "invalid",
      message: "核销金额超过收付款可用余额",
    } as never);

    const wrapper = await mountDesk();
    await button(wrapper, "自动匹配").trigger("click");
    await button(wrapper, "确认核销").trigger("click");
    await flushPromises();

    expect(wrapper.find(".sd-msg-bad").text()).toBe("核销金额超过收付款可用余额");
  });
});

describe("一凭证一笔收付款（唯一索引 idx_payments_voucher）", () => {
  it("本凭证已挂收付款时列出那笔款，金额输入禁用，预算取可用余额", async () => {
    // 服务端已按 voucherId 过滤，回来最多一笔（不再整表取回后本地 find）
    mockApi.paymentList.mockResolvedValue([
      paymentView({ id: "PAY-OWN", amountCents: 100_000 }),
    ] as never);
    mockDocs([docView({ id: "DOC-A" })]);

    const wrapper = await mountDesk();
    expect(mockApi.paymentList).toHaveBeenCalledWith({ voucherId: 1 });
    const note = wrapper.find(".sd-own-pay");
    expect(note.exists()).toBe(true);
    expect(note.text()).toContain("PAY-OWN");
    expect(note.text()).toContain("可用 ¥1,000.00");
    // 金额输入框禁用（款已存在，本次金额不再是新建款的金额）
    expect(wrapper.find('input[placeholder="0.00"]').attributes("disabled")).toBeDefined();
    expect(wrapper.find(".sd-balance").text()).toContain("可核销余额 ¥1,000.00");
  });

  it("已挂款时确认核销走 settlement_create（不新建 payment_create），逐条分配", async () => {
    mockApi.paymentList.mockResolvedValue([paymentView({ id: "PAY-OWN" })] as never);
    mockDocs([
      docView({ id: "DOC-A" }, { unsettledCents: 60_000 }),
      docView({ id: "DOC-B" }, { unsettledCents: 40_000 }),
    ]);

    const wrapper = await mountDesk();
    await button(wrapper, "自动匹配").trigger("click");
    await button(wrapper, "确认核销").trigger("click");
    await flushPromises();

    expect(mockApi.paymentCreate).not.toHaveBeenCalled();
    expect(mockApi.settlementCreate).toHaveBeenCalledTimes(2);
    expect(mockApi.settlementCreate).toHaveBeenNthCalledWith(1, {
      documentId: "DOC-A",
      paymentId: "PAY-OWN",
      amountCents: 60_000,
      note: "核销台分配",
    });
    expect(mockApi.settlementCreate).toHaveBeenNthCalledWith(2, {
      documentId: "DOC-B",
      paymentId: "PAY-OWN",
      amountCents: 40_000,
      note: "核销台分配",
    });
    expect(wrapper.find(".sd-msg-ok").text()).toContain("已在收付款 PAY-OWN 上核销 2 笔");
    expect(wrapper.find(".sd-msg-ok").text()).toContain("¥1,000.00");
    expect(wrapper.emitted("changed")).toBeTruthy();
  });

  it("已挂款但可用余额为 0：确认核销不发请求并提示", async () => {
    mockApi.paymentList.mockResolvedValue([
      paymentView({ id: "PAY-OWN", amountCents: 100_000 }),
    ] as never);
    mockDocs([docView({ id: "DOC-A" })]);
    // 先渲染，再把可用余额置 0（模拟那笔款已核销完）
    const wrapper = await mountDesk();
    await button(wrapper, "自动匹配").trigger("click");
    await button(wrapper, "确认核销").trigger("click");
    await flushPromises();
    expect(mockApi.settlementCreate).toHaveBeenCalledTimes(1);

    mockApi.paymentList.mockResolvedValue([
      {
        ...paymentView({ id: "PAY-OWN", voucherId: 3 }),
        allocatedCents: 100_000,
        availableCents: 0,
      } as never,
    ] as never);
    await wrapper.setProps({ voucher: voucher({ id: 3, voucherNo: "记-新" }) });
    await flushPromises();
    await button(wrapper, "确认核销").trigger("click");
    await flushPromises();
    expect(wrapper.find(".sd-msg-bad").text()).toContain("可用余额为 0");
  });

  it("已挂款时「新建单据并核销」按可用余额建单，并在那笔款上核销", async () => {
    mockApi.paymentList.mockResolvedValue([
      {
        ...paymentView({ id: "PAY-OWN" }),
        allocatedCents: 40_000,
        availableCents: 60_000,
      } as never,
    ] as never);
    const created = docView({ id: "NEW-2", voucherId: 1, amountCents: 60_000 });
    mockApi.documentCreate.mockResolvedValue(detailOf(created) as never);

    const wrapper = await mountDesk();
    await pickBizType(wrapper, "材料");
    await button(wrapper, "新建单据并核销").trigger("click");
    await flushPromises();

    expect(mockApi.documentCreate).toHaveBeenCalledWith(
      expect.objectContaining({ amountCents: 60_000, voucherId: 1 }),
    );
    expect(mockApi.paymentCreate).not.toHaveBeenCalled();
    expect(mockApi.settlementCreate).toHaveBeenCalledWith({
      documentId: "NEW-2",
      paymentId: "PAY-OWN",
      amountCents: 60_000,
      note: "新建单据并核销",
    });
  });
});

describe("调整额（adj）", () => {
  const ownAdj = () =>
    docView(
      {
        id: "OWN-ADJ",
        voucherId: 1,
        amountCents: 100_000,
        adjCents: -20_000,
        adjReason: "实收 1200 多于应收 1000",
        docDate: "2026-11-20",
        bizType: "工程款",
        note: "凭证 记-2026-11-001",
      },
      { unsettledCents: 120_000, settledCents: 0 },
    );

  it("折叠态显示当前调整额与原因（0 显示「无」）", async () => {
    const own = ownAdj();
    mockDocs([own]);
    mockApi.documentGet.mockResolvedValue(detailOf(own) as never);

    const wrapper = await mountDesk();
    expect(wrapper.find(".sd-adj-title").text()).toBe("调整额");
    expect(wrapper.find(".sd-adj-value").text()).toBe("-200.00 元");
    expect(wrapper.find(".sd-adj-reason").text()).toContain("实收 1200 多于应收 1000");
    expect(wrapper.find(".sd-adj-form").exists()).toBe(false);

    const zero = docView({ id: "OWN-0", voucherId: 1 }, { unsettledCents: 100_000 });
    mockDocs([zero]);
    mockApi.documentGet.mockResolvedValue(detailOf(zero) as never);
    const w2 = await mountDesk();
    expect(w2.find(".sd-adj-value").text()).toBe("无");
    expect(w2.find(".sd-adj-none").text()).toBe("—");
  });

  it("点「修改」展开两个输入，带当前值与两位小数", async () => {
    const own = ownAdj();
    mockDocs([own]);
    mockApi.documentGet.mockResolvedValue(detailOf(own) as never);

    const wrapper = await mountDesk();
    await button(wrapper, "修改").trigger("click");
    const input = wrapper.find(".sd-adj-input").element as HTMLInputElement;
    expect(input.value).toBe("-200.00");
    const reason = wrapper.find(".sd-adj-reason-input").element as HTMLTextAreaElement;
    expect(reason.value).toBe("实收 1200 多于应收 1000");
    expect(wrapper.text()).toContain("会改变可核销上限");
    expect(wrapper.text()).toContain("此操作会留痕");
  });

  it("调整额非 0 且原因为空：禁用保存并提示", async () => {
    const own = ownAdj();
    mockDocs([own]);
    mockApi.documentGet.mockResolvedValue(detailOf(own) as never);

    const wrapper = await mountDesk();
    await button(wrapper, "修改").trigger("click");
    await wrapper.find(".sd-adj-reason-input").setValue("   ");

    expect(wrapper.find(".sd-adj-err").text()).toBe("调整额非 0 时必须写明原因");
    const save = button(wrapper, "保存调整额");
    expect(save.attributes("disabled")).toBeDefined();
    expect(mockApi.documentUpdateAdj).not.toHaveBeenCalled();
  });

  it("保存只发 {id, adjCents, adjReason} 三个键（负向：上限变大），并刷新未结", async () => {
    const own = ownAdj();
    mockDocs([own]);
    let detail = detailOf(own);
    mockApi.documentGet.mockImplementation(() => Promise.resolve(detail as never));
    const updatedDoc = {
      ...ownAdj().document,
      adjCents: -30_000,
      adjReason: "改：实收 1300",
    };
    // 保存成功时服务端把未结算成 1300（1000 −(−300) − 0）
    const saved = detailOf({ ...ownAdj(), document: updatedDoc, unsettledCents: 130_000 });
    mockApi.documentUpdateAdj.mockResolvedValue(saved as never);

    const wrapper = await mountDesk();
    detail = saved;
    await button(wrapper, "修改").trigger("click");
    await wrapper.find(".sd-adj-input").setValue("-300");
    await wrapper.find(".sd-adj-reason-input").setValue("改：实收 1300");
    await button(wrapper, "保存调整额").trigger("click");
    await flushPromises();

    // 窄入口：精确比对（多一个字段就红——抄 23 字段回传正是 #105 的成因）
    expect(mockApi.documentUpdateAdj).toHaveBeenCalledTimes(1);
    expect(mockApi.documentUpdateAdj).toHaveBeenCalledWith({
      id: "OWN-ADJ",
      adjCents: -30_000,
      adjReason: "改：实收 1300",
    });
    const payload = mockApi.documentUpdateAdj.mock.calls[0][0];
    expect(Object.keys(payload).sort()).toEqual(["adjCents", "adjReason", "id"]);
    // 整份替换的旧接口一次都不能再被这条路径调到
    expect(mockApi.documentUpdate).not.toHaveBeenCalled();

    expect(wrapper.find(".sd-msg-ok").text()).toContain("调整额已改为 -300.00 元");
    expect(wrapper.find(".sd-msg-ok").text()).toContain("¥1,300.00");
    expect(wrapper.find(".sd-adj-form").exists()).toBe(false);
    expect(wrapper.emitted("changed")).toBeTruthy();
    // 保存后重新取详情（上限与状态徽标随之刷新）
    expect(mockApi.documentGet.mock.calls.length).toBeGreaterThan(1);
  });

  it("正向调整额（+100）保存后未结变小，同样只发三个键", async () => {
    const own = ownAdj();
    mockDocs([own]);
    let detail = detailOf(own);
    mockApi.documentGet.mockImplementation(() => Promise.resolve(detail as never));
    const updatedDoc = { ...ownAdj().document, adjCents: 10_000, adjReason: "多收 100 冲回" };
    // 保存后：1000 − 100 − 0 = 900
    const saved = detailOf({ ...ownAdj(), document: updatedDoc, unsettledCents: 90_000 });
    mockApi.documentUpdateAdj.mockResolvedValue(saved as never);

    const wrapper = await mountDesk();
    detail = saved;
    await button(wrapper, "修改").trigger("click");
    await wrapper.find(".sd-adj-input").setValue("100");
    await wrapper.find(".sd-adj-reason-input").setValue("多收 100 冲回");
    await button(wrapper, "保存调整额").trigger("click");
    await flushPromises();

    expect(mockApi.documentUpdateAdj).toHaveBeenCalledWith({
      id: "OWN-ADJ",
      adjCents: 10_000,
      adjReason: "多收 100 冲回",
    });
    expect(wrapper.find(".sd-msg-ok").text()).toContain("调整额已改为 100.00 元");
    expect(wrapper.find(".sd-msg-ok").text()).toContain("¥900.00");
  });

  it("服务层拒绝时原文透出（不吞错）", async () => {
    const own = ownAdj();
    mockDocs([own]);
    mockApi.documentGet.mockResolvedValue(detailOf(own) as never);
    mockApi.documentUpdateAdj.mockRejectedValue({
      code: "invalid",
      message: "改后上限（金额 100000 分 − 调整 30000 分）低于已核销 90000 分，请先反核销",
    } as never);

    const wrapper = await mountDesk();
    await button(wrapper, "修改").trigger("click");
    await wrapper.find(".sd-adj-input").setValue("300");
    await wrapper.find(".sd-adj-reason-input").setValue("抬高上限");
    await button(wrapper, "保存调整额").trigger("click");
    await flushPromises();

    expect(wrapper.find(".sd-msg-bad").text()).toBe(
      "改后上限（金额 100000 分 − 调整 30000 分）低于已核销 90000 分，请先反核销",
    );
    // 失败时保持展开，便于改数
    expect(wrapper.find(".sd-adj-form").exists()).toBe(true);
  });

  it("反核销后未结自动回落（上限由服务层 SUM 现算，界面只跟着刷新）", async () => {
    const settledRow = docView(
      { id: "OWN-3", voucherId: 1, amountCents: 100_000 },
      { statusCode: "settled", status: "已结清", settledCents: 100_000, unsettledCents: 0 },
    );
    const reopened = docView(
      { id: "OWN-3", voucherId: 1, amountCents: 100_000 },
      { statusCode: "open", status: "未结清", settledCents: 0, unsettledCents: 100_000 },
    );
    mockDocs([settledRow]);
    mockApi.documentGet
      .mockResolvedValueOnce(
        detailOf(settledRow, [
          {
            id: "S-3",
            documentId: "OWN-3",
            paymentId: "P-3",
            amountCents: 100_000,
            settledAt: "2026-11-26T10:00:00Z",
            note: "首款",
          },
        ]) as never,
      )
      .mockResolvedValue(detailOf(reopened) as never);
    mockDocs([reopened]);
    mockApi.settlementDelete.mockResolvedValue({
      documentId: "OWN-3",
      amountCents: 100_000,
      adjCents: 0,
      settledCents: 0,
      unsettledCents: 100_000,
      status: "未结清",
      statusCode: "open",
    } as never);

    const wrapper = await mountDesk();
    expect(wrapper.find(".sd-adj-cap").text()).toContain("未结 ¥0.00");
    await button(wrapper, "撤销核销").trigger("click");
    await flushPromises();
    expect(wrapper.find(".sd-adj-cap").text()).toContain("未结 ¥1,000.00");
  });
});

describe("按凭证取行（#110 同类残留：全表 500 条截断会误报「本凭证还没建单据」）", () => {
  it("单据超过 500 条、本凭证的行落在窗口外时，仍认出本凭证的单据", async () => {
    // 候选池 520 张，里面没有本凭证那张（模拟它被截在 500 条窗口之外）
    const pool = Array.from({ length: 520 }, (_, i) =>
      docView({ id: `BULK-${i + 1}`, docDate: "2026-11-01" }, { unsettledCents: 100_000 }),
    );
    const own = docView(
      { id: "DOC-OWN", voucherId: 1, amountCents: 100_000 },
      { unsettledCents: 20_000 },
    );
    mockApi.documentList.mockImplementation((filter?: DocumentFilter) =>
      Promise.resolve((filter?.voucherId != null ? [own] : pool) as never),
    );
    mockApi.documentGet.mockResolvedValue(detailOf(own) as never);

    const wrapper = await mountDesk();

    // 本凭证的行来自 `voucherId` 过滤，不受候选池行数影响
    expect(mockApi.documentList).toHaveBeenCalledWith({ voucherId: 1 });
    expect(wrapper.find(".sd-own").text()).toContain("单据 DOC-OWN");
    expect(wrapper.text()).not.toContain("本凭证还没建单据");
    expect(wrapper.find(".sd-adj-cap").text()).toContain("未结 ¥200.00");
    // 也没有任何一次全表截断写法（limit 不是我们下发的参数）
    for (const [filter] of mockApi.documentList.mock.calls) {
      expect(filter?.limit).toBeUndefined();
    }
  });

  it("本凭证确实没建单据时仍显示「本凭证还没建单据」", async () => {
    mockDocs([docView({ id: "OTHER" })]);
    const wrapper = await mountDesk();

    expect(mockApi.documentList).toHaveBeenCalledWith({ voucherId: 1 });
    expect(wrapper.find(".sd-own").text()).toContain("未建单据");
    expect(wrapper.text()).toContain("本凭证还没建单据，暂无核销记录");
    expect(mockApi.documentGet).not.toHaveBeenCalled();
  });

  it("核销后刷新：再次按 voucherId 取本凭证的行，不退回整表", async () => {
    const own = docView({ id: "DOC-R", voucherId: 1 }, { unsettledCents: 100_000 });
    mockApi.documentList.mockImplementation((filter?: DocumentFilter) =>
      Promise.resolve((filter?.voucherId != null ? [own] : [own]) as never),
    );
    mockApi.documentGet.mockResolvedValue(detailOf(own) as never);

    const wrapper = await mountDesk();
    await button(wrapper, "自动匹配").trigger("click");
    await button(wrapper, "确认核销").trigger("click");
    await flushPromises();

    const voucherCalls = mockApi.documentList.mock.calls.filter(
      ([filter]) => filter?.voucherId === 1,
    );
    expect(voucherCalls.length).toBeGreaterThanOrEqual(2); // 初次 + 落库后刷新
  });
});

describe("业务类型 21 值（P5-h：白名单只从后端取）", () => {
  it("字典返回 21 值 → 下拉正好 21 项（含台账新分类）", async () => {
    const wrapper = await mountDesk();
    const options = wrapper.findAll('select[data-field="biz-type"] option');
    // 21 个真实选项 + 「请选择业务类型」占位一项
    expect(options).toHaveLength(22);
    const values = options.map((o) => o.attributes("value"));
    expect(values).toContain("自持电站建设");
    expect(values).toContain("职工薪酬");
    expect(values).toContain("未分类");
    expect(values).toContain("业务费"); // 旧「业务」已改名
    expect(values).not.toContain("业务");
  });

  it("库存子类型只在方向为 stock 时出现", async () => {
    const wrapper = await mountDesk();
    expect(wrapper.find('select[data-field="sub-type"]').exists()).toBe(false);

    await wrapper.find('select[data-field="direction"]').setValue("stock");
    const sub = wrapper.find('select[data-field="sub-type"]');
    expect(sub.exists()).toBe(true);
    expect(sub.findAll("option").map((o) => o.attributes("value"))).toEqual([
      "",
      ...STOCK_SUB_TYPES_5,
    ]);
    // 库存方向没有收付款/核销动作
    expect(wrapper.findAll("button").map((b) => b.text())).toContain("新建库存单（不核销）");
    expect(wrapper.findAll("button").map((b) => b.text())).not.toContain("确认核销");

    await wrapper.find('select[data-field="direction"]').setValue("receivable");
    expect(wrapper.find('select[data-field="sub-type"]').exists()).toBe(false);
  });

  it("字典取不到 → 两个下拉都禁用、没有任何手抄项，提交被拦", async () => {
    mockApi.bizTypeList.mockRejectedValue(new Error("biz_type_list 不可用"));
    const wrapper = await mountDesk();

    const biz = wrapper.find('select[data-field="biz-type"]');
    expect(biz.attributes("disabled")).toBeDefined();
    const options = biz.findAll("option");
    expect(options).toHaveLength(1);
    expect(options[0].text()).toBe("业务类型未取到");

    await button(wrapper, "新建单据并核销").trigger("click");
    await flushPromises();
    expect(mockApi.documentCreate).not.toHaveBeenCalled();
    expect(wrapper.find(".sd-msg-bad").text()).toContain("请选择业务类型");
  });

  it("选「自持电站建设」→ 原样带给 document_create（新分类不再是死角）", async () => {
    const created = docView({ id: "NEW-INV", voucherId: 1, amountCents: 100_000 });
    mockApi.documentCreate.mockResolvedValue(detailOf(created) as never);

    const wrapper = await mountDesk();
    await pickBizType(wrapper, "自持电站建设");
    await button(wrapper, "新建单据并核销").trigger("click");
    await flushPromises();

    expect(mockApi.documentCreate).toHaveBeenCalledWith(
      expect.objectContaining({ bizType: "自持电站建设", direction: "receivable" }),
    );
    expect(wrapper.find(".sd-msg-ok").text()).toContain("已建单 NEW-INV");
  });

  it("字典带角色 → 七个 optgroup，组头用后端 roleLabels，组内顺序＝bizTypes 顺序", async () => {
    mockApi.bizTypeList.mockResolvedValue({
      bizTypes: BIZ_TYPES_21,
      stockSubTypes: STOCK_SUB_TYPES_5,
      bizTypeRoles: BIZ_TYPE_ROLES,
      roleLabels: ROLE_LABELS,
    } as never);
    const wrapper = await mountDesk();

    const groups = wrapper.findAll('select[data-field="biz-type"] optgroup');
    expect(groups).toHaveLength(7);
    expect(groups.map((g) => g.attributes("label"))).toEqual([
      "收入",
      "项目成本",
      "投资",
      "期间费用",
      "电费",
      "不进损益",
      "未分类",
    ]);
    const optionsOf = (role: string) =>
      groups
        .find((g) => g.attributes("data-role") === role)!
        .findAll("option")
        .map((o) => o.attributes("value"));
    expect(optionsOf("revenue")).toEqual(["工商业安装款", "并网款", "运维服务"]);
    expect(optionsOf("investment")).toEqual(["自持电站建设"]);
    expect(optionsOf("unclassified")).toEqual(["未分类"]);

    // 分组只是排版：21 个值一个都不能少，选项总数仍是「占位 + 21」
    const values = wrapper
      .findAll('select[data-field="biz-type"] option')
      .map((o) => o.attributes("value"))
      .filter((v): v is string => !!v);
    expect(values).toHaveLength(BIZ_TYPES_21.length);
    expect([...values].sort()).toEqual([...BIZ_TYPES_21].sort());
  });

  it("字典缺角色 → 退回平铺（0 个 optgroup），不手抄一份分组", async () => {
    const wrapper = await mountDesk();

    expect(wrapper.findAll('select[data-field="biz-type"] optgroup')).toHaveLength(0);
    const options = wrapper.findAll('select[data-field="biz-type"] option');
    expect(options[0].text()).toContain("请选择业务类型（共 21 类）");
    expect(options.slice(1).map((o) => o.text())).toEqual(BIZ_TYPES_21);
  });

  it("有角色但漏了某个业务类型 → 整体平铺（宁可平铺，不许悄悄少一个能选的值）", async () => {
    const partial: Record<string, string> = { ...BIZ_TYPE_ROLES };
    delete partial["未分类"];
    mockApi.bizTypeList.mockResolvedValue({
      bizTypes: BIZ_TYPES_21,
      stockSubTypes: STOCK_SUB_TYPES_5,
      bizTypeRoles: partial,
      roleLabels: ROLE_LABELS,
    } as never);
    const wrapper = await mountDesk();

    expect(wrapper.findAll('select[data-field="biz-type"] optgroup')).toHaveLength(0);
    expect(
      wrapper
        .findAll('select[data-field="biz-type"] option')
        .map((o) => o.attributes("value"))
        .filter((v): v is string => !!v),
    ).toHaveLength(BIZ_TYPES_21.length);
  });
});

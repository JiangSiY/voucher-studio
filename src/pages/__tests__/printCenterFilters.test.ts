// @vitest-environment jsdom
/**
 * 打印导出页批四-B：四类筛选（日期区间 / 状态多选 / 有无附件 / 是否已导出）全部走服务端，
 * 预计条数取服务端 `total`，导出把**同一份筛选**传给后端（`filter` 参数）。
 *
 * 能证什么（后端按 t45 契约 mock）：
 * - 每个筛选控件改一次，`list_vouchers` 就多带对应字段（dateFrom/dateTo、statuses、hasAttachment、
 *   noImage、exported），且**不再**下发 attachmentRequired 那种近似口径；
 * - 顶部「筛选出 N 张」显示的是服务端 `total`，不是本页 items 数；
 * - 列表不再做前端二次过滤：服务端返回什么就渲染什么（拿 legacy 的「状态不符」行验证）；
 * - 导出（Excel / PDF）把 `filter` 一起发出去，条数以服务端返回的 `voucherCount` 为准。
 * 不能证什么：真实 SQL 的筛选语义（见隔离环境联调证据）。
 */
import { beforeEach, describe, expect, it, vi } from "vitest";
import { flushPromises, mount } from "@vue/test-utils";
import { createPinia, setActivePinia } from "pinia";
import type { Voucher, VoucherListResult } from "../../api/client";
import { api } from "../../api/client";
import PrintCenterPage from "../PrintCenterPage.vue";
import { useToastStore } from "../../stores/toast";

vi.mock("../../api/client", () => ({
  api: {
    listVouchers: vi.fn(),
    exportTable: vi.fn(),
    exportPdfDaily: vi.fn(),
    openPath: vi.fn(),
    packBuild: vi.fn(),
  },
  errMsg: (e: unknown) => String(e),
}));

const mockApi = vi.mocked(api);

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

function pageOf(items: Voucher[], total = items.length): VoucherListResult {
  const meta: VoucherListResult["meta"] = {};
  for (const r of items) {
    meta[r.id] = { booked: false, batchId: null, attachmentRequired: true, docKind: "" };
  }
  return { items, total, thumbs: {}, meta };
}

/** 第一次返回 2 条、第二次返回 3 条（total 恒为 5）：验证「分页拉全 + 条数取 total」 */
function mockTotalPages(): void {
  mockApi.listVouchers.mockImplementation((async (q: { page: number }) => {
    if (q.page === 1) return pageOf([v({ id: 1 }), v({ id: 2 })], 5);
    if (q.page === 2) return pageOf([v({ id: 3 }), v({ id: 4 }), v({ id: 5 })], 5);
    return pageOf([], 5);
  }) as never);
}

function lastQuery(): Record<string, unknown> {
  const calls = mockApi.listVouchers.mock.calls;
  return calls[calls.length - 1][0] as unknown as Record<string, unknown>;
}

async function mountPage() {
  const wrapper = mount(PrintCenterPage, { attachTo: document.body });
  await flushPromises();
  return wrapper;
}

beforeEach(() => {
  setActivePinia(createPinia());
  vi.clearAllMocks();
  mockTotalPages();
});

describe("打印导出页：四类筛选", () => {
  it("四类筛选控件都在（日期区间 / 状态多选 / 有无附件 / 是否已导出）", async () => {
    const wrapper = await mountPage();
    expect(wrapper.findAll("input[type='date']")).toHaveLength(2);
    expect(wrapper.findAll("[data-status-picks] input[data-status]")).toHaveLength(4);
    expect(wrapper.find("[data-filter='attachment']").exists()).toBe(true);
    expect(wrapper.find("[data-filter='exported']").exists()).toBe(true);
  });

  it("日期区间 → dateFrom / dateTo（后端条件，前端不筛）", async () => {
    const wrapper = await mountPage();
    const dates = wrapper.findAll("input[type='date']");
    await dates[0].setValue("2026-08-01");
    await dates[1].setValue("2026-08-31");
    await flushPromises();

    expect(lastQuery().dateFrom).toBe("2026-08-01");
    expect(lastQuery().dateTo).toBe("2026-08-31");
  });

  it("状态多选 → statuses 数组（勾两个就发两个，取消勾选即移除）", async () => {
    const wrapper = await mountPage();
    await wrapper.find("input[data-status='draft']").setValue(true);
    await wrapper.find("input[data-status='reviewed']").setValue(true);
    await flushPromises();
    expect(lastQuery().statuses).toEqual(["draft", "reviewed"]);

    await wrapper.find("input[data-status='draft']").setValue(false);
    await flushPromises();
    expect(lastQuery().statuses).toEqual(["reviewed"]);
  });

  it("有无附件 → hasAttachment / noImage 二选一，不拿 attachmentRequired 近似", async () => {
    const wrapper = await mountPage();
    const sel = wrapper.find("[data-filter='attachment']");

    await sel.setValue("has");
    await flushPromises();
    expect(lastQuery().hasAttachment).toBe(true);
    expect(lastQuery().noImage).toBeUndefined();
    expect(lastQuery().attachmentRequired).toBeUndefined();

    await sel.setValue("no_image");
    await flushPromises();
    expect(lastQuery().noImage).toBe(true);
    expect(lastQuery().hasAttachment).toBeUndefined();
  });

  it("是否已导出 → exported=never|any", async () => {
    const wrapper = await mountPage();
    const sel = wrapper.find("[data-filter='exported']");

    await sel.setValue("never");
    await flushPromises();
    expect(lastQuery().exported).toBe("never");

    await sel.setValue("any");
    await flushPromises();
    expect(lastQuery().exported).toBe("any");
  });

  it("预计条数取服务端 total（分页拉全后仍显示 5，而不是已载入条数）", async () => {
    const wrapper = await mountPage();

    expect(mockApi.listVouchers).toHaveBeenCalledTimes(2);
    expect(wrapper.text()).toContain("筛选出 5 张");
    expect(wrapper.findAll(".pick-row")).toHaveLength(5);
  });

  it("列表不再做前端二次过滤：服务端返回的行原样渲染", async () => {
    // 状态筛选只要 draft，但服务端（mock）故意返回一条 archived：前端不得自行删行
    mockApi.listVouchers.mockResolvedValue(
      pageOf([v({ id: 1, status: "draft" }), v({ id: 2, status: "archived" })], 2) as never,
    );
    const wrapper = await mountPage();
    await wrapper.find("input[data-status='draft']").setValue(true);
    await flushPromises();

    expect(wrapper.findAll(".pick-row")).toHaveLength(2);
  });
});

describe("打印导出页：导出带上同一份筛选", () => {
  it("Excel：全选后 export_table 收到 filter，条数以服务端 voucherCount 为准", async () => {
    mockApi.exportTable.mockResolvedValue({
      batchNo: "EXP-1",
      voucherCount: 5,
      pdfPath: "/tmp/x.xlsx",
    } as never);
    const wrapper = await mountPage();
    await wrapper.find("input[data-status='draft']").setValue(true);
    await wrapper.find("[data-filter='exported']").setValue("never");
    await flushPromises();

    await wrapper.find("button[role='tab']:nth-of-type(2)").trigger("click");
    await wrapper.find(".action-bar button.btn:not(.btn-primary)").trigger("click"); // 全选筛选结果
    await flushPromises();
    await wrapper.find(".action-bar button.btn-primary").trigger("click");
    await flushPromises();

    const args = mockApi.exportTable.mock.calls[0] as unknown as [
      number[],
      string,
      Record<string, unknown>,
    ];
    expect(args[0]).toEqual([1, 2, 3, 4, 5]);
    expect(args[1]).toBe("xlsx");
    expect(args[2].statuses).toEqual(["draft"]);
    expect(args[2].exported).toBe("never");
    const toast = useToastStore();
    expect(toast.items.map((t) => t.text).join("\n")).toContain("5 张凭证");
  });

  it("PDF 日报：export_pdf_daily 同样收到 filter", async () => {
    mockApi.exportPdfDaily.mockResolvedValue([
      { batchNo: "D-1", voucherCount: 5, pdfPath: "/tmp/d.pdf" },
    ] as never);
    const wrapper = await mountPage();
    await wrapper.find("[data-filter='attachment']").setValue("has");
    await flushPromises();

    await wrapper.find(".action-bar button.btn:not(.btn-primary)").trigger("click"); // 全选
    await flushPromises();
    await wrapper.find(".action-bar button.btn-primary").trigger("click");
    await flushPromises();

    const args = mockApi.exportPdfDaily.mock.calls[0] as unknown as [
      number[],
      unknown,
      Record<string, unknown>,
    ];
    expect(args[0]).toHaveLength(5);
    expect(args[2].hasAttachment).toBe(true);
    const toast = useToastStore();
    expect(toast.items.map((t) => t.text).join("\n")).toContain("5 张凭证");
  });
});

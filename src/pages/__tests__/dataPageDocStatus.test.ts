// @vitest-environment jsdom
/**
 * 数据页「单据状态」列（P1 / #110）：四态徽标渲染 + 按页批量取状态。
 *
 * 能证什么：`document_status_bulk` 只问**当前页**的凭证 id（一次一条请求），返回的状态按
 * `voucherId` 落到对应行；没有单据时该列显示「—」；翻页后重新取、旧响应晚到不覆盖新页。
 * 不能证什么：状态本身怎么算（在 Rust `documents::classify`）；列顺序与 doc_kind 的边界
 * （`dataPageDocKind.test.ts` 守「服务端列 + 固定插入单据状态」）；>500 张的真实翻页
 * （在临时库 + 浏览器里走，证据见 `docs/验收基线/证据/2026-11-26-P2聚合视图/终验复跑/`）。
 */
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { flushPromises, mount } from "@vue/test-utils";
import { createPinia, setActivePinia } from "pinia";

import type { DocumentStatusBulk, DocumentStatusView, Voucher } from "../../api/client";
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
    documentStatusBulk: vi.fn(),
  },
}));

vi.mock("vue-router", () => ({
  useRoute: () => ({ query: {} }),
  useRouter: () => ({ push: vi.fn(), replace: vi.fn() }),
}));

const mockApi = vi.mocked(api);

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

/** 一条 `DocumentStatus`（bulk 返回的 map 值） */
function status(over: Partial<DocumentStatusView> = {}): DocumentStatusView {
  return {
    documentId: "DOC-2026-001",
    amountCents: 100_000,
    adjCents: 0,
    settledCents: 100_000,
    unsettledCents: 0,
    status: "已结清",
    statusCode: "settled",
    ...over,
  };
}

/** bulk 的返回：`map` 的键是字符串化的凭证 id */
function bulk(
  map: Record<number, DocumentStatusView> = {},
  missing: number[] = [],
): DocumentStatusBulk {
  const statuses: Record<string, DocumentStatusView> = {};
  for (const [id, value] of Object.entries(map)) statuses[id] = value;
  return { statuses, missing };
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

/** 单据状态列的单元格（表头 `data-col` 与列名一致） */
function statusCell(wrapper: Awaited<ReturnType<typeof mountPage>>) {
  const cell = wrapper.find('td[data-col="单据状态"]');
  expect(cell.exists(), "缺少「单据状态」列").toBe(true);
  return cell;
}

function nextPage(wrapper: Awaited<ReturnType<typeof mountPage>>) {
  const button = wrapper.findAll("button").find((b) => b.text().trim() === "下一页");
  expect(button, "缺少「下一页」按钮").toBeTruthy();
  return button!;
}

/** 按页码发不同的列表（数据页翻页会发两次 load：`goto` 与 `watch(query)` 各一次） */
function listByPage(byPage: Record<number, Voucher[]>, total = 120) {
  mockApi.listVouchers.mockImplementation(((query: { page?: number }) => {
    const page = query.page ?? 1;
    return Promise.resolve({
      items: byPage[page] ?? [],
      total,
      thumbs: {},
      meta: {},
    });
  }) as never);
}

beforeEach(() => {
  vi.clearAllMocks();
  mockApi.getVoucher.mockResolvedValue(null as never);
  mockApi.listImportBatches.mockResolvedValue([] as never);
  mockApi.docKindList.mockResolvedValue({
    kinds: [],
    requiredFields: [],
    displayColumns: [],
    namingTemplates: [],
  } as never);
  mockApi.bizFieldsBatch.mockResolvedValue({} as never);
  mockApi.documentStatusBulk.mockResolvedValue(bulk() as never);
  mockApi.listVouchers.mockResolvedValue({
    items: [voucher()],
    total: 1,
    thumbs: {},
    meta: { 1: { booked: false, batchId: null, attachmentRequired: true, docKind: "receivable" } },
  } as never);
});

afterEach(() => {
  vi.restoreAllMocks();
});

describe("单据状态列：四态徽标", () => {
  it("有单据的行按后端 statusCode 渲染四态徽标", async () => {
    mockApi.documentStatusBulk.mockResolvedValue(bulk({ 1: status() }) as never);
    const wrapper = await mountPage();
    const cell = statusCell(wrapper);
    expect(cell.text()).toBe("已结清");
    expect(cell.find(".doc-status").attributes("data-doc-status")).toBe("settled");
    expect(cell.find(".doc-status").classes()).toContain("doc-status-ok");
    expect(cell.find(".doc-status").attributes("title")).toContain("0.01 元");
  });

  it("多收待处理用危险色", async () => {
    mockApi.documentStatusBulk.mockResolvedValue(
      bulk({
        1: status({ status: "多收待处理", statusCode: "overpaid", unsettledCents: -5_000 }),
      }) as never,
    );
    const wrapper = await mountPage();
    const cell = statusCell(wrapper);
    expect(cell.text()).toBe("多收待处理");
    expect(cell.find(".doc-status").classes()).toContain("doc-status-danger");
  });

  it("待抹零用警示色", async () => {
    mockApi.documentStatusBulk.mockResolvedValue(
      bulk({
        1: status({ status: "待抹零", statusCode: "rounding", unsettledCents: 150 }),
      }) as never,
    );
    const wrapper = await mountPage();
    const cell = statusCell(wrapper);
    expect(cell.text()).toBe("待抹零");
    expect(cell.find(".doc-status").classes()).toContain("doc-status-warn");
  });
});

describe("单据状态列：按页批量取（#110）", () => {
  it("存量凭证没有单据（在 missing 里）→ 「—」，不报错也不占位成「未结清」", async () => {
    mockApi.documentStatusBulk.mockResolvedValue(bulk({}, [1]) as never);
    const wrapper = await mountPage();
    const cell = statusCell(wrapper);
    expect(cell.text()).toBe("—");
    expect(cell.find(".doc-status-none").exists()).toBe(true);
    expect(cell.text()).not.toContain("未结清");
    expect(wrapper.findAll(".data-row").length).toBe(1);
  });

  it("本页 20 行只发一条 bulk，且只带这 20 个 id", async () => {
    const list = Array.from({ length: 20 }, (_, i) => voucher({ id: i + 1 }));
    mockApi.listVouchers.mockResolvedValue({
      items: list,
      total: 20,
      thumbs: {},
      meta: {},
    } as never);
    const map: Record<number, DocumentStatusView> = {};
    for (let id = 1; id <= 20; id += 1) map[id] = status();
    mockApi.documentStatusBulk.mockResolvedValue(bulk(map) as never);

    const wrapper = await mountPage();

    expect(mockApi.documentStatusBulk).toHaveBeenCalledTimes(1);
    const ids = mockApi.documentStatusBulk.mock.calls[0][0] as number[];
    expect(ids).toEqual(Array.from({ length: 20 }, (_, i) => i + 1));
    expect(wrapper.findAll('td[data-col="单据状态"] .doc-status-ok').length).toBe(20);
  });

  it("翻页后按新一页的 id 重新取，单元格换成新页状态", async () => {
    listByPage({
      1: [voucher({ id: 1 })],
      2: [voucher({ id: 101, voucherNo: "记-2026-11-101" })],
    });
    mockApi.documentStatusBulk
      .mockResolvedValueOnce(bulk({ 1: status() }) as never)
      .mockResolvedValueOnce(
        bulk({
          101: status({
            status: "未结清",
            statusCode: "open",
            settledCents: 0,
            unsettledCents: 100_000,
          }),
        }) as never,
      );

    const wrapper = await mountPage();
    expect(statusCell(wrapper).text()).toBe("已结清");

    await nextPage(wrapper).trigger("click");
    await flushPromises();
    expect(mockApi.documentStatusBulk).toHaveBeenCalledTimes(2);
    expect(mockApi.documentStatusBulk.mock.calls[1][0]).toEqual([101]);
    expect(statusCell(wrapper).text()).toBe("未结清");
    expect(statusCell(wrapper).find(".doc-status").attributes("data-doc-status")).toBe("open");
  });

  it("旧响应晚到不覆盖新页（序号作废整包丢弃）", async () => {
    let resolveFirst: ((value: DocumentStatusBulk) => void) | null = null;
    listByPage({
      1: [voucher({ id: 1 })],
      2: [voucher({ id: 101, voucherNo: "记-2026-11-101" })],
    });
    mockApi.documentStatusBulk
      .mockImplementationOnce(
        () =>
          new Promise<DocumentStatusBulk>((resolve) => {
            resolveFirst = resolve;
          }) as never,
      )
      .mockResolvedValueOnce(
        bulk({ 101: status({ status: "未结清", statusCode: "open", settledCents: 0 }) }) as never,
      );

    const wrapper = await mountPage();
    // 第一页的请求还没回来就翻页
    expect(statusCell(wrapper).text()).toBe("—");
    await nextPage(wrapper).trigger("click");
    await flushPromises();
    expect(statusCell(wrapper).text()).toBe("未结清");

    // 第一页的响应现在才到：整包丢弃，不能把第 101 行改回「已结清」
    resolveFirst!(bulk({ 1: status() }));
    await flushPromises();
    expect(statusCell(wrapper).text()).toBe("未结清");
    expect(mockApi.documentStatusBulk).toHaveBeenCalledTimes(2);
  });

  it("bulk 失败只让这一列显示「—」，列表照常可用", async () => {
    mockApi.documentStatusBulk.mockRejectedValue(new Error("disk I/O error") as never);
    const wrapper = await mountPage();
    expect(statusCell(wrapper).text()).toBe("—");
    expect(wrapper.findAll(".data-row").length).toBe(1);
    expect(wrapper.text()).toContain("记-2026-11-001");
  });

  it("只按本页 id 批量取，一条 bulk 问完", async () => {
    await mountPage();
    expect(mockApi.documentStatusBulk).toHaveBeenCalledWith([1]);
    expect(mockApi.documentStatusBulk).toHaveBeenCalledTimes(1);
  });
});

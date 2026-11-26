// @vitest-environment jsdom
/**
 * 数据页「单据状态」列（P1）：四态徽标渲染 + 存量凭证回退「—」。
 *
 * 能证什么：`document_list` 返回的单据按 `voucherId` 落到对应行，徽标文案/`data-doc-status`
 * 取后端 `statusCode`；没有单据（或命令失败）时该列显示「—」且列表照常渲染，不整页报错。
 * 不能证什么：状态本身怎么算（在 Rust `documents::classify`）；列顺序与 doc_kind 的边界
 * （`dataPageDocKind.test.ts` 守「服务端列 + 固定插入单据状态」）。
 */
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { flushPromises, mount } from "@vue/test-utils";
import { createPinia, setActivePinia } from "pinia";

import type { DocumentView, Voucher } from "../../api/client";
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
    documentList: vi.fn(),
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
      voucherId: 1,
      sourceDocRef: "",
      note: "",
      createdAt: "2026-11-01T10:00:00Z",
      updatedAt: "2026-11-01T10:00:00Z",
      ...doc,
    },
    settledCents: 100_000,
    unsettledCents: 0,
    status: "已结清",
    statusCode: "settled",
    ...extra,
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

/** 单据状态列的单元格（表头 `data-col` 与列名一致） */
function statusCell(wrapper: Awaited<ReturnType<typeof mountPage>>) {
  const cell = wrapper.find('td[data-col="单据状态"]');
  expect(cell.exists(), "缺少「单据状态」列").toBe(true);
  return cell;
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
  mockApi.documentList.mockResolvedValue([] as never);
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

describe("单据状态列", () => {
  it("有单据的行按后端 statusCode 渲染四态徽标", async () => {
    mockApi.documentList.mockResolvedValue([docView()] as never);
    const wrapper = await mountPage();
    const cell = statusCell(wrapper);
    expect(cell.text()).toBe("已结清");
    expect(cell.find(".doc-status").attributes("data-doc-status")).toBe("settled");
    expect(cell.find(".doc-status").classes()).toContain("doc-status-ok");
    expect(cell.find(".doc-status").attributes("title")).toContain("0.01 元");
  });

  it("多收待处理用危险色", async () => {
    mockApi.documentList.mockResolvedValue([
      docView({}, { status: "多收待处理", statusCode: "overpaid", unsettledCents: -5_000 }),
    ] as never);
    const wrapper = await mountPage();
    const cell = statusCell(wrapper);
    expect(cell.text()).toBe("多收待处理");
    expect(cell.find(".doc-status").classes()).toContain("doc-status-danger");
  });

  it("待抹零用警示色", async () => {
    mockApi.documentList.mockResolvedValue([
      docView({}, { status: "待抹零", statusCode: "rounding", unsettledCents: 150 }),
    ] as never);
    const wrapper = await mountPage();
    const cell = statusCell(wrapper);
    expect(cell.text()).toBe("待抹零");
    expect(cell.find(".doc-status").classes()).toContain("doc-status-warn");
  });

  it("存量凭证没有单据 → 「—」，不报错也不占位成「未结清」", async () => {
    const wrapper = await mountPage();
    const cell = statusCell(wrapper);
    expect(cell.text()).toBe("—");
    expect(cell.find(".doc-status-none").exists()).toBe(true);
    expect(cell.text()).not.toContain("未结清");
    expect(wrapper.findAll(".data-row").length).toBe(1);
  });

  it("单据属于别的凭证（voucherId 不匹配）时不串行", async () => {
    mockApi.documentList.mockResolvedValue([docView({ voucherId: 99 })] as never);
    const wrapper = await mountPage();
    expect(statusCell(wrapper).text()).toBe("—");
  });

  it("document_list 失败只让这一列显示「—」，列表照常可用", async () => {
    mockApi.documentList.mockRejectedValue(new Error("disk I/O error") as never);
    const wrapper = await mountPage();
    expect(statusCell(wrapper).text()).toBe("—");
    expect(wrapper.findAll(".data-row").length).toBe(1);
    expect(wrapper.text()).toContain("记-2026-11-001");
  });

  it("一页只发一次 document_list（不是逐行取）", async () => {
    mockApi.documentList.mockResolvedValue([docView()] as never);
    await mountPage();
    expect(mockApi.documentList).toHaveBeenCalledTimes(1);
    expect(mockApi.documentList).toHaveBeenCalledWith({ limit: 500 });
  });
});

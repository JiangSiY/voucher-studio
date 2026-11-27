// @vitest-environment jsdom
/**
 * 数据页「复制单据模板」：**勾选行才导**（用户 2026-11-27 拍板的口径）。
 *
 * 能证什么：勾选凭证 → 用 `docStatusMap` 映射成 `document.id` 传给 `paste_render`；
 * 勾了但没挂单据的凭证跳过并如实计数；全无单据 / 未勾选时按钮禁用并说明原因；
 * 后端错误原文（超 2000 行、越界 id）原样上屏，前端不截断不改写。
 * 不能证什么：服务端怎么挑行、TSV 长什么样（在 Rust `services/paste.rs` 与其单测）。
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
    pasteRender: vi.fn(),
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
    voucherDate: "2026-11-27",
    description: "收工程款",
    counterparty: "甲方",
    amountCents: 100_000,
    status: "draft",
    tags: [],
    note: "",
    createdAt: "2026-11-27T10:00:00",
    updatedAt: "2026-11-27T10:00:00",
    ...over,
  };
}

function status(over: Partial<DocumentStatusView> = {}): DocumentStatusView {
  return {
    documentId: "doc-2026-001",
    amountCents: 100_000,
    adjCents: 0,
    settledCents: 0,
    unsettledCents: 100_000,
    status: "未结清",
    statusCode: "open",
    ...over,
  };
}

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

function button(wrapper: Awaited<ReturnType<typeof mountPage>>) {
  const btn = wrapper.find("[data-paste-copy]");
  expect(btn.exists(), "缺少「复制单据模板」按钮").toBe(true);
  return btn;
}

async function pick(wrapper: Awaited<ReturnType<typeof mountPage>>, id: number) {
  const box = wrapper.find(`[data-pick="${id}"]`);
  expect(box.exists(), `第 ${id} 行没有勾选框`).toBe(true);
  await box.setValue(true);
  await flushPromises();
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
  mockApi.listVouchers.mockResolvedValue({
    items: [voucher({ id: 1 }), voucher({ id: 2, voucherNo: "记-2026-11-002" })],
    total: 2,
    thumbs: {},
    meta: {
      1: { booked: false, batchId: null, attachmentRequired: false, docKind: "receivable" },
      2: { booked: false, batchId: null, attachmentRequired: false, docKind: "receivable" },
    },
  } as never);
  // 第 1 张有单据，第 2 张是 P1 之前的历史凭证（没有 documents 行）
  mockApi.documentStatusBulk.mockResolvedValue(bulk({ 1: status() }, [2]) as never);
  mockApi.pasteRender.mockResolvedValue({
    header: [],
    rows: [],
    rowCount: 0,
    tsv: "",
  } as never);
});

afterEach(() => {
  vi.restoreAllMocks();
});

describe("复制单据模板：勾选行才导", () => {
  it("勾两行（一行有单据、一行没有）只把有单据的 id 发出去，并如实说跳过几张", async () => {
    const wrapper = await mountPage();
    await pick(wrapper, 1);
    await pick(wrapper, 2);

    expect(button(wrapper).text()).toContain("已选 2");
    const note = wrapper.find("[data-paste-note]");
    expect(note.exists()).toBe(true);
    expect(note.text()).toBe("已跳过 1 张无单据的凭证");

    await button(wrapper).trigger("click");
    await flushPromises();

    expect(mockApi.pasteRender).toHaveBeenCalledTimes(1);
    expect(mockApi.pasteRender).toHaveBeenCalledWith({
      table: "documents",
      ids: ["doc-2026-001"],
    });
  });

  it("勾的凭证全都没有单据：按钮禁用，并说明没有可导出的单据行", async () => {
    const wrapper = await mountPage();
    await pick(wrapper, 2);

    const btn = button(wrapper);
    expect(btn.attributes("disabled")).toBeDefined();
    const block = wrapper.find("[data-paste-block]");
    expect(block.exists()).toBe(true);
    expect(block.text()).toContain("勾选的 1 张凭证都没有单据");
    expect(block.text()).toContain("状态「—」");
  });

  it("一行都没勾：按钮禁用且不发请求（不再有「无勾选导全量」这条路）", async () => {
    const wrapper = await mountPage();
    const btn = button(wrapper);
    expect(btn.text()).toContain("已选 0");
    expect(btn.attributes("disabled")).toBeDefined();
    expect(wrapper.find("[data-paste-block]").text()).toContain("先勾选要导出的凭证行");

    await btn.trigger("click");
    await flushPromises();
    expect(mockApi.pasteRender).not.toHaveBeenCalled();
  });

  it("后端拒绝（超 2000 行 / 越界 id）时照原文展示，前端不截断不改写", async () => {
    mockApi.pasteRender.mockRejectedValue(
      new Error("单次最多导出 2000 行（本次 2001 行），请先缩小范围"),
    );
    const wrapper = await mountPage();
    await pick(wrapper, 1);

    await button(wrapper).trigger("click");
    await flushPromises();

    const err = wrapper.find("[data-paste-err]");
    expect(err.exists()).toBe(true);
    expect(err.text()).toBe("单次最多导出 2000 行（本次 2001 行），请先缩小范围");
  });

  it("重新查询后旧勾选清掉，避免导出了屏幕上看不见的行", async () => {
    const wrapper = await mountPage();
    await pick(wrapper, 1);
    expect(button(wrapper).text()).toContain("已选 1");

    // 开筛选面板 → 提交查询（走 runFilter → watch(query) → load）
    await wrapper.find("[data-filter-toggle]").trigger("click");
    await flushPromises();
    await wrapper.find("form[data-filters]").trigger("submit");
    await flushPromises();

    expect(mockApi.listVouchers.mock.calls.length).toBeGreaterThan(1);
    expect(button(wrapper).text()).toContain("已选 0");
  });
});

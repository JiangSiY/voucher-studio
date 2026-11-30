// @vitest-environment jsdom
/**
 * 数据页「导入批次」行内撤销（挂账 #71）：
 * - 未选批次时按钮禁用；
 * - 选中批次后点「撤销本批次」先弹二次确认，未确认不调后端；
 * - 确认后调 undo_import_batch，提示带删除数与保留项，并清空选择、重拉批次与列表。
 */
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { flushPromises, mount } from "@vue/test-utils";
import { createPinia, setActivePinia } from "pinia";
import { api } from "../../api/client";
import { toast } from "../../stores/toast";
import DataPage from "../DataPage.vue";

vi.mock("../../api/client", () => ({
  api: {
    listVouchers: vi.fn(),
    getVoucher: vi.fn(),
    listImportBatches: vi.fn(),
    undoImportBatch: vi.fn(),
    setLedgerBooked: vi.fn(),
    docKindList: vi.fn(),
    bizFieldsBatch: vi.fn(),
    updateVoucher: vi.fn(),
  },
}));

vi.mock("vue-router", () => ({
  useRoute: () => ({ query: { view: "batches" } }),
  useRouter: () => ({ push: vi.fn(), replace: vi.fn() }),
}));

const mockApi = vi.mocked(api);

const BATCH = {
  id: 7,
  fileName: "2026-11 清单.csv",
  createdAt: "2026-11-30T02:00:00Z",
  created: 12,
};

const EMPTY = { items: [], total: 0, thumbs: {}, meta: {}, groups: [], groupKeys: [] };

beforeEach(() => {
  vi.clearAllMocks();
  mockApi.listImportBatches.mockResolvedValue([BATCH] as never);
  mockApi.listVouchers.mockResolvedValue(EMPTY as never);
  mockApi.docKindList.mockResolvedValue({ kinds: [] } as never);
  mockApi.bizFieldsBatch.mockResolvedValue({} as never);
});

afterEach(() => {
  vi.restoreAllMocks();
});

async function mountPage() {
  const pinia = createPinia();
  setActivePinia(pinia);
  const w = mount(DataPage, {
    global: { plugins: [pinia], stubs: { VoucherEditor: true } },
  });
  await flushPromises();
  return w;
}

describe("导入批次行内撤销（#71）", () => {
  it("未选批次时撤销按钮禁用", async () => {
    const w = await mountPage();
    const btn = w.findAll("button").find((b) => b.text() === "撤销本批次");
    expect(btn).toBeTruthy();
    expect(btn!.attributes("disabled")).toBeDefined();
  });

  it("选中批次后：确认前不调后端，确认后才调并回报删除与保留", async () => {
    mockApi.undoImportBatch.mockResolvedValue({
      batchId: 7,
      removed: 9,
      kept: [{ voucherNo: "JZ-0001", ledgerRef: "LS-1", reason: "已配图" }],
    } as never);
    const w = await mountPage();
    const success = vi.spyOn(toast, "success");

    await w.find(".data-batchbar select").setValue(7);
    await flushPromises();
    const btn = w.findAll("button").find((b) => b.text() === "撤销本批次")!;
    expect(btn.attributes("disabled")).toBeUndefined();
    await btn.trigger("click");
    await flushPromises();

    // 未确认前不得调后端；确认文案说清不可恢复
    expect(mockApi.undoImportBatch).not.toHaveBeenCalled();
    expect(document.body.textContent ?? "").toContain("不可恢复");

    await w.findComponent({ name: "ConfirmDialog" }).vm.$emit("confirm");
    await flushPromises();
    expect(mockApi.undoImportBatch).toHaveBeenCalledWith(7);
    expect(success).toHaveBeenCalledTimes(1);
    const msg = String(success.mock.calls[0][0]);
    expect(msg).toContain("删除 9 条");
    expect(msg).toContain("JZ-0001");
    expect(msg).toContain("已配图");
    // 撤销后清空批次选择并重拉批次下拉
    expect(mockApi.listImportBatches).toHaveBeenCalledTimes(2);
  });
});

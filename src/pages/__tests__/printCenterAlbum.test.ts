// @vitest-environment jsdom
/**
 * 打印导出页：按月中册（P7a）——先「算一下」再「生成」。
 *
 * 能证什么（后端按 t113 契约 mock）：
 * - 「算一下」只调 `album_plan`，页数/体积/张数全部取自后端回值，前端不自己算；
 * - 参数形状（month / sections / attachmentPerPage / imageQuality）就是界面上选的那些；
 * - 四段全关时「算一下」禁用并给原因，且一个请求都不发；
 * - 「同名覆盖」提示在算之前就在（不是生成完才出现），文案里不出现内部词；
 * - 生成后四个数（保存位置 / 总页数 / 实际体积 / 耗时）都上屏，且不自动打开文件夹；
 * - 失败时显示后端原文，不改写成「操作失败」。
 * 不能证什么：真实 PDF 的页数口径（见后端 album 的联调证据）。
 */
import { beforeEach, describe, expect, it, vi } from "vitest";
import { flushPromises, mount } from "@vue/test-utils";
import { createPinia, setActivePinia } from "pinia";
import type { AlbumBuilt, AlbumPlan, Voucher, VoucherListResult } from "../../api/client";
import { api } from "../../api/client";
import PrintCenterPage from "../PrintCenterPage.vue";

vi.mock("../../api/client", () => ({
  api: {
    listVouchers: vi.fn(),
    exportTable: vi.fn(),
    exportPdfDaily: vi.fn(),
    openPath: vi.fn(),
    packBuild: vi.fn(),
    albumPlan: vi.fn(),
    albumBuild: vi.fn(),
  },
  errMsg: (e: unknown) => (e instanceof Error ? e.message : String(e)),
}));

const mockApi = vi.mocked(api);

function v(over: Partial<Voucher> = {}): Voucher {
  return {
    id: 1,
    voucherNo: "记-2026-11-001",
    voucherDate: "2026-11-05",
    description: "11 月电费",
    counterparty: "供电所",
    amountCents: 123_456,
    status: "draft",
    tags: [],
    note: "",
    createdAt: "2026-11-05T10:00:00",
    updatedAt: "2026-11-05T10:00:00",
    ...over,
  } as Voucher;
}

function pageOf(items: Voucher[]): VoucherListResult {
  const meta: VoucherListResult["meta"] = {};
  for (const r of items) {
    meta[r.id] = { booked: false, batchId: null, attachmentRequired: true, docKind: "" };
  }
  return { items, total: items.length, thumbs: {}, meta };
}

function plan(over: Partial<AlbumPlan> = {}): AlbumPlan {
  return {
    month: "2026-11",
    totalPages: 48,
    sections: [{ kind: "cover", pageFrom: 1, pageTo: 1 }],
    byBizType: [],
    byParty: [],
    voucherCount: 12,
    attachmentCount: 30,
    estimatedBytes: 2_621_440,
    ...over,
  };
}

function built(over: Partial<AlbumBuilt> = {}): AlbumBuilt {
  return {
    path: "/Users/apple/Documents/VoucherStudio/export/album-2026-11.pdf",
    totalPages: 48,
    bytes: 3_145_728,
    elapsedMs: 12_345,
    ...over,
  };
}

/** 文案里空白折叠后比对，避开模板换行带来的空格差异 */
function flat(s: string): string {
  return s.replace(/\s+/g, "");
}

async function mountPage() {
  const wrapper = mount(PrintCenterPage, { attachTo: document.body });
  await flushPromises();
  return wrapper;
}

beforeEach(() => {
  setActivePinia(createPinia());
  vi.clearAllMocks();
  mockApi.listVouchers.mockResolvedValue(pageOf([v()]) as never);
  mockApi.albumPlan.mockResolvedValue(plan() as never);
  mockApi.albumBuild.mockResolvedValue(built() as never);
});

describe("打印导出页：按月中册", () => {
  it("「算一下」只调 album_plan，页数/体积/张数照后端回值显示", async () => {
    const wrapper = await mountPage();
    // 没算之前不能生成
    expect(wrapper.find("[data-album-build]").attributes("disabled")).toBeDefined();

    await wrapper.find("[data-album-plan]").trigger("click");
    await flushPromises();

    expect(mockApi.albumPlan).toHaveBeenCalledTimes(1);
    expect(mockApi.albumBuild).not.toHaveBeenCalled();
    const text = flat(wrapper.find("[data-album-estimate]").text());
    expect(text).toContain("预计48页");
    expect(text).toContain("约2.5MB");
    expect(text).toContain("凭证12张");
    expect(text).toContain("附件30张");
    // 算完才能点生成
    expect(wrapper.find("[data-album-build]").attributes("disabled")).toBeUndefined();
  });

  it("参数就是界面上选的那些：month / 四段 / 每页 4 张 / 压缩", async () => {
    const wrapper = await mountPage();
    await wrapper.find("[data-album-month]").setValue("2026-11");
    await wrapper.find("[data-album-perpage='9']").setValue();
    await wrapper.find("[data-album-quality='original']").setValue();
    await wrapper.find("[data-album-section='summary']").setValue(false);
    await wrapper.find("[data-album-plan]").trigger("click");
    await flushPromises();

    expect(mockApi.albumPlan).toHaveBeenCalledWith({
      month: "2026-11",
      sections: { cover: true, summary: false, detail: true, attachment: true },
      attachmentPerPage: 9,
      imageQuality: "original",
    });
  });

  it("四段全关：「算一下」禁用 + 说明原因，且不发任何请求", async () => {
    const wrapper = await mountPage();
    for (const key of ["cover", "summary", "detail", "attachment"]) {
      await wrapper.find(`[data-album-section='${key}']`).setValue(false);
    }
    await flushPromises();

    const btn = wrapper.find("[data-album-plan]");
    expect(btn.attributes("disabled")).toBeDefined();
    expect(flat(wrapper.find("[data-album-empty]").text())).toContain("四段至少要选一段");
    await btn.trigger("click");
    await flushPromises();
    expect(mockApi.albumPlan).not.toHaveBeenCalled();
  });

  it("「同名覆盖」提示在算之前就在，且不含内部词", async () => {
    const wrapper = await mountPage();
    const note = wrapper.find("[data-album-overwrite]");
    expect(note.exists()).toBe(true);
    expect(flat(note.text())).toContain("覆盖");
    const pageText = flat(wrapper.text());
    for (const internal of ["estimateMeasured", "estimateBasis", "album_build", "Bytes"]) {
      expect(pageText).not.toContain(internal);
    }
  });

  it("生成：四键上屏（位置/页数/体积/耗时），不自动开文件夹", async () => {
    const wrapper = await mountPage();
    await wrapper.find("[data-album-plan]").trigger("click");
    await flushPromises();
    await wrapper.find("[data-album-build]").trigger("click");
    await flushPromises();

    expect(mockApi.albumBuild).toHaveBeenCalledTimes(1);
    const text = flat(wrapper.find("[data-album-built]").text());
    expect(text).toContain("album-2026-11.pdf");
    expect(text).toContain("48页");
    expect(text).toContain("3.0MB");
    expect(text).toContain("12.3秒");
    expect(mockApi.openPath).not.toHaveBeenCalled();
  });

  it("失败时上屏后端原文", async () => {
    mockApi.albumBuild.mockRejectedValue(new Error("导出目录不可写：/tmp/x") as never);
    const wrapper = await mountPage();
    await wrapper.find("[data-album-plan]").trigger("click");
    await flushPromises();
    await wrapper.find("[data-album-build]").trigger("click");
    await flushPromises();

    expect(wrapper.find("[data-album-error]").text()).toBe("导出目录不可写：/tmp/x");
    expect(wrapper.find("[data-album-built]").exists()).toBe(false);
  });

  it("改了参数，上一次「算一下」的结果作废（要重新算）", async () => {
    const wrapper = await mountPage();
    await wrapper.find("[data-album-plan]").trigger("click");
    await flushPromises();
    expect(wrapper.find("[data-album-estimate]").exists()).toBe(true);

    await wrapper.find("[data-album-perpage='9']").setValue();
    await flushPromises();
    expect(wrapper.find("[data-album-estimate]").exists()).toBe(false);
    expect(wrapper.find("[data-album-build]").attributes("disabled")).toBeDefined();
  });

  it("空月：算完在「生成」旁边常驻一句提示，但不拦生成", async () => {
    mockApi.albumPlan.mockResolvedValue(
      plan({ totalPages: 1, voucherCount: 0, attachmentCount: 0, estimatedBytes: 3000 }) as never,
    );
    const wrapper = await mountPage();
    // 还没算，不该先吓人一跳
    expect(wrapper.find("[data-album-empty-month]").exists()).toBe(false);

    await wrapper.find("[data-album-plan]").trigger("click");
    await flushPromises();

    const hint = wrapper.find("[data-album-empty-month]");
    expect(hint.exists()).toBe(true);
    expect(flat(hint.text())).toBe("该月没有凭证，生成只会得到封面一页");
    // 提示是常驻文本，不是 toast
    expect(wrapper.find(".toast, [data-toast]").exists()).toBe(false);
    // 不擅自拦：按钮依旧可点
    const build = wrapper.find("[data-album-build]");
    expect(build.attributes("disabled")).toBeUndefined();
    await build.trigger("click");
    await flushPromises();
    expect(mockApi.albumBuild).toHaveBeenCalledTimes(1);

    // 换个月份（参数一改）→ 上一份「算一下」作废，提示跟着消失，不留残影
    await wrapper.find("[data-album-month]").setValue("2026-12");
    await flushPromises();
    expect(wrapper.find("[data-album-empty-month]").exists()).toBe(false);
  });

  it("非空月：不出现空月提示", async () => {
    const wrapper = await mountPage();
    await wrapper.find("[data-album-plan]").trigger("click");
    await flushPromises();
    expect(wrapper.find("[data-album-estimate]").exists()).toBe(true);
    expect(wrapper.find("[data-album-empty-month]").exists()).toBe(false);
  });
});

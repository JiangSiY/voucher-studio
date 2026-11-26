// @vitest-environment jsdom
import { beforeEach, describe, expect, it, vi } from "vitest";
import { flushPromises, mount } from "@vue/test-utils";
import { createPinia, setActivePinia } from "pinia";
import VoucherEditor from "../VoucherEditor.vue";
import type { FieldWarning, Voucher, VoucherDetail } from "../../../api/client";

/**
 * P4-g：凭证详情右栏显示后端 `warnings`（当前只有「期间已锁」）。
 *
 * 锁住三条口径：
 * ①文案**原文照用**后端 `message`（前端不拼第二套，避免两处措辞不一致）；
 * ②**只提示不阻断**——保存按钮的可用性与警告无关，点下去真的会发请求；
 * ③0 条时整块不渲染；多条并成**一个**提示区并标数量。
 */
const mockApi = vi.hoisted(() => ({
  listPeriodLocks: vi.fn(),
  updateVoucher: vi.fn(),
  getVoucher: vi.fn(),
  checkVoucherDuplicates: vi.fn(),
  ocrPreviewFields: vi.fn(),
}));

vi.mock("../../../api/client", () => ({ api: mockApi }));
// 本组件用 `useRouter()` 做「新建向导」跳转，与 warnings 无关——给个最小替身，
// 免得每次 mount 都刷 4 条 injection 警告把真正的问题盖住。
vi.mock("vue-router", () => ({ useRouter: () => ({ push: vi.fn() }) }));

const VOUCHER: Voucher = {
  id: 7,
  voucherNo: "PZ-0007",
  voucherDate: "2026-11-20",
  description: "收工程款",
  counterparty: "甲方",
  amountCents: 100_000,
  status: "draft",
  tags: [],
  note: "",
  createdAt: "2026-11-20T00:00:00.000Z",
  updatedAt: "2026-11-20T00:00:00.000Z",
};

const PERIOD_LOCKED: FieldWarning = {
  field: "date",
  code: "period_locked",
  message: "2026-11 已封账：凭证日期落在这个月，期间已锁，请确认。",
};

const OTHER_WARNING: FieldWarning = {
  field: "date",
  code: "period_locked",
  message: "该日期落在已导出的期间里，请确认是否需要解锁后再改。",
};

function detailOf(warnings?: FieldWarning[]): VoucherDetail {
  return {
    voucher: VOUCHER,
    attachments: [],
    snapshots: [],
    rowMeta: { booked: false, batchId: null, attachmentRequired: false },
    ...(warnings === undefined ? {} : { warnings }),
  };
}

function mountEditor(detail: VoucherDetail) {
  setActivePinia(createPinia());
  return mount(VoucherEditor, {
    props: { voucher: VOUCHER, detail },
    global: {
      stubs: {
        AttachmentPanel: true,
        LedgerFieldsPanel: true,
        OcrResultCard: true,
        SnapshotPanel: true,
        SettlementDesk: true,
        DescriptionInput: true,
      },
    },
  });
}

function warnRegion(wrapper: ReturnType<typeof mountEditor>) {
  return wrapper.find("[data-warnings]");
}

function warnLines(wrapper: ReturnType<typeof mountEditor>) {
  return wrapper.findAll("[data-warnings] .ed-warn-list li");
}

beforeEach(() => {
  mockApi.listPeriodLocks.mockResolvedValue([]);
  mockApi.updateVoucher.mockImplementation((_id: number, patch: Partial<Voucher>) =>
    Promise.resolve({ ...VOUCHER, ...patch } as Voucher),
  );
  mockApi.checkVoucherDuplicates.mockResolvedValue([]);
  mockApi.ocrPreviewFields.mockResolvedValue(null);
  mockApi.getVoucher.mockResolvedValue(detailOf());
});

describe("凭证详情右栏的 warnings（P4-g）", () => {
  it("1 条警告：渲染 1 行、文案逐字等于后端 message、不出现折叠按钮", async () => {
    const wrapper = mountEditor(detailOf([PERIOD_LOCKED]));
    await flushPromises();

    const region = warnRegion(wrapper);
    expect(region.exists()).toBe(true);
    expect(warnLines(wrapper)).toHaveLength(1);
    expect(warnLines(wrapper)[0].text()).toBe(PERIOD_LOCKED.message);
    expect(region.text()).toContain("1 条提示");
    // 单条没有折叠的必要
    expect(region.find(".ed-warn-toggle").exists()).toBe(false);
  });

  it("0 条警告：整块不渲染（warnings 为空数组或缺省都不留空白）", async () => {
    const empty = mountEditor(detailOf([]));
    await flushPromises();
    expect(warnRegion(empty).exists()).toBe(false);
    expect(empty.text()).not.toContain("条提示");

    const missing = mountEditor(detailOf());
    await flushPromises();
    expect(warnRegion(missing).exists()).toBe(false);
  });

  it("2 条警告：并成一个提示区并标数量，可收起/展开", async () => {
    const wrapper = mountEditor(detailOf([PERIOD_LOCKED, OTHER_WARNING]));
    await flushPromises();

    // 多处提示只有一个区域
    expect(wrapper.findAll("[data-warnings]")).toHaveLength(1);
    const region = warnRegion(wrapper);
    expect(region.text()).toContain("2 条提示");
    expect(warnLines(wrapper)).toHaveLength(2);
    expect(warnLines(wrapper).map((li) => li.text())).toEqual([
      PERIOD_LOCKED.message,
      OTHER_WARNING.message,
    ]);
    expect(warnLines(wrapper)[0].attributes("data-warn-code")).toBe("period_locked");

    // 收起只隐藏明细，数量与区域仍在
    const toggle = region.find(".ed-warn-toggle");
    expect(toggle.attributes("aria-expanded")).toBe("true");
    await toggle.trigger("click");
    expect(warnLines(wrapper)).toHaveLength(0);
    expect(warnRegion(wrapper).text()).toContain("2 条提示");

    await toggle.trigger("click");
    expect(warnLines(wrapper)).toHaveLength(2);
  });

  it("警告不阻断保存：有警告时改金额仍能保存，请求照发", async () => {
    const wrapper = mountEditor(detailOf([PERIOD_LOCKED]));
    await flushPromises();

    const amount = wrapper.find('input[data-field="amount"] input, [data-field="amount"] input');
    await amount.setValue("1200.00");
    await flushPromises();

    const saveBtn = wrapper
      .findAll(".ed-ops button")
      .find((b) => (b.text() ?? "").trim() === "保存");
    expect(saveBtn).toBeTruthy();
    expect(saveBtn!.attributes("disabled")).toBeUndefined();
    // 提示仍在（不是「点保存就消失」的临时条）
    expect(warnLines(wrapper)).toHaveLength(1);

    await saveBtn!.trigger("click");
    await flushPromises();
    expect(mockApi.updateVoucher).toHaveBeenCalledTimes(1);
  });
});

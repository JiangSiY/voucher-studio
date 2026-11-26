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

/**
 * P4-k：**合并**而不是二选一（终验 F2 的修正）。
 *
 * 背景：`period_locked` 与封账 callout 同源（同一张 `period_locks` 表、同一个
 * `lockedPeriod`）。P4-h 曾改成「已封账时把它滤掉」，结果它成了永远看不见的死角。
 * 现在的口径：已封账时**并进封账那一条**（追加「该日期由 OCR 识读填入…」），
 * 页面上仍然只有一条提示；未封账时它照旧独立显示在警示区；其它 code 不受影响。
 * 判据同样只用封账 callout 的 `lockedPeriod`，不另写日期比较。
 */
const LOCKED_MONTH = { period: "2026-11", lockedAt: "2026-11-30T00:00:00.000Z" };

// 后端目前只发 `period_locked`；这条用另一个 code 验「只合并该条、不一刀切」。
const OTHER_CODE_WARNING: FieldWarning = {
  field: "amount",
  code: "amount_outlier",
  message: "金额明显偏离历史区间，请确认。",
};

function lockNovember() {
  mockApi.listPeriodLocks.mockResolvedValue([LOCKED_MONTH]);
}

describe("已封账时把「期间已锁」并进封账一条（P4-k）", () => {
  it("封账 + period_locked：只有一条提示，含「OCR 识读填入」，不出现第二块", async () => {
    lockNovember();
    const wrapper = mountEditor(detailOf([PERIOD_LOCKED]));
    await flushPromises();

    // 顶部封账 callout 照旧（判据没动）
    expect(wrapper.text()).toContain("2026-11 已封账，该凭证不可修改。");
    // 合并：说明并进封账那一条，警示区不再来第二块
    const merged = wrapper.find("[data-lock-ocr]");
    expect(merged.exists()).toBe(true);
    expect(merged.text()).toContain("OCR 识读填入");
    expect(merged.text()).toContain("请核对是否应落在已封账期间");
    // 后端原文只出现一次，且同一条里
    expect(merged.text().split(PERIOD_LOCKED.message)).toHaveLength(2);
    expect(wrapper.findAll(".callout.warning")).toHaveLength(1);
    expect(warnRegion(wrapper).exists()).toBe(false);
    expect(wrapper.text()).not.toContain("条提示");
    // 界面上不出现代码字样
    expect(wrapper.text()).not.toContain("period_locked");
  });

  it("封账 + 其它 code 的警告：封账一条 + 该条一条，共两条", async () => {
    lockNovember();
    const wrapper = mountEditor(detailOf([PERIOD_LOCKED, OTHER_CODE_WARNING]));
    await flushPromises();

    expect(wrapper.findAll(".callout.warning")).toHaveLength(2);
    expect(wrapper.find("[data-lock-ocr]").text()).toContain("OCR 识读填入");
    const lines = warnLines(wrapper);
    expect(lines).toHaveLength(1);
    expect(lines[0].attributes("data-warn-code")).toBe("amount_outlier");
    expect(lines[0].text()).toBe(OTHER_CODE_WARNING.message);
    expect(warnRegion(wrapper).text()).toContain("1 条提示");
    // 封账时保存本来就被拦，这句不能再说「不影响保存」
    expect(warnRegion(wrapper).text()).toContain("保存仍受封账限制。");
    expect(warnRegion(wrapper).text()).not.toContain("不影响保存");
  });

  it("未封账 + period_locked：独立警示区一条，不并进任何封账文案", async () => {
    const wrapper = mountEditor(detailOf([PERIOD_LOCKED]));
    await flushPromises();

    expect(wrapper.text()).not.toContain("已封账，该凭证不可修改。");
    expect(wrapper.find("[data-lock-ocr]").exists()).toBe(false);
    expect(warnLines(wrapper)).toHaveLength(1);
    expect(warnLines(wrapper)[0].attributes("data-warn-code")).toBe("period_locked");
    expect(warnLines(wrapper)[0].text()).toBe(PERIOD_LOCKED.message);
    expect(warnRegion(wrapper).text()).toContain("不影响保存，请自行确认。");
  });

  it("封账但没有任何警告：不占位（没有那句 OCR 说明，也没有警示区）", async () => {
    lockNovember();
    const wrapper = mountEditor(detailOf([]));
    await flushPromises();

    expect(wrapper.text()).toContain("2026-11 已封账，该凭证不可修改。");
    expect(wrapper.find("[data-lock-ocr]").exists()).toBe(false);
    expect(warnRegion(wrapper).exists()).toBe(false);
  });
});

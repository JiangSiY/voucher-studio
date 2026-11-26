// @vitest-environment jsdom
/**
 * 电表页（P3）单测：电表清单统计、按月录读数、往来对象必填、生成单号、删除确认与后端拒绝原文。
 *
 * 守的是一条铁律：**电量 / 电费 / 分成只显示后端返回值**（`v_meter_period` 与
 * `meter_reading_upsert` 的结果），前端不乘电价、不乘倍率、不自己算分成。
 */
import { flushPromises, mount } from "@vue/test-utils";
import { beforeEach, describe, expect, it, vi } from "vitest";

import type {
  DocumentStatusView,
  MeterListItem,
  MeterPeriodRow,
  MeterReading,
  MeterReadingView,
  Party,
  ProjectMaster,
} from "../../api/client";

const mocks = vi.hoisted(() => ({
  meterList: vi.fn(),
  meterCreate: vi.fn(),
  meterUpdate: vi.fn(),
  meterDeactivate: vi.fn(),
  meterReadingList: vi.fn(),
  meterReadingUpsert: vi.fn(),
  meterReadingDelete: vi.fn(),
  meterPeriodList: vi.fn(),
  documentStatus: vi.fn(),
  partyList: vi.fn(),
  projectMasterList: vi.fn(),
}));

vi.mock("../../api/client", () => ({
  api: {
    meterList: mocks.meterList,
    meterCreate: mocks.meterCreate,
    meterUpdate: mocks.meterUpdate,
    meterDeactivate: mocks.meterDeactivate,
    meterReadingList: mocks.meterReadingList,
    meterReadingUpsert: mocks.meterReadingUpsert,
    meterReadingDelete: mocks.meterReadingDelete,
    meterPeriodList: mocks.meterPeriodList,
    documentStatus: mocks.documentStatus,
    partyList: mocks.partyList,
    projectMasterList: mocks.projectMasterList,
  },
}));

import MeterPage from "../MeterPage.vue";

const METER: MeterListItem = {
  id: "mtr-1",
  meterNo: "2026-01",
  projectCode: "GY-2026-001",
  price: 0.6,
  ratio: 1,
  readCycle: "month",
  status: "active",
  remark: "",
  createdAt: "2026-11-01T00:00:00.000Z",
  updatedAt: "2026-11-01T00:00:00.000Z",
  readingCount: 3,
  lastPeriod: "2026-11",
};

const METER_OFF: MeterListItem = {
  ...METER,
  id: "mtr-2",
  meterNo: "2026-02",
  status: "inactive",
  readingCount: 0,
  lastPeriod: null,
};

/** 计量侧一行：电量 600、电费 360.00 元、分成 144.00 元——全部来自 `v_meter_period` */
const PERIOD: MeterPeriodRow = {
  meterNo: "2026-01",
  projectCode: "GY-2026-001",
  period: "2026-11",
  prevReading: 1000,
  currReading: 1600,
  ratio: 1,
  price: 0.6,
  quantity: 600,
  amountCents: 36000,
  shareRatio: 0.4,
  shareCents: 14400,
};

const READING: MeterReading = {
  id: "rdg-1",
  meterId: "mtr-1",
  period: "2026-11",
  prevReading: 1000,
  currReading: 1600,
  priceSnapshot: 0.6,
  ratioSnapshot: 1,
  shareRatio: 0.4,
  documentId: "doc-abc123",
  voucherId: null,
  note: "",
  createdAt: "2026-11-26T00:00:00.000Z",
  updatedAt: "2026-11-26T00:00:00.000Z",
};

const VIEW: MeterReadingView = {
  reading: READING,
  quantity: 600,
  amountCents: 36000,
  shareCents: 14400,
};

/** 读数那张电费单的状态：默认按「已全额核销」——改备注必须能走通 */
const SETTLED_STATUS: DocumentStatusView = {
  documentId: "doc-abc123",
  amountCents: 36000,
  adjCents: 0,
  settledCents: 36000,
  unsettledCents: 0,
  status: "已结清",
  statusCode: "settled",
};

const PARTY: Party = {
  id: "p-1",
  code: "08-001",
  name: "蒋永辉",
  category: "08",
  categoryLabel: "职员",
  roles: ["business"],
  legacyKisCode: null,
  shortName: "",
  taxNo: "",
  contact: "",
  address: "",
  remark: "",
  status: "active",
  createdAt: "2026-11-01T00:00:00.000Z",
  updatedAt: "2026-11-01T00:00:00.000Z",
};

const PROJECT: ProjectMaster = {
  id: "prj-1",
  code: "GY-2026-001",
  name: "安国市津桓商贸有限公司",
  type: "GY",
  typeLabel: "工商业安装",
  year: 2026,
  parentCode: null,
  legacyKisCode: null,
  capacityKw: 120,
  componentSpec: "",
  shareRatio: 0.5,
  hasStorage: false,
  signDate: null,
  completeDate: null,
  contractAmountCents: null,
  address: "",
  contact: "",
  contactPhone: "",
  bizOwner: "",
  customerCode: "",
  contractNo: "",
  paymentTerms: "",
  investRatio: 100,
  gridDate: null,
  salesperson: "",
  buildTeam: "",
  archiveContract: 0,
  archiveAcceptance: 0,
  archiveInvoice: 0,
  remark: "",
  status: "active",
  createdAt: "2026-11-01T00:00:00.000Z",
  updatedAt: "2026-11-01T00:00:00.000Z",
};

function currentPeriod(): string {
  const now = new Date();
  return `${now.getFullYear()}-${String(now.getMonth() + 1).padStart(2, "0")}`;
}

function seed(over: Partial<Record<"meters" | "periods" | "readings", unknown>> = {}) {
  mocks.meterList.mockResolvedValue({ meters: over.meters ?? [METER] });
  mocks.meterPeriodList.mockResolvedValue(over.periods ?? [PERIOD]);
  mocks.meterReadingList.mockResolvedValue({ readings: over.readings ?? [READING] });
  mocks.meterReadingUpsert.mockResolvedValue(VIEW);
  mocks.meterReadingDelete.mockResolvedValue({ deleted: true, id: "rdg-1" });
  mocks.documentStatus.mockResolvedValue(SETTLED_STATUS);
  mocks.partyList.mockResolvedValue([PARTY]);
  mocks.projectMasterList.mockResolvedValue([PROJECT]);
}

async function mountPage() {
  const wrapper = mount(MeterPage);
  await flushPromises();
  return wrapper;
}

type Wrapper = Awaited<ReturnType<typeof mountPage>>;

async function fillReadings(wrapper: Wrapper, prev: string, curr: string): Promise<void> {
  await wrapper.find('input[aria-label="上期读数"]').setValue(prev);
  await wrapper.find('input[aria-label="本期读数"]').setValue(curr);
}

async function chooseParty(wrapper: Wrapper, code = "08-001"): Promise<void> {
  await wrapper.find('select[aria-label="往来对象"]').setValue(code);
}

function saveButton(wrapper: Wrapper) {
  return wrapper.findAll("button").find((b) => b.text() === "保存读数")!;
}

beforeEach(() => {
  vi.clearAllMocks();
  seed();
});

describe("电表页：清单与读数统计", () => {
  it("左栏列出电表（表号/电站/电价/倍率/已录 N 期/最近期间/状态）", async () => {
    const wrapper = await mountPage();

    expect(mocks.meterList).toHaveBeenCalledTimes(1);
    const text = wrapper.find(".mp-list").text();
    expect(text).toContain("2026-01");
    expect(text).toContain("GY-2026-001");
    expect(text).toContain("0.6 元/度");
    expect(text).toContain("3 期"); // readingCount 原样展示，前端不数
    expect(text).toContain("2026-11"); // lastPeriod
    expect(text).toContain("在用");
  });

  it("停用的表显示「停用」且不给「停用」按钮", async () => {
    seed({ meters: [METER_OFF] });
    const wrapper = await mountPage();

    expect(wrapper.find(".mp-list").text()).toContain("停用");
    const buttons = wrapper.findAll(".mp-detail button").map((b) => b.text());
    expect(buttons).not.toContain("停用");
  });
});

describe("电表页：录读数", () => {
  it("保存前就显示选中电站的分成比例（0.5 → 50.00%），不必等保存后", async () => {
    const wrapper = await mountPage();

    expect(wrapper.find(".mp-snapshot").text()).toContain("50.00%");
  });

  it("电站未设分成比例时提示「未设分成比例」，不显示 0.00% 让人误以为确定是 0", async () => {
    mocks.projectMasterList.mockResolvedValue([{ ...PROJECT, shareRatio: 0 }]);
    const wrapper = await mountPage();

    const text = wrapper.find(".mp-snapshot").text();
    expect(text).toContain("该电站未设分成比例（保存后按 0 计）");
    expect(text).not.toContain("0.00%");
  });

  it("账期默认本月，未选往来对象时保存按钮禁用并说明原因", async () => {
    const wrapper = await mountPage();

    const periodInput = wrapper.find('input[aria-label="账期"]');
    expect((periodInput.element as HTMLInputElement).value).toBe(currentPeriod());

    await fillReadings(wrapper, "1000", "1600");
    expect(saveButton(wrapper).attributes("disabled")).toBeDefined();
    expect(wrapper.text()).toContain("往来对象必填");
  });

  it("选好往来对象与读数后可提交，且提交载荷不带 price/ratio/shareRatio", async () => {
    const wrapper = await mountPage();
    await fillReadings(wrapper, "1000", "1600");
    await chooseParty(wrapper);
    await flushPromises();

    expect(saveButton(wrapper).attributes("disabled")).toBeUndefined();
    await wrapper.find(".mp-form").trigger("submit");
    await flushPromises();

    const arg = mocks.meterReadingUpsert.mock.calls[0][0] as Record<string, unknown>;
    expect(arg).toMatchObject({
      meterId: "mtr-1",
      period: currentPeriod(),
      prevReading: 1000,
      currReading: 1600,
      partyCode: "08-001",
    });
    // 快照只由电表与电站决定：前端一个都不发（后端见到会直接拒）
    expect(arg.price).toBeUndefined();
    expect(arg.ratio).toBeUndefined();
    expect(arg.shareRatio).toBeUndefined();
  });

  it("提交成功后显示生成的单据号与电量/电费/分成三值，分成处写明「只计算，不建单据」", async () => {
    mocks.meterReadingUpsert.mockResolvedValue({
      ...VIEW,
      reading: { ...READING, period: currentPeriod() },
    });
    const wrapper = await mountPage();
    await fillReadings(wrapper, "1000", "1600");
    await chooseParty(wrapper);
    await wrapper.find(".mp-form").trigger("submit");
    await flushPromises();

    const result = wrapper.find(".mp-result");
    expect(result.exists()).toBe(true);
    const text = result.text();
    expect(text).toContain("已生成电费应收单");
    expect(text).toContain("doc-abc123");
    expect(text).toContain("600"); // 电量：后端原值
    expect(text).toContain("360.00"); // 电费 36000 分
    expect(text).toContain("144.00"); // 分成 14400 分
    expect(text).toContain("只计算，不建单据");
  });

  it("后端拒绝（如电表未定价）时原样展示原文", async () => {
    mocks.meterReadingUpsert.mockRejectedValue({
      code: "invalid_args",
      message: "无效操作: 电表 2026-01 还没定价，不能录读数；请先在电表资料里填电价（元/度）",
    });
    const wrapper = await mountPage();
    await fillReadings(wrapper, "1000", "1600");
    await chooseParty(wrapper);
    await wrapper.find(".mp-form").trigger("submit");
    await flushPromises();

    const error = wrapper.find(".mp-form .mp-error");
    expect(error.exists()).toBe(true);
    expect(error.text()).toContain("还没定价");
    expect(wrapper.find(".mp-result").exists()).toBe(false);
  });
});

describe("电表页：快照与删除", () => {
  it("快照区只读显示电价与倍率，表单里没有可改电价/倍率的输入", async () => {
    const wrapper = await mountPage();

    const snapshot = wrapper.find(".mp-snapshot").text();
    expect(snapshot).toContain("0.6 元/度");
    expect(snapshot).toContain("倍率");
    expect(snapshot).toContain("快照");

    const labels = wrapper.findAll(".mp-form input").map((i) => i.attributes("aria-label"));
    expect(labels).not.toContain("电价");
    expect(labels).not.toContain("倍率");
  });

  it("删除确认框写明「未核销连单一起删 / 已核销拒删」，确认后删读数", async () => {
    const wrapper = await mountPage();
    const del = wrapper.findAll("button").find((b) => b.text() === "删除")!;
    await del.trigger("click");

    const confirm = wrapper.find(".mp-confirm");
    expect(confirm.exists()).toBe(true);
    const text = confirm.text();
    expect(text).toContain("一起删");
    expect(text).toContain("未核销");
    expect(text).toContain("已核销");
    expect(text).toContain("doc-abc123");

    const ok = confirm.findAll("button").find((b) => b.text() === "确认删除")!;
    await ok.trigger("click");
    await flushPromises();
    expect(mocks.meterReadingDelete).toHaveBeenCalledWith("rdg-1");
  });

  it("已核销被后端拒绝时，拒绝原文显示在确认框里（不改写成别的话）", async () => {
    mocks.meterReadingDelete.mockRejectedValue({
      code: "invalid_args",
      message:
        "无效操作: 电表 2026-01 的 2026-11 读数已开的电费单已核销 36000 分（360.00 元），不能删读数；请先反核销，再删读数",
    });
    const wrapper = await mountPage();
    await wrapper
      .findAll("button")
      .find((b) => b.text() === "删除")!
      .trigger("click");
    await wrapper
      .find(".mp-confirm")
      .findAll("button")
      .find((b) => b.text() === "确认删除")!
      .trigger("click");
    await flushPromises();

    const error = wrapper.find(".mp-confirm .mp-error");
    expect(error.exists()).toBe(true);
    expect(error.text()).toContain("已核销 36000 分");
    expect(error.text()).toContain("请先反核销");
    // 失败时确认框仍在（可以取消，不会静默关掉）
    expect(wrapper.find(".mp-confirm").exists()).toBe(true);
  });
});

describe("电表页：改备注（已核销的业务出口）", () => {
  async function openNoteEditor(wrapper: Wrapper) {
    await wrapper.find('button[aria-label="改 2026-11 读数的备注"]').trigger("click");
    await flushPromises();
  }

  it("只提交 note：载荷里没有读数、没有往来对象、没有三快照", async () => {
    const wrapper = await mountPage();
    await openNoteEditor(wrapper);

    const input = wrapper.find('.mp-note-editor input[aria-label="备注"]');
    expect((input.element as HTMLInputElement).value).toBe(""); // 回填的是当前备注
    await input.setValue("抄表人：张三 / 表底照片 001");

    await wrapper.find(".mp-note-editor button.btn-primary").trigger("click");
    await flushPromises();

    expect(mocks.meterReadingUpsert).toHaveBeenCalledTimes(1);
    // 严格相等：多一个字段就说明前端在替后端猜金额
    expect(mocks.meterReadingUpsert).toHaveBeenCalledWith({
      meterId: "mtr-1",
      period: "2026-11",
      note: "抄表人：张三 / 表底照片 001",
    });
    // 保存后重取读数与期间（金额三值以后端为准，不本地拼）
    expect(mocks.meterReadingList.mock.calls.length).toBeGreaterThanOrEqual(2);
    expect(wrapper.find(".mp-note-row").exists()).toBe(false);
    expect(wrapper.find(".mp-notice").text()).toContain("已保存 2026-11 读数的备注");
  });

  it("已核销行照样能点开改备注，只多一行「金额锁定」说明，且不给金额输入框", async () => {
    const wrapper = await mountPage();
    await openNoteEditor(wrapper);

    // 说明来自后端状态（documentStatus），不是前端自己判的
    expect(mocks.documentStatus).toHaveBeenCalledWith("doc-abc123");
    const locked = wrapper.find(".mp-note-locked");
    expect(locked.exists()).toBe(true);
    expect(locked.text()).toContain("已核销读数只能改备注，金额锁定");

    // 编辑器里没有金额输入（读数/电价/倍率都不许在这里改）
    const editor = wrapper.find(".mp-note-editor");
    expect(editor.findAll('input[type="number"]')).toHaveLength(0);
    expect(editor.findAll("input")).toHaveLength(1);

    // 不做前端预拦：保存按钮可用
    const save = editor.findAll("button").find((b) => b.text() === "保存备注")!;
    expect(save.attributes("disabled")).toBeUndefined();
  });

  it("后端拒绝时原文上屏、编辑器不关、本地值不被改动", async () => {
    mocks.meterReadingUpsert.mockRejectedValue({
      code: "invalid_args",
      message:
        "无效操作: 电表 2026-01 的 2026-11 读数已开的电费单已核销 36000 分（360.00 元），不能改上月/本月读数；只能改备注，金额要变请先反核销",
    });
    const wrapper = await mountPage();
    await openNoteEditor(wrapper);
    await wrapper.find('.mp-note-editor input[aria-label="备注"]').setValue("写成会被拒的样子");
    await wrapper.find(".mp-note-editor button.btn-primary").trigger("click");
    await flushPromises();

    const error = wrapper.find(".mp-note-editor .mp-error");
    expect(error.exists()).toBe(true);
    expect(error.text()).toContain("已核销 36000 分");
    expect(error.text()).toContain("只能改备注");
    // 编辑器仍开着、行内金额仍是后端原值（没有本地拼一个新数出来）
    expect(wrapper.find(".mp-note-row").exists()).toBe(true);
    expect(wrapper.find(".mp-detail .mp-table tbody tr").text()).toContain("¥360.00");
  });
});

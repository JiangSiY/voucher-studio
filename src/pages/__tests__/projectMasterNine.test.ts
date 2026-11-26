// @vitest-environment jsdom
/**
 * 主数据页 · 项目九项资料（P4-2 界面）。
 *
 * 能证什么：
 * - 九项（合同编号/付款条件/投资比例/并网日期/业务员/施工队/归档三件套）都渲染并回填服务端值；
 * - 保存走 `project_master_update`，且**载荷只带真的改过的键**——没碰的键不出现，
 *   避免界面上「只改一项」却把其余字段按空值覆盖掉；清空文本项明确发 `""`；
 * - 投资比例 0–100 与并网日期 4-2-2 两道前端校验的文案与后端一致，拦下时不发请求；
 * - 后端拒绝时显示后端原文（不美化、不吞）。
 * 不能证什么：后端列语义与审计（`services/projects.rs` 由 Rust 集成测试覆盖）。
 */
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { flushPromises, mount } from "@vue/test-utils";
import { createPinia, setActivePinia } from "pinia";
import type { Counterparty, Project, ProjectMaster } from "../../api/client";
import { api } from "../../api/client";
import { useToastStore } from "../../stores/toast";
import MasterDataPage from "../MasterDataPage.vue";

vi.mock("../../api/client", () => ({
  api: {
    counterpartyList: vi.fn(),
    counterpartyCreate: vi.fn(),
    counterpartyUpdate: vi.fn(),
    counterpartyDeactivate: vi.fn(),
    counterpartyActivate: vi.fn(),
    projectList: vi.fn(),
    projectCreate: vi.fn(),
    projectUpdate: vi.fn(),
    projectDeactivate: vi.fn(),
    projectActivate: vi.fn(),
    projectMasterList: vi.fn(),
    projectMasterUpdate: vi.fn(),
  },
}));

vi.mock("vue-router", () => ({
  useRouter: () => ({ push: vi.fn(), replace: vi.fn() }),
  useRoute: () => ({ query: {} }),
}));

const mockApi = vi.mocked(api);

const ZHANG: Counterparty = {
  id: "01-001",
  kind: "customer",
  name: "张三",
  shortName: "张三",
  taxNo: "",
  contact: "",
  remark: "",
  status: "active",
  createdAt: "2026-11-01T09:00:00",
  updatedAt: "2026-11-01T09:00:00",
};

const LEGACY_PROJECT: Project = {
  id: "GY-2026-001",
  customerKey: "01-001",
  name: "安国市津桓商贸有限公司",
  bizType: "工商业安装",
  capacityKw: 10.875,
  moduleSpec: "550W",
  signDate: "2026-03-01",
  remark: "",
  status: "active",
  createdAt: "2026-03-01T09:00:00",
  updatedAt: "2026-03-01T09:00:00",
};

/** P3 侧同一行的完整形状（九列都在这里） */
const MASTER: ProjectMaster = {
  id: "GY-2026-001",
  code: "GY-2026-001",
  name: "安国市津桓商贸有限公司",
  type: "GY",
  typeLabel: "工商业安装",
  year: 2026,
  parentCode: null,
  legacyKisCode: "1-001",
  capacityKw: 10.875,
  componentSpec: "550W",
  shareRatio: 0.5,
  hasStorage: false,
  signDate: "2026-03-01",
  completeDate: null,
  contractAmountCents: null,
  address: "",
  contact: "",
  contactPhone: "",
  bizOwner: "",
  customerCode: "01-001",
  contractNo: "H0007",
  paymentTerms: "预付 30% / 货到 60% / 验收 10%",
  investRatio: 60,
  gridDate: "2026-06-30",
  salesperson: "李四",
  buildTeam: "定襄一队",
  archiveContract: 1,
  archiveAcceptance: 0,
  archiveInvoice: 0,
  remark: "",
  status: "active",
  createdAt: "2026-03-01T09:00:00",
  updatedAt: "2026-03-01T09:00:00",
};

async function mountPage() {
  const pinia = createPinia();
  setActivePinia(pinia);
  const wrapper = mount(MasterDataPage, { global: { plugins: [pinia] } });
  await flushPromises();
  return wrapper;
}

async function openEditor() {
  const wrapper = await mountPage();
  const btn = wrapper.findAll("button").find((b) => b.text() === "九项");
  await btn!.trigger("click");
  await flushPromises();
  return wrapper;
}

/** 九项表单里的输入（按 data-p3 取，避免依赖列顺序） */
function field(wrapper: Awaited<ReturnType<typeof mountPage>>, key: string) {
  return wrapper.find(`[data-p3="${key}"]`);
}

async function submit(wrapper: Awaited<ReturnType<typeof mountPage>>) {
  await wrapper.find('form[aria-label="项目九项资料"]').trigger("submit");
  await flushPromises();
}

beforeEach(() => {
  vi.clearAllMocks();
  mockApi.counterpartyList.mockResolvedValue([ZHANG] as never);
  mockApi.projectList.mockResolvedValue([LEGACY_PROJECT] as never);
  mockApi.projectMasterList.mockResolvedValue([MASTER] as never);
  mockApi.projectMasterUpdate.mockResolvedValue(MASTER as never);
});

afterEach(() => {
  vi.restoreAllMocks();
});

describe("主数据页 · 项目九项资料", () => {
  it("九项全部渲染并回填服务端当前值", async () => {
    const wrapper = await openEditor();
    const labels = wrapper.find('form[aria-label="项目九项资料"]').text();
    for (const text of [
      "合同编号",
      "付款条件",
      "投资比例（%）",
      "并网日期",
      "业务员",
      "施工队",
      "合同已归档",
      "验收单已归档",
      "发票已归档",
    ]) {
      expect(labels).toContain(text);
    }
    expect((field(wrapper, "contract-no").element as HTMLInputElement).value).toBe("H0007");
    expect((field(wrapper, "payment-terms").element as HTMLInputElement).value).toContain(
      "预付 30%",
    );
    expect((field(wrapper, "invest-ratio").element as HTMLInputElement).value).toBe("60");
    expect((field(wrapper, "grid-date").element as HTMLInputElement).value).toBe("2026-06-30");
    expect((field(wrapper, "salesperson").element as HTMLInputElement).value).toBe("李四");
    expect((field(wrapper, "build-team").element as HTMLInputElement).value).toBe("定襄一队");
    expect((field(wrapper, "archive-contract").element as HTMLInputElement).checked).toBe(true);
    expect((field(wrapper, "archive-acceptance").element as HTMLInputElement).checked).toBe(false);
    expect((field(wrapper, "archive-invoice").element as HTMLInputElement).checked).toBe(false);
  });

  it("只改一项时，载荷只有 id 与这一项，其余键一个都不出现", async () => {
    const wrapper = await openEditor();
    await field(wrapper, "contract-no").setValue("H0008");
    await submit(wrapper);

    expect(mockApi.projectMasterUpdate).toHaveBeenCalledTimes(1);
    const payload = mockApi.projectMasterUpdate.mock.calls[0][0];
    expect(payload).toEqual({ id: "GY-2026-001", contractNo: "H0008" });
    // 反向：没动的键不得以空串/0 混进来
    for (const key of [
      "paymentTerms",
      "investRatio",
      "gridDate",
      "salesperson",
      "buildTeam",
      "archiveContract",
      "archiveAcceptance",
      "archiveInvoice",
    ]) {
      expect(key in payload).toBe(false);
    }
  });

  it("清空文本项发空串（唯一清空入口），未触碰的字段仍不出现", async () => {
    const wrapper = await openEditor();
    await field(wrapper, "payment-terms").setValue("");
    await submit(wrapper);

    const payload = mockApi.projectMasterUpdate.mock.calls[0][0];
    expect(payload).toEqual({ id: "GY-2026-001", paymentTerms: "" });
  });

  it("投资比例 0 与 100 可保存，101 被前端拦下且不发请求", async () => {
    const wrapper = await openEditor();
    await field(wrapper, "invest-ratio").setValue("0");
    await submit(wrapper);
    expect(mockApi.projectMasterUpdate.mock.calls[0][0]).toEqual({
      id: "GY-2026-001",
      investRatio: 0,
    });

    vi.clearAllMocks();
    mockApi.projectMasterList.mockResolvedValue([MASTER] as never);
    mockApi.projectMasterUpdate.mockResolvedValue({ ...MASTER, investRatio: 100 } as never);
    const w2 = await openEditor();
    await field(w2, "invest-ratio").setValue("100");
    await submit(w2);
    expect(mockApi.projectMasterUpdate.mock.calls[0][0]).toEqual({
      id: "GY-2026-001",
      investRatio: 100,
    });

    vi.clearAllMocks();
    mockApi.projectMasterList.mockResolvedValue([MASTER] as never);
    const w3 = await openEditor();
    await field(w3, "invest-ratio").setValue("101");
    await submit(w3);
    expect(field(w3, "invest-ratio").exists()).toBe(true); // 表单没关，用户改完可重试
    expect(w3.find("[data-p3-error]").text()).toContain(
      "投资比例必须在 0–100 之间（百分比），收到 101",
    );
    expect(mockApi.projectMasterUpdate).not.toHaveBeenCalled();
  });

  it("并网日期非 4-2-2 零填充被拦，文案与后端一致且不发请求", async () => {
    const wrapper = await openEditor();
    await field(wrapper, "grid-date").setValue("2026-3-1");
    await submit(wrapper);

    expect(wrapper.find("[data-p3-error]").text()).toContain(
      "并网日期「2026-3-1」格式应为 YYYY-MM-DD",
    );
    expect(mockApi.projectMasterUpdate).not.toHaveBeenCalled();

    // 形状对但日历不存在（2026-02-30）同口径拦下
    await field(wrapper, "grid-date").setValue("2026-02-30");
    await submit(wrapper);
    expect(wrapper.find("[data-p3-error]").text()).toContain(
      "并网日期「2026-02-30」格式应为 YYYY-MM-DD",
    );
    expect(mockApi.projectMasterUpdate).not.toHaveBeenCalled();
  });

  it("归档勾选往返：取消「合同已归档」发 0，勾上「验收单已归档」发 1", async () => {
    const wrapper = await openEditor();
    await field(wrapper, "archive-contract").setValue(false);
    await submit(wrapper);
    expect(mockApi.projectMasterUpdate.mock.calls[0][0]).toEqual({
      id: "GY-2026-001",
      archiveContract: 0,
    });

    vi.clearAllMocks();
    mockApi.projectMasterList.mockResolvedValue([MASTER] as never);
    const w2 = await openEditor();
    await field(w2, "archive-acceptance").setValue(true);
    await submit(w2);
    expect(mockApi.projectMasterUpdate.mock.calls[0][0]).toEqual({
      id: "GY-2026-001",
      archiveAcceptance: 1,
    });
  });

  it("后端拒绝时原样显示后端 message（不美化、不吞）", async () => {
    mockApi.projectMasterUpdate.mockRejectedValue(
      new Error("并网日期「2026-02-30」格式应为 YYYY-MM-DD"),
    );
    const wrapper = await openEditor();
    await field(wrapper, "salesperson").setValue("王五");
    await submit(wrapper);

    const toastStore = useToastStore();
    expect(toastStore.items.map((t) => t.text).join("\n")).toContain(
      "并网日期「2026-02-30」格式应为 YYYY-MM-DD",
    );
    expect(field(wrapper, "salesperson").exists()).toBe(true); // 表单不关闭
  });
});

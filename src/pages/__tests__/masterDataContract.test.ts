// @vitest-environment jsdom
/**
 * 主数据页（批一）：往来对象 + 项目的最小可用 CRUD。
 *
 * 能证什么：
 * - 两段列表用服务端数据渲染（含停用开关把 `includeInactive` 传给服务端）；
 * - 新建客户时名字先 trim 再提交，成功后表单关闭、列表重载；
 * - 后端拒绝（同名 + 空备注）时**显示后端原文**而不是前端另算一套规则，且表单不关闭
 *   （用户改完接着提交）；
 * - 停用 / 启用各调一次对应命令。
 * 不能证什么：真实后端的校验语义（`master_data.rs` 侧由 Rust 集成测试覆盖）。
 */
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { flushPromises, mount } from "@vue/test-utils";
import { createPinia, setActivePinia } from "pinia";
import type { Counterparty, Project } from "../../api/client";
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
  },
}));

vi.mock("vue-router", () => ({
  useRouter: () => ({ push: vi.fn(), replace: vi.fn() }),
  useRoute: () => ({ query: {} }),
}));

const mockApi = vi.mocked(api);

const ZHANG: Counterparty = {
  id: "cp-zhang-0001",
  kind: "customer",
  name: "张三",
  shortName: "张三",
  taxNo: "",
  contact: "138****0000",
  remark: "",
  status: "active",
  createdAt: "2026-11-01T09:00:00",
  updatedAt: "2026-11-01T09:00:00",
};

const PROJECT: Project = {
  id: "prj-0001",
  customerKey: "cp-zhang-0001",
  name: "张帅-585kW-自投电站",
  bizType: "自投",
  capacityKw: 585,
  moduleSpec: "550W",
  signDate: "2026-09-12",
  remark: "",
  status: "active",
  createdAt: "2026-09-12T09:00:00",
  updatedAt: "2026-09-12T09:00:00",
};

async function mountPage() {
  const pinia = createPinia();
  setActivePinia(pinia);
  const wrapper = mount(MasterDataPage, { global: { plugins: [pinia] } });
  await flushPromises();
  return wrapper;
}

beforeEach(() => {
  vi.clearAllMocks();
  mockApi.counterpartyList.mockResolvedValue([ZHANG] as never);
  mockApi.projectList.mockResolvedValue([PROJECT] as never);
  mockApi.counterpartyCreate.mockResolvedValue({ ...ZHANG, id: "cp-lisi-0002" } as never);
  mockApi.counterpartyActivate.mockResolvedValue(undefined as never);
  mockApi.counterpartyDeactivate.mockResolvedValue(undefined as never);
  mockApi.projectActivate.mockResolvedValue(undefined as never);
  mockApi.projectDeactivate.mockResolvedValue(undefined as never);
});

afterEach(() => {
  vi.restoreAllMocks();
});

describe("主数据页", () => {
  it("两段列表都用服务端数据渲染，默认只取启用项", async () => {
    const wrapper = await mountPage();
    const text = wrapper.text();
    expect(text).toContain("张三");
    expect(text).toContain("张帅-585kW-自投电站");
    expect(text).toContain("585");
    expect(mockApi.counterpartyList).toHaveBeenCalledWith({ includeInactive: false });
    expect(mockApi.projectList).toHaveBeenCalledWith({ includeInactive: false });
  });

  it("勾「显示已停用」把 includeInactive 传给服务端（不在前端过滤）", async () => {
    const wrapper = await mountPage();
    await wrapper.find(".md-switch input").setValue(true);
    await flushPromises();
    expect(mockApi.counterpartyList).toHaveBeenCalledWith({ includeInactive: true });
    expect(mockApi.projectList).toHaveBeenCalledWith({ includeInactive: true });
  });

  it("新建客户：名字先 trim 再提交，成功后关表单并重载列表", async () => {
    const wrapper = await mountPage();
    const createCustomer = wrapper.findAll("button").find((b) => b.text().includes("新建客户"));
    await createCustomer!.trigger("click");
    await flushPromises();

    const nameInput = wrapper.find('input[placeholder="如：张三 / 某某电气"]');
    await nameInput.setValue("  李四  ");
    await wrapper.find("form.md-form").trigger("submit");
    await flushPromises();

    expect(mockApi.counterpartyCreate).toHaveBeenCalledTimes(1);
    const payload = mockApi.counterpartyCreate.mock.calls[0][0];
    expect(payload.kind).toBe("customer");
    expect(payload.name).toBe("李四");
    // 成功 → 表单关闭 + 重新拉列表（第一次是挂载时）
    expect(wrapper.find('input[placeholder="如：张三 / 某某电气"]').exists()).toBe(false);
    expect(mockApi.counterpartyList).toHaveBeenCalledTimes(2);
  });

  it("后端拒绝同名空备注时，原样显示后端 message 且表单不关闭", async () => {
    mockApi.counterpartyCreate.mockRejectedValue(
      new Error("客户「张三」已存在；同名允许，但必须填写备注以区分"),
    );
    const wrapper = await mountPage();
    const createCustomer = wrapper.findAll("button").find((b) => b.text().includes("新建客户"));
    await createCustomer!.trigger("click");
    await flushPromises();
    await wrapper.find('input[placeholder="如：张三 / 某某电气"]').setValue("张三");
    await wrapper.find("form.md-form").trigger("submit");
    await flushPromises();

    const toastStore = useToastStore();
    expect(toastStore.items.map((t) => t.text).join("\n")).toContain(
      "同名允许，但必须填写备注以区分",
    );
    // 表单还在，用户补备注即可重试
    expect(wrapper.find('input[placeholder="如：张三 / 某某电气"]').exists()).toBe(true);
    expect(mockApi.counterpartyList).toHaveBeenCalledTimes(1);
  });

  it("停用项仍在表里显示原名，但不出现在「新建项目」的客户下拉里", async () => {
    mockApi.counterpartyList.mockResolvedValue([{ ...ZHANG, status: "inactive" }] as never);
    const wrapper = await mountPage();
    await wrapper.find(".md-switch input").setValue(true);
    await flushPromises();
    // 表格里还看得见（历史单据仍显示原名）
    expect(wrapper.text()).toContain("张三");

    const newProject = wrapper.findAll("button").find((b) => b.text().includes("新建项目"));
    await newProject!.trigger("click");
    await flushPromises();
    const options = wrapper.findAll("form.md-form select option").map((o) => o.text());
    expect(options).toContain("请选择客户");
    expect(options).not.toContain("张三");
  });

  it("项目重名只提示「会进每周巡检」，不在前端阻止提交", async () => {
    mockApi.projectCreate.mockResolvedValue({ ...PROJECT, id: "prj-dup" } as never);
    const wrapper = await mountPage();
    const newProject = wrapper.findAll("button").find((b) => b.text().includes("新建项目"));
    await newProject!.trigger("click");
    await flushPromises();
    expect(wrapper.find("[data-dup-hint]").text()).toContain("每周巡检");

    await wrapper.find('input[placeholder="如：张帅-585kW-自投电站"]').setValue(PROJECT.name);
    await wrapper.find("form.md-form select").setValue("cp-zhang-0001");
    await wrapper.find("form.md-form").trigger("submit");
    await flushPromises();
    expect(mockApi.projectCreate).toHaveBeenCalledTimes(1);
  });

  it("停用 / 启用各调一次对应命令", async () => {
    const wrapper = await mountPage();
    const toggle = wrapper.findAll("button").find((b) => b.text() === "停用");
    await toggle!.trigger("click");
    await flushPromises();
    expect(mockApi.counterpartyDeactivate).toHaveBeenCalledWith("cp-zhang-0001");

    mockApi.counterpartyList.mockResolvedValue([{ ...ZHANG, status: "inactive" }] as never);
    const wrapper2 = await mountPage();
    const activate = wrapper2.findAll("button").find((b) => b.text() === "启用");
    await activate!.trigger("click");
    await flushPromises();
    expect(mockApi.counterpartyActivate).toHaveBeenCalledWith("cp-zhang-0001");
  });
});

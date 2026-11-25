// @vitest-environment jsdom
/**
 * 台账字段面板（批一）：doc_kind 标签 · 必填闸门 · 附件名预览。
 *
 * 能证什么：
 * - 归档名预览**原样显示后端 `archiveName`**（前端不拼串：这里给的是一段无法本地生成的
 *   字符串，若前端自己按 `{yyMMdd}-{项目简称}-H{四位}` 拼就绝不可能等于它）；
 * - 后端算不出名字（`archiveError`）时显示后端原因；
 * - 必填提示一次列全后端 `missing` 里的中文字段名（不逐条弹、不前端另算）；
 * - doc_kind 标签：空串 → 「未分类」（旧「仓库」不被当成应付），有值 → 服务端展示名。
 */
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { flushPromises, mount } from "@vue/test-utils";
import { createPinia, setActivePinia } from "pinia";
import type { BizDetail } from "../../../api/client";
import { api } from "../../../api/client";
import LedgerFieldsPanel from "../LedgerFieldsPanel.vue";

vi.mock("../../../api/client", () => ({
  api: {
    getBizFields: vi.fn(),
    docKindList: vi.fn(),
    glListCategoryMaps: vi.fn(),
  },
}));

const mockApi = vi.mocked(api);

function detail(over: Partial<BizDetail> = {}): BizDetail {
  return {
    voucherId: 1,
    docKind: "contract",
    // 后端常量里合同类的命名模板产物；故意带一位前端不可能猜到的序号
    archiveName: "260912-张帅-585kW-自投电站-H0007",
    archiveError: "",
    missing: [],
    fields: {
      docType: "合同",
      category: "",
      bizDomain: "",
      flowDir: "",
      account: "",
      ticketType: "",
      invoiceNo: "",
      invoiceDate: null,
      projectKey: "",
      projectName: "",
      counterpartyKey: "",
      materialName: "",
      materialQty: null,
      materialUnit: "",
      meterNo: "",
      meterMonth: "",
      archiveName: "",
      sourceDocRef: "",
      glBatch: "",
      glBookedAt: null,
      glVoucherDate: null,
      glVoucherNo: "",
    },
    ...over,
  } as BizDetail;
}

async function mountPanel() {
  const pinia = createPinia();
  setActivePinia(pinia);
  const wrapper = mount(LedgerFieldsPanel, {
    props: { voucherId: 1 },
    global: { plugins: [pinia] },
  });
  await flushPromises();
  // 面板默认收起（点标题展开）；预览与必填提示都在 body 里
  if (!wrapper.find(".lf-archive").exists()) {
    await wrapper.find(".lf-toggle").trigger("click");
    await flushPromises();
  }
  return wrapper;
}

beforeEach(() => {
  vi.clearAllMocks();
  mockApi.docKindList.mockResolvedValue({
    kinds: [
      { code: "contract", display: "合同" },
      { code: "payable", display: "应付" },
    ],
    requiredFields: [],
    displayColumns: [],
    namingTemplates: [],
  } as never);
  mockApi.glListCategoryMaps.mockResolvedValue([] as never);
  mockApi.getBizFields.mockResolvedValue(detail() as never);
});

afterEach(() => {
  vi.restoreAllMocks();
});

describe("台账字段面板", () => {
  it("归档名预览原样显示后端 archiveName（前端不拼串）", async () => {
    const wrapper = await mountPanel();
    expect(wrapper.find(".lf-archive").text()).toBe("260912-张帅-585kW-自投电站-H0007");
  });

  it("收起态也露出归档名（不再藏在折叠里）", async () => {
    const pinia = createPinia();
    setActivePinia(pinia);
    const wrapper = mount(LedgerFieldsPanel, {
      props: { voucherId: 1 },
      global: { plugins: [pinia] },
    });
    await flushPromises();
    // 不点展开，只看收起态的摘要行
    expect(wrapper.find(".lf-archive").exists()).toBe(false);
    expect(wrapper.find("[data-archive-summary]").text()).toContain(
      "260912-张帅-585kW-自投电站-H0007",
    );
  });

  it("算不出名字时给人话，后端原文降为次要说明", async () => {
    mockApi.getBizFields.mockResolvedValue(
      detail({
        archiveName: "",
        archiveError: "无效操作: 单据类型「」没有对应的归档名公式",
        docKind: "",
      }) as never,
    );
    const wrapper = await mountPanel();
    // 主行不再直接怼后端技术串
    expect(wrapper.find(".lf-archive").text()).toBe("当前单据类型还算不出归档名");
    expect(wrapper.find(".lf-archive").attributes("title")).toContain("没有对应的归档名公式");
    // 原文仍可查
    expect(wrapper.find("[data-archive-error]").text()).toContain("没有对应的归档名公式");
  });

  it("单据类型未选时提示「先选单据类型」", async () => {
    mockApi.getBizFields.mockResolvedValue(
      detail({
        archiveName: "",
        archiveError: "无效操作: 单据类型「」没有对应的归档名公式",
        docKind: "",
        fields: { ...detail().fields, docType: "" },
      }) as never,
    );
    const wrapper = await mountPanel();
    expect(wrapper.find(".lf-archive").text()).toContain("先选单据类型");
  });

  it("必填提示一次列全后端 missing 的中文字段名", async () => {
    mockApi.getBizFields.mockResolvedValue(
      detail({ missing: ["对方", "电费月度（电费单必填）", "金额"], docKind: "utility" }) as never,
    );
    const wrapper = await mountPanel();
    const hint = wrapper.find("[data-missing]").text();
    expect(hint).toContain("对方");
    expect(hint).toContain("电费月度（电费单必填）");
    expect(hint).toContain("金额");
    expect(wrapper.text()).toContain("3 项待补");
  });

  it("doc_kind 标签：有值取服务端展示名；空串（旧「仓库」等）显示未分类", async () => {
    const wrapper = await mountPanel();
    expect(wrapper.find("[data-doc-kind]").text()).toBe("合同");

    mockApi.getBizFields.mockResolvedValue(detail({ docKind: "" }) as never);
    const wrapper2 = await mountPanel();
    expect(wrapper2.find("[data-doc-kind]").text()).toBe("未分类");
  });
});

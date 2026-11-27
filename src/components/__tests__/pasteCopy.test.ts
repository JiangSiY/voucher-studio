// @vitest-environment jsdom
/**
 * 「复制台账模板」按钮（数据页 T1 / 核算页 T2 共用）。
 *
 * 能证什么：命令入参只带调用方给的 `ids`（勾选行）、成功时剪贴板拿到**原样的 TSV**、`problems` 非空时
 * 整批不导出（只列前 5 条、不写剪贴板、不给半截文本）、剪贴板不可用时退化成可全选文本框。
 * 不能证什么：模板内容本身（列序 / 分类映射 / 脏数据判定）在 Rust `services::paste` 与
 * 命令层用例里，这里 mock 掉 api 只验接线与文案。
 */
import { beforeEach, describe, expect, it, vi } from "vitest";
import { flushPromises, mount } from "@vue/test-utils";

import PasteCopyButton from "../PasteCopyButton.vue";
import { PASTE_MAX_PROBLEMS_SHOWN } from "../../composables/pasteTemplate";

const mockApi = vi.hoisted(() => ({
  pasteRender: vi.fn(),
}));

vi.mock("../../api/client", () => ({ api: mockApi }));

const TSV = "2026-11-27\t应收\t安国市津桓商贸有限公司\t1000.00";

function render(problems?: unknown) {
  mockApi.pasteRender.mockResolvedValue(
    problems
      ? { header: [], rows: [], rowCount: 0, problems }
      : { header: ["日期", "类型"], rows: [["2026-11-27", "应收"]], rowCount: 1, tsv: TSV },
  );
}

/** 勾选两行的范围（P5-j 起按钮只认勾选行：没有 ids 就不发请求） */
const IDS = ["doc-2026-001", "doc-2026-002"];

async function mountBtn() {
  const wrapper = mount(PasteCopyButton, {
    props: { table: "documents", label: "复制单据模板（已选 2）", ids: IDS },
  });
  await flushPromises();
  return wrapper;
}

async function clickCopy(wrapper: Awaited<ReturnType<typeof mountBtn>>) {
  await wrapper.find("[data-paste-copy]").trigger("click");
  await flushPromises();
}

beforeEach(() => {
  vi.clearAllMocks();
  render();
});

describe("复制台账模板", () => {
  it("成功：只传 table，剪贴板拿到原样 TSV，提示已复制几行", async () => {
    const writeText = vi.fn().mockResolvedValue(undefined);
    vi.stubGlobal("navigator", { clipboard: { writeText } });
    const wrapper = await mountBtn();

    await clickCopy(wrapper);

    expect(mockApi.pasteRender).toHaveBeenCalledWith({
      table: "documents",
      ids: IDS,
    });
    expect(writeText).toHaveBeenCalledWith(TSV);
    expect(wrapper.find("[data-paste-ok]").text()).toBe("已复制 1 行，去台账粘贴");
    expect(wrapper.find("[data-paste-err]").exists()).toBe(false);
    expect(wrapper.find("[data-paste-tsv]").exists()).toBe(false);
    vi.unstubAllGlobals();
  });

  it("problems 非空：整批未导出，只列前 5 条，写剪贴板一次都不发生", async () => {
    const writeText = vi.fn().mockResolvedValue(undefined);
    vi.stubGlobal("navigator", { clipboard: { writeText } });
    const problems = Array.from({ length: 7 }, (_, i) => ({
      row: i + 2,
      column: "金额",
      message: "不是数字",
    }));
    render(problems);
    const wrapper = await mountBtn();

    await clickCopy(wrapper);

    const err = wrapper.find("[data-paste-err]").text();
    expect(err).toContain("7 处问题，整批未导出");
    expect(err).toContain("改完再复制");
    const items = wrapper.findAll("[data-paste-problems] li");
    expect(items).toHaveLength(PASTE_MAX_PROBLEMS_SHOWN);
    expect(items[0].text()).toBe("第 2 行「金额」：不是数字");
    expect(wrapper.find("[data-paste-panel]").text()).toContain("另有 2 处问题未列出");
    expect(writeText).not.toHaveBeenCalled();
    expect(wrapper.find("[data-paste-tsv]").exists()).toBe(false);
    vi.unstubAllGlobals();
  });

  it("剪贴板不可用（非安全上下文）：退化成只读全选文本框，内容与 TSV 一致", async () => {
    vi.stubGlobal("navigator", {});
    const wrapper = await mountBtn();

    await clickCopy(wrapper);

    const box = wrapper.find("[data-paste-tsv]");
    expect(box.exists()).toBe(true);
    expect((box.element as HTMLTextAreaElement).value).toBe(TSV);
    expect((box.element as HTMLTextAreaElement).readOnly).toBe(true);
    expect(wrapper.find("[data-paste-ok]").text()).toContain("不能直接写剪贴板");
    expect(wrapper.find("[data-paste-select]").exists()).toBe(true);
    vi.unstubAllGlobals();
  });

  it("写剪贴板被拒（用户不授权）也走文本框兜底，不吞掉数据", async () => {
    const writeText = vi.fn().mockRejectedValue(new Error("NotAllowedError"));
    vi.stubGlobal("navigator", { clipboard: { writeText } });
    const wrapper = await mountBtn();

    await clickCopy(wrapper);

    expect(writeText).toHaveBeenCalledWith(TSV);
    expect((wrapper.find("[data-paste-tsv]").element as HTMLTextAreaElement).value).toBe(TSV);
    vi.unstubAllGlobals();
  });

  it("改了勾选范围：上一批的结果面板清掉，不冒充当前这批", async () => {
    const writeText = vi.fn().mockResolvedValue(undefined);
    vi.stubGlobal("navigator", { clipboard: { writeText } });
    const wrapper = await mountBtn();
    await clickCopy(wrapper);
    expect(wrapper.find("[data-paste-ok]").exists()).toBe(true);

    await wrapper.setProps({ ids: ["doc-2026-009"] });
    await flushPromises();
    expect(wrapper.find("[data-paste-panel]").exists()).toBe(false);
    expect(wrapper.find("[data-paste-ok]").exists()).toBe(false);
    vi.unstubAllGlobals();
  });

  it("没有任何可粘贴的行：说清楚原因，不写一个空串进剪贴板", async () => {
    const writeText = vi.fn().mockResolvedValue(undefined);
    vi.stubGlobal("navigator", { clipboard: { writeText } });
    mockApi.pasteRender.mockResolvedValue({
      header: [],
      rows: [],
      rowCount: 0,
      tsv: "",
    });
    const wrapper = await mountBtn();

    await clickCopy(wrapper);

    expect(wrapper.find("[data-paste-err]").text()).toContain("没有可粘贴的行");
    expect(writeText).not.toHaveBeenCalled();
    vi.unstubAllGlobals();
  });
});

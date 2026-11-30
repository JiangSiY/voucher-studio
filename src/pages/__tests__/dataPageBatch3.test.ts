// @vitest-environment jsdom
/**
 * 数据页批三：筛选增强 / 列显隐 / 列头排序 / 单元格内编辑 / 分组（+ 一页一次 biz_fields_batch）。
 *
 * 能证什么（全部按 t40 契约 mock 后端，除「已联调」标注外不碰真服务）：
 * - 筛选条件只作**查询参数**下发（日期/金额区间换算成分/对方/关键字/导出/附件），
 *   条数取服务端 `total`，前端不筛不数；
 * - 列显隐只改内存数组，重新挂载即复原（不落 localStorage、不上后端）；
 * - 列头点击是「升序 → 降序 → 取消」三态，只改 `sort` 参数；DOM 行序 == 服务端返回行序；
 * - 单元格内编辑双击进入、失焦提交：金额非法就地回滚并提示、改日期重算必填闸门、
 *   保存失败回滚并透出后端原文案；
 * - 分组用服务端 `groups`/`groupKeys` 渲染组头，跨页延续的组不重复组头，
 *   折叠只影响显示（不重新请求、不改 `total`）；
 * - 「待入账」= `booked:false + hasAttachment:true` 两条服务端条件，前端不再按
 *   thumbs/booked 剔除当前页（t44 补口），故渲染行数 == 该页 items 数、条数 == `total`。
 * 不能证什么：真实 SQL 的分组/排序语义（见 t40 的 EXPLAIN 证据与隔离环境联调）。
 */
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { flushPromises, mount } from "@vue/test-utils";
import { createPinia, setActivePinia } from "pinia";
import type { Voucher, VoucherListResult } from "../../api/client";
import { api } from "../../api/client";
import { useToastStore } from "../../stores/toast";
import DataPage from "../DataPage.vue";

vi.mock("../../api/client", () => ({
  api: {
    listVouchers: vi.fn(),
    getVoucher: vi.fn(),
    listImportBatches: vi.fn(),
    setLedgerBooked: vi.fn(),
    docKindList: vi.fn(),
    bizFieldsBatch: vi.fn(),
    updateVoucher: vi.fn(),
  },
}));

vi.mock("vue-router", () => ({
  useRoute: () => ({ query: {} }),
  useRouter: () => ({ push: vi.fn(), replace: vi.fn() }),
}));

const mockApi = vi.mocked(api);

const DOC_KINDS = {
  kinds: [
    { code: "receivable", display: "应收" },
    { code: "payable", display: "应付" },
    { code: "utility", display: "电费" },
  ],
  requiredFields: [{ code: "utility", fields: ["凭证日期", "金额", "电表号"] }],
  displayColumns: [],
  namingTemplates: [],
};

function v(over: Partial<Voucher> = {}): Voucher {
  return {
    id: 1,
    voucherNo: "记-2026-08-020",
    voucherDate: "2026-08-05",
    description: "8 月电费",
    counterparty: "供电所",
    amountCents: 123_456,
    status: "draft",
    tags: [],
    note: "",
    createdAt: "2026-08-05T10:00:00",
    updatedAt: "2026-08-05T10:00:00",
    ...over,
  } as Voucher;
}

function plain(items: Voucher[], total = items.length): VoucherListResult {
  const meta: VoucherListResult["meta"] = {};
  for (const r of items) {
    meta[r.id] = { booked: false, batchId: null, attachmentRequired: true, docKind: "" };
  }
  return { items, total, thumbs: {}, meta };
}

/** 一页 3 行、两组（应收 2 行 + 未分类 1 行），组内条数取跨页总数 */
function grouped(): VoucherListResult {
  const items = [v({ id: 1 }), v({ id: 2, voucherNo: "记-2026-08-021" }), v({ id: 3 })];
  const base = plain(items, 7);
  return {
    ...base,
    groups: [
      { key: "receivable", count: 5 },
      { key: "", count: 2 },
    ],
    groupKeys: { "1": "receivable", "2": "receivable", "3": "" },
    groupTotal: 2,
  };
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

function lastQuery() {
  const calls = mockApi.listVouchers.mock.calls;
  return calls[calls.length - 1][0];
}

function headers(wrapper: Awaited<ReturnType<typeof mountPage>>): string[] {
  return wrapper.findAll("th[data-col]").map((th) => th.attributes("data-col") ?? "");
}

function headLabels(wrapper: Awaited<ReturnType<typeof mountPage>>): string[] {
  return wrapper.findAll(".data-group .data-group-label").map((n) => n.text());
}

beforeEach(() => {
  vi.clearAllMocks();
  mockApi.getVoucher.mockResolvedValue(null as never);
  mockApi.listImportBatches.mockResolvedValue([]);
  mockApi.docKindList.mockResolvedValue(DOC_KINDS as never);
  mockApi.bizFieldsBatch.mockResolvedValue({} as never);
  mockApi.listVouchers.mockResolvedValue(plain([v()]) as never);
});

afterEach(() => {
  vi.restoreAllMocks();
});

describe("筛选增强：条件只下发后端", () => {
  it("日期/金额/对方/关键字/导出/附件都进查询参数，条数用服务端 total", async () => {
    mockApi.listVouchers.mockResolvedValue(plain([v()], 7) as never);
    const wrapper = await mountPage();

    await wrapper.find("[data-filter-toggle]").trigger("click");
    await wrapper.find('[data-filter="dateFrom"]').setValue("2026-08-01");
    await wrapper.find('[data-filter="dateTo"]').setValue("2026-08-31");
    await wrapper.find('[data-filter="amountFrom"]').setValue("12.34");
    await wrapper.find('[data-filter="amountTo"]').setValue("100");
    await wrapper.find('[data-filter="counterparty"]').setValue("供电所");
    await wrapper.find('[data-filter="keyword"]').setValue(" 电费 ");
    await wrapper.find('[data-filter="exported"]').setValue("never");
    await wrapper.find('[data-filter="attachment"]').setValue("no_image");
    await wrapper.find("[data-filters]").trigger("submit");
    await flushPromises();

    const q = lastQuery();
    expect(q.dateFrom).toBe("2026-08-01");
    expect(q.dateTo).toBe("2026-08-31");
    // 元 → 分：12.34 元 = 1234 分；100 元 = 10000 分
    expect(q.amountFrom).toBe(1234);
    expect(q.amountTo).toBe(10000);
    expect(q.counterparty).toBe("供电所");
    expect(q.keyword).toBe("电费");
    expect(q.exported).toBe("never");
    expect(q.noImage).toBe(true);
    expect(q.page).toBe(1);
    // 条数 / 列表都来自服务端：前端不自算
    expect(wrapper.find(".data-pager").text()).toContain("共 7 条");
    expect(wrapper.find("[data-filter-count]").text()).toBe("8");
  });

  it("「有附件」只发 hasAttachment，「无附件」只发 noImage", async () => {
    const wrapper = await mountPage();
    await wrapper.find("[data-filter-toggle]").trigger("click");

    const select = wrapper.find('[data-filter="attachment"]');
    // 文案口径：「附件」= 凭证上挂的文件，图片与 PDF 都算（title 里写明）
    expect(select.attributes("title")).toContain("PDF");
    expect(select.findAll("option").map((o) => o.text())).toEqual(["全部", "有附件", "无附件"]);

    await select.setValue("has");
    await wrapper.find("[data-filters]").trigger("submit");
    await flushPromises();
    let q = lastQuery();
    expect(q.hasAttachment).toBe(true);
    expect(q.noImage).toBeUndefined();
    expect(q.attachmentRequired).toBeUndefined();

    // 查询后面板会自动收起，再开一次才能改第二组条件
    await wrapper.find("[data-filter-toggle]").trigger("click");
    await wrapper.find('[data-filter="attachment"]').setValue("no_image");
    await wrapper.find("[data-filters]").trigger("submit");
    await flushPromises();
    q = lastQuery();
    expect(q.noImage).toBe(true);
    expect(q.hasAttachment).toBeUndefined();
    expect(q.attachmentRequired).toBeUndefined();
  });

  it("负数金额区间照常下发：按负数区间查红字/退款凭证是真实需求", async () => {
    const wrapper = await mountPage();
    await wrapper.find("[data-filter-toggle]").trigger("click");
    await wrapper.find('[data-filter="amountFrom"]').setValue("-5000");
    await wrapper.find('[data-filter="amountTo"]').setValue("-100.5");
    await wrapper.find("[data-filters]").trigger("submit");
    await flushPromises();

    const q = lastQuery();
    // 下限/上限都接受负号：-5000 元 = -500000 分，-100.5 元 = -10050 分
    expect(q.amountFrom).toBe(-500_000);
    expect(q.amountTo).toBe(-10_050);
  });

  it("小括号红字写法等价于负数：`(1,234.56)` 与全角 `（100）` 都按负数解析", async () => {
    const wrapper = await mountPage();
    await wrapper.find("[data-filter-toggle]").trigger("click");
    // 输入框不再是 type=number + min=0（浏览器会挡掉负号与小括号）
    const from = wrapper.find('[data-filter="amountFrom"]');
    expect(from.attributes("type")).toBe("text");
    expect(from.attributes("min")).toBeUndefined();
    await from.setValue("(1,234.56)");
    await wrapper.find('[data-filter="amountTo"]').setValue("（100）");
    await wrapper.find("[data-filters]").trigger("submit");
    await flushPromises();

    const q = lastQuery();
    expect(q.amountFrom).toBe(-123_456);
    expect(q.amountTo).toBe(-10_000);
  });

  it("非数字仍不下发：脏输入不发给后端（空串同样表示不筛）", async () => {
    const wrapper = await mountPage();
    await wrapper.find("[data-filter-toggle]").trigger("click");
    await wrapper.find('[data-filter="amountFrom"]').setValue("abc");
    await wrapper.find('[data-filter="amountTo"]').setValue("(-100)");
    await wrapper.find("[data-filters]").trigger("submit");
    await flushPromises();

    const q = lastQuery();
    expect(q.amountFrom).toBeUndefined();
    // 「(-100)」双重否定语义含糊，按非法处理
    expect(q.amountTo).toBeUndefined();
  });

  it("按负数区间能筛出红字凭证：行按服务端返回渲染，负金额显示 ¥-100.00", async () => {
    mockApi.listVouchers.mockResolvedValue(
      plain(
        [v({ id: 9, voucherNo: "记-2026-08-099", description: "红字冲销", amountCents: -10_000 })],
        1,
      ) as never,
    );
    const wrapper = await mountPage();
    await wrapper.find("[data-filter-toggle]").trigger("click");
    await wrapper.find('[data-filter="amountFrom"]').setValue("-200");
    await wrapper.find('[data-filter="amountTo"]').setValue("-50");
    await wrapper.find("[data-filters]").trigger("submit");
    await flushPromises();

    const q = lastQuery();
    expect(q.amountFrom).toBe(-20_000);
    expect(q.amountTo).toBe(-5_000);
    // 金额只作参数下发，前端不再对当前页过滤：服务端给几行就渲染几行
    const rows = wrapper.findAll("tbody .data-row");
    expect(rows).toHaveLength(1);
    expect(rows[0].text()).toContain("红字冲销");
    expect(wrapper.find("td[data-col='金额']").text()).toContain("¥-100.00");
    expect(wrapper.find(".data-pager").text()).toContain("共 1 条");
  });
});

describe("「待入账」视图：服务端两条条件，前端不再剔除", () => {
  /** total 比当前页 items 多，且 thumbs 为空（旧前端剔除会让这些行整页消失） */
  function bookedPage(total: number, ids: number[]): VoucherListResult {
    const items = ids.map((id) => v({ id, voucherNo: `记-${id}` }));
    return plain(items, total);
  }

  it("只发 booked:false + hasAttachment:true，渲染行数不被前端过滤（thumbs 全空也不掉行）", async () => {
    mockApi.listVouchers.mockResolvedValue(bookedPage(5, [1, 2]) as never);
    const wrapper = await mountPage();

    const chip = wrapper.findAll(".data-chips button").find((b) => b.text() === "待入账");
    expect(chip, "视图 chip 应有「待入账」").toBeTruthy();
    await chip!.trigger("click");
    await flushPromises();

    const q = lastQuery();
    expect(q.booked).toBe(false);
    expect(q.hasAttachment).toBe(true);
    // 旧实现会因 thumbs 为空把两行全剔掉；现在行数 = 服务端返回的 items
    expect(wrapper.findAll(".data-row")).toHaveLength(2);
    expect(wrapper.find(".data-pager").text()).toContain("共 5 条");
  });

  it("翻页第 2 页仍只发这两个条件，行数等于服务端该页 items", async () => {
    mockApi.listVouchers.mockResolvedValue(bookedPage(120, [1, 2]) as never);
    const wrapper = await mountPage();

    const chip = wrapper.findAll(".data-chips button").find((b) => b.text() === "待入账");
    await chip!.trigger("click");
    await flushPromises();

    const next = wrapper.findAll(".data-pager button").find((b) => b.text() === "下一页");
    expect(next, "总数 120 > 一页 50，应可翻页").toBeTruthy();
    await next!.trigger("click");
    await flushPromises();

    const q = lastQuery();
    expect(q.page).toBe(2);
    expect(q.booked).toBe(false);
    expect(q.hasAttachment).toBe(true);
    expect(wrapper.find(".data-pager").text()).toContain("第 2 页");
    expect(wrapper.findAll(".data-row")).toHaveLength(2);
  });
});

describe("列显隐：只存内存", () => {
  it("取消勾选即隐藏该列，重新挂载后复原（证明没有持久化）", async () => {
    const wrapper = await mountPage();
    expect(headers(wrapper)).toContain("摘要");

    await wrapper.find("[data-col-toggle]").trigger("click");
    const labels = wrapper.findAll("[data-col-panel] label");
    const summary = labels.find((l) => l.text() === "摘要");
    expect(summary, "列面板应含「摘要」").toBeTruthy();
    await summary!.find("input").trigger("change");
    await flushPromises();

    expect(headers(wrapper)).not.toContain("摘要");
    expect(wrapper.find("td[data-col='摘要']").exists()).toBe(false);

    const again = await mountPage();
    expect(headers(again)).toContain("摘要");
  });
});

describe("列头排序：三态循环 + 只发参数", () => {
  function sortButton(wrapper: Awaited<ReturnType<typeof mountPage>>, col: string) {
    const th = wrapper.findAll("th[data-col]").find((t) => t.attributes("data-col") === col);
    return th!.find("[data-sort]");
  }

  it("日期：首屏默认降序，点击后升序 → 降序 → 取消（回默认降序）", async () => {
    const wrapper = await mountPage();
    const dateTh = () =>
      wrapper.findAll("th[data-col]").find((t) => t.attributes("data-col") === "日期")!;
    // 服务端默认 date_desc，首屏必须如实显示 ▼ / aria-sort=descending
    expect(sortButton(wrapper, "日期").find("[data-sort-mark]").text()).toBe("▼");
    expect(dateTh().attributes("aria-sort")).toBe("descending");

    await sortButton(wrapper, "日期").trigger("click");
    await flushPromises();
    expect(lastQuery().sort).toBe("date_asc");
    expect(sortButton(wrapper, "日期").find("[data-sort-mark]").text()).toBe("▲");
    expect(dateTh().attributes("aria-sort")).toBe("ascending");

    await sortButton(wrapper, "日期").trigger("click");
    await flushPromises();
    expect(lastQuery().sort).toBe("date_desc");
    expect(sortButton(wrapper, "日期").find("[data-sort-mark]").text()).toBe("▼");

    await sortButton(wrapper, "日期").trigger("click");
    await flushPromises();
    expect(lastQuery().sort).toBe("date_desc");
    // 取消后回到服务端默认 date_desc，界面仍应显示 ▼
    expect(sortButton(wrapper, "日期").find("[data-sort-mark]").text()).toBe("▼");
    expect(dateTh().attributes("aria-sort")).toBe("descending");
  });

  it("编号列没有排序入口（后端白名单里没有 voucher_no）", async () => {
    const wrapper = await mountPage();
    const th = wrapper.findAll("th[data-col]").find((t) => t.attributes("data-col") === "编号");
    expect(th!.find("[data-sort]").exists()).toBe(false);
  });

  it("金额升序不做前端二次排：DOM 行序 == 服务端返回行序（NULL 由后端排最后）", async () => {
    // 服务端在 amount_asc 下的真实顺序：有值的升序，NULL 最后（这里故意给「未排序」的行序）
    mockApi.listVouchers.mockResolvedValue(
      plain([
        v({ id: 1, amountCents: 200_00 }),
        v({ id: 2, amountCents: 100_00, voucherNo: "记-2" }),
      ]) as never,
    );
    const wrapper = await mountPage();
    await sortButton(wrapper, "金额").trigger("click");
    await flushPromises();

    expect(lastQuery().sort).toBe("amount_asc");
    const amounts = wrapper.findAll("td[data-col='金额']").map((t) => t.text());
    expect(amounts).toEqual(["¥200.00", "¥100.00"]);
  });
});

describe("单元格内编辑", () => {
  async function openCell(wrapper: Awaited<ReturnType<typeof mountPage>>, col: string) {
    const cell = wrapper.findAll(`td[data-col='${col}']`)[0];
    await cell.trigger("dblclick");
    return cell.find("input.data-edit");
  }

  it("改金额：失焦即存，只发改动的字段", async () => {
    mockApi.updateVoucher.mockResolvedValue(v({ amountCents: 9950 }) as never);
    const wrapper = await mountPage();
    const input = await openCell(wrapper, "金额");
    await input.setValue("99.50");
    await input.trigger("blur");
    await flushPromises();

    expect(mockApi.updateVoucher).toHaveBeenCalledWith(1, { amountCents: 9950 });
    expect(wrapper.find("td[data-col='金额']").text()).toContain("¥99.50");
  });

  it("负数金额可写入（挂账 #86）：红字冲销不再被「>= 0」挡在门外", async () => {
    mockApi.updateVoucher.mockResolvedValue(v({ amountCents: -100_00 }) as never);
    const wrapper = await mountPage();
    const input = await openCell(wrapper, "金额");
    await input.setValue("-100");
    await input.trigger("blur");
    await flushPromises();

    expect(mockApi.updateVoucher).toHaveBeenCalledWith(1, { amountCents: -10000 });
    expect(wrapper.find("td[data-col='金额']").text()).toContain("¥-100.00");
  });

  it("非数字金额：不写库、原值回滚并提示（只拦这个与空）", async () => {
    const wrapper = await mountPage();
    const toast = useToastStore();
    const input = await openCell(wrapper, "金额");
    await input.setValue("abc");
    await input.trigger("blur");
    await flushPromises();

    expect(mockApi.updateVoucher).not.toHaveBeenCalled();
    expect(wrapper.find("td[data-col='金额']").text()).toContain("¥1,234.56");
    expect(toast.items.map((t) => t.text)).toContain("金额必须是数字，已恢复原值");
  });

  it("空金额：不写库、原值回滚并提示", async () => {
    const wrapper = await mountPage();
    const toast = useToastStore();
    const input = await openCell(wrapper, "金额");
    await input.setValue("");
    await input.trigger("blur");
    await flushPromises();

    expect(mockApi.updateVoucher).not.toHaveBeenCalled();
    expect(toast.items.map((t) => t.text)).toContain("金额不能为空，已恢复原值");
  });

  it("改日期：写库后重算必填闸门（再发一次 biz_fields_batch）并刷新「缺 N」标记", async () => {
    mockApi.bizFieldsBatch.mockResolvedValueOnce({} as never);
    mockApi.bizFieldsBatch.mockResolvedValue({
      "1": {
        voucherId: 1,
        docKind: "utility",
        missing: ["电费月度（电费单必填）", "对方"],
        archiveName: "",
        archiveError: "",
        fields: {},
      },
    } as never);
    mockApi.updateVoucher.mockResolvedValue(v({ voucherDate: "2026-09-01" }) as never);

    const wrapper = await mountPage();
    expect(wrapper.find("[data-missing-badge]").exists()).toBe(false);

    const input = await openCell(wrapper, "日期");
    await input.setValue("2026-09-01");
    await input.trigger("blur");
    await flushPromises();

    expect(mockApi.updateVoucher).toHaveBeenCalledWith(1, { voucherDate: "2026-09-01" });
    // 必填闸门重算：只取这一行，走批量命令
    expect(mockApi.bizFieldsBatch).toHaveBeenLastCalledWith([1]);
    expect(wrapper.find("[data-missing-badge]").text()).toBe("缺2");
    expect(wrapper.find("td[data-col='日期']").text()).toContain("2026年9月1日");
  });

  it("保存失败：回滚并透出后端原文案", async () => {
    mockApi.updateVoucher.mockRejectedValue(new Error("金额必须大于 0"));
    const wrapper = await mountPage();
    const toast = useToastStore();
    const input = await openCell(wrapper, "摘要");
    await input.setValue("改坏的摘要");
    await input.trigger("blur");
    await flushPromises();

    expect(wrapper.find("td[data-col='摘要']").text()).toContain("8 月电费");
    expect(toast.items.map((t) => t.text)).toContain("金额必须大于 0");
  });

  it("不可编辑列（编号/状态）双击不进入编辑态", async () => {
    const wrapper = await mountPage();
    const cell = wrapper.findAll("td[data-col='编号']")[0];
    await cell.trigger("dblclick");
    expect(cell.find("input.data-edit").exists()).toBe(false);
  });
});

describe("分组：服务端分组 + 折叠只影响显示", () => {
  it("切分组只发 groupBy 参数，组头与组内条数取服务端 groups", async () => {
    mockApi.listVouchers.mockResolvedValue(grouped() as never);
    const wrapper = await mountPage();
    await wrapper.find("[data-group-by]").setValue("doc_kind");
    await flushPromises();

    expect(lastQuery().groupBy).toBe("doc_kind");
    expect(headLabels(wrapper)).toEqual(["应收", "未分类"]);
    const counts = wrapper.findAll("[data-group-count]").map((n) => n.text());
    expect(counts).toEqual(["5 条", "2 条"]);
    expect(wrapper.find("[data-group-total]").text()).toContain("共 7 条 · 2 组");
  });

  it("第 2 页延续第 1 页末组：不重复组头，只画新出现的组", async () => {
    mockApi.listVouchers.mockImplementation((async (q: { page: number }) => {
      if (q.page === 1) {
        const first = plain([v({ id: 1 }), v({ id: 2, voucherNo: "记-2" })], 120);
        return {
          ...first,
          groups: [{ key: "receivable", count: 3 }],
          groupKeys: { "1": "receivable", "2": "receivable" },
          groupTotal: 1,
        };
      }
      const second = plain([v({ id: 3 }), v({ id: 4 })], 120);
      return {
        ...second,
        groups: [
          { key: "receivable", count: 3 },
          { key: "", count: 2 },
        ],
        groupKeys: { "3": "receivable", "4": "" },
        groupTotal: 2,
      };
    }) as never);
    const wrapper = await mountPage();
    await wrapper.find("[data-group-by]").setValue("doc_kind");
    await flushPromises();
    expect(headLabels(wrapper)).toEqual(["应收"]);

    const next = wrapper.findAll(".data-pager button").find((b) => b.text() === "下一页");
    await next!.trigger("click");
    await flushPromises();

    // 第 2 页首行仍是「应收」组 → 组头不重复；只有新出现的「未分类」画组头
    expect(headLabels(wrapper)).toEqual(["未分类"]);
  });

  it("折叠只影响显示：不重新请求、不改 total（导出集合由独立查询决定）", async () => {
    mockApi.listVouchers.mockResolvedValue(grouped() as never);
    const wrapper = await mountPage();
    await wrapper.find("[data-group-by]").setValue("doc_kind");
    await flushPromises();

    expect(wrapper.findAll(".data-row").length).toBe(3);
    const callsBefore = mockApi.listVouchers.mock.calls.length;

    const head = wrapper.findAll(".data-group-btn")[0];
    await head.trigger("click");
    await flushPromises();

    expect(wrapper.findAll(".data-row").length).toBe(1);
    expect(mockApi.listVouchers.mock.calls.length).toBe(callsBefore);
    expect(wrapper.find(".data-pager").text()).toContain("共 7 条");

    await wrapper.findAll(".data-group-btn")[0].trigger("click");
    await flushPromises();
    expect(wrapper.findAll(".data-row").length).toBe(3);
  });
});

describe("批二过渡态清理", () => {
  it("一页一次 biz_fields_batch（不再逐行 get_biz_fields）", async () => {
    mockApi.listVouchers.mockResolvedValue(
      plain([
        v({ id: 1 }),
        v({ id: 2, voucherNo: "记-2" }),
        v({ id: 3, voucherNo: "记-3" }),
      ]) as never,
    );
    await mountPage();
    expect(mockApi.bizFieldsBatch).toHaveBeenCalledTimes(1);
    expect(mockApi.bizFieldsBatch).toHaveBeenCalledWith([1, 2, 3]);
    // 批二的按页预取入口已删
    expect((mockApi as Record<string, unknown>).getBizFields).toBeUndefined();
  });
});

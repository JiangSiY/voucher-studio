// @vitest-environment jsdom
/**
 * 核算页「复制流水模板」：按**当前选中的往来对象**取数（用户 2026-11-27 拍板）。
 *
 * 能证什么：没选对象时按钮禁用并提示「先选一个往来对象」；选中后按钮文案带出对象编码，
 * 下发的只有 `{table:"payments", filter:{partyCode}}` 一个筛选项——不夹带方向、不夹带全量。
 * 不能证什么：服务端怎么按 partyCode 挑行、TSV 内容（在 Rust `services/paste.rs`）。
 */
import { flushPromises, mount } from "@vue/test-utils";
import { beforeEach, describe, expect, it, vi } from "vitest";

import type { AggregateTotals, ArapRow, PlRow, StationRow } from "../../api/client";

const mocks = vi.hoisted(() => ({
  counterpartyArapList: vi.fn(),
  projectPlList: vi.fn(),
  stationCashList: vi.fn(),
  meterPeriodList: vi.fn(),
  aggregateTotals: vi.fn(),
  bizTypeList: vi.fn(),
  partyCategoryList: vi.fn(),
  projectTypeList: vi.fn(),
  pasteRender: vi.fn(),
  push: vi.fn(),
}));

vi.mock("../../api/client", () => ({
  api: {
    counterpartyArapList: mocks.counterpartyArapList,
    projectPlList: mocks.projectPlList,
    stationCashList: mocks.stationCashList,
    meterPeriodList: mocks.meterPeriodList,
    aggregateTotals: mocks.aggregateTotals,
    bizTypeList: mocks.bizTypeList,
    partyCategoryList: mocks.partyCategoryList,
    projectTypeList: mocks.projectTypeList,
    pasteRender: mocks.pasteRender,
  },
}));

vi.mock("vue-router", () => ({
  useRouter: () => ({ push: mocks.push }),
}));

import AccountingViewsPage from "../AccountingViewsPage.vue";

const ARAP: ArapRow = {
  partyCode: "01-001",
  partyName: "安国市津桓商贸有限公司",
  category: "01",
  categoryLabel: "工商业客户-企业",
  receivableCents: 300000,
  receivableAdjCents: 0,
  receivedCents: 100000,
  receivableUnsettledCents: 200000,
  receivableDocs: 2,
  receivableOpenDocs: 1,
  payableCents: 0,
  payableAdjCents: 0,
  paidCents: 0,
  payableUnsettledCents: 0,
  payableDocs: 0,
  payableOpenDocs: 0,
  netUnsettledCents: 200000,
  periodReceivableCents: 300000,
  periodReceivedCents: 100000,
  periodPayableCents: 0,
  periodPaidCents: 0,
};

const TOTALS: AggregateTotals = {
  receivableUnsettledCents: 200000,
  payableUnsettledCents: 0,
  netUnsettledCents: 200000,
  unassignedReceivableDocs: 0,
  unassignedPayableDocs: 0,
  unassignedProjectDocs: 0,
};

const CATEGORY_DICT = [{ code: "01", label: "工商业客户-企业" }];
const TYPE_DICT = [{ code: "GY", label: "工商业安装" }];

async function mountPage() {
  mocks.counterpartyArapList.mockResolvedValue([ARAP]);
  mocks.projectPlList.mockResolvedValue([] as PlRow[]);
  mocks.stationCashList.mockResolvedValue([] as StationRow[]);
  mocks.meterPeriodList.mockResolvedValue([]);
  mocks.aggregateTotals.mockResolvedValue(TOTALS);
  mocks.partyCategoryList.mockResolvedValue(CATEGORY_DICT);
  mocks.projectTypeList.mockResolvedValue(TYPE_DICT);
  mocks.pasteRender.mockResolvedValue({ header: [], rows: [], rowCount: 0, tsv: "" });
  const wrapper = mount(AccountingViewsPage);
  await flushPromises();
  return wrapper;
}

function button(wrapper: Awaited<ReturnType<typeof mountPage>>) {
  const btn = wrapper.find("[data-paste-copy]");
  expect(btn.exists(), "缺少「复制流水模板」按钮").toBe(true);
  return btn;
}

beforeEach(() => {
  vi.clearAllMocks();
});

describe("复制流水模板：按当前往来对象", () => {
  it("没选往来对象时按钮禁用并提示先选一个", async () => {
    const wrapper = await mountPage();
    const btn = button(wrapper);
    expect(btn.attributes("disabled")).toBeDefined();
    expect(btn.text()).toContain("先选往来");
    expect(wrapper.find("[data-paste-block]").text()).toBe("先选一个往来对象");

    await btn.trigger("click");
    await flushPromises();
    expect(mocks.pasteRender).not.toHaveBeenCalled();
  });

  it("选中往来对象后只传 partyCode，按钮文案带出编码", async () => {
    const wrapper = await mountPage();
    const row = wrapper.findAll(".av-table tbody tr")[0];
    expect(row.exists(), "往来表没有行").toBe(true);
    await row.trigger("click");
    await flushPromises();

    const btn = button(wrapper);
    expect(btn.attributes("disabled")).toBeUndefined();
    expect(btn.text()).toBe("复制流水模板（往来 01-001）");

    await btn.trigger("click");
    await flushPromises();

    expect(mocks.pasteRender).toHaveBeenCalledTimes(1);
    expect(mocks.pasteRender).toHaveBeenCalledWith({
      table: "payments",
      filter: { partyCode: "01-001" },
    });
  });

  it("切到「项目毛利」页签时不出现流水模板按钮（那里没有往来对象）", async () => {
    const wrapper = await mountPage();
    const tab = wrapper.findAll('[role="tab"]').find((t) => t.text() === "项目毛利");
    expect(tab).toBeTruthy();
    await tab!.trigger("click");
    await flushPromises();
    expect(wrapper.find("[data-paste-copy]").exists()).toBe(false);
  });
});

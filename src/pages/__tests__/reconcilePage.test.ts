// @vitest-environment jsdom
/**
 * 对账页（P6）：域切换 + 四色明细 + 补号预演/认领。
 *
 * 能证什么：三个域各走各的命令（凭证走旧的 `ledger_check`，单据/流水走 `recon_compare`）；
 * `scopeNote` 一字不改地显示；四色计数与明细同源（点块筛行）；「确认认领」在预演之前不可点、
 * 预演只发 `dryRun: true`、确认后才发 `dryRun: false`；冲突逐条显示后端 `reason`；
 * 灰行的 `message` 原样上屏；红行「看凭证」按 `voucherNo` 跳数据页。
 * 不能证什么：颜色怎么判、冲突怎么算、认领怎么写库（都在 Rust `services/recon.rs`）。
 */
import { beforeEach, describe, expect, it, vi } from "vitest";
import { flushPromises, mount } from "@vue/test-utils";
import { createPinia, setActivePinia } from "pinia";

import type { CheckReport, ClaimOutcome, ReconItem, ReconReport } from "../../api/client";
import { api } from "../../api/client";
import ReconcilePage from "../ReconcilePage.vue";

const push = vi.hoisted(() => vi.fn());

vi.mock("../../api/client", () => ({
  api: {
    pickLedgerCsv: vi.fn(),
    ledgerCheck: vi.fn(),
    ledgerCheckExport: vi.fn(),
    reconCompare: vi.fn(),
    reconClaim: vi.fn(),
    openPath: vi.fn(),
  },
}));

vi.mock("vue-router", () => ({ useRouter: () => ({ push }) }));

const mockApi = vi.mocked(api);

/** 确认弹窗换成可点的桩：真弹窗走 Teleport，单测里点不到 */
const ConfirmStub = {
  name: "ConfirmDialog",
  props: ["visible", "title", "body", "confirmText", "danger"],
  emits: ["confirm", "cancel"],
  template:
    "<div data-confirm-stub><span data-confirm-body>{{ body }}</span>" +
    '<button type="button" data-confirm-go @click="$emit(\'confirm\')">确认</button></div>',
};

function reconItem(over: Partial<ReconItem> = {}): ReconItem {
  return {
    color: "green",
    reason: "matched",
    ledgerRef: "PZ-001",
    ledgerDate: "2026-11-01",
    ledgerAmountCents: 100_000,
    ledgerParty: "甲方",
    docId: "doc-1",
    docNo: "DOC-001",
    voucherNo: "记-001",
    docAmountCents: 100_000,
    unsettledCents: 0,
    unsettledGapCents: 0,
    message: "金额、日期、对方一致",
    ...over,
  };
}

function report(over: Partial<ReconReport> = {}): ReconReport {
  const items = over.items ?? [reconItem()];
  return {
    scope: "document",
    csvPath: "/tmp/ledger.csv",
    checkedAt: "2026-11-28T20:00:00",
    rows: items.length,
    matched: 0,
    green: 0,
    yellow: 0,
    red: 0,
    gray: 0,
    toleranceCents: 0,
    scopeNote: "本次只比 2026-11 的 3 单据",
    items,
    ...over,
  };
}

function outcome(over: Partial<ClaimOutcome> = {}): ClaimOutcome {
  return { claimed: 0, skippedExisting: 0, conflicts: [], noIndex: 0, ...over };
}

function checkReport(): CheckReport {
  return {
    csvPath: "/tmp/ledger.csv",
    checkedAt: "2026-11-28T20:00:00",
    rows: 0,
    matched: 0,
    missing: 0,
    mismatched: 0,
    orphans: 0,
    malformed: 0,
    toleranceCents: 0,
    issues: [],
  };
}

async function mountPage() {
  const wrapper = mount(ReconcilePage, { global: { stubs: { ConfirmDialog: ConfirmStub } } });
  await flushPromises();
  return wrapper;
}

/** 选文件 + 切域 + 比对：页面要求先有 csvPath 才肯发请求 */
async function compareIn(
  wrapper: Awaited<ReturnType<typeof mountPage>>,
  domain: "voucher" | "document" | "payment",
) {
  mockApi.pickLedgerCsv.mockResolvedValue("/tmp/ledger.csv");
  await wrapper.find("[data-pick-csv]").trigger("click");
  await flushPromises();
  await wrapper.find(`[data-domain="${domain}"]`).trigger("click");
  await wrapper.find("[data-recon-run]").trigger("click");
  await flushPromises();
}

beforeEach(() => {
  setActivePinia(createPinia());
  vi.clearAllMocks();
  mockApi.ledgerCheck.mockResolvedValue(checkReport());
  mockApi.reconCompare.mockResolvedValue(report());
  mockApi.reconClaim.mockResolvedValue(outcome());
});

describe("对账页 · 域切换", () => {
  it("默认停在「凭证」：走 ledger_check，不发 recon_compare", async () => {
    const wrapper = await mountPage();
    expect(wrapper.find('[data-domain="voucher"]').classes()).toContain("is-active");
    await compareIn(wrapper, "voucher");
    expect(mockApi.ledgerCheck).toHaveBeenCalledTimes(1);
    expect(mockApi.reconCompare).not.toHaveBeenCalled();
  });

  it("切到「单据」与「流水」：各自的 scope 原样传给 recon_compare", async () => {
    const wrapper = await mountPage();
    await compareIn(wrapper, "document");
    expect(mockApi.reconCompare).toHaveBeenLastCalledWith({
      scope: "document",
      csvPath: "/tmp/ledger.csv",
      toleranceCents: 0,
    });

    await wrapper.find('[data-domain="payment"]').trigger("click");
    await wrapper.find("[data-recon-run]").trigger("click");
    await flushPromises();
    expect(mockApi.reconCompare).toHaveBeenLastCalledWith({
      scope: "payment",
      csvPath: "/tmp/ledger.csv",
      toleranceCents: 0,
    });
    expect(wrapper.find('[data-domain="payment"]').classes()).toContain("is-active");
  });

  it("单据 / 流水域才有补号区，凭证域不显示", async () => {
    const wrapper = await mountPage();
    expect(wrapper.find("[data-claim]").exists()).toBe(false);
    await wrapper.find('[data-domain="document"]').trigger("click");
    expect(wrapper.find("[data-claim]").exists()).toBe(true);
  });
});

describe("对账页 · 本次范围与四色", () => {
  it("scopeNote 一字不改地显示在计数上方", async () => {
    const note =
      "本次范围：只比 2026-11-01~2026-11-30 的「3 单据」，台账含收款单 12 行 / 付款单 3 行；未含 2026-12 起的补录。";
    mockApi.reconCompare.mockResolvedValue(report({ scopeNote: note, items: [reconItem()] }));
    const wrapper = await mountPage();
    await compareIn(wrapper, "document");
    expect(wrapper.find("[data-recon-scope]").text()).toBe(note);
  });

  it("四色计数直接来自报告，点的块筛明细，与明细条数一致", async () => {
    const items = [
      reconItem({ color: "green", reason: "matched" }),
      reconItem({ color: "green", reason: "matched", ledgerRef: "PZ-002" }),
      reconItem({ color: "yellow", reason: "amount_gap" }),
      reconItem({ color: "red", reason: "ledger_only" }),
      reconItem({ color: "gray", reason: "missing_ledger_ref" }),
    ];
    mockApi.reconCompare.mockResolvedValue(
      report({ items, rows: 5, matched: 2, green: 2, yellow: 1, red: 1, gray: 1 }),
    );
    const wrapper = await mountPage();
    await compareIn(wrapper, "document");

    for (const [key, n] of [
      ["green", "2"],
      ["yellow", "1"],
      ["red", "1"],
      ["gray", "1"],
    ] as const) {
      expect(wrapper.find(`[data-color="${key}"]`).text()).toContain(n);
    }
    expect(wrapper.findAll("[data-recon-table] tbody tr")).toHaveLength(5);

    await wrapper.find('[data-color="red"]').trigger("click");
    const redRows = wrapper.findAll("[data-recon-table] tbody tr");
    expect(redRows).toHaveLength(1);
    expect(redRows[0].attributes("data-row-color")).toBe("red");

    await wrapper.find("[data-color-clear]").trigger("click");
    expect(wrapper.findAll("[data-recon-table] tbody tr")).toHaveLength(5);
  });

  it("灰行显示后端 message（为什么没编号），红行有凭证号才给「看凭证」", async () => {
    mockApi.reconCompare.mockResolvedValue(
      report({
        items: [
          reconItem({
            color: "gray",
            reason: "missing_ledger_ref",
            ledgerRef: null,
            message: "台账这一行没有编号列（CSV 缺「编号」列），无法与软件对齐",
          }),
          reconItem({ color: "red", reason: "ledger_only", voucherNo: "记-2026-11-007" }),
          reconItem({ color: "red", reason: "software_only", ledgerRef: "PZ-9", voucherNo: null }),
        ],
        rows: 3,
        red: 2,
        gray: 1,
      }),
    );
    const wrapper = await mountPage();
    await compareIn(wrapper, "document");

    expect(wrapper.text()).toContain("台账这一行没有编号列（CSV 缺「编号」列）");
    const links = wrapper.findAll("[data-voucher]");
    expect(links).toHaveLength(1);
    await links[0].trigger("click");
    expect(push).toHaveBeenCalledWith({ path: "/data", query: { keyword: "记-2026-11-007" } });
  });
});

describe("对账页 · 补号", () => {
  it("预演之前「确认认领」不可点，预演只发 dryRun: true", async () => {
    mockApi.reconClaim.mockResolvedValue(outcome({ claimed: 3 }));
    const wrapper = await mountPage();
    await wrapper.find('[data-domain="document"]').trigger("click");

    const confirmBtn = wrapper.find("[data-claim-confirm]");
    expect(confirmBtn.attributes("disabled")).toBeDefined();

    await wrapper.find("[data-claim-preview]").trigger("click");
    await flushPromises();

    expect(mockApi.reconClaim).toHaveBeenCalledTimes(1);
    expect(mockApi.reconClaim).toHaveBeenCalledWith({ scope: "document", dryRun: true });
    expect(wrapper.find("[data-claim-confirm]").attributes("disabled")).toBeUndefined();
    expect(wrapper.find("[data-claim-tag]").text()).toContain("未写库");
    expect(wrapper.find("[data-claim-claimed]").text()).toBe("3");
  });

  it("确认后才发 dryRun: false，弹窗写明会写多少条", async () => {
    mockApi.reconClaim
      .mockResolvedValueOnce(outcome({ claimed: 4 }))
      .mockResolvedValueOnce(outcome({ claimed: 4, skippedExisting: 1 }));
    const wrapper = await mountPage();
    await wrapper.find('[data-domain="payment"]').trigger("click");
    await wrapper.find("[data-claim-preview]").trigger("click");
    await flushPromises();

    await wrapper.find("[data-claim-confirm]").trigger("click");
    await flushPromises();
    expect(wrapper.find("[data-confirm-body]").text()).toContain("会写入 4 条流水的台账号");

    await wrapper.find("[data-confirm-go]").trigger("click");
    await flushPromises();
    expect(mockApi.reconClaim).toHaveBeenCalledTimes(2);
    expect(mockApi.reconClaim).toHaveBeenLastCalledWith({ scope: "payment", dryRun: false });
    expect(wrapper.find("[data-claim-tag]").text()).toContain("已确认认领");
    expect(wrapper.find("[data-claim-skipped]").text()).toBe("1");
  });

  it("预演有冲突：逐条显示后端 reason，并在确认按钮旁黄字提示", async () => {
    mockApi.reconClaim.mockResolvedValue(
      outcome({
        claimed: 2,
        conflicts: [
          {
            id: "doc-1",
            current: "PZ-001",
            target: "PZ-010",
            holder: "doc-9",
            reason: "该号已被另一张单据占用，未覆盖",
          },
          {
            id: "doc-2",
            current: null,
            target: "PZ-011",
            holder: null,
            reason: "软件里这张单据已有编号，跳过",
          },
        ],
      }),
    );
    const wrapper = await mountPage();
    await wrapper.find('[data-domain="document"]').trigger("click");
    await wrapper.find("[data-claim-preview]").trigger("click");
    await flushPromises();

    const rows = wrapper.findAll("[data-claim-conflicts] li");
    expect(rows).toHaveLength(2);
    expect(rows[0].text()).toContain("该号已被另一张单据占用，未覆盖");
    expect(rows[1].text()).toContain("软件里这张单据已有编号，跳过");
    expect(wrapper.find("[data-claim-warn]").text()).toContain("有 2 条冲突");
  });
});

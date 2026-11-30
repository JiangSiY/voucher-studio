<script setup lang="ts">
/**
 * 对账页（v0.27 凭证域 + P6 单据/流水域）。
 *
 * 三个域共用一份 CSV 选择器与容差输入，但走两条完全不同的命令：
 * - 凭证：`ledger_check`（旧口径，原样保留）/ `ledger_check_export` 落盘差异表；
 * - 单据 / 流水：`recon_compare` 四色比对 + `recon_claim` 补号（先预演再确认）。
 *
 * 本页**不做任何判定**：颜色只读 `item.color`，计数只读报告里的 green/yellow/red/gray，
 * `scope_note` 一字不改地显示——它写清了这次 CSV 覆盖到哪，用户才不会把「红」读成台账漏记。
 */
import { computed, ref, watch } from "vue";
import { useRouter } from "vue-router";
import ConfirmDialog from "../components/ConfirmDialog.vue";
import FluentIcon from "../components/FluentIcon.vue";
import type { CheckReport, ClaimOutcome, ReconReport, ReconScope } from "../api/client";
import { api } from "../api/client";
import { toast, toastError } from "../stores/toast";

const router = useRouter();

const KIND_LABEL: Record<string, string> = {
  missing_voucher: "缺凭证",
  missing_ref: "编号缺失",
  duplicate_ref: "编号重复",
  amount_mismatch: "金额不符",
  date_mismatch: "日期不符",
  counterparty_mismatch: "对方不符",
  orphan_voucher: "多余凭证",
};

/** 域切换：凭证走旧命令，单据 / 流水走 P6 四色比对 */
type Domain = "voucher" | ReconScope;
const domain = ref<Domain>("voucher");
const DOMAINS: { key: Domain; label: string }[] = [
  { key: "voucher", label: "凭证" },
  { key: "document", label: "单据（3 单据）" },
  { key: "payment", label: "流水（4 资金流水）" },
];

/** 四色只按后端的名字取，前端不新建颜色词 */
const COLORS = ["green", "yellow", "red", "gray"] as const;
type ColorKey = (typeof COLORS)[number];
const COLOR_LABEL: Record<ColorKey, string> = {
  green: "绿 · 对得上",
  yellow: "黄 · 有差但可接受",
  red: "红 · 对不上",
  gray: "灰 · 无法比对",
};
/** 明细行里那一格只显示一个字，后端给的是英文键 */
const COLOR_SHORT: Record<string, string> = {
  green: "绿",
  yellow: "黄",
  red: "红",
  gray: "灰",
};

const csvPath = ref("");
const report = ref<CheckReport | null>(null);
const recon = ref<ReconReport | null>(null);
const checking = ref(false);
const exporting = ref(false);
const tolerance = ref("0");
/** 明细筛选：空串 = 全部；点四色块切换 */
const colorFilter = ref<"" | ColorKey>("");

const claimPreview = ref<ClaimOutcome | null>(null);
const claimResult = ref<ClaimOutcome | null>(null);
const claiming = ref(false);
const confirmOpen = ref(false);

const isVoucher = computed(() => domain.value === "voucher");
const isRecon = computed(() => !isVoucher.value);
const fileName = computed(() => csvPath.value.split("/").pop() ?? "");

function toleranceCents(): number {
  const n = Number(tolerance.value);
  return Number.isFinite(n) && n > 0 ? Math.round(n * 100) : 0;
}

function fmtMoney(cents: number | null): string {
  if (cents == null) return "—";
  return `¥${(cents / 100).toLocaleString("zh-CN", {
    minimumFractionDigits: 2,
    maximumFractionDigits: 2,
  })}`;
}

async function pick() {
  try {
    const path = await api.pickLedgerCsv();
    if (!path) return;
    csvPath.value = path;
    report.value = null;
    recon.value = null;
    colorFilter.value = "";
  } catch (e) {
    toastError(e);
  }
}

async function run() {
  if (!csvPath.value) return;
  checking.value = true;
  try {
    if (isVoucher.value) {
      report.value = await api.ledgerCheck(csvPath.value, toleranceCents());
      const r = report.value;
      if (r.issues.length) toast.info(`比对完成：${r.issues.length} 条差异。`);
      else toast.success("两边完全对得上。");
      return;
    }
    recon.value = await api.reconCompare({
      scope: domain.value as ReconScope,
      csvPath: csvPath.value,
      toleranceCents: toleranceCents(),
    });
    colorFilter.value = "";
    const r = recon.value;
    toast.info(`比对完成：${r.rows} 行，红 ${r.red} 条、灰 ${r.gray} 条。`);
  } catch (e) {
    toastError(e);
  } finally {
    checking.value = false;
  }
}

async function exportDiff() {
  if (!csvPath.value) return;
  exporting.value = true;
  try {
    const path = await api.ledgerCheckExport(csvPath.value, toleranceCents());
    await api.openPath(path);
    toast.success("差异表已导出");
  } catch (e) {
    toastError(e);
  } finally {
    exporting.value = false;
  }
}

const stats = computed(() => {
  const r = report.value;
  if (!r) return [];
  return [
    { label: "台账行", value: r.rows, tone: "" },
    { label: "完全一致", value: r.matched, tone: "ok" },
    { label: "缺凭证", value: r.missing, tone: r.missing ? "bad" : "" },
    { label: "字段不符", value: r.mismatched, tone: r.mismatched ? "bad" : "" },
    { label: "多余凭证", value: r.orphans, tone: r.orphans ? "bad" : "" },
    { label: "编号异常", value: r.malformed, tone: r.malformed ? "bad" : "" },
  ];
});

/** 四色计数：数字全部取自报告，点一下筛明细 */
const colorCards = computed(() => {
  const r = recon.value;
  if (!r) return [];
  return COLORS.map((key) => ({
    key,
    label: COLOR_LABEL[key],
    count: r[key],
    active: colorFilter.value === key,
  }));
});

const reconRows = computed(() => {
  const r = recon.value;
  if (!r) return [];
  if (!colorFilter.value) return r.items;
  return r.items.filter((i) => i.color === colorFilter.value);
});

function toggleColor(key: ColorKey): void {
  colorFilter.value = colorFilter.value === key ? "" : key;
}

/** 红行给「看凭证」：只有拿到 voucherNo 才能跳（没有就是没挂凭证，跳过去也是空列表） */
function openVoucher(voucherNo: string | null): void {
  if (!voucherNo) return;
  void router.push({ path: "/data", query: { keyword: voucherNo } });
}

function resetClaim(): void {
  claimPreview.value = null;
  claimResult.value = null;
  confirmOpen.value = false;
}

// 换域 / 换文件就把补号结果清掉：上一域的数字挂在新域下面会认错账
watch([domain, csvPath], () => resetClaim());

async function previewClaim(): Promise<void> {
  claiming.value = true;
  try {
    claimPreview.value = await api.reconClaim({
      scope: domain.value as ReconScope,
      dryRun: true,
    });
    claimResult.value = null;
    toast.info("预演完成：没有写入任何数据。");
  } catch (e) {
    toastError(e);
  } finally {
    claiming.value = false;
  }
}

function askClaim(): void {
  if (!claimPreview.value) return;
  confirmOpen.value = true;
}

async function doClaim(): Promise<void> {
  confirmOpen.value = false;
  claiming.value = true;
  try {
    claimResult.value = await api.reconClaim({
      scope: domain.value as ReconScope,
      dryRun: false,
    });
    claimPreview.value = null;
    toast.success(`已认领 ${claimResult.value.claimed} 条台账编号`);
  } catch (e) {
    toastError(e);
  } finally {
    claiming.value = false;
  }
}

const claimBody = computed(() => {
  const n = claimPreview.value?.claimed ?? 0;
  const scopeLabel = domain.value === "document" ? "单据" : "流水";
  return `会写入 ${n} 条${scopeLabel}的台账号（只写编号与更新时间，不动金额与核销）。冲突行不会被覆盖，确认后可在结果里逐条核对。`;
});
</script>

<template>
  <div class="page">
    <div class="page-head">
      <div>
        <h1 class="page-title">台账比对</h1>
        <p class="page-sub">
          把项目台账 CSV
          与软件对齐，只列差异，不改任何一边的数据。补号区会写入台账号——先预演再确认。
        </p>
      </div>
      <div class="page-actions">
        <button class="btn" type="button" :disabled="checking" data-pick-csv @click="pick">
          <FluentIcon name="folder" :size="14" />
          <span class="rec-file">{{ fileName || "选择台账 CSV" }}</span>
        </button>
        <button
          class="btn btn-primary"
          type="button"
          :disabled="checking || !csvPath"
          data-recon-run
          @click="run"
        >
          <FluentIcon name="compare" :size="14" />
          <span>{{ checking ? "比对中…" : "重新比对" }}</span>
        </button>
      </div>
    </div>

    <div class="rec-domains" role="tablist" aria-label="对账域">
      <button
        v-for="d in DOMAINS"
        :key="d.key"
        :id="`rec-tab-${d.key}`"
        class="rec-domain"
        :class="{ 'is-active': domain === d.key }"
        type="button"
        role="tab"
        :aria-selected="domain === d.key"
        aria-controls="rec-panel"
        :data-domain="d.key"
        @click="domain = d.key"
      >
        {{ d.label }}
      </button>
    </div>

    <div id="rec-panel" role="tabpanel" :aria-labelledby="`rec-tab-${domain}`">
      <div class="rec-bar">
        <span class="rec-path" :title="csvPath">
          {{ fileName || "还没选文件（台账导出脚本产出的收款 / 付款 / 计提清单）" }}
        </span>
        <label class="rec-tolerance">
          容差
          <input
            v-model="tolerance"
            class="input"
            inputmode="decimal"
            aria-label="金额容差（元）"
          />
          元
        </label>
      </div>

      <!-- 补号区（只对单据 / 流水两域有意义；凭证域的编号由凭证自己带） -->
      <section v-if="isRecon" class="wb-card rec-claim" data-claim>
        <div class="rec-claim-head">
          <h2 class="rec-claim-title">补台账编号</h2>
          <p class="rec-claim-sub">
            从 WPS
            台账回读的业务键里取编号，写到本域的「台账号」上。先预演（不写库）看会改多少条，再确认。
          </p>
        </div>
        <div class="rec-claim-ops">
          <button
            class="btn"
            type="button"
            :disabled="claiming"
            data-claim-preview
            @click="previewClaim"
          >
            <span>{{ claiming ? "处理中…" : "先预演" }}</span>
          </button>
          <button
            class="btn btn-primary"
            type="button"
            :disabled="claiming || !claimPreview"
            data-claim-confirm
            :title="claimPreview ? '' : '先预演，看清会改多少条再确认'"
            @click="askClaim"
          >
            <span>确认认领</span>
          </button>
          <span
            v-if="claimPreview && claimPreview.conflicts.length"
            class="rec-claim-warn"
            data-claim-warn
          >
            有 {{ claimPreview.conflicts.length }} 条冲突不会被覆盖，先看列表
          </span>
          <span v-else-if="!claimPreview" class="rec-claim-hint"
            >没预演之前，「确认认领」不可点</span
          >
        </div>

        <template v-if="claimPreview || claimResult">
          <p class="rec-claim-tag" data-claim-tag>
            {{ claimResult ? "已确认认领（本次已写库）" : "预演结果（未写库）" }}
          </p>
          <div class="rec-claim-stats">
            <div class="rec-stat">
              <span class="rec-stat-label">可写 / 已写</span>
              <strong class="rec-stat-value" data-claim-claimed>
                {{ (claimResult ?? claimPreview)?.claimed ?? 0 }}
              </strong>
            </div>
            <div class="rec-stat">
              <span class="rec-stat-label">已有同号跳过</span>
              <strong class="rec-stat-value" data-claim-skipped>
                {{ (claimResult ?? claimPreview)?.skippedExisting ?? 0 }}
              </strong>
            </div>
            <div class="rec-stat">
              <span class="rec-stat-label">无可用索引</span>
              <strong class="rec-stat-value" data-claim-noindex>
                {{ (claimResult ?? claimPreview)?.noIndex ?? 0 }}
              </strong>
            </div>
          </div>
          <ul
            v-if="(claimResult ?? claimPreview)?.conflicts.length"
            class="rec-conflicts"
            data-claim-conflicts
          >
            <li
              v-for="c in (claimResult ?? claimPreview)?.conflicts"
              :key="c.id"
              class="rec-conflict"
            >
              <span class="rec-mono">{{ c.id }}</span>
              <span>{{ c.reason }}</span>
              <span class="rec-conflict-noise">
                现有 {{ c.current || "—" }} → 目标 {{ c.target }}
                <template v-if="c.holder">（被 {{ c.holder }} 占用）</template>
              </span>
            </li>
          </ul>
        </template>
      </section>

      <template v-if="isVoucher && report">
        <section class="rec-stats" aria-label="比对摘要">
          <div v-for="s in stats" :key="s.label" class="rec-stat" :class="s.tone">
            <span class="rec-stat-label">{{ s.label }}</span>
            <strong class="rec-stat-value">{{ s.value }}</strong>
          </div>
        </section>

        <section class="data-panel">
          <div class="data-toolbar">
            <div class="data-chips">
              <span class="chip is-active">差异 {{ report.issues.length }}</span>
              <span class="chip">容差 {{ (report.toleranceCents / 100).toFixed(2) }} 元</span>
              <span class="chip">{{ report.checkedAt.replace("T", " ").slice(0, 16) }}</span>
            </div>
            <div class="data-actions">
              <button class="btn" type="button" :disabled="exporting" @click="exportDiff">
                <FluentIcon name="download" :size="14" />
                <span>{{ exporting ? "导出中…" : "导出差异" }}</span>
              </button>
            </div>
          </div>
          <div v-if="report.issues.length" class="rec-table-wrap">
            <table class="data-table rec-table">
              <thead>
                <tr>
                  <th scope="col">差异类型</th>
                  <th scope="col">台账编号</th>
                  <th scope="col">凭证号</th>
                  <th scope="col">台账日期</th>
                  <th scope="col">凭证日期</th>
                  <th scope="col" class="data-amount">台账金额</th>
                  <th scope="col" class="data-amount">凭证金额</th>
                  <th scope="col">说明</th>
                </tr>
              </thead>
              <tbody>
                <tr v-for="(i, idx) in report.issues" :key="idx" class="data-row">
                  <td>
                    <span
                      class="data-status"
                      :data-status="i.kind === 'orphan_voucher' ? 'archived' : 'draft'"
                    >
                      {{ KIND_LABEL[i.kind] ?? i.kind }}
                    </span>
                  </td>
                  <td class="rec-mono">{{ i.ledgerRef || "—" }}</td>
                  <td class="rec-mono">{{ i.voucherNo || "—" }}</td>
                  <td>{{ i.ledgerDate || "—" }}</td>
                  <td>{{ i.voucherDate || "—" }}</td>
                  <td class="data-amount">{{ fmtMoney(i.ledgerAmountCents) }}</td>
                  <td class="data-amount">{{ fmtMoney(i.voucherAmountCents) }}</td>
                  <td class="rec-message">{{ i.message }}</td>
                </tr>
              </tbody>
            </table>
          </div>
          <p v-else class="wb-empty rec-empty">
            两边完全对得上：{{ report.rows }} 行台账记录都有对应条目，金额、日期、对方一致。
          </p>
        </section>
      </template>

      <template v-else-if="isRecon && recon">
        <!-- 本次范围：后端原话，一字不改。这段决定用户怎么读「红」 -->
        <p v-if="recon.scopeNote" class="rec-scope" data-recon-scope>{{ recon.scopeNote }}</p>

        <section class="rec-colors" aria-label="四色计数">
          <button
            v-for="c in colorCards"
            :key="c.key"
            class="rec-color"
            :class="[`is-${c.key}`, { 'is-active': c.active }]"
            type="button"
            :data-color="c.key"
            :aria-pressed="c.active"
            @click="toggleColor(c.key)"
          >
            <span class="rec-color-label">{{ c.label }}</span>
            <strong class="rec-color-value">{{ c.count }}</strong>
          </button>
        </section>
        <p class="rec-gray-note">灰：缺编号或编号重复，无法比对。</p>

        <section class="data-panel">
          <div class="data-toolbar">
            <div class="data-chips">
              <span class="chip is-active"
                >台账 {{ recon.rows }} 行 · 明细 {{ reconRows.length }}</span
              >
              <span class="chip">容差 {{ (recon.toleranceCents / 100).toFixed(2) }} 元</span>
              <span class="chip">{{ recon.checkedAt.replace("T", " ").slice(0, 16) }}</span>
              <button
                v-if="colorFilter"
                class="chip"
                type="button"
                data-color-clear
                @click="colorFilter = ''"
              >
                显示全部
              </button>
            </div>
          </div>
          <div v-if="reconRows.length" class="rec-table-wrap">
            <table class="data-table rec-table" data-recon-table>
              <thead>
                <tr>
                  <th scope="col">颜色</th>
                  <th scope="col">台账编号</th>
                  <th scope="col">台账日期</th>
                  <th scope="col" class="data-amount">台账金额</th>
                  <th scope="col">软件单据号</th>
                  <th scope="col" class="data-amount">软件金额</th>
                  <th scope="col" class="data-amount">未结差</th>
                  <th scope="col">说明</th>
                </tr>
              </thead>
              <tbody>
                <tr
                  v-for="(i, idx) in reconRows"
                  :key="`${i.reason}-${i.ledgerRef ?? idx}`"
                  class="data-row"
                  :data-row-color="i.color"
                >
                  <td>
                    <span class="rec-dot" :class="`is-${i.color}`" :data-color="i.color">
                      {{ COLOR_SHORT[i.color] ?? i.color }}
                    </span>
                  </td>
                  <td class="rec-mono">{{ i.ledgerRef || "—" }}</td>
                  <td>{{ i.ledgerDate || "—" }}</td>
                  <td class="data-amount">{{ fmtMoney(i.ledgerAmountCents) }}</td>
                  <td class="rec-mono">{{ i.docNo || "—" }}</td>
                  <td class="data-amount">{{ fmtMoney(i.docAmountCents) }}</td>
                  <td class="data-amount">{{ fmtMoney(i.unsettledGapCents) }}</td>
                  <td class="rec-message">
                    {{ i.message }}
                    <button
                      v-if="i.color === 'red' && i.voucherNo"
                      class="rec-link"
                      type="button"
                      :data-voucher="i.voucherNo"
                      @click="openVoucher(i.voucherNo)"
                    >
                      看凭证 {{ i.voucherNo }}
                    </button>
                  </td>
                </tr>
              </tbody>
            </table>
          </div>
          <p v-else class="wb-empty rec-empty">这一色下没有行。点「显示全部」看完整明细。</p>
        </section>
      </template>

      <section v-else class="wb-card">
        <p class="wb-empty">
          {{
            checking
              ? "正在比对…"
              : isRecon
                ? "还没有比对。先选择一份该域的台账 CSV（3 单据 / 4 资金流水），再点「重新比对」。"
                : "还没有比对。先选择一份台账 CSV，再点「重新比对」。"
          }}
        </p>
      </section>
    </div>

    <ConfirmDialog
      :visible="confirmOpen"
      title="确认认领台账编号"
      :body="claimBody"
      confirm-text="确认写入"
      :danger="false"
      @confirm="doClaim"
      @cancel="confirmOpen = false"
    />
  </div>
</template>

<style scoped>
.rec-file {
  max-width: 240px;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.rec-domains {
  display: inline-flex;
  gap: var(--s-1);
  padding: 2px;
  margin-bottom: var(--s-3);
  border: 1px solid var(--separator);
  border-radius: var(--radius-control);
  background: var(--bg-card);
}

.rec-domain {
  padding: var(--s-1) var(--s-3);
  border: 0;
  border-radius: var(--radius-control);
  background: transparent;
  color: var(--text-2);
  font-size: var(--fs-body);
  cursor: pointer;
}

.rec-domain.is-active {
  background: var(--accent-soft);
  color: var(--accent);
}

.rec-bar {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: var(--s-3);
  margin-bottom: var(--s-3);
}

.rec-path {
  flex: 1;
  min-width: 0;
  overflow: hidden;
  color: var(--text-3);
  font-size: var(--fs-caption);
  text-overflow: ellipsis;
  white-space: nowrap;
}

.rec-tolerance {
  display: inline-flex;
  align-items: center;
  gap: var(--s-2);
  color: var(--text-2);
  font-size: var(--fs-caption);
}

.rec-tolerance .input {
  width: 80px;
}

/* 补号区 */
.rec-claim {
  margin-bottom: var(--s-3);
  padding: var(--s-4);
}

.rec-claim-title {
  margin: 0 0 var(--s-1);
  font-size: var(--fs-title);
}

.rec-claim-sub {
  margin: 0;
  color: var(--text-2);
  font-size: var(--fs-caption);
}

.rec-claim-ops {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: var(--s-2);
  margin-top: var(--s-3);
}

.rec-claim-warn {
  color: var(--warning);
  font-size: var(--fs-caption);
}

.rec-claim-hint {
  color: var(--text-3);
  font-size: var(--fs-caption);
}

.rec-claim-tag {
  margin: var(--s-3) 0 var(--s-2);
  color: var(--text-2);
  font-size: var(--fs-caption);
}

.rec-claim-stats {
  display: grid;
  grid-template-columns: repeat(auto-fit, minmax(132px, 1fr));
  gap: var(--s-2);
}

.rec-conflicts {
  margin: var(--s-3) 0 0;
  padding-left: var(--s-4);
}

.rec-conflict {
  margin-bottom: var(--s-1);
  font-size: var(--fs-caption);
}

.rec-conflict-noise {
  margin-left: var(--s-2);
  color: var(--text-3);
}

/* 四色 */
.rec-scope {
  margin: 0 0 var(--s-2);
  padding: var(--s-2) var(--s-3);
  border-radius: var(--radius-control);
  background: var(--bg-card-sunken);
  color: var(--text-2);
  font-size: var(--fs-caption);
  line-height: 1.5;
}

.rec-colors {
  display: grid;
  grid-template-columns: repeat(auto-fit, minmax(132px, 1fr));
  gap: var(--s-2);
}

.rec-color {
  display: flex;
  flex-direction: column;
  gap: var(--s-1);
  padding: var(--s-3) var(--s-4);
  border: 1px solid var(--separator);
  border-radius: var(--radius-panel);
  background: var(--bg-card);
  text-align: left;
  cursor: pointer;
}

.rec-color.is-active {
  border-color: var(--accent);
}

.rec-color-label {
  color: var(--text-3);
  font-size: var(--fs-caption);
}

.rec-color-value {
  font-family: var(--font-display);
  font-size: var(--fs-metric);
  font-variant-numeric: tabular-nums;
}

.rec-color.is-green .rec-color-value {
  color: var(--success);
}

.rec-color.is-yellow .rec-color-value {
  color: var(--warning);
}

.rec-color.is-red .rec-color-value {
  color: var(--danger);
}

.rec-gray-note {
  margin: var(--s-2) 0 var(--s-3);
  color: var(--text-3);
  font-size: var(--fs-caption);
}

.rec-dot {
  display: inline-block;
  padding: 0 var(--s-2);
  border-radius: var(--radius-control);
  font-size: var(--fs-caption);
  background: var(--bg-card-sunken);
}

.rec-dot.is-green {
  color: var(--success);
}

.rec-dot.is-yellow {
  color: var(--warning);
}

.rec-dot.is-red {
  color: var(--danger);
}

.rec-dot.is-gray {
  color: var(--text-3);
}

.rec-link {
  padding: 0;
  border: 0;
  background: transparent;
  color: var(--accent);
  font-size: var(--fs-caption);
  cursor: pointer;
}

.rec-stats {
  display: grid;
  grid-template-columns: repeat(auto-fit, minmax(132px, 1fr));
  gap: var(--s-2);
  margin-bottom: var(--s-3);
}

.rec-stat {
  display: flex;
  flex-direction: column;
  gap: var(--s-1);
  padding: var(--s-3) var(--s-4);
  border: 1px solid var(--separator);
  border-radius: var(--radius-panel);
  background: var(--bg-card);
}

.rec-stat-label {
  color: var(--text-3);
  font-size: var(--fs-caption);
}

.rec-stat-value {
  font-family: var(--font-display);
  font-size: var(--fs-metric);
  font-variant-numeric: tabular-nums;
}

.rec-stat.ok .rec-stat-value {
  color: var(--success);
}

.rec-stat.bad .rec-stat-value {
  color: var(--danger);
}

.rec-table-wrap {
  overflow-x: auto;
}

.rec-mono {
  font-family: var(--font-mono, ui-monospace, monospace);
  font-size: var(--fs-caption);
}

.rec-message {
  max-width: 260px;
}

.rec-empty {
  padding: var(--s-6);
}

@media (max-width: 767px) {
  .rec-table-wrap {
    overflow-x: auto;
  }

  .rec-table {
    min-width: 720px;
  }
}
</style>

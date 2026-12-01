<script setup lang="ts">
import { computed, onMounted, reactive, ref } from "vue";
import PIcon from "../PIcon.vue";
import PDatePicker from "../components/PDatePicker.vue";
import PSelect from "../components/PSelect.vue";
import {
  accountingTab,
  activePeriod,
  closePeriod,
  formatMoney,
  loadAll,
  reopenPeriod,
  journals,
  periodOptions,
  periods,
  setPeriod,
  showToast,
  trialBalance,
  trialTotals,
} from "../store";
import type { JournalRow } from "../types";

const selectedJournal = ref<JournalRow | null>(null);
const journalOpen = ref(false);
const newJournalOpen = ref(false);
const accounts = ref<{ value: string; label: string }[]>([]);
/** 科目类型是固定枚举，6 项；搜索框由组件的数量阈值决定 */
const ACCOUNT_TYPE_OPTIONS = ["资产", "负债", "权益", "成本", "损益", "其他"];
type AccountRow = {
  accountCode: string;
  name: string;
  accountType: string;
  level: number;
  parentCode: string;
  auxTypes: string;
  isActive: boolean;
};
const accountRows = ref<AccountRow[]>([]);
const accountEditOpen = ref(false);
const accountEditing = ref(false);
const accountError = ref("");
const accountForm = reactive({
  code: "",
  name: "",
  type: "资产",
  parentCode: "",
  auxTypes: "",
});
const editJournalOpen = ref(false);
const editJournalError = ref("");
const editJournalForm = reactive({
  voucherDate: "",
  summary: "",
  lines: [] as { accountCode: string; debit: string; credit: string; summary: string }[],
});
const journalForm = reactive({
  voucherDate: new Date().toISOString().slice(0, 10),
  summary: "",
  debitAccount: "1001",
  creditAccount: "6001",
  amount: "0",
});

onMounted(async () => {
  try {
    const response = await fetch("/api/meta");
    const meta = (await response.json()) as { accounts?: { value: string; label: string }[] };
    accounts.value = meta.accounts ?? [];
    if (accounts.value[0]) journalForm.debitAccount = accounts.value[0].value;
    if (accounts.value[1]) journalForm.creditAccount = accounts.value[1].value;
  } catch {
    accounts.value = [];
  }
  await loadAccounts();
});

function onPeriodChange(value: string | number): void {
  void setPeriod(String(value));
}

const balanced = computed(
  () =>
    trialTotals.value.openingDebit === trialTotals.value.openingCredit &&
    trialTotals.value.debit === trialTotals.value.credit &&
    trialTotals.value.closingDebit === trialTotals.value.closingCredit,
);

function openJournal(journal: JournalRow): void {
  selectedJournal.value = journal;
  journalOpen.value = true;
}

function closeJournal(): void {
  journalOpen.value = false;
}

function openNewJournal(): void {
  Object.assign(journalForm, {
    voucherDate: new Date().toISOString().slice(0, 10),
    summary: "",
    debitAccount: accounts.value[0]?.value ?? "1001",
    creditAccount: accounts.value[1]?.value ?? "6001",
    amount: "0",
  });
  newJournalOpen.value = true;
}

async function submitJournal(): Promise<void> {
  const amount = Math.round((Number(journalForm.amount) || 0) * 100);
  if (amount <= 0) {
    showToast("金额必须大于 0");
    return;
  }
  if (!journalForm.summary.trim()) {
    showToast("请填写摘要");
    return;
  }
  try {
    const response = await fetch("/api/accounting/journals", {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({
        voucherDate: journalForm.voucherDate,
        summary: journalForm.summary,
        lines: [
          { accountCode: journalForm.debitAccount, debitCents: amount, creditCents: 0 },
          { accountCode: journalForm.creditAccount, debitCents: 0, creditCents: amount },
        ],
      }),
    });
    const payload = (await response.json().catch(() => ({}))) as { message?: string };
    if (!response.ok) throw new Error(payload.message ?? "创建失败");
    newJournalOpen.value = false;
    await setPeriod(journalForm.voucherDate.slice(0, 7));
    showToast("凭证已创建");
  } catch (error) {
    showToast(error instanceof Error ? error.message : String(error));
  }
}

async function postSelectedJournal(): Promise<void> {
  if (!selectedJournal.value) return;
  const response = await fetch(
    `/api/accounting/journals/${encodeURIComponent(selectedJournal.value.journalNo)}/post`,
    { method: "POST" },
  );
  if (!response.ok) {
    const payload = (await response.json().catch(() => ({}))) as { message?: string };
    showToast(payload.message ?? "记账失败");
    return;
  }
  await loadAll();
  closeJournal();
  showToast("已记账");
}

async function voidSelectedJournal(): Promise<void> {
  if (!selectedJournal.value) return;
  if (!window.confirm("确认作废该凭证？")) return;
  const response = await fetch(
    `/api/accounting/journals/${encodeURIComponent(selectedJournal.value.journalNo)}/void`,
    { method: "POST" },
  );
  if (!response.ok) {
    const payload = (await response.json().catch(() => ({}))) as { message?: string };
    showToast(payload.message ?? "作废失败");
    return;
  }
  await loadAll();
  closeJournal();
  showToast("凭证已作废");
}

async function loadAccounts(): Promise<void> {
  try {
    const response = await fetch("/api/accounting/accounts");
    accountRows.value = response.ok ? ((await response.json()) as AccountRow[]) : [];
  } catch {
    accountRows.value = [];
  }
}

function openAccount(row?: AccountRow): void {
  accountError.value = "";
  accountEditing.value = !!row;
  Object.assign(accountForm, {
    code: row?.accountCode ?? "",
    name: row?.name ?? "",
    type: row?.accountType ?? "资产",
    parentCode: row?.parentCode ?? "",
    auxTypes: row?.auxTypes ?? "",
  });
  accountEditOpen.value = true;
}

async function saveAccount(): Promise<void> {
  accountError.value = "";
  if (!accountForm.code.trim() || !accountForm.name.trim()) {
    accountError.value = "科目编码和名称必填";
    return;
  }
  try {
    const response = await fetch("/api/accounting/accounts", {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({
        accountCode: accountForm.code.trim(),
        name: accountForm.name.trim(),
        accountType: accountForm.type,
        parentCode: accountForm.parentCode || null,
        auxTypes: accountForm.auxTypes,
      }),
    });
    const payload = (await response.json().catch(() => ({}))) as { message?: string };
    if (!response.ok) throw new Error(payload.message ?? "保存失败");
    accountEditOpen.value = false;
    await loadAccounts();
    await loadAll();
    showToast(accountEditing.value ? "科目已保存" : "科目已创建");
  } catch (error) {
    accountError.value = error instanceof Error ? error.message : String(error);
  }
}

function openEditJournal(): void {
  if (!selectedJournal.value || selectedJournal.value.status !== "draft") return;
  editJournalError.value = "";
  editJournalForm.voucherDate = selectedJournal.value.voucherDate;
  editJournalForm.summary = selectedJournal.value.summary;
  editJournalForm.lines = selectedJournal.value.lines.map((line) => ({
    accountCode: line.accountCode,
    debit: (line.debitCents / 100).toFixed(2),
    credit: (line.creditCents / 100).toFixed(2),
    summary: line.summary,
  }));
  editJournalOpen.value = true;
}

function addJournalLine(): void {
  editJournalForm.lines.push({
    accountCode: accounts.value[0]?.value ?? "1001",
    debit: "0",
    credit: "0",
    summary: "",
  });
}

function removeJournalLine(index: number): void {
  if (editJournalForm.lines.length <= 2) return;
  editJournalForm.lines.splice(index, 1);
}

function editDebitTotal(): number {
  return editJournalForm.lines.reduce(
    (sum, line) => sum + Math.round((Number(line.debit) || 0) * 100),
    0,
  );
}

function editCreditTotal(): number {
  return editJournalForm.lines.reduce(
    (sum, line) => sum + Math.round((Number(line.credit) || 0) * 100),
    0,
  );
}

async function saveEditJournal(): Promise<void> {
  editJournalError.value = "";
  if (!selectedJournal.value) return;
  const lines = editJournalForm.lines.map((line) => ({
    accountCode: line.accountCode,
    debitCents: Math.round((Number(line.debit) || 0) * 100),
    creditCents: Math.round((Number(line.credit) || 0) * 100),
    summary: line.summary,
  }));
  if (lines.some((line) => line.debitCents < 0 || line.creditCents < 0)) {
    editJournalError.value = "借贷金额不能为负";
    return;
  }
  if (lines.some((line) => line.debitCents > 0 && line.creditCents > 0)) {
    editJournalError.value = "同一行不能同时有借方和贷方";
    return;
  }
  if (editDebitTotal() !== editCreditTotal()) {
    editJournalError.value = "借贷不平衡，不能保存";
    return;
  }
  try {
    const response = await fetch(
      `/api/accounting/journals/${encodeURIComponent(selectedJournal.value.journalNo)}`,
      {
        method: "PATCH",
        headers: { "content-type": "application/json" },
        body: JSON.stringify({
          voucherDate: editJournalForm.voucherDate,
          summary: editJournalForm.summary,
          lines,
        }),
      },
    );
    const payload = (await response.json().catch(() => ({}))) as { message?: string };
    if (!response.ok) throw new Error(payload.message ?? "保存失败");
    editJournalOpen.value = false;
    await loadAll();
    showToast("凭证已保存");
  } catch (error) {
    editJournalError.value = error instanceof Error ? error.message : String(error);
  }
}

function journalStatus(journal: JournalRow): { label: string; cls: string } {
  if (journal.status === "posted") return { label: "已记账", cls: "is-settled" };
  if (journal.status === "voided") return { label: "已作废", cls: "is-voided" };
  return { label: "草稿", cls: "is-draft" };
}

function journalDebit(journal: JournalRow): number {
  return journal.lines.reduce((sum, line) => sum + line.debitCents, 0);
}

function journalCredit(journal: JournalRow): number {
  return journal.lines.reduce((sum, line) => sum + line.creditCents, 0);
}

function printMonthly(): void {
  window.location.href = `/api/prints/monthly.pdf?period=${encodeURIComponent(activePeriod.value)}`;
}

function downloadMonthlyExcel(): void {
  window.location.href = `/api/exports/monthly.xlsx?period=${encodeURIComponent(activePeriod.value)}`;
}

function printJournal(): void {
  if (!selectedJournal.value) return;
  window.open(
    `/api/accounting/journals/${encodeURIComponent(selectedJournal.value.journalNo)}/print.pdf`,
    "_blank",
  );
}

function doClose(period: string): void {
  const target = periods.find((item) => item.period === period);
  if (target) closePeriod(target);
}

function doReopen(period: string): void {
  const target = periods.find((item) => item.period === period);
  if (target) reopenPeriod(target);
}
</script>

<template>
  <div class="p-content">
    <div class="p-page-head">
      <div>
        <h1>会计<span class="p-proto">V5</span></h1>
        <p>期初 + 分录 = 余额；只认一个来源，不做 gl_balances 双轨</p>
      </div>
      <div class="p-page-actions">
        <button class="p-btn primary" type="button" @click="openNewJournal">
          <PIcon name="plus" :size="14" />新建凭证
        </button>
        <button class="p-btn" type="button" @click="printMonthly">
          <PIcon name="file" :size="14" />月度打印
        </button>
        <button class="p-btn" type="button" @click="downloadMonthlyExcel">
          <PIcon name="download" :size="14" />Excel
        </button>
      </div>
    </div>

    <div class="p-tabs" role="tablist" aria-label="会计视图">
      <button
        class="p-tab"
        :class="{ on: accountingTab === 'trial' }"
        type="button"
        @click="accountingTab = 'trial'"
      >
        试算平衡
      </button>
      <button
        class="p-tab"
        :class="{ on: accountingTab === 'journals' }"
        type="button"
        @click="accountingTab = 'journals'"
      >
        记账凭证<b>{{ journals.length }}</b>
      </button>
      <button
        class="p-tab"
        :class="{ on: accountingTab === 'accounts' }"
        type="button"
        @click="accountingTab = 'accounts'"
      >
        科目表<b>{{ trialBalance.length }}</b>
      </button>
      <button
        class="p-tab"
        :class="{ on: accountingTab === 'periods' }"
        type="button"
        @click="accountingTab = 'periods'"
      >
        期间<b>{{ periods.length }}</b>
      </button>
    </div>

    <template v-if="accountingTab === 'trial'">
      <div class="p-toolbar">
        <PSelect
          :model-value="activePeriod"
          :options="periodOptions"
          size="chip"
          label="期间"
          @change="onPeriodChange"
        />
        <div class="p-chip">全部科目<PIcon name="chevronDown" :size="11" /></div>
        <div class="p-spacer"></div>
        <span class="p-check-badge" :class="{ bad: !balanced }">
          <PIcon :name="balanced ? 'checkCircle' : 'alert'" :size="13" />
          {{ balanced ? "期初 + 本期 = 期末 · 借贷相等" : "试算不平衡" }}
        </span>
      </div>

      <div class="p-readonly-row">
        <PIcon name="info" :size="13" />
        <span>试算平衡由「期初余额 + 已记账分录」派生，不能直接编辑。</span>
        <button type="button" @click="accountingTab = 'journals'">去记账凭证</button>
        <button type="button" @click="accountingTab = 'periods'">看期间</button>
        <span class="muted">期初在「设置 → 导入中心 → 期初余额」导入</span>
      </div>

      <div class="p-table-card">
        <div class="p-table-scroll">
          <table class="p-table p-trial-table">
            <colgroup>
              <col style="width: 80px" />
              <col style="width: 100px" />
              <col style="width: 90px" />
              <col style="width: 90px" />
              <col style="width: 90px" />
              <col style="width: 90px" />
              <col style="width: 90px" />
              <col style="width: 90px" />
            </colgroup>
            <thead>
              <tr>
                <th>科目编码</th>
                <th>科目名称</th>
                <th class="p-align-right">期初借</th>
                <th class="p-align-right">期初贷</th>
                <th class="p-align-right">本期借</th>
                <th class="p-align-right">本期贷</th>
                <th class="p-align-right">期末借</th>
                <th class="p-align-right">期末贷</th>
              </tr>
            </thead>
            <tbody>
              <tr v-for="row in trialBalance" :key="row.accountCode">
                <td class="p-mono-cell">{{ row.accountCode }}</td>
                <td>{{ row.accountName }}</td>
                <td class="p-align-right num">
                  {{ row.openingDebitCents ? formatMoney(row.openingDebitCents) : "—" }}
                </td>
                <td class="p-align-right num">
                  {{ row.openingCreditCents ? formatMoney(row.openingCreditCents) : "—" }}
                </td>
                <td class="p-align-right num">
                  {{ row.debitCents ? formatMoney(row.debitCents) : "—" }}
                </td>
                <td class="p-align-right num">
                  {{ row.creditCents ? formatMoney(row.creditCents) : "—" }}
                </td>
                <td class="p-align-right num">
                  {{ row.closingDebitCents ? formatMoney(row.closingDebitCents) : "—" }}
                </td>
                <td class="p-align-right num">
                  {{ row.closingCreditCents ? formatMoney(row.closingCreditCents) : "—" }}
                </td>
              </tr>
            </tbody>
            <tfoot>
              <tr class="p-total-row">
                <td colspan="2">合计</td>
                <td class="p-align-right num">{{ formatMoney(trialTotals.openingDebit) }}</td>
                <td class="p-align-right num">{{ formatMoney(trialTotals.openingCredit) }}</td>
                <td class="p-align-right num">{{ formatMoney(trialTotals.debit) }}</td>
                <td class="p-align-right num">{{ formatMoney(trialTotals.credit) }}</td>
                <td class="p-align-right num">{{ formatMoney(trialTotals.closingDebit) }}</td>
                <td class="p-align-right num">{{ formatMoney(trialTotals.closingCredit) }}</td>
              </tr>
            </tfoot>
          </table>
        </div>
      </div>
    </template>

    <template v-else-if="accountingTab === 'journals'">
      <div class="p-table-card">
        <div class="p-table-top">
          <div class="title">
            <PIcon name="file" :size="12" />记账凭证 <b>{{ journals.length }}</b>
          </div>
          <div class="p-spacer"></div>
          <div class="scroll-hint">点击查看分录与关联单据</div>
        </div>
        <div class="p-table-scroll">
          <table class="p-table">
            <colgroup>
              <col style="width: 140px" />
              <col style="width: 100px" />
              <col style="width: 88px" />
              <col style="width: 220px" />
              <col style="width: 96px" />
              <col style="width: 120px" />
              <col style="width: 120px" />
              <col style="width: 100px" />
            </colgroup>
            <thead>
              <tr>
                <th>凭证号</th>
                <th>日期</th>
                <th>期间</th>
                <th>摘要</th>
                <th>状态</th>
                <th class="p-align-right">借方</th>
                <th class="p-align-right">贷方</th>
                <th>关联</th>
              </tr>
            </thead>
            <tbody>
              <tr
                v-for="journal in journals"
                :key="journal.journalNo"
                tabindex="0"
                @click="openJournal(journal)"
                @keydown.enter="openJournal(journal)"
              >
                <td class="p-mono-cell">{{ journal.journalNo }}</td>
                <td class="num">{{ journal.voucherDate }}</td>
                <td class="num">{{ journal.period }}</td>
                <td>{{ journal.summary }}</td>
                <td>
                  <span class="p-status" :class="journalStatus(journal).cls">{{
                    journalStatus(journal).label
                  }}</span>
                </td>
                <td class="p-align-right num">{{ formatMoney(journalDebit(journal)) }}</td>
                <td class="p-align-right num">{{ formatMoney(journalCredit(journal)) }}</td>
                <td>{{ journal.links.length }} 个</td>
              </tr>
            </tbody>
          </table>
        </div>
      </div>
    </template>

    <template v-else-if="accountingTab === 'accounts'">
      <div class="p-toolbar">
        <div class="p-chip on">
          全部科目 <b>{{ accountRows.length }}</b>
        </div>
        <div class="p-spacer"></div>
        <button class="p-btn small" type="button" @click="openAccount()">
          <PIcon name="plus" :size="12" />新建科目
        </button>
      </div>
      <div class="p-readonly-row subtle">
        <PIcon name="info" :size="13" />
        <span>点击科目行可编辑名称/类型/辅助核算；科目编码是身份，已有编码保存时不会改码。</span>
      </div>
      <div class="p-table-card">
        <div class="p-table-scroll">
          <table class="p-table">
            <colgroup>
              <col style="width: 120px" />
              <col style="width: 220px" />
              <col style="width: 100px" />
              <col style="width: 100px" />
              <col style="width: 120px" />
            </colgroup>
            <thead>
              <tr>
                <th>科目编码</th>
                <th>科目名称</th>
                <th>类型</th>
                <th>级次</th>
                <th>辅助核算</th>
              </tr>
            </thead>
            <tbody>
              <tr
                v-for="row in accountRows"
                :key="row.accountCode"
                class="p-editable-row"
                tabindex="0"
                @click="openAccount(row)"
                @keydown.enter="openAccount(row)"
              >
                <td class="p-mono-cell">{{ row.accountCode }}</td>
                <td :style="{ paddingLeft: row.accountCode.length > 4 ? '28px' : '8px' }">
                  {{ row.name }}
                </td>
                <td>{{ row.accountType }}</td>
                <td>{{ row.level }}</td>
                <td class="p-muted-cell">{{ row.auxTypes || "—" }}</td>
              </tr>
            </tbody>
          </table>
        </div>
      </div>
    </template>

    <template v-else>
      <div class="p-period-grid">
        <article v-for="period in periods" :key="period.period" class="p-card p-period-card">
          <div class="p-card-head">
            <div class="p-card-title">{{ period.period }}</div>
            <span class="p-status" :class="period.status === 'open' ? 'is-open' : 'is-settled'">{{
              period.status === "open" ? "开放" : "已关账"
            }}</span>
          </div>
          <p class="p-period-range">{{ period.start }} → {{ period.end }}</p>
          <div class="p-period-stats">
            <div>
              <span>凭证</span><b>{{ period.journalCount }}</b>
            </div>
            <div>
              <span>借方</span><b class="num">{{ formatMoney(period.debitCents) }}</b>
            </div>
            <div>
              <span>贷方</span><b class="num">{{ formatMoney(period.creditCents) }}</b>
            </div>
          </div>
          <div class="p-period-foot">
            <span :class="{ ok: period.balanced, danger: !period.balanced }">{{
              period.balanced ? "借贷平衡 ✓" : "借贷不平衡"
            }}</span>
            <button
              v-if="period.status === 'open'"
              class="p-btn small primary"
              type="button"
              @click="doClose(period.period)"
            >
              关账
            </button>
            <button v-else class="p-btn small" type="button" @click="doReopen(period.period)">
              反关账
            </button>
          </div>
        </article>
      </div>
    </template>

    <div v-if="journalOpen" class="p-scrim" @click="closeJournal"></div>
    <aside
      class="p-drawer"
      :class="{ 'is-open': journalOpen }"
      role="dialog"
      aria-modal="true"
      aria-label="记账凭证详情"
    >
      <template v-if="selectedJournal">
        <div class="p-drawer-head">
          <div class="p-drawer-title">
            <b>{{ selectedJournal.journalNo }}</b
            ><span>{{ selectedJournal.voucherDate }} · {{ selectedJournal.period }}</span>
          </div>
          <div class="p-drawer-nav">
            <button type="button" class="p-drawer-close" aria-label="关闭" @click="closeJournal">
              <PIcon name="close" :size="14" />
            </button>
          </div>
        </div>
        <div class="p-drawer-body">
          <div class="p-drawer-section" style="margin-top: 0">
            <h4>凭证头</h4>
            <div class="p-field-row">
              <label>摘要</label>
              <div class="p-field-value">{{ selectedJournal.summary }}</div>
            </div>
            <div class="p-field-row">
              <label>状态</label>
              <div class="p-field-value">
                <span class="p-status" :class="journalStatus(selectedJournal).cls">{{
                  journalStatus(selectedJournal).label
                }}</span>
              </div>
            </div>
            <div class="p-field-row">
              <label>借贷合计</label>
              <div class="p-field-value num">
                {{ formatMoney(journalDebit(selectedJournal)) }} /
                {{ formatMoney(journalCredit(selectedJournal)) }}
              </div>
            </div>
          </div>
          <div class="p-drawer-section">
            <h4>分录</h4>
            <table class="p-table p-journal-lines">
              <thead>
                <tr>
                  <th>科目</th>
                  <th>摘要</th>
                  <th class="p-align-right">借</th>
                  <th class="p-align-right">贷</th>
                </tr>
              </thead>
              <tbody>
                <tr v-for="(line, index) in selectedJournal.lines" :key="index">
                  <td>
                    <b>{{ line.accountCode }}</b> {{ line.accountName }}
                  </td>
                  <td>{{ line.summary }}</td>
                  <td class="p-align-right num">
                    {{ line.debitCents ? formatMoney(line.debitCents) : "—" }}
                  </td>
                  <td class="p-align-right num">
                    {{ line.creditCents ? formatMoney(line.creditCents) : "—" }}
                  </td>
                </tr>
              </tbody>
            </table>
          </div>
          <div class="p-drawer-section">
            <h4>关联（journal_links）</h4>
            <div
              v-for="link in selectedJournal.links"
              :key="`${link.type}-${link.no}`"
              class="p-link-row"
            >
              <span
                class="p-status"
                :class="link.type === 'document' ? 'is-reviewed' : 'is-settled'"
                >{{ link.type === "document" ? "单据" : "流水" }}</span
              >
              <span class="num">{{ link.no }}</span>
              <PIcon name="chevronRight" :size="11" />
            </div>
          </div>
          <div class="p-drawer-note">
            凭证字号、日期、批次只存在记账凭证；单据只通过 journal_links 关联，不双写。
          </div>
        </div>
        <div class="p-drawer-foot">
          <button class="p-btn" type="button" @click="printJournal">打印</button>
          <button class="p-btn" type="button" @click="closeJournal">关闭</button>
          <button
            v-if="selectedJournal.status === 'draft'"
            class="p-btn"
            type="button"
            @click="openEditJournal"
          >
            编辑
          </button>
          <button class="p-btn" type="button" @click="voidSelectedJournal">作废</button>
          <button class="p-btn primary" type="button" @click="postSelectedJournal">记账</button>
        </div>
      </template>
    </aside>

    <div v-if="newJournalOpen" class="p-modal-scrim" @click.self="newJournalOpen = false">
      <div class="p-modal" role="dialog" aria-modal="true" aria-label="新建凭证">
        <div class="p-modal-head">
          <div>
            <b>新建记账凭证</b>
            <span>两行分录；保存为草稿，记账后进入试算平衡</span>
          </div>
          <button type="button" aria-label="关闭" @click="newJournalOpen = false">×</button>
        </div>
        <div class="p-field-row">
          <label>日期</label>
          <PDatePicker v-model="journalForm.voucherDate" />
        </div>
        <div class="p-field-row">
          <label>摘要</label>
          <input v-model="journalForm.summary" class="p-field-input" placeholder="凭证摘要" />
        </div>
        <div class="p-field-row">
          <label>借方科目</label>
          <PSelect v-model="journalForm.debitAccount" :options="accounts" />
        </div>
        <div class="p-field-row">
          <label>贷方科目</label>
          <PSelect v-model="journalForm.creditAccount" :options="accounts" />
        </div>
        <div class="p-field-row">
          <label>金额（元）</label>
          <input
            v-model="journalForm.amount"
            class="p-field-input"
            type="number"
            min="0"
            step="0.01"
          />
        </div>
        <div class="p-journal-foot">
          <button class="p-btn" type="button" @click="newJournalOpen = false">取消</button>
          <button class="p-btn primary" type="button" @click="submitJournal">创建凭证</button>
        </div>
      </div>
    </div>
    <div v-if="accountEditOpen" class="p-modal-scrim" @click.self="accountEditOpen = false">
      <div class="p-modal" role="dialog" aria-modal="true" aria-label="科目编辑">
        <div class="p-modal-head">
          <div>
            <b>{{ accountEditing ? "编辑科目" : "新建科目" }}</b>
            <span>科目编码唯一；保存后立即进入科目表</span>
          </div>
          <button type="button" aria-label="关闭" @click="accountEditOpen = false">×</button>
        </div>
        <div class="p-field-row">
          <label>科目编码</label>
          <input v-model="accountForm.code" class="p-field-input" :readonly="accountEditing" />
        </div>
        <div class="p-field-row">
          <label>科目名称</label>
          <input v-model="accountForm.name" class="p-field-input" />
        </div>
        <div class="p-field-row">
          <label>类型</label>
          <PSelect v-model="accountForm.type" :options="ACCOUNT_TYPE_OPTIONS" />
        </div>
        <div class="p-field-row">
          <label>上级科目</label>
          <input v-model="accountForm.parentCode" class="p-field-input" placeholder="可空" />
        </div>
        <div class="p-field-row">
          <label>辅助核算</label>
          <input
            v-model="accountForm.auxTypes"
            class="p-field-input"
            placeholder="如 往来 / 项目"
          />
        </div>
        <div v-if="accountError" class="p-inline-note danger">{{ accountError }}</div>
        <div class="p-journal-foot">
          <button class="p-btn" type="button" @click="accountEditOpen = false">取消</button>
          <button class="p-btn primary" type="button" @click="saveAccount">保存</button>
        </div>
      </div>
    </div>

    <div v-if="editJournalOpen" class="p-modal-scrim" @click.self="editJournalOpen = false">
      <div
        class="p-modal p-journal-edit-modal"
        role="dialog"
        aria-modal="true"
        aria-label="编辑凭证"
      >
        <div class="p-modal-head">
          <div>
            <b>编辑记账凭证</b>
            <span>只有草稿可编辑；借贷必须平衡</span>
          </div>
          <button type="button" aria-label="关闭" @click="editJournalOpen = false">×</button>
        </div>
        <div class="p-field-row">
          <label>日期</label>
          <PDatePicker v-model="editJournalForm.voucherDate" />
        </div>
        <div class="p-field-row">
          <label>摘要</label>
          <input v-model="editJournalForm.summary" class="p-field-input" />
        </div>
        <div class="p-journal-lines-edit">
          <div class="p-journal-line-head">
            <span>科目</span><span>摘要</span><span>借</span><span>贷</span><span></span>
          </div>
          <div
            v-for="(line, index) in editJournalForm.lines"
            :key="index"
            class="p-journal-line-row"
          >
            <PSelect v-model="line.accountCode" :options="accounts" />
            <input v-model="line.summary" class="p-field-input" />
            <input v-model="line.debit" class="p-field-input" type="number" min="0" step="0.01" />
            <input v-model="line.credit" class="p-field-input" type="number" min="0" step="0.01" />
            <button
              type="button"
              :disabled="editJournalForm.lines.length <= 2"
              @click="removeJournalLine(index)"
            >
              ×
            </button>
          </div>
          <div class="p-journal-line-foot">
            <button class="p-btn small" type="button" @click="addJournalLine">+ 加一行</button>
            <span>
              借 {{ formatMoney(editDebitTotal()) }} · 贷 {{ formatMoney(editCreditTotal()) }}
            </span>
          </div>
        </div>
        <div v-if="editJournalError" class="p-inline-note danger">{{ editJournalError }}</div>
        <div class="p-journal-foot">
          <button class="p-btn" type="button" @click="editJournalOpen = false">取消</button>
          <button class="p-btn primary" type="button" @click="saveEditJournal">保存</button>
        </div>
      </div>
    </div>
  </div>
</template>

<style scoped>
.p-inline-note {
  margin-top: 10px;
  padding: 8px 10px;
  border: 1px solid #c7d7ff;
  border-radius: 8px;
  background: #f2f6ff;
  color: #274690;
  font-size: 10.5px;
}
.p-inline-note.danger {
  border-color: #fecaca;
  background: #fef2f2;
  color: #b91c1c;
}
.p-readonly-row {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: 8px;
  margin-bottom: 10px;
  padding: 9px 12px;
  border: 1px solid #dbe4ff;
  border-radius: 8px;
  background: #f4f7ff;
  color: #3b4a68;
  font-size: 10.5px;
}
.p-readonly-row.subtle {
  border-color: var(--p-line);
  background: #fafbfc;
  color: var(--p-muted);
}
.p-readonly-row button {
  height: 24px;
  padding: 0 8px;
  border: 1px solid #c7d4f8;
  border-radius: 5px;
  background: #fff;
  color: var(--p-accent);
  font-size: 9.5px;
  cursor: pointer;
}
.p-readonly-row .muted {
  color: var(--p-muted-2);
}
.p-editable-row {
  cursor: pointer;
}
.p-editable-row:hover td {
  background: #f7f9ff;
}
.p-journal-edit-modal {
  width: 760px;
}
.p-journal-lines-edit {
  margin-top: 8px;
  border: 1px solid var(--p-line);
  border-radius: 8px;
  overflow: hidden;
}
.p-journal-line-head,
.p-journal-line-row {
  display: grid;
  grid-template-columns: 150px minmax(120px, 1fr) 90px 90px 28px;
  gap: 6px;
  align-items: center;
  padding: 6px 8px;
}
.p-journal-line-head {
  background: #fafbfc;
  color: var(--p-muted);
  font-size: 9px;
}
.p-journal-line-row {
  border-top: 1px solid var(--p-line-2);
}
.p-journal-line-row .p-field-input,
.p-journal-line-row .p-select {
  height: 28px;
}
.p-journal-line-row button {
  height: 24px;
  border: 1px solid var(--p-line);
  border-radius: 5px;
  background: #fff;
  color: var(--p-muted);
  cursor: pointer;
}
.p-journal-line-foot {
  display: flex;
  align-items: center;
  justify-content: space-between;
  padding: 8px;
  border-top: 1px solid var(--p-line-2);
  background: #fafbfc;
  color: var(--p-muted);
  font-size: 10px;
}
.p-journal-foot {
  display: flex;
  justify-content: flex-end;
  gap: 8px;
  margin-top: 14px;
  padding-top: 12px;
  border-top: 1px solid var(--p-line);
}
</style>

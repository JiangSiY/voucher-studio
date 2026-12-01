<script setup lang="ts">
import { computed, ref } from "vue";
import PIcon from "../PIcon.vue";
import {
  accountingTab,
  closePeriod,
  formatMoney,
  journals,
  periods,
  showToast,
  trialBalance,
  trialTotals,
} from "../store";
import type { JournalRow } from "../types";

const selectedJournal = ref<JournalRow | null>(null);
const journalOpen = ref(false);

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

function accountType(code: string): string {
  if (code.startsWith("1")) return "资产";
  if (code.startsWith("2")) return "负债";
  if (code.startsWith("4")) return "权益";
  if (code.startsWith("6")) return "损益";
  return "其他";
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

function doClose(period: string): void {
  const target = periods.find((item) => item.period === period);
  if (target) closePeriod(target);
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
        <button class="p-btn" type="button" @click="showToast('原型未接入新建凭证')">
          <PIcon name="plus" :size="14" />新建凭证
        </button>
        <button class="p-btn" type="button" @click="showToast('原型未接入导出')">
          <PIcon name="download" :size="14" />导出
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
        <div class="p-chip on">2026-10<PIcon name="chevronDown" :size="11" /></div>
        <div class="p-chip">全部科目<PIcon name="chevronDown" :size="11" /></div>
        <div class="p-spacer"></div>
        <span class="p-check-badge" :class="{ bad: !balanced }">
          <PIcon :name="balanced ? 'checkCircle' : 'alert'" :size="13" />
          {{ balanced ? "期初 + 本期 = 期末 · 借贷相等" : "试算不平衡" }}
        </span>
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
              <tr v-for="row in trialBalance" :key="row.accountCode">
                <td class="p-mono-cell">{{ row.accountCode }}</td>
                <td :style="{ paddingLeft: row.accountCode.length > 4 ? '28px' : '8px' }">
                  {{ row.accountName }}
                </td>
                <td>{{ accountType(row.accountCode) }}</td>
                <td>{{ row.accountCode.length > 4 ? 2 : 1 }}</td>
                <td class="p-muted-cell">
                  {{
                    row.accountCode === "1122" ? "往来" : row.accountCode === "1601" ? "项目" : "—"
                  }}
                </td>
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
            <span v-else class="p-muted">已锁定</span>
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
          <button class="p-btn" type="button" @click="closeJournal">关闭</button>
          <button class="p-btn" type="button" @click="showToast('原型未接入反记账')">反记账</button>
          <button class="p-btn primary" type="button" @click="showToast('原型未接入凭证编辑器')">
            编辑凭证
          </button>
        </div>
      </template>
    </aside>
  </div>
</template>

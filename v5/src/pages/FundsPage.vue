<script setup lang="ts">
import { computed, reactive, ref, watch } from "vue";
import PIcon from "../PIcon.vue";
import PDatePicker from "../components/PDatePicker.vue";
import PSelect from "../components/PSelect.vue";
import {
  createSettlement,
  findPayment,
  formatMoney,
  fundsTab,
  loadAll,
  parties,
  payments,
  paymentCandidates,
  paymentStatusMeta,
  projects,
  reverseSettlement,
  settlements,
  showToast,
} from "../store";
import type { PaymentRow } from "../types";

function resetFilters(): void {
  filterPeriod.value = "";
  filterDirection.value = "";
  filterAccount.value = "";
  onlyUnallocated.value = false;
  filterPanelOpen.value = false;
}

function downloadPayments(): void {
  window.location.href = "/api/exports/payments.csv";
}

const selectedPaymentNo = ref(
  payments.find((payment) => payment.unallocatedCents > 0)?.paymentNo ??
    payments[0]?.paymentNo ??
    "",
);
const allocations = reactive<Record<string, string>>({});
const filterPeriod = ref("2026-10");
const filterDirection = ref("");
const filterAccount = ref("");
const onlyUnallocated = ref(false);
const filterPanelOpen = ref(false);
const newPaymentOpen = ref(false);
const newPaymentForm = reactive({
  direction: "in",
  payDate: new Date().toISOString().slice(0, 10),
  account: "银行转账",
  amount: "0",
  partyNo: "",
  projectNo: "",
  note: "",
});

const periodOptions = computed(() =>
  [...new Set(payments.map((payment) => payment.period).filter(Boolean))].sort(),
);
const accountOptions = computed(() =>
  [...new Set(payments.map((payment) => payment.account).filter(Boolean))].sort(),
);
const partyOptions = computed(() =>
  parties.map((party) => ({ value: party.partyNo, label: party.name })),
);
const projectOptions = computed(() =>
  projects.map((project) => ({ value: project.projectNo, label: project.name })),
);
/** 收 / 付：值是 in/out，标签是中文 */
const DIRECTION_IN_OUT_OPTIONS = [
  { value: "in", label: "收" },
  { value: "out", label: "付" },
];
const paymentOptions = computed(() =>
  payments.map((payment) => ({
    value: payment.paymentNo,
    label: `${payment.paymentNo} · ${payment.direction === "in" ? "收" : "付"} · ${formatMoney(payment.amountCents)}`,
  })),
);
const filteredPayments = computed(() =>
  payments.filter((payment) => {
    if (filterPeriod.value && payment.period !== filterPeriod.value) return false;
    if (filterDirection.value && payment.direction !== filterDirection.value) return false;
    if (filterAccount.value && payment.account !== filterAccount.value) return false;
    if (onlyUnallocated.value && payment.unallocatedCents <= 0) return false;
    return true;
  }),
);
const selectedPayment = computed(() => findPayment(selectedPaymentNo.value) ?? null);
const candidates = computed(() => paymentCandidates(selectedPaymentNo.value));
const activeSettlements = computed(() =>
  settlements.filter((item) => item.paymentNo === selectedPaymentNo.value && !item.voidedAt),
);

const allocationTotal = computed(() => {
  return candidates.value.reduce((sum, doc) => {
    const value = Number(allocations[doc.docNo] ?? 0);
    return sum + (Number.isFinite(value) ? Math.round(value * 100) : 0);
  }, 0);
});
const remaining = computed(() =>
  selectedPayment.value ? selectedPayment.value.unallocatedCents - allocationTotal.value : 0,
);
const overAllocated = computed(() => remaining.value < 0);
const invalidRows = computed(() =>
  candidates.value.filter((doc) => {
    const value = Number(allocations[doc.docNo] ?? 0);
    return Number.isFinite(value) && Math.round(value * 100) > doc.unsettledCents;
  }),
);

const unallocatedPayments = computed(() =>
  payments.filter((payment) => payment.unallocatedCents > 0),
);

watch(
  selectedPaymentNo,
  () => {
    for (const key of Object.keys(allocations)) delete allocations[key];
  },
  { immediate: true },
);

function selectPayment(payment: PaymentRow, goSettle = false): void {
  selectedPaymentNo.value = payment.paymentNo;
  if (goSettle) fundsTab.value = "settle";
}

function autoAllocate(): void {
  if (!selectedPayment.value) return;
  let left = selectedPayment.value.unallocatedCents;
  for (const doc of candidates.value) {
    if (left <= 0) break;
    const amount = Math.min(left, doc.unsettledCents);
    allocations[doc.docNo] = (amount / 100).toFixed(2);
    left -= amount;
  }
}

function openNewPayment(): void {
  Object.assign(newPaymentForm, {
    direction: "in",
    payDate: new Date().toISOString().slice(0, 10),
    account: "银行转账",
    amount: "0",
    partyNo: "",
    projectNo: "",
    note: "",
  });
  newPaymentOpen.value = true;
}

async function submitPayment(): Promise<void> {
  const amount = Math.round((Number(newPaymentForm.amount) || 0) * 100);
  if (amount <= 0) {
    showToast("金额必须大于 0");
    return;
  }
  try {
    const response = await fetch("/api/payments", {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({
        direction: newPaymentForm.direction,
        payDate: newPaymentForm.payDate,
        account: newPaymentForm.account,
        amountCents: amount,
        partyNo: newPaymentForm.partyNo,
        projectNo: newPaymentForm.projectNo,
        note: newPaymentForm.note,
      }),
    });
    const payload = (await response.json().catch(() => ({}))) as { message?: string };
    if (!response.ok) throw new Error(payload.message ?? "创建失败");
    newPaymentOpen.value = false;
    await loadAll();
    fundsTab.value = "payments";
    showToast("流水已创建");
  } catch (error) {
    showToast(error instanceof Error ? error.message : String(error));
  }
}

async function submit(): Promise<void> {
  if (overAllocated.value) {
    showToast("超额核销：请检查本次合计");
    return;
  }
  if (invalidRows.value.length) {
    showToast("有单据的核销金额超过未结");
    return;
  }
  const payload = candidates.value
    .map((doc) => ({
      docNo: doc.docNo,
      amountCents: Math.round(Number(allocations[doc.docNo] ?? 0) * 100),
    }))
    .filter((item) => item.amountCents > 0);
  const result = await createSettlement(selectedPaymentNo.value, payload);
  if (!result.ok) {
    showToast(result.message);
    return;
  }
  for (const key of Object.keys(allocations)) delete allocations[key];
  showToast("核销已创建，单据结算状态已刷新");
}

async function reverse(settlementNo: string, seq: number): Promise<void> {
  if (await reverseSettlement(settlementNo, seq)) {
    showToast("已反核销，余额已恢复");
  }
}
</script>

<template>
  <div class="p-content">
    <div class="p-page-head">
      <div>
        <h1>资金<span class="p-proto">V5</span></h1>
        <p>流水是实际现金；核销把现金分配到单据；未核销池负责“钱到了但没挂单”</p>
      </div>
      <div class="p-page-actions">
        <button class="p-btn primary" type="button" @click="openNewPayment">
          <PIcon name="plus" :size="14" />记一笔流水
        </button>
        <button class="p-btn" type="button" @click="downloadPayments">
          <PIcon name="download" :size="14" />导出
        </button>
      </div>
    </div>

    <div class="p-tabs" role="tablist" aria-label="资金视图">
      <button
        class="p-tab"
        :class="{ on: fundsTab === 'payments' }"
        type="button"
        @click="fundsTab = 'payments'"
      >
        资金流水<b>{{ payments.length }}</b>
      </button>
      <button
        class="p-tab"
        :class="{ on: fundsTab === 'settle' }"
        type="button"
        @click="fundsTab = 'settle'"
      >
        核销台<b>{{ unallocatedPayments.length }}</b>
      </button>
      <button
        class="p-tab"
        :class="{ on: fundsTab === 'unallocated' }"
        type="button"
        @click="fundsTab = 'unallocated'"
      >
        未核销池<b>{{ unallocatedPayments.length }}</b>
      </button>
    </div>

    <template v-if="fundsTab === 'payments'">
      <div class="p-toolbar">
        <PSelect
          v-model="filterPeriod"
          size="chip"
          label="期间"
          all-label="全部"
          :options="periodOptions"
          :active="true"
        />
        <PSelect
          v-model="filterDirection"
          size="chip"
          label="收 / 付"
          all-label="全部"
          :options="DIRECTION_IN_OUT_OPTIONS"
        />
        <PSelect
          v-model="filterAccount"
          size="chip"
          label="账户"
          all-label="全部"
          :options="accountOptions"
        />
        <div class="p-spacer"></div>
        <button
          class="p-chip"
          type="button"
          :aria-expanded="filterPanelOpen"
          @click="filterPanelOpen = !filterPanelOpen"
        >
          <PIcon name="filter" :size="11" />筛选
        </button>
      </div>
      <div v-if="filterPanelOpen" class="p-filter-panel">
        <label>
          <input v-model="onlyUnallocated" type="checkbox" />
          只看未核销
        </label>
        <button class="p-btn small" type="button" @click="resetFilters">重置筛选</button>
      </div>
      <div class="p-table-card">
        <div class="p-table-top">
          <div class="title">
            <PIcon name="wallet" :size="12" />全部流水<b>{{ filteredPayments.length }}</b>
          </div>
          <div class="p-spacer"></div>
          <div class="scroll-hint">横向滚动查看更多 →</div>
        </div>
        <div class="p-table-scroll">
          <table class="p-table">
            <colgroup>
              <col style="width: 112px" />
              <col style="width: 76px" />
              <col style="width: 44px" />
              <col style="width: 124px" />
              <col style="width: 96px" />
              <col style="width: 84px" />
              <col style="width: 84px" />
              <col style="width: 84px" />
              <col style="width: 96px" />
              <col style="width: 130px" />
              <col style="width: 80px" />
              <col style="width: 180px" />
              <col style="width: 80px" />
            </colgroup>
            <thead>
              <tr>
                <th class="p-freeze p-freeze-first">流水号</th>
                <th>日期</th>
                <th>方向</th>
                <th>往来</th>
                <th class="p-align-right">金额</th>
                <th class="p-align-right">已核销</th>
                <th class="p-align-right">未核销</th>
                <th>核销状态</th>
                <th>账户</th>
                <th>项目</th>
                <th>归档</th>
                <th>备注</th>
                <th>操作</th>
              </tr>
            </thead>
            <tbody>
              <tr v-for="payment in filteredPayments" :key="payment.paymentNo">
                <td class="p-mono-cell p-freeze p-freeze-first">{{ payment.paymentNo }}</td>
                <td class="num">{{ payment.payDate }}</td>
                <td>
                  <span class="p-direction" :class="payment.direction">
                    {{ payment.direction === "in" ? "收" : "付" }}
                  </span>
                </td>
                <td>{{ payment.partyName }}</td>
                <td class="p-align-right num">{{ formatMoney(payment.amountCents) }}</td>
                <td class="p-align-right num">{{ formatMoney(payment.allocatedCents) }}</td>
                <td class="p-align-right num" :class="{ danger: payment.unallocatedCents > 0 }">
                  {{ formatMoney(payment.unallocatedCents) }}
                </td>
                <td>
                  <span class="p-status" :class="paymentStatusMeta(payment.allocationStatus).cls">{{
                    payment.allocationStatus
                  }}</span>
                </td>
                <td>{{ payment.account }}</td>
                <td class="p-muted-cell">{{ payment.projectName || "—" }}</td>
                <td class="p-muted-cell">{{ payment.archiveStatus }}</td>
                <td class="p-muted-cell">{{ payment.note }}</td>
                <td>
                  <button class="p-text-btn" type="button" @click="selectPayment(payment, true)">
                    去核销<PIcon name="chevronRight" :size="10" />
                  </button>
                </td>
              </tr>
            </tbody>
          </table>
        </div>
        <div class="p-table-foot">
          <span>共 {{ filteredPayments.length }} 条 · 每页 50 条</span>
          <div class="p-pager"><span class="on">1</span></div>
        </div>
      </div>
    </template>

    <template v-else-if="fundsTab === 'settle'">
      <div class="p-settle-grid">
        <aside class="p-card p-payment-card">
          <div class="p-card-head">
            <div class="p-card-title">选择流水</div>
            <span class="p-card-sub">未核销 {{ unallocatedPayments.length }} 笔</span>
          </div>
          <PSelect
            v-model="selectedPaymentNo"
            class="p-settle-picker"
            placeholder="选择流水"
            :options="paymentOptions"
          />
          <template v-if="selectedPayment">
            <div class="p-payment-hero">
              <span class="p-direction" :class="selectedPayment.direction">{{
                selectedPayment.direction === "in" ? "收款" : "付款"
              }}</span>
              <b class="num">{{ formatMoney(selectedPayment.amountCents) }}</b>
              <span
                >{{ selectedPayment.partyName }} ·
                {{ selectedPayment.projectName || "公司费用" }}</span
              >
            </div>
            <div class="p-payment-metrics">
              <div>
                <span>已核销</span
                ><b class="num">{{ formatMoney(selectedPayment.allocatedCents) }}</b>
              </div>
              <div>
                <span>未核销</span
                ><b class="num warn">{{ formatMoney(selectedPayment.unallocatedCents) }}</b>
              </div>
            </div>
            <div class="p-payment-meta">
              <div>
                <span>日期 / 账户</span
                ><b>{{ selectedPayment.payDate }} · {{ selectedPayment.account }}</b>
              </div>
              <div>
                <span>备注</span><b>{{ selectedPayment.note }}</b>
              </div>
            </div>
            <div class="p-settle-existing">
              <h4>已有核销</h4>
              <div v-if="!activeSettlements.length" class="p-muted">尚未核销</div>
              <div
                v-for="settlement in activeSettlements"
                :key="`${settlement.settlementNo}-${settlement.seq}`"
                class="p-settlement-row"
              >
                <span class="num">{{ settlement.documentNo }}</span>
                <span class="num">{{ formatMoney(settlement.amountCents) }}</span>
                <button type="button" @click="reverse(settlement.settlementNo, settlement.seq)">
                  反核销
                </button>
              </div>
            </div>
          </template>
        </aside>

        <div class="p-card p-settle-main">
          <div class="p-card-head">
            <div class="p-card-title">候选单据 <span>同往来 / 同项目优先</span></div>
            <button class="p-card-link" type="button" @click="autoAllocate">自动分配</button>
          </div>
          <div class="p-table-scroll settle-scroll">
            <table class="p-table">
              <colgroup>
                <col style="width: 112px" />
                <col style="width: 76px" />
                <col style="width: 150px" />
                <col style="width: 100px" />
                <col style="width: 96px" />
                <col style="width: 100px" />
                <col style="width: 90px" />
              </colgroup>
              <thead>
                <tr>
                  <th>单据号</th>
                  <th>日期</th>
                  <th>往来 / 摘要</th>
                  <th class="p-align-right">净额</th>
                  <th class="p-align-right">未结</th>
                  <th class="p-align-right">本次核销</th>
                  <th>结算状态</th>
                </tr>
              </thead>
              <tbody>
                <tr
                  v-for="doc in candidates"
                  :key="doc.docNo"
                  :class="{
                    'is-over': Number(allocations[doc.docNo] ?? 0) * 100 > doc.unsettledCents,
                  }"
                >
                  <td class="p-mono-cell">{{ doc.docNo }}</td>
                  <td class="num">{{ doc.docDate }}</td>
                  <td>
                    <b>{{ doc.partyName }}</b
                    ><span class="p-cell-sub">{{ doc.summary }}</span>
                  </td>
                  <td class="p-align-right num">{{ formatMoney(doc.netCents) }}</td>
                  <td class="p-align-right num">{{ formatMoney(doc.unsettledCents) }}</td>
                  <td class="p-align-right">
                    <input
                      v-model="allocations[doc.docNo]"
                      class="p-cell-input"
                      type="number"
                      step="0.01"
                      placeholder="0.00"
                    />
                  </td>
                  <td>
                    <span
                      class="p-status"
                      :class="doc.settlementStatus === '已结清' ? 'is-settled' : 'is-open'"
                      >{{ doc.settlementStatus }}</span
                    >
                  </td>
                </tr>
                <tr v-if="!candidates.length">
                  <td colspan="7" class="p-empty">没有可核销的单据</td>
                </tr>
              </tbody>
            </table>
          </div>
          <div class="p-settle-foot">
            <span
              >本次合计 <b class="num">{{ formatMoney(allocationTotal) }}</b></span
            >
            <span :class="{ danger: overAllocated }"
              >剩余 <b class="num">{{ formatMoney(remaining) }}</b></span
            >
            <span v-if="invalidRows.length" class="danger"
              >{{ invalidRows.length }} 行超过未结</span
            >
            <div class="p-spacer"></div>
            <button class="p-btn" type="button" @click="autoAllocate">自动分配</button>
            <button
              class="p-btn primary"
              type="button"
              :disabled="overAllocated || allocationTotal <= 0"
              @click="submit"
            >
              创建核销
            </button>
          </div>
        </div>
      </div>
    </template>

    <template v-else>
      <div class="p-table-card">
        <div class="p-table-top">
          <div class="title"><PIcon name="alert" :size="12" />钱已到 / 已付，但还没挂单据</div>
          <div class="p-spacer"></div>
          <div class="scroll-hint">按账龄排序</div>
        </div>
        <div class="p-table-scroll">
          <table class="p-table">
            <colgroup>
              <col style="width: 128px" />
              <col style="width: 92px" />
              <col style="width: 70px" />
              <col style="width: 150px" />
              <col style="width: 140px" />
              <col style="width: 112px" />
              <col style="width: 112px" />
              <col style="width: 100px" />
              <col style="width: 100px" />
            </colgroup>
            <thead>
              <tr>
                <th>流水号</th>
                <th>日期</th>
                <th>方向</th>
                <th>往来</th>
                <th>项目</th>
                <th class="p-align-right">金额</th>
                <th class="p-align-right">未核销</th>
                <th>账龄</th>
                <th>操作</th>
              </tr>
            </thead>
            <tbody>
              <tr v-for="payment in unallocatedPayments" :key="payment.paymentNo">
                <td class="p-mono-cell">{{ payment.paymentNo }}</td>
                <td class="num">{{ payment.payDate }}</td>
                <td>
                  <span class="p-direction" :class="payment.direction">{{
                    payment.direction === "in" ? "收" : "付"
                  }}</span>
                </td>
                <td>{{ payment.partyName }}</td>
                <td class="p-muted-cell">{{ payment.projectName || "公司费用" }}</td>
                <td class="p-align-right num">{{ formatMoney(payment.amountCents) }}</td>
                <td class="p-align-right num danger">
                  {{ formatMoney(payment.unallocatedCents) }}
                </td>
                <td>{{ Math.max(1, 31 - Number(payment.payDate.slice(8))) }} 天</td>
                <td>
                  <button class="p-text-btn" type="button" @click="selectPayment(payment, true)">
                    去核销<PIcon name="chevronRight" :size="10" />
                  </button>
                </td>
              </tr>
            </tbody>
          </table>
        </div>
      </div>
    </template>
    <div v-if="newPaymentOpen" class="p-modal-scrim" @click.self="newPaymentOpen = false">
      <div class="p-modal" role="dialog" aria-modal="true" aria-label="记一笔流水">
        <div class="p-modal-head">
          <div>
            <b>记一笔流水</b>
            <span>流水是实际现金；核销在核销台完成</span>
          </div>
          <button type="button" aria-label="关闭" @click="newPaymentOpen = false">×</button>
        </div>
        <div class="p-field-row">
          <label>方向</label>
          <PSelect v-model="newPaymentForm.direction" :options="DIRECTION_IN_OUT_OPTIONS" />
        </div>
        <div class="p-field-row">
          <label>日期</label>
          <PDatePicker v-model="newPaymentForm.payDate" />
        </div>
        <div class="p-field-row">
          <label>账户</label>
          <input v-model="newPaymentForm.account" class="p-field-input" />
        </div>
        <div class="p-field-row">
          <label>金额（元）</label>
          <input
            v-model="newPaymentForm.amount"
            class="p-field-input"
            type="number"
            min="0"
            step="0.01"
          />
        </div>
        <div class="p-field-row">
          <label>往来</label>
          <PSelect v-model="newPaymentForm.partyNo" all-label="不选往来" :options="partyOptions" />
        </div>
        <div class="p-field-row">
          <label>项目</label>
          <PSelect
            v-model="newPaymentForm.projectNo"
            all-label="不选项目"
            :options="projectOptions"
          />
        </div>
        <div class="p-field-row">
          <label>备注</label>
          <input v-model="newPaymentForm.note" class="p-field-input" />
        </div>
        <div class="p-new-payment-foot">
          <button class="p-btn" type="button" @click="newPaymentOpen = false">取消</button>
          <button class="p-btn primary" type="button" @click="submitPayment">创建流水</button>
        </div>
      </div>
    </div>
  </div>
</template>

<style scoped>
.p-settle-picker {
  margin-bottom: 10px;
}
.p-filter-panel {
  display: flex;
  align-items: center;
  gap: 12px;
  margin: 0 0 10px;
  padding: 10px 12px;
  border: 1px solid var(--p-line);
  border-radius: 8px;
  background: #fff;
  color: var(--p-muted);
  font-size: 10px;
}
.p-filter-panel label {
  display: flex;
  align-items: center;
  gap: 6px;
}
.p-new-payment-foot {
  display: flex;
  justify-content: flex-end;
  gap: 8px;
  margin-top: 14px;
  padding-top: 12px;
  border-top: 1px solid var(--p-line);
}
</style>

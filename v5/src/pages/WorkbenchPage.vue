<script setup lang="ts">
import { computed } from "vue";
import PIcon from "../PIcon.vue";
import {
  activePeriod,
  docStatusMeta,
  documents,
  formatCompactMoney,
  formatMoney,
  paymentStatusMeta,
  payments,
  periods,
} from "../store";
import type { PageKey } from "../types";

const emit = defineEmits<{
  navigate: [page: PageKey];
  "open-doc": [docNo: string];
}>();

const draftDocs = computed(() => documents.filter((doc) => doc.status === "draft"));
const unallocated = computed(() => payments.filter((payment) => payment.unallocatedCents > 0));
const unbooked = computed(() =>
  documents.filter((doc) => doc.glStatus === "未记账" && doc.status !== "voided"),
);
const activePeriodRow = computed(() =>
  periods.find((period) => period.period === activePeriod.value),
);
const todayLabel = new Date().toLocaleDateString("zh-CN", {
  year: "numeric",
  month: "long",
  day: "numeric",
  weekday: "long",
});

const receivableUnsettled = computed(() =>
  documents
    .filter((doc) => doc.direction === "receivable" && doc.status !== "voided")
    .reduce((sum, doc) => sum + doc.unsettledCents, 0),
);
const payableUnsettled = computed(() =>
  documents
    .filter((doc) => doc.direction === "payable" && doc.status !== "voided")
    .reduce((sum, doc) => sum + doc.unsettledCents, 0),
);
const cashIn = computed(() =>
  payments
    .filter((payment) => payment.direction === "in")
    .reduce((sum, payment) => sum + payment.amountCents, 0),
);
const cashOut = computed(() =>
  payments
    .filter((payment) => payment.direction === "out")
    .reduce((sum, payment) => sum + payment.amountCents, 0),
);

const recentDocs = computed(() =>
  [...documents].sort((a, b) => b.docDate.localeCompare(a.docDate)).slice(0, 5),
);
const recentPayments = computed(() =>
  [...payments].sort((a, b) => b.payDate.localeCompare(a.payDate)).slice(0, 5),
);

const queueItems = computed(() => [
  {
    key: "review",
    icon: "checkCircle",
    tone: "blue",
    label: "待复核单据",
    count: draftDocs.value.length,
    hint: "草稿单据，复核后才能归档",
    page: "documents" as PageKey,
  },
  {
    key: "unallocated",
    icon: "link",
    tone: "amber",
    label: "未核销流水",
    count: unallocated.value.length,
    hint: "钱已到 / 已付，但还没挂单据",
    page: "funds" as PageKey,
  },
  {
    key: "unbooked",
    icon: "scale",
    tone: "violet",
    label: "未记账单据",
    count: unbooked.value.length,
    hint: "已复核但还没有 journal_links",
    page: "accounting" as PageKey,
  },
  {
    key: "closing",
    icon: "calendar",
    tone: "green",
    label: "期间待关账",
    hint: activePeriodRow.value
      ? `${activePeriod.value} 试算平衡，可关账`
      : `${activePeriod.value} 尚未建立期间，可先建凭证`,
    count: activePeriodRow.value?.status === "open" ? 1 : 0,
    page: "accounting" as PageKey,
  },
]);
</script>

<template>
  <div class="p-content">
    <div class="p-page-head">
      <div>
        <h1>工作台</h1>
        <p>{{ todayLabel }} · 单据是事实，流水是现金</p>
      </div>
      <div class="p-page-actions">
        <button class="p-btn" type="button" @click="emit('navigate', 'funds')">
          <PIcon name="plus" :size="14" />记一笔流水
        </button>
        <button class="p-btn primary" type="button" @click="emit('navigate', 'documents')">
          <PIcon name="plus" :size="14" />新建单据
        </button>
      </div>
    </div>

    <section class="p-focus-card">
      <div class="p-focus-copy">
        <div class="p-eyebrow"><span class="pulse"></span>今日焦点</div>
        <h2>{{ draftDocs.length }} 张单据待复核 · {{ unallocated.length }} 笔流水未核销</h2>
        <p>先处理草稿单据，再把到账/付款核销到单据；{{ activePeriod }} 期间数据在会计页查看。</p>
        <div class="p-focus-actions">
          <button type="button" @click="emit('navigate', 'documents')">
            开始复核<PIcon name="arrowRight" :size="12" />
          </button>
          <button type="button" class="ghost" @click="emit('navigate', 'funds')">
            去核销<PIcon name="chevronRight" :size="12" />
          </button>
        </div>
      </div>
      <div class="p-focus-stats">
        <div>
          <b>{{ formatCompactMoney(receivableUnsettled) }}</b
          ><span>应收未收</span>
        </div>
        <div>
          <b>{{ formatCompactMoney(payableUnsettled) }}</b
          ><span>应付未付</span>
        </div>
        <div>
          <b>{{ formatCompactMoney(cashIn) }}</b
          ><span>本月流入</span>
        </div>
        <div>
          <b>{{ formatCompactMoney(cashOut) }}</b
          ><span>本月流出</span>
        </div>
      </div>
    </section>

    <div class="p-workbench-grid">
      <section class="p-card p-queue-card">
        <header class="p-card-head">
          <div class="p-card-title">需要处理</div>
          <span class="p-card-sub">4 类队列</span>
        </header>
        <div class="p-queue-list">
          <button
            v-for="item in queueItems"
            :key="item.key"
            type="button"
            class="p-queue-item"
            @click="emit('navigate', item.page)"
          >
            <span class="p-queue-icon" :class="item.tone"
              ><PIcon :name="item.icon" :size="15"
            /></span>
            <span class="p-queue-copy"
              ><b>{{ item.label }}</b
              ><span>{{ item.hint }}</span></span
            >
            <span class="p-queue-count">{{ item.count }}</span>
            <PIcon name="chevronRight" :size="12" class="p-queue-chev" />
          </button>
        </div>
      </section>

      <section class="p-card p-close-card">
        <header class="p-card-head">
          <div class="p-card-title">{{ activePeriod }} 关账</div>
          <span class="p-card-sub">试算平衡 ✓</span>
        </header>
        <div class="p-close-ring-row">
          <div class="p-close-ring"><b>82%</b></div>
          <div>
            <b class="p-close-title">还差 2 项</b>
            <p class="p-close-sub">流水核销 · 记账凭证</p>
          </div>
        </div>
        <div class="p-check-list">
          <div>
            <span class="ok"><PIcon name="check" :size="9" /></span>单据复核
            <em>{{ documents.length - draftDocs.length }} / {{ documents.length }}</em>
          </div>
          <div>
            <span class="warn"><PIcon name="clock" :size="9" /></span>流水核销
            <em class="warn">{{ payments.length - unallocated.length }} / {{ payments.length }}</em>
          </div>
          <div>
            <span class="warn"><PIcon name="clock" :size="9" /></span>记账凭证
            <em class="warn">{{ unbooked.length }} 张未记账</em>
          </div>
          <div>
            <span class="ok"><PIcon name="check" :size="9" /></span>试算平衡
            <em class="ok">借贷相等</em>
          </div>
        </div>
      </section>
    </div>

    <div class="p-workbench-grid two">
      <section class="p-card">
        <header class="p-card-head">
          <div class="p-card-title">最近单据</div>
          <button class="p-card-link" type="button" @click="emit('navigate', 'documents')">
            全部<PIcon name="chevronRight" :size="11" />
          </button>
        </header>
        <div class="p-mini-list">
          <button
            v-for="doc in recentDocs"
            :key="doc.docNo"
            type="button"
            class="p-mini-row"
            @click="emit('open-doc', doc.docNo)"
          >
            <span class="p-mini-date num">{{ doc.docDate.slice(5) }}</span>
            <span class="p-mini-main"
              ><b>{{ doc.partyName }}</b
              ><span>{{ doc.summary }}</span></span
            >
            <span class="p-mini-amount num">{{ formatMoney(doc.netCents) }}</span>
            <span class="p-status" :class="docStatusMeta(doc.status).cls">{{
              docStatusMeta(doc.status).label
            }}</span>
          </button>
        </div>
      </section>

      <section class="p-card">
        <header class="p-card-head">
          <div class="p-card-title">最近流水</div>
          <button class="p-card-link" type="button" @click="emit('navigate', 'funds')">
            全部<PIcon name="chevronRight" :size="11" />
          </button>
        </header>
        <div class="p-mini-list">
          <button
            v-for="payment in recentPayments"
            :key="payment.paymentNo"
            type="button"
            class="p-mini-row"
            @click="emit('navigate', 'funds')"
          >
            <span class="p-mini-date num">{{ payment.payDate.slice(5) }}</span>
            <span class="p-mini-main"
              ><b>{{ payment.partyName }}</b
              ><span>{{ payment.paymentNo }} · {{ payment.account }}</span></span
            >
            <span class="p-mini-amount num" :class="{ inflow: payment.direction === 'in' }"
              >{{ payment.direction === "in" ? "+" : "-"
              }}{{ formatMoney(payment.amountCents) }}</span
            >
            <span class="p-status" :class="paymentStatusMeta(payment.allocationStatus).cls">{{
              payment.allocationStatus
            }}</span>
          </button>
        </div>
      </section>
    </div>

    <section class="p-card p-cash-card">
      <header class="p-card-head">
        <div class="p-card-title">
          现金流入 / 流出 <span>{{ activePeriod }}</span>
        </div>
        <span class="p-card-sub">仅统计已核销到单据的流水</span>
      </header>
      <div class="p-cash-bars">
        <div class="p-cash-bar">
          <span>流入</span
          ><i class="in" :style="{ width: `${(cashIn / Math.max(cashIn, cashOut)) * 100}%` }"></i
          ><b>{{ formatMoney(cashIn) }}</b>
        </div>
        <div class="p-cash-bar">
          <span>流出</span
          ><i class="out" :style="{ width: `${(cashOut / Math.max(cashIn, cashOut)) * 100}%` }"></i
          ><b>{{ formatMoney(cashOut) }}</b>
        </div>
      </div>
    </section>
  </div>
</template>

<script setup lang="ts">
/**
 * 工作台（v0.27）：关键数据 + 分析图表 + 可下钻待办。
 *
 * B3 起全部接真实数据：`dashboard_overview`、`monthly_summary`、
 * `top_counterparties`、`tag_stats`、`data_health`、`dashboard_todos`、
 * `list_vouchers` 与 `list_export_batches`。
 * 本页不设新建/导入入口——那是数据页的唯一入口。
 */
import { computed, onMounted, ref } from "vue";
import { useRouter } from "vue-router";
import { api } from "../api/client";
import type {
  CounterpartyRow,
  DashboardOverview,
  DataHealth,
  ExportBatch,
  ExportCoverage,
  MonthlySummary,
  TagRow,
  Voucher,
} from "../api/client";
import { useInboxStore } from "../stores/inbox";
import { useModalRoute } from "../composables/useModalRoute";
import { toastError } from "../stores/toast";

const router = useRouter();
const inbox = useInboxStore();
const { open } = useModalRoute();

const now = new Date();
const hour = now.getHours();
const greeting = hour < 6 ? "夜深了" : hour < 12 ? "早上好" : hour < 18 ? "下午好" : "晚上好";
const dateText = now.toLocaleDateString("zh-CN", {
  month: "long",
  day: "numeric",
  weekday: "long",
});

const loading = ref(true);
const overview = ref<DashboardOverview | null>(null);
const months = ref<MonthlySummary[]>([]);
const customers = ref<CounterpartyRow[]>([]);
const categories = ref<TagRow[]>([]);
const health = ref<DataHealth | null>(null);
const recent = ref<Voucher[]>([]);
const exports = ref<ExportBatch[]>([]);
const bookedCount = ref(0);
const coverage = ref<ExportCoverage | null>(null);

type RangeKey = "month" | "3m" | "year";
const RANGES: { key: RangeKey; label: string }[] = [
  { key: "month", label: "本月" },
  { key: "3m", label: "近 3 月" },
  { key: "year", label: "今年" },
];
const range = ref<RangeKey>("month");
const rangeLabel = computed(() => RANGES.find((r) => r.key === range.value)?.label ?? "本月");
const rangeQuery = computed(() => {
  const { from, to } = rangeBounds();
  return `dateFrom=${from}&dateTo=${to}`;
});
type ChartMetric = "amount" | "count";
const chartMetric = ref<ChartMetric>("amount");
const hoveredPoint = ref<number | null>(null);

function ymd(d: Date): string {
  return `${d.getFullYear()}-${String(d.getMonth() + 1).padStart(2, "0")}-${String(d.getDate()).padStart(2, "0")}`;
}

function rangeBounds(): { from: string; to: string } {
  if (range.value === "year") {
    return {
      from: `${now.getFullYear()}-01-01`,
      to: `${now.getFullYear()}-12-31`,
    };
  }
  if (range.value === "3m") {
    const first = new Date(now.getFullYear(), now.getMonth() - 2, 1);
    const last = new Date(now.getFullYear(), now.getMonth() + 1, 0);
    return { from: ymd(first), to: ymd(last) };
  }
  const first = new Date(now.getFullYear(), now.getMonth(), 1);
  const last = new Date(now.getFullYear(), now.getMonth() + 1, 0);
  return { from: ymd(first), to: ymd(last) };
}

async function load() {
  const { from, to } = rangeBounds();
  const results = await Promise.allSettled([
    api.dashboardOverview(from, to, null),
    api.monthlySummary(12),
    // 传 dateFrom/dateTo 时后端忽略 months；用 0 表示「按日期区间」
    api.topCounterparties(0, 5, from, to),
    api.tagStats(0, 5, from, to),
    api.dataHealth(),
    api.listVouchers({ page: 1, pageSize: 5, sort: "updated_desc" }),
    api.listExportBatches(5),
    api.listVouchers({ page: 1, pageSize: 1, booked: false, noImage: false }),
    api.exportCoverage(from, to),
  ]);
  if (results[0].status === "fulfilled") overview.value = results[0].value;
  if (results[1].status === "fulfilled") months.value = results[1].value;
  if (results[2].status === "fulfilled") customers.value = results[2].value;
  if (results[3].status === "fulfilled") categories.value = results[3].value;
  if (results[4].status === "fulfilled") health.value = results[4].value;
  if (results[5].status === "fulfilled") recent.value = results[5].value.items;
  if (results[6].status === "fulfilled") exports.value = results[6].value;
  if (results[7].status === "fulfilled") bookedCount.value = results[7].value.total;
  if (results[8].status === "fulfilled") coverage.value = results[8].value;
  const failed = results.find((r) => r.status === "rejected");
  if (failed && failed.status === "rejected") toastError(failed.reason);
  loading.value = false;
}

onMounted(() => {
  void inbox.refresh();
  void load();
});

interface Todo {
  key: string;
  label: string;
  count: number;
  hint: string;
  to?: string;
  modal?: "duplicates";
}

const todos = computed<Todo[]>(() => {
  const t = inbox.todos;
  const h = health.value;
  const rows: Todo[] = [
    {
      key: "missing",
      label: "待补凭证",
      count: h?.noImageRequired ?? 0,
      hint: "新条目必须挂凭证，补齐后才能入账",
      to: "/data?view=missing",
    },
    {
      key: "legacy",
      label: "历史未补",
      count: h?.noImageOptional ?? 0,
      hint: "迁移豁免的说明/备忘条目，可补图",
      to: "/data?view=legacy",
    },
    {
      key: "ocr",
      label: "待识别",
      count: t?.ocrPending ?? 0,
      hint: "还有图片没跑识别",
      to: "/data?ocr=pending,failed",
    },
    {
      key: "amount",
      label: "缺金额",
      count: t?.amountMissing ?? 0,
      hint: "金额为空，核对前先补齐",
      to: "/data?amountEmpty=1",
    },
    {
      key: "stale",
      label: "陈旧草稿",
      count: t?.staleDrafts ?? 0,
      hint: `超过 ${t?.staleDraftDays ?? 7} 天未动`,
      to: "/data?stale=7",
    },
    {
      key: "dup",
      label: "疑似重复",
      count: t?.dupPairs ?? 0,
      hint: "同一笔可能录了两次",
      modal: "duplicates",
    },
    {
      key: "months",
      label: "未封账月份",
      count: t?.unlockedMonths ?? 0,
      hint: "封账后投影才稳定",
      to: "/accounting",
    },
  ];
  return rows.filter((r) => r.count > 0);
});

function go(t: Todo) {
  if (t.modal) open(t.modal);
  else if (t.to) void router.push(t.to);
}

function fmtMoney(cents: number | null | undefined): string {
  if (cents == null) return "—";
  return `¥${(cents / 100).toLocaleString("zh-CN", {
    minimumFractionDigits: 2,
    maximumFractionDigits: 2,
  })}`;
}

function fmtShortMoney(cents: number): string {
  if (cents >= 100_000_00) return `¥${(cents / 100 / 10000).toFixed(1)} 万`;
  return fmtMoney(cents);
}

const kpis = computed(() => {
  const ov = overview.value;
  const count = ov?.count ?? 0;
  const amount = ov?.amountCents ?? 0;
  const prevCount = ov?.prevCount ?? null;
  const prevAmount = ov?.prevAmountCents ?? null;
  const countDelta =
    prevCount == null
      ? "较上期 —"
      : `较上期 ${count - prevCount >= 0 ? "+" : ""}${count - prevCount}`;
  let amountDelta = "较上期 —";
  if (prevAmount && prevAmount > 0) {
    const pct = ((amount - prevAmount) / prevAmount) * 100;
    amountDelta = `较上期 ${pct >= 0 ? "+" : ""}${pct.toFixed(1)}%`;
  }
  return [
    {
      key: "count",
      label: `${rangeLabel.value}条目`,
      value: String(count),
      delta: countDelta,
      to: `/data?${rangeQuery.value}`,
    },
    {
      key: "amount",
      label: `${rangeLabel.value}金额`,
      value: fmtMoney(amount),
      delta: amountDelta,
      to: `/data?${rangeQuery.value}`,
    },
    {
      key: "booked",
      label: "待入账",
      value: String(bookedCount.value),
      delta: "台账已挂但未入账",
      to: "/data?view=booked",
    },
    {
      key: "exported",
      label: `${rangeLabel.value}已导出`,
      value: String(coverage.value?.exported ?? 0),
      delta: "已生成 PDF / 表格",
      to: `/data?exported=any&${rangeQuery.value}`,
    },
  ];
});

const trendValues = computed(() =>
  months.value.map((m) => (chartMetric.value === "amount" ? m.amountCents : m.count)),
);

interface ChartPoint {
  i: number;
  month: string;
  amountCents: number;
  count: number;
  x: number;
  y: number;
  leftPct: number;
  topPct: number;
}

const chartPoints = computed<ChartPoint[]>(() => {
  const vals = trendValues.value;
  if (vals.length < 2) return [];
  const max = Math.max(...vals, 1);
  return months.value.map((m, i) => {
    const value = vals[i] ?? 0;
    const x = (i / (vals.length - 1)) * 600;
    const y = 150 - (value / max) * 130;
    return {
      i,
      month: m.month,
      amountCents: m.amountCents,
      count: m.count,
      x,
      y,
      leftPct: (x / 600) * 100,
      topPct: (y / 160) * 100,
    };
  });
});

const trendPath = computed(() =>
  chartPoints.value
    .map((p, i) => `${i === 0 ? "M" : "L"}${p.x.toFixed(1)},${p.y.toFixed(1)}`)
    .join(" "),
);

const trendArea = computed(() => (trendPath.value ? `${trendPath.value} L600,160 L0,160 Z` : ""));

function pointLabel(p: ChartPoint): string {
  return `${p.month}：${fmtMoney(p.amountCents)}，${p.count} 张`;
}

function drillMonth(month: string): void {
  const [y, m] = month.split("-").map(Number);
  if (!y || !m) return;
  const last = new Date(y, m, 0).getDate();
  void router.push(`/data?dateFrom=${month}-01&dateTo=${month}-${String(last).padStart(2, "0")}`);
}

const customerRows = computed(() =>
  customers.value.map((c) => ({ name: c.name || "未填", value: fmtShortMoney(c.amountCents) })),
);

const categoryRows = computed(() => {
  const sum = categories.value.reduce((a, c) => a + c.amountCents, 0);
  if (!sum) return [];
  return categories.value.map((c) => ({
    name: c.tag || "未分类",
    pct: Math.round((c.amountCents / sum) * 100),
  }));
});

const recentRows = computed(() =>
  recent.value.map((v) => ({
    id: v.id,
    date: v.voucherDate,
    main: v.counterparty || v.description || "（未填）",
    amount: fmtMoney(v.amountCents),
    status: v.status,
  })),
);
</script>

<template>
  <div class="page">
    <div class="wb-hello">
      <h1 class="wb-greeting">{{ greeting }}</h1>
      <p class="wb-date">{{ dateText }} · 这是今天的账目概况</p>
    </div>

    <div class="wb-range segmented" role="group" aria-label="统计区间">
      <button
        v-for="r in RANGES"
        :key="r.key"
        class="seg-item"
        type="button"
        :class="{ active: range === r.key }"
        :aria-pressed="range === r.key"
        @click="
          range = r.key;
          void load();
        "
      >
        {{ r.label }}
      </button>
    </div>

    <section class="wb-kpis" :aria-label="`${rangeLabel}关键数据`">
      <button
        v-for="k in kpis"
        :key="k.key"
        class="wb-kpi"
        type="button"
        @click="router.push(k.to)"
      >
        <span class="wb-kpi-label">{{ k.label }}</span>
        <span class="wb-kpi-value">{{ loading ? "…" : k.value }}</span>
        <span class="wb-kpi-delta">{{ k.delta }}</span>
      </button>
    </section>

    <section class="wb-grid" aria-label="分析图表">
      <article class="wb-card wb-card--span2">
        <header class="wb-card-head">
          <h2 class="wb-card-title">近 12 个月</h2>
          <div class="wb-chart-metrics" role="group" aria-label="图表指标">
            <button
              type="button"
              :aria-pressed="chartMetric === 'amount'"
              :class="{ active: chartMetric === 'amount' }"
              @click="chartMetric = 'amount'"
            >
              金额
            </button>
            <button
              type="button"
              :aria-pressed="chartMetric === 'count'"
              :class="{ active: chartMetric === 'count' }"
              @click="chartMetric = 'count'"
            >
              张数
            </button>
          </div>
        </header>
        <div v-if="trendPath" class="wb-chart">
          <div class="wb-chart-plot">
            <svg
              viewBox="0 0 600 160"
              preserveAspectRatio="none"
              role="img"
              :aria-label="`近 12 个月${chartMetric === 'amount' ? '金额' : '张数'}趋势`"
            >
              <defs>
                <linearGradient id="wb-trend" x1="0" y1="0" x2="0" y2="1">
                  <stop offset="0%" stop-color="var(--accent)" stop-opacity=".22" />
                  <stop offset="100%" stop-color="var(--accent)" stop-opacity="0" />
                </linearGradient>
              </defs>
              <path :d="trendArea" fill="url(#wb-trend)" />
              <path :d="trendPath" fill="none" stroke="var(--accent)" stroke-width="2" />
            </svg>
            <button
              v-for="p in chartPoints"
              :key="p.month"
              class="wb-chart-hit"
              type="button"
              :style="{ left: `${p.leftPct}%`, top: `${p.topPct}%` }"
              :aria-label="pointLabel(p)"
              @mouseenter="hoveredPoint = p.i"
              @focus="hoveredPoint = p.i"
              @mouseleave="hoveredPoint = null"
              @blur="hoveredPoint = null"
              @click="drillMonth(p.month)"
            ></button>
            <div
              v-if="hoveredPoint !== null && chartPoints[hoveredPoint]"
              class="wb-chart-tip"
              role="status"
              :style="{
                left: `${chartPoints[hoveredPoint].leftPct}%`,
                top: `${chartPoints[hoveredPoint].topPct}%`,
              }"
            >
              {{ pointLabel(chartPoints[hoveredPoint]) }}
            </div>
          </div>
          <div class="wb-chart-axis">
            <span>{{ months[0]?.month.slice(5) }}</span>
            <span>{{ months[months.length - 1]?.month.slice(5) }}</span>
          </div>
        </div>
        <p v-else class="wb-empty">{{ loading ? "正在读取…" : "还没有足够的月度数据。" }}</p>
        <details class="wb-chart-table">
          <summary>数据表</summary>
          <table>
            <thead>
              <tr>
                <th scope="col">月份</th>
                <th scope="col">金额</th>
                <th scope="col">张数</th>
              </tr>
            </thead>
            <tbody>
              <tr v-for="m in months" :key="`t-${m.month}`">
                <td>{{ m.month }}</td>
                <td>{{ fmtMoney(m.amountCents) }}</td>
                <td>{{ m.count }}</td>
              </tr>
            </tbody>
          </table>
        </details>
      </article>

      <article class="wb-card">
        <header class="wb-card-head">
          <h2 class="wb-card-title">Top 5 客户</h2>
          <span class="wb-card-link">近 12 个月</span>
        </header>
        <ul v-if="customerRows.length" class="wb-rank">
          <li v-for="c in customerRows" :key="c.name">
            <span class="wb-rank-name">{{ c.name }}</span>
            <span class="wb-rank-value">{{ c.value }}</span>
          </li>
        </ul>
        <p v-else class="wb-empty">{{ loading ? "正在读取…" : "还没有客户数据。" }}</p>
      </article>

      <article class="wb-card">
        <header class="wb-card-head">
          <h2 class="wb-card-title">分类占比</h2>
          <span class="wb-card-link">近 12 个月</span>
        </header>
        <ul v-if="categoryRows.length" class="wb-rank">
          <li v-for="c in categoryRows" :key="c.name">
            <span class="wb-rank-name">{{ c.name }}</span>
            <span class="wb-rank-value">{{ c.pct }}%</span>
          </li>
        </ul>
        <p v-else class="wb-empty">{{ loading ? "正在读取…" : "还没有分类数据。" }}</p>
      </article>
    </section>

    <section class="wb-grid" aria-label="待办与最近">
      <article class="wb-card">
        <header class="wb-card-head">
          <h2 class="wb-card-title">该处理的事</h2>
        </header>
        <ul v-if="todos.length" class="wb-todos">
          <li v-for="t in todos" :key="t.key" class="wb-todo">
            <span class="wb-todo-main">
              <span class="wb-todo-label">{{ t.label }}</span>
              <span class="wb-todo-count">{{ t.count }}</span>
              <span class="wb-todo-hint">{{ t.hint }}</span>
            </span>
            <button class="wb-todo-action" type="button" @click="go(t)">去处理</button>
          </li>
        </ul>
        <p v-else class="wb-empty">
          {{ loading ? "正在读取…" : "没有待处理事项，今天的账已经清干净了。" }}
        </p>
      </article>

      <article class="wb-card">
        <header class="wb-card-head">
          <h2 class="wb-card-title">最近条目</h2>
          <button class="wb-card-link" type="button" @click="router.push('/data')">全部</button>
        </header>
        <ul v-if="recentRows.length" class="wb-recent">
          <li v-for="r in recentRows" :key="r.id">
            <button type="button" class="wb-recent-row" @click="router.push(`/data?focus=${r.id}`)">
              <span class="wb-recent-date">{{ r.date }}</span>
              <span class="wb-recent-main">{{ r.main }}</span>
              <span class="wb-recent-amount">{{ r.amount }}</span>
            </button>
          </li>
        </ul>
        <p v-else class="wb-empty">
          {{ loading ? "正在读取…" : "还没有条目。去数据页新建第一条。" }}
        </p>
      </article>

      <article class="wb-card">
        <header class="wb-card-head">
          <h2 class="wb-card-title">最近导出</h2>
          <button class="wb-card-link" type="button" @click="open('export', { tab: 'history' })">
            导出历史
          </button>
        </header>
        <ul v-if="exports.length" class="wb-recent">
          <li v-for="b in exports" :key="b.id">
            <span class="wb-recent-row">
              <span class="wb-recent-date">{{ b.createdAt.slice(0, 10) }}</span>
              <span class="wb-recent-main">{{ b.batchNo }}</span>
              <span class="wb-recent-amount">{{ b.voucherCount }} 条</span>
            </span>
          </li>
        </ul>
        <p v-else class="wb-empty">
          {{ loading ? "正在读取…" : "还没有导出批次。" }}
        </p>
      </article>
    </section>
  </div>
</template>

<style scoped>
/* M11：待办动作的命中区不能靠 UA 默认（约 23px）。 */
.wb-todo-action {
  min-height: var(--control-h-md);
  padding: 0 var(--s-3);
}
</style>

<style scoped>
/* M11：待办动作的命中区不能靠 UA 默认（约 23px）。 */
.wb-todo-action {
  min-height: var(--control-h-md);
  padding: 0 var(--s-3);
}

.wb-range {
  margin-bottom: var(--s-4);
}

.wb-chart-metrics {
  display: flex;
  gap: var(--s-1);
}

.wb-chart-metrics button {
  height: var(--control-h-sm);
  padding: 0 var(--s-2);
  border: 1px solid transparent;
  border-radius: var(--radius-control);
  background: transparent;
  color: var(--text-3);
  font-size: var(--fs-caption);
  cursor: pointer;
}

.wb-chart-metrics button.active {
  background: var(--accent-soft);
  color: var(--accent-strong);
}

.wb-chart-plot {
  position: relative;
}

.wb-chart-hit {
  position: absolute;
  width: 24px;
  height: 24px;
  transform: translate(-50%, -50%);
  border: 0;
  border-radius: 50%;
  background: transparent;
  cursor: pointer;
}

.wb-chart-hit:focus-visible {
  outline: 2px solid var(--accent);
  outline-offset: 2px;
}

.wb-chart-tip {
  position: absolute;
  z-index: 2;
  transform: translate(-50%, calc(-100% - 8px));
  padding: var(--s-1) var(--s-2);
  border: 1px solid var(--separator);
  border-radius: var(--radius-small);
  background: var(--bg-popover);
  color: var(--text);
  font-size: var(--fs-caption);
  white-space: nowrap;
  pointer-events: none;
  box-shadow: var(--shadow-popover);
}

.wb-chart-table {
  margin-top: var(--s-3);
  color: var(--text-2);
  font-size: var(--fs-caption);
}

.wb-chart-table summary {
  cursor: pointer;
  color: var(--text-3);
}

.wb-chart-table table {
  width: 100%;
  margin-top: var(--s-2);
  border-collapse: collapse;
}

.wb-chart-table th,
.wb-chart-table td {
  padding: var(--s-1) var(--s-2);
  border-bottom: 1px solid var(--separator);
  text-align: left;
  font-variant-numeric: tabular-nums;
}
</style>

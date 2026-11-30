<script setup lang="ts">
/**
 * 核算页（P2）：往来应收应付 / 项目毛利 / 电站电费 —— 三段式（筛选条 + 表格 + 右侧详情抽屉）。
 *
 * 定位：**纯只读**的「读业务事实」页；写口径的业务（建单/核销/投影）不在这里。
 * 数据来源（5 条命令，金额与口径全部由后端算，前端零推导）：
 * - `counterparty_arap_list` → 往来对象应收应付（余额 + 本期发生额）
 * - `project_pl_list`       → 项目收入/成本/毛利（收入**只含「收入」角色的业务类型**）
 * - `station_cash_list`     → 电站电费应收/已收/缺口与现金流
 * - `meter_period_list`     → 电表读数（计量侧）：表号 / 期间 / 电量 / 电费 / 分成（P3 真数据）
 * - `aggregate_totals`      → 未挂对象/未挂项目单据张数与净额合计（底部必须显式可见）
 * - `biz_type_list`         → 业务类型白名单（`SettlementDesk` 录入用，见 #103）
 *
 * 三条硬口径（方案 §12 由 Q2 推导，违反即返工）：
 * 1. **电费不进项目毛利**：本页「项目毛利」表格只渲染 `projectPlList` 的行，
 *    电费只在「电站电费」出现一次；三张表不合并、不互相补数。电站电费里还分两侧：
 *    读数 = 计量侧（电量/电费/分成，`v_meter_period` 算），单据 = 应收侧（读数自动开的电费应收单，
 *    计进「电费应收/缺口」）——两者是同一笔电费的两个视角，不是两笔收入。
 * 2. 未挂对象/未挂项目的部分**不用「—」糊**：底部固定显示张数（`aggregateTotals`），0 也照实写「0 张」。
 * 3. `marginBp`/`paybackBp` 是整数万分比（`4000` = 40.00%），收入为 0 时后端给 `null`，这里显示「—」并给 title 说明。
 *
 * 前端不做金额推导、不重算合计：页面上的每个数字都能在原命令的返回体里找到同名字段。
 */
import { computed, onMounted, ref, watch } from "vue";
import { useRouter } from "vue-router";
import {
  api,
  type AggregateTotals,
  type ArapRow,
  type DictOption,
  type MeterPeriodRow,
  type PlRow,
  type StationRow,
} from "../api/client";
import DetailDrawer from "../components/DetailDrawer.vue";
import EmptyState from "../components/EmptyState.vue";
import FluentIcon from "../components/FluentIcon.vue";
import PasteCopyButton from "../components/PasteCopyButton.vue";
import { fmtAmount } from "../composables/format";

type TabKey = "arap" | "pl" | "station";
type PeriodKey = "all" | "month" | "lastMonth" | "year" | "custom";

/** 期间快捷档：`all` = 只看余额（不传 period），其余传闭开区间 [from, to) */
const PERIODS: { key: PeriodKey; label: string }[] = [
  { key: "all", label: "全部" },
  { key: "month", label: "本月" },
  { key: "lastMonth", label: "上月" },
  { key: "year", label: "本年" },
  { key: "custom", label: "自定义" },
];

const TABS: { key: TabKey; label: string; hint: string }[] = [
  { key: "arap", label: "往来应收应付", hint: "按往来对象看应收/应付与未结余额" },
  {
    key: "pl",
    label: "项目毛利",
    hint: "收入只含「收入」角色的业务类型；电费不进这里（见电站电费）",
  },
  {
    key: "station",
    label: "电站电费",
    hint: "电费属投资现金回流/持续性收入，单列，不与项目毛利交叉",
  },
];

const router = useRouter();

const tab = ref<TabKey>("arap");
const periodKey = ref<PeriodKey>("all");
const customFrom = ref("");
const customTo = ref("");
const category = ref("");
const typeCode = ref("");
const onlyUnsettled = ref(false);
const onlyWithActivity = ref(false);
/** 页内查找（纯展示层，只过滤当前已取回的行；金额与合计仍取后端） */
const keyword = ref("");

const loading = ref(false);
const error = ref("");
const arapRows = ref<ArapRow[]>([]);
const plRows = ref<PlRow[]>([]);
const stationRows = ref<StationRow[]>([]);
/** 计量侧：电表读数（P3 起 `meter_period_list` 返回真数据） */
const meterRows = ref<MeterPeriodRow[]>([]);
const totals = ref<AggregateTotals | null>(null);
const selected = ref<ArapRow | PlRow | StationRow | null>(null);

/**
 * 筛选下拉的选项——**只从后端字典取**（`party_category_list` / `project_type_list`）。
 * B2/B3 的成因就是前端手抄词表：11 项里 8 项标签与真值不符，CQ/DQ/DL 三条也写成了别的意思。
 * 真值只有 `parties::CATEGORIES` / `projects::TYPES` 一份，前端不再抄第二份。
 */
const categoryOptions = ref<DictOption[]>([]);
const typeOptions = ref<DictOption[]>([]);
/** 字典取不到时只说明「不可用」，**不退回手抄表**（退回等于把错词表又请回来） */
const dictError = ref("");

function iso(d: Date): string {
  const m = String(d.getMonth() + 1).padStart(2, "0");
  const day = String(d.getDate()).padStart(2, "0");
  return `${d.getFullYear()}-${m}-${day}`;
}

/** 闭开区间 [from, to)；`all` 返回 undefined（= 只看余额，不传期间） */
const period = computed(() => {
  const now = new Date();
  if (periodKey.value === "month") {
    const from = new Date(now.getFullYear(), now.getMonth(), 1);
    const to = new Date(now.getFullYear(), now.getMonth() + 1, 1);
    return { from: iso(from), to: iso(to) };
  }
  if (periodKey.value === "lastMonth") {
    const from = new Date(now.getFullYear(), now.getMonth() - 1, 1);
    const to = new Date(now.getFullYear(), now.getMonth(), 1);
    return { from: iso(from), to: iso(to) };
  }
  if (periodKey.value === "year") {
    const from = new Date(now.getFullYear(), 0, 1);
    const to = new Date(now.getFullYear() + 1, 0, 1);
    return { from: iso(from), to: iso(to) };
  }
  if (periodKey.value === "custom") {
    const out: { from?: string; to?: string } = {};
    if (customFrom.value) out.from = customFrom.value;
    if (customTo.value) out.to = customTo.value;
    return Object.keys(out).length ? out : undefined;
  }
  return undefined;
});

const hasPeriod = computed(() => period.value !== undefined);

/** 当前档位的行（只做展示层的关键字过滤，不发请求） */
const rows = computed<(ArapRow | PlRow | StationRow)[]>(() => {
  const kw = keyword.value.trim().toLowerCase();
  const source: (ArapRow | PlRow | StationRow)[] =
    tab.value === "arap" ? arapRows.value : tab.value === "pl" ? plRows.value : stationRows.value;
  if (!kw) return source;
  return source.filter((r) => {
    if (tab.value === "arap") {
      const x = r as ArapRow;
      return x.partyName.toLowerCase().includes(kw) || x.partyCode.toLowerCase().includes(kw);
    }
    const x = r as PlRow;
    return x.projectName.toLowerCase().includes(kw) || x.projectCode.toLowerCase().includes(kw);
  });
});

const activeTab = computed(() => TABS.find((t) => t.key === tab.value)!);

/** 「未挂」是否全为 0 —— 全 0 时仍显示一行 0，不隐藏（数据质量要一直可见） */
const unassigned = computed(() => {
  const t = totals.value;
  return (
    t ?? {
      receivableUnsettledCents: 0,
      payableUnsettledCents: 0,
      netUnsettledCents: 0,
      unassignedReceivableDocs: 0,
      unassignedPayableDocs: 0,
      unassignedProjectDocs: 0,
    }
  );
});

/** 金额（分）→ 千分位元；null/undefined 显示「—」并带 title */
function money(cents: number | null | undefined): string {
  if (cents == null) return "—";
  return fmtAmount(cents);
}

/** 整数万分比 → 百分比文本；null（收入为 0 不计算）显示「—」 */
function pct(bp: number | null | undefined): string {
  if (bp == null) return "—";
  return `${(bp / 100).toFixed(2)}%`;
}

function pctTitle(bp: number | null | undefined): string {
  return bp == null ? "分母为 0 或业务上不计算，显示「—」" : `整数万分比 ${bp}`;
}

/** 电量（读数差 × 倍率）：后端 `v_meter_period` 原值，只做格式化、不再乘一遍 */
function qtyOf(value: number | null | undefined): string {
  if (value == null) return "—";
  return value.toLocaleString("zh-CN", { maximumFractionDigits: 3 });
}

/** 分成比例（0–1）→ 百分比；`null` 显示「—」 */
function sharePct(ratio: number | null | undefined): string {
  if (ratio == null) return "—";
  return `${(ratio * 100).toFixed(2)}%`;
}

function errText(e: unknown): string {
  if (e && typeof e === "object" && "message" in e)
    return String((e as { message: unknown }).message);
  return String(e);
}

/** 三条聚合命令一次拉齐（互不依赖，失败要能指出是哪一块失败） */
async function load(): Promise<void> {
  loading.value = true;
  error.value = "";
  const p = period.value;
  try {
    const [arap, pl, station, meters, t] = await Promise.all([
      api.counterpartyArapList({
        period: p,
        category: category.value || undefined,
        onlyUnsettled: onlyUnsettled.value,
      }),
      api.projectPlList({
        typeCode: typeCode.value || undefined,
        onlyWithActivity: onlyWithActivity.value,
      }),
      api.stationCashList({
        typeCode: typeCode.value || undefined,
        onlyWithActivity: onlyWithActivity.value,
      }),
      api.meterPeriodList({ ...(p ?? {}) }),
      api.aggregateTotals(),
    ]);
    arapRows.value = arap;
    plRows.value = pl;
    stationRows.value = station;
    meterRows.value = meters;
    totals.value = t;
  } catch (e) {
    error.value = errText(e);
    arapRows.value = [];
    plRows.value = [];
    stationRows.value = [];
    meterRows.value = [];
    totals.value = null;
  } finally {
    loading.value = false;
  }
}

/** 取类别/类型字典：与聚合数据分开加载，字典失败不影响表格（只是下拉不可选） */
async function loadDicts(): Promise<void> {
  try {
    const [categories, types] = await Promise.all([api.partyCategoryList(), api.projectTypeList()]);
    categoryOptions.value = categories;
    typeOptions.value = types;
    dictError.value = "";
  } catch (e) {
    categoryOptions.value = [];
    typeOptions.value = [];
    dictError.value = errText(e);
  }
}

function openDrawer(row: ArapRow | PlRow | StationRow): void {
  selected.value = row;
}

function closeDrawer(): void {
  selected.value = null;
}

function drawerTitle(): string {
  const r = selected.value;
  if (!r) return "";
  return tab.value === "arap" ? (r as ArapRow).partyName : (r as PlRow).projectName;
}

function drawerSubtitle(): string {
  const r = selected.value;
  if (!r) return "";
  if (tab.value === "arap") {
    const x = r as ArapRow;
    return `${x.partyCode} · 类别 ${x.categoryLabel || x.category}`;
  }
  const x = r as PlRow;
  return `${x.projectCode} · ${x.typeLabel}${tab.value === "pl" ? ` · ${x.year} 年` : ""}`;
}

/**
 * 「复制流水模板」的取数范围：**当前选中的往来对象**（本页没有行勾选）。
 *
 * 只传 `partyCode`——与 `payment_list` 同形的唯一筛选项，方向不加（页面没有方向选择，
 * 硬加一个会把应付对象的收款行漏掉）。没选对象就不导，避免以为导了全量。
 */
const pastePartyCode = computed<string>(() => {
  if (tab.value !== "arap") return "";
  const r = selected.value;
  return r && "partyCode" in r ? r.partyCode : "";
});

/**
 * 下钻到数据页：数据页的筛选参数是 `counterparty`（精确）与 `keyword`（服务端模糊）。
 * 不重写一遍筛选逻辑——只带参数跳过去（方案 §6.2）。
 */
function drill(): void {
  const r = selected.value;
  if (!r) return;
  if (tab.value === "arap") {
    void router.push({ path: "/data", query: { counterparty: (r as ArapRow).partyName } });
    return;
  }
  void router.push({ path: "/data", query: { keyword: (r as PlRow).projectName } });
}

const drawerRow = computed(() => selected.value);

watch([tab, periodKey, category, typeCode, onlyUnsettled, onlyWithActivity], () => {
  selected.value = null;
  void load();
});

watch([customFrom, customTo], () => {
  if (periodKey.value === "custom") void load();
});

onMounted(() => {
  void loadDicts();
  void load();
});
</script>

<template>
  <div class="page page--wide av">
    <h1 class="sr-only">核算</h1>
    <header class="av-toolbar">
      <div class="av-heading">
        <h2 class="av-title">核算</h2>
        <p class="av-hint">
          只读聚合：往来应收应付 / 项目毛利 /
          电站电费。金额按「元」显示（后端给整数分），比率按万分比换算。
        </p>
      </div>
      <div class="av-periods" role="group" aria-label="期间">
        <button
          v-for="p in PERIODS"
          :key="p.key"
          class="av-chip"
          :class="{ 'is-active': periodKey === p.key }"
          type="button"
          @click="periodKey = p.key"
        >
          {{ p.label }}
        </button>
        <template v-if="periodKey === 'custom'">
          <input v-model="customFrom" class="input av-date" type="date" aria-label="起始日期" />
          <span class="av-tilde">→</span>
          <input v-model="customTo" class="input av-date" type="date" aria-label="结束日期" />
        </template>
      </div>
    </header>

    <nav class="av-tabs" role="tablist" aria-label="核算视图">
      <button
        v-for="t in TABS"
        :key="t.key"
        :id="`av-tab-${t.key}`"
        class="av-tab"
        :class="{ 'is-active': tab === t.key }"
        type="button"
        role="tab"
        :aria-selected="tab === t.key"
        :aria-controls="`av-panel-${t.key}`"
        @click="tab = t.key"
      >
        {{ t.label }}
      </button>
    </nav>

    <p class="av-tabhint">{{ activeTab.hint }}</p>

    <section
      class="data-panel av-panel"
      role="tabpanel"
      :id="`av-panel-${tab}`"
      :aria-labelledby="`av-tab-${tab}`"
      :aria-label="activeTab.label"
    >
      <div class="av-filters">
        <input
          v-model="keyword"
          class="input av-search"
          type="search"
          placeholder="页内查找：名称或编码"
          aria-label="页内查找"
        />
        <select
          v-if="tab === 'arap'"
          v-model="category"
          class="input av-select"
          aria-label="类别"
          :disabled="!categoryOptions.length"
          :title="
            dictError ? `类别字典未取到：${dictError}` : '类别字典来自后端 party_category_list'
          "
        >
          <option value="">
            {{ categoryOptions.length ? "全部类别" : "类别字典未取到" }}
          </option>
          <option v-for="c in categoryOptions" :key="c.code" :value="c.code">
            {{ c.code }} {{ c.label }}
          </option>
        </select>
        <select
          v-if="tab !== 'arap'"
          v-model="typeCode"
          class="input av-select"
          aria-label="项目类型"
          :disabled="!typeOptions.length"
          :title="dictError ? `类型字典未取到：${dictError}` : '类型字典来自后端 project_type_list'"
        >
          <option value="">
            {{ typeOptions.length ? "全部类型" : "类型字典未取到" }}
          </option>
          <option v-for="t in typeOptions" :key="t.code" :value="t.code">
            {{ t.code }} {{ t.label }}
          </option>
        </select>
        <label v-if="tab === 'arap'" class="av-check">
          <input v-model="onlyUnsettled" type="checkbox" />
          <span>只看未结清</span>
        </label>
        <label v-else class="av-check">
          <input v-model="onlyWithActivity" type="checkbox" />
          <span>只看有发生额</span>
        </label>
        <span class="av-spacer" />
        <PasteCopyButton
          v-if="tab === 'arap'"
          table="payments"
          :label="
            pastePartyCode ? `复制流水模板（往来 ${pastePartyCode}）` : '复制流水模板（先选往来）'
          "
          :filter="pastePartyCode ? { partyCode: pastePartyCode } : undefined"
          :disabled="!pastePartyCode"
          block-reason="先选一个往来对象"
          hint="生成台账「4 资金流水」的粘贴模板：只导当前选中往来对象的收付款（无表头、制表符分隔）"
        />
        <button class="btn btn-sm" type="button" :disabled="loading" @click="load()">
          <FluentIcon name="refresh" :size="14" />
          <span>刷新</span>
        </button>
      </div>

      <p v-if="error" class="av-error" role="alert">
        <FluentIcon name="warning" :size="16" />
        <span>加载失败：{{ error }}</span>
        <button class="btn btn-sm" type="button" @click="load()">重试</button>
      </p>

      <p v-else-if="loading" class="av-loading">正在取数…</p>

      <table v-else-if="rows.length" class="av-table">
        <thead>
          <tr v-if="tab === 'arap'">
            <th>对象</th>
            <th class="num">应收</th>
            <th class="num">已收</th>
            <th class="num">未收</th>
            <th class="num">应付</th>
            <th class="num">已付</th>
            <th class="num">未付</th>
            <th class="num">净额</th>
            <th class="num">未结张数</th>
            <th v-if="hasPeriod" class="num">本期应收</th>
            <th v-if="hasPeriod" class="num">本期已收</th>
          </tr>
          <tr v-else-if="tab === 'pl'">
            <th>项目</th>
            <th>类型</th>
            <th class="num">收入</th>
            <th class="num">成本</th>
            <th class="num">毛利</th>
            <th class="num">毛利率</th>
            <th class="num">合同额</th>
            <th class="num">单据（收/支）</th>
          </tr>
          <tr v-else>
            <th>项目</th>
            <th>类型</th>
            <th class="num">装机（kW）</th>
            <th class="num">电费应收</th>
            <th class="num">电费已收</th>
            <th class="num">缺口</th>
            <th class="num">进账</th>
            <th class="num">出账</th>
            <th class="num">项目成本</th>
            <th class="num">回本率</th>
          </tr>
        </thead>
        <tbody>
          <template v-if="tab === 'arap'">
            <tr
              v-for="r in rows as ArapRow[]"
              :key="r.partyCode"
              tabindex="0"
              @click="openDrawer(r)"
              @keydown.enter="openDrawer(r)"
            >
              <td>
                <span class="av-name">{{ r.partyName }}</span>
                <span class="av-code">{{ r.partyCode }}</span>
                <span class="av-cat">{{ r.categoryLabel || r.category }}</span>
              </td>
              <td class="num">{{ money(r.receivableCents) }}</td>
              <td class="num">{{ money(r.receivedCents) }}</td>
              <td class="num" :class="{ 'is-neg': r.receivableUnsettledCents < 0 }">
                {{ money(r.receivableUnsettledCents) }}
              </td>
              <td class="num">{{ money(r.payableCents) }}</td>
              <td class="num">{{ money(r.paidCents) }}</td>
              <td class="num" :class="{ 'is-neg': r.payableUnsettledCents < 0 }">
                {{ money(r.payableUnsettledCents) }}
              </td>
              <td class="num strong" :class="{ 'is-neg': r.netUnsettledCents < 0 }">
                {{ money(r.netUnsettledCents) }}
              </td>
              <td class="num">{{ r.receivableOpenDocs + r.payableOpenDocs }}</td>
              <td v-if="hasPeriod" class="num">{{ money(r.periodReceivableCents) }}</td>
              <td v-if="hasPeriod" class="num">{{ money(r.periodReceivedCents) }}</td>
            </tr>
          </template>
          <template v-else-if="tab === 'pl'">
            <tr
              v-for="r in rows as PlRow[]"
              :key="r.projectCode"
              tabindex="0"
              @click="openDrawer(r)"
              @keydown.enter="openDrawer(r)"
            >
              <td>
                <span class="av-name">{{ r.projectName }}</span>
                <span class="av-code">{{ r.projectCode }}</span>
              </td>
              <td>{{ r.typeLabel || r.type }}</td>
              <td class="num">{{ money(r.revenueCents) }}</td>
              <td class="num">{{ money(r.costCents) }}</td>
              <td class="num strong" :class="{ 'is-neg': r.grossProfitCents < 0 }">
                {{ money(r.grossProfitCents) }}
              </td>
              <td class="num" :title="pctTitle(r.marginBp)">{{ pct(r.marginBp) }}</td>
              <td class="num">{{ money(r.contractAmountCents) }}</td>
              <td class="num">{{ r.revenueDocs }} / {{ r.costDocs }}</td>
            </tr>
          </template>
          <template v-else>
            <tr
              v-for="r in rows as StationRow[]"
              :key="r.projectCode"
              tabindex="0"
              @click="openDrawer(r)"
              @keydown.enter="openDrawer(r)"
            >
              <td>
                <span class="av-name">{{ r.projectName }}</span>
                <span class="av-code">{{ r.projectCode }}</span>
              </td>
              <td>{{ r.typeLabel || r.type }}</td>
              <td class="num">{{ r.capacityKw == null ? "—" : r.capacityKw }}</td>
              <td class="num">{{ money(r.electricityReceivableCents) }}</td>
              <td class="num">{{ money(r.electricityReceivedCents) }}</td>
              <td class="num" :class="{ 'is-neg': r.electricityUnsettledCents < 0 }">
                {{ money(r.electricityUnsettledCents) }}
              </td>
              <td class="num">{{ money(r.cashInCents) }}</td>
              <td class="num">{{ money(r.cashOutCents) }}</td>
              <td class="num">{{ money(r.projectCostCents) }}</td>
              <td class="num" :title="pctTitle(r.paybackBp)">{{ pct(r.paybackBp) }}</td>
            </tr>
          </template>
        </tbody>
      </table>

      <EmptyState
        v-else
        icon="chart"
        :title="
          unassigned.receivableUnsettledCents === 0 && unassigned.payableUnsettledCents === 0
            ? '还没有单据'
            : '该筛选下没有数据'
        "
        :desc="
          tab === 'pl'
            ? '项目毛利只统计「收入」角色的业务类型与「项目成本」角色单据；电费请看「电站电费」。'
            : '换一个期间或去掉筛选再试。'
        "
      />

      <!-- 计量侧：电表读数（P3 起 meter_period_list 真数据）；与上面的应收侧并列，不重复计收入 -->
      <section v-if="tab === 'station'" class="av-meters" aria-label="电表读数">
        <header class="av-meters-head">
          <h4 class="av-meters-title">电表读数（计量侧）</h4>
          <span class="av-meters-count">{{ meterRows.length }} 行</span>
        </header>
        <p class="av-note">
          读数 = 计量侧：电量 / 电费 / 分成由
          <code>v_meter_period</code> 按录入时的电价与倍率快照算。 单据 =
          应收侧：每条读数会自动开一张「电费应收」单（计进上表的电费应收 / 缺口）。
          同一笔电费只在这里出现一次，<strong>不会</strong>再进「项目毛利」。
        </p>
        <table v-if="meterRows.length" class="av-table av-meter-table" aria-label="电表读数">
          <thead>
            <tr>
              <th>表号</th>
              <th>电站</th>
              <th>期间</th>
              <th class="num">电量</th>
              <th class="num">电费</th>
              <th class="num">分成</th>
              <th class="num">电价</th>
              <th class="num">倍率</th>
            </tr>
          </thead>
          <tbody>
            <tr v-for="m in meterRows" :key="m.meterNo + '-' + m.period">
              <td class="av-code">{{ m.meterNo }}</td>
              <td>{{ m.projectCode }}</td>
              <td>{{ m.period }}</td>
              <td class="num">{{ qtyOf(m.quantity) }}</td>
              <td class="num">{{ money(m.amountCents) }}</td>
              <td class="num" :title="sharePct(m.shareRatio) + ' · 只计算，不建单据'">
                {{ money(m.shareCents) }}
              </td>
              <td class="num">{{ m.price }}</td>
              <td class="num">{{ m.ratio }}</td>
            </tr>
          </tbody>
        </table>
        <p v-else class="av-note">这个期间还没有电表读数。录读数在「电表」页。</p>
      </section>

      <footer class="av-totals">
        <span class="av-total-label">未挂往来对象的单据</span>
        <span class="av-total-num">{{ unassigned.unassignedReceivableDocs }} 张应收</span>
        <span class="av-total-num">{{ unassigned.unassignedPayableDocs }} 张应付</span>
        <span class="av-total-sep" aria-hidden="true">·</span>
        <span class="av-total-label">未挂项目的单据</span>
        <span class="av-total-num">{{ unassigned.unassignedProjectDocs }} 张</span>
        <span class="av-total-sep" aria-hidden="true">·</span>
        <span class="av-total-label">未结净额合计（全部对象）</span>
        <span class="av-total-num strong">{{ money(unassigned.netUnsettledCents) }}</span>
        <span v-if="hasPeriod" class="av-total-note">本期发生额≠余额变动，二者不勾稽（Q6）</span>
      </footer>
    </section>

    <DetailDrawer
      :open="drawerRow !== null"
      :title="drawerTitle()"
      :subtitle="drawerSubtitle()"
      @close="closeDrawer()"
    >
      <template v-if="drawerRow && tab === 'arap'">
        <dl class="av-dl">
          <div>
            <dt>应收（含调整）</dt>
            <dd>{{ money((drawerRow as ArapRow).receivableCents) }}</dd>
          </div>
          <div>
            <dt>已收</dt>
            <dd>{{ money((drawerRow as ArapRow).receivedCents) }}</dd>
          </div>
          <div>
            <dt>未收</dt>
            <dd>{{ money((drawerRow as ArapRow).receivableUnsettledCents) }}</dd>
          </div>
          <div>
            <dt>应付（含调整）</dt>
            <dd>{{ money((drawerRow as ArapRow).payableCents) }}</dd>
          </div>
          <div>
            <dt>已付</dt>
            <dd>{{ money((drawerRow as ArapRow).paidCents) }}</dd>
          </div>
          <div>
            <dt>未付</dt>
            <dd>{{ money((drawerRow as ArapRow).payableUnsettledCents) }}</dd>
          </div>
          <div>
            <dt>单据张数（应收/应付）</dt>
            <dd>
              {{ (drawerRow as ArapRow).receivableDocs }} /
              {{ (drawerRow as ArapRow).payableDocs }}
            </dd>
          </div>
          <div v-if="hasPeriod">
            <dt>本期应收 / 已收</dt>
            <dd>
              {{ money((drawerRow as ArapRow).periodReceivableCents) }} /
              {{ money((drawerRow as ArapRow).periodReceivedCents) }}
            </dd>
          </div>
        </dl>
      </template>
      <template v-else-if="drawerRow && tab === 'pl'">
        <dl class="av-dl">
          <div>
            <dt>收入（「收入」角色的业务类型）</dt>
            <dd>{{ money((drawerRow as PlRow).revenueCents) }}</dd>
          </div>
          <div>
            <dt>成本</dt>
            <dd>{{ money((drawerRow as PlRow).costCents) }}</dd>
          </div>
          <div>
            <dt>毛利</dt>
            <dd>{{ money((drawerRow as PlRow).grossProfitCents) }}</dd>
          </div>
          <div>
            <dt>毛利率</dt>
            <dd>{{ pct((drawerRow as PlRow).marginBp) }}</dd>
          </div>
          <div>
            <dt>合同额</dt>
            <dd>{{ money((drawerRow as PlRow).contractAmountCents) }}</dd>
          </div>
        </dl>
        <p class="av-note">
          电费不计入项目收入：电费属投资现金回流/持续性收入，单列在「电站电费」。
        </p>
      </template>
      <template v-else-if="drawerRow">
        <dl class="av-dl">
          <div>
            <dt>电费应收</dt>
            <dd>{{ money((drawerRow as StationRow).electricityReceivableCents) }}</dd>
          </div>
          <div>
            <dt>电费已收</dt>
            <dd>{{ money((drawerRow as StationRow).electricityReceivedCents) }}</dd>
          </div>
          <div>
            <dt>电费缺口</dt>
            <dd>{{ money((drawerRow as StationRow).electricityUnsettledCents) }}</dd>
          </div>
          <div>
            <dt>现金流（进/出）</dt>
            <dd>
              {{ money((drawerRow as StationRow).cashInCents) }} /
              {{ money((drawerRow as StationRow).cashOutCents) }}
            </dd>
          </div>
          <div>
            <dt>项目成本</dt>
            <dd>{{ money((drawerRow as StationRow).projectCostCents) }}</dd>
          </div>
          <div>
            <dt>回本率</dt>
            <dd :title="pctTitle((drawerRow as StationRow).paybackBp)">
              {{ pct((drawerRow as StationRow).paybackBp) }}
            </dd>
          </div>
        </dl>
        <p class="av-note">回本率需等 P4 补投资比例与款项分类列；P2 恒为「—」。</p>
      </template>
      <template #footer>
        <div class="av-drawer-foot">
          <button class="btn btn-sm" type="button" @click="drill()">
            <FluentIcon name="search" :size="14" />
            <span>在数据页查看相关凭证</span>
          </button>
          <button class="btn btn-sm" type="button" @click="closeDrawer()">关闭</button>
        </div>
      </template>
    </DetailDrawer>
  </div>
</template>

<style scoped>
.av {
  display: flex;
  flex-direction: column;
  gap: 12px;
}

.av-toolbar {
  display: flex;
  align-items: flex-end;
  justify-content: space-between;
  gap: 16px;
  flex-wrap: wrap;
}

.av-heading {
  min-width: 0;
}

.av-title {
  margin: 0;
  font-size: var(--fs-page-title);
}

.av-hint {
  margin: 4px 0 0;
  font-size: var(--fs-caption);
  color: var(--text-2);
}

.av-periods {
  display: flex;
  align-items: center;
  gap: 6px;
  flex-wrap: wrap;
}

.av-chip {
  padding: 4px 10px;
  font-size: var(--fs-caption);
  color: var(--text-2);
  background: transparent;
  border: 1px solid var(--stroke);
  border-radius: var(--radius-pill);
  cursor: pointer;
}

.av-chip.is-active {
  color: var(--text);
  background: var(--bg-card-solid);
  border-color: var(--text-3);
}

.av-date {
  width: 148px;
}

.av-tilde {
  color: var(--text-3);
}

.av-tabs {
  display: flex;
  gap: 4px;
  border-bottom: 1px solid var(--stroke);
}

.av-tab {
  padding: 8px 12px;
  font-size: var(--fs-body);
  color: var(--text-2);
  background: transparent;
  border: none;
  border-bottom: 2px solid transparent;
  cursor: pointer;
}

.av-tab.is-active {
  color: var(--text);
  border-bottom-color: var(--text);
}

.av-tabhint {
  margin: 0;
  font-size: var(--fs-caption);
  color: var(--text-3);
}

.av-panel {
  padding: 12px;
  display: flex;
  flex-direction: column;
  gap: 8px;
}

.av-filters {
  display: flex;
  align-items: center;
  gap: 8px;
  flex-wrap: wrap;
}

.av-search {
  width: 220px;
}

.av-select {
  width: 140px;
}

.av-check {
  display: inline-flex;
  align-items: center;
  gap: 4px;
  font-size: var(--fs-caption);
  color: var(--text-2);
}

.av-spacer {
  flex: 1;
}

.av-error {
  display: flex;
  align-items: center;
  gap: 8px;
  margin: 0;
  padding: 8px 10px;
  font-size: var(--fs-caption);
  color: var(--danger);
  background: var(--danger-soft);
  border-radius: var(--radius-small);
}

.av-loading {
  margin: 0;
  padding: 24px 0;
  text-align: center;
  font-size: var(--fs-caption);
  color: var(--text-3);
}

.av-table {
  width: 100%;
  border-collapse: collapse;
  font-size: var(--fs-caption);
}

.av-table th,
.av-table td {
  padding: 6px 8px;
  text-align: left;
  border-bottom: 1px solid var(--stroke);
  white-space: nowrap;
}

.av-table th {
  font-weight: 500;
  color: var(--text-2);
  position: sticky;
  top: 0;
  background: var(--bg-card-solid);
}

.av-table tbody tr {
  cursor: pointer;
}

.av-table tbody tr:hover {
  background: var(--bg-card);
}

.av-table .num {
  text-align: right;
  font-family: var(--font-mono);
}

.av-table .strong {
  font-weight: 600;
}

.av-table .is-neg {
  color: var(--danger);
}

.av-name {
  color: var(--text);
}

.av-code {
  margin-left: 6px;
  color: var(--text-3);
  font-family: var(--font-mono);
}

/* 类别名来自后端 `categoryLabel`（不再由前端按码拼词表） */
.av-cat {
  margin-left: 6px;
  color: var(--text-3);
}

.av-totals {
  display: flex;
  align-items: center;
  gap: 6px;
  flex-wrap: wrap;
  padding-top: 8px;
  border-top: 1px solid var(--stroke);
  font-size: var(--fs-caption);
  color: var(--text-2);
}

.av-total-label {
  color: var(--text-3);
}

.av-total-num {
  font-family: var(--font-mono);
  color: var(--text);
}

.av-total-num.strong {
  font-weight: 600;
}

.av-total-sep {
  color: var(--text-3);
}

.av-total-note {
  color: var(--text-3);
}

.av-dl {
  display: grid;
  grid-template-columns: 1fr 1fr;
  gap: 8px;
  margin: 0;
}

.av-dl dt {
  font-size: var(--fs-caption);
  color: var(--text-3);
}

.av-dl dd {
  margin: 2px 0 0;
  font-family: var(--font-mono);
  color: var(--text);
}

.av-note {
  margin: 12px 0 0;
  font-size: var(--fs-caption);
  color: var(--text-3);
}

.av-drawer-foot {
  display: flex;
  justify-content: space-between;
  gap: 8px;
}

/* 电表读数（计量侧）：与上面的应收侧并列，视觉上从属但语义上不合并 */
.av-meters {
  margin-top: 16px;
  padding-top: 12px;
  border-top: 1px dashed var(--stroke);
}

.av-meters-head {
  display: flex;
  align-items: baseline;
  gap: 8px;
}

.av-meters-title {
  margin: 0;
  font-size: var(--fs-body);
  color: var(--text);
}

.av-meters-count {
  font-size: var(--fs-caption);
  color: var(--text-3);
}

.av-meter-table {
  margin-top: 8px;
}
</style>

<script setup lang="ts">
/**
 * 电表页（P3）：左侧电表清单，右侧按月录读数与当期结果。
 *
 * 四条口径（2026-11-26 用户拍板，界面必须照此体现，不许自己加默认值）：
 * 1. 电价 / 倍率 / 分成比例是**录入时的快照**：表单只显示「本次将按 电价 X 元 / 倍率 N 快照」，
 *    三个字段只读；要改价请去电表设置（`meterUpdate`）。后端见到 `price`/`ratio`/`shareRatio`
 *    覆盖会直接拒，所以前端**根本不发**这三个字段。
 * 2. 往来对象**必须手选**：下拉有值才能提交，服务层不给默认往来对象（电费单要挂在具体客户上）。
 * 3. 分成**只算金额、不开单**：明写「只计算，不建单据」，别让人以为生成了应付单。
 * 4. 删读数的后果写在确认框里：未核销会连它生成的电费应收单一起删；已核销后端会拒绝，
 *    拒绝文案**原样展示**（不改写成自己的话）。
 *
 * 前端零推导：电量 / 电费 / 分成一律显示 `meter_period_list`（`v_meter_period`）与
 * `meter_reading_upsert` 的返回值，不乘电价、不乘倍率、不自己算分成。
 */
import { computed, onMounted, ref } from "vue";

import {
  api,
  type MeterListItem,
  type MeterPeriodRow,
  type MeterReading,
  type MeterReadingView,
  type Party,
  type ProjectMaster,
} from "../api/client";
import EmptyState from "../components/EmptyState.vue";
import FluentIcon from "../components/FluentIcon.vue";
import { fmtAmount } from "../composables/format";

/** 当前账期（`YYYY-MM`）：录读数默认落在本月，用户可改 */
function currentPeriod(): string {
  const now = new Date();
  return `${now.getFullYear()}-${String(now.getMonth() + 1).padStart(2, "0")}`;
}

const loading = ref(false);
const error = ref("");
const notice = ref("");

const meters = ref<MeterListItem[]>([]);
const selectedId = ref<string>("");

const readings = ref<MeterReading[]>([]);
const periods = ref<MeterPeriodRow[]>([]);

const parties = ref<Party[]>([]);
const projects = ref<ProjectMaster[]>([]);

const periodText = ref(currentPeriod());
const prevText = ref("");
const currText = ref("");
const partyCode = ref("");
const noteText = ref("");

const saving = ref(false);
const formError = ref("");
const result = ref<MeterReadingView | null>(null);
/** 本次保存之前该账期是否已有读数（决定提示语是「已生成」还是「已同步更新」） */
const replaced = ref(false);

const pendingDelete = ref<MeterReading | null>(null);
const deleting = ref(false);
const deleteError = ref("");

/**
 * 「改备注」就地编辑（`#114` 的业务出口）：只发改备注需要的最小载荷
 * `{meterId, period, note}` —— 不带 prev/curr、不带三快照，所以已核销读数也能走。
 * 已核销与否**不由前端判断**：打开时问一次 `documentStatus`，只用来显示「金额锁定」说明；
 * 真正拦不拦由后端决定，拒绝文案原样贴出来。
 */
const noteTarget = ref<{ reading: MeterReading; text: string } | null>(null);
const noteBusy = ref(false);
const noteError = ref("");
/** 该读数对应电费单的已核销金额（分）；`null`＝还没问到 / 没有单据 */
const noteSettledCents = ref<number | null>(null);

const showNew = ref(false);
const newNo = ref("");
const newProject = ref("");
const newPrice = ref("");
const newRatio = ref("1");
const creating = ref(false);
const createError = ref("");

const selectedMeter = computed<MeterListItem | null>(
  () => meters.value.find((m) => m.id === selectedId.value) ?? null,
);

/** 选中表所属电站：分成比例取项目资料（保存时由后端写入快照，本页只读） */
const selectedProject = computed<ProjectMaster | null>(
  () => projects.value.find((p) => p.code === selectedMeter.value?.projectCode) ?? null,
);

const statusLabel = (status: string): string => (status === "active" ? "在用" : "停用");

/** 电价：`null` = 未定价（此时录读数会被后端拒，界面先说清楚） */
function priceText(price: number | null | undefined): string {
  return price == null ? "未定价" : `${price} 元/度`;
}

/** 分成比例：`0.4` → `40.00%` */
function shareText(ratio: number | null | undefined): string {
  if (ratio == null) return "—";
  return `${(ratio * 100).toFixed(2)}%`;
}

/**
 * 保存前的分成比例提示：`0`（或电站资料缺失）不显示「0.00%」——那会让人以为确定是 0，
 * 实际是「这个电站还没设比例」。缺省按 0 计是后端口径，这里说清后果即可，不改数值。
 */
function shareSnapshotText(ratio: number | null | undefined): string {
  if (ratio == null || ratio === 0) return "该电站未设分成比例（保存后按 0 计）";
  return shareText(ratio);
}

/** 电量（数字，最多 3 位小数）；其余金额一律 `¥` + 千分位 */
function qty(value: number | null | undefined): string {
  if (value == null) return "—";
  return value.toLocaleString("zh-CN", { maximumFractionDigits: 3 });
}

function money(cents: number | null | undefined): string {
  if (cents == null) return "—";
  return fmtAmount(cents);
}

function errText(e: unknown): string {
  if (e && typeof e === "object" && "message" in e)
    return String((e as { message: unknown }).message);
  return String(e);
}

/**
 * 读数的数字输入：空串按「没填」，`NaN` 也当没填（不猜 0）。
 * `type="number"` 的 `v-model` 可能给 number，所以这里两种都收。
 */
function num(text: string | number | null | undefined): number | null {
  if (text == null) return null;
  const value = String(text).trim();
  if (!value) return null;
  const parsed = Number(value);
  return Number.isFinite(parsed) ? parsed : null;
}

const parsedPrev = computed(() => num(prevText.value));
const parsedCurr = computed(() => num(currText.value));

/** 表单能不能提交：往来对象必选 + 两个读数都填了 + 本期不小于上期 */
const submitBlockedReason = computed<string>(() => {
  if (!selectedMeter.value) return "先选一只电表";
  if (!partyCode.value) return "往来对象必填：电费单要挂在具体客户/单位上，不选不能提交";
  if (parsedPrev.value == null || parsedCurr.value == null) return "上期与本期读数都要填数字";
  if (parsedPrev.value < 0 || parsedCurr.value < 0) return "读数不能是负数";
  if (parsedCurr.value < parsedPrev.value) return "本期读数不能小于上期（表倒走），请核对后重录";
  if (!/^\d{4}-\d{2}$/.test(periodText.value)) return "账期格式应为 YYYY-MM";
  return "";
});
const canSubmit = computed(() => !submitBlockedReason.value && !saving.value);

/** 读数 + 期间视图按账期合并：金额与电量只取视图那一行 */
const history = computed(() =>
  periods.value.map((row) => ({
    row,
    reading: readings.value.find((r) => r.period === row.period) ?? null,
  })),
);

async function loadMeters(): Promise<void> {
  loading.value = true;
  error.value = "";
  try {
    const res = await api.meterList({});
    meters.value = res.meters;
    if (!meters.value.some((m) => m.id === selectedId.value)) {
      selectedId.value = meters.value[0]?.id ?? "";
    }
    if (selectedId.value) await loadDetail();
  } catch (e) {
    error.value = errText(e);
    meters.value = [];
  } finally {
    loading.value = false;
  }
}

/** 选中表的读数（含单据号，删除要用）与期间视图（电量/电费/分成） */
async function loadDetail(): Promise<void> {
  const meter = selectedMeter.value;
  if (!meter) {
    readings.value = [];
    periods.value = [];
    return;
  }
  try {
    const [list, rows] = await Promise.all([
      api.meterReadingList({ meterId: meter.id }),
      api.meterPeriodList({ meterNo: meter.meterNo }),
    ]);
    readings.value = list.readings;
    periods.value = rows;
  } catch (e) {
    error.value = errText(e);
    readings.value = [];
    periods.value = [];
  }
}

async function loadDicts(): Promise<void> {
  try {
    const [partyRows, projectRows] = await Promise.all([
      api.partyList({ includeInactive: false }),
      api.projectMasterList({ includeInactive: false }),
    ]);
    parties.value = partyRows;
    projects.value = projectRows;
  } catch {
    // 字典取不到只影响下拉；提交时后端仍会校验（不会因此放过空往来对象）
    parties.value = [];
    projects.value = [];
  }
}

async function selectMeter(meter: MeterListItem): Promise<void> {
  selectedId.value = meter.id;
  result.value = null;
  formError.value = "";
  pendingDelete.value = null;
  deleteError.value = "";
  await loadDetail();
}

async function submit(): Promise<void> {
  const meter = selectedMeter.value;
  if (!meter || !canSubmit.value) return;
  saving.value = true;
  formError.value = "";
  notice.value = "";
  const period = periodText.value;
  replaced.value = readings.value.some((r) => r.period === period);
  try {
    const view = await api.meterReadingUpsert({
      meterId: meter.id,
      period,
      prevReading: parsedPrev.value as number,
      currReading: parsedCurr.value as number,
      partyCode: partyCode.value,
      note: noteText.value.trim(),
    });
    result.value = view;
    notice.value = replaced.value
      ? `已更新 ${period} 读数；电费应收单 ${view.reading.documentId ?? "（无）"} 已同步`
      : `已生成电费应收单 ${view.reading.documentId ?? "（无）"}`;
    await Promise.all([loadDetail(), loadMeters()]);
  } catch (e) {
    formError.value = errText(e);
    result.value = null;
  } finally {
    saving.value = false;
  }
}

function askDelete(reading: MeterReading): void {
  pendingDelete.value = reading;
  deleteError.value = "";
  notice.value = "";
}

/** 打开某行的「改备注」：回填当前备注；有电费单时问一次核销状态，仅用于显示说明 */
async function askNote(reading: MeterReading): Promise<void> {
  noteTarget.value = { reading, text: reading.note ?? "" };
  noteError.value = "";
  noteSettledCents.value = null;
  notice.value = "";
  if (!reading.documentId) return;
  try {
    const status = await api.documentStatus(reading.documentId);
    // 期间内用户可能已经换行/关掉了编辑器，别把状态套到别的行
    if (noteTarget.value?.reading.id === reading.id) {
      noteSettledCents.value = status.settledCents;
    }
  } catch {
    // 取不到状态就不显示「已核销」说明：保存仍会由后端裁决，文案照原文展示
  }
}

function cancelNote(): void {
  noteTarget.value = null;
  noteError.value = "";
  noteSettledCents.value = null;
}

async function saveNote(): Promise<void> {
  const target = noteTarget.value;
  if (!target || noteBusy.value) return;
  noteBusy.value = true;
  noteError.value = "";
  notice.value = "";
  try {
    // 只提交备注：不带 prevReading / currReading / partyCode / 三快照。
    // 空串照发——能不能清空由后端说了算，被拒就原样显示。
    await api.meterReadingUpsert({
      meterId: target.reading.meterId,
      period: target.reading.period,
      note: target.text,
    });
    // 不本地拼：重取读数与期间视图，备注与金额三值都以后端返回为准
    await Promise.all([loadDetail(), loadMeters()]);
    notice.value = `已保存 ${target.reading.period} 读数的备注`;
    noteTarget.value = null;
    noteSettledCents.value = null;
  } catch (e) {
    // 已核销又动了金额之类的拒绝，原文照贴
    noteError.value = errText(e);
  } finally {
    noteBusy.value = false;
  }
}

function cancelDelete(): void {
  pendingDelete.value = null;
  deleteError.value = "";
}

async function confirmDelete(): Promise<void> {
  const target = pendingDelete.value;
  if (!target) return;
  deleting.value = true;
  deleteError.value = "";
  notice.value = "";
  try {
    await api.meterReadingDelete(target.id);
    notice.value = `已删除 ${target.period} 读数`;
    pendingDelete.value = null;
    result.value = null;
    await Promise.all([loadDetail(), loadMeters()]);
  } catch (e) {
    // 后端拒绝（多半是「已核销」）——原文照贴，不改写成自己的话
    deleteError.value = errText(e);
  } finally {
    deleting.value = false;
  }
}

async function createMeter(): Promise<void> {
  creating.value = true;
  createError.value = "";
  notice.value = "";
  try {
    const meter = await api.meterCreate({
      meterNo: newNo.value.trim(),
      projectCode: newProject.value,
      price: num(newPrice.value) ?? undefined,
      ratio: num(newRatio.value) ?? undefined,
    });
    notice.value = `已登记电表 ${meter.meterNo}`;
    showNew.value = false;
    newNo.value = "";
    newPrice.value = "";
    newRatio.value = "1";
    await loadMeters();
    selectedId.value = meter.id;
    await loadDetail();
  } catch (e) {
    createError.value = errText(e);
  } finally {
    creating.value = false;
  }
}

async function deactivate(): Promise<void> {
  const meter = selectedMeter.value;
  if (!meter) return;
  notice.value = "";
  try {
    await api.meterDeactivate(meter.id);
    notice.value = `已停用电表 ${meter.meterNo}（历史读数与它开的电费单仍在）`;
    await loadMeters();
  } catch (e) {
    notice.value = errText(e);
  }
}

onMounted(() => {
  void loadDicts();
  void loadMeters();
});
</script>

<template>
  <div class="page page--wide mp">
    <h1 class="sr-only">电表</h1>
    <header class="mp-toolbar">
      <div class="mp-heading">
        <h2 class="mp-title">电表</h2>
        <p class="mp-hint">
          电表台账与按月读数。电量 / 电费 / 分成由后端按表计快照算出，本页只显示、不重算。
        </p>
      </div>
      <div class="mp-actions">
        <button class="btn btn-sm" type="button" :disabled="loading" @click="loadMeters()">
          <FluentIcon name="refresh" :size="14" />
          刷新
        </button>
      </div>
    </header>

    <p v-if="error" class="mp-error" role="alert">{{ error }}</p>
    <p v-if="notice" class="mp-notice">{{ notice }}</p>

    <div class="mp-grid">
      <section class="data-panel mp-list">
        <div class="mp-panel-head">
          <h3 class="mp-panel-title">电表清单</h3>
          <span class="mp-count">{{ meters.length }} 只</span>
          <button class="btn btn-sm" type="button" @click="showNew = !showNew">
            <FluentIcon name="plus" :size="14" />
            新建电表
          </button>
        </div>

        <form v-if="showNew" class="mp-new" @submit.prevent="createMeter()">
          <label class="mp-field">
            <span class="mp-label">表号</span>
            <input v-model="newNo" class="input" placeholder="如 2026-01" aria-label="表号" />
          </label>
          <label class="mp-field">
            <span class="mp-label">所属电站</span>
            <select v-model="newProject" class="input" aria-label="所属电站">
              <option value="">请选择电站</option>
              <option v-for="p in projects" :key="p.code" :value="p.code">
                {{ p.code }} {{ p.name }}
              </option>
            </select>
          </label>
          <label class="mp-field">
            <span class="mp-label">电价（元/度）</span>
            <input v-model="newPrice" class="input" type="number" step="0.0001" aria-label="电价" />
          </label>
          <label class="mp-field">
            <span class="mp-label">倍率</span>
            <input v-model="newRatio" class="input" type="number" step="0.01" aria-label="倍率" />
          </label>
          <p v-if="createError" class="mp-error">{{ createError }}</p>
          <div class="mp-new-ops">
            <button class="btn btn-sm btn-primary" type="submit" :disabled="creating">
              登记电表
            </button>
            <button class="btn btn-sm" type="button" @click="showNew = false">取消</button>
          </div>
        </form>

        <table v-if="meters.length" class="mp-table" aria-label="电表清单">
          <thead>
            <tr>
              <th>表号</th>
              <th>所属电站</th>
              <th class="num">电价</th>
              <th class="num">倍率</th>
              <th class="num">已录</th>
              <th>最近期间</th>
              <th>状态</th>
            </tr>
          </thead>
          <tbody>
            <tr
              v-for="m in meters"
              :key="m.id"
              :class="{ 'is-active': m.id === selectedId }"
              tabindex="0"
              @click="selectMeter(m)"
              @keydown.enter="selectMeter(m)"
            >
              <td class="mp-mono">{{ m.meterNo }}</td>
              <td>{{ m.projectCode }}</td>
              <td class="num">{{ priceText(m.price) }}</td>
              <td class="num">{{ m.ratio }}</td>
              <td class="num">{{ m.readingCount }} 期</td>
              <td class="mp-mono">{{ m.lastPeriod ?? "—" }}</td>
              <td>
                <span class="mp-tag" :class="{ 'is-off': m.status !== 'active' }">
                  {{ statusLabel(m.status) }}
                </span>
              </td>
            </tr>
          </tbody>
        </table>

        <EmptyState
          v-else-if="!loading"
          icon="list"
          title="还没有电表"
          desc="先在「新建电表」登记表号、所属电站与电价，再按月录读数。"
        />
      </section>

      <section class="data-panel mp-detail">
        <template v-if="selectedMeter">
          <div class="mp-panel-head">
            <h3 class="mp-panel-title">{{ selectedMeter.meterNo }}</h3>
            <span class="mp-count">{{ selectedMeter.projectCode }}</span>
            <span class="mp-tag" :class="{ 'is-off': selectedMeter.status !== 'active' }">
              {{ statusLabel(selectedMeter.status) }}
            </span>
            <button
              v-if="selectedMeter.status === 'active'"
              class="btn btn-sm"
              type="button"
              @click="deactivate()"
            >
              停用
            </button>
          </div>

          <p class="mp-snapshot">
            本次将按 电价 <strong>{{ priceText(selectedMeter.price) }}</strong> / 倍率
            <strong>{{ selectedMeter.ratio }}</strong> / 分成
            <strong>{{ shareSnapshotText(selectedProject?.shareRatio) }}</strong>
            快照（只读）；分成比例取电站资料，保存后写入快照。
            要改电价请去电表设置，本页改不了快照。
          </p>

          <form class="mp-form" @submit.prevent="submit()">
            <label class="mp-field">
              <span class="mp-label">账期</span>
              <input v-model="periodText" class="input" type="month" aria-label="账期" />
            </label>
            <label class="mp-field">
              <span class="mp-label">上期读数</span>
              <input
                v-model="prevText"
                class="input"
                type="number"
                step="0.01"
                aria-label="上期读数"
              />
            </label>
            <label class="mp-field">
              <span class="mp-label">本期读数</span>
              <input
                v-model="currText"
                class="input"
                type="number"
                step="0.01"
                aria-label="本期读数"
              />
            </label>
            <label class="mp-field mp-field-wide">
              <span class="mp-label">往来对象（必填）</span>
              <select v-model="partyCode" class="input" aria-label="往来对象">
                <option value="">请选择往来对象</option>
                <option v-for="p in parties" :key="p.code" :value="p.code">
                  {{ p.code }} {{ p.name }}
                </option>
              </select>
              <span class="mp-sub">电费应收单要挂在这位客户/单位上；不选不能提交。</span>
            </label>
            <label class="mp-field mp-field-wide">
              <span class="mp-label">备注</span>
              <input v-model="noteText" class="input" aria-label="备注" />
            </label>

            <p v-if="formError" class="mp-error mp-field-wide" role="alert">{{ formError }}</p>
            <p v-else-if="submitBlockedReason" class="mp-sub mp-field-wide">
              {{ submitBlockedReason }}
            </p>

            <div class="mp-ops mp-field-wide">
              <button class="btn btn-sm btn-primary" type="submit" :disabled="!canSubmit">
                保存读数
              </button>
              <span class="mp-sub">同表同月只能一条：已存在则改那一条。</span>
            </div>
          </form>

          <div v-if="result" class="mp-result">
            <p class="mp-result-doc">
              已生成电费应收单
              <span class="mp-mono mp-doc">{{ result.reading.documentId ?? "（无）" }}</span>
            </p>
            <dl class="mp-dl">
              <div>
                <dt>电量</dt>
                <dd>{{ qty(result.quantity) }}</dd>
              </div>
              <div>
                <dt>电费</dt>
                <dd>¥{{ money(result.amountCents) }}</dd>
              </div>
              <div>
                <dt>分成</dt>
                <dd>¥{{ money(result.shareCents) }}</dd>
              </div>
            </dl>
            <p class="mp-sub">
              快照：电价 {{ result.reading.priceSnapshot }} 元/度 · 倍率
              {{ result.reading.ratioSnapshot }} · 分成 {{ shareText(result.reading.shareRatio) }}。
              <strong>分成金额只计算，不建单据</strong>；电费应收单由上表读数自动开出。
            </p>
          </div>

          <div v-if="pendingDelete" class="mp-confirm" role="alertdialog" aria-label="删除读数确认">
            <p class="mp-confirm-title">删除 {{ pendingDelete.period }} 读数？</p>
            <p class="mp-sub">
              这条读数未核销时，会连它生成的
              <strong>电费应收单 {{ pendingDelete.documentId ?? "（无）" }}</strong>
              一起删；若那张单<strong>已核销，后端会拒绝删除</strong>并给出原因（原样显示在下面）。
            </p>
            <p v-if="deleteError" class="mp-error" role="alert">{{ deleteError }}</p>
            <div class="mp-ops">
              <button
                class="btn btn-sm btn-danger"
                type="button"
                :disabled="deleting"
                @click="confirmDelete()"
              >
                确认删除
              </button>
              <button class="btn btn-sm" type="button" @click="cancelDelete()">取消</button>
            </div>
          </div>

          <h4 class="mp-hist-title">读数与当期结果</h4>
          <table v-if="history.length" class="mp-table" aria-label="读数历史">
            <thead>
              <tr>
                <th>期间</th>
                <th class="num">上期</th>
                <th class="num">本期</th>
                <th class="num">电量</th>
                <th class="num">电费</th>
                <th class="num">分成</th>
                <th>电费应收单</th>
                <th class="num">操作</th>
              </tr>
            </thead>
            <tbody>
              <template v-for="(item, index) in history" :key="item.row.period + '-' + index">
                <tr>
                  <td class="mp-mono">{{ item.row.period }}</td>
                  <td class="num">{{ qty(item.row.prevReading) }}</td>
                  <td class="num">{{ qty(item.row.currReading) }}</td>
                  <td class="num">{{ qty(item.row.quantity) }}</td>
                  <td class="num">¥{{ money(item.row.amountCents) }}</td>
                  <td class="num" title="只计算，不建单据">¥{{ money(item.row.shareCents) }}</td>
                  <td class="mp-mono">{{ item.reading?.documentId ?? "—" }}</td>
                  <td class="num mp-ops-cell">
                    <template v-if="item.reading">
                      <button
                        class="btn btn-sm"
                        type="button"
                        :aria-label="`改 ${item.row.period} 读数的备注`"
                        @click="askNote(item.reading)"
                      >
                        改备注
                      </button>
                      <button class="btn btn-sm" type="button" @click="askDelete(item.reading)">
                        删除
                      </button>
                    </template>
                    <span v-else class="mp-sub">—</span>
                  </td>
                </tr>
                <tr
                  v-if="noteTarget && item.reading && noteTarget.reading.id === item.reading.id"
                  class="mp-note-row"
                >
                  <td colspan="8">
                    <div class="mp-note-editor">
                      <label class="mp-label" :for="`mp-note-${index}`">
                        备注（{{ item.row.period }}）
                      </label>
                      <input
                        :id="`mp-note-${index}`"
                        v-model="noteTarget.text"
                        class="input"
                        type="text"
                        aria-label="备注"
                        placeholder="例如：抄表人 / 表底照片号；留空则清空备注"
                      />
                      <p v-if="noteSettledCents" class="mp-sub mp-note-locked">
                        已核销读数只能改备注，金额锁定（这张电费单已核销 ¥{{
                          money(noteSettledCents)
                        }}）。金额要变请先反核销。
                      </p>
                      <p v-if="noteError" class="mp-error" role="alert">{{ noteError }}</p>
                      <div class="mp-ops">
                        <button
                          class="btn btn-sm btn-primary"
                          type="button"
                          :disabled="noteBusy"
                          @click="saveNote()"
                        >
                          保存备注
                        </button>
                        <button class="btn btn-sm" type="button" @click="cancelNote()">取消</button>
                      </div>
                    </div>
                  </td>
                </tr>
              </template>
            </tbody>
          </table>
          <EmptyState
            v-else
            icon="chart"
            title="这只表还没有读数"
            desc="在上面填上期与本期读数、选好往来对象，保存后会自动开电费应收单。"
          />
        </template>

        <EmptyState
          v-else
          icon="dashboard"
          title="先选一只电表"
          desc="左侧点一只表，右侧录读数。"
        />
      </section>
    </div>
  </div>
</template>

<style scoped>
.mp {
  display: flex;
  flex-direction: column;
  gap: 16px;
}

.mp-toolbar {
  display: flex;
  align-items: flex-start;
  justify-content: space-between;
  gap: 16px;
}

.mp-title {
  margin: 0;
  font-size: var(--fs-page-title);
  color: var(--text);
}

.mp-hint {
  margin: 4px 0 0;
  font-size: var(--fs-caption);
  color: var(--text-3);
}

.mp-actions {
  display: flex;
  gap: 8px;
}

.mp-grid {
  display: grid;
  grid-template-columns: minmax(0, 1fr) minmax(0, 1fr);
  gap: 16px;
  align-items: start;
}

@media (max-width: 1080px) {
  .mp-grid {
    grid-template-columns: minmax(0, 1fr);
  }
}

.mp-list,
.mp-detail {
  padding: 16px;
  display: flex;
  flex-direction: column;
  gap: 12px;
}

.mp-panel-head {
  display: flex;
  align-items: center;
  gap: 8px;
}

.mp-panel-title {
  margin: 0;
  font-size: var(--fs-body);
  color: var(--text);
}

.mp-count {
  font-size: var(--fs-caption);
  color: var(--text-3);
}

.mp-tag {
  margin-left: auto;
  padding: 2px 8px;
  border-radius: var(--radius-pill);
  background: var(--success-soft);
  color: var(--success);
  font-size: var(--fs-caption);
}

.mp-tag.is-off {
  margin-left: 0;
  background: var(--bg-card);
  color: var(--text-3);
}

.mp-table {
  width: 100%;
  border-collapse: collapse;
  font-size: var(--fs-body);
}

.mp-table th,
.mp-table td {
  padding: 6px 8px;
  border-bottom: 1px solid var(--stroke);
  text-align: left;
  white-space: nowrap;
}

.mp-table th {
  font-weight: 500;
  color: var(--text-3);
  font-size: var(--fs-caption);
}

.mp-table tbody tr {
  cursor: pointer;
}

.mp-table tbody tr.is-active {
  background: var(--bg-card);
}

.mp-table .num {
  text-align: right;
  font-variant-numeric: tabular-nums;
}

.mp-mono {
  font-family: var(--font-mono);
  font-size: var(--fs-caption);
}

.mp-new,
.mp-form {
  display: grid;
  grid-template-columns: repeat(2, minmax(0, 1fr));
  gap: 8px 12px;
  padding: 12px;
  border: 1px solid var(--stroke);
  border-radius: var(--radius-small);
  background: var(--bg-card);
}

.mp-field {
  display: flex;
  flex-direction: column;
  gap: 4px;
  min-width: 0;
}

.mp-field-wide {
  grid-column: 1 / -1;
}

.mp-label {
  font-size: var(--fs-caption);
  color: var(--text-2);
}

.mp-sub {
  font-size: var(--fs-caption);
  color: var(--text-3);
  white-space: normal;
}

.mp-ops {
  display: flex;
  align-items: center;
  gap: 8px;
}

.mp-new-ops {
  grid-column: 1 / -1;
  display: flex;
  gap: 8px;
}

.mp-snapshot {
  margin: 0;
  padding: 8px 12px;
  border: 1px solid var(--stroke);
  border-radius: var(--radius-small);
  background: var(--bg-card);
  font-size: var(--fs-caption);
  color: var(--text-2);
}

.mp-result {
  padding: 12px;
  border: 1px solid var(--success);
  border-radius: var(--radius-small);
  background: var(--success-soft);
  display: flex;
  flex-direction: column;
  gap: 8px;
}

.mp-result-doc {
  margin: 0;
  font-size: var(--fs-body);
  color: var(--text);
}

.mp-doc {
  padding: 2px 6px;
  border-radius: var(--radius-small);
  background: var(--bg-card);
}

.mp-dl {
  display: flex;
  gap: 24px;
  margin: 0;
}

.mp-dl div {
  display: flex;
  flex-direction: column;
  gap: 2px;
}

.mp-dl dt {
  font-size: var(--fs-caption);
  color: var(--text-3);
}

.mp-dl dd {
  margin: 0;
  font-size: var(--fs-body);
  font-variant-numeric: tabular-nums;
  color: var(--text);
}

.mp-confirm {
  padding: 12px;
  border: 1px solid var(--danger);
  border-radius: var(--radius-small);
  background: var(--danger-soft);
  display: flex;
  flex-direction: column;
  gap: 8px;
}

.mp-confirm-title {
  margin: 0;
  font-size: var(--fs-body);
  color: var(--danger);
}

.mp-hist-title {
  margin: 8px 0 0;
  font-size: var(--fs-body);
  color: var(--text);
}

.mp-error {
  margin: 0;
  font-size: var(--fs-caption);
  color: var(--danger);
  white-space: normal;
}

.mp-notice {
  margin: 0;
  padding: 8px 12px;
  border-radius: var(--radius-small);
  background: var(--success-soft);
  color: var(--text-2);
  font-size: var(--fs-caption);
}

/* 「改备注」就地编辑：挂在读数行下面，只改备注、不动金额 */
.mp-ops-cell {
  display: flex;
  gap: 8px;
  justify-content: flex-end;
}
.mp-note-row > td {
  background: var(--bg-card);
  border-top: 1px dashed var(--stroke);
}
.mp-note-editor {
  display: flex;
  flex-direction: column;
  gap: 8px;
  padding: 8px 0;
}
.mp-note-editor .input {
  width: 100%;
}
.mp-note-locked {
  margin: 0;
  color: var(--text-2);
}
</style>

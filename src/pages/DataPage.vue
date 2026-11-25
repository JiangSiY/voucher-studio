<script setup lang="ts">
/**
 * 数据页（v0.27）：数据库视图 + 行内展开。
 *
 * 本页是全站唯一的新建 / 导入 / 打印导出入口；台账三段与「待入账」都落在视图 chip 上。
 * 行展开直接嵌 `VoucherEditor`（同一套校验/附件/台账字段），不再另造编辑面。
 */
import { computed, onMounted, reactive, ref, watch } from "vue";
import { useRoute, useRouter } from "vue-router";
import FluentIcon from "../components/FluentIcon.vue";
import VoucherEditor from "../components/voucher/VoucherEditor.vue";
import { assetUrl } from "../api/asset";
import {
  api,
  type BizDetail,
  type DevW2Outcome,
  type DevW2Result,
  type DocKindList,
  type ImportBatch,
  type Voucher,
  type VoucherDetail,
  type VoucherQuery,
  type VoucherRowMeta,
  type VoucherStatus,
  type VoucherThumb,
  type WpsSyncStatus,
} from "../api/client";
import {
  columnType,
  formatDate,
  formatMoney,
  requiredColumns,
  UNCLASSIFIED_LABEL,
} from "../composables/docKind";
import { toast, toastError } from "../stores/toast";
import { useModalRoute } from "../composables/useModalRoute";
import NewRecordDialog from "../components/dialogs/NewRecordDialog.vue";
import LedgerImportDialog from "../components/ledger/LedgerImportDialog.vue";
import ReauthBanner from "../components/wps/ReauthBanner.vue";
import ViewScopeDialog from "../components/wps/ViewScopeDialog.vue";
import { fmtWpsMessage } from "../utils/wpsTime";

type View = "all" | "missing" | "legacy" | "booked" | "draft" | "month" | "batches";

const views: { key: View; label: string }[] = [
  { key: "all", label: "全部" },
  { key: "missing", label: "待补凭证" },
  { key: "legacy", label: "历史未补" },
  { key: "booked", label: "待入账" },
  { key: "draft", label: "待核对" },
  { key: "month", label: "本月" },
  { key: "batches", label: "导入批次" },
];

/**
 * 未按 doc_kind 筛选时的列（与重构前的 10 列完全一致）。
 * 按 doc_kind 筛选后改用服务端下发的 `displayColumns`（唯一真源在 Rust），
 * 两套列都走同一个渲染器——按列声明类型选渲染，不按值猜。
 */
const LEGACY_COLUMNS = [
  "编号",
  "日期",
  "客户",
  "摘要",
  "类别",
  "金额",
  "凭证",
  "状态",
  "入账",
] as const;

/** 「未分类」chip 的哨兵值（与真实 doc_kind code 不会冲突） */
const NONE_KIND = "__none";

/** 窄屏隐藏的列（保持重构前的取舍，另加七类单据专有列） */
const HIDE_SM = new Set([
  "编号",
  "摘要",
  "类别",
  "凭证",
  "入账",
  "项目",
  "电表",
  "月度",
  "账户",
  "方向",
  "票据类型",
  "合同期限",
  "发票号",
  "税额",
]);

const statusLabel: Record<VoucherStatus, string> = {
  draft: "草稿",
  reviewed: "已复核",
  exported: "已导出",
  archived: "已归档",
};

const route = useRoute();
const validView = (v: unknown): v is View =>
  typeof v === "string" && views.some((x) => x.key === v);
const activeView = ref<View>(validView(route.query.view) ? route.query.view : "all");
const page = ref(1);
const pageSize = 50;
const total = ref(0);
const loading = ref(false);
const error = ref("");
const items = ref<Voucher[]>([]);
const thumbs = ref<Record<number, VoucherThumb>>({});
const meta = ref<Record<number, VoucherRowMeta>>({});
const batches = ref<ImportBatch[]>([]);
const batchId = ref<number | null>(null);
const expanded = ref<number | null>(null);
const details = reactive<Record<number, VoucherDetail>>({});
const detailBusy = ref(0);
// 七类单据（doc_kind）：展示名/显示列的唯一真源是服务端 `doc_kind_list`，
// 前端只读声明，**不再抄一份**列清单（方案 §3.3）。
const docKindList = ref<DocKindList | null>(null);
/** "" = 全部；`NONE_KIND` = 未分类；其余 = doc_kind code（服务端筛选） */
const activeDocKind = ref<string>("");
/** 行级台账字段缓存（列清单含 biz 字段时按页预取；仅内存态，切页即失效无妨） */
const bizMap = reactive<Record<number, BizDetail>>({});

const { open } = useModalRoute();
const router = useRouter();
const newOpen = ref(route.query.new === "1");
// dev W2 面板仍是开发模式专属（面板本身与 dev_w2_mock_sync 的整块退役属方案
// §8.8#1，留给批二）；这里只摘掉"桌面壳内"这一层判定，面板在 Web 开发模式仍可用
const isDev = import.meta.env.DEV;
const w2Busy = ref(false);
const w2Error = ref("");
const w2Result = ref<DevW2Result | null>(null);
// W2 面板的失效/冷却/待处理状态（S0-07/S0-08）：批次结束后保留，恢复后仍能看见待处理项。
// 最后同步时间与待处理队列来自只读命令 wps_sync_status（本机 SQLite，零网络）。
const syncStatus = ref<WpsSyncStatus | null>(null);
const syncStatusUnavailable = ref(false);
const cooldownUntil = ref<string | null>(null);
const scopeDialogOpen = ref(false);
const SCOPE_CONFIRMED_KEY = "voucher.w2.scopeConfirmed";
const scopeConfirmed = ref(readScopeConfirmed());
// 台账 CSV 导入向导（B5 清场后原「台账」页退役，向导接到「导入批次」视图）
const ledgerImportOpen = ref(false);
// 逐行「已入账」在途标记：同一行只允许一个请求，防连点重复写库
const bookedBusy = ref<Set<number>>(new Set());

const w2StatusLabel: Record<string, string> = {
  succeeded: "成功",
  unknown: "结果不明",
  rejected: "整批拒绝",
  pending_backfill: "待回填",
  not_attempted: "未尝试",
};

function readScopeConfirmed(): boolean {
  try {
    return sessionStorage.getItem(SCOPE_CONFIRMED_KEY) === "1";
  } catch {
    // 隐私模式 / 会话存储不可用：退化为仅内存态，本次会话内仍只弹一次。
    return false;
  }
}

/**
 * 只读状态：本机最近同步时刻与待处理队列（`wps_sync_status`）。
 *
 * 只在挂载时调用一次，之后不因任何批次结果自动重查——拿到状态不得触发同步、重试或
 * 任何 WPS 请求。命令不可用（旧版桌面壳 / 裁剪的 api mock / 查询报错）时安静降级：
 * 时间显示「—（状态不可用）」、徽标隐藏，页面其余部分照常。
 */
async function loadWpsSyncStatus() {
  const call = api.wpsSyncStatus;
  if (typeof call !== "function") return;
  try {
    syncStatus.value = await call();
    syncStatusUnavailable.value = false;
  } catch {
    syncStatus.value = null;
    syncStatusUnavailable.value = true;
  }
}

/** 徽标只显示待回填条数（`pendingCount`）；结果不明（`unknownCount`）在横幅里单独成句。 */
const pendingBadge = computed(() => {
  if (syncStatusUnavailable.value || !syncStatus.value) return 0;
  return syncStatus.value.pendingCount;
});

/** 查看范围二次确认：只记住本会话已确认，不发任何请求（S0-07 口径）。 */
function confirmScope() {
  scopeConfirmed.value = true;
  scopeDialogOpen.value = false;
  try {
    sessionStorage.setItem(SCOPE_CONFIRMED_KEY, "1");
  } catch {
    // 同上：存储不可用不阻断只读浏览。
  }
}

/** 「重新授权」：仅调用既有本地合成 auth_recover，真实 OAuth 未实现。 */
function onReauth() {
  void runDevW2("auth_recover");
}

async function runDevW2(action: "pull" | "write" | "auth_recover", scenario?: string) {
  w2Busy.value = true;
  w2Error.value = "";
  try {
    const result = await api.devW2MockSync(action, scenario);
    w2Result.value = result;
    if (result.batch) {
      // 新批次自带冷却状态：有则更新，无则清掉旧提示，避免过期横幅长期驻留。
      cooldownUntil.value = result.batch.cooldownUntil;
    }
    // 授权失效且本会话尚未确认查看范围：先确认「只能看本机缓存」，再继续。
    if (result.batch?.authRequired && !scopeConfirmed.value) scopeDialogOpen.value = true;
  } catch (e) {
    w2Error.value = String(e);
  } finally {
    w2Busy.value = false;
  }
}

function w2LinkText(o: DevW2Outcome): string {
  if (!o.savedLink) return "未保存";
  return o.linkState === "linked" ? "已关联" : "已保存（未认领）";
}

function ymd(d: Date): string {
  return `${d.getFullYear()}-${String(d.getMonth() + 1).padStart(2, "0")}-${String(d.getDate()).padStart(2, "0")}`;
}

function monthRange(): { from: string; to: string } {
  const now = new Date();
  const first = new Date(now.getFullYear(), now.getMonth(), 1);
  const last = new Date(now.getFullYear(), now.getMonth() + 1, 0);
  return { from: ymd(first), to: ymd(last) };
}

const query = computed<VoucherQuery>(() => {
  const base: VoucherQuery = { page: page.value, pageSize, sort: "date_desc" };
  // doc_kind 筛选由**服务端**做（`VoucherQuery.docKinds`）：不在前端过滤当前页、
  // 不自算条数——`total` 与列表都取服务端返回值（t31 契约，见方案 §4.4）。
  if (activeDocKind.value !== "") {
    base.docKinds = [activeDocKind.value === NONE_KIND ? "" : activeDocKind.value];
  }
  const q = route.query;
  if (typeof q.ocr === "string" && q.ocr) base.ocrStatus = q.ocr;
  if (q.amountEmpty === "1") base.amountEmpty = true;
  if (typeof q.stale === "string" && q.stale) base.staleDays = Number(q.stale);
  if (q.exported === "any") base.exported = "any";
  switch (activeView.value) {
    case "missing":
      return { ...base, noImage: true, attachmentRequired: true };
    case "legacy":
      return { ...base, noImage: true, attachmentRequired: false };
    case "booked":
      return { ...base, booked: false };
    case "draft":
      return { ...base, statuses: ["draft"] };
    case "month": {
      const { from, to } = monthRange();
      return { ...base, dateFrom: from, dateTo: to };
    }
    case "batches":
      return batchId.value === null ? { ...base, page: 1 } : { ...base, batchId: batchId.value };
    default:
      return base;
  }
});

async function load() {
  if (activeView.value === "batches" && batchId.value === null) {
    items.value = [];
    total.value = 0;
    return;
  }
  loading.value = true;
  error.value = "";
  try {
    const res = await api.listVouchers(query.value);
    items.value = res.items;
    thumbs.value = res.thumbs;
    meta.value = res.meta ?? {};
    total.value = res.total;
    await ensureFocus();
    void ensureBizRows(res.items);
  } catch (e) {
    error.value = String(e);
    toastError(e);
  } finally {
    loading.value = false;
  }
}

/** 深链 ?focus=<id>：目标不在当前页时单独取回并置顶展开。 */
async function ensureFocus() {
  const id = Number(route.query.focus);
  if (!id || !Number.isFinite(id)) return;
  if (!items.value.some((r) => r.id === id)) {
    const d = await api.getVoucher(id);
    if (!d) return;
    items.value = [d.voucher, ...items.value];
    meta.value = { ...meta.value, [id]: d.rowMeta };
    if (d.attachments[0]) thumbs.value = { ...thumbs.value, [id]: d.attachments[0] };
  }
  expanded.value = id;
  await loadDetail(id);
}

/** 台账 CSV 导入完成后刷新批次下拉（清空缓存再拉，否则 loadBatches 会直接返回） */
async function onLedgerImported() {
  batches.value = [];
  batchId.value = null;
  await loadBatches();
}

async function loadBatches() {
  if (batches.value.length) return;
  try {
    batches.value = await api.listImportBatches(30);
  } catch (e) {
    toastError(e);
  }
}

function viewRows(): Voucher[] {
  if (activeView.value === "booked") {
    return items.value.filter((v) => !!thumbs.value[v.id] && !meta.value[v.id]?.booked);
  }
  return items.value;
}

const rows = computed(() => viewRows());

function metaOf(id: number): VoucherRowMeta {
  return meta.value[id] ?? { booked: false, batchId: null, attachmentRequired: true, docKind: "" };
}

/**
 * 人工勾「已入账」/ 取消（B5 遗留补收尾：原台账页的 `markBooked` 随页退役丢了入口）。
 *
 * 成功后只就地改这一行的 `meta`，不整表重拉——重拉会丢滚动位置；
 * 「待入账」视图的过滤条件就是 `!booked`，勾上后该行自然消失，属预期，不报错。
 * 失败时 `meta` 不动（标签保持原状），错误交给页面既有的 toast 通道。
 */
async function toggleBooked(r: Voucher) {
  if (bookedBusy.value.has(r.id)) return;
  const target = !metaOf(r.id).booked;
  bookedBusy.value = new Set(bookedBusy.value).add(r.id);
  try {
    await api.setLedgerBooked(r.id, target);
    meta.value = { ...meta.value, [r.id]: { ...metaOf(r.id), booked: target } };
  } catch (e) {
    toastError(e);
  } finally {
    const rest = new Set(bookedBusy.value);
    rest.delete(r.id);
    bookedBusy.value = rest;
  }
}

function amountText(cents: number | null): string {
  return formatMoney(cents);
}

/** 读一次七类声明（失败静默：页面退回「未分类」兜底与既有列，不阻塞列表） */
async function loadDocKindList() {
  const call = api.docKindList;
  if (typeof call !== "function") return;
  try {
    docKindList.value = await call();
  } catch {
    docKindList.value = null;
  }
}

/** chip 列表：全部 / 七类（服务端顺序）/ 未分类 */
const docKindChips = computed<{ key: string; label: string }[]>(() => [
  { key: "", label: "全部类" },
  ...(docKindList.value?.kinds ?? []).map((k) => ({ key: k.code, label: k.display })),
  { key: NONE_KIND, label: UNCLASSIFIED_LABEL },
]);

/**
 * 当前列清单：未按 doc_kind 筛选 → 重构前的 10 列；筛选后 → 服务端 `displayColumns`。
 * 服务端没给（或该 code 没有声明）时回退到既有列，绝不渲染空表头。
 */
const columns = computed<string[]>(() => {
  const code = activeDocKind.value;
  if (code === "" || code === NONE_KIND) return [...LEGACY_COLUMNS];
  const hit = docKindList.value?.displayColumns?.find((d) => d.code === code);
  const cols = hit?.columns ?? [];
  return cols.length ? cols : [...LEGACY_COLUMNS];
});

/**
 * 当前类的必填列（帮用户看出「这一类的哪些列不能空」）。真源仍是后端：
 * `doc_kind_list.requiredFields` + 显示列声明；真的拦截靠 `BizDetail.missing`。
 */
const requiredCols = computed<Set<string>>(() => {
  const code = activeDocKind.value;
  if (code === "" || code === NONE_KIND) return new Set<string>();
  const hit = docKindList.value?.requiredFields?.find((r) => r.code === code);
  return new Set(requiredColumns(hit?.fields ?? []));
});

/** 是否有列需要行级台账字段（有就按页预取，没有就不发请求） */
const needsBizFields = computed(() =>
  columns.value.some((c) =>
    ["项目", "电表", "月度", "账户", "方向", "票据类型", "合同期限", "发票号", "税额"].includes(c),
  ),
);

function setDocKind(key: string) {
  activeDocKind.value = key;
  page.value = 1;
  expanded.value = null;
}

/**
 * 按页预取行级台账字段（`get_biz_fields`）。
 *
 * 为什么是 N 次而不是一条批量命令：列表契约目前只下发 `docKind`（t31），
 * doc_kind 专有列（项目/电表/月度/账户/方向/票据类型/发票号）的值仍在 `BizDetail` 里。
 * 这里的 N ≤ pageSize(50) 且只在本机 localhost 服务端、只在筛选态触发；等后端出批量
 * 命令（建议 `biz_fields_batch`）后删掉这段即可。失败按「未填」渲染，不影响列表。
 */
async function ensureBizRows(list: Voucher[]) {
  if (!needsBizFields.value) return;
  const queue = list.filter((r) => !bizMap[r.id]).map((r) => r.id);
  if (!queue.length) return;
  const run = async () => {
    for (;;) {
      const id = queue.shift();
      if (id === undefined) return;
      try {
        bizMap[id] = await api.getBizFields(id);
      } catch {
        // 单行读失败只让这一行的 biz 列为「—」，不拖垮整页
      }
    }
  };
  // 并发 6：本机服务端够快，又不至于一次打出 50 个连接
  await Promise.all(Array.from({ length: Math.min(6, queue.length) }, run));
}

function cellText(r: Voucher, col: string): string {
  const biz = bizMap[r.id]?.fields;
  switch (col) {
    case "编号":
      return r.voucherNo || "—";
    case "客户":
    case "对方":
      return r.counterparty || "—";
    case "摘要":
      return r.description || "—";
    case "类别":
      return categoryOf(r);
    case "项目":
      return biz?.projectName || "—";
    case "电表":
      return biz?.meterNo || "—";
    case "月度":
      return biz?.meterMonth || "—";
    case "账户":
      return biz?.account || "—";
    case "发票号":
      return biz?.invoiceNo || "—";
    // 合同期限 / 税额：列表契约（Voucher + RowMeta + biz 字段）尚未下发这两列的数据源，
    // 按「—」渲染而不是猜一个值（列声明照常显示，缺数据不藏列）。
    case "合同期限":
    case "税额":
      return "—";
    default:
      return "—";
  }
}

function cellEnum(r: Voucher, col: string): string {
  const biz = bizMap[r.id]?.fields;
  if (col === "状态") return statusLabel[r.status];
  if (col === "方向") return biz?.flowDir || "—";
  if (col === "票据类型") return biz?.ticketType || "—";
  return "—";
}

function cellMoney(r: Voucher, col: string): number | null {
  if (col === "金额" || col === "价税合计") return r.amountCents;
  // 税额：列表未下发（同 cellText 的说明）
  return null;
}

function cellClass(col: string): Record<string, boolean> {
  return {
    "data-amount": columnType(col) === "money",
    "col-hide-sm": HIDE_SM.has(col),
  };
}

function categoryOf(v: Voucher): string {
  return v.tags.find((t) => t !== "收入" && t !== "支出") ?? "—";
}

function thumbUrl(id: number): string {
  const t = thumbs.value[id];
  return t?.fileAbs ? assetUrl(t.fileAbs) : "";
}

function toggle(id: number) {
  if (expanded.value === id) {
    expanded.value = null;
    return;
  }
  expanded.value = id;
  void loadDetail(id);
}

async function loadDetail(id: number) {
  if (details[id]) return;
  detailBusy.value += 1;
  try {
    details[id] = await api.getVoucher(id);
  } catch (e) {
    toastError(e);
  } finally {
    detailBusy.value -= 1;
  }
}

function onSaved(v: Voucher) {
  const i = items.value.findIndex((x) => x.id === v.id);
  if (i >= 0) items.value[i] = v;
  details[v.id] = { ...details[v.id], voucher: v };
  void load();
}

function onDetail(d: VoucherDetail) {
  details[d.voucher.id] = d;
}

function setView(v: View) {
  activeView.value = v;
  page.value = 1;
  expanded.value = null;
  if (v === "batches") void loadBatches();
}

function goto(p: number) {
  page.value = Math.max(1, p);
  expanded.value = null;
  void load();
}

function later(what: string) {
  toast.info(`${what}将在 B2b 后续接入`);
}

async function importNow() {
  try {
    const summary = await api.pickAndImport(true);
    if (summary) {
      toast.success(`已导入 ${summary.vouchers.length} 张凭证`);
      await load();
    }
  } catch (e) {
    toastError(e);
  }
}

function openNew() {
  newOpen.value = true;
  void router.replace({ query: { ...route.query, new: "1" } });
}

function closeNew() {
  newOpen.value = false;
  const q = { ...route.query };
  delete q.new;
  void router.replace({ query: q });
}

async function onCreated(v: Voucher) {
  closeNew();
  await load();
  expanded.value = v.id;
  await loadDetail(v.id);
}

watch(
  () => route.query.new,
  (v) => {
    newOpen.value = v === "1";
  },
);

watch(
  () => route.query.view,
  (v) => {
    activeView.value = validView(v) ? v : "all";
    page.value = 1;
  },
);

watch(
  () => route.query.focus,
  () => {
    void ensureFocus();
  },
);

onMounted(() => {
  void load();
  // 七类单据声明（列清单/展示名的唯一真源）：失败静默，列表照常用既有列
  void loadDocKindList();
  // 同步状态只查一次（只读本地库）；查询失败由 loadWpsSyncStatus 内部降级，不影响列表。
  void loadWpsSyncStatus();
});
watch(query, load);
</script>

<template>
  <div class="page page--wide">
    <div class="data-toolbar">
      <div class="data-chips" role="group" aria-label="单据类型" data-kind-chips>
        <button
          v-for="k in docKindChips"
          :key="k.key"
          class="chip chip-kind"
          :class="{ 'is-active': activeDocKind === k.key }"
          type="button"
          :aria-pressed="activeDocKind === k.key"
          @click="setDocKind(k.key)"
        >
          {{ k.label }}
        </button>
      </div>

      <div class="data-chips" role="group" aria-label="视图">
        <button
          v-for="v in views"
          :key="v.key"
          class="chip"
          :class="{ 'is-active': activeView === v.key }"
          type="button"
          :aria-pressed="activeView === v.key"
          @click="setView(v.key)"
        >
          {{ v.label }}
        </button>
      </div>

      <div class="data-actions">
        <button class="btn btn-primary" type="button" @click="openNew">
          <FluentIcon name="plus" :size="14" />
          <span>新建条目</span>
        </button>
        <button class="btn" type="button" @click="importNow">
          <FluentIcon name="upload" :size="14" />
          <span>导入</span>
        </button>
        <button class="btn" type="button" @click="open('export')">
          <FluentIcon name="print" :size="14" />
          <span>打印导出</span>
        </button>
        <button
          class="btn btn-icon"
          type="button"
          aria-label="筛选"
          title="筛选"
          @click="later('筛选')"
        >
          <FluentIcon name="compare" :size="16" />
        </button>
        <button
          class="btn btn-icon"
          type="button"
          aria-label="列设置"
          title="列设置"
          @click="later('列设置')"
        >
          <FluentIcon name="list" :size="16" />
        </button>
      </div>
    </div>

    <section v-if="isDev" class="dev-w2" aria-label="开发本地模拟同步">
      <ViewScopeDialog
        :visible="scopeDialogOpen"
        :last-synced-at="syncStatus?.lastSyncAt ?? null"
        :status-unavailable="syncStatusUnavailable"
        @confirm="confirmScope"
        @cancel="scopeDialogOpen = false"
      />
      <div class="dev-w2-head">
        <div>
          <strong class="dev-w2-title">
            开发本地模拟同步（W2 Mock）
            <span
              v-if="pendingBadge > 0"
              class="dev-w2-badge"
              data-testid="w2-pending-badge"
              :aria-label="`待处理 ${pendingBadge} 项`"
              >{{ pendingBadge }}</span
            >
          </strong>
          <p>仅在 debug + VOUCHER_W2_MOCK=1 + 临时数据目录可用；不连接真实 WPS。</p>
        </div>
        <div class="dev-w2-actions">
          <button class="btn btn-sm" type="button" :disabled="w2Busy" @click="runDevW2('pull')">
            拉取 11 表（只读）
          </button>
          <button
            class="btn btn-sm"
            type="button"
            :disabled="w2Busy"
            @click="runDevW2('write', 'normal')"
          >
            模拟创建（正常）
          </button>
          <button
            class="btn btn-sm"
            type="button"
            :disabled="w2Busy"
            @click="runDevW2('write', 'timeout_second')"
          >
            模拟创建（第二笔超时）
          </button>
          <button
            class="btn btn-sm"
            type="button"
            :disabled="w2Busy"
            @click="runDevW2('write', 'missing_reference')"
          >
            模拟创建（缺引用）
          </button>
          <button
            class="btn btn-sm"
            type="button"
            :disabled="w2Busy"
            @click="runDevW2('write', 'auth_expired')"
          >
            模拟创建（授权失效 400006）
          </button>
          <button
            class="btn btn-sm"
            type="button"
            :disabled="w2Busy"
            @click="runDevW2('write', 'rate_limited')"
          >
            模拟创建（限流 429）
          </button>
          <button
            class="btn btn-sm"
            type="button"
            :disabled="w2Busy"
            @click="runDevW2('write', 'c5_blocked')"
          >
            模拟创建（C5 阻断）
          </button>
          <button
            class="btn btn-sm"
            type="button"
            :disabled="w2Busy"
            @click="runDevW2('auth_recover')"
          >
            恢复授权（本地合成）
          </button>
        </div>
      </div>
      <p v-if="w2Error" class="dev-w2-error">{{ fmtWpsMessage(w2Error) }}</p>
      <ReauthBanner
        :auth-required="w2Result?.batch?.authRequired ?? false"
        :last-sync-at="syncStatus?.lastSyncAt ?? null"
        :pending-count="syncStatus?.pendingCount ?? 0"
        :unknown-count="syncStatus?.unknownCount ?? 0"
        :pending-items="syncStatus?.pendingItems ?? []"
        :status-unavailable="syncStatusUnavailable"
        :cooldown-until="cooldownUntil"
        @reauth="onReauth"
      />
      <template v-if="w2Result">
        <p class="dev-w2-meta">
          {{ w2Result.mode }} · 数据目录 {{ w2Result.dataDir }} · 拉取
          <template v-if="w2Result.pull">
            {{ w2Result.pull.complete ? "完整" : "不完整" }}（{{ w2Result.pull.sheets.length }} 表）
          </template>
          <template v-else>已跳过（前置阻断，零请求）</template>
          · Mock 请求 {{ w2Result.mockRequests.total }}（list {{ w2Result.mockRequests.list }} /
          create {{ w2Result.mockRequests.create }}）<template
            v-if="w2Result.mockRequests.createKeys.length"
          >
            · create 键 {{ w2Result.mockRequests.createKeys.join("、") }}
          </template>
        </p>
        <p v-if="w2Result.pull?.writesBlocked" class="dev-w2-error">
          {{ w2Result.pull.blockedReason ?? "索引不完整，写入已阻断。" }}
        </p>
        <p v-if="w2Result.pull?.writesBlocked && w2Result.pull.complete" class="dev-w2-warn">
          create 请求 0：严格入口在预检前阻断，未进入写入。
        </p>
        <div v-if="w2Result.batch" class="dev-w2-tablewrap">
          <table class="dev-w2-table">
            <thead>
              <tr>
                <th>#</th>
                <th>幂等键</th>
                <th>结果</th>
                <th>远端记录</th>
                <th>保存关联</th>
                <th>正式入账</th>
                <th>错误</th>
              </tr>
            </thead>
            <tbody>
              <tr v-for="o in w2Result.batch.outcomes" :key="o.idempotencyKey">
                <td>{{ o.sequence }}</td>
                <td>{{ o.idempotencyKey }}</td>
                <td>
                  <span class="dev-w2-status" :data-status="o.status">{{
                    w2StatusLabel[o.status] ?? o.status
                  }}</span>
                </td>
                <td>{{ o.remoteRecordId ?? "—" }}</td>
                <td>{{ w2LinkText(o) }}</td>
                <td>{{ o.posted ? "已入账" : "未入账" }}</td>
                <td class="dev-w2-err">{{ o.error ? fmtWpsMessage(o.error) : "—" }}</td>
              </tr>
            </tbody>
          </table>
          <p v-if="w2Result.batch.stopped" class="dev-w2-meta">本批已按停止规则终止。</p>
        </div>
      </template>
    </section>

    <div v-if="activeView === 'batches'" class="data-batchbar">
      <button class="btn" type="button" @click="ledgerImportOpen = true">
        <FluentIcon name="upload" :size="14" />
        <span>导入台账 CSV</span>
      </button>
      <label class="data-field">
        <span>导入批次</span>
        <select v-model="batchId" class="input" @change="goto(1)">
          <option :value="null">请选择批次</option>
          <option v-for="b in batches" :key="b.id" :value="b.id">
            {{ b.createdAt.slice(0, 10) }} · {{ b.fileName }} · {{ b.created }} 条
          </option>
        </select>
      </label>
    </div>

    <div class="data-panel">
      <table class="data-table">
        <thead>
          <tr>
            <th class="data-check" scope="col"><span class="sr-only">选择</span></th>
            <th
              v-for="col in columns"
              :key="col"
              :class="cellClass(col)"
              :data-col="col"
              scope="col"
            >
              {{ col }}<span v-if="requiredCols.has(col)" class="col-req" title="该类必填">*</span>
            </th>
          </tr>
        </thead>
        <tbody>
          <template v-for="r in rows" :key="r.id">
            <tr
              class="data-row"
              :class="{ 'is-open': expanded === r.id }"
              tabindex="0"
              :aria-expanded="expanded === r.id"
              @click="toggle(r.id)"
              @keydown.enter="toggle(r.id)"
            >
              <td class="data-check" @click.stop>
                <input type="checkbox" :aria-label="`选择 ${r.voucherNo}`" />
              </td>
              <td v-for="col in columns" :key="col" :class="cellClass(col)" :data-col="col">
                <!-- 图片（凭证）：缩略图 / 缺 / 历史豁免 -->
                <template v-if="columnType(col) === 'image'">
                  <img
                    v-if="thumbUrl(r.id)"
                    :src="thumbUrl(r.id)"
                    class="data-thumb-img"
                    alt=""
                    loading="lazy"
                  />
                  <span
                    v-else-if="metaOf(r.id).attachmentRequired"
                    class="data-thumb data-thumb--missing"
                    >缺</span
                  >
                  <span v-else class="data-thumb" title="迁移豁免：历史无凭证条目">免</span>
                </template>
                <!-- 布尔（入账）：按钮，行内点击不展开 -->
                <template v-else-if="columnType(col) === 'bool'">
                  <button
                    class="data-booked is-action"
                    type="button"
                    :class="{ 'is-on': metaOf(r.id).booked }"
                    :disabled="bookedBusy.has(r.id)"
                    :aria-label="
                      metaOf(r.id).booked ? '已入账，点击取消' : '未入账，点击标记已入账'
                    "
                    :title="metaOf(r.id).booked ? '点击取消已入账' : '点击标记已入账'"
                    @click.stop="toggleBooked(r)"
                    @keydown.enter.stop
                    @keydown.space.stop
                  >
                    {{ metaOf(r.id).booked ? "已入" : "未入" }}
                  </button>
                </template>
                <!-- 枚举（状态/方向/票据类型）：徽标 -->
                <template v-else-if="columnType(col) === 'enum'">
                  <span v-if="col === '状态'" class="data-status" :data-status="r.status">{{
                    cellEnum(r, col)
                  }}</span>
                  <span v-else class="tag tag-muted" :data-kind-value="cellEnum(r, col)">{{
                    cellEnum(r, col)
                  }}</span>
                </template>
                <!-- 金额：右对齐千分位 -->
                <template v-else-if="columnType(col) === 'money'">
                  {{ amountText(cellMoney(r, col)) }}
                </template>
                <!-- 日期：本地化 -->
                <template v-else-if="columnType(col) === 'date'">
                  {{ formatDate(r.voucherDate) }}
                </template>
                <!-- 文本（未知列名也落这里，不崩） -->
                <template v-else>{{ cellText(r, col) }}</template>
              </td>
            </tr>
            <tr v-if="expanded === r.id" class="data-expand">
              <td :colspan="columns.length + 1">
                <div v-if="details[r.id]" class="data-expand-inner">
                  <VoucherEditor
                    :voucher="details[r.id].voucher"
                    :detail="details[r.id]"
                    @saved="onSaved"
                    @detail="onDetail"
                  />
                </div>
                <p v-else class="wb-empty">{{ detailBusy ? "正在读取…" : "展开失败，请重试。" }}</p>
              </td>
            </tr>
          </template>
          <tr v-if="!rows.length && !loading">
            <td :colspan="columns.length + 1">
              <p class="wb-empty">
                {{
                  error || (activeView === "legacy" ? "没有历史未补凭证。" : "当前视图没有条目。")
                }}
              </p>
            </td>
          </tr>
        </tbody>
      </table>
      <div class="data-cards">
        <template v-for="r in rows" :key="`card-${r.id}`">
          <div
            class="data-card"
            role="button"
            tabindex="0"
            :aria-expanded="expanded === r.id"
            @click="toggle(r.id)"
            @keydown.enter="toggle(r.id)"
            @keydown.space.prevent="toggle(r.id)"
          >
            <span class="data-card-top">
              <span>{{ r.voucherDate }}</span>
              <span class="data-status" :data-status="r.status">{{ statusLabel[r.status] }}</span>
            </span>
            <span class="data-card-main">
              <span class="data-card-party">{{ r.counterparty || "—" }}</span>
              <span class="data-card-amount">{{ amountText(r.amountCents) }}</span>
            </span>
            <span class="data-card-desc">{{ r.description || "—" }}</span>
            <span class="data-card-flags">
              <span v-if="thumbUrl(r.id)" class="data-card-flag is-on">有凭证</span>
              <span v-else-if="metaOf(r.id).attachmentRequired" class="data-card-flag is-missing"
                >缺凭证</span
              >
              <span v-else class="data-card-flag">历史豁免</span>
              <button
                class="data-card-flag is-action"
                type="button"
                :class="{ 'is-on': metaOf(r.id).booked }"
                :disabled="bookedBusy.has(r.id)"
                :aria-label="metaOf(r.id).booked ? '已入账，点击取消' : '未入账，点击标记已入账'"
                @click.stop="toggleBooked(r)"
                @keydown.enter.stop
                @keydown.space.stop
              >
                {{ metaOf(r.id).booked ? "已入账" : "未入账" }}
              </button>
            </span>
          </div>
          <div v-if="expanded === r.id" class="data-card-expand">
            <VoucherEditor
              v-if="details[r.id]"
              :voucher="details[r.id].voucher"
              :detail="details[r.id]"
              @saved="onSaved"
              @detail="onDetail"
            />
            <p v-else class="wb-empty">{{ detailBusy ? "正在读取…" : "展开失败，请重试。" }}</p>
          </div>
        </template>
      </div>
      <div class="data-pager">
        <span>共 {{ total }} 条 · 每页 {{ pageSize }}</span>
        <span class="data-pager-actions">
          <button class="btn btn-sm" type="button" :disabled="page <= 1" @click="goto(page - 1)">
            上一页
          </button>
          <span class="data-pager-page">第 {{ page }} 页</span>
          <button
            class="btn btn-sm"
            type="button"
            :disabled="page * pageSize >= total"
            @click="goto(page + 1)"
          >
            下一页
          </button>
        </span>
      </div>
    </div>
    <NewRecordDialog :open="newOpen" @close="closeNew" @saved="onCreated" />
    <LedgerImportDialog
      :visible="ledgerImportOpen"
      @close="ledgerImportOpen = false"
      @done="onLedgerImported"
    />
  </div>
</template>

<style scoped>
.dev-w2 {
  margin-bottom: var(--s-3);
  padding: var(--s-3);
  border: 1px dashed var(--accent-soft);
  border-radius: var(--radius-control);
  background: var(--bg-card);
}

.dev-w2-head,
.dev-w2-actions {
  display: flex;
  align-items: flex-start;
  justify-content: space-between;
  gap: var(--s-2);
  flex-wrap: wrap;
}

.dev-w2-head p,
.dev-w2-meta {
  margin: var(--s-1) 0 0;
  color: var(--text-3);
  font-size: var(--fs-caption);
}

.dev-w2-actions {
  justify-content: flex-start;
}

.dev-w2-error {
  margin: var(--s-2) 0 0;
  color: var(--accent-strong);
  font-size: var(--fs-caption);
}

.dev-w2-warn {
  margin: var(--s-2) 0 0;
  color: var(--warning);
  font-size: var(--fs-caption);
}

.dev-w2-title {
  display: inline-flex;
  align-items: center;
  gap: var(--s-1);
}

.dev-w2-badge {
  min-width: 15px;
  height: 15px;
  padding: 0 4px;
  border-radius: var(--radius-pill);
  background: var(--warning-soft);
  color: var(--warning);
  font-size: var(--fs-caption);
  font-weight: 700;
  line-height: 15px;
  text-align: center;
}

.dev-w2-tablewrap {
  margin-top: var(--s-2);
  overflow-x: auto;
}

.dev-w2-table {
  width: 100%;
  border-collapse: collapse;
  font-size: var(--fs-caption);
}

.dev-w2-table th,
.dev-w2-table td {
  padding: 6px 8px;
  border-bottom: 1px solid var(--card-hairline);
  text-align: left;
  vertical-align: top;
}

.dev-w2-table th {
  color: var(--text-3);
  font-weight: 600;
}

.dev-w2-status[data-status="succeeded"] {
  color: var(--success);
}

.dev-w2-status[data-status="unknown"],
.dev-w2-status[data-status="pending_backfill"],
.dev-w2-status[data-status="rejected"] {
  color: var(--accent-strong);
}

.dev-w2-err {
  max-width: 260px;
  overflow-wrap: anywhere;
}

.data-actions {
  display: flex;
  align-items: center;
  gap: 6px;
  flex-wrap: wrap;
}

.data-batchbar {
  margin-bottom: var(--s-3);
}

.data-no {
  font-variant-numeric: tabular-nums;
  color: var(--text-2);
  white-space: nowrap;
}

.data-desc {
  max-width: 260px;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.data-booked {
  color: var(--text-3);
  font-size: var(--fs-caption);
}

.data-booked.is-on {
  color: var(--success);
}

/* 「已入账」是唯一可点的行内动作：给足点击反馈，禁用态表示该行请求在途 */
.data-booked.is-action,
.data-card-flag.is-action {
  padding: 0 var(--s-1);
  background: transparent;
  border: 1px solid var(--card-hairline);
  border-radius: var(--radius-small);
  cursor: pointer;
}

.data-booked.is-action:hover:not(:disabled),
.data-card-flag.is-action:hover:not(:disabled) {
  border-color: var(--accent);
}

.data-booked.is-action:disabled,
.data-card-flag.is-action:disabled {
  opacity: 0.5;
  cursor: progress;
}

/* 必填标记：只做视觉提示，真正的拦截在后端 `missing` */
.col-req {
  margin-left: 2px;
  color: var(--warning);
}

.data-thumb-img {
  width: 28px;
  height: var(--control-h-lg);
  object-fit: cover;
  border-radius: var(--radius-small);
  border: 1px solid var(--card-hairline);
}

.data-cards {
  display: none;
}

.data-card {
  cursor: pointer;
  display: grid;
  gap: var(--s-1);
  width: 100%;
  padding: var(--s-3);
  text-align: left;
  background: var(--bg-card);
  border: 1px solid var(--card-hairline);
  border-radius: var(--radius-control);
  color: var(--text);
}

.data-card-top,
.data-card-main,
.data-card-flags {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: var(--s-2);
}

.data-card-top {
  color: var(--text-3);
  font-size: var(--fs-caption);
}

.data-card-party {
  font-weight: 600;
}

.data-card-amount {
  font-variant-numeric: tabular-nums;
}

.data-card-desc {
  color: var(--text-2);
  font-size: var(--fs-caption);
}

.data-card-flags {
  justify-content: flex-start;
  flex-wrap: wrap;
}

.data-card-flag {
  padding: 0 var(--s-2);
  border-radius: var(--radius-pill);
  background: var(--surface-3);
  color: var(--text-2);
  font-size: var(--fs-caption);
}

.data-card-flag.is-missing {
  color: var(--accent-strong);
  background: var(--accent-soft);
}

.data-card-flag.is-on {
  color: var(--success);
}

.data-card-expand {
  padding: var(--s-2) 0;
}

@media (max-width: 767px) {
  .data-panel .data-table {
    display: none;
  }

  .data-cards {
    display: grid;
    gap: var(--s-2);
    padding: var(--s-2);
  }
}

.data-pager-actions {
  display: flex;
  align-items: center;
  gap: var(--s-2);
}

.data-pager-page {
  color: var(--text-3);
  font-size: var(--fs-caption);
}
</style>

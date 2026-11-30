<script setup lang="ts">
/**
 * 数据页（v0.27）：数据库视图 + 行内展开。
 *
 * 本页是全站唯一的新建 / 导入 / 打印导出入口；台账三段与「待入账」都落在视图 chip 上。
 * 行展开直接嵌 `VoucherEditor`（同一套校验/附件/台账字段），不再另造编辑面。
 */
import { computed, nextTick, onMounted, reactive, ref, watch } from "vue";
import { useRoute, useRouter } from "vue-router";
import FluentIcon from "../components/FluentIcon.vue";
import PasteCopyButton from "../components/PasteCopyButton.vue";
import VoucherEditor from "../components/voucher/VoucherEditor.vue";
import { assetUrl } from "../api/asset";
import {
  api,
  type BizDetail,
  type DocumentStatusView,
  type DocKindList,
  type ImportBatch,
  type Voucher,
  type VoucherDetail,
  type VoucherGroupCount,
  type VoucherQuery,
  type VoucherRowMeta,
  type VoucherStatus,
  type VoucherThumb,
  type VoucherUpdate,
} from "../api/client";
import {
  columnType,
  docKindLabel,
  formatDate,
  formatMoney,
  requiredColumns,
  UNCLASSIFIED_LABEL,
} from "../composables/docKind";
import {
  DOC_STATUS_COLUMN,
  DOC_STATUS_EMPTY,
  docStatusHint,
  docStatusLabel,
  docStatusTone,
} from "../composables/docStatus";
import { toast, toastError } from "../stores/toast";
import { useModalRoute } from "../composables/useModalRoute";

import NewRecordDialog from "../components/dialogs/NewRecordDialog.vue";
import LedgerImportDialog from "../components/ledger/LedgerImportDialog.vue";
import ConfirmDialog from "../components/ConfirmDialog.vue";

type View = "all" | "missing" | "legacy" | "booked" | "draft" | "month" | "batches";

const views: { key: View; label: string }[] = [
  { key: "all", label: "全部状态" },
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
  DOC_STATUS_COLUMN,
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
/** 行级台账字段缓存（批三起一页一次 `biz_fields_batch` 取回；仅内存态） */
const bizMap = reactive<Record<number, BizDetail>>({});
/**
 * 单据核销状态（P1）：`voucherId → DocumentStatusView`，只收**本页问回来的**那些凭证。
 * 凭证没有单据（P1 之前的历史数据）时**没有这个键**，列表按「—」渲染——不要用「未结清」
 * 占位，那会被误读成有欠款。
 *
 * 取数走 `document_status_bulk`（#110）：一次只问当前页那几十张凭证的 id，不再拉全表
 * 500 条自建索引（旧做法在 >500 张凭证时会把后面的凭证静默错标成「无单据」）。
 */
const docStatusMap = ref<Record<number, DocumentStatusView>>({});
/** 每发起一次取状态就自增：晚到的旧响应（上一页/上一个筛选）凭序号丢弃，不串页错标 */
let docStatusSeq = 0;
/** 正在飞的 id：同一页重复触发（排序/筛选连点）时不再发第二条请求 */
const docStatusInFlight = new Set<number>();
/** 已经问过状态的凭证 id：同一页被重复触发（`watch(query)` 与 `goto` 各发一次 load）时不再问 */
const docStatusFetched = new Set<number>();

/** 列名 → 后端排序键（白名单真源在 Rust `SORT_VALUES`；没有键的列不可排序） */
const SORT_COL: Record<string, string> = {
  日期: "date",
  金额: "amount",
  客户: "counterparty",
  对方: "counterparty",
  摘要: "description",
  状态: "status",
};
const sortKey = ref<string>("");
const sortDir = ref<"asc" | "desc">("desc");
/** 排序只下发参数（`date_desc` 为服务端默认）；**绝不对当前页数组排序**（方案 §4.4） */
const sortParam = computed<string>(() =>
  sortKey.value ? `${sortKey.value}_${sortDir.value}` : "date_desc",
);

/**
 * 筛选条件：全部是**后端已有**的查询参数（方案 §5.1），界面只负责下发。
 * 前端零过滤——`total` 与列表都取服务端返回值，不会出现「本页 N 条但总数不对」。
 */
const filters = reactive({
  dateFrom: "",
  dateTo: "",
  /** 金额区间按「元」录入，下发前换算成分（后端单位）；`type="number"` 会被 v-model 转成数字 */
  amountFrom: "" as string | number,
  amountTo: "" as string | number,
  counterparty: "",
  keyword: "",
  /** "" = 全部；never = 未导出；any = 有导出记录 */
  exported: "" as "" | "never" | "any",
  /**
   * 有无附件：全部走服务端条件（方案 §5.1）——
   * "" 全部 / has 有附件（`hasAttachment=true`）/ no_image 无附件（`noImage=true`）。
   * 「有附件」不再靠前端按 `thumbs` 假装筛（那样 total 会与实际行数错位）。
   */
  attachment: "" as "" | "has" | "no_image",
});
const filterOpen = ref(false);
/**
 * 已生效的筛选快照：面板里改的是草稿，点「查询」/回车才落到这里。
 * 这样输入过程中不会每敲一个字就发一次请求。
 */
const appliedFilters = ref({ ...filters });

/** 生效中的条件个数（按钮上的小圆点，提示「筛选是开着的」） */
const activeFilterCount = computed(
  () =>
    [
      appliedFilters.value.dateFrom,
      appliedFilters.value.dateTo,
      String(appliedFilters.value.amountFrom),
      String(appliedFilters.value.amountTo),
      appliedFilters.value.counterparty.trim(),
      appliedFilters.value.keyword.trim(),
      appliedFilters.value.exported,
      appliedFilters.value.attachment,
    ].filter(Boolean).length,
);

/** 分组（后端 `group_by`，五键白名单）："" = 不分组 */
const GROUP_OPTIONS: { key: string; label: string }[] = [
  { key: "", label: "不分组" },
  { key: "doc_kind", label: "单据类型" },
  { key: "category", label: "类别" },
  { key: "counterparty", label: "对方" },
  { key: "status", label: "状态" },
  { key: "date_month", label: "月份" },
];
const groupBy = ref<string>("");
const groups = ref<VoucherGroupCount[]>([]);
const groupKeys = ref<Record<string, string>>({});
const collapsedGroups = ref<string[]>([]);
/** 每页最后一行的组键：第 2 页首行若延续该组，就不再重复组头 */
const pageTailKeys = ref<Record<number, string>>({});

/** 列显隐：**只存内存**（刷新即复原）——不落 localStorage，也不上后端（方案 §1.3） */
const hiddenCols = ref<string[]>([]);
const colPanelOpen = ref(false);

/** 单元格内编辑：双击进入、失焦即存、失败回滚（方案 §4.1 能力①） */
const EDITABLE_COLS = new Set(["日期", "客户", "对方", "摘要", "金额"]);
const editCell = ref<{ id: number; col: string } | null>(null);
const editText = ref("");
const editBusy = ref(false);
let editEl: HTMLInputElement | null = null;

const { open } = useModalRoute();
const router = useRouter();
const newOpen = ref(route.query.new === "1");
// 逐行「已入账」在途标记：同一行只允许一个请求，防连点重复写库
const bookedBusy = ref<Set<number>>(new Set());
const ledgerImportOpen = ref(false);
function ymd(d: Date): string {
  return `${d.getFullYear()}-${String(d.getMonth() + 1).padStart(2, "0")}-${String(d.getDate()).padStart(2, "0")}`;
}

function monthRange(): { from: string; to: string } {
  const now = new Date();
  const first = new Date(now.getFullYear(), now.getMonth(), 1);
  const last = new Date(now.getFullYear(), now.getMonth() + 1, 0);
  return { from: ymd(first), to: ymd(last) };
}

/**
 * 「元」→「分」（后端金额单位）。
 * 金额区间允许负数（数据层已允许负金额，按负数区间找红字/退款凭证是真实需求）：
 * `-100`、`(100)`、`（1,234.56）` 都按负数解析（小括号是会计红字写法，千分位逗号忽略）。
 * 空串 = 该条件不下发（返回 null）；非数字同样返回 null——脏输入不发给后端。
 */
function toCents(value: string | number): number | null {
  let t = String(value ?? "").trim();
  if (!t) return null;
  let sign = 1;
  const red = /^[(（]\s*(.+?)\s*[)）]$/.exec(t);
  if (red) {
    sign = -1;
    t = red[1].trim();
    // 「(-100)」是双重否定、语义含糊，按非法输入处理，不猜用户意图
    if (/^[-－]/.test(t)) return null;
  }
  t = t.replace(/[,，]/g, "").replace(/^[＋+]/, "");
  if (!/^[-－]?\d+(?:\.\d+)?$/.test(t)) return null;
  const yuan = Number(t.replace(/^[－]/, "-"));
  if (!Number.isFinite(yuan)) return null;
  return sign * Math.round(yuan * 100);
}

/** 视图 chip 的既有条件：语义与重构前完全一致（只把「前端剔除」换成服务端条件） */
function viewQuery(base: VoucherQuery): VoucherQuery {
  switch (activeView.value) {
    case "missing":
      return { ...base, noImage: true, attachmentRequired: true };
    case "legacy":
      return { ...base, noImage: true, attachmentRequired: false };
    case "booked":
      // 「待入账」= 未入账 **且** 有附件：两条都由服务端筛（t43 的 hasAttachment），
      // 前端不再拿 thumbs 逐行剔除——那样会让 total 与渲染行数对不上。
      return { ...base, booked: false, hasAttachment: true };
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
}

/**
 * 用户可感知的筛选条件（方案 §5.1 的四类导出筛选 + 金额区间 + 对方 + 关键字）：
 * 一律**下发后端**——日期 `dateFrom/dateTo`、状态 `statuses`、附件 `noImage/attachmentRequired`、
 * 导出 `exported`、金额 `amountFrom/amountTo`（分）、对方 `counterparty`、关键字 `keyword`。
 * 视图 chip 先给基线，用户手填的条件再覆盖——两者都只是参数，前端不碰 rows。
 */
function withFilters(q: VoucherQuery): VoucherQuery {
  const out = { ...q };
  const f = appliedFilters.value;
  if (f.dateFrom) out.dateFrom = f.dateFrom;
  if (f.dateTo) out.dateTo = f.dateTo;
  const from = toCents(f.amountFrom);
  if (from !== null) out.amountFrom = from;
  const to = toCents(f.amountTo);
  if (to !== null) out.amountTo = to;
  const party = f.counterparty.trim();
  if (party) out.counterparty = party;
  const kw = f.keyword.trim();
  if (kw) out.keyword = kw;
  if (f.exported) out.exported = f.exported;
  if (f.attachment === "has") out.hasAttachment = true;
  if (f.attachment === "no_image") out.noImage = true;
  return out;
}

const query = computed<VoucherQuery>(() => {
  // 排序与分组都只下发参数（服务端默认 date_desc / 不分组），前端不做任何排序或分组计算
  const base: VoucherQuery = { page: page.value, pageSize, sort: sortParam.value };
  if (groupBy.value) base.groupBy = groupBy.value;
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
  return withFilters(viewQuery(base));
});

/** 每次 load 自增；晚到的旧响应直接丢弃，避免筛选项快速切换时串列表。 */
let loadSeq = 0;

async function load() {
  if (activeView.value === "batches" && batchId.value === null) {
    items.value = [];
    total.value = 0;
    groups.value = [];
    groupKeys.value = {};
    return;
  }
  const seq = ++loadSeq;
  loading.value = true;
  error.value = "";
  try {
    const res = await api.listVouchers(query.value);
    if (seq !== loadSeq) return;
    items.value = res.items;
    // 换页/换筛选后旧勾选不再对应屏幕上的行：一律清掉，避免「看不见的行被导出」
    if (selectedVouchers.value.size) selectedVouchers.value = new Set();
    thumbs.value = res.thumbs;
    meta.value = res.meta ?? {};
    total.value = res.total;
    groups.value = res.groups ?? [];
    groupKeys.value = res.groupKeys ?? {};
    // 组头续接：每组记下「本页末行的组键」，下一页首行同键就不再画组头
    if (groupBy.value) {
      if (page.value === 1) pageTailKeys.value = {};
      const last = res.items[res.items.length - 1];
      pageTailKeys.value = {
        ...pageTailKeys.value,
        [page.value]: last ? (groupKeys.value[String(last.id)] ?? "") : "",
      };
    } else {
      pageTailKeys.value = {};
    }
    await ensureFocus();
    void loadBizRows(res.items);
    void loadDocStatuses(items.value);
  } catch (e) {
    if (seq !== loadSeq) return;
    error.value = String(e);
    toastError(e);
  } finally {
    if (seq === loadSeq) loading.value = false;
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

/** 批次行内撤销（#71）：只删「未配图、未导出、非本批以外」的草稿，保留项逐条说明原因 */
const undoBatchOpen = ref(false);
const undoingBatch = ref(false);

async function confirmUndoBatch() {
  if (batchId.value === null || undoingBatch.value) return;
  undoingBatch.value = true;
  try {
    const r = await api.undoImportBatch(batchId.value);
    const kept = r.kept ?? [];
    const keptText = kept.length
      ? `；保留 ${kept.length} 条：${kept
          .slice(0, 3)
          .map((k) => `${k.voucherNo}（${k.reason}）`)
          .join("、")}${kept.length > 3 ? " 等" : ""}`
      : "";
    toast.success(`已撤销批次：删除 ${r.removed} 条${keptText}`);
    undoBatchOpen.value = false;
    batchId.value = null;
    batches.value = [];
    await loadBatches();
    await load();
  } catch (e) {
    toastError(e);
  } finally {
    undoingBatch.value = false;
  }
}

/**
 * 渲染行 = 服务端返回的当前页，**不做任何前端剔除**。
 * 「待入账」的 booked=false + hasAttachment=true 已经下发给后端，
 * 前端再按 thumbs/booked 过滤会让「显示条数」与 `total` 二次错位
 * （t44：删掉重构前遗留的 `items.filter(v => !!thumbs[v.id] && !meta[v.id]?.booked)`）。
 */
const rows = computed(() => items.value);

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
  { key: "", label: "全部类型" },
  ...(docKindList.value?.kinds ?? []).map((k) => ({ key: k.code, label: k.display })),
  { key: NONE_KIND, label: UNCLASSIFIED_LABEL },
]);

/**
 * 当前列清单：未按 doc_kind 筛选 → 重构前的 10 列；筛选后 → 服务端 `displayColumns`。
 * 服务端没给（或该 code 没有声明）时回退到既有列，绝不渲染空表头。
 */
const columns = computed<string[]>(() => {
  const code = activeDocKind.value;
  if (code === "" || code === NONE_KIND) return withDocStatus([...LEGACY_COLUMNS]);
  const hit = docKindList.value?.displayColumns?.find((d) => d.code === code);
  const cols = hit?.columns ?? [];
  return withDocStatus(cols.length ? [...cols] : [...LEGACY_COLUMNS]);
});

/**
 * 在「状态」列后面插入「单据状态」（没有「状态」列时追加到末尾；已存在就不重复插）。
 *
 * 这一列**不在** `doc_kind_list.displayColumns` 的声明里：它来自 `documents` 表，
 * 与 doc_kind 无关（同一张凭证可能有应收/应付/库存任一种单据）。所以由前端固定插入，
 * 其余列的顺序、名称仍逐字照服务端声明，不改写。
 */
function withDocStatus(cols: string[]): string[] {
  if (cols.includes(DOC_STATUS_COLUMN)) return cols;
  const at = cols.indexOf("状态");
  return at < 0
    ? [...cols, DOC_STATUS_COLUMN]
    : [...cols.slice(0, at + 1), DOC_STATUS_COLUMN, ...cols.slice(at + 1)];
}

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

function setDocKind(key: string) {
  activeDocKind.value = key;
  page.value = 1;
  expanded.value = null;
}

/**
 * 一页一次批量取行级台账字段（t40 `biz_fields_batch`，上限 500）。
 *
 * 批二的过渡态（按页 N 次 `get_biz_fields`、并发 6）随本批删除：现在整页 ≤ pageSize(50)
 * 只发一条请求；失败按「—」渲染，不拖垮列表。返回 map 的 key 是 id 的字符串形式。
 */
async function loadBizRows(list: Voucher[]) {
  const call = api.bizFieldsBatch;
  if (typeof call !== "function") return;
  const ids = list.filter((r) => !bizMap[r.id]).map((r) => r.id);
  if (!ids.length) return;
  try {
    const map = await call(ids);
    for (const [k, v] of Object.entries(map)) bizMap[Number(k)] = v;
  } catch {
    // 批量读失败只让 biz 列显示「—」，列表照常可用
  }
}

/**
 * 取单据核销状态（P1 / #110）：只问**当前页**的凭证 id，一次 `document_status_bulk` 全取回。
 *
 * 三条约束，都在这里兜住：
 * - 同一页只发一条请求：已问过的 id 记在 `docStatusFetched`、正在飞的记在
 *   `docStatusInFlight`，重复触发（`goto` 与 `watch(query)` 各发一次 load）直接跳过；
 * - 旧响应不串页：每次取数先自增 `docStatusSeq`，回来时序号不是最新的就整包丢弃；
 * - 没挂单据的凭证（存量 368 张，P1 之前的历史数据）保持**没有键**，列表显示「—」；
 *   请求失败同样只让这一列显示「—」，列表照常可用（旧库还没建单据表时不能带崩整页）。
 */
async function loadDocStatuses(list: Voucher[]) {
  const ids = [...new Set(list.map((r) => r.id))].filter(
    (id) => !docStatusFetched.has(id) && !docStatusInFlight.has(id),
  );
  if (!ids.length) return;
  const seq = ++docStatusSeq;
  for (const id of ids) docStatusInFlight.add(id);
  try {
    const res = await api.documentStatusBulk(ids);
    if (seq !== docStatusSeq) return;
    const next: Record<number, DocumentStatusView> = { ...docStatusMap.value };
    for (const [key, status] of Object.entries(res.statuses ?? {})) next[Number(key)] = status;
    docStatusMap.value = next;
    // 问过就算数（含 `missing` 里那些「没挂单据」的凭证），下次同页不再重复问
    for (const id of ids) docStatusFetched.add(id);
  } catch {
    // 批量读失败只让「单据状态」列显示「—」，不弹错、不拖垮列表
  } finally {
    for (const id of ids) docStatusInFlight.delete(id);
  }
}

/**
 * 勾选导出的凭证行（只服务「复制单据模板」，与展开行、批量改状态无关）。
 *
 * 勾选的是**凭证**，`paste_render` 要的是 **document id**：用 `docStatusMap`（来自
 * `document_status_bulk`，每行都问过）把凭证映射成单据 id。没有单据的凭证（状态「—」）
 * 跳过并在按钮下如实提示——不因为一张没挂单据的历史凭证就整批不给导。
 */
const selectedVouchers = ref<Set<number>>(new Set());

function isPicked(id: number): boolean {
  return selectedVouchers.value.has(id);
}

function togglePick(id: number): void {
  const next = new Set(selectedVouchers.value);
  if (next.has(id)) next.delete(id);
  else next.add(id);
  selectedVouchers.value = next;
}

/** 勾选的凭证里，能映射出单据 id 的那些（顺序按勾选先后，稳定可测） */
const pickedDocIds = computed<string[]>(() => {
  const out: string[] = [];
  for (const id of selectedVouchers.value) {
    const documentId = docStatusMap.value[id]?.documentId;
    if (documentId) out.push(documentId);
  }
  return out;
});

/** 勾了但没单据的凭证数（状态「—」） */
const pickedWithoutDoc = computed(() =>
  [...selectedVouchers.value].filter((id) => !docStatusMap.value[id]?.documentId),
);

const pickedCount = computed(() => selectedVouchers.value.size);
const pickedAllWithoutDoc = computed(
  () => pickedCount.value > 0 && pickedDocIds.value.length === 0,
);
const pasteDisabled = computed(() => pickedDocIds.value.length === 0);
const pasteLabel = computed(() =>
  pickedCount.value ? `复制单据模板（已选 ${pickedCount.value}）` : "复制单据模板（已选 0）",
);
const pasteNote = computed(() =>
  pickedWithoutDoc.value.length ? `已跳过 ${pickedWithoutDoc.value.length} 张无单据的凭证` : "",
);
const pasteBlockReason = computed(() => {
  if (!pickedCount.value) return "先勾选要导出的凭证行";
  if (pickedAllWithoutDoc.value) {
    return `勾选的 ${pickedCount.value} 张凭证都没有单据（状态「—」），没有可导出的单据行`;
  }
  return "";
});

/** 某行的单据状态徽标（文案/语气/提示一次给全；没有单据时四项都回退到「—」） */
function docStatusBadge(id: number): {
  code: string;
  label: string;
  tone: string;
  hint: string;
} {
  const row = docStatusMap.value[id];
  if (!row) {
    return { code: "none", label: DOC_STATUS_EMPTY, tone: "none", hint: docStatusHint(null) };
  }
  return {
    code: row.statusCode,
    label: docStatusLabel(row.statusCode),
    tone: docStatusTone(row.statusCode),
    hint: docStatusHint(row.statusCode),
  };
}

/**
 * 单行重算台账字段（改日期后必填闸门要跟着变：`missing` 由后端按 doc_kind 必填项算）。
 * 走批量命令只取这一行，避免为一个格子发 N 次请求。
 */
async function refreshBiz(id: number) {
  const call = api.bizFieldsBatch;
  if (typeof call !== "function") return;
  try {
    const map = await call([id]);
    const d = map[String(id)];
    if (d) bizMap[id] = d;
  } catch {
    // 静默：行内「缺 N」标记保持上一次的值，编辑本身已成功
  }
}

/** 点列头：升序 → 降序 → 取消（取消回到服务端默认 `date_desc`） */
function sortable(col: string): boolean {
  return col in SORT_COL;
}

/** 空 sortKey 时服务端实际按 date_desc；列头必须如实显示，不能所有列都 aria-sort=none。 */
const effectiveSortKey = computed(() => sortKey.value || "date");
const effectiveSortDir = computed<"asc" | "desc">(() => (sortKey.value ? sortDir.value : "desc"));

function sortMark(col: string): string {
  const key = SORT_COL[col];
  if (!key || key !== effectiveSortKey.value) return "";
  return effectiveSortDir.value === "asc" ? "▲" : "▼";
}

function cycleSort(col: string) {
  const key = SORT_COL[col];
  if (!key) return;
  if (sortKey.value !== key) {
    sortKey.value = key;
    sortDir.value = "asc";
  } else if (sortDir.value === "asc") {
    sortDir.value = "desc";
  } else {
    sortKey.value = "";
    sortDir.value = "desc";
  }
  page.value = 1;
  expanded.value = null;
}

/** 列显隐：只改这个内存数组（刷新即复原），不动列声明、不落盘 */
const visibleColumns = computed(() => columns.value.filter((c) => !hiddenCols.value.includes(c)));

function toggleCol(col: string) {
  hiddenCols.value = hiddenCols.value.includes(col)
    ? hiddenCols.value.filter((c) => c !== col)
    : [...hiddenCols.value, col];
}

function colHidden(col: string): boolean {
  return hiddenCols.value.includes(col);
}

/** 切换分组：清掉上一组的折叠与「页尾组键」，回到第 1 页 */
function setGroupBy(key: string) {
  groupBy.value = key;
  collapsedGroups.value = [];
  pageTailKeys.value = {};
  page.value = 1;
  expanded.value = null;
}

const groupCountOf = (key: string): number => groups.value.find((g) => g.key === key)?.count ?? 0;

function groupLabel(key: string): string {
  if (!key) return groupBy.value === "doc_kind" ? UNCLASSIFIED_LABEL : "（空）";
  switch (groupBy.value) {
    case "doc_kind":
      return docKindLabel(key, docKindList.value?.kinds ?? []);
    case "status":
      return statusLabel[key as VoucherStatus] ?? key;
    case "date_month":
      return `${key.slice(0, 4)} 年 ${key.slice(5, 7)} 月`;
    default:
      return key;
  }
}

function toggleGroup(key: string) {
  collapsedGroups.value = collapsedGroups.value.includes(key)
    ? collapsedGroups.value.filter((k) => k !== key)
    : [...collapsedGroups.value, key];
}

type DisplayItem =
  | { type: "head"; key: string; label: string; count: number; collapsed: boolean }
  | { type: "folded"; key: string; label: string }
  | { type: "row"; row: Voucher };

/**
 * 渲染序列：分组态下按**服务器下发的行序 + 组键**插组头（组内条数取服务端 `groups`）。
 *
 * 折叠只改这个数组（显示层）——`items`/`rows` 与导出集合都不受影响（方案 §4.1 能力②）。
 * 跨页延续的组在本页不重复组头（`pageTailKeys` 记住上一页末行的组键）。
 */
const displayRows = computed<DisplayItem[]>(() => {
  if (!groupBy.value) return rows.value.map((row) => ({ type: "row", row }));
  const out: DisplayItem[] = [];
  let prev: string | null = page.value > 1 ? (pageTailKeys.value[page.value - 1] ?? null) : null;
  const folded = new Set<string>();
  for (const row of rows.value) {
    const key = groupKeys.value[String(row.id)] ?? "";
    const isCollapsed = collapsedGroups.value.includes(key);
    const headShown = key !== prev;
    if (headShown) {
      prev = key;
      out.push({
        type: "head",
        key,
        label: groupLabel(key),
        count: groupCountOf(key),
        collapsed: isCollapsed,
      });
    }
    if (isCollapsed) {
      // 组头已画过就不必再提示；跨页延续（本页没有组头）时补一个可点开的占位行
      if (!headShown && !folded.has(key)) {
        folded.add(key);
        out.push({ type: "folded", key, label: groupLabel(key) });
      }
      continue;
    }
    out.push({ type: "row", row });
  }
  return out;
});

function isEditable(col: string): boolean {
  return EDITABLE_COLS.has(col);
}

function editing(id: number, col: string): boolean {
  return editCell.value?.id === id && editCell.value.col === col;
}

function editValueOf(r: Voucher, col: string): string {
  if (col === "金额") {
    return r.amountCents === null || r.amountCents === undefined
      ? ""
      : (r.amountCents / 100).toFixed(2);
  }
  if (col === "日期") return r.voucherDate || "";
  if (col === "摘要") return r.description || "";
  return r.counterparty || "";
}

function beginEdit(r: Voucher, col: string) {
  if (!isEditable(col) || editBusy.value) return;
  editCell.value = { id: r.id, col };
  editText.value = editValueOf(r, col);
  void nextTick(() => editEl?.focus());
}

/** 函数式 ref：只为了进入编辑态后把光标放到输入框（v-for 里不能用字符串 ref 取单元素） */
function setEditEl(el: unknown) {
  editEl = (el as HTMLInputElement | null) ?? null;
}

function cancelEdit() {
  editCell.value = null;
  editText.value = "";
}

/**
 * 失焦/回车即存：只发改动的那一个字段（`update_voucher` 的 `VoucherUpdate`，None=不改）。
 * 非法值（金额非数字/负数、日期为空）就地回滚并提示；保存失败同样回滚，提示用后端原文案。
 * 改日期后重算必填闸门（`missing` 由后端按 doc_kind 必填项算），刷新行内「缺 N」标记。
 */
async function commitEdit(r: Voucher) {
  const cur = editCell.value;
  if (!cur || editBusy.value) return;
  const col = cur.col;
  const before = editValueOf(r, col);
  const next = editText.value;
  if (next === before) {
    cancelEdit();
    return;
  }
  let update: VoucherUpdate;
  if (col === "金额") {
    const t = next.trim();
    // 挂账 #86（批四-B）：金额**允许负数**（红字冲销是真实业务，后端 `amount_cents`
    // 本就是 i64，也接受负数）。只拦两种进不去的输入：空 → 不知用户想改成什么；
    // 非数字 → 写库只会拿到 400。别再按「>= 0」拦，那会把冲销单挡在门外。
    const yuan = Number(t);
    if (t === "") {
      cancelEdit();
      toast.warning("金额不能为空，已恢复原值");
      return;
    }
    if (!Number.isFinite(yuan)) {
      cancelEdit();
      toast.warning("金额必须是数字，已恢复原值");
      return;
    }
    update = { amountCents: Math.round(yuan * 100) };
  } else if (col === "日期") {
    if (!next) {
      cancelEdit();
      toast.warning("日期不能为空，已恢复原值");
      return;
    }
    update = { voucherDate: next };
  } else if (col === "摘要") {
    update = { description: next.trim() };
  } else {
    update = { counterparty: next.trim() };
  }
  editBusy.value = true;
  try {
    const saved = await api.updateVoucher(r.id, update);
    const i = items.value.findIndex((x) => x.id === r.id);
    if (i >= 0) items.value[i] = saved;
    if (details[r.id]) details[r.id] = { ...details[r.id], voucher: saved };
    cancelEdit();
    if (col === "日期") await refreshBiz(r.id);
    toast.success(`已保存${col}`);
  } catch (e) {
    cancelEdit();
    toastError(e);
  } finally {
    editBusy.value = false;
  }
}

function missingCount(id: number): number {
  return bizMap[id]?.missing?.length ?? 0;
}

function missingTitle(id: number): string {
  const missing = bizMap[id]?.missing ?? [];
  return missing.length ? `还缺：${missing.join("、")}` : "";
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
    "data-no": col === "编号",
    "data-date": col === "日期",
    "data-party": col === "客户" || col === "对方",
    "data-desc": col === "摘要",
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
  // 核销/改单据会让这一行的「单据状态」变（新建单据、撤销核销都在核销台里），
  // 清掉它的缓存让下一次 load 重新问；别的行不受影响，不整页重取。
  docStatusFetched.delete(v.id);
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

/** 查询：把草稿快照落成生效条件（`watch(query)` 负责发请求），回到第 1 页 */
function runFilter() {
  appliedFilters.value = { ...filters };
  page.value = 1;
  expanded.value = null;
  filterOpen.value = false;
}

/**
 * 深链种子：核算页（P2）点「在数据页查看相关凭证」会带 `?counterparty=<对象名>` 或
 * `?keyword=<项目名>` 过来，这里一次性落成**生效中的筛选**再发首屏请求。
 *
 * 为什么只读一次而不是 watch 它：这两个参数是「跳转时点」的意图，不是页面状态；
 * 用户随后在筛选面板里改条件/点重置时不能又被 URL 拽回去。参数本身保留在地址栏，
 * 刷新或再次从核算页跳进来时仍然生效（仍是后端过滤，前端零过滤）。
 */
function seedFiltersFromQuery(): void {
  const q = route.query;
  let seeded = false;
  const party = typeof q.counterparty === "string" ? q.counterparty.trim() : "";
  if (party) {
    filters.counterparty = party;
    seeded = true;
  }
  const kw = typeof q.keyword === "string" ? q.keyword.trim() : "";
  if (kw) {
    filters.keyword = kw;
    seeded = true;
  }
  const from = typeof q.dateFrom === "string" ? q.dateFrom.trim() : "";
  if (from) {
    filters.dateFrom = from;
    seeded = true;
  }
  const to = typeof q.dateTo === "string" ? q.dateTo.trim() : "";
  if (to) {
    filters.dateTo = to;
    seeded = true;
  }
  if (seeded) {
    appliedFilters.value = { ...filters };
    // 展开筛选面板：滤条件是后端生效的，但用户得看得见「现在为什么只剩这几条」，
    // 否则从核算页下钻过来会像「数据丢了」；面板里的输入框与生效条件同值。
    filterOpen.value = true;
  }
}

function resetFilters() {
  filters.dateFrom = "";
  filters.dateTo = "";
  filters.amountFrom = "";
  filters.amountTo = "";
  filters.counterparty = "";
  filters.keyword = "";
  filters.exported = "";
  filters.attachment = "";
  appliedFilters.value = { ...filters };
  page.value = 1;
  expanded.value = null;
}

/** 服务端下发的组数（不是条数）：只用来在分组栏显示「共 N 组」 */
const groupTotalCount = computed(() => groups.value.length);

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
  seedFiltersFromQuery();
  void load();
  // 深链 ?view=batches 时直接进批次视图：批次下拉也要拉一次（原先只在 setView 里拉）
  if (activeView.value === "batches") void loadBatches();
  // 七类单据声明（列清单/展示名的唯一真源）：失败静默，列表照常用既有列
  void loadDocKindList();
});
watch(query, load);
</script>

<template>
  <div class="page page--wide">
    <h1 class="sr-only">数据</h1>
    <div class="data-toolbar">
      <div class="data-chip-group">
        <span class="data-chip-label">类型</span>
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
      </div>

      <div class="data-chip-group">
        <span class="data-chip-label">视图</span>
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
        <PasteCopyButton
          table="documents"
          :label="pasteLabel"
          :ids="pickedDocIds"
          :disabled="pasteDisabled"
          :block-reason="pasteBlockReason"
          :note="pasteNote"
          hint="生成台账「3 单据」的粘贴模板：只导勾选的凭证（单次上限 2000 行），无表头、制表符分隔"
        />
        <button
          class="btn btn-icon"
          type="button"
          aria-label="筛选"
          title="筛选"
          data-filter-toggle
          :aria-expanded="filterOpen"
          @click="filterOpen = !filterOpen"
        >
          <FluentIcon name="compare" :size="16" />
          <span v-if="activeFilterCount" class="data-badge" data-filter-count>{{
            activeFilterCount
          }}</span>
        </button>
        <button
          class="btn btn-icon"
          type="button"
          aria-label="列设置"
          title="列设置"
          data-col-toggle
          :aria-expanded="colPanelOpen"
          @click="colPanelOpen = !colPanelOpen"
        >
          <FluentIcon name="list" :size="16" />
        </button>
      </div>
    </div>

    <!--
      筛选增强（方案 §4.1 能力⑤ / §5.1）：把后端**已有**的查询条件提到界面。
      所有条件都只是查询参数，条数与列表一律取服务端返回值——面板里不做任何前端口径换算。
    -->
    <form v-if="filterOpen" class="data-filters" data-filters @submit.prevent="runFilter">
      <label class="data-field">
        <span>日期从</span>
        <input v-model="filters.dateFrom" class="input" type="date" data-filter="dateFrom" />
      </label>
      <label class="data-field">
        <span>到</span>
        <input v-model="filters.dateTo" class="input" type="date" data-filter="dateTo" />
      </label>
      <label class="data-field">
        <span>金额从（元）</span>
        <input
          v-model="filters.amountFrom"
          class="input"
          type="text"
          inputmode="decimal"
          placeholder="-100 或 (100)"
          title="可填负数：-100 或会计红字写法 (100)"
          data-filter="amountFrom"
        />
      </label>
      <label class="data-field">
        <span>到</span>
        <input
          v-model="filters.amountTo"
          class="input"
          type="text"
          inputmode="decimal"
          placeholder="-100 或 (100)"
          title="可填负数：-100 或会计红字写法 (100)"
          data-filter="amountTo"
        />
      </label>
      <label class="data-field">
        <span>对方</span>
        <input
          v-model="filters.counterparty"
          class="input"
          type="text"
          data-filter="counterparty"
        />
      </label>
      <label class="data-field">
        <span>摘要关键字</span>
        <input v-model="filters.keyword" class="input" type="search" data-filter="keyword" />
      </label>
      <label class="data-field">
        <span>导出状态</span>
        <select v-model="filters.exported" class="input" data-filter="exported">
          <option value="">全部</option>
          <option value="never">未导出</option>
          <option value="any">已导出</option>
        </select>
      </label>
      <label class="data-field">
        <span>附件</span>
        <select
          v-model="filters.attachment"
          class="input"
          data-filter="attachment"
          title="「附件」指凭证上挂的文件，图片与 PDF 都算"
        >
          <option value="">全部</option>
          <option value="has">有附件</option>
          <option value="no_image">无附件</option>
        </select>
      </label>
      <div class="data-filter-actions">
        <button class="btn btn-sm btn-primary" type="submit" data-filter-apply>查询</button>
        <button class="btn btn-sm" type="button" data-filter-reset @click="resetFilters">
          重置
        </button>
      </div>
    </form>

    <!-- 列显隐（方案 §4.1 能力⑥）：只存内存，刷新复原——不落 localStorage、也不上后端 -->
    <div v-if="colPanelOpen" class="data-colpanel" data-col-panel>
      <label v-for="col in columns" :key="col" class="data-colopt">
        <input type="checkbox" :checked="!colHidden(col)" @change="toggleCol(col)" />
        <span>{{ col }}</span>
      </label>
    </div>

    <div class="data-groupbar">
      <label class="data-field">
        <span>分组</span>
        <select v-model="groupBy" class="input" data-group-by @change="setGroupBy(groupBy)">
          <option v-for="g in GROUP_OPTIONS" :key="g.key" :value="g.key">{{ g.label }}</option>
        </select>
      </label>
      <span v-if="groupBy" class="data-group-total" data-group-total>
        共 {{ total }} 条 · {{ groupTotalCount }} 组
      </span>
    </div>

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
      <button
        class="btn btn-danger"
        type="button"
        :disabled="batchId === null || undoingBatch"
        title="只删除本批导入且未配图、未导出的草稿；其余逐条说明保留原因"
        @click="undoBatchOpen = true"
      >
        撤销本批次
      </button>
    </div>

    <div class="data-panel">
      <div class="data-table-scroll">
        <table class="data-table">
          <thead>
            <tr>
              <th class="data-check" scope="col"><span class="sr-only">选择</span></th>
              <th
                v-for="col in visibleColumns"
                :key="col"
                :class="cellClass(col)"
                :data-col="col"
                scope="col"
                :aria-sort="
                  sortMark(col) === '▲'
                    ? 'ascending'
                    : sortMark(col) === '▼'
                      ? 'descending'
                      : 'none'
                "
              >
                <button
                  v-if="sortable(col)"
                  class="data-sort"
                  type="button"
                  :data-sort="col"
                  :title="`按${col}排序`"
                  @click.stop="cycleSort(col)"
                >
                  {{ col }}<span class="data-sort-mark" data-sort-mark>{{ sortMark(col) }}</span>
                </button>
                <template v-else>{{ col }}</template>
                <span v-if="requiredCols.has(col)" class="col-req" title="该类必填">*</span>
              </th>
            </tr>
          </thead>
          <tbody>
            <!--
            渲染序列 = 组头 + 行（分组态）。组头/组内条数全部取服务端 `groups`；
            折叠只改 `displayRows`（显示层），`rows` 与导出集合不受影响。
          -->
            <template
              v-for="item in displayRows"
              :key="item.type === 'row' ? item.row.id : `${item.type}-${item.key}`"
            >
              <tr v-if="item.type === 'head'" class="data-group" :data-group="item.key">
                <td :colspan="visibleColumns.length + 1">
                  <button
                    class="data-group-btn"
                    type="button"
                    :aria-expanded="!item.collapsed"
                    @click.stop="toggleGroup(item.key)"
                  >
                    <span class="data-group-caret">{{ item.collapsed ? "▸" : "▾" }}</span>
                    <span class="data-group-label">{{ item.label }}</span>
                    <span class="data-group-count" data-group-count>{{ item.count }} 条</span>
                  </button>
                </td>
              </tr>
              <tr
                v-else-if="item.type === 'folded'"
                class="data-group is-folded"
                :data-group-folded="item.key"
              >
                <td :colspan="visibleColumns.length + 1">
                  <button class="data-group-btn" type="button" @click.stop="toggleGroup(item.key)">
                    <span class="data-group-caret">▸</span>
                    <span class="data-group-label">{{ item.label }}</span>
                    <span class="data-group-count">已折叠，点击展开</span>
                  </button>
                </td>
              </tr>
              <template v-else>
                <tr
                  class="data-row"
                  :class="{ 'is-open': expanded === item.row.id }"
                  tabindex="0"
                  :aria-expanded="expanded === item.row.id"
                  @click="toggle(item.row.id)"
                  @keydown.enter="toggle(item.row.id)"
                >
                  <td class="data-check" @click.stop>
                    <input
                      type="checkbox"
                      :aria-label="`选择 ${item.row.voucherNo}`"
                      :checked="isPicked(item.row.id)"
                      :data-pick="item.row.id"
                      @change="togglePick(item.row.id)"
                    />
                  </td>
                  <td
                    v-for="col in visibleColumns"
                    :key="col"
                    :class="cellClass(col)"
                    :data-col="col"
                    :data-editable="isEditable(col) ? '1' : null"
                    @dblclick.stop="beginEdit(item.row, col)"
                  >
                    <!-- 单元格内编辑：双击进入，回车/失焦即存，Esc 放弃 -->
                    <input
                      v-if="editing(item.row.id, col)"
                      :ref="setEditEl"
                      v-model="editText"
                      class="input data-edit"
                      :type="col === '日期' ? 'date' : 'text'"
                      :inputmode="col === '金额' ? 'decimal' : undefined"
                      :aria-label="`编辑${col}`"
                      :disabled="editBusy"
                      @click.stop
                      @keydown.enter.stop.prevent="commitEdit(item.row)"
                      @keydown.esc.stop.prevent="cancelEdit()"
                      @blur="commitEdit(item.row)"
                    />
                    <!-- 单据状态（P1）：四态徽标。凭证没有单据（P1 之前的历史数据）显示「—」，
                       不报错也不占位成「未结清」 -->
                    <template v-else-if="col === DOC_STATUS_COLUMN">
                      <span
                        class="doc-status"
                        :class="`doc-status-${docStatusBadge(item.row.id).tone}`"
                        :data-doc-status="docStatusBadge(item.row.id).code"
                        :title="docStatusBadge(item.row.id).hint"
                      >
                        {{ docStatusBadge(item.row.id).label }}
                      </span>
                    </template>
                    <!-- 图片（凭证）：缩略图 / 缺 / 历史豁免 -->
                    <template v-else-if="columnType(col) === 'image'">
                      <img
                        v-if="thumbUrl(item.row.id)"
                        :src="thumbUrl(item.row.id)"
                        class="data-thumb-img"
                        alt=""
                        loading="lazy"
                      />
                      <span
                        v-else-if="metaOf(item.row.id).attachmentRequired"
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
                        :class="{ 'is-on': metaOf(item.row.id).booked }"
                        :disabled="bookedBusy.has(item.row.id)"
                        :aria-label="
                          metaOf(item.row.id).booked ? '已入账，点击取消' : '未入账，点击标记已入账'
                        "
                        :title="metaOf(item.row.id).booked ? '点击取消已入账' : '点击标记已入账'"
                        @click.stop="toggleBooked(item.row)"
                        @keydown.enter.stop
                        @keydown.space.stop
                      >
                        {{ metaOf(item.row.id).booked ? "已入" : "未入" }}
                      </button>
                    </template>
                    <!-- 枚举（状态/方向/票据类型）：徽标 -->
                    <template v-else-if="columnType(col) === 'enum'">
                      <span
                        v-if="col === '状态'"
                        class="data-status"
                        :data-status="item.row.status"
                        >{{ cellEnum(item.row, col) }}</span
                      >
                      <span
                        v-else
                        class="tag tag-muted"
                        :data-kind-value="cellEnum(item.row, col)"
                        >{{ cellEnum(item.row, col) }}</span
                      >
                    </template>
                    <!-- 金额：右对齐千分位 -->
                    <template v-else-if="columnType(col) === 'money'">
                      {{ amountText(cellMoney(item.row, col)) }}
                    </template>
                    <!-- 日期：本地化（编辑走原生 date 控件，只回写 ISO） -->
                    <template v-else-if="columnType(col) === 'date'">
                      {{ formatDate(item.row.voucherDate) }}
                    </template>
                    <!-- 文本（未知列名也落这里，不崩） -->
                    <template v-else>
                      {{ cellText(item.row, col)
                      }}<span
                        v-if="col === '编号' && missingCount(item.row.id)"
                        class="data-missing"
                        data-missing-badge
                        :title="missingTitle(item.row.id)"
                        >缺{{ missingCount(item.row.id) }}</span
                      >
                    </template>
                  </td>
                </tr>
                <tr v-if="expanded === item.row.id" class="data-expand">
                  <td :colspan="visibleColumns.length + 1">
                    <div v-if="details[item.row.id]" class="data-expand-inner">
                      <VoucherEditor
                        :voucher="details[item.row.id].voucher"
                        :detail="details[item.row.id]"
                        @saved="onSaved"
                        @detail="onDetail"
                      />
                    </div>
                    <p v-else class="wb-empty">
                      {{ detailBusy ? "正在读取…" : "展开失败，请重试。" }}
                    </p>
                  </td>
                </tr>
              </template>
            </template>
            <tr v-if="!rows.length && !loading">
              <td :colspan="visibleColumns.length + 1">
                <p class="wb-empty">
                  {{
                    error || (activeView === "legacy" ? "没有历史未补凭证。" : "当前视图没有条目。")
                  }}
                </p>
              </td>
            </tr>
          </tbody>
        </table>
      </div>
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
    <ConfirmDialog
      :visible="undoBatchOpen"
      title="撤销本批次？"
      :body="'将删除该批次导入、且尚未配图、未导出、未被其他批次接管的草稿；已配图或已入账的条目会保留并逐条说明原因。此操作不可恢复。'"
      confirm-text="撤销批次"
      :danger="true"
      @confirm="confirmUndoBatch"
      @cancel="undoBatchOpen = false"
    />
  </div>
</template>

<style scoped>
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

.data-chip-group {
  display: flex;
  align-items: center;
  gap: var(--s-2);
}

.data-chip-label {
  color: var(--text-3);
  font-size: var(--fs-caption);
  white-space: nowrap;
}

.data-table-scroll {
  overflow-x: auto;
}

.data-table td[data-col="日期"],
.data-table td[data-col="编号"],
.data-table td[data-col="金额"],
.data-table td[data-col="凭证"],
.data-table td[data-col="状态"],
.data-table td[data-col="入账"] {
  white-space: nowrap;
}

.data-table td[data-party] {
  max-width: 180px;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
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

@media (max-width: 1000px) {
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

/* ---- 批三：筛选面板 / 列显隐 / 分组 / 单元格编辑 ---- */
.data-badge {
  margin-left: 2px;
  padding: 0 4px;
  border-radius: var(--radius-pill);
  background: var(--accent);
  color: var(--bg-card);
  font-size: var(--fs-caption);
  line-height: 1.4;
}

.data-filters,
.data-colpanel,
.data-groupbar {
  display: flex;
  flex-wrap: wrap;
  align-items: flex-end;
  gap: var(--s-2);
  margin-bottom: var(--s-3);
  padding: var(--s-2) var(--s-3);
  background: var(--bg-card);
  border: 1px solid var(--card-hairline);
  border-radius: var(--radius-control);
}

.data-filter-actions {
  display: flex;
  gap: var(--s-1);
}

.data-colpanel {
  align-items: center;
}

.data-colopt {
  display: inline-flex;
  align-items: center;
  gap: 4px;
  color: var(--text-2);
  font-size: var(--fs-caption);
}

.data-group-total {
  color: var(--text-3);
  font-size: var(--fs-caption);
}

/* 组头：整行一条可点开的横带（折叠只影响显示，不影响数据） */
.data-group td {
  padding: var(--s-1) var(--s-2);
  background: var(--surface-3);
  border-top: 1px solid var(--stroke);
}

.data-group-btn {
  display: inline-flex;
  align-items: center;
  gap: var(--s-1);
  padding: 0;
  background: transparent;
  border: 0;
  color: var(--text-2);
  font-size: var(--fs-caption);
  cursor: pointer;
}

.data-group-caret {
  color: var(--text-3);
}

.data-group-label {
  font-weight: 600;
}

.data-group-count {
  color: var(--text-3);
}

.data-group.is-folded td {
  background: transparent;
}

/* 列头排序：点一下升序 → 降序 → 取消（参数下发后端，前端不排序） */
.data-sort {
  display: inline-flex;
  align-items: center;
  gap: 2px;
  min-height: var(--control-h-md);
  padding: 0;
  background: transparent;
  border: 0;
  color: inherit;
  font: inherit;
  cursor: pointer;
}

.data-sort-mark {
  color: var(--accent-strong);
  font-size: var(--fs-caption);
}

/* 单元格编辑：双击进入，输入框铺满单元格 */
.data-edit {
  width: 100%;
  min-width: 80px;
  padding: 0 var(--s-1);
  font: inherit;
}

.data-missing {
  margin-left: 4px;
  padding: 0 4px;
  border-radius: var(--radius-pill);
  background: var(--accent-soft);
  color: var(--accent-strong);
  font-size: var(--fs-caption);
}

/* 单据状态（P1）：四态只换文字色，不加底色——列表里已经有「状态」徽标，别抢视线 */
.doc-status {
  font-size: var(--fs-caption);
  white-space: nowrap;
}
.doc-status-ok {
  color: var(--success);
}
.doc-status-danger {
  color: var(--danger);
}
.doc-status-warn {
  color: var(--warning);
}
.doc-status-info {
  color: var(--text);
}
.doc-status-none {
  color: var(--text-3);
}
</style>

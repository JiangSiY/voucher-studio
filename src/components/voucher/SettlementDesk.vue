<script setup lang="ts">
/**
 * 核销台（P1）：把「本次收/付款」核销到单据（应收 / 应付）上。
 *
 * 界面只做**录入与展示**，三条业务口径全在后端服务层，前端不重算：
 * 1. 一张单据的未结金额与状态（未结清 / 待抹零 / 多收待处理 / 已结清）由
 *    `voucher-core::services::documents::classify` 现算，前端只读 `statusCode`；
 * 2. 单据侧上限（核销后不得超过单据未结余额）在 `settlements::settle`；
 * 3. 收付款侧上限（同一笔款的核销合计不得超过其金额）在 `payments`。
 * 这里提前把「已分配 / 可核销余额」算出来只为在提交前把超额标红，提交仍以服务端为准。
 *
 * 数据来源：`document_list` 一次取候选（该命令没有按凭证过滤的入参），
 * 再按 `document.voucherId` 找到本凭证自己的单据 → `document_get` 拿核销明细
 * （撤销核销需要核销行 id）。存量凭证没有单据时一律显示「—」，不报错。
 *
 * 一笔款的约束：唯一索引 `idx_payments_voucher` 规定**一张凭证最多挂一笔收付款**
 * （`crates/voucher-core/src/services/payments.rs` 的 `readable_voucher_conflict`），
 * 所以本凭证已有收付款时不再新建，而是在那笔款上继续 `settlement_create`。
 */
import { computed, onMounted, ref, watch } from "vue";

import { api } from "../../api/client";
import type {
  AllocationInput,
  DocumentDetail,
  DocumentRecord,
  DocumentView,
  PaymentInput,
  PaymentView,
  Settlement,
  Voucher,
} from "../../api/client";
import { docStatusAmount, docStatusLabel, docStatusTone } from "../../composables/docStatus";
import { formatDate } from "../../composables/docKind";
import { fmtAmount } from "../../composables/format";
import { centsToYuanInput, parseYuanToCents } from "../../composables/money";
import { useBizTypes } from "../../composables/bizTypes";

/**
 * 业务类型下拉（8 值）**从后端取**（`biz_type_list`，真源是 `crates/voucher-core/src/db/schema.rs`
 * 的 `BIZ_TYPES`）。前端不再手抄副本：手抄会导致「界面能选、后端 CHECK 拒绝」的死角。
 * 取不到时选择框禁用并提示，不静默改用一份本地表（见 `src/composables/bizTypes.ts`）。
 */

const props = defineProps<{
  voucher: Voucher;
  /** 紧凑模式（列表里展开时右栏较窄） */
  dense?: boolean;
}>();

const emit = defineEmits<{ changed: [] }>();

/**
 * 业务类型 / 库存子类型白名单（后端 `biz_type_list` 下发；21 值 + 5 子类型 + 角色字典）。
 *
 * 顺序就是后端 `schema.rs` 里 `BIZ_TYPES` 的顺序（已按角色分组排好）；`bizTypeRoles` /
 * `roleLabels` 到位时按七组 `<optgroup>` 渲染，组序用下面的角色常量、组内顺序仍用
 * 后端数组顺序（JSON 对象键序不可信）。缺角色字典就平铺——不手抄一份分组。
 * 失败时 `bizTypesFailed` 让选择框禁用并提示，绝不退回一份手抄表。
 */
const {
  bizTypes: BIZ_TYPES,
  stockSubTypes: STOCK_SUB_TYPES,
  bizTypeRoles: BIZ_TYPE_ROLES,
  roleLabels: ROLE_LABELS,
  failed: bizTypesFailed,
  ensureLoaded: ensureBizTypes,
} = useBizTypes();

/**
 * 七个角色组的**展示顺序**（常量，不是业务类型清单——成员仍来自后端）。
 * 键与 `crates/voucher-core/src/db/schema.rs` 的 `BIZ_TYPE_ROLES` 值同源。
 */
const ROLE_ORDER = [
  "revenue",
  "cost",
  "investment",
  "expense",
  "electricity",
  "transfer",
  "unclassified",
] as const;

interface BizTypeGroup {
  role: string;
  label: string;
  items: string[];
}

/**
 * 按角色分组；任何一种业务类型没有角色、或角色没有组名，就整体退回平铺
 * （宁可平铺，也不许悄悄漏掉一个能选的值）。
 */
const bizTypeGroups = computed<BizTypeGroup[] | null>(() => {
  const roles = BIZ_TYPE_ROLES.value;
  const labels = ROLE_LABELS.value;
  if (!Object.keys(roles).length || !Object.keys(labels).length) return null;

  const groups: BizTypeGroup[] = [];
  for (const role of ROLE_ORDER) {
    const label = labels[role];
    if (label) groups.push({ role, label, items: [] });
  }
  const byRole = new Map(groups.map((g) => [g.role, g]));
  for (const t of BIZ_TYPES.value) {
    const group = byRole.get(roles[t]);
    if (!group) return null; // 未知角色 / 该业务类型没角色：整表平铺
    group.items.push(t);
  }
  const filled = groups.filter((g) => g.items.length > 0);
  return filled.length ? filled : null;
});

const loading = ref(false);
const busy = ref(false);
const error = ref("");
const notice = ref("");
/** 本凭证的单据（`document_list` 的 `voucherId` 过滤，最多一张；不再整表取回后本地 find） */
const ownDocs = ref<DocumentView[]>([]);
/** 候选池：未结清单据（含本凭证那张），按 `onlyOpen` 取回，不传 limit */
const docs = ref<DocumentView[]>([]);
/** 本凭证已挂的收付款（`payment_list` 的 `voucherId` 过滤，唯一索引保证最多一笔） */
const payments = ref<PaymentView[]>([]);
/** 本凭证对应单据的详情（含核销明细，撤销核销要行 id） */
const ownDetail = ref<DocumentDetail | null>(null);
const direction = ref<"receivable" | "payable" | "stock">(
  props.voucher.tags?.includes("支出") ? "payable" : "receivable",
);
const amountText = ref(centsToYuanInput(props.voucher.amountCents ?? 0));
/** 业务类型：**不预填**。预填一个旧词表里的默认值，会让人不看就提交，改词表时还会撞 CHECK。 */
const bizType = ref("");
/** 库存子类型（仅 `direction='stock'` 时出现） */
const subType = ref("");
/** 候选单据的本次核销金额（元，输入框原文，按 docId 存） */
const allocs = ref<Record<string, string>>({});
const revoking = ref("");

/** 调整额区：默认折叠，展开后才显示两个输入（改的是单据上的 adj，不是本次核销） */
const adjOpen = ref(false);
const adjText = ref("");
const adjReasonText = ref("");
const adjBusy = ref(false);

const isPayable = computed(() => direction.value === "payable");
/** 库存单：只建单、不收付款、不核销（库存没有「结清」概念） */
const isStock = computed(() => direction.value === "stock");

/** 业务类型没选时不许提交（空值会被后端白名单拒绝，前端先说清楚） */
const bizTypeError = computed(() => (bizType.value ? "" : "请选择业务类型"));
/** 库存单必须选子类型，非 stock 方向不要求 */
const subTypeError = computed(() => (isStock.value && !subType.value ? "请选择库存子类型" : ""));

/**
 * 本凭证已挂的收付款。一张凭证最多挂一笔（唯一索引），二次核销只能在它上面追加核销，
 * 不能再 `payment_create`。
 */
const ownPayment = computed<PaymentView | null>(() => payments.value[0] ?? null);

const parsedAmount = computed(() => {
  const r = parseYuanToCents(amountText.value);
  return r.ok ? (r.cents ?? 0) : 0;
});

/** 可分配预算：没挂款时＝本次金额；已挂款时＝那笔款的可用余额 */
const budgetCents = computed(() =>
  ownPayment.value ? ownPayment.value.availableCents : parsedAmount.value,
);

/** 金额校验：只认正数（空、负数、超过两位小数都由 parseYuanToCents 拦） */
const amountError = computed(() => {
  if (ownPayment.value) return "";
  const r = parseYuanToCents(amountText.value);
  if (!r.ok) return r.reason;
  if (!r.cents || r.cents <= 0) return "本次金额需大于 0";
  return "";
});

const ownDoc = computed<DocumentView | null>(() => ownDocs.value[0] ?? null);

/** 候选：同方向、还没结清（待抹零也要列，抹零结清得有它） */
const candidates = computed(() =>
  docs.value
    .filter(
      (d) =>
        d.document.direction === direction.value &&
        (d.statusCode === "open" || d.statusCode === "rounding"),
    )
    .sort((a, b) => a.document.docDate.localeCompare(b.document.docDate)),
);

/** 自动匹配的顺序：本凭证的单据优先，其余按单据日期先后 */
const matchOrder = computed(() => {
  const own = ownDoc.value;
  const rest = candidates.value.filter((d) => d.document.id !== own?.document?.id);
  return own && (own.statusCode === "open" || own.statusCode === "rounding")
    ? [own, ...rest]
    : rest;
});

const allocations = computed<AllocationInput[]>(() => {
  const out: AllocationInput[] = [];
  for (const [documentId, text] of Object.entries(allocs.value)) {
    const r = parseYuanToCents(text);
    const cents = r.ok ? (r.cents ?? 0) : 0;
    if (cents > 0) out.push({ documentId, amountCents: cents, note: "核销台分配" });
  }
  return out;
});

const allocatedCents = computed(() => allocations.value.reduce((sum, a) => sum + a.amountCents, 0));

/** 可核销余额＝预算 − 已分配；负数即超额（红字 + 提示） */
const availableCents = computed(() => budgetCents.value - allocatedCents.value);
const overAllocated = computed(() => allocatedCents.value > budgetCents.value);

const ownSettlements = computed<Settlement[]>(() => ownDetail.value?.settlements ?? []);
/** 本凭证单据的整行（改调整额走 `document_update_adj`，只用它的 id 与当前调整额） */
const adjDoc = computed<DocumentRecord | null>(() => ownDetail.value?.document ?? null);
/** 当前的未结（＝金额 − 调整额 − 已核销，服务层现算下发；反核销后自动回落） */
const ownUnsettled = computed(() => ownDetail.value?.unsettledCents ?? 0);

/** 调整额输入框的元值：两位小数（输入允许负数） */
const adjValue = computed(() => {
  const r = parseYuanToCents(adjText.value);
  return r.ok ? (r.cents ?? 0) : 0;
});

const adjParseError = computed(() => {
  const r = parseYuanToCents(adjText.value);
  return r.ok ? "" : r.reason;
});

/** 调整额非 0 必须写原因（t12 会在服务层再挡一次并写 logbook） */
const adjReasonError = computed(() =>
  adjValue.value !== 0 && !adjReasonText.value.trim() ? "调整额非 0 时必须写明原因" : "",
);

const adjDirty = computed(() => {
  const d = adjDoc.value;
  if (!d) return false;
  return adjValue.value !== d.adjCents || adjReasonText.value.trim() !== d.adjReason;
});

const adjCanSave = computed(
  () => !!adjDoc.value && !adjParseError.value && !adjReasonError.value && adjDirty.value,
);

/** 标题旁显示的当前调整额：0 显示「无」，其余两位小数 + 元 */
function adjDisplay(cents: number): string {
  return cents === 0 ? "无" : `${(cents / 100).toFixed(2)} 元`;
}

function yuan(cents: number): string {
  return `¥${fmtAmount(cents)}`;
}

function message(e: unknown): string {
  if (e && typeof e === "object" && "message" in e)
    return String((e as { message: unknown }).message);
  return String(e);
}

function dateOf(value: string | null | undefined): string {
  const raw = (value ?? "").trim();
  return /^\d{4}-\d{2}-\d{2}/.test(raw) ? raw.slice(0, 10) : new Date().toISOString().slice(0, 10);
}

function allocOf(id: string): string {
  return allocs.value[id] ?? "";
}

function onAllocInput(id: string, ev: Event): void {
  const value = (ev.target as HTMLInputElement).value;
  allocs.value = { ...allocs.value, [id]: value };
}

function clearMessages(): void {
  error.value = "";
  notice.value = "";
}

/** 按本次金额从候选里贪心填分配合计（只填计划，点「确认核销」才落库） */
function autoMatch(): void {
  clearMessages();
  const total = budgetCents.value;
  if (total <= 0) {
    error.value = ownPayment.value
      ? "本凭证已挂收付款的可用余额为 0，没有可分配金额"
      : "先填本次金额，再自动匹配";
    return;
  }
  let remain = total;
  const next: Record<string, string> = {};
  for (const row of matchOrder.value) {
    if (remain <= 0) break;
    const owe = Math.max(0, row.unsettledCents);
    const take = Math.min(remain, owe);
    if (take > 0) {
      next[row.document.id] = centsToYuanInput(take);
      remain -= take;
    }
  }
  allocs.value = next;
  if (!Object.keys(next).length) {
    error.value = "没有可核销的候选单据；可先「新建单据并核销」";
  } else if (remain > 0) {
    notice.value = `候选未结余额合计不够，还有 ${yuan(remain)} 没匹配到`;
  } else {
    notice.value = `已按单据日期匹配 ${Object.keys(next).length} 张`;
  }
}

function paymentInput(cents: number): PaymentInput {
  return {
    direction: isPayable.value ? "out" : "in",
    payDate: dateOf(props.voucher.voucherDate),
    account: "",
    amountCents: cents,
    partyCode: "",
    projectCode: "",
    voucherId: props.voucher.id,
    note: props.voucher.voucherNo ? `凭证 ${props.voucher.voucherNo}` : "",
  };
}

async function load(): Promise<void> {
  loading.value = true;
  try {
    // 本凭证的行按 voucherId 直接问服务端：不再整表取回后本地 find，
    // 否则单据超过一页上限时本凭证行会被截在窗口外 → 误报「本凭证还没建单据」。
    const [ownRows, pays, openRows] = await Promise.all([
      api.documentList({ voucherId: props.voucher.id }),
      api.paymentList({ voucherId: props.voucher.id }),
      api.documentList({ onlyOpen: true }),
    ]);
    ownDocs.value = ownRows;
    payments.value = pays;
    docs.value = openRows;
    const pay = pays[0] ?? null;
    if (pay) {
      direction.value = pay.payment.direction === "out" ? "payable" : "receivable";
      amountText.value = centsToYuanInput(pay.availableCents);
    }
    const own = ownRows[0] ?? null;
    ownDetail.value = own ? await api.documentGet(own.document.id) : null;
  } catch (e) {
    error.value = message(e);
  } finally {
    loading.value = false;
  }
}

/** 确认核销：没挂款时录一笔收付款（同事务核销），已挂款时在那笔款上追加核销 */
async function settle(): Promise<void> {
  clearMessages();
  if (isStock.value) {
    error.value = "库存单没有收付款，不需要核销";
    return;
  }
  if (!ownPayment.value && amountError.value) {
    error.value = amountError.value;
    return;
  }
  if (ownPayment.value && ownPayment.value.availableCents <= 0) {
    error.value = "本凭证已挂收付款的可用余额为 0，没有可分配金额";
    return;
  }
  if (!allocations.value.length) {
    error.value = "还没有分配核销金额";
    return;
  }
  if (overAllocated.value) {
    error.value = `已分配 ${yuan(allocatedCents.value)} 超额，可核销余额只剩 ${yuan(availableCents.value)}`;
    return;
  }
  busy.value = true;
  try {
    const pay = ownPayment.value;
    if (pay) {
      for (const a of allocations.value) {
        await api.settlementCreate({
          documentId: a.documentId,
          paymentId: pay.payment.id,
          amountCents: a.amountCents,
          note: a.note ?? "核销台分配",
        });
      }
      notice.value = `已在收付款 ${pay.payment.id} 上核销 ${allocations.value.length} 笔，合计 ${yuan(allocatedCents.value)}`;
    } else {
      const cents = parsedAmount.value;
      const out = await api.paymentCreate(paymentInput(cents), allocations.value);
      notice.value = `已录${isPayable.value ? "付" : "收"}款 ${yuan(cents)}，核销 ${out.settlements.length} 笔`;
    }
    allocs.value = {};
    await load();
    emit("changed");
  } catch (e) {
    error.value = message(e);
  } finally {
    busy.value = false;
  }
}

/** 给本凭证建一张单据，并立刻全额核销（首次使用核销台的快路径） */
async function createDocAndSettle(): Promise<void> {
  clearMessages();
  if (bizTypeError.value) {
    error.value = bizTypeError.value;
    return;
  }
  if (!ownPayment.value && amountError.value) {
    error.value = amountError.value;
    return;
  }
  if (ownDoc.value) {
    error.value = "本凭证已有单据，直接在上方候选里分配即可";
    return;
  }
  const cents = budgetCents.value;
  if (cents <= 0) {
    error.value = "没有可核销金额";
    return;
  }
  busy.value = true;
  try {
    const detail = await api.documentCreate({
      direction: direction.value,
      bizType: bizType.value,
      docDate: dateOf(props.voucher.voucherDate),
      amountCents: cents,
      voucherId: props.voucher.id,
      note: props.voucher.voucherNo ? `凭证 ${props.voucher.voucherNo}` : "",
    });
    const pay = ownPayment.value;
    if (pay) {
      await api.settlementCreate({
        documentId: detail.document.id,
        paymentId: pay.payment.id,
        amountCents: cents,
        note: "新建单据并核销",
      });
    } else {
      await api.paymentCreate(paymentInput(cents), [
        { documentId: detail.document.id, amountCents: cents, note: "新建单据并核销" },
      ]);
    }
    notice.value = `已建单 ${detail.document.id} 并全额核销 ${yuan(cents)}`;
    allocs.value = {};
    await load();
    emit("changed");
  } catch (e) {
    error.value = message(e);
  } finally {
    busy.value = false;
  }
}

/** 撤销一笔核销（服务端硬删核销行 + 写审计日志） */
async function revoke(row: Settlement): Promise<void> {
  clearMessages();
  revoking.value = row.id;
  try {
    const status = await api.settlementDelete(
      row.id,
      `核销台撤销（凭证 ${props.voucher.voucherNo || props.voucher.id}）`,
    );
    notice.value = `已撤销核销 ${yuan(row.amountCents)}，单据回到「${status.status}」`;
    await load();
    emit("changed");
  } catch (e) {
    error.value = message(e);
  } finally {
    revoking.value = "";
  }
}

/**
 * 建一张库存单（`direction='stock'`）：不录收付款、不核销。
 *
 * 库存单没有「结清」概念，所以这条路径只调 `document_create`；子类型只在 stock 方向出现，可选值同样来自后端白名单
 * （这里不列名字，避免又变成一份手抄副本）。
 */
async function createStockDoc(): Promise<void> {
  clearMessages();
  if (bizTypeError.value) {
    error.value = bizTypeError.value;
    return;
  }
  if (subTypeError.value) {
    error.value = subTypeError.value;
    return;
  }
  const cents = parsedAmount.value;
  if (cents <= 0) {
    error.value = "库存单金额需大于 0";
    return;
  }
  busy.value = true;
  try {
    const detail = await api.documentCreate({
      direction: "stock",
      bizType: bizType.value,
      subType: subType.value,
      docDate: dateOf(props.voucher.voucherDate),
      amountCents: cents,
      voucherId: props.voucher.id,
      note: props.voucher.voucherNo ? `凭证 ${props.voucher.voucherNo}` : "",
    });
    notice.value = `已建库存单 ${detail.document.id}（${subType.value}，不核销）`;
    await load();
    emit("changed");
  } catch (e) {
    error.value = message(e);
  } finally {
    busy.value = false;
  }
}

function resetForm(): void {
  clearMessages();
  allocs.value = {};
  amountText.value = centsToYuanInput(props.voucher.amountCents ?? 0);
  direction.value = props.voucher.tags?.includes("支出") ? "payable" : "receivable";
  subType.value = "";
}

/** 折叠/展开调整额：每次展开都用服务端当前值重填，避免残留上次输入 */
function toggleAdj(): void {
  clearMessages();
  const d = adjDoc.value;
  adjText.value = d ? (d.adjCents / 100).toFixed(2) : "";
  adjReasonText.value = d?.adjReason ?? "";
  adjOpen.value = !adjOpen.value;
}

function resetAdj(): void {
  clearMessages();
  const d = adjDoc.value;
  adjText.value = d ? (d.adjCents / 100).toFixed(2) : "";
  adjReasonText.value = d?.adjReason ?? "";
}

/**
 * 保存调整额：走窄入口 `document_update_adj`（只发 id / adjCents / adjReason）。
 *
 * 以前是把整份单据 23 个字段抄一份回传给 `document_update`（整体替换）——后端一加列、
 * 前端忘了同步，就会把新列静默写空（#105 的成因）。窄入口只写调整额两列，没有这个风险。
 * 上限（未结）与状态徽标仍由服务端现算：保存后重取详情，界面只跟着刷新。
 * 服务层拒绝（例如压到已核销以下）时原文透出。
 */
async function saveAdj(): Promise<void> {
  clearMessages();
  const d = adjDoc.value;
  if (!d) {
    error.value = "本凭证还没有单据，先建单再改调整额";
    return;
  }
  if (adjParseError.value) {
    error.value = adjParseError.value;
    return;
  }
  if (adjReasonError.value) {
    error.value = adjReasonError.value;
    return;
  }
  adjBusy.value = true;
  try {
    const next = adjValue.value;
    const detail = await api.documentUpdateAdj({
      id: d.id,
      adjCents: next,
      adjReason: adjReasonText.value.trim(),
    });
    // 上限与状态都由服务端现算下发：直接吃返回值，不在前端拼
    ownDetail.value = detail;
    adjOpen.value = false;
    notice.value = `调整额已改为 ${adjDisplay(detail.document.adjCents)}，可核销未结变为 ${yuan(detail.unsettledCents)}`;
    await load();
    emit("changed");
  } catch (e) {
    error.value = message(e);
  } finally {
    adjBusy.value = false;
  }
}

watch(
  () => props.voucher.id,
  () => {
    resetForm();
    adjOpen.value = false;
    void load();
  },
);

onMounted(() => {
  void ensureBizTypes();
  void load();
});
</script>

<template>
  <section class="sd fluent-panel" :class="{ 'sd-dense': props.dense }">
    <header class="sd-head">
      <strong class="sd-title">核销台</strong>
      <span class="sd-sub">{{
        isStock
          ? "库存单（出入库，只建单不核销）"
          : isPayable
            ? "付款 → 核销应付单"
            : "收款 → 核销应收单"
      }}</span>
      <span class="sd-own" :title="ownDoc ? '本凭证已建单据' : '本凭证还没建单据'">
        {{ ownDoc ? `单据 ${ownDoc.document.id}` : "未建单据" }}
      </span>
    </header>

    <p v-if="error" class="sd-msg sd-msg-bad" role="alert">{{ error }}</p>
    <p v-else-if="notice" class="sd-msg sd-msg-ok">{{ notice }}</p>

    <div class="sd-grid">
      <label class="sd-field">
        <span class="sd-label">方向</span>
        <select v-model="direction" class="input" data-field="direction" :disabled="!!ownPayment">
          <option value="receivable">收款（核销应收）</option>
          <option value="payable">付款（核销应付）</option>
          <option value="stock">库存（只建单，不核销）</option>
        </select>
      </label>
      <label class="sd-field">
        <span class="sd-label">{{
          isStock ? "库存金额" : `本次${isPayable ? "付款" : "收款"}金额`
        }}</span>
        <input
          v-model="amountText"
          class="input"
          :class="{ 'sd-input-bad': !!amountError }"
          inputmode="decimal"
          placeholder="0.00"
          :disabled="!!ownPayment"
          :title="ownPayment ? '本凭证已挂收付款，核销直接记在那笔款上' : ''"
        />
      </label>
      <label class="sd-field">
        <span class="sd-label">业务类型</span>
        <select
          v-model="bizType"
          class="input"
          data-field="biz-type"
          :disabled="bizTypesFailed || BIZ_TYPES.length === 0"
          :title="bizTypesFailed ? '业务类型白名单没取到（biz_type_list 失败），先点刷新重试' : ''"
        >
          <option v-if="BIZ_TYPES.length === 0" value="">业务类型未取到</option>
          <option v-else-if="!bizType" value="">
            请选择业务类型（共 {{ BIZ_TYPES.length }} 类）
          </option>
          <template v-if="bizTypeGroups">
            <optgroup v-for="g in bizTypeGroups" :key="g.role" :label="g.label" :data-role="g.role">
              <option v-for="t in g.items" :key="t" :value="t">{{ t }}</option>
            </optgroup>
          </template>
          <template v-else>
            <option v-for="t in BIZ_TYPES" :key="t" :value="t">{{ t }}</option>
          </template>
        </select>
      </label>
      <label v-if="isStock" class="sd-field">
        <span class="sd-label">库存子类型</span>
        <select
          v-model="subType"
          class="input"
          data-field="sub-type"
          :disabled="bizTypesFailed || STOCK_SUB_TYPES.length === 0"
          :title="bizTypesFailed ? '库存子类型没取到（biz_type_list 失败），先点刷新重试' : ''"
        >
          <option v-if="STOCK_SUB_TYPES.length === 0" value="">子类型未取到</option>
          <option v-else-if="!subType" value="">
            请选择子类型（{{ STOCK_SUB_TYPES.length }} 种）
          </option>
          <option v-for="s in STOCK_SUB_TYPES" :key="s" :value="s">{{ s }}</option>
        </select>
      </label>
    </div>

    <p v-if="ownPayment" class="sd-own-pay">
      本凭证已挂{{ ownPayment.payment.direction === "out" ? "付" : "收" }}款
      <b>{{ ownPayment.payment.id }}</b>
      <span class="sd-own-pay-amt">
        金额 {{ yuan(ownPayment.payment.amountCents) }} · 已核销
        {{ yuan(ownPayment.allocatedCents) }} · 可用 {{ yuan(ownPayment.availableCents) }}
      </span>
      <span class="sd-own-pay-hint">一张凭证最多挂一笔收付款，核销直接记在这笔款上</span>
    </p>

    <p v-if="!isStock" class="sd-balance" :class="{ 'sd-balance-bad': overAllocated }">
      <span
        >已分配 <b>{{ yuan(allocatedCents) }}</b></span
      >
      <span
        >可核销余额 <b>{{ yuan(availableCents) }}</b></span
      >
      <span v-if="overAllocated" class="sd-over">超额，请调低分配或提高本次金额</span>
    </p>

    <div v-if="!isStock" class="sd-adj">
      <div class="sd-adj-head">
        <strong class="sd-adj-title">调整额</strong>
        <span class="sd-adj-value" :title="adjDoc?.adjReason || '未填原因'">
          {{ adjDoc ? adjDisplay(adjDoc.adjCents) : "—" }}
        </span>
        <button
          class="btn btn-sm"
          type="button"
          :disabled="!adjDoc || adjBusy"
          :title="adjDoc ? '修改调整额与原因' : '本凭证还没有单据'"
          @click="toggleAdj"
        >
          {{ adjOpen ? "收起" : "修改" }}
        </button>
        <span class="sd-adj-hint"
          >会改变可核销上限（未结 = 金额 − 调整额 − 已核销），只用于极少特例；此操作会留痕</span
        >
      </div>
      <p v-if="adjDoc" class="sd-adj-reason">
        原因：<span :class="{ 'sd-adj-none': !adjDoc.adjReason }">{{
          adjDoc.adjReason || "—"
        }}</span>
        <span class="sd-adj-cap"
          >单据 {{ yuan(adjDoc.amountCents) }} · 已核销 {{ yuan(ownDetail?.settledCents ?? 0) }} ·
          未结 {{ yuan(ownUnsettled) }}</span
        >
      </p>
      <div v-if="adjOpen" class="sd-adj-form">
        <label class="sd-field">
          <span class="sd-label">调整额（元，可为负；实收多于应收填负数）</span>
          <input
            v-model="adjText"
            class="input sd-adj-input"
            inputmode="decimal"
            placeholder="0.00"
            :class="{ 'sd-input-bad': !!adjParseError || !!adjReasonError }"
          />
        </label>
        <label class="sd-field sd-field-wide">
          <span class="sd-label">原因（必填，随单据留痕）</span>
          <textarea
            v-model="adjReasonText"
            class="input sd-adj-reason-input"
            rows="2"
            placeholder="例：实收 1200 元多于应收 1000 元，差额 200 元作调整"
          />
        </label>
        <p class="sd-adj-example">
          示例：应收 1000 元、实收 1200 元 → 调整额填 −200.00，未结即归零；调整额为正数则抬高上限。
        </p>
        <p v-if="adjParseError" class="sd-adj-err">{{ adjParseError }}</p>
        <p v-else-if="adjReasonError" class="sd-adj-err">{{ adjReasonError }}</p>
        <div class="sd-actions">
          <button
            class="btn btn-sm btn-primary"
            type="button"
            :disabled="!adjCanSave || adjBusy"
            @click="saveAdj"
          >
            {{ adjBusy ? "保存中…" : "保存调整额" }}
          </button>
          <button class="btn btn-sm" type="button" :disabled="adjBusy" @click="resetAdj">
            取消
          </button>
          <span class="sd-hint">当前未结 {{ yuan(ownUnsettled) }}</span>
        </div>
      </div>
    </div>

    <div v-if="!isStock" class="sd-actions">
      <button class="btn btn-sm" type="button" :disabled="busy || loading" @click="autoMatch">
        自动匹配
      </button>
      <button
        class="btn btn-sm"
        type="button"
        :disabled="busy || loading || !!ownDoc"
        :title="ownDoc ? '本凭证已建单，直接在候选里分配' : '按本次金额建单并全额核销'"
        @click="createDocAndSettle"
      >
        新建单据并核销
      </button>
      <button
        class="btn btn-sm btn-primary"
        type="button"
        :disabled="busy || loading"
        @click="settle"
      >
        确认核销
      </button>
      <span v-if="loading" class="sd-hint">加载中…</span>
    </div>

    <div v-if="isStock" class="sd-actions">
      <button
        class="btn btn-sm btn-primary"
        type="button"
        :disabled="busy || loading"
        @click="createStockDoc"
      >
        新建库存单（不核销）
      </button>
      <span class="sd-hint">库存单只记出入库金额，不产生收付款与核销</span>
    </div>

    <table v-if="!isStock" class="sd-table">
      <caption class="sd-caption">
        候选单据（{{
          candidates.length
        }}）
      </caption>
      <thead>
        <tr>
          <th>单据</th>
          <th>日期</th>
          <th class="sd-money">未结</th>
          <th>状态</th>
          <th class="sd-money">本次核销</th>
        </tr>
      </thead>
      <tbody>
        <tr
          v-for="row in candidates"
          :key="row.document.id"
          :class="{ 'sd-row-own': row.document.id === ownDoc?.document.id }"
        >
          <td class="sd-cell-id">
            <span class="sd-id">{{ row.document.id }}</span>
            <span v-if="row.document.id === ownDoc?.document.id" class="tag tag-muted">本凭证</span>
          </td>
          <td>{{ formatDate(row.document.docDate) }}</td>
          <td class="sd-money">{{ docStatusAmount(row.unsettledCents) }}</td>
          <td>
            <span class="sd-status" :class="`sd-status-${docStatusTone(row.statusCode)}`">
              {{ docStatusLabel(row.statusCode) }}
            </span>
          </td>
          <td>
            <input
              class="input sd-alloc"
              inputmode="decimal"
              placeholder="0.00"
              :value="allocOf(row.document.id)"
              @input="onAllocInput(row.document.id, $event)"
            />
          </td>
        </tr>
        <tr v-if="!candidates.length">
          <td colspan="5" class="sd-empty">
            {{ loading ? "加载中…" : "没有可核销的候选单据；可先「新建单据并核销」" }}
          </td>
        </tr>
      </tbody>
    </table>

    <div v-if="!isStock" class="sd-settled">
      <h4 class="sd-h4">已核销明细</h4>
      <p v-if="!ownDoc" class="sd-empty">本凭证还没建单据，暂无核销记录</p>
      <p v-else-if="!ownSettlements.length" class="sd-empty">还没有核销记录</p>
      <table v-else class="sd-table">
        <thead>
          <tr>
            <th>收付款</th>
            <th class="sd-money">金额</th>
            <th>时间</th>
            <th>备注</th>
            <th></th>
          </tr>
        </thead>
        <tbody>
          <tr v-for="row in ownSettlements" :key="row.id">
            <td class="sd-cell-id">{{ row.paymentId }}</td>
            <td class="sd-money">{{ docStatusAmount(row.amountCents) }}</td>
            <td>{{ formatDate(row.settledAt) }}</td>
            <td>{{ row.note || "—" }}</td>
            <td class="sd-cell-act">
              <button
                class="btn btn-sm btn-danger"
                type="button"
                :disabled="busy || revoking === row.id"
                @click="revoke(row)"
              >
                {{ revoking === row.id ? "撤销中…" : "撤销核销" }}
              </button>
            </td>
          </tr>
        </tbody>
      </table>
    </div>
  </section>
</template>

<style scoped>
.sd {
  display: flex;
  flex-direction: column;
  gap: 10px;
}
.sd-head {
  display: flex;
  align-items: baseline;
  gap: 8px;
  flex-wrap: wrap;
}
.sd-title {
  font-size: var(--fs-body);
}
.sd-sub {
  font-size: var(--fs-caption);
  color: var(--text-2);
}
.sd-own {
  margin-left: auto;
  font-size: var(--fs-caption);
  color: var(--text-2);
}
.sd-msg {
  margin: 0;
  padding: 6px 10px;
  border-radius: var(--radius-small);
  font-size: var(--fs-caption);
}
.sd-msg-bad {
  color: var(--danger);
  background: var(--danger-soft);
}
.sd-msg-ok {
  color: var(--success);
  background: var(--success-soft);
}
.sd-grid {
  display: grid;
  grid-template-columns: repeat(3, minmax(0, 1fr));
  gap: 8px 12px;
}
.sd-dense .sd-grid {
  grid-template-columns: minmax(0, 1fr);
}
.sd-field {
  display: flex;
  flex-direction: column;
  gap: 4px;
}
.sd-label {
  font-size: var(--fs-caption);
  color: var(--text-2);
}
.sd-input-bad {
  border-color: var(--danger);
}
.sd-own-pay {
  display: flex;
  align-items: baseline;
  gap: 8px;
  flex-wrap: wrap;
  margin: 0;
  font-size: var(--fs-caption);
  color: var(--text-2);
}
.sd-own-pay b {
  color: var(--text);
  font-weight: 600;
  font-family: var(--font-mono);
}
.sd-own-pay-hint {
  color: var(--text-3);
}
.sd-adj {
  display: flex;
  flex-direction: column;
  gap: 4px;
  padding: 8px;
  border: 1px solid var(--stroke);
  border-radius: var(--radius-small);
  background: var(--bg-card);
}
.sd-adj-head {
  display: flex;
  align-items: center;
  gap: 8px;
  flex-wrap: wrap;
}
.sd-adj-title {
  font-size: var(--fs-body);
  font-weight: 600;
}
.sd-adj-value {
  font-family: var(--font-mono);
  font-variant-numeric: tabular-nums;
  color: var(--text);
}
.sd-adj-hint {
  font-size: var(--fs-caption);
  color: var(--text-3);
}
.sd-adj-reason {
  margin: 0;
  font-size: var(--fs-caption);
  color: var(--text-2);
}
.sd-adj-none {
  color: var(--text-3);
}
.sd-adj-cap {
  margin-left: 8px;
  color: var(--text-3);
}
.sd-adj-form {
  display: flex;
  flex-direction: column;
  gap: 6px;
}
.sd-field-wide {
  width: 100%;
}
.sd-adj-reason-input {
  width: 100%;
  resize: vertical;
  font-family: inherit;
}
.sd-adj-example {
  margin: 0;
  font-size: var(--fs-caption);
  color: var(--text-3);
}
.sd-adj-err {
  margin: 0;
  font-size: var(--fs-caption);
  color: var(--danger);
}
.sd-balance {
  display: flex;
  align-items: baseline;
  gap: 12px;
  flex-wrap: wrap;
  margin: 0;
  font-size: var(--fs-caption);
  color: var(--text-2);
}
.sd-balance b {
  color: var(--text);
  font-weight: 600;
}
.sd-balance-bad b {
  color: var(--danger);
}
.sd-over {
  color: var(--danger);
}
.sd-actions {
  display: flex;
  align-items: center;
  gap: 8px;
  flex-wrap: wrap;
}
.sd-hint {
  font-size: var(--fs-caption);
  color: var(--text-2);
}
.sd-table {
  width: 100%;
  border-collapse: collapse;
  font-size: var(--fs-caption);
}
.sd-caption {
  text-align: left;
  color: var(--text-2);
  padding-bottom: 4px;
}
.sd-table th {
  text-align: left;
  font-weight: 500;
  color: var(--text-2);
  padding: 4px 6px;
  border-bottom: 1px solid var(--stroke);
  white-space: nowrap;
}
.sd-table td {
  padding: 4px 6px;
  border-bottom: 1px solid var(--stroke);
  vertical-align: middle;
}
.sd-money {
  text-align: right;
  white-space: nowrap;
  font-variant-numeric: tabular-nums;
}
.sd-cell-id {
  display: flex;
  align-items: center;
  gap: 4px;
}
.sd-id {
  font-family: var(--font-mono, monospace);
  color: var(--text);
}
.sd-row-own td {
  background: var(--bg-card);
}
.sd-status {
  white-space: nowrap;
}
.sd-status-ok {
  color: var(--success);
}
.sd-status-danger {
  color: var(--danger);
}
.sd-status-warn {
  color: var(--warning);
}
.sd-status-info {
  color: var(--text);
}
.sd-status-none {
  color: var(--text-2);
}
.sd-alloc {
  width: 100%;
  min-width: 72px;
}
.sd-empty {
  color: var(--text-2);
  text-align: center;
  padding: 8px 0;
}
.sd-settled {
  display: flex;
  flex-direction: column;
  gap: 4px;
}
.sd-h4 {
  margin: 0;
  font-size: var(--fs-caption);
  font-weight: 600;
  color: var(--text-2);
}
.sd-cell-act {
  text-align: right;
}
</style>

<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, onMounted, reactive, ref, watch } from "vue";
import PIcon from "../PIcon.vue";
import { BIZ_TYPES, DEST_OPTIONS, DIRECTION_OPTIONS, DOC_COLUMNS, DOC_KIND_OPTIONS } from "../data";
import {
  archiveDocument,
  destCode,
  destLabel,
  directionCode,
  directionLabel,
  docKindCode,
  docKindLabel,
  docStatusMeta,
  documents,
  documentStatusCounts,
  findDocument,
  formatMoney,
  globalQuery,
  openDocumentNo,
  parties,
  projects,
  recomputeDocument,
  reviewDocument,
  settlementMeta,
  showToast,
  voidDocument,
} from "../store";
import type { ColumnDef, ColumnKey, DocumentRow } from "../types";

const STATUS_TABS = [
  { key: "all", label: "全部" },
  { key: "draft", label: "草稿" },
  { key: "reviewed", label: "已复核" },
  { key: "archived", label: "已归档" },
  { key: "voided", label: "已作废" },
] as const;

type StatusTab = (typeof STATUS_TABS)[number]["key"];

const statusTab = ref<StatusTab>("all");
const selected = ref<number[]>([]);
const editing = ref<{ id: number; key: ColumnKey } | null>(null);
const editValue = ref("");
const columnPanelOpen = ref(false);
const drawerOpen = ref(false);
const selectedDocNo = ref<string>("");
/* 打开抽屉前的焦点元素：关闭后还回去，避免焦点留在被裁掉的抽屉里 */
let detailTrigger: HTMLElement | null = null;
const draft = reactive<DocumentRow>({ ...documents[0] });

const widths = reactive<Record<ColumnKey, number>>(
  Object.fromEntries(DOC_COLUMNS.map((col) => [col.key, col.width])) as Record<ColumnKey, number>,
);
const hidden = ref<ColumnKey[]>([]);
const STORAGE_KEY = "atlas-v5-document-columns";

const visibleColumns = computed(() => DOC_COLUMNS.filter((col) => !hidden.value.includes(col.key)));
const visibleCount = computed(() => visibleColumns.value.length);

const filteredRows = computed(() => {
  const query = globalQuery.value.trim().toLowerCase();
  return documents.filter((doc) => {
    const tabOk = statusTab.value === "all" || doc.status === statusTab.value;
    if (!tabOk) return false;
    if (!query) return true;
    return [
      doc.docNo,
      doc.partyName,
      doc.projectName,
      doc.summary,
      doc.invoiceNo,
      doc.archiveName,
      doc.note,
      doc.bizType,
    ].some((value) => value.toLowerCase().includes(query));
  });
});

const selectedRows = computed(() => documents.filter((doc) => selected.value.includes(doc.id)));
const allVisibleSelected = computed(
  () =>
    filteredRows.value.length > 0 &&
    filteredRows.value.every((doc) => selected.value.includes(doc.id)),
);

const selectedIndex = computed(() =>
  filteredRows.value.findIndex((doc) => doc.docNo === draft.docNo),
);
const canPrev = computed(() => selectedIndex.value > 0);
const canNext = computed(
  () => selectedIndex.value >= 0 && selectedIndex.value < filteredRows.value.length - 1,
);
const detailPosition = computed(() => {
  const total = filteredRows.value.length || documents.length;
  const index = selectedIndex.value;
  return `${index >= 0 ? index + 1 : 1} / ${total}`;
});
/* 页脚主按钮的副作用提示：草稿保存时会顺带复核 */
/* 已作废单据整表单只读：字段禁用 + 页脚保存类按钮禁用 */
const formLocked = computed(() => draft.status === "voided");

/* 页脚主按钮的副作用提示：草稿保存时会顺带复核 */
const approveHint = computed(() => {
  if (formLocked.value) return "已作废单据只读";
  return draft.status === "draft" ? "草稿保存后自动复核" : "保存后跳到下一条";
});

/* 作废的受阻原因，与 store 里的前置校验同口径；只用于禁用与提示 */
const voidHint = computed(() => {
  if (draft.status === "voided") return "该单据已作废";
  if (draft.glStatus === "已记账") return "已记账单据需先反记账";
  if (draft.settledCents > 0) return "已有核销，需先反核销";
  return "作废后不可恢复";
});

function isEditing(doc: DocumentRow, col: ColumnDef): boolean {
  return editing.value?.id === doc.id && editing.value.key === col.key;
}

function isSelected(id: number): boolean {
  return selected.value.includes(id);
}

function displayValue(doc: DocumentRow, col: ColumnDef): string {
  switch (col.key) {
    case "amountCents":
    case "adjCents":
    case "netCents":
    case "settledCents":
    case "unsettledCents":
      return formatMoney(doc[col.key]);
    case "docKind":
      return docKindLabel(doc.docKind);
    case "direction":
      return directionLabel(doc.direction);
    case "dest":
      return destLabel(doc.dest);
    case "journalNo":
      return doc.journalNo || "—";
    case "ocrStatus":
      return doc.ocrStatus === "done"
        ? "完成"
        : doc.ocrStatus === "running"
          ? "识别中"
          : doc.ocrStatus === "failed"
            ? "失败"
            : "待识别";
    case "source":
      return doc.source === "ocr" ? "OCR" : doc.source === "import" ? "导入" : "手工";
    case "status":
      return docStatusMeta(doc.status).label;
    case "quantity":
      return doc.quantity ? String(doc.quantity) : "—";
    default: {
      const value = doc[col.key];
      if (typeof value === "boolean") return value ? "有" : "无";
      return String(value ?? "—");
    }
  }
}

function cellClass(col: ColumnDef) {
  return {
    "p-align-right": col.align === "right",
    "p-freeze p-freeze-no": col.key === "docNo",
    "p-muted-cell": col.key === "note" || col.key === "archiveName",
    "p-mono-cell": col.key === "docNo" || col.key === "journalNo" || col.key === "invoiceNo",
  };
}

function optionsFor(col: ColumnDef): string[] {
  if (col.key === "partyName") return parties.map((party) => party.name);
  if (col.key === "projectName")
    return [...new Set(["公司费用", "—", ...projects.map((project) => project.name)])];
  return col.options ?? [];
}

function isEditable(col: ColumnDef): boolean {
  return !["readonly", "status", "settlement", "gl", "attachment"].includes(col.kind);
}

function onCellClick(doc: DocumentRow, col: ColumnDef): void {
  if (!isEditable(col)) {
    openDetail(doc);
    return;
  }
  if (editing.value && (editing.value.id !== doc.id || editing.value.key !== col.key)) {
    commitEdit();
  }
  editing.value = { id: doc.id, key: col.key };
  switch (col.key) {
    case "amountCents":
    case "adjCents":
      editValue.value = String(doc[col.key] / 100);
      break;
    case "docKind":
      editValue.value = docKindLabel(doc.docKind);
      break;
    case "direction":
      editValue.value = directionLabel(doc.direction);
      break;
    case "dest":
      editValue.value = destLabel(doc.dest);
      break;
    default:
      editValue.value = String(doc[col.key] ?? "");
  }
  void nextTick(() => {
    const input = document.querySelector<HTMLInputElement | HTMLSelectElement>(
      ".p-table .p-cell-input",
    );
    input?.focus();
    if (input instanceof HTMLInputElement) input.select();
  });
}

function commitEdit(): void {
  if (!editing.value) return;
  const { id, key } = editing.value;
  const doc = documents.find((item) => item.id === id);
  const value = editValue.value;
  if (doc) {
    switch (key) {
      case "docDate":
        doc.docDate = value;
        break;
      case "docKind":
        doc.docKind = docKindCode(value);
        break;
      case "direction":
        doc.direction = directionCode(value);
        break;
      case "bizType":
        doc.bizType = value;
        break;
      case "dest":
        doc.dest = destCode(value);
        break;
      case "partyName":
        doc.partyName = value;
        break;
      case "projectName":
        doc.projectName = value;
        break;
      case "summary":
        doc.summary = value;
        break;
      case "materialName":
        doc.materialName = value;
        break;
      case "quantity":
        doc.quantity = Number(value) || 0;
        break;
      case "unit":
        doc.unit = value;
        break;
      case "amountCents":
        doc.amountCents = Math.round((Number(value) || 0) * 100);
        break;
      case "adjCents":
        doc.adjCents = Math.round((Number(value) || 0) * 100);
        break;
      case "ticketType":
        doc.ticketType = value;
        break;
      case "invoiceNo":
        doc.invoiceNo = value;
        break;
      case "pageCount":
        doc.pageCount = Number(value) || 0;
        break;
      case "note":
        doc.note = value;
        break;
      default:
        break;
    }
    recomputeDocument(doc);
    if (doc.docNo === draft.docNo) Object.assign(draft, doc);
  }
  editing.value = null;
}

function cancelEdit(): void {
  editing.value = null;
  editValue.value = "";
}

function toggleSelect(id: number): void {
  selected.value = isSelected(id)
    ? selected.value.filter((item) => item !== id)
    : [...selected.value, id];
}

function toggleAll(): void {
  const ids = filteredRows.value.map((doc) => doc.id);
  if (allVisibleSelected.value) {
    selected.value = selected.value.filter((id) => !ids.includes(id));
  } else {
    selected.value = [...new Set([...selected.value, ...ids])];
  }
}

function clearSelection(): void {
  selected.value = [];
}

function bulkReview(): void {
  for (const doc of selectedRows.value) reviewDocument(doc);
  if (draft.docNo) {
    const current = findDocument(draft.docNo);
    if (current) Object.assign(draft, current);
  }
  selected.value = [];
}

function ocrLabel(status: string): string {
  return status === "done"
    ? "已完成"
    : status === "running"
      ? "识别中"
      : status === "failed"
        ? "失败"
        : "待识别";
}

function openDetail(doc: DocumentRow): void {
  commitEdit();
  /* 只在抽屉首次打开时记住触发元素；J/K 换单据会再次走到这里，不能覆盖成抽屉内部元素 */
  if (!drawerOpen.value) {
    detailTrigger = document.activeElement instanceof HTMLElement ? document.activeElement : null;
  }
  selectedDocNo.value = doc.docNo;
  Object.assign(draft, doc);
  drawerOpen.value = true;
  window.history.replaceState(null, "", `#/documents?detail=${encodeURIComponent(doc.docNo)}`);
  void nextTick(() => {
    document.querySelector<HTMLButtonElement>(".p-drawer-close")?.focus({ preventScroll: true });
  });
}

function closeDetail(): void {
  drawerOpen.value = false;
  window.history.replaceState(null, "", "#/documents");
  const trigger = detailTrigger;
  detailTrigger = null;
  if (trigger?.isConnected) trigger.focus({ preventScroll: true });
}

function openSelected(): void {
  const doc = findDocument(selectedDocNo.value) ?? filteredRows.value[0];
  if (doc) openDetail(doc);
  else showToast("没有可打开的单据");
}

function saveDraft(): void {
  if (formLocked.value) return;
  const doc = findDocument(draft.docNo);
  if (!doc) return;
  Object.assign(doc, draft);
  recomputeDocument(doc);
  showToast("已保存");
  Object.assign(draft, doc);
}

function approveNext(): void {
  if (formLocked.value) return;
  const doc = findDocument(draft.docNo);
  if (!doc) return;
  Object.assign(doc, draft);
  recomputeDocument(doc);
  if (doc.status === "draft") {
    reviewDocument(doc);
  } else {
    showToast("已保存");
  }
  Object.assign(draft, doc);
  step(1);
}

function step(delta: number): void {
  const list = filteredRows.value;
  if (!list.length) return;
  let index = list.findIndex((doc) => doc.docNo === draft.docNo);
  if (index < 0) index = 0;
  const nextIndex = Math.min(Math.max(index + delta, 0), list.length - 1);
  const target = list[nextIndex];
  if (target && target.docNo !== draft.docNo) openDetail(target);
}

function doReview(): void {
  const doc = findDocument(draft.docNo);
  if (!doc) return;
  reviewDocument(doc);
  Object.assign(draft, doc);
}

function doArchive(): void {
  const doc = findDocument(draft.docNo);
  if (!doc) return;
  archiveDocument(doc);
  Object.assign(draft, doc);
}

function doVoid(): void {
  const doc = findDocument(draft.docNo);
  if (!doc) return;
  if (!window.confirm(`作废 ${doc.docNo}？作废后不可恢复，需要重新开单。`)) return;
  voidDocument(doc);
  Object.assign(draft, doc);
}

function setDraftAmount(event: Event): void {
  const value = Number((event.target as HTMLInputElement).value);
  draft.amountCents = Number.isFinite(value) ? Math.round(value * 100) : 0;
}

function setDraftAdj(event: Event): void {
  const value = Number((event.target as HTMLInputElement).value);
  draft.adjCents = Number.isFinite(value) ? Math.round(value * 100) : 0;
}

function startResize(col: ColumnDef, event: Event): void {
  const pointer = event as PointerEvent;
  const startX = pointer.clientX;
  const startWidth = widths[col.key];
  const onMove = (moveEvent: PointerEvent) => {
    widths[col.key] = Math.max(56, startWidth + moveEvent.clientX - startX);
  };
  const onUp = () => {
    window.removeEventListener("pointermove", onMove);
    window.removeEventListener("pointerup", onUp);
    document.body.classList.remove("p-resizing");
  };
  window.addEventListener("pointermove", onMove);
  window.addEventListener("pointerup", onUp);
  document.body.classList.add("p-resizing");
}

function toggleColumn(col: ColumnDef): void {
  if (col.fixed) return;
  hidden.value = hidden.value.includes(col.key)
    ? hidden.value.filter((key) => key !== col.key)
    : [...hidden.value, col.key];
}

function resetColumns(): void {
  for (const col of DOC_COLUMNS) widths[col.key] = col.width;
  hidden.value = [];
  showToast("列宽与显隐已重置");
}

function persist(): void {
  try {
    window.localStorage.setItem(
      STORAGE_KEY,
      JSON.stringify({ widths: { ...widths }, hidden: hidden.value }),
    );
  } catch {
    /* 原型忽略存储失败 */
  }
}

function loadPersisted(): void {
  try {
    const raw = window.localStorage.getItem(STORAGE_KEY);
    if (!raw) return;
    const saved = JSON.parse(raw) as {
      widths?: Partial<Record<ColumnKey, number>>;
      hidden?: ColumnKey[];
    };
    for (const col of DOC_COLUMNS) {
      const width = saved.widths?.[col.key];
      if (typeof width === "number" && width >= 56) widths[col.key] = width;
    }
    if (Array.isArray(saved.hidden)) {
      const valid = new Set(DOC_COLUMNS.filter((col) => !col.fixed).map((col) => col.key));
      hidden.value = saved.hidden.filter((key) => valid.has(key));
    }
  } catch {
    /* 损坏的存储直接忽略 */
  }
}

function onKeydown(event: KeyboardEvent): void {
  const target = event.target as HTMLElement | null;
  const typing = target !== null && ["INPUT", "TEXTAREA", "SELECT"].includes(target.tagName);
  if (event.key === "Escape") {
    if (drawerOpen.value) {
      closeDetail();
      return;
    }
    if (editing.value) {
      cancelEdit();
      return;
    }
    if (columnPanelOpen.value) {
      columnPanelOpen.value = false;
      return;
    }
    if (selected.value.length) clearSelection();
    return;
  }
  if ((event.metaKey || event.ctrlKey) && event.key === "Enter" && drawerOpen.value) {
    event.preventDefault();
    approveNext();
    return;
  }
  if (!typing && drawerOpen.value) {
    if (event.key.toLowerCase() === "j") {
      event.preventDefault();
      step(1);
    }
    if (event.key.toLowerCase() === "k") {
      event.preventDefault();
      step(-1);
    }
  }
}

watch(widths, persist, { deep: true });
watch(hidden, persist, { deep: true });
watch(openDocumentNo, (docNo) => {
  if (!docNo) return;
  const doc = findDocument(docNo);
  if (doc) openDetail(doc);
  openDocumentNo.value = null;
});

onMounted(() => {
  loadPersisted();
  window.addEventListener("keydown", onKeydown);
  const hash = window.location.hash.replace(/^#\/?/, "");
  const detail = new URLSearchParams(hash.split("?")[1] ?? "").get("detail");
  const target = openDocumentNo.value ?? detail;
  if (target) {
    const doc = findDocument(target);
    if (doc) openDetail(doc);
    openDocumentNo.value = null;
  }
});

onBeforeUnmount(() => {
  window.removeEventListener("keydown", onKeydown);
});
</script>

<template>
  <div class="p-content">
    <div class="p-page-head">
      <div>
        <h1>单据<span class="p-proto">V5</span></h1>
        <p>{{ filteredRows.length }} 张 · 本月新增 14 · 单据是事实，核销/记账是派生</p>
      </div>
      <div class="p-page-actions">
        <button class="p-btn" type="button" @click="showToast('原型未接入导入')">
          <PIcon name="upload" :size="14" />导入
        </button>
        <button class="p-btn" type="button" @click="showToast('原型未接入导出')">
          <PIcon name="download" :size="14" />导出
        </button>
        <button class="p-btn primary" type="button" @click="showToast('原型未接入新建单据')">
          <PIcon name="plus" :size="14" />新建单据
        </button>
      </div>
    </div>

    <div class="p-tabs" role="tablist" aria-label="单据状态">
      <button
        v-for="tab in STATUS_TABS"
        :key="tab.key"
        class="p-tab"
        :class="{ on: statusTab === tab.key }"
        type="button"
        role="tab"
        :aria-selected="statusTab === tab.key"
        @click="statusTab = tab.key"
      >
        {{ tab.label }}<b>{{ documentStatusCounts[tab.key] }}</b>
      </button>
    </div>

    <div class="p-toolbar">
      <div class="p-chip on">2026-10<PIcon name="chevronDown" :size="11" /></div>
      <div class="p-chip">页面类型<PIcon name="chevronDown" :size="11" /></div>
      <div class="p-chip">方向<PIcon name="chevronDown" :size="11" /></div>
      <div class="p-chip">业务类型<PIcon name="chevronDown" :size="11" /></div>
      <div class="p-chip">结算状态<PIcon name="chevronDown" :size="11" /></div>
      <div class="p-spacer"></div>
      <button class="p-btn small" type="button" @click="openSelected">
        <PIcon name="file" :size="12" />记录详情
        <span
          class="p-badge"
          style="height: 15px; min-width: 15px; font-size: 8px; background: #f2f4f7; color: #7a8494"
          >↵</span
        >
      </button>
      <button class="p-chip" type="button" @click="columnPanelOpen = !columnPanelOpen">
        <PIcon name="columns" :size="11" />列设置
        <b>{{ visibleCount }} / {{ DOC_COLUMNS.length }}</b>
      </button>
      <div class="p-chip"><PIcon name="filter" :size="11" />筛选</div>
      <div class="p-icon-seg">
        <button class="on" type="button" aria-label="表格视图">
          <PIcon name="list" :size="12" />
        </button>
        <button type="button" aria-label="卡片视图"><PIcon name="grid" :size="12" /></button>
      </div>

      <div v-if="columnPanelOpen" class="p-col-panel">
        <div class="p-col-head">
          <b>显示字段</b><span>{{ visibleCount }} / {{ DOC_COLUMNS.length }}</span>
          <button type="button" aria-label="关闭列设置" @click="columnPanelOpen = false">
            <PIcon name="close" :size="12" />
          </button>
        </div>
        <div class="p-col-list">
          <label v-for="col in DOC_COLUMNS" :key="col.key" :class="{ disabled: col.fixed }">
            <input
              type="checkbox"
              :checked="!hidden.includes(col.key)"
              :disabled="col.fixed"
              @change="toggleColumn(col)"
            />
            <span>{{ col.label }}</span>
          </label>
        </div>
        <div class="p-col-foot">
          <button type="button" @click="resetColumns">重置列宽与显隐</button>
        </div>
      </div>
    </div>

    <div class="p-table-card">
      <div class="p-table-top">
        <div class="title">
          <PIcon name="layers" :size="12" />
          全部字段<b>{{ visibleCount }}</b>
        </div>
        <div class="hint">
          <PIcon name="columns" :size="10" />拖动表头边缘调整列宽 · 单击存储字段直接编辑
        </div>
        <div class="p-spacer"></div>
        <div class="scroll-hint">横向滚动查看更多 →</div>
      </div>

      <div class="p-table-scroll">
        <table class="p-table">
          <colgroup>
            <col style="width: 34px" />
            <col
              v-for="col in visibleColumns"
              :key="col.key"
              :style="{ width: `${widths[col.key]}px` }"
            />
          </colgroup>
          <thead>
            <tr>
              <th class="p-freeze p-freeze-check">
                <input
                  type="checkbox"
                  :checked="allVisibleSelected"
                  aria-label="全选当前列表"
                  @change="toggleAll"
                />
              </th>
              <th v-for="col in visibleColumns" :key="col.key" :class="cellClass(col)">
                <span>{{ col.label }}</span>
                <span
                  class="p-col-grip"
                  :title="`拖动调整「${col.label}」列宽`"
                  @pointerdown.stop.prevent="startResize(col, $event)"
                ></span>
              </th>
            </tr>
          </thead>
          <tbody>
            <tr
              v-for="doc in filteredRows"
              :key="doc.id"
              :class="{ 'is-selected': selectedDocNo === doc.docNo }"
              tabindex="0"
              @click="openDetail(doc)"
              @keydown.enter="openDetail(doc)"
            >
              <td class="p-freeze p-freeze-check" @click.stop>
                <input
                  type="checkbox"
                  :checked="isSelected(doc.id)"
                  :aria-label="`选择 ${doc.docNo}`"
                  @change="toggleSelect(doc.id)"
                />
              </td>
              <td
                v-for="col in visibleColumns"
                :key="col.key"
                :class="cellClass(col)"
                :title="displayValue(doc, col)"
                @click.stop="onCellClick(doc, col)"
              >
                <template v-if="isEditing(doc, col)">
                  <select
                    v-if="
                      col.kind === 'select' || col.key === 'partyName' || col.key === 'projectName'
                    "
                    v-model="editValue"
                    class="p-cell-input"
                    @change="commitEdit"
                    @blur="commitEdit"
                    @keydown.esc.prevent="cancelEdit"
                  >
                    <option v-for="option in optionsFor(col)" :key="option" :value="option">
                      {{ option }}
                    </option>
                  </select>
                  <input
                    v-else
                    v-model="editValue"
                    class="p-cell-input"
                    :type="col.kind === 'number' ? 'number' : col.kind === 'date' ? 'date' : 'text'"
                    :step="col.kind === 'number' ? '0.01' : undefined"
                    @keydown.enter.prevent.stop="commitEdit"
                    @keydown.esc.prevent="cancelEdit"
                    @blur="commitEdit"
                  />
                </template>
                <template v-else>
                  <span
                    v-if="col.kind === 'status'"
                    class="p-status"
                    :class="docStatusMeta(doc.status).cls"
                  >
                    {{ docStatusMeta(doc.status).label }}
                  </span>
                  <span
                    v-else-if="col.kind === 'settlement'"
                    class="p-status"
                    :class="settlementMeta(doc.settlementStatus).cls"
                  >
                    {{
                      doc.direction === "receivable" || doc.direction === "payable"
                        ? doc.settlementStatus
                        : "—"
                    }}
                  </span>
                  <span
                    v-else-if="col.kind === 'gl'"
                    class="p-status"
                    :class="doc.glStatus === '已记账' ? 'is-settled' : 'is-draft'"
                  >
                    {{ doc.glStatus }}
                  </span>
                  <span
                    v-else-if="col.kind === 'attachment'"
                    class="p-attachment-count"
                    :class="{ empty: doc.attachmentCount === 0 }"
                  >
                    <PIcon name="paperclip" :size="10" />{{ doc.attachmentCount }}
                  </span>
                  <span v-else class="p-cell-text">{{ displayValue(doc, col) }}</span>
                </template>
              </td>
            </tr>
            <tr v-if="!filteredRows.length">
              <td :colspan="visibleColumns.length + 1" class="p-empty">
                没有符合条件的单据
                <button
                  type="button"
                  @click="
                    statusTab = 'all';
                    globalQuery = '';
                  "
                >
                  清空筛选
                </button>
              </td>
            </tr>
          </tbody>
        </table>
      </div>

      <div v-if="selected.length" class="p-bulk">
        <span class="sel">已选 {{ selected.length }} 项</span>
        <span class="sum">批量复核 / 导出</span>
        <span class="divider"></span>
        <button type="button" @click="bulkReview">批量复核</button>
        <button type="button" @click="showToast('原型未接入批量导出')">批量导出</button>
        <button type="button" @click="clearSelection">清空</button>
        <span class="esc">Esc 取消</span>
      </div>
      <div v-else class="p-table-foot">
        <span>共 {{ filteredRows.length }} 条 · 每页 50 条</span>
        <div class="p-pager"><span class="on">1</span></div>
      </div>
    </div>

    <div v-if="drawerOpen" class="p-scrim" @click="closeDetail"></div>

    <aside
      class="p-drawer"
      :class="{ 'is-open': drawerOpen }"
      role="dialog"
      aria-modal="true"
      aria-label="单据记录详情"
      :aria-hidden="!drawerOpen"
      :inert="!drawerOpen"
    >
      <div class="p-drawer-head">
        <div class="p-drawer-title">
          <b>{{ draft.docNo }}</b
          ><span>{{ draft.docDate }} · {{ draft.period }}</span>
        </div>
        <div class="p-drawer-nav">
          <span class="pos">{{ detailPosition }}</span>
          <button type="button" aria-label="上一张" :disabled="!canPrev" @click="step(-1)">
            <PIcon name="chevronDown" :size="12" class="rot180" />
          </button>
          <button type="button" aria-label="下一张" :disabled="!canNext" @click="step(1)">
            <PIcon name="chevronDown" :size="12" />
          </button>
          <button class="p-drawer-close" type="button" aria-label="关闭详情" @click="closeDetail">
            <PIcon name="close" :size="14" />
          </button>
        </div>
      </div>

      <div class="p-drawer-statusbar">
        <div class="p-doc-statusbar">
          <span class="p-status" :class="docStatusMeta(draft.status).cls">{{
            docStatusMeta(draft.status).label
          }}</span>
          <span class="p-status" :class="settlementMeta(draft.settlementStatus).cls">{{
            draft.settlementStatus
          }}</span>
          <span class="p-status" :class="draft.glStatus === '已记账' ? 'is-settled' : 'is-draft'">{{
            draft.glStatus
          }}</span>
          <div class="p-doc-actions">
            <button
              type="button"
              :disabled="draft.status !== 'draft'"
              :title="draft.status === 'draft' ? '核对无误后标记为已复核' : '只有草稿可以复核'"
              @click="doReview"
            >
              复核
            </button>
            <button
              type="button"
              :disabled="draft.status !== 'reviewed'"
              :title="draft.status === 'reviewed' ? '归档并锁定该单据' : '只有已复核的单据可以归档'"
              @click="doArchive"
            >
              归档
            </button>
            <span class="p-action-sep" aria-hidden="true"></span>
            <button
              class="is-danger"
              type="button"
              :disabled="
                draft.status === 'voided' || draft.glStatus === '已记账' || draft.settledCents > 0
              "
              :title="voidHint"
              @click="doVoid"
            >
              作废
            </button>
          </div>
        </div>
      </div>

      <div class="p-drawer-body">
        <div class="p-drawer-receipt">
          <div class="p-drawer-thumb">
            <div class="p-drawer-paper">
              <b>{{ draft.docKind === "invoice" ? "发票" : "凭证" }}</b>
              <span>{{ draft.docNo }}</span>
              <i></i><i></i><i></i>
              <strong>{{ formatMoney(draft.netCents) }}</strong>
            </div>
          </div>
          <div class="p-drawer-receipt-meta">
            <b>{{ draft.partyName }}</b>
            <span>{{ draft.summary }}</span>
            <div class="p-receipt-chips">
              <span class="ai"
                ><PIcon name="sparkles" :size="9" />OCR {{ ocrLabel(draft.ocrStatus) }}</span
              >
              <span>{{ draft.attachmentCount }} 个附件</span>
            </div>
          </div>
        </div>

        <div class="p-drawer-section">
          <h4>业务事实</h4>
          <div class="p-field-row">
            <label>单据号</label>
            <div class="p-field-value strong num is-readonly">
              <PIcon name="lock" :size="9" />{{ draft.docNo }}
            </div>
          </div>
          <div class="p-field-row">
            <label>日期</label
            ><input
              v-model="draft.docDate"
              class="p-field-input"
              type="date"
              :disabled="formLocked"
            />
          </div>
          <div class="p-field-row">
            <label>期间</label>
            <div class="p-field-value is-readonly">
              <PIcon name="lock" :size="9" />{{ draft.period
              }}<span class="p-hint">服务端按日期派生</span>
            </div>
          </div>
          <div class="p-field-row">
            <label>页面类型</label>
            <select v-model="draft.docKind" class="p-field-select" :disabled="formLocked">
              <option v-for="option in DOC_KIND_OPTIONS" :key="option.value" :value="option.value">
                {{ option.label }}
              </option>
            </select>
          </div>
          <div class="p-field-row">
            <label>方向</label>
            <select v-model="draft.direction" class="p-field-select" :disabled="formLocked">
              <option v-for="option in DIRECTION_OPTIONS" :key="option.value" :value="option.value">
                {{ option.label }}
              </option>
            </select>
          </div>
          <div class="p-field-row">
            <label>业务类型</label>
            <select v-model="draft.bizType" class="p-field-select" :disabled="formLocked">
              <option v-for="option in BIZ_TYPES" :key="option" :value="option">
                {{ option }}
              </option>
            </select>
          </div>
          <div class="p-field-row">
            <label>去向</label>
            <select v-model="draft.dest" class="p-field-select" :disabled="formLocked">
              <option v-for="option in DEST_OPTIONS" :key="option.value" :value="option.value">
                {{ option.label }}
              </option>
            </select>
          </div>
          <div class="p-field-row">
            <label>往来</label
            ><input v-model="draft.partyName" class="p-field-input" :readonly="formLocked" />
          </div>
          <div class="p-field-row">
            <label>项目</label
            ><input v-model="draft.projectName" class="p-field-input" :readonly="formLocked" />
          </div>
          <div class="p-field-row">
            <label>摘要</label
            ><input v-model="draft.summary" class="p-field-input" :readonly="formLocked" />
          </div>
          <div class="p-field-row">
            <label>物料</label
            ><input
              v-model="draft.materialName"
              class="p-field-input"
              placeholder="可留空"
              :readonly="formLocked"
            />
          </div>
          <div class="p-field-row">
            <label>数量 / 单位</label>
            <div class="p-field-value">
              <input
                v-model.number="draft.quantity"
                class="p-field-input"
                type="number"
                placeholder="数量"
                style="width: 84px"
                :readonly="formLocked"
              /><input
                v-model="draft.unit"
                class="p-field-input"
                placeholder="单位"
                style="width: 64px"
                :readonly="formLocked"
              />
            </div>
          </div>
          <div class="p-field-row">
            <label>备注</label
            ><textarea v-model="draft.note" class="p-field-area" :readonly="formLocked"></textarea>
          </div>
        </div>

        <div class="p-drawer-section">
          <h4>金额与结算</h4>
          <div class="p-field-row">
            <label>金额</label
            ><input
              class="p-field-input"
              type="number"
              step="0.01"
              :value="draft.amountCents / 100"
              :readonly="formLocked"
              @input="setDraftAmount"
            />
          </div>
          <div class="p-field-row">
            <label>调整</label
            ><input
              class="p-field-input"
              type="number"
              step="0.01"
              :value="draft.adjCents / 100"
              :readonly="formLocked"
              @input="setDraftAdj"
            />
          </div>
          <div class="p-field-row">
            <label>调整原因</label
            ><input v-model="draft.adjReason" class="p-field-input" :readonly="formLocked" />
          </div>
          <div class="p-field-row">
            <label>净额</label>
            <div class="p-field-value strong num is-readonly">
              <PIcon name="lock" :size="9" />{{ formatMoney(draft.netCents)
              }}<span class="p-hint">金额 − 调整</span>
            </div>
          </div>
          <div class="p-field-row">
            <label>已核销</label>
            <div class="p-field-value num is-readonly">
              <PIcon name="lock" :size="9" />{{ formatMoney(draft.settledCents) }}
            </div>
          </div>
          <div class="p-field-row">
            <label>未结</label>
            <div class="p-field-value strong num is-readonly">
              <PIcon name="lock" :size="9" />{{ formatMoney(draft.unsettledCents)
              }}<span class="p-hint">净额 − 已核销</span>
            </div>
          </div>
        </div>

        <div class="p-drawer-section">
          <h4>票据与归档</h4>
          <div class="p-field-row">
            <label>票据类型</label
            ><input v-model="draft.ticketType" class="p-field-input" :readonly="formLocked" />
          </div>
          <div class="p-field-row">
            <label>发票号</label
            ><input v-model="draft.invoiceNo" class="p-field-input" :readonly="formLocked" />
          </div>
          <div class="p-field-row">
            <label>开票日期</label
            ><input
              v-model="draft.invoiceDate"
              class="p-field-input"
              type="date"
              :disabled="formLocked"
            />
          </div>
          <div class="p-field-row">
            <label>归档名</label>
            <div class="p-field-value num is-readonly">
              <PIcon name="lock" :size="9" />{{ draft.archiveName || "—" }}
            </div>
          </div>
          <div class="p-field-row">
            <label>命名时间</label>
            <div class="p-field-value is-readonly">
              <PIcon name="lock" :size="9" />{{ draft.namedAt || "—" }}
            </div>
          </div>
          <div class="p-field-row">
            <label>页数</label>
            <div class="p-field-value is-readonly">{{ draft.pageCount }}</div>
          </div>
          <button
            class="p-inline-action"
            type="button"
            disabled
            title="服务端归档名接口尚未接入，暂不可用"
          >
            重算归档名（未接入）
          </button>
        </div>

        <div class="p-drawer-section">
          <h4>附件与 OCR</h4>
          <div class="p-field-row">
            <label>附件</label>
            <div class="p-field-value is-readonly">
              {{ draft.attachmentCount }} 个 · {{ draft.pageCount }} 页
            </div>
          </div>
          <div class="p-field-row">
            <label>OCR</label>
            <div class="p-field-value is-readonly">
              <span class="p-ai-chip"
                ><PIcon name="sparkles" :size="9" />{{ ocrLabel(draft.ocrStatus) }}</span
              >
            </div>
          </div>
          <div class="p-field-row">
            <label>主图</label>
            <div class="p-field-value is-readonly">
              <span class="p-attachment-line"
                ><span class="p-mini-page"></span>{{ draft.docNo }}.png</span
              >
            </div>
          </div>
        </div>

        <div class="p-drawer-section">
          <h4>来源与审计<span class="p-ro-badge">只读</span></h4>
          <div class="p-field-row">
            <label>来源</label>
            <div class="p-field-value is-readonly">
              {{ draft.source === "ocr" ? "OCR" : draft.source === "import" ? "导入" : "手工"
              }}<span v-if="draft.importBatchNo" class="muted"> · {{ draft.importBatchNo }}</span>
            </div>
          </div>
          <div class="p-field-row">
            <label>创建 / 更新</label>
            <div class="p-field-value num is-readonly">
              {{ draft.createdAt }} / {{ draft.updatedAt }}
            </div>
          </div>
          <div class="p-field-row">
            <label>记账凭证</label>
            <div class="p-field-value num is-readonly">
              <PIcon name="lock" :size="9" />{{ draft.journalNo || "未生成" }}
            </div>
          </div>
          <div class="p-field-row">
            <label>外部映射</label>
            <div class="p-field-value is-readonly">WPS record_id / KIS code</div>
          </div>
        </div>

        <div class="p-drawer-section">
          <h4>操作记录</h4>
          <div class="p-audit-line"><span>10-30 10:30</span><b>张三</b> 复核了单据</div>
          <div class="p-audit-line">
            <span>10-30 10:35</span><b>系统</b> 生成记账凭证 {{ draft.journalNo || "—" }}
          </div>
        </div>
      </div>

      <div class="p-drawer-foot">
        <button class="p-btn" type="button" @click="closeDetail">关闭</button>
        <button
          class="p-btn"
          type="button"
          :disabled="formLocked"
          :title="formLocked ? '已作废单据只读' : ''"
          @click="saveDraft"
        >
          保存
        </button>
        <button
          class="p-btn primary"
          type="button"
          :disabled="formLocked"
          :title="formLocked ? '已作废单据只读' : ''"
          @click="approveNext"
        >
          {{ draft.status === "draft" ? "复核并下一条" : "保存并下一条" }}
          <PIcon name="arrowRight" :size="12" />
        </button>
        <span class="p-foot-hint">{{ approveHint }}</span>
        <span class="kbd">⌘↵</span>
      </div>
    </aside>
  </div>
</template>

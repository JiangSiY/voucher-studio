<script setup lang="ts">
/**
 * 台账字段面板（Center v0.26）：把「这张凭证怎么入账」说清楚的那一组字段。
 *
 * 为什么单独成面板而不塞进「凭证字段」：
 * - 凭证字段是**档案层**（摘要/日期/金额/对方/备注），任何一张图都要填；
 * - 台账字段是**入账层**（单据类型/分类/账户/项目/票据/来源单据号），
 *   只有要对账、出分录、回写台账时才必须齐。两层混在一起，用户会以为每张都要填满。
 *
 * 面板职责：
 * 1. 编辑 + 保存 `voucher_ext`；
 * 2. 实时显示**还缺什么**（后端 `missingRequired` 同口径）；
 * 3. 显示归档名预览，并允许一键按台账公式改名（落盘 + 写库）。
 */
import { computed, onMounted, ref, watch } from "vue";
import { api, type BizDetail, type CategoryMap, type DocKindOption } from "../../api/client";
import { docKindLabel } from "../../composables/docKind";
import {
  ACCOUNT_KEYS,
  DOC_TYPES,
  EMPTY_BIZ_FIELDS,
  type BizFields,
} from "../../composables/bizFields";
import { toast, toastError } from "../../stores/toast";

const props = defineProps<{
  voucherId: number;
  /** 紧凑布局（与编辑器一致） */
  dense?: boolean;
}>();

const emit = defineEmits<{
  /** 字段或归档名变动（宿主刷新详情/列表） */
  changed: [];
}>();

const loading = ref(true);
const saving = ref(false);
const renaming = ref(false);
const detail = ref<BizDetail | null>(null);
const form = ref<BizFields>({ ...EMPTY_BIZ_FIELDS });
const categories = ref<string[]>([]);
/** 七类展示名（服务端 `doc_kind_list`）；取不到时按「未分类」渲染 */
const kinds = ref<DocKindOption[]>([]);
const open = ref(false);

const TICKET_TYPES = ["增值税专票", "增值税普票", "收据", "无票"];

const missing = computed(() => detail.value?.missing ?? []);
const ready = computed(() => missing.value.length === 0);
/**
 * 给人看的归档名一行（2026-11-25 验收反馈）：
 * 后端 `archiveError` 是排障原文（如「无效操作: 单据类型「」没有对应的归档名公式」），
 * 不该直接怼给用户——收起状态下单独显示「归档名：…」，算不出来时给下一步该做什么。
 * 原文不丢：放到 `title` 与后端原因行里，排障时仍能看到。
 */
const archiveText = computed(() => {
  if (loading.value) return "读取中…";
  if (!detail.value) return "";
  if (detail.value.archiveName) return detail.value.archiveName;
  if (!form.value.docType) return "先选单据类型，才能按台账公式算出归档名";
  if (detail.value.archiveError) return "当前单据类型还算不出归档名";
  return "还不能算：字段没填全";
});
/**
 * 七类单据标签：doc_kind 由后端从 `doc_type` 派生（空串 = 未分类）。
 * 前端**不做**「仓库 → 应付」这类映射——旧「仓库」在后端没有对应类，一律显示未分类。
 */
const kindLabel = computed(() => {
  const code = detail.value?.docKind ?? "";
  if (!code) return "未分类";
  return docKindLabel(code, kinds.value);
});
const isWarehouse = computed(() => form.value.docType === "仓库");
const isMeter = computed(() => form.value.docType === "电费");
const needsInvoice = computed(() => form.value.ticketType === "增值税专票");

/** 后端按「日期/金额/对方」判定必填，这里的对方可能写在凭证档案层，不在本面板 */
async function load() {
  loading.value = true;
  try {
    detail.value = await api.getBizFields(props.voucherId);
    form.value = { ...detail.value.fields };
  } catch (e) {
    toastError(e);
  } finally {
    loading.value = false;
  }
}

async function loadKinds() {
  const call = api.docKindList;
  if (typeof call !== "function") return;
  try {
    kinds.value = (await call()).kinds;
  } catch {
    kinds.value = [];
  }
}

async function loadCategories() {
  try {
    const maps: CategoryMap[] = await api.glListCategoryMaps();
    categories.value = maps.map((m) => m.category);
  } catch {
    // 分类候选只是辅助，失败时退化成自由输入
  }
}

async function save() {
  if (saving.value) return;
  saving.value = true;
  try {
    detail.value = await api.saveBizFields(props.voucherId, form.value);
    form.value = { ...detail.value.fields };
    toast.success(
      detail.value.missing.length
        ? `已保存，还缺：${detail.value.missing.join("、")}`
        : "台账字段已保存，必填项齐全",
    );
    emit("changed");
  } catch (e) {
    toastError(e);
  } finally {
    saving.value = false;
  }
}

async function rename() {
  if (renaming.value) return;
  renaming.value = true;
  try {
    const r = await api.applyArchiveName(props.voucherId);
    const changed = r.files.filter((f) => f.oldName !== f.newName);
    toast.success(
      changed.length
        ? `已改名 ${changed.length} 个文件：${changed[0].newName}`
        : "文件已是目标名字，无需改名",
    );
    await load();
    emit("changed");
  } catch (e) {
    toastError(e);
  } finally {
    renaming.value = false;
  }
}

onMounted(() => {
  void load();
  void loadCategories();
  void loadKinds();
});

watch(
  () => props.voucherId,
  () => void load(),
);
</script>

<template>
  <div class="fluent-panel">
    <div class="fluent-panel-header">
      <h3>
        台账字段
        <span class="lf-badge lf-badge-kind" data-doc-kind>{{ kindLabel }}</span>
        <span v-if="!loading && !ready" class="lf-badge">{{ missing.length }} 项待补</span>
        <span v-else-if="!loading" class="lf-badge lf-badge-ok">已齐</span>
      </h3>
      <button class="lf-toggle" type="button" @click="open = !open">
        {{ open ? "收起" : "展开" }}
      </button>
    </div>
    <!-- 收起时也把归档名露出来：验收时「看不到附件名预览」就是被折叠藏住了 -->
    <p
      v-if="!open && !loading"
      class="lf-hint lf-archive-line"
      data-archive-summary
      :title="detail?.archiveError || '按台账公式算出的附件归档名'"
    >
      归档名：{{ archiveText }}
    </p>
    <div v-if="open" class="fluent-panel-body">
      <p v-if="loading" class="lf-hint">读取中…</p>
      <template v-else>
        <!-- 必填闸门：字段名由后端 `missing` 直接给出（不前端另算一套），一次列全 -->
        <p v-if="missing.length" class="lf-hint lf-missing" data-missing>
          还缺：{{ missing.join("、") }}
        </p>
        <div class="lf-grid" :class="{ dense }">
          <label class="lf-field">
            <span class="lf-label">单据类型</span>
            <select v-model="form.docType" class="input">
              <option value="">（未填）</option>
              <option v-for="t in DOC_TYPES" :key="t" :value="t">{{ t }}</option>
            </select>
          </label>
          <label class="lf-field">
            <span class="lf-label">分类</span>
            <input
              v-model="form.category"
              class="input"
              list="lf-categories"
              placeholder="如：施工外包"
            />
            <datalist id="lf-categories">
              <option v-for="c in categories" :key="c" :value="c" />
            </datalist>
          </label>
          <label class="lf-field">
            <span class="lf-label">结算账户</span>
            <select v-model="form.account" class="input">
              <option value="">（未填）</option>
              <option v-for="k in ACCOUNT_KEYS" :key="k" :value="k">{{ k }}</option>
            </select>
          </label>
          <label class="lf-field">
            <span class="lf-label">项目名称</span>
            <input v-model="form.projectName" class="input" placeholder="如：张帅-585kW-自投电站" />
          </label>
          <label class="lf-field">
            <span class="lf-label">票据类型</span>
            <select v-model="form.ticketType" class="input">
              <option value="">（无票/未填）</option>
              <option v-for="t in TICKET_TYPES" :key="t" :value="t">{{ t }}</option>
            </select>
          </label>
          <label class="lf-field">
            <span class="lf-label">
              发票号
              <span v-if="needsInvoice" class="lf-req">必填</span>
            </span>
            <input
              v-model="form.invoiceNo"
              class="input"
              :disabled="form.ticketType === '无票'"
              placeholder="专票必须填"
            />
          </label>
          <label class="lf-field">
            <span class="lf-label">
              来源单据号
              <span class="lf-req">归档名必填</span>
            </span>
            <input v-model="form.sourceDocRef" class="input" placeholder="V5 单据号 / 流水序号" />
          </label>
          <label v-if="isWarehouse" class="lf-field">
            <span class="lf-label">
              物料名称
              <span class="lf-req">仓库单必填</span>
            </span>
            <input v-model="form.materialName" class="input" />
          </label>
          <label v-if="isMeter" class="lf-field">
            <span class="lf-label">电表编号</span>
            <input
              v-model="form.meterNo"
              class="input"
              placeholder="如：表A-01（V5「5 电表」表号）"
            />
          </label>
          <label v-if="isMeter" class="lf-field">
            <span class="lf-label">
              电费月度
              <span class="lf-req">电费单必填</span>
            </span>
            <input v-model="form.meterMonth" class="input" type="month" placeholder="2026-10" />
          </label>
        </div>

        <div class="lf-row">
          <span class="lf-label">还缺</span>
          <span v-if="ready" class="lf-ok">必填项已齐全，可以复核</span>
          <span v-else class="lf-missing">{{ missing.join("、") }}</span>
        </div>

        <div class="lf-row">
          <span class="lf-label">归档名</span>
          <code class="lf-archive" :title="detail?.archiveError || ''">{{ archiveText }}</code>
          <button
            class="btn"
            type="button"
            :disabled="renaming || !detail?.archiveName"
            :title="detail?.archiveError || '按台账公式给附件改名'"
            @click="rename()"
          >
            {{ renaming ? "改名中…" : "按台账改名" }}
          </button>
        </div>
        <!-- 后端原文只在有错时作为次要说明出现，不抢主行 -->
        <p v-if="detail?.archiveError && !detail?.archiveName" class="lf-hint" data-archive-error>
          后端原因：{{ detail.archiveError }}
        </p>

        <div class="lf-ops">
          <button class="btn" type="button" :disabled="loading" @click="load()">还原</button>
          <button class="btn btn-primary" type="button" :disabled="saving" @click="save()">
            {{ saving ? "保存中…" : "保存台账字段" }}
          </button>
        </div>
      </template>
    </div>
  </div>
</template>

<style scoped>
.lf-badge {
  margin-left: 8px;
  padding: 1px 8px;
  border-radius: 999px;
  font-size: var(--fs-caption);
  font-weight: 500;
  background: var(--warning-soft);
  color: var(--warning);
}
.lf-badge-ok {
  background: var(--success-soft);
  color: var(--success);
}
/* 七类单据标签：中性色，不抢「N 项待补」的警示色 */
.lf-badge-kind {
  background: var(--bg-card);
  color: var(--text-2);
  border: 1px solid var(--stroke);
}
.lf-missing {
  color: var(--warning);
}
.lf-toggle {
  border: none;
  background: none;
  color: var(--text-2);
  cursor: pointer;
  font-size: var(--fs-caption);
}
.lf-grid {
  display: grid;
  grid-template-columns: repeat(2, minmax(0, 1fr));
  gap: 10px 16px;
}
.lf-grid.dense {
  grid-template-columns: minmax(0, 1fr);
}
.lf-field {
  display: flex;
  flex-direction: column;
  gap: 4px;
}
.lf-label {
  font-size: var(--fs-caption);
  color: var(--text-2);
}
.lf-req {
  margin-left: 6px;
  font-size: var(--fs-caption);
  color: var(--danger);
}
.lf-hint {
  color: var(--text-2);
  font-size: var(--fs-caption);
}
.lf-row {
  display: flex;
  align-items: center;
  gap: 10px;
  margin-top: 10px;
  flex-wrap: wrap;
}
.lf-missing {
  color: var(--danger);
  font-size: var(--fs-caption);
}
.lf-ok {
  color: var(--success);
  font-size: var(--fs-caption);
}
.lf-archive {
  padding: 2px 8px;
  border-radius: var(--radius-small);
  background: var(--bg-card-sunken);
  font-size: var(--fs-caption);
}
/* 收起态也要露归档名：紧贴面板头，不占额外高度 */
.lf-archive-line {
  margin: 0;
  padding: 0 12px 8px;
}
.lf-ops {
  display: flex;
  justify-content: flex-end;
  gap: 8px;
  margin-top: 12px;
}
</style>

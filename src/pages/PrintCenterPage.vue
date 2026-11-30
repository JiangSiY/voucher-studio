<script setup lang="ts">
/**
 * 打印中心（对应 UI 方案页面二 + 页面三）：
 * 左侧选凭证 + 打印选项，右侧实时预览，生成 PDF（Rust 后端 printpdf，A4、中文、省墨）。
 * 一图一凭证的默认导出形态：「按天分组」——每天一份凭证日报（汇总表 + 图片附录）。
 */
import { computed, onMounted, onUnmounted, ref, watch } from "vue";
import { safeListen, type UnlistenFn } from "../composables/safeListen";
import { assetUrl } from "../api/asset";
import { pickCandidate } from "../composables/useAttachmentFallback";
import {
  api,
  errMsg,
  type AlbumBuildInput,
  type AlbumBuilt,
  type AlbumImageQuality,
  type AlbumPlan,
  type AlbumSections,
  type ExportBatch,
  type Voucher,
  type VoucherQuery,
  type VoucherStatus,
  type VoucherThumb,
} from "../api/client";
import EmptyState from "../components/EmptyState.vue";
import FluentIcon from "../components/FluentIcon.vue";
import { STATUS_META, fmtAmount } from "../composables/format";
import { useConfigStore } from "../stores/config";
import { useTaskStore } from "../stores/tasks";
import { toast, toastError } from "../stores/toast";

const configStore = useConfigStore();

const vouchers = ref<Voucher[]>([]);
const selected = ref<Set<number>>(new Set());
const thumbs = ref<Record<number, VoucherThumb>>({});

const title = ref("凭证整理单");
const includeImages = ref(true);
/** v0.22 批次③：相关凭证清单页——**默认带**（用户选择），单次导出可关 */
const includeLinks = ref(true);
/** v0.10：导出格式（PDF 保留原有按天/合并两形态；Excel/CSV 走表格式导出） */
const exportFormat = ref<"pdf" | "xlsx" | "csv">("pdf");

// ---------- 筛选器（日期区间 / 状态多选 / 有无附件 / 是否已导出 + 既有收支方向） ----------
// 批四-B：四类筛选**一律下发后端**（`VoucherQuery`），本页不再对 items 做任何二次过滤。
// 前端过滤会让「显示条数」「服务端 total」「导出条数」三者对不上——挂账 #87 的根因，
// 也是「导出后条数与列表总数一致」这条验收的唯一实现方式。
const filterDateFrom = ref("");
const filterDateTo = ref("");
/** 状态**多选**（空数组 = 全部状态） */
const filterStatuses = ref<VoucherStatus[]>([]);
const filterAttachment = ref<"" | "has" | "no_image">("");
const filterExported = ref<"" | "never" | "any">("");
const filterDirection = ref("");

/** 服务端算出的「当前筛选共几张」——不是本页 items 数，也不是载入条数 */
const expectedTotal = ref(0);

const STATUS_OPTIONS: { value: VoucherStatus; label: string }[] = [
  { value: "draft", label: "草稿" },
  { value: "reviewed", label: "已复核" },
  { value: "exported", label: "已导出" },
  { value: "archived", label: "已归档" },
];

/** 切换一个状态的勾选（多选为「或」） */
function toggleStatus(value: VoucherStatus) {
  const list = filterStatuses.value;
  filterStatuses.value = list.includes(value) ? list.filter((s) => s !== value) : [...list, value];
}

/**
 * 当前筛选条件（分页参数由调用方覆盖）。列表与导出**共用这一份**：
 * 导出时 `voucherIds` 与它求交（服务端 t45 `resolve_filtered_ids`），所以筛选是安全边界。
 */
function filterQuery(page = 1, pageSize = 200): VoucherQuery {
  const q: VoucherQuery = { page, pageSize, statuses: [...filterStatuses.value] };
  if (filterDateFrom.value) q.dateFrom = filterDateFrom.value;
  if (filterDateTo.value) q.dateTo = filterDateTo.value;
  if (filterAttachment.value === "has") q.hasAttachment = true;
  if (filterAttachment.value === "no_image") q.noImage = true;
  if (filterExported.value) q.exported = filterExported.value;
  if (filterDirection.value === "none") q.directionNone = true;
  else if (filterDirection.value) q.tags = [filterDirection.value];
  return q;
}

/** 已加载的候选（= 服务端按当前筛选返回的全部结果；名字保留，避免模板大改） */
/** 渲染上限（2026-09-23 审计 B16）：打印中心原先把**全部**筛选结果渲染成 <tr>，
 *  上万条时 WKWebView 会卡死数秒。只限制预览渲染行数，导出仍走全量。 */
const RENDER_CAP = 200;
const visibleRows = computed(() => filteredVouchers.value.slice(0, RENDER_CAP));
const truncated = computed(() => Math.max(0, filteredVouchers.value.length - RENDER_CAP));

/** 批四-B 起这里只是服务端结果本身（不再 `.filter(...)`）：条数以 expectedTotal 为准 */
const filteredVouchers = computed(() => vouchers.value);

/** 全选当前筛选结果；未筛选时全选全部 */
function selectAll() {
  const list = filteredVouchers.value;
  selected.value = new Set(list.map((v) => v.id));
}

/** 取消全选 */
function selectNone() {
  selected.value = new Set();
}

/** 反选（仅在筛选结果内反选，不在筛选外的保持不变） */
function invertSelection() {
  const list = filteredVouchers.value;
  for (const v of list) {
    if (selected.value.has(v.id)) selected.value.delete(v.id);
    else selected.value.add(v.id);
  }
}

/** 清空筛选 */
function clearFilters() {
  filterDateFrom.value = "";
  filterDateTo.value = "";
  filterStatuses.value = [];
  filterAttachment.value = "";
  filterExported.value = "";
  filterDirection.value = "";
}

/** 筛选一变就向服务端重取列表与条数（选中项保留，导出按「选中 ∩ 筛选」求交） */
watch(
  [
    filterDateFrom,
    filterDateTo,
    () => filterStatuses.value.join(","),
    filterAttachment,
    filterExported,
    filterDirection,
  ],
  () => void loadVouchers(),
);

const taskStore = useTaskStore();
const busy = ref(false);
const lastBatches = ref<ExportBatch[]>([]);

/** 生成按钮文案（格式 × 按天/合并） */
const generateLabel = computed(() => {
  if (busy.value) return "生成中…";
  if (exportFormat.value === "xlsx") return "导出 Excel";
  if (exportFormat.value === "csv") return "导出 CSV";
  return "生成凭证日报";
});

/** 只刷新可选凭证列表（不动用户已调整的打印选项） */
async function loadVouchers() {
  try {
    // 分页拉全：只取首页会漏掉第 100 张以后的凭证，导致无法勾选打印。
    // 批四-B：每页都带同一份服务端筛选；`total` 由服务端算，本页不再数数。
    const base = filterQuery();
    const all: Voucher[] = [];
    const allThumbs: Record<number, VoucherThumb> = {};
    let page = 1;
    let total = 0;
    for (;;) {
      const result = await api.listVouchers({ ...base, page, pageSize: 200 });
      total = result.total;
      all.push(...result.items);
      Object.assign(allThumbs, result.thumbs ?? {});
      if (all.length >= total || result.items.length === 0) break;
      page++;
    }
    vouchers.value = all;
    thumbs.value = allThumbs;
    expectedTotal.value = total;
    // 筛选变紧后，已选但已不在筛选结果里的 id 要摘掉——否则顶部「已选 N」会虚高，
    // 而真正导出的又是交集，用户看到的两处数字对不上。
    const ids = new Set(all.map((v) => v.id));
    for (const id of [...selected.value]) if (!ids.has(id)) selected.value.delete(id);
  } catch (e) {
    toastError(e);
  }
}

// ---------- D-9：图片附录预览（与 PDF 附录取图同规则） ----------

/** 选中凭证的附录缩略图行（key = voucher.id，与 PDF 附录顺序一致：预览列表已按日期序） */
const previewThumbRows = computed(() =>
  previewVouchers.value
    .map((v) => ({ voucher: v, thumb: thumbs.value[v.id] }))
    .filter((r): r is { voucher: Voucher; thumb: VoucherThumb } => r.thumb != null),
);

/**
 * D-9：缩略图 URL——与 Rust 端 export::pdf_image_abs 同规则：
 * 扫描件用增强版（5 步矫正后更清晰可印），截图/未识别用原图（截图增强版仅 OCR 用）。
 * 预览即所见即所得，用户在预览里看到的图就是 PDF 附录里印出来的图。
 */
/** 选择列表的缩略图（比 PDF 附录简单：直接取首附件，缺失走占位） */
function rowThumbUrl(v: Voucher): string | null {
  const t = thumbs.value[v.id];
  if (!t) return null;
  const abs = pickCandidate(t, 0);
  return abs ? assetUrl(abs) : null;
}

function appendixThumbUrl(t: VoucherThumb): string {
  // 地址用后端拼好的绝对路径（不要在前端拼分隔符）
  const abs = t.fileAbs;
  return abs ? assetUrl(abs) : "";
}

async function load() {
  await loadVouchers();

  // 打印选项默认值来自设置（config.print），而非硬编码
  const p = configStore.config?.print;
  if (p) {
    title.value = p.title || "凭证整理单";
    includeImages.value = p.includeImages;
  }
}

function toggle(id: number) {
  if (selected.value.has(id)) selected.value.delete(id);
  else selected.value.add(id);
}

const previewVouchers = computed(() => vouchers.value.filter((v) => selected.value.has(v.id)));

async function generate() {
  if (!selected.value.size) {
    toast.warning(exportFormat.value === "pdf" ? "请先勾选要打印的凭证" : "请先勾选要导出的凭证");
    return;
  }
  busy.value = true;
  // 长任务进全局任务中心：生成期间可以换页，回来还看得见进度与「打开文件」
  const stopLabel =
    exportFormat.value === "pdf" ? "PDF" : exportFormat.value === "xlsx" ? "Excel" : "CSV";
  const taskId = taskStore.start("export", `生成${stopLabel}（${selected.value.size} 张凭证）`);
  try {
    // v0.10：表格式导出（Excel / CSV）——列：凭证号/日期/摘要/对方/金额/状态/收支方向/备注 + 合计行
    if (exportFormat.value !== "pdf") {
      const batch = await api.exportTable([...selected.value], exportFormat.value, filterQuery());
      taskStore.finish(taskId, {
        detail: `${batch.batchNo} · ${batch.voucherCount} 张凭证`,
        action: { label: "打开文件", onClick: () => void api.openPath(batch.pdfPath) },
      });
      lastBatches.value = [batch];
      toast.success(
        `已导出 ${exportFormat.value === "xlsx" ? "Excel" : "CSV"}：${batch.batchNo}（${batch.voucherCount} 张凭证）`,
        {
          label: "打开文件",
          onClick: () => void api.openPath(batch.pdfPath),
        },
      );
      return;
    }
    // v0.8：dailyTemplate 走全局打印设置（SettingsPage 可切 archive/compact）
    const options = {
      title: title.value,
      includeImages: includeImages.value,
      includeLinks: includeLinks.value,
      dailyTemplate: configStore.config?.print.dailyTemplate ?? "compact",
    };

    const batches = await api.exportPdfDaily([...selected.value], options, filterQuery());
    lastBatches.value = batches;
    taskStore.finish(taskId, {
      detail: `按 ${batches.length} 天生成 ${batches.length} 份日报`,
      action: batches.length ? { label: "打开文件", onClick: () => void openLastPdf() } : undefined,
    });
    toast.success(
      batches.length === 1
        ? `凭证日报已生成：${batches[0].batchNo}（${batches[0].voucherCount} 张凭证）`
        : `已按 ${batches.length} 天生成 ${batches.length} 份凭证日报（合计 ${batches.reduce((n, b) => n + b.voucherCount, 0)} 张凭证）`,
    );
  } catch (e) {
    taskStore.fail(taskId, errMsg(e));
    toastError(e);
  } finally {
    busy.value = false;
  }
}

/** v0.26 M3：汇总册（图片册 / 发票册 / PDF 合并） */
async function makePack(kind: "image" | "invoice" | "pdf") {
  if (!selected.value.size) {
    toast.warning("请先勾选要汇总的凭证");
    return;
  }
  if (busy.value) return;
  busy.value = true;
  const label = kind === "image" ? "图片册" : kind === "invoice" ? "发票册" : "PDF 合并";
  const taskId = taskStore.start("export", `生成${label}（${selected.value.size} 张凭证）`);
  try {
    const r = await api.packBuild([...selected.value], kind);
    const detail =
      r.skipped > 0
        ? `${r.vouchers} 张入册 · ${r.skipped} 张没有可用附件已跳过`
        : `${r.vouchers} 张入册${r.pages ? ` · 共 ${r.pages} 页` : ""}`;
    taskStore.finish(taskId, {
      detail,
      action: { label: "打开文件", onClick: () => void api.openPath(r.path) },
    });
    toast.success(`${label}已生成：${detail}`, {
      label: "打开文件",
      onClick: () => void api.openPath(r.path),
    });
  } catch (e) {
    taskStore.fail(taskId, errMsg(e));
    toastError(e);
  } finally {
    busy.value = false;
  }
}

async function openLastPdf() {
  try {
    await Promise.all(lastBatches.value.map((b) => api.openPath(b.pdfPath)));
  } catch (e) {
    toastError(e);
  }
}

// ---------- P7a 按月中册：先算页数体积，再生成 ----------
// 本区**不自己算**页数或体积：`album_plan` 回来的 totalPages / estimatedBytes /
// voucherCount / attachmentCount / 四段页区间全部原样显示，前端只做「字节 → KB/MB」的
// 单位换算（与「分 → 元」同性质）。文件名由后端按月固定，所以「会覆盖」必须常驻在按钮旁。

function currentMonth(): string {
  const d = new Date();
  return `${d.getFullYear()}-${String(d.getMonth() + 1).padStart(2, "0")}`;
}

/** 体积按人话显示（后端给字节）：<1MB 用 KB，≥1MB 用 MB 一位小数，不显示原始字节数 */
function fmtVolume(bytes: number): string {
  if (bytes < 1024 * 1024) return `${Math.round(bytes / 1024)} KB`;
  return `${(bytes / (1024 * 1024)).toFixed(1)} MB`;
}

/** 耗时：后端给毫秒，十几秒的册子按秒读更顺 */
function fmtElapsed(ms: number): string {
  return ms < 1000 ? `${ms} 毫秒` : `${(ms / 1000).toFixed(1)} 秒`;
}

const albumMonth = ref(currentMonth());
const albumSections = ref<AlbumSections>({
  cover: true,
  summary: true,
  detail: true,
  attachment: true,
});
const albumPerPage = ref<4 | 9>(4);
const albumQuality = ref<AlbumImageQuality>("shrink");
const albumPlan = ref<AlbumPlan | null>(null);
const albumBuilt = ref<AlbumBuilt | null>(null);
const albumPlanning = ref(false);
const albumBuilding = ref(false);
/** 后端原文，不rewrite 成「操作失败」 */
const albumError = ref("");

const ALBUM_SECTION_LABEL: { key: keyof AlbumSections; label: string }[] = [
  { key: "cover", label: "封面" },
  { key: "summary", label: "月汇总表" },
  { key: "detail", label: "凭证明细表" },
  { key: "attachment", label: "附件页" },
];

const albumSpec = computed<AlbumBuildInput>(() => ({
  month: albumMonth.value,
  sections: { ...albumSections.value },
  attachmentPerPage: albumPerPage.value,
  imageQuality: albumQuality.value,
}));

/** 月份形状：浏览器月控件给的就是 YYYY-MM，手输也在这里拦一道 */
const albumMonthOk = computed(() => /^\d{4}-(0[1-9]|1[0-2])$/.test(albumMonth.value));
const albumSectionsOff = computed(() => !Object.values(albumSections.value).some(Boolean));
const albumBusy = computed(() => albumPlanning.value || albumBuilding.value);
const albumCanPlan = computed(
  () => albumMonthOk.value && !albumSectionsOff.value && !albumBusy.value,
);
/** 空月：算出来 0 张凭证——不拦生成，但按钮旁要说明只会出一页封面 */
const albumEmptyMonth = computed(() => albumPlan.value?.voucherCount === 0);

// 参数一改，上一份「算一下」就作废：否则用户会拿 A 参数的页数去生成 B 参数的册子
watch(albumSpec, () => {
  albumPlan.value = null;
  albumBuilt.value = null;
  albumError.value = "";
});

async function planAlbum() {
  if (!albumCanPlan.value) return;
  albumError.value = "";
  albumBuilt.value = null;
  albumPlanning.value = true;
  try {
    albumPlan.value = await api.albumPlan(albumSpec.value);
  } catch (e) {
    albumPlan.value = null;
    albumError.value = errMsg(e);
  } finally {
    albumPlanning.value = false;
  }
}

async function buildAlbum() {
  if (albumBuilding.value) return;
  albumError.value = "";
  albumBuilding.value = true;
  try {
    albumBuilt.value = await api.albumBuild(albumSpec.value);
  } catch (e) {
    albumError.value = errMsg(e);
  } finally {
    albumBuilding.value = false;
  }
}

// 停留本页期间拖放入库的新凭证，需出现在左侧可选列表（不重置打印选项）
let unlistenImportDone: UnlistenFn | null = null;

onMounted(async () => {
  load();
  // 别处导入完成后刷新候选（服务端当前只广播 progress/backup:*，事件接上即生效）
  unlistenImportDone = await safeListen("import:done", () => loadVouchers());
});

onUnmounted(() => {
  unlistenImportDone?.();
});
</script>

<template>
  <div class="print-page">
    <!-- 顶部操作条（v0.18）：一眼看到"选了几张 / 导出什么格式 / 去哪导出" -->
    <div class="action-bar">
      <div class="segmented" role="tablist">
        <button
          id="print-tab-pdf"
          class="seg-item"
          role="tab"
          aria-controls="print-panel"
          :aria-selected="exportFormat === 'pdf'"
          :class="{ active: exportFormat === 'pdf' }"
          @click="exportFormat = 'pdf'"
        >
          PDF（打印归档）
        </button>
        <button
          id="print-tab-xlsx"
          class="seg-item"
          role="tab"
          aria-controls="print-panel"
          :aria-selected="exportFormat === 'xlsx'"
          :class="{ active: exportFormat === 'xlsx' }"
          @click="exportFormat = 'xlsx'"
        >
          Excel
        </button>
        <button
          id="print-tab-csv"
          class="seg-item"
          role="tab"
          aria-controls="print-panel"
          :aria-selected="exportFormat === 'csv'"
          :class="{ active: exportFormat === 'csv' }"
          @click="exportFormat = 'csv'"
        >
          CSV
        </button>
      </div>
      <span class="scope"
        >已选 {{ selected.size }} 张 · 筛选出 {{ expectedTotal }} 张（服务端）· 已载入
        {{ filteredVouchers.length }} 张</span
      >
      <span class="flex-1"></span>
      <!-- 「全选筛选结果」只在**确实没有可选项**时禁用：
           此前用 !selected.size 判断，导致"一张都没勾"时无法一键全选，
           必须先手动勾一张（资料库页早已是"未选→显示全选"的写法，两页口径曾相反）。 -->
      <button class="btn" :disabled="!filteredVouchers.length || busy" @click="selectAll">
        全选筛选结果
      </button>
      <button class="btn" :disabled="!selected.size" @click="selectNone">清空</button>
      <span class="pack-group" role="group" aria-label="汇总册">
        <button
          class="btn"
          :disabled="!selected.size || busy"
          title="每张凭证一页：原图 + 名称 + 信息，末尾附清单"
          @click="makePack('image')"
        >
          图片册
        </button>
        <button
          class="btn"
          :disabled="!selected.size || busy"
          title="只收填了票据类型的凭证：发票字段在上、票面在下，末尾附清单"
          @click="makePack('invoice')"
        >
          发票册
        </button>
        <button
          class="btn"
          :disabled="!selected.size || busy"
          title="把 PDF 附件按顺序并成一份，末尾附清单"
          @click="makePack('pdf')"
        >
          PDF 合并
        </button>
      </span>
      <button class="btn btn-primary" :disabled="!selected.size || busy" @click="generate()">
        <FluentIcon v-if="!busy" name="print" :size="16" /> {{ generateLabel }}
      </button>
    </div>

    <!-- P7a 按月中册：先「算一下」看页数与体积，再「生成」——与上面逐日打印互不影响 -->
    <section class="album-panel" data-album>
      <div class="album-head">
        <h3 class="album-title">按月中册</h3>
        <p class="album-sub">
          把整月装订成一本：封面 → 月汇总表 → 凭证明细表 →
          附件页。先「算一下」看清页数与体积，再点「生成」。
        </p>
      </div>

      <div class="album-controls">
        <label class="album-field">
          <span class="album-label">月份</span>
          <input
            v-model="albumMonth"
            class="input"
            type="month"
            data-album-month
            :disabled="albumBusy"
          />
        </label>

        <div class="album-field">
          <span class="album-label">包含什么</span>
          <div class="album-checks">
            <label v-for="s in ALBUM_SECTION_LABEL" :key="s.key" class="album-check">
              <input
                v-model="albumSections[s.key]"
                type="checkbox"
                :data-album-section="s.key"
                :disabled="albumBusy"
              />
              <span>{{ s.label }}</span>
            </label>
          </div>
        </div>

        <div class="album-field">
          <span class="album-label">附件每页</span>
          <div class="album-radios">
            <label class="album-check">
              <input
                v-model="albumPerPage"
                type="radio"
                :value="4"
                data-album-perpage="4"
                :disabled="albumBusy"
              />
              <span>4 张（2×2）</span>
            </label>
            <label class="album-check">
              <input
                v-model="albumPerPage"
                type="radio"
                :value="9"
                data-album-perpage="9"
                :disabled="albumBusy"
              />
              <span>9 张（3×3）</span>
            </label>
          </div>
        </div>

        <div class="album-field">
          <span class="album-label">图片质量</span>
          <div class="album-radios">
            <label class="album-check">
              <input
                v-model="albumQuality"
                type="radio"
                value="shrink"
                data-album-quality="shrink"
                :disabled="albumBusy"
              />
              <span>压缩（长边 1600，推荐）</span>
            </label>
            <label class="album-check">
              <input
                v-model="albumQuality"
                type="radio"
                value="original"
                data-album-quality="original"
                :disabled="albumBusy"
              />
              <span>原图（文件大很多）</span>
            </label>
          </div>
        </div>
      </div>

      <div class="album-ops">
        <button
          class="btn"
          type="button"
          data-album-plan
          :disabled="!albumCanPlan"
          @click="planAlbum"
        >
          {{ albumPlanning ? "算一下…" : "算一下" }}
        </button>
        <button
          class="btn btn-primary"
          type="button"
          data-album-build
          :disabled="!albumPlan || albumBuilding"
          :title="albumPlan ? '' : '先点「算一下」看页数与体积'"
          @click="buildAlbum"
        >
          {{ albumBuilding ? "正在生成，请稍候…" : "生成" }}
        </button>
        <!-- 后端按月固定文件名（album-YYYY-MM.pdf），覆盖是现状——这句必须一直在按钮旁 -->
        <span class="album-note" data-album-overwrite>
          同月再生成会覆盖上一本（文件名固定为 album-{{ albumMonth }}.pdf）
        </span>
        <!--
          空月不拦（有人就是要一张封面存档），但十几秒换一页纸得在点生成之前就知道；
          提示常驻在按钮旁，不放结果区底部，也不用 toast（一闪就没了）
        -->
        <span v-if="albumEmptyMonth" class="album-empty-month" data-album-empty-month>
          该月没有凭证，生成只会得到封面一页
        </span>
      </div>

      <p v-if="albumSectionsOff" class="album-warn" data-album-empty>
        四段至少要选一段：全不选的话这本册子没有任何内容。
      </p>
      <p v-else-if="!albumMonthOk" class="album-warn">月份请按 YYYY-MM 选（如 2026-11）。</p>

      <p v-if="albumPlan" class="album-estimate" data-album-estimate>
        预计 {{ albumPlan.totalPages }} 页 · 约 {{ fmtVolume(albumPlan.estimatedBytes) }} · 凭证
        {{ albumPlan.voucherCount }} 张 / 附件 {{ albumPlan.attachmentCount }} 张
      </p>

      <div v-if="albumBuilt" class="album-built" data-album-built>
        <div class="album-built-row">
          <span class="album-built-key">保存位置</span>
          <span class="album-built-val album-mono">{{ albumBuilt.path }}</span>
        </div>
        <div class="album-built-row">
          <span class="album-built-key">总页数</span>
          <span class="album-built-val">{{ albumBuilt.totalPages }} 页</span>
          <span class="album-built-key">实际体积</span>
          <span class="album-built-val">{{ fmtVolume(albumBuilt.bytes) }}</span>
          <span class="album-built-key">耗时</span>
          <span class="album-built-val">{{ fmtElapsed(albumBuilt.elapsedMs) }}</span>
        </div>
      </div>

      <p v-if="albumBuilding" class="album-note" data-album-building>
        正在生成，请稍候…（一本十几秒，别关页面）
      </p>
      <p v-if="albumError" class="album-error" data-album-error>{{ albumError }}</p>
    </section>

    <div
      class="print-split"
      id="print-panel"
      role="tabpanel"
      :aria-labelledby="`print-tab-${exportFormat}`"
    >
      <!-- 左：选择 + 选项 -->
      <div>
        <div class="fluent-panel">
          <div class="fluent-panel-header">
            <h3>选择凭证</h3>
          </div>
          <!-- 筛选器 -->
          <div
            class="fluent-panel-body"
            style="padding: 8px 12px; border-bottom: 1px solid var(--stroke)"
          >
            <div style="display: flex; flex-wrap: wrap; gap: 8px; align-items: center">
              <input
                type="date"
                v-model="filterDateFrom"
                class="input"
                style="width: 130px"
                title="起始日期"
              />
              <span style="color: var(--text-3); font-size: var(--fs-caption)">至</span>
              <input
                type="date"
                v-model="filterDateTo"
                class="input"
                style="width: 130px"
                title="结束日期"
              />
              <span class="status-picks" data-status-picks>
                <label
                  v-for="s in STATUS_OPTIONS"
                  :key="s.value"
                  class="status-pick"
                  :class="{ on: filterStatuses.includes(s.value) }"
                >
                  <input
                    type="checkbox"
                    :checked="filterStatuses.includes(s.value)"
                    :data-status="s.value"
                    @change="toggleStatus(s.value)"
                  />
                  {{ s.label }}
                </label>
              </span>
              <select
                v-model="filterAttachment"
                class="input"
                style="width: 110px"
                data-filter="attachment"
                title="「附件」指凭证上挂的文件，图片与 PDF 都算"
              >
                <option value="">全部附件</option>
                <option value="has">有附件</option>
                <option value="no_image">无附件</option>
              </select>
              <select
                v-model="filterExported"
                class="input"
                style="width: 110px"
                data-filter="exported"
                title="按是否导出过筛选"
              >
                <option value="">全部导出</option>
                <option value="never">从没导出过</option>
                <option value="any">导出过</option>
              </select>
              <select
                v-model="filterDirection"
                class="input"
                style="flex: 1; min-width: 120px"
                title="按收支方向筛选"
              >
                <option value="">收支方向</option>
                <option value="收入">收入</option>
                <option value="支出">支出</option>
                <option value="none">未标</option>
              </select>
              <button class="btn btn-subtle" @click="clearFilters">清除筛选</button>
            </div>
            <div style="display: flex; gap: 4px; margin-top: 8px">
              <!-- 全选/清空已在顶部操作条；这里只留"反选"这个局部操作 -->
              <button class="btn" @click="invertSelection">反选</button>
            </div>
          </div>
          <div class="fluent-panel-body print-selected-list" style="padding: 0">
            <!-- v0.18：与资料库一致的**双行列表**（表格 5 列在放大字号下太挤；这里只需要"挑哪几张"） -->
            <ul class="pick-rows" v-if="filteredVouchers.length">
              <li
                v-for="v in visibleRows"
                :key="v.id"
                class="pick-row"
                :class="{ on: selected.has(v.id) }"
                @click="toggle(v.id)"
              >
                <input
                  type="checkbox"
                  class="cb"
                  :checked="selected.has(v.id)"
                  @click.stop="toggle(v.id)"
                />
                <div class="pick-thumb">
                  <img
                    v-if="rowThumbUrl(v)"
                    :src="rowThumbUrl(v)!"
                    :alt="v.voucherNo"
                    loading="lazy"
                  />
                  <FluentIcon v-else name="image" :size="16" />
                </div>
                <div class="pick-main">
                  <div class="line1">
                    <span class="desc">{{ v.description || "（无摘要）" }}</span>
                    <span class="flex-1"></span>
                    <span class="amount">{{ fmtAmount(v.amountCents) }}</span>
                  </div>
                  <div class="line2">
                    <span class="mono">{{ v.voucherNo }}</span>
                    <span class="dot">·</span>
                    <span>{{ v.voucherDate }}</span>
                    <span class="flex-1"></span>
                    <span class="tag" :class="STATUS_META[v.status].tag">{{
                      STATUS_META[v.status].label
                    }}</span>
                  </div>
                </div>
              </li>
              <li v-if="truncated > 0" class="pick-more">
                仅预览前 {{ RENDER_CAP }} 条（另有 {{ truncated }} 条未显示，导出不受影响）
              </li>
            </ul>
            <EmptyState
              v-else
              icon="folder"
              :title="vouchers.length === 0 ? '没有符合条件的凭证' : '筛选后无结果'"
              :desc="vouchers.length === 0 ? '先到「数据」页导入或新建' : '试试调整筛选条件'"
            />
          </div>
        </div>

        <div class="fluent-panel">
          <div class="fluent-panel-header">
            <h3>{{ exportFormat === "pdf" ? "打印选项" : "导出选项" }}</h3>
          </div>
          <div class="fluent-panel-body">
            <!-- v0.18：导出格式已提到顶部操作条（唯一入口），此处不再重复 -->
            <div class="desc" v-if="exportFormat !== 'pdf'">
              表格式导出（凭证号 / 日期 / 摘要 / 对方 / 金额 / 状态 / 收支方向 / 备注 +
              合计行），适合对账与导入记账软件
            </div>
            <template v-if="exportFormat === 'pdf'">
              <div class="field">
                <label>日报标题</label>
                <input v-model="title" class="input" />
              </div>
              <div
                style="
                  display: flex;
                  align-items: center;
                  justify-content: space-between;
                  padding: 8px 0;
                "
              >
                <div>
                  <div style="font-size: var(--fs-caption); font-weight: 600">附带附件图片页</div>
                  <div class="muted-small">
                    在日报汇总表后追加当日图片附录（横图 2×2 / 竖图 3×3）
                  </div>
                </div>
                <label class="toggle">
                  <input type="checkbox" v-model="includeImages" />
                  <span class="slider"></span>
                </label>
              </div>
              <div
                style="
                  display: flex;
                  align-items: center;
                  justify-content: space-between;
                  padding: 8px 0;
                "
              >
                <div>
                  <div style="font-size: var(--fs-caption); font-weight: 600">附带相关凭证清单</div>
                  <div class="muted-small">
                    在日报汇总表后追加「相关凭证清单」页：按关系类型分类小计，参考金额不并入日报合计
                  </div>
                </div>
                <label class="toggle">
                  <input type="checkbox" v-model="includeLinks" />
                  <span class="slider"></span>
                </label>
              </div>
            </template>
            <!-- v0.18：导出主操作已提到顶部操作条（唯一入口），此处不再重复 -->
            <button
              v-if="lastBatches.length"
              class="btn btn-subtle"
              style="width: 100%; justify-content: center; margin-top: 8px"
              @click="openLastPdf"
            >
              打开上一次生成的文件（{{
                lastBatches.length === 1 ? lastBatches[0].batchNo : `${lastBatches.length} 份日报`
              }}）
            </button>
          </div>
        </div>
      </div>

      <!-- 右：实时预览（PDF：卡片/日报预览；Excel/CSV：导出表格预览） -->
      <div>
        <!-- v0.10 表格式导出预览：与导出文件同列序，只展示前 12 行 -->
        <div v-if="exportFormat !== 'pdf'" class="print-area">
          <div
            style="
              text-align: center;
              font-weight: 700;
              font-size: var(--fs-body);
              margin-bottom: 8px;
            "
          >
            {{ exportFormat === "xlsx" ? "Excel" : "CSV" }} 导出预览（{{ previewVouchers.length }}
            张）
          </div>
          <div class="dtable-wrap" v-if="previewVouchers.length">
            <table class="dtable">
              <thead>
                <tr>
                  <th>凭证号</th>
                  <th>日期</th>
                  <th>摘要</th>
                  <th>对方账户</th>
                  <th style="text-align: right">金额（元）</th>
                  <th>状态</th>
                </tr>
              </thead>
              <tbody>
                <tr v-for="v in previewVouchers.slice(0, 12)" :key="v.id">
                  <td>
                    <span class="mono">{{ v.voucherNo }}</span>
                  </td>
                  <td>{{ v.voucherDate }}</td>
                  <td
                    style="
                      max-width: 140px;
                      overflow: hidden;
                      text-overflow: ellipsis;
                      white-space: nowrap;
                    "
                  >
                    {{ v.description || "—" }}
                  </td>
                  <td
                    style="
                      max-width: 100px;
                      overflow: hidden;
                      text-overflow: ellipsis;
                      white-space: nowrap;
                    "
                  >
                    {{ v.counterparty || "—" }}
                  </td>
                  <td style="text-align: right" class="mono">
                    {{ v.amountCents != null ? fmtAmount(v.amountCents) : "" }}
                  </td>
                  <td>
                    {{
                      v.status === "draft"
                        ? "草稿"
                        : v.status === "reviewed"
                          ? "已复核"
                          : v.status === "exported"
                            ? "已导出"
                            : "已归档"
                    }}
                  </td>
                </tr>
              </tbody>
            </table>
          </div>
          <div v-else class="muted-center">勾选左侧凭证后预览导出内容</div>
          <div v-if="previewVouchers.length > 12" class="muted-center small">
            仅预览前 12 行（共 {{ previewVouchers.length }} 行 + 合计行），文件中完整输出
          </div>
          <div
            style="
              font-size: var(--fs-caption);
              color: var(--text-4);
              text-align: center;
              margin-top: 8px;
            "
          >
            文件另含 收支方向 / 备注 两列与合计行；金额为数值单元格（Excel 可直接求和）
          </div>
        </div>

        <div v-else class="print-area">
          <div
            style="
              text-align: center;
              font-weight: 700;
              font-size: var(--fs-body);
              margin-bottom: 8px;
            "
          >
            {{ title }}
          </div>

          <!-- v0.22 批次①b：卡片预览已随「单份 PDF」下线——日报按 12pt 表格排版，
             预览区只保留图片附录（与 PDF 同取图规则），版式细节以导出的 PDF 为准 -->
          <div class="preview-empty">
            <FluentIcon name="print" :size="16" />
            <span
              >日报按 12pt 表格排版导出（汇总表 + 相关凭证清单 + 图片附录）；导出后打开 PDF
              核对版式</span
            >
          </div>

          <!-- D-9：图片附录预览（与 PDF 附录同取图规则：扫描件用增强版，截图用原图） -->
          <template v-if="includeImages && previewThumbRows.length">
            <div class="appendix-divider"></div>
            <div class="appendix-title">图片附录预览（PDF 每页 2×2）</div>
            <div class="appendix-grid">
              <figure
                v-for="r in previewThumbRows.slice(0, 8)"
                :key="r.voucher.id"
                class="appendix-cell"
              >
                <img :src="appendixThumbUrl(r.thumb)" :alt="r.voucher.voucherNo" loading="lazy" />
                <figcaption>
                  <span class="mono">{{ r.voucher.voucherNo }}</span>
                  <span v-if="false" class="appendix-badge" title="PDF 附录将印 5 步矫正后的增强版"
                    ><FluentIcon name="sparkle" :size="12" /> 增强版</span
                  >
                </figcaption>
              </figure>
            </div>
            <div v-if="previewThumbRows.length > 8" class="muted-center small">
              其余 {{ previewThumbRows.length - 8 }} 张图片在 PDF 附录中完整输出
            </div>
          </template>
        </div>
        <div class="muted-center small">预览仅供参考，实际打印以 PDF 输出为准</div>
      </div>
    </div>
  </div>
</template>

<style scoped>
/* v0.18：本页此前**没有 style 块**（样式散在 base.css 与内联 style 里），
   新增的双行选择列表因此毫无样式、渲染成一堆块级元素——补上这一节。 */
.print-page {
  display: flex;
  flex-direction: column;
  gap: var(--s-3);
}

.action-bar {
  display: flex;
  align-items: center;
  gap: var(--s-2);
  flex-wrap: wrap;
}
.action-bar .scope {
  font: var(--type-caption);
  color: var(--label-secondary);
}
.pack-group {
  display: inline-flex;
  gap: var(--s-1);
}
.flex-1 {
  flex: 1;
}

.pick-rows {
  list-style: none;
  margin: 0;
  padding: var(--s-2);
  display: flex;
  flex-direction: column;
  gap: 2px;
}
.pick-row {
  display: flex;
  align-items: center;
  gap: var(--s-2);
  padding: 8px var(--s-2);
  border: 1px solid transparent;
  border-radius: var(--radius-control);
  cursor: default;
}
.pick-row:hover {
  background: var(--bg-selection);
}
.pick-row.on {
  background: var(--bg-selection);
  border-color: var(--accent);
}
.pick-thumb {
  width: 36px;
  height: 46px;
  flex-shrink: 0;
  display: flex;
  align-items: center;
  justify-content: center;
  border: 1px solid var(--separator);
  border-radius: var(--radius-small);
  background: var(--bg-card-sunken);
  color: var(--label-quaternary);
  overflow: hidden;
}
.pick-thumb img {
  width: 100%;
  height: 100%;
  object-fit: cover;
}
.pick-main {
  flex: 1;
  min-width: 0;
  display: flex;
  flex-direction: column;
  gap: 2px;
}
.line1 {
  display: flex;
  align-items: baseline;
  gap: var(--s-2);
  min-width: 0;
}
.desc {
  font: var(--type-body);
  color: var(--label-primary);
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}
.amount {
  font: var(--type-body);
  font-weight: 600;
  color: var(--label-primary);
  font-variant-numeric: tabular-nums;
}
.line2 {
  display: flex;
  align-items: center;
  gap: var(--s-2);
  font: var(--type-caption);
  color: var(--label-secondary);
  min-width: 0;
}
.dot {
  color: var(--label-quaternary);
}
.pick-more {
  padding: var(--s-2);
  text-align: center;
  font: var(--type-caption);
  color: var(--label-secondary);
}

.field-strong {
  font: var(--type-body);
  font-weight: 600;
  color: var(--label-primary);
}

/* 预览面板：由内容决定高度（自适应）；预览区给"纸面"观感但不撑高容器 */
.preview-panel {
  align-self: start;
}
.preview-panel .fluent-panel-body {
  display: block; /* 不用 flex:1 —— 否则空态会被拉满整列高度 */
  padding: var(--s-3);
}
.preview-empty {
  display: flex;
  align-items: center;
  gap: var(--s-2);
  padding: var(--s-3);
  border: 1px dashed var(--separator-strong);
  border-radius: var(--radius-control);
  color: var(--label-secondary);
  font: var(--type-caption);
}
.muted-small {
  font: var(--type-caption);
  color: var(--label-secondary);
}

/* 原先写死 #8e8e8e 的说明文字 → 语义令牌（深浅两色自动适配） */
.muted-center {
  text-align: center;
  color: var(--label-secondary);
  padding: var(--s-8) 0;
  font: var(--type-body);
}
.muted-center.small {
  padding: 4px 0 0;
  font: var(--type-caption);
}

/* 批四-B：状态多选（一排小胶囊，比 <select multiple> 好点，也不占纵向空间） */
.status-picks {
  display: inline-flex;
  flex-wrap: wrap;
  gap: 4px;
  align-items: center;
}
.status-pick {
  display: inline-flex;
  align-items: center;
  gap: 4px;
  padding: 2px 8px;
  border: 1px solid var(--stroke);
  border-radius: var(--radius-pill);
  color: var(--text-3);
  font-size: var(--fs-caption);
  cursor: pointer;
  user-select: none;
}
.status-pick.on {
  border-color: var(--accent);
  color: var(--accent-strong);
  background: var(--accent-soft);
}
.status-pick input {
  display: none;
}

/* P7a 按月中册：与上面逐日打印同一张「面板」皮，参数一行排开 */
.album-panel {
  border: 1px solid var(--stroke);
  border-radius: var(--radius-panel);
  background: var(--bg-card);
  padding: var(--s-4);
  display: flex;
  flex-direction: column;
  gap: var(--s-3);
}
.album-head {
  display: flex;
  flex-direction: column;
  gap: 2px;
}
.album-title {
  margin: 0;
  font: var(--type-title);
  color: var(--label-primary);
}
.album-sub {
  margin: 0;
  font: var(--type-caption);
  color: var(--label-secondary);
}
.album-controls {
  display: flex;
  flex-wrap: wrap;
  gap: var(--s-4);
  align-items: flex-start;
}
.album-field {
  display: flex;
  flex-direction: column;
  gap: 4px;
  min-width: 0;
}
.album-label {
  font: var(--type-caption);
  color: var(--label-secondary);
}
.album-checks,
.album-radios {
  display: flex;
  flex-wrap: wrap;
  gap: var(--s-2);
  align-items: center;
}
.album-check {
  display: inline-flex;
  align-items: center;
  gap: 4px;
  font: var(--type-body);
  color: var(--text);
  cursor: pointer;
  user-select: none;
}
.album-check input:disabled + span {
  color: var(--label-secondary);
}
.album-ops {
  display: flex;
  flex-wrap: wrap;
  gap: var(--s-2);
  align-items: center;
}
.album-note {
  font: var(--type-caption);
  color: var(--label-secondary);
}
.album-empty-month {
  font: var(--type-caption);
  color: var(--warning);
}
.album-warn {
  margin: 0;
  font: var(--type-caption);
  color: var(--danger);
}
.album-estimate {
  margin: 0;
  font: var(--type-body);
  color: var(--label-primary);
}
.album-built {
  display: flex;
  flex-direction: column;
  gap: 4px;
  border-top: 1px solid var(--separator);
  padding-top: var(--s-2);
}
.album-built-row {
  display: flex;
  flex-wrap: wrap;
  align-items: baseline;
  gap: var(--s-2);
  font: var(--type-body);
}
.album-built-key {
  color: var(--label-secondary);
  font: var(--type-caption);
}
.album-built-val {
  color: var(--text);
}
.album-mono {
  font-family: var(--font-mono);
  font-size: var(--fs-caption);
  color: var(--text-2);
  word-break: break-all;
}
.album-error {
  margin: 0;
  font: var(--type-caption);
  color: var(--danger);
  white-space: pre-wrap;
}
</style>

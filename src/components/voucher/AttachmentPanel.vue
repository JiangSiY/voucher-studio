<script setup lang="ts">
/**
 * 凭证图片面板（v0.6/v0.12/D-1/D-4）：
 * 增强版优先展示 + 原图/增强切换 + A/B 对比滑块 + 大图查看器 + 手动裁剪/旋转。
 * 从 VoucherFormPage 提取；仅此面板聚焦图片展示与交互。
 * OCR 重跑 / 换图 / 裁剪后刷新由父组件编排（裁剪落库后 emit cropSaved 交由父级刷新 + 提示）。
 */
import { ref } from "vue";
import { assetUrl } from "../../api/asset";
import { api, type Attachment } from "../../api/client";
import { OCR_ENGINE_SHORT, OCR_META, ocrEngineLabel } from "../../composables/format";
import { toastError } from "../../stores/toast";
import ImageViewerDialog from "../ImageViewerDialog.vue";
import CropDialog from "../CropDialog.vue";
import FluentIcon from "../FluentIcon.vue";

defineProps<{
  attachments: Attachment[];
  ocrBusy: boolean;
  replacing: boolean;
  lockedPeriod: string | null;
  /** 右栏未展宽（B 批）：操作按钮收成纯图标，避免换行成两排 */
  dense?: boolean;
}>();

const emit = defineEmits<{
  runOcr: [a: Attachment];
  replaceImage: [];
  /** 裁剪已落库：父组件负责刷新详情 + 展示「重新识别」提示 */
  cropSaved: [];
}>();

// 图片地址一律用后端下发的绝对路径（`fileAbs`）。
// 不要在前端拼路径：拼分隔符曾在 macOS 上拼出不存在的路径，被 asset protocol 全部拒绝。

// ---------- 图片查看器（缩放/平移/旋转，核对 OCR 回填时看细节） ----------

const viewerVisible = ref(false);
const viewerSrc = ref("");
const viewerName = ref("");
const viewerAttachmentId = ref<number | null>(null);

function openViewer(a: Attachment) {
  viewerSrc.value = assetUrl(a.fileAbs);
  viewerName.value = a.fileName;
  viewerAttachmentId.value = a.id;
  viewerVisible.value = true;
}

// ---------- v0.12：手动裁剪 / 旋转（自动矫正失败的人工补救） ----------

const cropVisible = ref(false);
const cropAttachmentId = ref<number | null>(null);
const cropSrc = ref("");
const cropFileName = ref("");
const cropDialog = ref<InstanceType<typeof CropDialog> | null>(null);

function openCrop(a: Attachment) {
  // 基准 = 原图（手动裁剪替代自动增强，不叠加）
  cropSrc.value = assetUrl(a.fileAbs);
  cropFileName.value = a.fileName;
  cropAttachmentId.value = a.id;
  cropVisible.value = true;
}

async function onCropSave(
  rect: { x: number; y: number; w: number; h: number },
  rotationDeg: number,
) {
  if (!cropAttachmentId.value) return;
  try {
    await api.cropAttachment(cropAttachmentId.value, rect, rotationDeg);
    cropVisible.value = false;
    emit("cropSaved"); // 父组件刷新详情 + 展示「重新识别」提示
  } catch (e) {
    toastError(e);
    cropDialog.value?.done();
  }
}
</script>

<template>
  <div class="fluent-panel">
    <div class="fluent-panel-header">
      <h3>凭证图片（{{ attachments.length }}/1）</h3>
    </div>
    <div class="fluent-panel-body">
      <div v-if="attachments.length" class="att-grid">
        <div v-for="a in attachments" :key="a.id" class="att-card">
          <div class="att-img" title="点击查看大图（滚轮缩放 / 拖动平移）" @click="openViewer(a)">
            <img :src="assetUrl(a.fileAbs)" :alt="a.fileName" loading="lazy" />
          </div>
          <div class="att-meta">
            <div class="att-name" :title="a.fileName">{{ a.fileName }}</div>
            <div style="display: flex; gap: 6px; flex-wrap: wrap; align-items: center">
              <span class="tag" :class="OCR_META[a.ocrStatus].tag">{{
                OCR_META[a.ocrStatus].label
              }}</span>
              <!-- v0.23.1：识别来源（云端优先 / 本地兜底），点开详情第一眼就能看出是谁认的 -->
              <span
                v-if="a.ocrStatus === 'done' && a.ocrEngine"
                class="tag tag-muted"
                :title="`本次识别由${ocrEngineLabel(a.ocrEngine)}完成`"
                >{{ OCR_ENGINE_SHORT[a.ocrEngine] ?? a.ocrEngine }}</span
              >
            </div>
            <div class="att-ops" :class="{ isDense: dense }">
              <button
                class="btn btn-sm"
                :disabled="ocrBusy"
                :title="ocrBusy ? '识别中…' : '重新识别（重跑本地 OCR）'"
                aria-label="重新识别"
                @click="emit('runOcr', a)"
              >
                <FluentIcon class="ops-icon" name="refresh" :size="14" />
                <span class="ops-label">{{ ocrBusy ? "识别中…" : "重新识别" }}</span>
              </button>
              <button
                class="btn btn-sm"
                :disabled="replacing"
                :title="replacing ? '更换中…' : '更换图片'"
                aria-label="更换图片"
                @click="emit('replaceImage')"
              >
                <FluentIcon class="ops-icon" name="image" :size="14" />
                <span class="ops-label">{{ replacing ? "更换中…" : "更换图片" }}</span>
              </button>
              <!-- v0.12：手动裁剪/旋转（自动矫正失败的人工补救；覆盖增强版，原图不动） -->
              <button
                class="btn btn-sm"
                :disabled="!!lockedPeriod"
                :title="lockedPeriod ? '该月已封账，不可调整' : '手动裁剪 / 旋转（原图不变）'"
                aria-label="手动裁剪或旋转"
                @click="openCrop(a)"
              >
                <FluentIcon name="edit" :size="14" /><span class="ops-label">调整</span>
              </button>
            </div>
            <div v-if="a.ocrText" class="ocr-text">{{ a.ocrText }}</div>
          </div>
        </div>
      </div>
      <div
        v-else
        class="dropzone"
        role="button"
        tabindex="0"
        aria-label="选择图片补挂到这张凭证"
        @click="emit('replaceImage')"
        @keydown.enter.prevent="emit('replaceImage')"
        @keydown.space.prevent="emit('replaceImage')"
      >
        <div class="dz-icon"><FluentIcon name="image" :size="24" /></div>
        <div style="font-weight: 600">点击选择图片补挂到这张凭证</div>
        <div style="font-size: var(--fs-caption); margin-top: 4px">
          一图一凭证：每张凭证只关联一张图片
        </div>
      </div>
    </div>
  </div>

  <ImageViewerDialog
    :visible="viewerVisible"
    :src="viewerSrc"
    :file-name="viewerName"
    :attachment-id="viewerAttachmentId"
    @close="viewerVisible = false"
  />

  <!-- v0.12：手动裁剪 / 旋转对话框（保存 → crop_attachment → emit cropSaved；可一键重新识别） -->
  <CropDialog
    ref="cropDialog"
    :visible="cropVisible"
    :attachment-id="cropAttachmentId"
    :src="cropSrc"
    :file-name="cropFileName"
    @close="cropVisible = false"
    @save="onCropSave"
  />
</template>

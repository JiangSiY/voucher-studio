<script setup lang="ts">
/**
 * 「复制台账模板」按钮 + 结果面板（数据页 T1 单据 / 核算页 T2 流水共用）。
 *
 * 只管三件事：调命令、写剪贴板、把「为什么不能复制」说清楚。
 * 有问题的行整批不导出（服务端口径），所以这里没有「只复制好的行」的按钮。
 */
import { computed } from "vue";
import {
  PASTE_MAX_PROBLEMS_SHOWN,
  problemText,
  usePasteTemplate,
  type PasteTableKey,
} from "../composables/pasteTemplate";

const props = defineProps<{
  table: PasteTableKey;
  label: string;
  /** 悬停说明：告诉用户这批模板对应台账哪张表 */
  hint?: string;
}>();

const { busy, problems, error, notice, fallbackTsv, fallbackBox, copy, selectFallback } =
  usePasteTemplate(props.table);

const shownProblems = computed(() => problems.value.slice(0, PASTE_MAX_PROBLEMS_SHOWN));
const restCount = computed(() => Math.max(0, problems.value.length - shownProblems.value.length));
</script>

<template>
  <div class="pc">
    <button
      class="btn"
      type="button"
      :disabled="busy"
      :title="hint ?? ''"
      data-paste-copy
      @click="copy()"
    >
      <span>{{ busy ? "生成中…" : label }}</span>
    </button>

    <div v-if="error || notice || fallbackTsv" class="pc-panel" data-paste-panel>
      <p v-if="notice" class="pc-ok" role="status" data-paste-ok>{{ notice }}</p>
      <p v-if="error" class="pc-err" role="alert" data-paste-err>{{ error }}</p>

      <ol v-if="shownProblems.length" class="pc-list" data-paste-problems>
        <li v-for="p in shownProblems" :key="`${p.row}-${p.column}`">
          {{ problemText(p) }}
        </li>
      </ol>
      <p v-if="restCount" class="pc-more">另有 {{ restCount }} 处问题未列出</p>

      <template v-if="fallbackTsv">
        <textarea
          ref="fallbackBox"
          class="input pc-tsv"
          readonly
          rows="6"
          :value="fallbackTsv"
          data-paste-tsv
          @focus="selectFallback"
        ></textarea>
        <button class="btn btn-sm" type="button" data-paste-select @click="selectFallback">
          <span>全选</span>
        </button>
      </template>
    </div>
  </div>
</template>

<style scoped>
.pc {
  display: inline-flex;
  flex-direction: column;
  gap: var(--s-2);
  align-items: stretch;
}
.pc-panel {
  max-width: 420px;
  padding: var(--s-2) var(--s-3);
  border: 1px solid var(--stroke);
  border-radius: var(--radius-control);
  background: var(--surface);
  font-size: var(--fs-body);
  line-height: 1.5;
}
.pc-ok {
  margin: 0;
  color: var(--success);
}
.pc-err {
  margin: 0;
  color: var(--danger);
}
.pc-list {
  margin: var(--s-1) 0 0;
  padding-left: var(--s-4);
}
.pc-more {
  margin: var(--s-1) 0 0;
  color: var(--text-2);
}
.pc-tsv {
  margin-top: var(--s-2);
  font-family: var(--font-mono);
  font-size: var(--fs-caption);
  white-space: pre;
}
</style>

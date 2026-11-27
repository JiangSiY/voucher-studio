<script setup lang="ts">
/**
 * 「复制台账模板」按钮 + 结果面板（数据页 T1 单据 / 核算页 T2 流水共用）。
 *
 * 取数口径：**勾选行才导**。调用方通过 `ids`（勾选凭证映射出的单据 id）或
 * `filter`（当前往来对象）告诉它导哪些行；`disabled` 时按钮不给点，`blockReason`
 * 说明为什么不能导（例如「勾选的凭证都没有单据」）。
 */
import { computed, watch } from "vue";
import {
  PASTE_MAX_PROBLEMS_SHOWN,
  problemText,
  usePasteTemplate,
  type PasteTableKey,
} from "../composables/pasteTemplate";

const props = defineProps<{
  table: PasteTableKey;
  label: string;
  /** 悬停说明：告诉用户这批模板对应台账哪张表、取数范围是什么 */
  hint?: string;
  /** 勾选行映射出的单据 id（数据页 T1） */
  ids?: string[];
  /** 当前往来对象（核算页 T2：只传 partyCode） */
  filter?: { partyCode?: string };
  disabled?: boolean;
  /** 按钮禁用时的原因，直接显示在按钮下面 */
  blockReason?: string;
  /** 常驻说明（例如「已跳过 N 张无单据的凭证」），不随点击消失 */
  note?: string;
}>();

const { busy, problems, error, notice, fallbackTsv, fallbackBox, copy, selectFallback, clear } =
  usePasteTemplate(props.table);

// 选择范围一变，上一批的结果就不再对应当前勾选：清掉，别让人以为刚导的是眼下这批
watch(
  () => [props.ids, props.filter, props.disabled],
  () => clear(),
);

const shownProblems = computed(() => problems.value.slice(0, PASTE_MAX_PROBLEMS_SHOWN));
const restCount = computed(() => Math.max(0, problems.value.length - shownProblems.value.length));

function start(): void {
  void copy({ ids: props.ids, filter: props.filter });
}
</script>

<template>
  <div class="pc">
    <button
      class="btn"
      type="button"
      :disabled="busy || disabled"
      :title="disabled ? (blockReason ?? '') : (hint ?? '')"
      data-paste-copy
      @click.stop="start()"
    >
      <span>{{ busy ? "生成中…" : label }}</span>
    </button>
    <p v-if="note" class="pc-note" data-paste-note>{{ note }}</p>
    <p v-if="disabled && blockReason" class="pc-block" data-paste-block>{{ blockReason }}</p>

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
.pc-note,
.pc-block {
  margin: 0;
  max-width: 260px;
  font-size: var(--fs-caption);
  line-height: 1.4;
  color: var(--text-2);
}
.pc-block {
  color: var(--danger);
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

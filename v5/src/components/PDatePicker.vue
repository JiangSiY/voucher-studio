<script setup lang="ts">
/**
 * 统一的日期选择：输入框可直接手输 `YYYY-MM-DD`，点开是中文月历。
 *
 * - 值恒为 `YYYY-MM-DD` 字符串，空串表示未填
 * - 手输容错：`2026-1-3` / `2026/01/03` / `20260103` 都会归一
 * - 非法输入在失焦时回退到上一次合法值，不吞内容、不抛错
 * - 浮层与 `PSelect` 共用同一套定位规则，不会被表格 `overflow` 裁切
 */
import { computed, nextTick, onBeforeUnmount, ref, watch } from "vue";
import PIcon from "../PIcon.vue";
import {
  monthGrid,
  normalizeDateInput,
  parseDateString,
  shiftMonth,
  todayString,
  weekdayLabels,
} from "./calendar";
import { computePlacement, isRectVisible, type PopoverPlacement } from "./popover";

defineOptions({ inheritAttrs: false });

const props = withDefaults(
  defineProps<{
    modelValue?: string;
    size?: "field" | "cell";
    placeholder?: string;
    disabled?: boolean;
    /** 是否允许清空（「清除」按钮） */
    clearable?: boolean;
  }>(),
  {
    modelValue: "",
    size: "field",
    placeholder: "YYYY-MM-DD",
    disabled: false,
    clearable: true,
  },
);

const emit = defineEmits<{
  (event: "update:modelValue", value: string): void;
  (event: "change", value: string): void;
  (event: "cancel"): void;
  (event: "open"): void;
  (event: "close"): void;
}>();

const rootEl = ref<HTMLElement | null>(null);
const inputEl = ref<HTMLInputElement | null>(null);
const panelEl = ref<HTMLElement | null>(null);

const open = ref(false);
const text = ref(props.modelValue ?? "");
const panelPos = ref<PopoverPlacement>({
  top: 0,
  left: 0,
  width: 232,
  maxHeight: 320,
  side: "bottom",
});

const initial = parseDateString(props.modelValue ?? "") ?? new Date();
const viewYear = ref(initial.getFullYear());
const viewMonth = ref(initial.getMonth());

const selectedDate = computed(() => parseDateString(props.modelValue ?? ""));
const today = computed(() => todayString());
const weekdays = computed(() => weekdayLabels(0));
const cells = computed(() => monthGrid(viewYear.value, viewMonth.value, 0));
const panelStyle = computed(() => ({
  top: `${panelPos.value.top}px`,
  left: `${panelPos.value.left}px`,
  width: `${panelPos.value.width}px`,
  maxHeight: `${panelPos.value.maxHeight}px`,
  transformOrigin: panelPos.value.side === "top" ? "bottom left" : "top left",
}));

watch(
  () => props.modelValue,
  (value) => {
    if (value !== text.value && !isFocused()) text.value = value ?? "";
  },
);

function isFocused(): boolean {
  return document.activeElement === inputEl.value;
}

function syncView(): void {
  const date = parseDateString(text.value) ?? selectedDate.value ?? new Date();
  viewYear.value = date.getFullYear();
  viewMonth.value = date.getMonth();
}

async function layoutPanel(): Promise<void> {
  await nextTick();
  const trigger = rootEl.value;
  const panel = panelEl.value;
  if (!open.value || !trigger || !panel) return;

  const rect = trigger.getBoundingClientRect();
  const viewport = { width: window.innerWidth, height: window.innerHeight };
  if (!isRectVisible(rect, viewport)) {
    closePanel({ refocus: false });
    return;
  }

  const width = Math.max(rect.width, 232);
  panel.style.maxHeight = "none";
  panel.style.width = `${width}px`;
  const height = Math.min(panel.scrollHeight + 2, 340);
  const placement = computePlacement(rect, { width, height }, viewport, {
    gap: 6,
    margin: 8,
    minWidth: 232,
  });
  panelPos.value = placement;
}

function openPanel(): void {
  if (props.disabled || open.value) return;
  syncView();
  open.value = true;
  emit("open");
  void layoutPanel();
}

function closePanel(options: { refocus?: boolean } = {}): void {
  if (!open.value) return;
  open.value = false;
  emit("close");
  if (options.refocus) {
    void nextTick(() => inputEl.value?.focus());
  }
}

function togglePanel(): void {
  if (props.disabled) return;
  if (open.value) closePanel({ refocus: true });
  else openPanel();
}

/** 把输入框里的内容提交成正式值；非法内容回退到上一次合法值。 */
function commitText(): void {
  const normalized = normalizeDateInput(text.value);
  if (normalized === null) {
    text.value = props.modelValue ?? "";
    return;
  }
  text.value = normalized;
  if (normalized !== (props.modelValue ?? "")) {
    emit("update:modelValue", normalized);
    emit("change", normalized);
  }
}

function pick(value: string): void {
  text.value = value;
  if (value !== (props.modelValue ?? "")) {
    emit("update:modelValue", value);
    emit("change", value);
  }
  const date = parseDateString(value);
  if (date) {
    viewYear.value = date.getFullYear();
    viewMonth.value = date.getMonth();
  }
  closePanel({ refocus: true });
}

function clear(): void {
  text.value = "";
  if ((props.modelValue ?? "") !== "") {
    emit("update:modelValue", "");
    emit("change", "");
  }
  closePanel({ refocus: true });
}

function stepMonth(delta: number): void {
  const next = shiftMonth(viewYear.value, viewMonth.value, delta);
  viewYear.value = next.year;
  viewMonth.value = next.month;
}

function onInput(event: Event): void {
  text.value = (event.target as HTMLInputElement).value;
}

function onFocus(): void {
  openPanel();
}

function onBlur(): void {
  commitText();
  closePanel({ refocus: false });
}

function onKeydown(event: KeyboardEvent): void {
  if (event.key === "Enter") {
    event.preventDefault();
    commitText();
    closePanel({ refocus: false });
    return;
  }
  if (event.key === "Escape") {
    event.preventDefault();
    if (open.value) {
      text.value = props.modelValue ?? "";
      emit("cancel");
      closePanel({ refocus: true });
    }
    return;
  }
  if (event.key === "ArrowDown" && !open.value) {
    event.preventDefault();
    openPanel();
  }
}

function onDocumentPointerDown(event: MouseEvent): void {
  const target = event.target as Node | null;
  if (!target) return;
  if (rootEl.value?.contains(target) || panelEl.value?.contains(target)) return;
  closePanel({ refocus: false });
}

function onViewportChange(): void {
  if (!open.value) return;
  void layoutPanel();
}

watch(
  open,
  (value) => {
    if (value) {
      document.addEventListener("mousedown", onDocumentPointerDown, true);
      window.addEventListener("scroll", onViewportChange, true);
      window.addEventListener("resize", onViewportChange);
    } else {
      document.removeEventListener("mousedown", onDocumentPointerDown, true);
      window.removeEventListener("scroll", onViewportChange, true);
      window.removeEventListener("resize", onViewportChange);
    }
  },
  { immediate: true },
);

onBeforeUnmount(() => {
  document.removeEventListener("mousedown", onDocumentPointerDown, true);
  window.removeEventListener("scroll", onViewportChange, true);
  window.removeEventListener("resize", onViewportChange);
});
</script>

<template>
  <div
    ref="rootEl"
    v-bind="$attrs"
    class="p-date"
    :class="[`p-date--${size}`, { 'is-open': open, 'is-disabled': disabled }]"
  >
    <input
      ref="inputEl"
      class="p-date-input"
      :class="size === 'cell' ? 'p-cell-input' : 'p-field-input'"
      :value="text"
      :placeholder="placeholder"
      :disabled="disabled"
      type="text"
      inputmode="numeric"
      autocomplete="off"
      spellcheck="false"
      @input="onInput"
      @focus="onFocus"
      @blur="onBlur"
      @keydown="onKeydown"
    />
    <button
      type="button"
      class="p-date-toggle"
      :disabled="disabled"
      aria-label="选择日期"
      tabindex="-1"
      @mousedown.prevent
      @click="togglePanel"
    >
      <PIcon name="calendar" :size="12" />
    </button>

    <Teleport to="body">
      <div v-if="open" ref="panelEl" class="p-date-panel" :style="panelStyle" @mousedown.prevent>
        <div class="p-date-head">
          <span class="p-date-title">{{ viewYear }}年{{ viewMonth + 1 }}月</span>
          <span class="p-date-nav">
            <button type="button" aria-label="上个月" @click="stepMonth(-1)">
              <PIcon name="chevronLeft" :size="11" />
            </button>
            <button type="button" aria-label="下个月" @click="stepMonth(1)">
              <PIcon name="chevronRight" :size="11" />
            </button>
          </span>
        </div>
        <div class="p-date-week">
          <span v-for="weekday in weekdays" :key="weekday">{{ weekday }}</span>
        </div>
        <div class="p-date-grid">
          <button
            v-for="cell in cells.flat()"
            :key="cell.date"
            type="button"
            class="p-date-cell"
            :class="{
              'is-outside': !cell.inMonth,
              'is-today': cell.date === today,
              'is-selected': cell.date === (modelValue ?? ''),
            }"
            @click="pick(cell.date)"
          >
            {{ cell.day }}
          </button>
        </div>
        <div class="p-date-foot">
          <button type="button" @click="pick(today)">今天</button>
          <button v-if="clearable" type="button" @click="clear">清除</button>
        </div>
      </div>
    </Teleport>
  </div>
</template>

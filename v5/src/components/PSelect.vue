<script setup lang="ts">
/**
 * 统一的下拉选择：支持搜索、键盘操作、浮层定位与三种外观。
 *
 * - `chip`：工具栏上的筛选胶囊（`页面类型 全部 ∨`）
 * - `field`：弹窗/抽屉里的表单字段（尺寸与边框见 `.p-select--field`）
 * - `cell`：单据表格的行内编辑（复用 `.p-cell-input` 的强调边框，打开即聚焦搜索框）
 *
 * 选项既可以是 `{ value, label }`，也可以直接是字符串数组（往来、项目、期间）。
 */
import { computed, nextTick, onBeforeUnmount, ref, useId, watch } from "vue";
import PIcon from "../PIcon.vue";
import {
  filterOptions,
  findOption,
  isSameOptionValue,
  labelSegments,
  normalizeOptions,
  type SelectOption,
  type SelectOptionValue,
  type SelectOptionsInput,
} from "./selectOptions";
import { computePlacement, isRectVisible, type PopoverPlacement } from "./popover";

defineOptions({ inheritAttrs: false });

const props = withDefaults(
  defineProps<{
    modelValue?: SelectOptionValue | null;
    options?: SelectOptionsInput;
    size?: "chip" | "field" | "cell";
    /** chip 形态左侧的标题（如「页面类型」） */
    label?: string;
    /** 没有匹配选项时显示的占位文字 */
    placeholder?: string;
    /** 传了就自动在最前面补一个空值项（「全部」「不选往来」……） */
    allLabel?: string;
    /** 搜索框占位文字 */
    searchPlaceholder?: string;
    emptyText?: string;
    /** `auto` 按选项数量决定：≥6 项才显示搜索框 */
    searchable?: boolean | "auto";
    disabled?: boolean;
    /** 行内编辑用：挂载后立即打开 */
    autoOpen?: boolean;
    /** chip 选中态（不传则按是否有值自动判断；用 null 避开 Boolean prop 的缺省强制 false） */
    active?: boolean | null;
    /** 浮层最小宽度，行内单元格会比触发器宽一些 */
    minPanelWidth?: number;
  }>(),
  {
    modelValue: "",
    options: () => [],
    size: "field",
    label: "",
    placeholder: "",
    searchable: "auto",
    searchPlaceholder: "搜索…",
    emptyText: "无匹配项",
    disabled: false,
    autoOpen: false,
    active: null,
    minPanelWidth: 0,
  },
);

const SIZE_MIN_PANEL_WIDTH: Record<"chip" | "field" | "cell", number> = {
  chip: 168,
  field: 168,
  cell: 240,
};

const emit = defineEmits<{
  (event: "update:modelValue", value: SelectOptionValue): void;
  (event: "change", value: SelectOptionValue): void;
  (event: "cancel"): void;
  (event: "open"): void;
  (event: "close"): void;
}>();

const rootEl = ref<HTMLElement | null>(null);
const triggerEl = ref<HTMLButtonElement | null>(null);
const panelEl = ref<HTMLElement | null>(null);
const searchEl = ref<HTMLInputElement | null>(null);

const open = ref(false);
const query = ref("");
const activeIndex = ref(-1);
const panelPos = ref<PopoverPlacement>({
  top: 0,
  left: 0,
  width: 220,
  maxHeight: 320,
  side: "bottom",
});

const instanceId = `pselect-${useId().replace(/[^a-zA-Z0-9_-]/g, "")}`;

const normalized = computed(() => normalizeOptions(props.options, props.allLabel));
const filtered = computed(() => filterOptions(normalized.value, query.value));
const canSearch = computed(() =>
  props.searchable === "auto" ? normalized.value.length >= 6 : props.searchable,
);
const selectedOption = computed(() => findOption(normalized.value, props.modelValue));
const displayText = computed(() => {
  if (selectedOption.value) return selectedOption.value.label;
  if (isSameOptionValue(props.modelValue, "")) return props.placeholder;
  return String(props.modelValue);
});
const chipOn = computed(() => props.active ?? !isSameOptionValue(props.modelValue, ""));

const panelStyle = computed(() => ({
  top: `${panelPos.value.top}px`,
  left: `${panelPos.value.left}px`,
  width: `${panelPos.value.width}px`,
  maxHeight: `${panelPos.value.maxHeight}px`,
  transformOrigin: panelPos.value.side === "top" ? "bottom left" : "top left",
}));

function optionId(index: number): string {
  return `${instanceId}-option-${index}`;
}

function isSelected(option: SelectOption): boolean {
  return isSameOptionValue(option.value, props.modelValue);
}

function segmentsFor(label: string) {
  return labelSegments(label, query.value);
}

async function layoutPanel(): Promise<void> {
  await nextTick();
  const trigger = triggerEl.value;
  const panel = panelEl.value;
  if (!open.value || !trigger || !panel) return;

  const rect = trigger.getBoundingClientRect();
  const viewport = { width: window.innerWidth, height: window.innerHeight };
  if (!isRectVisible(rect, viewport)) {
    closePanel();
    return;
  }

  const minWidth = props.minPanelWidth || SIZE_MIN_PANEL_WIDTH[props.size] || 0;
  const width = Math.max(rect.width, minWidth);
  // 先量真实内容高度：清掉上一轮的限高，否则 scrollHeight 会被截断
  panel.style.maxHeight = "none";
  panel.style.width = `${width}px`;
  panelPos.value = { ...panelPos.value, width };
  await nextTick();
  const height = Math.min(panel.scrollHeight + 2, 360);
  const placement = computePlacement(rect, { width, height }, viewport, {
    gap: 6,
    margin: 8,
    minWidth: props.minPanelWidth,
  });
  panelPos.value = placement;
}

function resetActive(): void {
  const index = filtered.value.findIndex((option) => isSelected(option) && !option.disabled);
  if (index >= 0) {
    activeIndex.value = index;
    return;
  }
  const firstEnabled = filtered.value.findIndex((option) => !option.disabled);
  activeIndex.value = firstEnabled >= 0 ? firstEnabled : -1;
}

function openPanel(): void {
  if (props.disabled || open.value) return;
  query.value = "";
  resetActive();
  open.value = true;
  emit("open");
  void layoutPanel();
  void nextTick(() => {
    if (!open.value) return;
    if (canSearch.value) searchEl.value?.focus();
    else panelEl.value?.focus();
    scrollActiveIntoView();
  });
}

function closePanel(options: { refocus?: boolean } = {}): void {
  if (!open.value) return;
  open.value = false;
  query.value = "";
  activeIndex.value = -1;
  emit("close");
  if (options.refocus !== false && props.size !== "cell") {
    void nextTick(() => triggerEl.value?.focus());
  }
}

function togglePanel(): void {
  if (props.disabled) return;
  if (open.value) closePanel();
  else openPanel();
}

function pick(option: SelectOption): void {
  if (option.disabled) return;
  emit("update:modelValue", option.value);
  emit("change", option.value);
  closePanel();
}

function setActive(index: number): void {
  activeIndex.value = index;
  scrollActiveIntoView();
}

function moveActive(step: number): void {
  const count = filtered.value.length;
  if (!count) {
    activeIndex.value = -1;
    return;
  }
  let index = activeIndex.value;
  for (let attempt = 0; attempt < count; attempt += 1) {
    index = (index + step + count) % count;
    if (!filtered.value[index]?.disabled) {
      setActive(index);
      return;
    }
  }
}

function scrollActiveIntoView(): void {
  void nextTick(() => {
    if (activeIndex.value < 0) return;
    const option = panelEl.value?.querySelector<HTMLElement>(`[data-index="${activeIndex.value}"]`);
    option?.scrollIntoView({ block: "nearest" });
  });
}

function onKeydown(event: KeyboardEvent): void {
  if (!open.value) {
    if (["Enter", " ", "ArrowDown", "ArrowUp"].includes(event.key)) {
      event.preventDefault();
      openPanel();
    }
    return;
  }
  switch (event.key) {
    case "ArrowDown":
      event.preventDefault();
      moveActive(1);
      break;
    case "ArrowUp":
      event.preventDefault();
      moveActive(-1);
      break;
    case "Home":
      event.preventDefault();
      setActive(0);
      break;
    case "End":
      event.preventDefault();
      setActive(filtered.value.length - 1);
      break;
    case "Enter": {
      event.preventDefault();
      const option = filtered.value[activeIndex.value];
      if (option) pick(option);
      break;
    }
    case "Escape":
      event.preventDefault();
      event.stopPropagation();
      emit("cancel");
      closePanel();
      break;
    case "Tab":
      closePanel({ refocus: false });
      break;
    default:
      break;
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

watch(query, () => {
  resetActive();
  scrollActiveIntoView();
});

watch(
  () => props.modelValue,
  () => {
    if (open.value) resetActive();
  },
);

if (props.autoOpen) {
  void nextTick(() => {
    openPanel();
    triggerEl.value?.focus();
    void nextTick(() => {
      if (canSearch.value) searchEl.value?.focus();
    });
  });
}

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
    class="p-select"
    :class="[
      `p-select--${size}`,
      { 'p-chip': size === 'chip', 'is-open': open, 'is-disabled': disabled, on: chipOn },
    ]"
  >
    <button
      ref="triggerEl"
      type="button"
      class="p-select-trigger"
      role="combobox"
      aria-haspopup="listbox"
      :aria-expanded="open"
      :aria-controls="open ? `${instanceId}-list` : undefined"
      :disabled="disabled"
      :title="displayText"
      @click="togglePanel"
      @keydown="onKeydown"
    >
      <span v-if="size === 'chip' && label" class="p-select-label">{{ label }}</span>
      <span class="p-select-value" :class="{ 'is-placeholder': !selectedOption }">{{
        displayText
      }}</span>
      <PIcon name="chevronDown" :size="11" class="p-select-caret" />
    </button>

    <Teleport to="body">
      <div
        v-if="open"
        ref="panelEl"
        class="p-select-panel"
        :class="`p-select-panel--${size}`"
        :style="panelStyle"
        tabindex="-1"
        @keydown="onKeydown"
      >
        <div v-if="canSearch" class="p-select-search">
          <PIcon name="search" :size="11" class="p-select-search-icon" />
          <input
            ref="searchEl"
            v-model="query"
            class="p-select-search-input"
            type="text"
            :placeholder="searchPlaceholder"
            autocomplete="off"
            spellcheck="false"
          />
        </div>
        <ul :id="`${instanceId}-list`" class="p-select-list" role="listbox">
          <li
            v-for="(option, index) in filtered"
            :id="optionId(index)"
            :key="`${index}-${option.value}`"
            :data-index="index"
            class="p-select-option"
            :class="{
              'is-active': index === activeIndex,
              'is-selected': isSelected(option),
              'is-disabled': option.disabled,
            }"
            role="option"
            :aria-selected="isSelected(option)"
            @mousedown.prevent
            @mouseenter="setActive(index)"
            @click="pick(option)"
          >
            <span class="p-select-check">
              <PIcon v-if="isSelected(option)" name="check" :size="10" />
            </span>
            <span class="p-select-text">
              <template
                v-for="(segment, segmentIndex) in segmentsFor(option.label)"
                :key="segmentIndex"
              >
                <mark v-if="segment.hit" class="p-select-hit">{{ segment.text }}</mark>
                <template v-else>{{ segment.text }}</template>
              </template>
            </span>
          </li>
          <li v-if="!filtered.length" class="p-select-empty">{{ emptyText }}</li>
        </ul>
      </div>
    </Teleport>
  </div>
</template>

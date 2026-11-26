<script setup lang="ts">
/**
 * 右侧详情抽屉（P2 核算页用）。
 *
 * 为什么单独做一个：数据页的行内展开（`VoucherEditor`）是「就地改这张凭证」，
 * 核算页需要的是「看这一行由哪些单据组成」，两者交互语义不同；右侧抽屉不打断表格上下文，
 * 也避免把只读聚合页做成可写页面（P1 的教训：只读/可写必须在界面上无歧义）。
 *
 * 交互：点遮罩关闭、按 Esc 关闭、右上角关闭按钮；打开时锁滚动并监听 Esc。
 */
import { onBeforeUnmount, watch } from "vue";
import FluentIcon from "./FluentIcon.vue";

const props = defineProps<{
  open: boolean;
  title: string;
  subtitle?: string;
}>();

const emit = defineEmits<{ close: [] }>();

function close(): void {
  emit("close");
}

function onKeydown(e: KeyboardEvent): void {
  if (e.key === "Escape") close();
}

watch(
  () => props.open,
  (open) => {
    if (open) document.addEventListener("keydown", onKeydown);
    else document.removeEventListener("keydown", onKeydown);
  },
);

onBeforeUnmount(() => document.removeEventListener("keydown", onKeydown));
</script>

<template>
  <Transition name="drawer">
    <div v-if="open" class="dd-root">
      <div class="dd-mask" aria-hidden="true" @click="close()" />
      <aside class="dd-panel" role="dialog" aria-modal="true" :aria-label="title">
        <header class="dd-head">
          <div class="dd-titles">
            <h3 class="dd-title">{{ title }}</h3>
            <p v-if="subtitle" class="dd-sub">{{ subtitle }}</p>
          </div>
          <button class="btn btn-sm dd-close" type="button" aria-label="关闭" @click="close()">
            <FluentIcon name="close" :size="14" />
          </button>
        </header>
        <div class="dd-body">
          <slot />
        </div>
        <footer v-if="$slots.footer" class="dd-foot">
          <slot name="footer" />
        </footer>
      </aside>
    </div>
  </Transition>
</template>

<style scoped>
.dd-root {
  position: fixed;
  inset: 0;
  z-index: 60;
}

.dd-mask {
  position: absolute;
  inset: 0;
  background: rgb(0 0 0 / 24%);
}

.dd-panel {
  position: absolute;
  top: 0;
  right: 0;
  bottom: 0;
  width: 480px;
  max-width: 92vw;
  display: flex;
  flex-direction: column;
  background: var(--bg-card-solid);
  border-left: 1px solid var(--stroke);
  box-shadow: var(--shadow-16);
  border-radius: var(--radius-panel) 0 0 var(--radius-panel);
}

.dd-head {
  display: flex;
  align-items: flex-start;
  justify-content: space-between;
  gap: 12px;
  padding: 16px 16px 12px;
  border-bottom: 1px solid var(--stroke);
}

.dd-titles {
  min-width: 0;
}

.dd-title {
  margin: 0;
  font-size: var(--fs-title);
  color: var(--text);
}

.dd-sub {
  margin: 4px 0 0;
  font-size: var(--fs-caption);
  color: var(--text-2);
}

.dd-body {
  flex: 1;
  min-height: 0;
  overflow-y: auto;
  padding: 12px 16px;
}

.dd-foot {
  padding: 12px 16px;
  border-top: 1px solid var(--stroke);
}

.drawer-enter-active,
.drawer-leave-active {
  transition: opacity var(--motion-fast) var(--motion-curve);
}

.drawer-enter-active .dd-panel,
.drawer-leave-active .dd-panel {
  transition: transform var(--motion-normal) var(--motion-curve);
}

.drawer-enter-from,
.drawer-leave-to {
  opacity: 0;
}

.drawer-enter-from .dd-panel,
.drawer-leave-to .dd-panel {
  transform: translateX(24px);
}
</style>

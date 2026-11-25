<script setup lang="ts">
import { computed, onMounted, onUnmounted, ref, watch } from "vue";
import { safeListen, type UnlistenFn } from "./composables/safeListen";
import { useRouter } from "vue-router";
import {
  api,
  errMsg,
  uploadDroppedFiles,
  type BackupInfo,
  type RecoveryReport,
} from "./api/client";
import { useSessionStore } from "./stores/session";
import { fmtDate } from "./composables/format";
import { useConfigStore } from "./stores/config";
import { useDupStore } from "./stores/dup";
import { useInboxStore } from "./stores/inbox";
import { useLedgerStore } from "./stores/ledger";
import { useUiStore } from "./stores/ui";
import { toast } from "./stores/toast";
import ToastHost from "./components/ToastHost.vue";
import FluentIcon from "./components/FluentIcon.vue";
import CommandPalette from "./components/CommandPalette.vue";
import TaskCenter from "./components/TaskCenter.vue";
import { useTaskStore } from "./stores/tasks";

const configStore = useConfigStore();
const dupStore = useDupStore();
const inboxStore = useInboxStore();
const ledgerStore = useLedgerStore();
const router = useRouter();

// v0.13：全局命令面板（Ctrl+K）
const ui = useUiStore();
const paletteVisible = computed(() => ui.paletteVisible);

// 全局任务中心（规范 §1.5）：导入 / 备份 / 导出 / 批量识别这类长任务的进度都汇到这里，
// 换页也看得见；toast 只负责"一次性结果"，两者分工见 stores/tasks.ts 头注释。
const taskStore = useTaskStore();

function onGlobalKeydown(e: KeyboardEvent) {
  if ((e.ctrlKey || e.metaKey) && !e.altKey && e.key.toLowerCase() === "k") {
    e.preventDefault();
    ui.togglePalette();
  }
}

onMounted(() => window.addEventListener("keydown", onGlobalKeydown));
onUnmounted(() => {
  window.removeEventListener("keydown", onGlobalKeydown);
  window.removeEventListener("dragenter", onWebDragEnter);
  window.removeEventListener("dragover", onWebDragOver);
  window.removeEventListener("dragleave", onWebDragLeave);
  window.removeEventListener("drop", onWebDrop);
});

// 全局事件告警（任何页面都可见）：由服务端 SSE 广播（`GET /api/events`）
let unlistenDone: UnlistenFn | null = null;
let unlistenFailed: UnlistenFn | null = null;
const draggingOver = ref(false);
const importing = ref(false);

/**
 * 拖放导入：浏览器只给 `File` 对象（拿不到磁盘路径），所以走 `/api/upload`。
 */
let webDragDepth = 0;

function onWebDragEnter(e: DragEvent) {
  if (!e.dataTransfer?.types.includes("Files")) return;
  e.preventDefault();
  webDragDepth += 1;
  draggingOver.value = true;
}
function onWebDragOver(e: DragEvent) {
  if (e.dataTransfer?.types.includes("Files")) e.preventDefault();
}
function onWebDragLeave() {
  webDragDepth = Math.max(0, webDragDepth - 1);
  if (webDragDepth === 0) draggingOver.value = false;
}
async function onWebDrop(e: DragEvent) {
  e.preventDefault();
  webDragDepth = 0;
  draggingOver.value = false;
  const files = [...(e.dataTransfer?.files ?? [])];
  if (!files.length) return;
  importing.value = true;
  const task = taskStore.start("import", `导入 ${files.length} 个文件`, files.length);
  try {
    const s = await uploadDroppedFiles(files, true);
    const parts: string[] = [];
    if (s.vouchers.length) parts.push(`已导入 ${s.vouchers.length} 张，各建一张凭证`);
    if (s.skippedDuplicates.length) parts.push(`跳过重复 ${s.skippedDuplicates.length} 张`);
    if (s.failed.length) parts.push(`失败 ${s.failed.length} 张`);
    void inboxStore.refresh();
    void ledgerStore.refresh();
    taskStore.finish(task, { detail: parts.join(" · ") || "没有新的文件" });
    if (parts.length) toast.success(parts.join(" · "));
  } catch (err) {
    taskStore.fail(task, errMsg(err));
    toast.danger(`导入失败：${errMsg(err)}`);
  } finally {
    importing.value = false;
  }
}

// 崩溃恢复：上次会话异常退出时的健康报告对话框
const recovery = ref<RecoveryReport | null>(null);

onMounted(async () => {
  // 登录前不能拉配置（服务端会 401，控制台一片红）。等会话就绪再初始化，
  // 同时把「登录后重新拉配置」这一步挂在 watcher 上——登出再登入也能拿到新配置。
  window.addEventListener("dragenter", onWebDragEnter);
  window.addEventListener("dragover", onWebDragOver);
  window.addEventListener("dragleave", onWebDragLeave);
  window.addEventListener("drop", onWebDrop);
  const session = useSessionStore();
  watch(
    () => session.loggedIn,
    (logged) => {
      if (!logged) {
        // 登出即断开事件流：带着失效 Cookie 硬连只会刷 401 并耗光重连退避
        stopEventStream();
        return;
      }
      void configStore.init().catch((e) => console.warn("加载配置失败", e));
      void checkRecovery();
      void dupStore.refresh();
      void inboxStore.refresh();
      void ledgerStore.refresh();
      void startEventStream();
    },
    { immediate: true },
  );
});

/** 订阅只建一次：登录后再连（未登录时 `/api/events` 会 401，白白消耗退避次数） */
let streamStarted = false;

function stopEventStream(): void {
  if (!streamStarted) return;
  streamStarted = false;
  unlistenDone?.();
  unlistenDone = null;
  unlistenFailed?.();
  unlistenFailed = null;
}

async function startEventStream(): Promise<void> {
  if (streamStarted) return;
  streamStarted = true;
  // 自动备份：服务端定时任务（jobs.rs，5 分钟一轮）通过 SSE 广播；失败必报，
  // 副本告警提示 3-2-1 不完整
  unlistenDone = await safeListen<BackupInfo>("backup:done", (e) => {
    if (e.payload.warnings?.length) {
      toast.warning(`自动备份完成，但副本存在问题：${e.payload.warnings.join("；")}`);
    }
    void restoreRefreshHook();
  });
  unlistenFailed = await safeListen<{ message?: string }>("backup:failed", (e) => {
    toast.danger(`自动备份失败：${e.payload.message ?? "原因未知"}`);
  });
}

/** 备份完成时通知备份页刷新列表（备份页自己也会订阅同一事件，这里只做徽标类刷新） */
async function restoreRefreshHook() {
  void dupStore.refresh();
  void ledgerStore.refresh();
}

/** 崩溃恢复：服务端启动时生成健康报告缓存（`get_recovery_report`，只读） */
async function checkRecovery() {
  try {
    const report = await api.getRecoveryReport();
    if (report.abnormalExit) recovery.value = report;
  } catch (e) {
    console.warn("恢复检查失败", e);
  }
}

function dismissRecovery() {
  recovery.value = null;
}

function gotoRestore() {
  recovery.value = null;
  router.push("/restore");
}

onUnmounted(() => {
  unlistenDone?.();
  unlistenFailed?.();
});
</script>

<template>
  <router-view />

  <!-- v0.13：全局命令面板（Ctrl+K）：页面跳转 / 快速动作 / 凭证搜索 -->
  <CommandPalette :visible="paletteVisible" @close="ui.closePalette()" />

  <!-- 拖放导入遮罩（浏览器 dragenter/dragover 驱动） -->
  <div v-if="draggingOver" class="drop-overlay">
    松手导入图片（一图一凭证：每张图片各建一张凭证）
  </div>
  <div v-else-if="importing" class="drop-overlay" style="pointer-events: none">
    正在导入图片，请稍候…
  </div>

  <TaskCenter />

  <ToastHost />

  <!-- 崩溃恢复对话框（recovery_window）：上次异常退出时展示数据健康报告 -->
  <div v-if="recovery" class="dialog-mask">
    <div class="dialog" role="alertdialog" aria-modal="true" aria-label="上次会话异常退出">
      <h3>检测到上次异常退出</h3>
      <div class="dialog-body">
        <p style="margin-bottom: 12px">
          上次会话（{{
            recovery.lastSession ? fmtDate(recovery.lastSession.startedAt) : "时间未知"
          }}）未能正常关闭， 可能由崩溃、强制结束进程或断电引起。已对数据做了只读健康检查：
        </p>
        <ul
          style="
            list-style: none;
            display: flex;
            flex-direction: column;
            gap: 8px;
            font-size: var(--fs-caption);
          "
        >
          <li style="display: flex; align-items: flex-start; gap: 6px">
            <template v-if="recovery.dbOk"
              ><span style="color: var(--success); flex-shrink: 0"
                ><FluentIcon name="checkCircle" :size="16" /></span
              ><span>数据库完整性检查通过</span></template
            >
            <template v-else>
              <span style="color: var(--danger); flex-shrink: 0"
                ><FluentIcon name="warning" :size="16"
              /></span>
              <span
                >数据库完整性检查发现问题：
                <span class="mono" style="color: var(--danger)">{{
                  recovery.integrityErrors.join("；") || "未知错误"
                }}</span>
              </span>
            </template>
          </li>
          <li
            v-if="recovery.attachmentTotal > 0"
            style="display: flex; align-items: flex-start; gap: 6px"
          >
            <template v-if="recovery.attachmentMissingCount === 0">
              <span style="color: var(--success); flex-shrink: 0"
                ><FluentIcon name="checkCircle" :size="16"
              /></span>
              <span>附件文件核对通过（{{ recovery.attachmentTotal }} 张图片全部在位）</span>
            </template>
            <template v-else>
              <span style="color: var(--danger); flex-shrink: 0"
                ><FluentIcon name="warning" :size="16"
              /></span>
              <span
                >有 {{ recovery.attachmentMissingCount }} 张附件图片文件缺失（如
                {{ recovery.attachmentMissing[0] }}）
              </span>
            </template>
          </li>
          <li v-else style="display: flex; align-items: center; gap: 6px">
            <span style="color: var(--accent); flex-shrink: 0"
              ><FluentIcon name="info" :size="16" /></span
            >尚无附件图片
          </li>
          <li
            v-if="recovery.attachmentMissingEnhanced > 0"
            style="display: flex; align-items: flex-start; gap: 6px"
          >
            <span style="color: var(--warning); flex-shrink: 0"
              ><FluentIcon name="info" :size="16"
            /></span>
            <span
              >有
              {{ recovery.attachmentMissingEnhanced }}
              张图片的「增强版」文件不在磁盘上——增强版是可重建缓存、
              不随备份保存（恢复备份后必然出现）。界面已自动改用原图显示，可在 设置 → 扫描矫正
              一键重建增强。</span
            >
          </li>
          <li v-if="recovery.lastBackup" style="display: flex; align-items: center; gap: 6px">
            <span style="color: var(--accent); flex-shrink: 0"
              ><FluentIcon name="save" :size="16"
            /></span>
            最近备份：{{ fmtDate(recovery.lastBackup.createdAt) }}
          </li>
          <li v-else style="display: flex; align-items: center; gap: 6px">
            <span style="color: var(--danger); flex-shrink: 0"
              ><FluentIcon name="warning" :size="16" /></span
            >尚无任何备份
          </li>
        </ul>
        <p
          v-if="!recovery.dbOk || recovery.attachmentMissingCount > 0"
          style="margin-top: 12px; color: var(--danger); font-size: var(--fs-caption)"
        >
          建议从最近的备份恢复数据。
        </p>
      </div>
      <div class="dialog-ops">
        <button v-if="recovery.lastBackup" class="btn" @click="gotoRestore">前往恢复</button>
        <button class="btn btn-primary" @click="dismissRecovery">继续使用</button>
      </div>
    </div>
  </div>
</template>

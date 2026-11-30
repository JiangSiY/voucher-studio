<script setup lang="ts">
/**
 * 设置页骨架（Tab 分区 + 统一保存）：
 * 各分区逻辑在 components/settings/*Tab.vue；编辑缓冲为独立 store
 * `settingsDraft.cfg`（体检 #22 单向流改造：不再把可变 cfg 作为 prop 下发，
 * Tab 直接读写共享 store 状态），保存时整体提交。
 * Tab 用 v-show 保持挂载：与拆分前一致——进页即加载各分区数据，切换不丢状态。
 */
import { nextTick, onMounted, ref } from "vue";
import { api } from "../api/client";
import { toast, toastError } from "../stores/toast";
import { useConfigStore } from "../stores/config";
import { withLiveAppearance } from "../composables/liveAppearance";
import { useSettingsDraft } from "../stores/settingsDraft";
import GeneralTab from "../components/settings/GeneralTab.vue";
import NamingTab from "../components/settings/NamingTab.vue";
import OcrTab from "../components/settings/OcrTab.vue";
import SecretsTab from "../components/settings/SecretsTab.vue";
import BackupTab from "../components/settings/BackupTab.vue";

const configStore = useConfigStore();
const draft = useSettingsDraft();

const tabs = [
  { key: "general", label: "通用" },
  { key: "naming", label: "凭证参数" },
  { key: "ocr", label: "OCR" },
  { key: "secrets", label: "密钥管理" },
  { key: "backup", label: "备份与同步" },
] as const;
type TabKey = (typeof tabs)[number]["key"];
const tab = ref<TabKey>("general");

function moveTab(step: number) {
  const i = tabs.findIndex((t) => t.key === tab.value);
  const next = tabs[(i + step + tabs.length) % tabs.length];
  tab.value = next.key;
  void nextTick(() => document.getElementById(`settings-tab-${next.key}`)?.focus());
}

const saving = ref(false);

async function load() {
  try {
    const c = await api.getConfig();
    draft.replace(c);
  } catch (e) {
    toastError(e);
  }
}

async function save() {
  saving.value = true;
  try {
    // 直接把共享编辑缓冲交给后端（reactive 代理会在 invoke 序列化时拍快照）。
    // 但 `appearance` 里有两项不属于本页 UI（侧栏宽度由拖拽手柄维护、侧栏收起由侧栏底部开关维护），
    // 草稿里是进页时的旧快照：统一走 `withLiveAppearance` 覆盖，否则
    // 「拖过侧栏 / 收起过侧栏 → 改任一设置 → 保存」会把这两项一起回退。
    // 备份 Tab 的「测试连接」是第二条整包提交路径（BackupTab 同样走这个 helper）。
    await configStore.save(withLiveAppearance(draft.cfg, configStore.config?.appearance));
    toast.success("设置已保存");
  } catch (e) {
    toastError(e);
  } finally {
    saving.value = false;
  }
}

onMounted(load);
</script>

<template>
  <!-- v0.18：设置的分区切换改用分段控件（规范 §1.5；macOS 的设置/视图切换惯例） -->
  <div class="segmented" role="tablist" aria-label="设置分区">
    <button
      v-for="t in tabs"
      :key="t.key"
      :id="`settings-tab-${t.key}`"
      class="seg-item"
      role="tab"
      :aria-selected="tab === t.key"
      :aria-controls="`settings-panel-${t.key}`"
      :tabindex="tab === t.key ? 0 : -1"
      :class="{ active: tab === t.key }"
      @click="tab = t.key"
      @keydown.left.prevent="moveTab(-1)"
      @keydown.right.prevent="moveTab(1)"
    >
      {{ t.label }}
    </button>
  </div>

  <div class="settings-body">
    <div
      v-show="tab === 'general'"
      id="settings-panel-general"
      role="tabpanel"
      aria-labelledby="settings-tab-general"
    >
      <GeneralTab />
    </div>
    <div
      v-show="tab === 'naming'"
      id="settings-panel-naming"
      role="tabpanel"
      aria-labelledby="settings-tab-naming"
    >
      <NamingTab />
    </div>
    <div
      v-show="tab === 'ocr'"
      id="settings-panel-ocr"
      role="tabpanel"
      aria-labelledby="settings-tab-ocr"
    >
      <OcrTab />
    </div>
    <div
      v-show="tab === 'secrets'"
      id="settings-panel-secrets"
      role="tabpanel"
      aria-labelledby="settings-tab-secrets"
    >
      <SecretsTab />
    </div>
    <div
      v-show="tab === 'backup'"
      id="settings-panel-backup"
      role="tabpanel"
      aria-labelledby="settings-tab-backup"
    >
      <BackupTab />
    </div>

    <div class="settings-actions">
      <button class="btn btn-primary" :disabled="saving" @click="save">
        {{ saving ? "保存中…" : "保存设置" }}
      </button>
    </div>
  </div>
</template>

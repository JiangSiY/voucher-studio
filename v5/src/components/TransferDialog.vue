<script setup lang="ts">
import { ref } from "vue";
import PIcon from "../PIcon.vue";
import PSelect from "./PSelect.vue";

const props = defineProps<{ mode: "import" | "export" }>();
const emit = defineEmits<{ close: [] }>();

const IMPORT_KIND_OPTIONS = [
  { value: "master", label: "主数据（parties / projects / meters）" },
  { value: "opening", label: "期初余额（rows）" },
  { value: "documents", label: "一次性单据（rows）" },
];
const importKind = ref<"master" | "opening" | "documents">("master");
const message = ref("");
const busy = ref(false);

const exportLinks = [
  { label: "单据", path: "/api/exports/documents.csv", icon: "receipt" },
  { label: "资金流水", path: "/api/exports/payments.csv", icon: "wallet" },
  { label: "试算平衡", path: "/api/exports/trial-balance.csv", icon: "calculator" },
  { label: "往来", path: "/api/exports/parties.csv", icon: "users" },
  { label: "项目", path: "/api/exports/projects.csv", icon: "layers" },
];

function download(path: string): void {
  window.location.href = path;
}

async function importFile(event: Event): Promise<void> {
  const input = event.target as HTMLInputElement;
  const file = input.files?.[0];
  if (!file) return;
  busy.value = true;
  message.value = "";
  try {
    const text = await file.text();
    let body: unknown;
    if (importKind.value === "master") {
      body = JSON.parse(text);
    } else {
      const parsed = JSON.parse(text);
      body = { rows: Array.isArray(parsed) ? parsed : (parsed.rows ?? []) };
    }
    const endpoints: Record<string, string> = {
      master: "/api/imports/master",
      opening: "/api/imports/opening-balances",
      documents: "/api/imports/documents",
    };
    const response = await fetch(endpoints[importKind.value], {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify(body),
    });
    const payload = (await response.json()) as {
      batchNo?: string;
      parties?: number;
      projects?: number;
      meters?: number;
      errors?: string[];
      message?: string;
    };
    if (!response.ok) throw new Error(payload.message ?? "导入失败");
    const counts = [payload.parties, payload.projects, payload.meters]
      .filter((value) => typeof value === "number" && value > 0)
      .join(" / ");
    message.value = `导入完成：${payload.batchNo ?? ""}${counts ? ` · ${counts}` : ""}${
      payload.errors?.length ? ` · ${payload.errors.length} 条错误` : ""
    }`;
  } catch (error) {
    message.value = `导入失败：${error instanceof Error ? error.message : String(error)}`;
  } finally {
    busy.value = false;
    input.value = "";
  }
}
</script>

<template>
  <div class="p-modal-scrim" @click.self="emit('close')">
    <div class="p-modal transfer-modal" role="dialog" aria-modal="true">
      <div class="p-modal-head">
        <div>
          <b>{{ props.mode === "import" ? "导入中心" : "导出中心" }}</b>
          <span>{{
            props.mode === "import"
              ? "主数据 / 期初余额 / 一次性单据；JSON"
              : "单据 / 资金 / 试算 / 往来 / 项目；CSV"
          }}</span>
        </div>
        <button type="button" aria-label="关闭" @click="emit('close')">×</button>
      </div>

      <template v-if="props.mode === 'import'">
        <div class="transfer-row">
          <PSelect v-model="importKind" :options="IMPORT_KIND_OPTIONS" />
          <label class="p-btn primary">
            选择 JSON 文件
            <input type="file" accept=".json,application/json" hidden @change="importFile" />
          </label>
        </div>
        <div class="transfer-note">
          主数据 JSON 可包含 <code>parties</code> / <code>projects</code> /
          <code>meters</code>；期初与单据用 <code>{"rows":[...]}</code>。已有编码会跳过并记录为
          skipped。
        </div>
        <div v-if="busy" class="transfer-message">导入中…</div>
        <div v-else-if="message" class="transfer-message">{{ message }}</div>
        <div class="transfer-foot">
          <button class="p-btn" type="button" @click="emit('close')">关闭</button>
        </div>
      </template>

      <template v-else>
        <div class="transfer-grid">
          <button
            v-for="item in exportLinks"
            :key="item.path"
            class="p-card transfer-export"
            type="button"
            @click="download(item.path)"
          >
            <PIcon :name="item.icon" :size="18" />
            <b>{{ item.label }}</b>
            <span>下载 CSV</span>
          </button>
        </div>
        <div class="transfer-note">
          CSV 带 UTF-8 BOM，可直接用 Excel 打开；PDF / 原生 xlsx 尚未实现。
        </div>
        <div class="transfer-foot">
          <button class="p-btn" type="button" @click="emit('close')">关闭</button>
        </div>
      </template>
    </div>
  </div>
</template>

<style scoped>
.transfer-modal {
  width: 620px;
}
.transfer-row {
  display: flex;
  gap: 8px;
  margin: 12px 0;
}
.transfer-row .p-select {
  flex: 1;
}
.transfer-grid {
  display: grid;
  grid-template-columns: repeat(auto-fit, minmax(130px, 1fr));
  gap: 8px;
  margin: 12px 0;
}
.transfer-export {
  display: flex;
  flex-direction: column;
  align-items: flex-start;
  gap: 4px;
  padding: 14px;
  border: 1px solid var(--p-line);
  border-radius: 10px;
  background: #fff;
  cursor: pointer;
  text-align: left;
}
.transfer-export:hover {
  border-color: var(--p-accent);
  background: var(--p-accent-soft);
}
.transfer-export b {
  font-size: 12px;
}
.transfer-export span {
  color: var(--p-muted);
  font-size: 9.5px;
}
.transfer-note {
  padding: 10px 12px;
  border-radius: 8px;
  background: #f7f8fa;
  color: var(--p-muted);
  font-size: 10px;
  line-height: 1.6;
}
.transfer-note code {
  color: var(--p-ink-2);
}
.transfer-message {
  margin-top: 10px;
  padding: 8px 10px;
  border-radius: 7px;
  background: #edf1ff;
  color: #274690;
  font-size: 10.5px;
}
.transfer-foot {
  display: flex;
  justify-content: flex-end;
  margin-top: 14px;
  padding-top: 12px;
  border-top: 1px solid var(--p-line);
}
</style>

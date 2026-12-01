<script setup lang="ts">
import { computed, onMounted, reactive, ref } from "vue";
import PIcon from "../PIcon.vue";
import PSelect from "../components/PSelect.vue";

type Backup = {
  backup: string;
  path: string;
  dbBytes: number;
  manifest?: { createdAt?: string; attachmentFiles?: number };
};
type Batch = {
  batchNo: string;
  kind: string;
  status: string;
  totalRows: number;
  okRows: number;
  errorRows: number;
  createdAt: string;
};
type Archive = {
  archive: string;
  file: string;
  bytes: number;
  modifiedAt: string;
};
type WebdavInfo = {
  url: string;
  user: string;
  passwordSet: boolean;
  urlSource: string;
  userSource: string;
  envPassword: boolean;
  configured: boolean;
};
type Health = {
  ok: boolean;
  version: string;
  schemaVersion: number;
  tables: number;
  views: number;
};

const health = ref<Health | null>(null);
const backups = ref<Backup[]>([]);
const archives = ref<Archive[]>([]);
const batches = ref<Batch[]>([]);
const message = ref("");
const busy = ref(false);
const IMPORT_KIND_OPTIONS = [
  { value: "master", label: "主数据（parties / projects / meters）" },
  { value: "opening", label: "期初余额（rows）" },
  { value: "documents", label: "一次性单据（rows）" },
];
const importKind = ref<"master" | "opening" | "documents">("master");
const ocrOpen = ref(false);
const ocrBusy = ref(false);
const ocrInfo = ref<{
  configured: boolean;
  source: string;
  apiUrl: string;
  model: string;
  keySet: boolean;
  envKey: boolean;
  stub: boolean;
  companyNames: string[];
  usage?: {
    period: string;
    calls: number;
    estimatedCents: number;
    limitCents: number;
    state: "normal" | "warning" | "over";
  };
} | null>(null);
const ocrForm = reactive({
  apiUrl: "https://api.deepseek.com/chat/completions",
  model: "deepseek-flash",
  apiKey: "",
  companyNames: "",
});
const backupStatus = ref<{
  lastRunAt?: string;
  external?: { state?: string };
  webdav?: { state?: string };
} | null>(null);
const webdavOpen = ref(false);
const webdavBusy = ref(false);
const webdavInfo = ref<WebdavInfo | null>(null);
const webdavTest = ref<{ ok: boolean; status?: number; message?: string } | null>(null);
const webdavForm = reactive({ url: "", user: "", password: "" });
const pwdBusy = ref(false);
const pwdForm = reactive({ current: "", next: "", confirm: "" });
const authOpen = ref(false);
const authInfo = ref<{ needsSetup: boolean; authenticated: boolean; authRequired: boolean } | null>(
  null,
);
const systemOpen = ref(false);

const cards = computed(() => [
  {
    key: "auth",
    title: "认证与会话",
    desc: "首启设置密码；Cookie session；单用户 owner。",
    status: "已登录",
    tone: "ok",
    icon: "shield",
  },
  {
    key: "backup",
    title: "备份与恢复",
    desc: "本地 + 外接盘 + WebDAV 三路；cache.db 不进备份。",
    status: backups.value.length
      ? `最近 ${backups.value[0].backup}${
          webdavInfo.value?.configured ? " · WebDAV 已配置" : " · WebDAV 未配置"
        }`
      : "尚未备份",
    tone: backups.value.length ? "ok" : "warn",
    icon: "database",
  },
  {
    key: "ocr",
    title: "云端 OCR",
    desc: "Key 只存服务端，不回显；保存后可到单据附件发起真实 OCR。",
    status: ocrInfo.value?.configured
      ? `已配置 · 本月 ${ocrInfo.value.usage?.calls ?? 0} 次`
      : "未配置 · 点击配置",
    tone: ocrInfo.value?.configured ? "ok" : "warn",
    icon: "sparkles",
  },
  {
    key: "export",
    title: "导出",
    desc: "单据 / 资金 / 试算平衡 CSV；WPS/Excel 列序可继续扩展。",
    status: "CSV 可用",
    tone: "info",
    icon: "download",
  },
  {
    key: "system",
    title: "系统信息",
    desc: "V5 · SQLite · center-server · 附件目录 / 健康检查。",
    status: health.value?.ok ? `健康 · v${health.value.version}` : "检查中",
    tone: health.value?.ok ? "ok" : "warn",
    icon: "info",
  },
]);

async function load(): Promise<void> {
  try {
    const [h, b, a, i, o, s, w] = await Promise.all([
      fetch("/api/health").then((r) => r.json()),
      fetch("/api/backup").then((r) => r.json()),
      fetch("/api/backup/archives").then((r) => r.json()),
      fetch("/api/imports").then((r) => r.json()),
      fetch("/api/settings/ocr").then((r) => r.json()),
      fetch("/api/backup/status").then((r) => r.json()),
      fetch("/api/settings/webdav").then((r) => r.json()),
    ]);
    health.value = h as Health;
    backups.value = b as Backup[];
    archives.value = a as Archive[];
    batches.value = i as Batch[];
    ocrInfo.value = o as typeof ocrInfo.value;
    backupStatus.value = s as typeof backupStatus.value;
    webdavInfo.value = w as WebdavInfo;
  } catch (error) {
    message.value = `加载失败：${error instanceof Error ? error.message : String(error)}`;
  }
}

async function createBackup(): Promise<void> {
  busy.value = true;
  message.value = "";
  try {
    const response = await fetch("/api/backup", { method: "POST" });
    const payload = (await response.json()) as { backup?: string; message?: string };
    if (!response.ok) throw new Error(payload.message ?? "备份失败");
    message.value = `备份已创建：${payload.backup}`;
    await load();
  } catch (error) {
    message.value = error instanceof Error ? error.message : String(error);
  } finally {
    busy.value = false;
  }
}

async function stageRestore(name: string): Promise<void> {
  if (!window.confirm(`确认暂存恢复 ${name}？重启服务后生效。`)) return;
  try {
    const response = await fetch("/api/restore", {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({ backup: name }),
    });
    const payload = (await response.json()) as { message?: string };
    if (!response.ok) throw new Error(payload.message ?? "恢复暂存失败");
    message.value = `已暂存恢复 ${name}；重启 center-server 后生效。`;
  } catch (error) {
    message.value = error instanceof Error ? error.message : String(error);
  }
}

async function stageArchiveRestore(name: string): Promise<void> {
  if (!window.confirm(`确认解压并从归档 ${name} 恢复？重启服务后生效。`)) return;
  try {
    const response = await fetch("/api/restore/archive", {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({ archive: name }),
    });
    const payload = (await response.json()) as { message?: string };
    if (!response.ok) throw new Error(payload.message ?? "归档恢复失败");
    message.value = `已解压并暂存归档 ${name}；重启 center-server 后生效。`;
  } catch (error) {
    message.value = error instanceof Error ? error.message : String(error);
  }
}

async function openWebdav(): Promise<void> {
  webdavTest.value = null;
  try {
    webdavInfo.value = (await fetch("/api/settings/webdav").then((r) => r.json())) as WebdavInfo;
    webdavForm.url = webdavInfo.value.url;
    webdavForm.user = webdavInfo.value.user;
  } catch {
    // keep current form values
  }
  webdavForm.password = "";
  webdavOpen.value = true;
}

async function testWebdav(): Promise<void> {
  webdavBusy.value = true;
  webdavTest.value = null;
  try {
    const response = await fetch("/api/settings/webdav/test", { method: "POST" });
    webdavTest.value = (await response.json()) as typeof webdavTest.value;
  } catch (error) {
    webdavTest.value = {
      ok: false,
      message: error instanceof Error ? error.message : String(error),
    };
  } finally {
    webdavBusy.value = false;
  }
}

async function saveWebdav(): Promise<void> {
  webdavBusy.value = true;
  message.value = "";
  try {
    const response = await fetch("/api/settings/webdav", {
      method: "PATCH",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({
        url: webdavForm.url,
        user: webdavForm.user,
        password: webdavForm.password,
      }),
    });
    const payload = (await response.json()) as WebdavInfo & { message?: string };
    if (!response.ok) throw new Error(payload.message ?? "保存失败");
    webdavInfo.value = payload;
    webdavForm.password = "";
    webdavOpen.value = false;
    message.value = "WebDAV 配置已保存；下次备份会自动上传到坚果云。";
    await load();
  } catch (error) {
    message.value = `WebDAV 保存失败：${error instanceof Error ? error.message : String(error)}`;
  } finally {
    webdavBusy.value = false;
  }
}

async function changePassword(): Promise<void> {
  if (pwdForm.next.length < 8) {
    message.value = "新密码至少 8 位";
    return;
  }
  if (pwdForm.next !== pwdForm.confirm) {
    message.value = "两次输入的新密码不一致";
    return;
  }
  pwdBusy.value = true;
  try {
    const response = await fetch("/api/auth/password", {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({ current: pwdForm.current, next: pwdForm.next }),
    });
    const payload = (await response.json()) as { message?: string };
    if (!response.ok) throw new Error(payload.message ?? "改密失败");
    message.value = "密码已修改，请用新密码重新登录。";
    window.setTimeout(() => window.location.reload(), 800);
  } catch (error) {
    message.value = `改密失败：${error instanceof Error ? error.message : String(error)}`;
  } finally {
    pwdBusy.value = false;
  }
}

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
    const payload = (await response.json()) as { batchNo?: string; message?: string };
    if (!response.ok) throw new Error(payload.message ?? "导入失败");
    message.value = `导入完成：${payload.batchNo ?? ""}`;
    await load();
  } catch (error) {
    message.value = `导入失败：${error instanceof Error ? error.message : String(error)}`;
  } finally {
    busy.value = false;
    input.value = "";
  }
}

function scrollTo(id: string): void {
  document.getElementById(id)?.scrollIntoView({ behavior: "smooth", block: "start" });
}

async function openCard(key: string): Promise<void> {
  if (key === "auth") {
    try {
      authInfo.value = (await fetch("/api/auth/status").then((r) =>
        r.json(),
      )) as typeof authInfo.value;
    } catch {
      authInfo.value = { needsSetup: false, authenticated: false, authRequired: false };
    }
    authOpen.value = true;
  } else if (key === "backup") {
    scrollTo("settings-backup");
  } else if (key === "ocr") {
    if (ocrInfo.value) {
      ocrForm.apiUrl = ocrInfo.value.apiUrl;
      ocrForm.model = ocrInfo.value.model;
      ocrForm.companyNames = (ocrInfo.value.companyNames ?? []).join("、");
    }
    ocrForm.apiKey = "";
    message.value = "";
    ocrOpen.value = true;
  } else if (key === "export") {
    scrollTo("settings-export");
  } else if (key === "system") {
    systemOpen.value = true;
  }
}

function usageText(): string {
  const usage = ocrInfo.value?.usage;
  if (!usage) return "本月用量读取中";
  const amount = (usage.estimatedCents / 100).toFixed(2);
  const limit = (usage.limitCents / 100).toFixed(2);
  const state =
    usage.state === "over"
      ? "已超预算（仅告警，不阻断）"
      : usage.state === "warning"
        ? "接近预算"
        : "正常";
  return `本月 OCR：${usage.calls} 次 · 预计 ¥${amount} / 预算 ¥${limit} · ${state}`;
}

async function resetOcrUsage(): Promise<void> {
  const reason = window.prompt("重置本月 OCR 计数的原因");
  if (reason === null) return;
  const response = await fetch("/api/settings/ocr/usage/reset", {
    method: "POST",
    headers: { "content-type": "application/json" },
    body: JSON.stringify({ reason }),
  });
  const payload = (await response.json().catch(() => ({}))) as { message?: string };
  if (!response.ok) {
    message.value = payload.message ?? "重置失败";
    return;
  }
  if (ocrInfo.value) ocrInfo.value.usage = payload as typeof ocrInfo.value.usage;
  message.value = "本月 OCR 计数已重置（已写审计）。";
}

async function raiseOcrLimit(): Promise<void> {
  const current = ocrInfo.value?.usage?.limitCents ?? 1000;
  const value = window.prompt("临时提额（元，仅本月）", String(current / 100));
  if (value === null) return;
  const cents = Math.round(Number(value) * 100);
  if (!Number.isFinite(cents) || cents <= 0) {
    message.value = "提额必须是大于 0 的金额";
    return;
  }
  const reason = window.prompt("提额原因") ?? "";
  const response = await fetch("/api/settings/ocr/limit", {
    method: "POST",
    headers: { "content-type": "application/json" },
    body: JSON.stringify({ limitCents: cents, reason }),
  });
  const payload = (await response.json().catch(() => ({}))) as { message?: string };
  if (!response.ok) {
    message.value = payload.message ?? "提额失败";
    return;
  }
  if (ocrInfo.value) ocrInfo.value.usage = payload as typeof ocrInfo.value.usage;
  message.value = `本月 OCR 预算已调整为 ¥${(cents / 100).toFixed(2)}（已写审计）。`;
}

async function saveOcr(): Promise<void> {
  ocrBusy.value = true;
  message.value = "";
  try {
    const response = await fetch("/api/settings/ocr", {
      method: "PATCH",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({
        apiUrl: ocrForm.apiUrl,
        model: ocrForm.model,
        apiKey: ocrForm.apiKey,
        companyNames: ocrForm.companyNames
          .split(/[、,，;；\n]/)
          .map((name) => name.trim())
          .filter(Boolean),
      }),
    });
    const payload = (await response.json()) as { message?: string };
    if (!response.ok) throw new Error(payload.message ?? "保存失败");
    ocrInfo.value = payload as typeof ocrInfo.value;
    ocrForm.apiKey = "";
    ocrOpen.value = false;
    message.value = "OCR 配置已保存；现在可以到单据附件上点 OCR 发起真实识别。";
  } catch (error) {
    message.value = `OCR 配置保存失败：${error instanceof Error ? error.message : String(error)}`;
  } finally {
    ocrBusy.value = false;
  }
}

async function logout(): Promise<void> {
  await fetch("/api/auth/logout", { method: "POST" });
  window.location.reload();
}

onMounted(load);
</script>

<template>
  <div class="p-content p-settings-content">
    <div class="p-page-head">
      <div>
        <h1>设置<span class="p-proto">V5</span></h1>
        <p>认证 / 备份恢复 / OCR / 导出 / 系统信息；导入导出只做单向，不做同步</p>
      </div>
      <div class="p-page-actions">
        <button class="p-btn" type="button" :disabled="busy" @click="createBackup">
          <PIcon name="database" :size="14" />立即备份
        </button>
        <button class="p-btn" type="button" @click="load">
          <PIcon name="refresh" :size="14" />刷新
        </button>
      </div>
    </div>

    <div v-if="message" class="p-inline-note">{{ message }}</div>

    <div class="p-settings-grid">
      <article
        v-for="card in cards"
        :key="card.key"
        class="p-card p-settings-card is-clickable"
        role="button"
        tabindex="0"
        @click="openCard(card.key)"
        @keydown.enter="openCard(card.key)"
      >
        <div class="p-settings-icon" :class="card.tone"><PIcon :name="card.icon" :size="17" /></div>
        <div class="p-settings-copy">
          <b>{{ card.title }}</b>
          <p>{{ card.desc }}</p>
          <span class="p-settings-status" :class="card.tone">{{ card.status }}</span>
        </div>
      </article>
    </div>

    <section id="settings-export" class="p-card">
      <div class="p-card-head">
        <div class="p-card-title">导出中心 <span>CSV</span></div>
        <span class="p-card-sub">服务端直接生成，带 UTF-8 BOM 兼容 Excel</span>
      </div>
      <div class="p-export-links">
        <button class="p-btn" type="button" @click="download('/api/exports/documents.csv')">
          <PIcon name="receipt" :size="14" />单据
        </button>
        <button class="p-btn" type="button" @click="download('/api/exports/payments.csv')">
          <PIcon name="wallet" :size="14" />资金流水
        </button>
        <button class="p-btn" type="button" @click="download('/api/exports/trial-balance.csv')">
          <PIcon name="calculator" :size="14" />试算平衡
        </button>
        <button class="p-btn" type="button" @click="download('/api/exports/parties.csv')">
          <PIcon name="users" :size="14" />往来
        </button>
        <button class="p-btn" type="button" @click="download('/api/exports/projects.csv')">
          <PIcon name="layers" :size="14" />项目
        </button>
      </div>
    </section>

    <section class="p-card">
      <div class="p-card-head">
        <div class="p-card-title">导入中心 <span>JSON</span></div>
        <span class="p-card-sub">主数据 / 期初余额 / 一次性单据</span>
      </div>
      <div class="p-import-row">
        <PSelect v-model="importKind" :options="IMPORT_KIND_OPTIONS" />
        <label class="p-btn primary">
          选择 JSON 文件
          <input type="file" accept=".json,application/json" hidden @change="importFile" />
        </label>
      </div>
      <div v-if="batches.length" class="p-modal-table">
        <div class="p-modal-row head">
          <span>批次</span><span>类型</span><span>行数</span><span>成功</span><span>失败</span
          ><span>时间</span>
        </div>
        <div v-for="batch in batches" :key="batch.batchNo" class="p-modal-row">
          <span class="num">{{ batch.batchNo }}</span
          ><span>{{ batch.kind }}</span
          ><span class="num">{{ batch.totalRows }}</span
          ><span class="num">{{ batch.okRows }}</span
          ><span class="num" :class="{ danger: batch.errorRows }">{{ batch.errorRows }}</span
          ><span>{{ batch.createdAt }}</span>
        </div>
      </div>
    </section>

    <section id="settings-backup" class="p-card">
      <div class="p-card-head">
        <div class="p-card-title">
          备份与恢复 <span>{{ backups.length }}</span>
        </div>
        <button class="p-text-btn" type="button" @click="openWebdav">
          WebDAV 配置<PIcon name="chevronRight" :size="10" />
        </button>
      </div>
      <div v-if="backupStatus?.lastRunAt" class="p-inline-note">
        最近备份：{{ backupStatus.lastRunAt }} · 外接盘
        {{ backupStatus.external?.state ?? "未配置" }} · WebDAV
        {{ backupStatus.webdav?.state ?? "未配置" }}
      </div>
      <div v-if="!backups.length" class="p-empty-line">尚未备份。点击「立即备份」生成第一份。</div>
      <div v-for="backup in backups" :key="backup.backup" class="p-backup-row">
        <div>
          <b>{{ backup.backup }}</b>
          <span
            >{{ backup.manifest?.createdAt ?? "" }} ·
            {{ Math.round(backup.dbBytes / 1024) }} KB</span
          >
        </div>
        <button class="p-text-btn" type="button" @click="stageRestore(backup.backup)">
          暂存恢复<PIcon name="chevronRight" :size="10" />
        </button>
      </div>
      <div class="p-card-head p-archive-head">
        <div class="p-card-title">
          归档文件 <span>{{ archives.length }}</span>
        </div>
        <span class="p-card-sub">.tar.gz · 保留 10 年 · 可解压恢复</span>
      </div>
      <div v-if="!archives.length" class="p-empty-line">
        暂无归档。点击「立即备份」生成 tar.gz。
      </div>
      <div v-for="archive in archives" :key="archive.archive" class="p-backup-row">
        <div>
          <b>{{ archive.file }}</b>
          <span>{{ archive.modifiedAt }} · {{ Math.round(archive.bytes / 1024) }} KB</span>
        </div>
        <button class="p-text-btn" type="button" @click="stageArchiveRestore(archive.archive)">
          从归档恢复<PIcon name="chevronRight" :size="10" />
        </button>
      </div>
    </section>

    <div v-if="ocrOpen" class="p-modal-scrim" @click.self="ocrOpen = false">
      <div class="p-modal" role="dialog" aria-modal="true" aria-label="云端 OCR 配置">
        <div class="p-modal-head">
          <div>
            <b>云端 OCR 配置</b>
            <span>OpenAI 兼容 vision；Key 只存服务端，不回显</span>
          </div>
          <button type="button" aria-label="关闭" @click="ocrOpen = false">×</button>
        </div>
        <div class="p-field-row">
          <label>API 地址</label>
          <input
            v-model="ocrForm.apiUrl"
            class="p-field-input"
            placeholder="https://api.deepseek.com/chat/completions"
          />
        </div>
        <div class="p-field-row">
          <label>模型</label>
          <input v-model="ocrForm.model" class="p-field-input" placeholder="deepseek-flash" />
        </div>
        <div class="p-field-row">
          <label>本公司名称</label>
          <input
            v-model="ocrForm.companyNames"
            class="p-field-input"
            placeholder="多个用、分隔，如：保定慕轩新能源科技有限公司、蠡县瑞轩新能源科技有限公司"
          />
        </div>
        <div class="p-field-row">
          <label>API Key</label>
          <input
            v-model="ocrForm.apiKey"
            class="p-field-input"
            type="password"
            autocomplete="off"
            :placeholder="ocrInfo?.keySet ? '已设置，留空表示不修改' : 'sk-...'"
          />
        </div>
        <div v-if="ocrInfo?.envKey" class="p-inline-note">
          当前 Key 来自环境变量 `CENTER_OCR_API_KEY`；环境变量优先于页面配置。
        </div>
        <div class="p-inline-note">
          本公司名称用于判断发票收付方向：购买方是本公司记付款，销售方是本公司记收款；匹配不上时方向留空并提示人工确认。
        </div>
        <div class="p-inline-note">
          OCR 走查：保存后打开单据 → 上传真实发票图片 → 点附件行的「OCR」。
        </div>
        <div class="p-inline-note" :class="{ danger: ocrInfo?.usage?.state === 'over' }">
          {{ usageText() }}
        </div>
        <div class="p-inline-note">
          <button class="p-text-btn" type="button" @click="resetOcrUsage">重置本月计数</button>
          <button class="p-text-btn" type="button" @click="raiseOcrLimit">临时提额</button>
        </div>
        <div class="p-settings-modal-foot">
          <button class="p-btn" type="button" @click="ocrOpen = false">取消</button>
          <button class="p-btn primary" type="button" :disabled="ocrBusy" @click="saveOcr">
            {{ ocrBusy ? "保存中…" : "保存配置" }}
          </button>
        </div>
      </div>
    </div>

    <div v-if="webdavOpen" class="p-modal-scrim" @click.self="webdavOpen = false">
      <div class="p-modal" role="dialog" aria-modal="true" aria-label="WebDAV 配置">
        <div class="p-modal-head">
          <div>
            <b>WebDAV 云端备份</b>
            <span>坚果云 20G / 不限流量；密码只存服务端，不回显</span>
          </div>
          <button type="button" aria-label="关闭" @click="webdavOpen = false">×</button>
        </div>
        <div class="p-field-row">
          <label>WebDAV 地址</label>
          <input
            v-model="webdavForm.url"
            class="p-field-input"
            placeholder="https://dav.jianguoyun.com/dav"
          />
        </div>
        <div class="p-field-row">
          <label>账号</label>
          <input
            v-model="webdavForm.user"
            class="p-field-input"
            autocomplete="username"
            placeholder="you@example.com"
          />
        </div>
        <div class="p-field-row">
          <label>应用密码</label>
          <input
            v-model="webdavForm.password"
            class="p-field-input"
            type="password"
            autocomplete="new-password"
            :placeholder="webdavInfo?.passwordSet ? '已设置，留空表示不修改' : '坚果云应用密码'"
          />
        </div>
        <div v-if="webdavInfo?.envPassword" class="p-inline-note">
          当前密码来自环境变量 `CENTER_WEBDAV_PASSWORD`，环境变量优先于页面配置。
        </div>
        <div v-if="webdavTest" class="p-inline-note" :class="{ danger: !webdavTest.ok }">
          连接测试：{{ webdavTest.ok ? "成功" : "失败" }}
          <span v-if="webdavTest.status"> · HTTP {{ webdavTest.status }}</span>
          <span v-if="webdavTest.message"> · {{ webdavTest.message }}</span>
        </div>
        <div class="p-inline-note">
          保存后下次备份自动上传到 `V5/YYYY/MM/`。密码也可存入 Keychain： `security
          add-generic-password -U -s com.voucherstudio.v5 -a webdav_password -w
          '&lt;应用密码&gt;'`。
        </div>
        <div class="p-settings-modal-foot">
          <button class="p-btn" type="button" :disabled="webdavBusy" @click="testWebdav">
            测试连接
          </button>
          <button class="p-btn" type="button" @click="webdavOpen = false">取消</button>
          <button class="p-btn primary" type="button" :disabled="webdavBusy" @click="saveWebdav">
            {{ webdavBusy ? "处理中…" : "保存配置" }}
          </button>
        </div>
      </div>
    </div>

    <div v-if="authOpen" class="p-modal-scrim" @click.self="authOpen = false">
      <div class="p-modal" role="dialog" aria-modal="true" aria-label="认证与会话">
        <div class="p-modal-head">
          <div>
            <b>认证与会话</b>
            <span>单用户 owner；Cookie session</span>
          </div>
          <button type="button" aria-label="关闭" @click="authOpen = false">×</button>
        </div>
        <div class="p-field-row">
          <label>首启设置</label>
          <div class="p-field-value">{{ authInfo?.needsSetup ? "需要设置密码" : "已完成" }}</div>
        </div>
        <div class="p-field-row">
          <label>当前会话</label>
          <div class="p-field-value">{{ authInfo?.authenticated ? "已登录" : "未登录" }}</div>
        </div>
        <div class="p-field-row">
          <label>登录要求</label>
          <div class="p-field-value">{{ authInfo?.authRequired ? "已开启" : "本地开发关闭" }}</div>
        </div>
        <div class="p-inline-note">
          连续 5 次密码错误会锁定 5 分钟；改密后所有会话失效。开发态 `CENTER_AUTH=off`，生产必须
          `on`。
        </div>
        <template v-if="authInfo?.authenticated">
          <div class="p-field-row">
            <label>当前密码</label>
            <input
              v-model="pwdForm.current"
              class="p-field-input"
              type="password"
              autocomplete="current-password"
            />
          </div>
          <div class="p-field-row">
            <label>新密码</label>
            <input
              v-model="pwdForm.next"
              class="p-field-input"
              type="password"
              autocomplete="new-password"
              placeholder="至少 8 位"
            />
          </div>
          <div class="p-field-row">
            <label>确认新密码</label>
            <input
              v-model="pwdForm.confirm"
              class="p-field-input"
              type="password"
              autocomplete="new-password"
            />
          </div>
        </template>
        <div class="p-settings-modal-foot">
          <button class="p-btn" type="button" @click="authOpen = false">关闭</button>
          <button
            v-if="authInfo?.authenticated"
            class="p-btn primary"
            type="button"
            :disabled="pwdBusy"
            @click="changePassword"
          >
            {{ pwdBusy ? "提交中…" : "修改密码" }}
          </button>
          <button v-if="authInfo?.authenticated" class="p-btn" type="button" @click="logout">
            退出登录
          </button>
        </div>
      </div>
    </div>

    <div v-if="systemOpen" class="p-modal-scrim" @click.self="systemOpen = false">
      <div class="p-modal" role="dialog" aria-modal="true" aria-label="系统信息">
        <div class="p-modal-head">
          <div>
            <b>系统信息</b>
            <span>V5 · SQLite · center-server</span>
          </div>
          <button type="button" aria-label="关闭" @click="systemOpen = false">×</button>
        </div>
        <div class="p-field-row">
          <label>健康</label>
          <div class="p-field-value">{{ health?.ok ? "正常" : "异常" }}</div>
        </div>
        <div class="p-field-row">
          <label>版本</label>
          <div class="p-field-value">{{ health?.version ?? "—" }}</div>
        </div>
        <div class="p-field-row">
          <label>Schema</label>
          <div class="p-field-value">v{{ health?.schemaVersion ?? "—" }}</div>
        </div>
        <div class="p-field-row">
          <label>表 / 视图</label>
          <div class="p-field-value">{{ health?.tables ?? "—" }} / {{ health?.views ?? "—" }}</div>
        </div>
        <div class="p-settings-modal-foot">
          <button class="p-btn" type="button" @click="systemOpen = false">关闭</button>
        </div>
      </div>
    </div>

    <section class="p-card p-settings-note">
      <div class="p-card-head">
        <div class="p-card-title">v5 边界</div>
        <span class="p-card-sub">不再出现的能力</span>
      </div>
      <div class="p-boundary-grid">
        <div><PIcon name="close" :size="12" />WPS 双向同步 / 13 张同步表</div>
        <div><PIcon name="close" :size="12" />旧台账 CSV 对账</div>
        <div><PIcon name="close" :size="12" />重复项处置 / document_links</div>
        <div><PIcon name="close" :size="12" />增强图片 / 裁剪</div>
        <div><PIcon name="close" :size="12" />旧路由重定向</div>
        <div><PIcon name="close" :size="12" />gl_balances 双轨</div>
      </div>
    </section>
  </div>
</template>

<style scoped>
.p-inline-note {
  margin-bottom: 12px;
  padding: 8px 12px;
  border: 1px solid #c7d7ff;
  border-radius: 8px;
  background: #f2f6ff;
  color: #274690;
  font-size: 11px;
}
.p-export-links {
  display: flex;
  flex-wrap: wrap;
  gap: 8px;
}
.p-import-row {
  display: flex;
  align-items: center;
  gap: 8px;
  margin-bottom: 10px;
}
.p-import-row .p-select {
  max-width: 360px;
}
.p-empty-line {
  padding: 18px;
  color: var(--p-muted);
  font-size: 11px;
  text-align: center;
}
.p-backup-row {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 10px;
  padding: 10px 0;
  border-top: 1px solid var(--p-line-2);
}
.p-backup-row div {
  display: flex;
  flex-direction: column;
  gap: 2px;
}
.p-backup-row b {
  font-size: 11.5px;
}
.p-backup-row span {
  color: var(--p-muted);
  font-size: 10px;
}
.p-settings-card.is-clickable {
  cursor: pointer;
}
.p-settings-card.is-clickable:hover {
  border-color: var(--p-accent);
  box-shadow: 0 8px 24px -18px rgba(46, 91, 255, 0.5);
}
.p-archive-head {
  margin-top: 18px;
  padding-top: 14px;
  border-top: 1px solid var(--p-line);
}
.p-settings-modal-foot {
  display: flex;
  justify-content: flex-end;
  gap: 8px;
  margin-top: 14px;
  padding-top: 12px;
  border-top: 1px solid var(--p-line);
}
</style>

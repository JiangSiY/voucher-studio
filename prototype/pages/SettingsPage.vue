<script setup lang="ts">
import PIcon from "../PIcon.vue";

const emit = defineEmits<{ "open-dialog": [kind: "import" | "export"] }>();

const cards = [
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
    desc: "voucher.db + attachments + cache.db 一致性；cache.db 不进备份。",
    status: "上次 10-30 23:00",
    tone: "ok",
    icon: "database",
  },
  {
    key: "ocr",
    title: "云端 OCR",
    desc: "Key 只存服务端，不回显；只保留原图，不做增强/裁剪。",
    status: "DeepSeek · 已配置",
    tone: "ok",
    icon: "sparkles",
  },
  {
    key: "export",
    title: "导出默认",
    desc: "WPS 列序 / PDF 模板 / Excel 默认期间；只保留单向导出。",
    status: "WPS · PDF · Excel",
    tone: "info",
    icon: "download",
  },
  {
    key: "system",
    title: "系统信息",
    desc: "v5 · SQLite · center-server · 附件目录 / 健康检查。",
    status: "健康",
    tone: "ok",
    icon: "info",
  },
];
</script>

<template>
  <div class="p-content">
    <div class="p-page-head">
      <div>
        <h1>设置<span class="p-proto">V5</span></h1>
        <p>认证 / 备份恢复 / OCR / 导出默认 / 系统信息；导入导出只做单向，不做同步</p>
      </div>
      <div class="p-page-actions">
        <button class="p-btn" type="button" @click="emit('open-dialog', 'import')">
          <PIcon name="upload" :size="14" />导入中心
        </button>
        <button class="p-btn" type="button" @click="emit('open-dialog', 'export')">
          <PIcon name="download" :size="14" />导出中心
        </button>
      </div>
    </div>

    <div class="p-settings-grid">
      <article v-for="card in cards" :key="card.key" class="p-card p-settings-card">
        <div class="p-settings-icon" :class="card.tone"><PIcon :name="card.icon" :size="17" /></div>
        <div class="p-settings-copy">
          <b>{{ card.title }}</b>
          <p>{{ card.desc }}</p>
          <span class="p-settings-status" :class="card.tone">{{ card.status }}</span>
        </div>
        <button class="p-text-btn" type="button">
          配置<PIcon name="chevronRight" :size="10" />
        </button>
      </article>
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

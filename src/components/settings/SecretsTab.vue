<script setup lang="ts">
/**
 * 设置 → 密钥管理：系统凭据库（Windows 凭据管理器）读写。
 * 草稿与状态跨 Tab 共享（备份 Tab 的 WebDAV「设置密码」读取同一份草稿）。
 */
import { onMounted } from "vue";
import { api } from "../../api/client";
import FluentIcon from "../FluentIcon.vue";
import { toast, toastError } from "../../stores/toast";
import { refreshSecrets, secretDrafts, secrets } from "../../composables/secretDrafts";
import { useSecretSave } from "../../composables/useSecretSave";

async function removeSecret(alias: string) {
  try {
    await api.deleteSecret(alias);
    await refreshSecrets();
    toast.success("已删除");
  } catch (e) {
    toastError(e);
  }
}

onMounted(async () => {
  try {
    await refreshSecrets();
  } catch (e) {
    toastError(e);
  }
});
</script>

<template>
  <div class="fluent-panel">
    <div class="fluent-panel-header"><h3>密钥管理</h3></div>
    <div class="fluent-panel-body">
      <div class="callout info">
        <span class="ci"><FluentIcon name="lock" :size="18" /></span>
        <div class="ct">
          <strong>密钥保存在服务端当前凭据后端</strong>：`center-server` 用
          `config/secrets.json`（0600），本机开发/测试可用系统钥匙串；不写进 `app.json`。
          换机器或换后端需要重新录入。
        </div>
      </div>
      <div v-for="s in secrets" :key="s.alias" class="field settings-box">
        <label
          >{{ s.label }}
          <span class="tag" :class="s.exists ? 'tag-success' : 'tag-muted'">{{
            s.exists ? "已设置" : "未设置"
          }}</span></label
        >
        <div class="settings-inline">
          <input
            v-model="secretDrafts[s.alias]"
            class="input settings-grow"
            type="password"
            autocomplete="new-password"
            :placeholder="s.exists ? '输入新值覆盖' : '输入密钥'"
          />
          <button class="btn btn-primary" @click="useSecretSave(s.alias)">保存</button>
          <button class="btn" :disabled="!s.exists" @click="removeSecret(s.alias)">删除</button>
        </div>
      </div>
    </div>
  </div>
</template>

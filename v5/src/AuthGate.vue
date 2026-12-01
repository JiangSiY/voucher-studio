<script setup lang="ts">
import { computed, ref } from "vue";

const props = defineProps<{ needsSetup: boolean }>();
const password = ref("");
const confirm = ref("");
const busy = ref(false);
const error = ref("");

const title = computed(() => (props.needsSetup ? "首次使用：设置访问密码" : "登录 Voucher Studio"));
const hint = computed(() =>
  props.needsSetup ? "密码至少 8 位。首次设置后，同一浏览器会话保持 30 天。" : "输入访问密码继续。",
);

async function submit(): Promise<void> {
  if (busy.value) return;
  error.value = "";
  if (props.needsSetup && password.value !== confirm.value) {
    error.value = "两次输入的密码不一致";
    return;
  }
  if (password.value.length < 8) {
    error.value = "密码至少 8 位";
    return;
  }
  busy.value = true;
  try {
    const path = props.needsSetup ? "/api/auth/setup" : "/api/auth/login";
    const response = await fetch(path, {
      method: "POST",
      credentials: "same-origin",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({ password: password.value }),
    });
    if (!response.ok) {
      const payload = (await response.json().catch(() => ({}))) as { message?: string };
      throw new Error(payload.message ?? `${response.status} ${response.statusText}`);
    }
    window.location.reload();
  } catch (e) {
    error.value = e instanceof Error ? e.message : String(e);
  } finally {
    busy.value = false;
  }
}
</script>

<template>
  <div class="auth-gate">
    <div class="auth-card">
      <div class="auth-brand">
        <div class="auth-logo"></div>
        <div>
          <b>凭证中心</b>
          <span>Voucher Studio V5</span>
        </div>
      </div>
      <h1>{{ title }}</h1>
      <p>{{ hint }}</p>
      <label>
        <span>访问密码</span>
        <input
          v-model="password"
          type="password"
          autocomplete="current-password"
          @keydown.enter="submit"
        />
      </label>
      <label v-if="needsSetup">
        <span>确认密码</span>
        <input
          v-model="confirm"
          type="password"
          autocomplete="new-password"
          @keydown.enter="submit"
        />
      </label>
      <div v-if="error" class="auth-error">{{ error }}</div>
      <button type="button" :disabled="busy" @click="submit">
        {{ busy ? "处理中…" : needsSetup ? "设置并进入" : "登录" }}
      </button>
      <small>数据仅保存在本机；V5 不读取旧 v4 数据库。</small>
    </div>
  </div>
</template>

<style scoped>
.auth-gate {
  display: grid;
  place-items: center;
  min-height: 100vh;
  background: radial-gradient(900px 500px at 20% 0%, #1b2742 0%, #0b0f19 55%);
  color: #f5f7fb;
  font-family: var(--p-font, system-ui, sans-serif);
}
.auth-card {
  width: min(420px, calc(100vw - 40px));
  padding: 28px;
  border: 1px solid rgba(255, 255, 255, 0.1);
  border-radius: 18px;
  background: rgba(17, 24, 39, 0.92);
  box-shadow: 0 30px 80px rgba(0, 0, 0, 0.35);
}
.auth-brand {
  display: flex;
  align-items: center;
  gap: 10px;
  margin-bottom: 24px;
}
.auth-logo {
  width: 34px;
  height: 34px;
  border-radius: 10px;
  background: linear-gradient(135deg, #4d74ff, #7c3aed);
}
.auth-brand b {
  display: block;
  font-size: 14px;
}
.auth-brand span {
  color: #8b96aa;
  font-size: 11px;
}
h1 {
  margin: 0 0 8px;
  font-size: 22px;
  letter-spacing: -0.02em;
}
p {
  margin: 0 0 20px;
  color: #9aa5b8;
  font-size: 12.5px;
  line-height: 1.6;
}
label {
  display: block;
  margin-bottom: 12px;
}
label span {
  display: block;
  margin-bottom: 6px;
  color: #cbd5e1;
  font-size: 11.5px;
}
input {
  width: 100%;
  height: 40px;
  padding: 0 12px;
  border: 1px solid rgba(255, 255, 255, 0.14);
  border-radius: 9px;
  background: rgba(255, 255, 255, 0.04);
  color: #fff;
  font: inherit;
  outline: none;
}
input:focus {
  border-color: #4d74ff;
  box-shadow: 0 0 0 3px rgba(77, 116, 255, 0.18);
}
button {
  width: 100%;
  height: 42px;
  margin-top: 8px;
  border: 0;
  border-radius: 9px;
  background: #2e5bff;
  color: #fff;
  font: inherit;
  font-weight: 600;
  cursor: pointer;
}
button:disabled {
  opacity: 0.6;
  cursor: default;
}
.auth-error {
  margin-bottom: 10px;
  padding: 8px 10px;
  border-radius: 8px;
  background: rgba(220, 38, 38, 0.14);
  color: #fca5a5;
  font-size: 11.5px;
}
small {
  display: block;
  margin-top: 16px;
  color: #64748b;
  font-size: 10.5px;
  line-height: 1.5;
}
</style>

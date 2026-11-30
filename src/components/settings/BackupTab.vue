<script setup lang="ts">
/**
 * 设置 → 备份与同步：自动备份、异盘双写、关闭前备份、备份加密（v0.13）、
 * 分层保留 GFS、WebDAV 云备份与连接测试。
 * draftCfg 为共享编辑缓冲（stores/settingsDraft，体检 #22 单向流改造）：
 * Tab 不再接收可变 cfg prop，而是读写共享 store 状态，保存由设置页整体提交。
 */
import { ref } from "vue";
import { storeToRefs } from "pinia";
import { api, errMsg } from "../../api/client";
import FluentIcon from "../FluentIcon.vue";
import { toast, toastError } from "../../stores/toast";
import { useConfigStore } from "../../stores/config";
import { withLiveAppearance } from "../../composables/liveAppearance";
import { useSecretSave } from "../../composables/useSecretSave";
import { useSettingsDraft } from "../../stores/settingsDraft";

const { cfg: draftCfg } = storeToRefs(useSettingsDraft());
const configStore = useConfigStore();

// 网页版没有系统目录对话框：直接填服务器上的绝对路径（备份文件写在跑服务的那台机器上）。
// 空串 = 不启用异盘双写；保存后由服务端校验目录可写。
function pickSecondaryDir() {
  const dir = window.prompt(
    "异盘双写目录：填服务器上的绝对路径（留空表示不启用）",
    draftCfg.value.backup.secondaryDir ?? "",
  );
  if (dir === null) return;
  draftCfg.value.backup.secondaryDir = dir.trim();
}

// WebDAV 密码写入凭据库后同步 passwordSet 标记（草稿在「密钥管理」Tab 录入；
// 体检 Q-15 收口到 useSecretSave，且仅成功时打标——避免「保存失败却显示已保存」）
async function saveWebdavPassword() {
  const saved = await useSecretSave("webdav_password");
  if (saved) {
    draftCfg.value.backup.webdav.passwordSet = true;
  }
}

// WebDAV 连接测试：先保存当前配置（后端读已落盘配置），再 PROPFIND 远端
const webdavTesting = ref(false);
const webdavTestResult = ref<{ ok: boolean; text: string } | null>(null);

async function testWebdavConnection() {
  if (webdavTesting.value) return;
  webdavTesting.value = true;
  webdavTestResult.value = null;
  try {
    // 共享缓冲含全部 Tab 尚未提交的修改（与原 props 共享 buffer 语义一致）——
    // 所以这一步**会把当前草稿整包落盘**。措辞里必须讲清楚（否则用户以为只是"测一下连接"）。
    // 侧栏宽度/收起这两项不在草稿的编辑范围里，走 withLiveAppearance 用当前值覆盖，
    // 否则「先收起侧栏 → 点一次测试连接」会把它回退（2026-10-16 界面细节审查）。
    await configStore.save(withLiveAppearance(draftCfg.value, configStore.config?.appearance));
    const count = await api.testWebdav();
    const text = `连接成功，远端已有 ${count} 份备份（当前设置已一并保存）`;
    webdavTestResult.value = { ok: true, text };
    toast.success(`WebDAV 连接成功，远端已有 ${count} 份备份（当前设置已保存）`);
  } catch (e) {
    webdavTestResult.value = { ok: false, text: errMsg(e) };
    toastError(e);
  } finally {
    webdavTesting.value = false;
  }
}
</script>

<template>
  <div class="fluent-panel">
    <div class="fluent-panel-body">
      <div class="settings-head">
        <div>
          <div class="settings-caption-strong">自动备份</div>
          <div class="settings-caption">应用运行期间按间隔自动打包数据库、配置与全部附件原图</div>
        </div>
        <label class="toggle">
          <input type="checkbox" v-model="draftCfg.backup.autoEnabled" />
          <span class="slider"></span>
        </label>
      </div>
      <div class="form-grid">
        <div class="field">
          <label>备份间隔（小时）</label>
          <input
            v-model.number="draftCfg.backup.intervalHours"
            type="number"
            min="1"
            class="input"
          />
          <div class="desc">每份备份含 sha256 完整性清单，恢复前自动校验。</div>
        </div>
        <div class="field">
          <label>备用份目录（异盘双写）</label>
          <div class="settings-inline">
            <input
              v-model="draftCfg.backup.secondaryDir"
              class="input mono"
              placeholder="如 D:\VoucherBackups（Windows）或 /Volumes/备份（macOS），留空不启用"
            />
            <button class="btn" @click="pickSecondaryDir">选择…</button>
          </div>
          <div class="desc">
            建议指向另一块物理盘或移动硬盘：本盘故障时备份仍在。该目录同样应用下方保留策略。
          </div>
        </div>
      </div>
      <div class="settings-head settings-head--tight">
        <div>
          <div class="settings-caption-strong">关闭前自动备份</div>
          <div class="settings-caption">
            每次退出应用前执行一次本地快速备份（跳过 WebDAV/异盘双写，避免关闭卡顿）；60
            分钟内已备份则跳过
          </div>
        </div>
        <label class="toggle">
          <input type="checkbox" v-model="draftCfg.backup.autoBackupOnClose" />
          <span class="slider"></span>
        </label>
      </div>

      <!-- v0.14-A：备份加密（age 信封 AEAD 整文件密封；密码存凭据管理器） -->
      <div class="settings-head settings-head--tight">
        <div>
          <div class="settings-caption-strong">备份加密 <FluentIcon name="lock" :size="14" /></div>
          <div class="settings-caption">
            开启后备份文件以 age 加密（ChaCha20-Poly1305 AEAD）整文件密封保护（本地 / 异盘 / WebDAV
            云端全覆盖），恢复时自动解密。 密码在「密钥管理 → 备份加密密码」设置，<strong
              class="settings-warn"
              >忘记密码将无法恢复备份，请牢记</strong
            >。 旧版备份（含 v0.13 AES 加密备份）仍可兼容恢复。
          </div>
        </div>
        <label class="toggle">
          <input type="checkbox" v-model="draftCfg.backup.encrypted" />
          <span class="slider"></span>
        </label>
      </div>
      <div v-if="!draftCfg.backup.encrypted" class="callout warning" role="status">
        <div class="ct">
          备份当前为明文：数据库、配置与附件会以可读 zip
          落盘/上传。建议在「密钥管理」设置备份密码后开启加密。
        </div>
      </div>
      <div class="field">
        <label>分层保留（日 / 周 / 月）</label>
        <div class="settings-inline">
          <input
            v-model.number="draftCfg.backup.keepDaily"
            type="number"
            min="0"
            class="input settings-narrow-sm"
          />
          <span class="settings-aside">天每日备</span>
          <input
            v-model.number="draftCfg.backup.keepWeekly"
            type="number"
            min="0"
            class="input settings-narrow-sm"
          />
          <span class="settings-aside">周每周备</span>
          <input
            v-model.number="draftCfg.backup.keepMonthly"
            type="number"
            min="0"
            class="input settings-narrow-sm"
          />
          <span class="settings-aside">月每月备</span>
        </div>
        <div class="desc">
          祖父-父-子（GFS）策略：近 {{ draftCfg.backup.keepDaily }} 天全保留，再留
          {{ draftCfg.backup.keepWeekly }} 周的每周最新一份、{{ draftCfg.backup.keepMonthly }}
          月的每月最新一份。
        </div>
      </div>

      <div class="settings-divider"></div>

      <div class="settings-head">
        <div>
          <div class="settings-caption-strong">WebDAV 云备份</div>
          <div class="settings-caption">每次备份（含手动）自动上传，失败自动重试</div>
        </div>
        <label class="toggle">
          <input type="checkbox" v-model="draftCfg.backup.webdav.enabled" />
          <span class="slider"></span>
        </label>
      </div>
      <div class="form-grid">
        <div class="field">
          <label>服务器地址</label>
          <input
            v-model="draftCfg.backup.webdav.url"
            class="input mono"
            placeholder="https://dav.example.com/voucher/"
          />
        </div>
        <div class="field">
          <label>用户名</label>
          <input v-model="draftCfg.backup.webdav.username" class="input" autocomplete="off" />
        </div>
      </div>
      <div class="form-grid">
        <div class="field">
          <label>密码</label>
          <div class="settings-inline">
            <input
              :value="draftCfg.backup.webdav.passwordSet ? '••••••••（已保存在当前凭据后端）' : ''"
              class="input settings-grow"
              disabled
            />
            <button class="btn" @click="saveWebdavPassword">
              {{ draftCfg.backup.webdav.passwordSet ? "修改" : "设置" }}密码
            </button>
          </div>
          <div class="desc">
            密码只存当前凭据后端（服务端为 `config/secrets.json` 0600）：在「密钥管理」页输入 WebDAV
            密码后点这里落库。
          </div>
          <div
            v-if="draftCfg.backup.webdav.enabled && !draftCfg.backup.webdav.passwordSet"
            class="callout warning"
            role="status"
          >
            <div class="ct">
              当前凭据后端没有 WebDAV 密码：云端备份会失败。请先到「密钥管理」重新录入密码。
            </div>
          </div>
        </div>
        <div class="field">
          <label>远端保留份数</label>
          <input
            v-model.number="draftCfg.backup.webdav.remoteRetention"
            type="number"
            min="0"
            class="input settings-narrow-sm"
          />
          <div class="desc">
            超出删远端最旧（0 = 不清理）。备份文件名含时间戳，按名排序即按时间。
          </div>
        </div>
      </div>
      <div class="settings-head settings-head--flush">
        <div>
          <div class="settings-caption-strong">云端每日一份（流量保护）</div>
          <div class="settings-caption">
            坚果云等免费服务有上传流量配额；开启后当日云端已有备份则跳过上传（本地备份不受影响）
          </div>
        </div>
        <label class="toggle">
          <input type="checkbox" v-model="draftCfg.backup.webdav.onceDaily" />
          <span class="slider"></span>
        </label>
      </div>
      <div class="settings-inline settings-inline--gap12 settings-mt">
        <button class="btn" :disabled="webdavTesting" @click="testWebdavConnection">
          {{ webdavTesting ? "测试中…" : "测试连接" }}
        </button>
        <div
          v-if="webdavTestResult"
          class="callout settings-grow"
          :class="webdavTestResult.ok ? 'success' : 'danger'"
        >
          <span class="ci">{{ webdavTestResult.ok ? "●" : "!" }}</span>
          <div class="ct">{{ webdavTestResult.text }}</div>
        </div>
      </div>
    </div>
  </div>
</template>

<script setup lang="ts">
import { computed, onMounted, ref } from "vue";
import PIcon from "./PIcon.vue";
import AccountingPage from "./pages/AccountingPage.vue";
import DocumentsPage from "./pages/DocumentsPage.vue";
import FundsPage from "./pages/FundsPage.vue";
import MasterDataPage from "./pages/MasterDataPage.vue";
import SettingsPage from "./pages/SettingsPage.vue";
import WorkbenchPage from "./pages/WorkbenchPage.vue";
import {
  accountingTab,
  documents,
  fundsTab,
  globalQuery,
  openDocumentNo,
  showToast,
  toast,
  unallocatedPayments,
} from "./store";
import type { PageKey } from "./types";

const page = ref<PageKey>("workbench");
const sidebarCollapsed = ref(false);
const dialog = ref<"import" | "export" | null>(null);
const importTab = ref<"master" | "opening" | "documents">("master");
const exportTab = ref<"wps" | "pdf" | "excel">("wps");

const PAGE_META: Record<PageKey, { title: string; crumb: string }> = {
  workbench: { title: "工作台", crumb: "今日" },
  documents: { title: "单据", crumb: "全部" },
  funds: { title: "资金", crumb: "流水" },
  parties: { title: "往来", crumb: "往来对象" },
  projects: { title: "项目", crumb: "项目档案" },
  meters: { title: "电表", crumb: "电表与读数" },
  accounting: { title: "会计", crumb: "试算平衡" },
  settings: { title: "设置", crumb: "系统" },
};

const pageMeta = computed(() => PAGE_META[page.value]);
const currentCrumb = computed(() => {
  if (page.value === "funds") {
    return fundsTab.value === "settle"
      ? "核销台"
      : fundsTab.value === "unallocated"
        ? "未核销池"
        : "流水";
  }
  if (page.value === "accounting") {
    return accountingTab.value === "journals"
      ? "记账凭证"
      : accountingTab.value === "accounts"
        ? "科目表"
        : accountingTab.value === "periods"
          ? "期间"
          : "试算平衡";
  }
  return pageMeta.value.crumb;
});

const importBatches = [
  { no: "IMP-2026-0001", type: "主数据", rows: 137, ok: 137, errors: 0, time: "10-01 09:00" },
  { no: "IMP-2026-0002", type: "期初余额", rows: 369, ok: 369, errors: 0, time: "10-01 10:20" },
  { no: "IMP-2026-0003", type: "一次性单据", rows: 14, ok: 12, errors: 2, time: "10-02 14:10" },
];

const exportBatches = [
  { no: "EXP-2026-0001", type: "WPS", rows: 14, time: "10-30 18:00" },
  { no: "EXP-2026-0002", type: "PDF", rows: 7, time: "10-31 09:12" },
];

const VALID_PAGES = new Set<PageKey>([
  "workbench",
  "documents",
  "funds",
  "parties",
  "projects",
  "meters",
  "accounting",
  "settings",
]);

function go(next: PageKey): void {
  page.value = next;
  if (window.location.hash !== `#/${next}`) {
    window.history.replaceState(null, "", `#/${next}`);
  }
}

function goFunds(tab: "payments" | "settle" | "unallocated"): void {
  fundsTab.value = tab;
  go("funds");
}

function goAccounting(tab: "trial" | "journals" | "accounts" | "periods"): void {
  accountingTab.value = tab;
  go("accounting");
}

function openDocument(docNo: string): void {
  openDocumentNo.value = docNo;
  go("documents");
}

function openDialog(kind: "import" | "export"): void {
  dialog.value = kind;
  showToast(kind === "import" ? "导入中心（原型）" : "导出中心（原型）");
}

onMounted(() => {
  const hash = window.location.hash.replace(/^#\/?/, "");
  const pagePart = hash.split("?")[0];
  if (VALID_PAGES.has(pagePart as PageKey)) page.value = pagePart as PageKey;
});
</script>

<template>
  <div class="p-app" :class="{ 'is-collapsed': sidebarCollapsed }">
    <aside class="p-side">
      <div class="p-brand">
        <div class="p-logo" aria-hidden="true"></div>
        <div class="p-brand-copy">
          <b>凭证中心</b>
          <span>VOUCHER V5</span>
        </div>
      </div>

      <nav class="p-nav" aria-label="主导航">
        <button
          class="p-nav-item"
          :class="{ 'is-active': page === 'workbench' }"
          type="button"
          title="工作台"
          @click="go('workbench')"
        >
          <PIcon name="home" />
          <span class="p-label">工作台</span>
        </button>
        <button
          class="p-nav-item"
          :class="{ 'is-active': page === 'documents' }"
          type="button"
          title="单据"
          @click="go('documents')"
        >
          <PIcon name="receipt" />
          <span class="p-label">单据</span>
          <span class="p-badge hot">{{ documents.length }}</span>
        </button>
        <button
          class="p-nav-item"
          :class="{ 'is-active': page === 'funds' }"
          type="button"
          title="资金"
          @click="goFunds('payments')"
        >
          <PIcon name="wallet" />
          <span class="p-label">资金</span>
          <span class="p-badge warn">{{ unallocatedPayments.length }}</span>
        </button>
        <div v-if="page === 'funds'" class="p-subnav">
          <button
            type="button"
            :class="{ 'is-active': fundsTab === 'payments' }"
            @click="goFunds('payments')"
          >
            <span>资金流水</span><span class="count">10</span>
          </button>
          <button
            type="button"
            :class="{ 'is-active': fundsTab === 'settle' }"
            @click="goFunds('settle')"
          >
            <span>核销台</span>
          </button>
          <button
            type="button"
            :class="{ 'is-active': fundsTab === 'unallocated' }"
            @click="goFunds('unallocated')"
          >
            <span>未核销池</span><span class="count">{{ unallocatedPayments.length }}</span>
          </button>
        </div>

        <div class="p-nav-label">资料</div>
        <button
          class="p-nav-item"
          :class="{ 'is-active': page === 'parties' }"
          type="button"
          title="往来"
          @click="go('parties')"
        >
          <PIcon name="users" />
          <span class="p-label">往来</span>
        </button>
        <button
          class="p-nav-item"
          :class="{ 'is-active': page === 'projects' }"
          type="button"
          title="项目"
          @click="go('projects')"
        >
          <PIcon name="layers" />
          <span class="p-label">项目</span>
        </button>
        <button
          class="p-nav-item"
          :class="{ 'is-active': page === 'meters' }"
          type="button"
          title="电表"
          @click="go('meters')"
        >
          <PIcon name="zap" />
          <span class="p-label">电表</span>
        </button>

        <button
          class="p-nav-item"
          :class="{ 'is-active': page === 'accounting' }"
          type="button"
          title="会计"
          @click="goAccounting('trial')"
        >
          <PIcon name="scale" />
          <span class="p-label">会计</span>
        </button>
        <div v-if="page === 'accounting'" class="p-subnav">
          <button
            type="button"
            :class="{ 'is-active': accountingTab === 'trial' }"
            @click="goAccounting('trial')"
          >
            <span>试算平衡</span>
          </button>
          <button
            type="button"
            :class="{ 'is-active': accountingTab === 'journals' }"
            @click="goAccounting('journals')"
          >
            <span>记账凭证</span><span class="count">7</span>
          </button>
          <button
            type="button"
            :class="{ 'is-active': accountingTab === 'accounts' }"
            @click="goAccounting('accounts')"
          >
            <span>科目表</span>
          </button>
          <button
            type="button"
            :class="{ 'is-active': accountingTab === 'periods' }"
            @click="goAccounting('periods')"
          >
            <span>期间</span><span class="count">3</span>
          </button>
        </div>
      </nav>

      <div class="p-side-foot">
        <div class="p-close-mini">
          <div class="top"><span>2026-10 关账</span><b>待处理</b></div>
          <div class="bar"><i></i></div>
          <div class="bottom">
            <span>试算平衡 ✓</span><span>{{ unallocatedPayments.length }} 笔未核销</span>
          </div>
        </div>
        <button class="p-nav-item" type="button" title="导入" @click="openDialog('import')">
          <PIcon name="upload" />
          <span class="p-label">导入</span>
        </button>
        <button class="p-nav-item" type="button" title="导出" @click="openDialog('export')">
          <PIcon name="download" />
          <span class="p-label">导出</span>
        </button>
        <button
          class="p-nav-item"
          :class="{ 'is-active': page === 'settings' }"
          type="button"
          title="设置"
          @click="go('settings')"
        >
          <PIcon name="settings" />
          <span class="p-label">设置</span>
        </button>
      </div>
    </aside>

    <div class="p-main">
      <header class="p-top">
        <button
          class="p-icon-btn"
          type="button"
          :aria-label="sidebarCollapsed ? '展开侧栏' : '收起侧栏'"
          :title="sidebarCollapsed ? '展开侧栏' : '收起侧栏'"
          @click="sidebarCollapsed = !sidebarCollapsed"
        >
          <PIcon name="panelRight" :size="16" />
        </button>
        <div class="p-crumb">
          <span>{{ pageMeta.title }}</span
          ><span class="slash">/</span><b>{{ currentCrumb }}</b>
        </div>
        <label class="p-search">
          <PIcon name="search" :size="15" />
          <input
            v-model="globalQuery"
            type="search"
            placeholder="搜索单据号、流水号、往来、项目…"
            aria-label="全局搜索"
            @keydown.esc="globalQuery = ''"
          />
          <kbd>⌘K</kbd>
        </label>
        <div class="p-top-actions">
          <button class="p-period" type="button">
            <PIcon name="calendar" :size="13" />
            2026-10
            <PIcon name="chevronDown" :size="12" />
          </button>
          <button
            class="p-icon-btn"
            type="button"
            aria-label="导入"
            title="导入"
            @click="openDialog('import')"
          >
            <PIcon name="upload" :size="15" />
          </button>
          <button
            class="p-icon-btn"
            type="button"
            aria-label="导出"
            title="导出"
            @click="openDialog('export')"
          >
            <PIcon name="download" :size="15" />
          </button>
          <button class="p-icon-btn" type="button" aria-label="通知">
            <PIcon name="bell" :size="16" />
            <span class="dot"></span>
          </button>
          <div class="p-avatar">林</div>
        </div>
      </header>

      <div class="p-page-host">
        <WorkbenchPage v-if="page === 'workbench'" @navigate="go" @open-doc="openDocument" />
        <DocumentsPage v-else-if="page === 'documents'" />
        <FundsPage v-else-if="page === 'funds'" />
        <MasterDataPage v-else-if="page === 'parties'" kind="parties" />
        <MasterDataPage v-else-if="page === 'projects'" kind="projects" />
        <MasterDataPage v-else-if="page === 'meters'" kind="meters" />
        <AccountingPage v-else-if="page === 'accounting'" />
        <SettingsPage v-else-if="page === 'settings'" @open-dialog="openDialog" />
      </div>
    </div>

    <div v-if="dialog" class="p-modal-scrim" @click.self="dialog = null">
      <div class="p-modal" role="dialog" aria-modal="true">
        <div class="p-modal-head">
          <div>
            <b>{{ dialog === "import" ? "导入中心" : "导出中心" }}</b>
            <span>{{
              dialog === "import" ? "主数据 / 期初余额 / 一次性单据" : "WPS / PDF / Excel"
            }}</span>
          </div>
          <button type="button" aria-label="关闭" @click="dialog = null">
            <PIcon name="close" :size="14" />
          </button>
        </div>

        <template v-if="dialog === 'import'">
          <div class="p-modal-tabs">
            <button
              type="button"
              :class="{ on: importTab === 'master' }"
              @click="importTab = 'master'"
            >
              主数据
            </button>
            <button
              type="button"
              :class="{ on: importTab === 'opening' }"
              @click="importTab = 'opening'"
            >
              期初余额
            </button>
            <button
              type="button"
              :class="{ on: importTab === 'documents' }"
              @click="importTab = 'documents'"
            >
              一次性单据
            </button>
          </div>
          <div class="p-dropzone">
            <PIcon name="upload" :size="22" />
            <b>拖入 CSV / Excel</b>
            <span>{{
              importTab === "master"
                ? "往来 / 项目 / 电表"
                : importTab === "opening"
                  ? "369 行余额表"
                  : "历史单据"
            }}</span>
            <button type="button" @click="showToast('原型未接入真实导入')">选择文件</button>
          </div>
          <div class="p-modal-table">
            <div class="p-modal-row head">
              <span>批次</span><span>类型</span><span>行数</span><span>成功</span><span>失败</span
              ><span>时间</span>
            </div>
            <div v-for="batch in importBatches" :key="batch.no" class="p-modal-row">
              <span class="num">{{ batch.no }}</span
              ><span>{{ batch.type }}</span
              ><span class="num">{{ batch.rows }}</span
              ><span class="num">{{ batch.ok }}</span
              ><span class="num" :class="{ danger: batch.errors }">{{ batch.errors }}</span
              ><span>{{ batch.time }}</span>
            </div>
          </div>
        </template>

        <template v-else>
          <div class="p-modal-tabs">
            <button type="button" :class="{ on: exportTab === 'wps' }" @click="exportTab = 'wps'">
              WPS
            </button>
            <button type="button" :class="{ on: exportTab === 'pdf' }" @click="exportTab = 'pdf'">
              PDF
            </button>
            <button
              type="button"
              :class="{ on: exportTab === 'excel' }"
              @click="exportTab = 'excel'"
            >
              Excel
            </button>
          </div>
          <div class="p-export-box">
            <b>{{
              exportTab === "wps"
                ? "WPS 台账导出"
                : exportTab === "pdf"
                  ? "PDF 日报 / 册子"
                  : "Excel 明细导出"
            }}</b>
            <p>范围：2026-10 · 全部单据（14 张）· 含无附件记录</p>
            <p>
              列序：{{
                exportTab === "wps"
                  ? "凭证号 / 日期 / 摘要 / 对方 / 金额 / 状态 / 方向 / 备注"
                  : "按当前模板"
              }}
            </p>
            <button type="button" class="p-btn primary" @click="showToast('原型未接入真实导出')">
              开始导出
            </button>
          </div>
          <div class="p-modal-table">
            <div class="p-modal-row head">
              <span>批次</span><span>类型</span><span>行数</span><span>时间</span>
            </div>
            <div v-for="batch in exportBatches" :key="batch.no" class="p-modal-row">
              <span class="num">{{ batch.no }}</span
              ><span>{{ batch.type }}</span
              ><span class="num">{{ batch.rows }}</span
              ><span>{{ batch.time }}</span>
            </div>
          </div>
        </template>
      </div>
    </div>

    <div v-if="toast" class="p-toast" role="status">{{ toast }}</div>
  </div>
</template>

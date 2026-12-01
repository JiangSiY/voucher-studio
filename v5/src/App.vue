<script setup lang="ts">
import { computed, onMounted, ref } from "vue";
import PIcon from "./PIcon.vue";
import PSelect from "./components/PSelect.vue";
import TransferDialog from "./components/TransferDialog.vue";
import AccountingPage from "./pages/AccountingPage.vue";
import DocumentsPage from "./pages/DocumentsPage.vue";
import FundsPage from "./pages/FundsPage.vue";
import MasterDataPage from "./pages/MasterDataPage.vue";
import SettingsPage from "./pages/SettingsPage.vue";
import WorkbenchPage from "./pages/WorkbenchPage.vue";
import {
  accountingTab,
  activePeriod,
  documents,
  fundsTab,
  globalQuery,
  loadAll,
  loadError,
  openDocumentNo,
  periodOptions,
  periods,
  setPeriod,
  toast,
  unallocatedPayments,
} from "./store";
import type { PageKey } from "./types";

const page = ref<PageKey>("workbench");
const sidebarCollapsed = ref(false);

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
const activePeriodRow = computed(() => periods.find((item) => item.period === activePeriod.value));
const periodStatusText = computed(() => {
  if (!activePeriodRow.value) return "未建期";
  return activePeriodRow.value.status === "closed" ? "已关账" : "开放";
});
function onPeriodChange(value: string | number): void {
  void setPeriod(String(value));
}
function retryLoad(): void {
  void loadAll();
}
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
  if (window.location.pathname !== `/${next}`) {
    window.history.pushState(null, "", `/${next}`);
  }
}

function syncPageFromLocation(): void {
  const path = window.location.pathname.replace(/^\/+/, "");
  const hash = window.location.hash.replace(/^#\/?/, "");
  const pagePart = (path || hash).split("?")[0];
  if (VALID_PAGES.has(pagePart as PageKey)) page.value = pagePart as PageKey;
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

const transfer = ref<"import" | "export" | null>(null);

function openDialog(kind: "import" | "export"): void {
  transfer.value = kind;
}

onMounted(() => {
  syncPageFromLocation();
  if (!window.location.pathname || window.location.pathname === "/") {
    window.history.replaceState(null, "", "/workbench");
  }
  window.addEventListener("popstate", syncPageFromLocation);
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
          <div class="top">
            <span>{{ activePeriod }} 关账</span><b>{{ periodStatusText }}</b>
          </div>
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
          <PSelect
            class="p-period"
            :model-value="activePeriod"
            :options="periodOptions"
            size="chip"
            label="期间"
            @change="onPeriodChange"
          />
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
        <div v-if="loadError" class="p-load-error" role="alert">
          <span>数据加载失败：{{ loadError }}</span>
          <button type="button" @click="retryLoad">重试</button>
        </div>
        <WorkbenchPage v-if="page === 'workbench'" @navigate="go" @open-doc="openDocument" />
        <DocumentsPage v-else-if="page === 'documents'" />
        <FundsPage v-else-if="page === 'funds'" />
        <MasterDataPage v-else-if="page === 'parties'" kind="parties" />
        <MasterDataPage v-else-if="page === 'projects'" kind="projects" />
        <MasterDataPage v-else-if="page === 'meters'" kind="meters" />
        <AccountingPage v-else-if="page === 'accounting'" />
        <SettingsPage v-else-if="page === 'settings'" />
      </div>
    </div>

    <nav class="p-mobile-nav" aria-label="移动端导航">
      <button type="button" :class="{ 'is-active': page === 'workbench' }" @click="go('workbench')">
        <PIcon name="home" :size="18" /><span>工作台</span>
      </button>
      <button type="button" :class="{ 'is-active': page === 'documents' }" @click="go('documents')">
        <PIcon name="receipt" :size="18" /><span>单据</span>
      </button>
      <button type="button" :class="{ 'is-active': page === 'funds' }" @click="goFunds('payments')">
        <PIcon name="wallet" :size="18" /><span>资金</span>
      </button>
      <button
        type="button"
        :class="{ 'is-active': page === 'accounting' }"
        @click="goAccounting('trial')"
      >
        <PIcon name="scale" :size="18" /><span>会计</span>
      </button>
      <button type="button" :class="{ 'is-active': page === 'settings' }" @click="go('settings')">
        <PIcon name="settings" :size="18" /><span>设置</span>
      </button>
    </nav>

    <TransferDialog v-if="transfer" :mode="transfer" @close="transfer = null" />

    <div v-if="toast" class="p-toast" role="status">{{ toast }}</div>
  </div>
</template>

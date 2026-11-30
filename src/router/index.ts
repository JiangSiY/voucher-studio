import { createRouter, createWebHashHistory } from "vue-router";
import AppShell from "../layouts/AppShell.vue";
import { useSessionStore } from "../stores/session";

/**
 * 路由表：
 * - 七个固定页签：/workbench、/data、/reconcile、/accounting-views、/meters、/accounting、/master-data
 *   （批一新增主数据页：七类单据的「对方」「项目」都要引用它；
 *    P2 新增核算页：往来应收应付 / 项目毛利 / 电站电费三块只读聚合；
 *    P3 新增电表页：电表台账 + 按月读数（电量/电费/分成由 v_meter_period 算））；
 * - 辅助功能全部改 URL 驱动的弹层（?modal=settings|backup|export|duplicates|help）；
 * - 旧路由全部做重定向，书签/深链不断。
 */
export const router = createRouter({
  history: createWebHashHistory(),
  routes: [
    {
      path: "/login",
      name: "login",
      component: () => import("../pages/LoginPage.vue"),
      meta: { title: "登录" },
    },
    {
      path: "/",
      component: AppShell,
      children: [
        { path: "", redirect: "/workbench" },
        {
          path: "workbench",
          name: "workbench",
          component: () => import("../pages/WorkbenchPage.vue"),
          meta: { title: "工作台" },
        },
        {
          path: "data",
          name: "data",
          component: () => import("../pages/DataPage.vue"),
          meta: { title: "数据" },
        },
        {
          path: "reconcile",
          name: "reconcile",
          component: () => import("../pages/ReconcilePage.vue"),
          meta: { title: "对账" },
        },
        {
          path: "accounting",
          name: "accounting",
          component: () => import("../pages/AccountingPage.vue"),
          meta: { title: "会计投影" },
        },
        {
          path: "accounting-views",
          name: "accountingViews",
          component: () => import("../pages/AccountingViewsPage.vue"),
          meta: { title: "核算" },
        },
        {
          path: "meters",
          name: "meters",
          component: () => import("../pages/MeterPage.vue"),
          meta: { title: "电表" },
        },
        {
          path: "master-data",
          name: "masterData",
          component: () => import("../pages/MasterDataPage.vue"),
          meta: { title: "主数据" },
        },

        // ===== 旧路由 → 新位置（2026-11-18 工作台重构） =====
        { path: "inbox", redirect: "/workbench" },
        { path: "dashboard", redirect: "/workbench" },
        { path: "insights", redirect: "/workbench" },
        { path: "search", redirect: "/workbench" },
        { path: "vouchers", redirect: "/data" },
        { path: "vouchers/new", redirect: "/data?new=1" },
        {
          path: "vouchers/:id",
          redirect: (to) => ({ path: "/data", query: { focus: String(to.params.id) } }),
        },
        { path: "ledger", redirect: "/reconcile" },
        {
          path: "duplicates",
          redirect: (to) => ({
            path: "/workbench",
            query: { ...to.query, modal: "duplicates" },
          }),
        },
        { path: "print", redirect: "/data?modal=export" },
        { path: "exports", redirect: "/data?modal=export&tab=history" },
        { path: "settings", redirect: "/workbench?modal=settings" },
        { path: "restore", redirect: "/workbench?modal=backup" },
        { path: "help", redirect: "/workbench?modal=help" },

        { path: ":pathMatch(.*)*", redirect: "/workbench" },
      ],
    },
  ],
});

/**
 * 会话守卫：纯 Web 未登录一律回 /login（桌面壳的"免登录放行"分支已随壳退役）。
 * `session.refresh()` 只在首次导航时 await 一次，之后只看内存状态。
 */
/** 浏览器标签/历史记录统一为「页面名 · 凭证中心」。 */
router.afterEach((to) => {
  if (typeof document === "undefined") return;
  const title = typeof to.meta?.title === "string" ? to.meta.title : "";
  document.title = title ? `${title} · 凭证中心` : "凭证中心";
});

router.beforeEach(async (to) => {
  if (to.name === "login") return true;
  let session: ReturnType<typeof useSessionStore>;
  try {
    session = useSessionStore();
  } catch {
    return true;
  }
  if (!session.authRequired) return true;
  if (session.checking) await session.refresh();
  if (session.loggedIn) return true;
  return { name: "login", query: { next: to.fullPath } };
});

/**
 * 业务类型 / 库存子类型白名单（挂账 #103 的修法）。
 *
 * 为什么放在这里：`BIZ_TYPES` 与 `STOCK_SUB_TYPES` 的唯一真源是 Rust
 * `crates/voucher-core/src/db/schema.rs`（与建表 CHECK 同源常量）。前端过去手抄了一份，
 * 改白名单要两边一起改，漏一边就出现「界面能选、后端 CHECK 拒绝」的死角。
 * 现在改为启动后调一次 `biz_type_list`（无入参）缓存下来，前端不再有副本。
 *
 * 角色字典（`bizTypeRoles` / `roleLabels`）也由同一条命令下发：有了它界面按七组
 * `<optgroup>` 渲染；缺它就平铺——**不在前端手抄分组**（分组表要与 CHECK 同源）。
 *
 * 失败口径（命令缺失 / 旧库 / 网络错误）：**不静默兜底一份手抄表**——那样等于把副本又请回来。
 * 只把 `failed` 置 true，让调用方把选择框禁用并显示「白名单未取到」，用户看得见。
 */
import { ref } from "vue";
import { api } from "../api/client";

const bizTypes = ref<string[]>([]);
const stockSubTypes = ref<string[]>([]);
/** 业务类型 → 角色（21 项）；旧后端缺这项时为空对象，界面据此平铺 */
const bizTypeRoles = ref<Record<string, string>>({});
/** 角色 → 组名（7 项）；与 `bizTypeRoles` 配套，缺一个都不分组 */
const roleLabels = ref<Record<string, string>>({});
/** 成功取回至少一次；用于「空列表是真空还是没取到」的区分 */
const loaded = ref(false);
const loading = ref(false);
const failed = ref(false);
let inflight: Promise<void> | null = null;

/** 测试与「切换库」场景用：把缓存清空，下次 ensure 重新取 */
export function resetBizTypes(): void {
  bizTypes.value = [];
  stockSubTypes.value = [];
  bizTypeRoles.value = {};
  roleLabels.value = {};
  loaded.value = false;
  loading.value = false;
  failed.value = false;
  inflight = null;
}

/**
 * 取一次白名单（并发调用共用同一个请求；已成功过则直接返回）。
 * 失败不抛出：调用方按 `failed` 决定「禁用 + 提示」，避免页面因一个辅助命令整页报错。
 */
export function useBizTypes() {
  async function ensureLoaded(force = false): Promise<void> {
    if (!force && loaded.value) return;
    if (inflight) return inflight;
    loading.value = true;
    inflight = (async () => {
      try {
        const res = await api.bizTypeList();
        bizTypes.value = res.bizTypes ?? [];
        stockSubTypes.value = res.stockSubTypes ?? [];
        bizTypeRoles.value = res.bizTypeRoles ?? {};
        roleLabels.value = res.roleLabels ?? {};
        loaded.value = true;
        failed.value = false;
      } catch {
        // 命令未注册（旧后端）或网络失败：保持空列表并置 failed，界面据此禁用选择框
        failed.value = true;
      } finally {
        loading.value = false;
        inflight = null;
      }
    })();
    return inflight;
  }

  return {
    bizTypes,
    stockSubTypes,
    bizTypeRoles,
    roleLabels,
    loaded,
    loading,
    failed,
    ensureLoaded,
  };
}

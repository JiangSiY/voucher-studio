//! P2 聚合视图命令层：往来应收应付 / 项目毛利 / 电站电费 / 电表期间 / 合计，
//! 外加把后端白名单（`biz_type` 八值与库存子类型五值）下发给前端（还 #103 的后半）。
//!
//! 本层只做两件事：解包参数、调 `voucher-core::services::aggregate`。**金额、口径、
//! 状态判定全部在服务层与视图里**，这里不复算、不拼公式——P2 的「唯一计算入口」
//! 靠的就是这条边界（方案 §4.2 第 ② 层）。

use serde_json::{json, Value};

use voucher_core::db::schema::{BIZ_TYPES, STOCK_SUB_TYPES};
use voucher_core::services::aggregate as svc;

use crate::{to_value, ApiResult, CoreContext};

/// 往来对象应收应付（截至今日余额，`period` 只影响发生额列）。
pub fn counterparty_arap_list(ctx: &CoreContext, filter: svc::ArapFilter) -> ApiResult<Value> {
    let rows = ctx
        .db
        .with_conn(|conn| svc::counterparty_arap(conn, &filter))?;
    to_value(rows)
}

/// 项目收入 / 成本 / 毛利（电费不进项目收入，见方案 Q2 的拍板结论）。
pub fn project_pl_list(ctx: &CoreContext, filter: svc::PlFilter) -> ApiResult<Value> {
    let rows = ctx.db.with_conn(|conn| svc::project_pl(conn, &filter))?;
    to_value(rows)
}

/// 电站电费缺口与现金流合计（`paybackBp` 在 P2 恒 `null`，两列依赖 P4）。
pub fn station_cash_list(ctx: &CoreContext, filter: svc::StationFilter) -> ApiResult<Value> {
    let rows = ctx.db.with_conn(|conn| svc::station_cash(conn, &filter))?;
    to_value(rows)
}

/// 电表期间：`meters` / `meter_readings` 属 P3，未建表前一律 `not_implemented`。
///
/// 服务层返回 `CoreError::NotImplemented`，`ApiError::from_core` 已有映射，
/// 本层不额外包装——**不要**把未实装伪装成空数组，前端据此显示「待 P3」。
pub fn meter_period_list(ctx: &CoreContext, filter: svc::MeterPeriodFilter) -> ApiResult<Value> {
    let rows = ctx.db.with_conn(|conn| svc::meter_period(conn, &filter))?;
    to_value(rows)
}

/// 全局合计（页面底部「未挂往来对象 / 未挂项目」的那一行）。
pub fn totals(ctx: &CoreContext) -> ApiResult<Value> {
    let out = ctx.db.with_conn(svc::totals)?;
    to_value(out)
}

/// 白名单下发：`biz_type` 21 值 + 库存子类型五值 + 业务类型→角色 + 角色中文名。
///
/// 直接引用 `crates/voucher-core/src/db/schema.rs` 里的 `CHECK` 同源常量
/// （`BIZ_TYPES` / `STOCK_SUB_TYPES` / `BIZ_TYPE_ROLES`），前端不再手抄
/// （挂账 #103 的后端部分；角色分组是 P5-i 新增，供「复制模板」按组显示表头）。
///
/// 三个既有键（`bizTypes` / `stockSubTypes`）**保持不变**：前端已在用，改形状会
/// 让既有下拉与库存子类型分支同时失灵。新增的两个键只增不改：
/// - `bizTypeRoles`：21 项字典（业务类型 → 角色），与 `v_biz_type_role` 视图同源；
/// - `roleLabels`：7 项字典（角色 → 中文组名）。
///
/// 注意 JSON 对象键序不保证：**分组展示顺序请用 `bizTypes` 数组的顺序**（它就是按
/// 角色分组排好的），角色组头顺序用 [`crate::paste::ROLE_LABELS`] 的声明顺序。
pub fn biz_type_list() -> ApiResult<Value> {
    Ok(json!({
        "bizTypes": BIZ_TYPES,
        "stockSubTypes": STOCK_SUB_TYPES,
        "bizTypeRoles": Value::Object(crate::paste::biz_type_roles()),
        "roleLabels": Value::Object(crate::paste::role_labels()),
    }))
}

/// 往来类别字典（11 项 `code` + `label`）。
///
/// 标签由服务层从 `parties::CATEGORIES` 取出（`dict_from` 只做结构转换），
/// 本层不碰词表——这正是 B2「下拉 8 项标签错」的修法：全仓只有一份定义。
pub fn party_category_list() -> ApiResult<Value> {
    to_value(svc::party_categories())
}

/// 项目类型字典（7 项 `code` + `label`，如 `CQ` → 电站长期经营权）。
pub fn project_type_list() -> ApiResult<Value> {
    to_value(svc::project_types())
}

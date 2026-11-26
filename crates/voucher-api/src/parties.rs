//! P1 主数据命令层：往来单位（`parties`）与项目主数据（`projects`）。
//!
//! 两类主数据放一个模块，是因为它们的取号规则同源（`docs/设计-核算项目统一方案-v2.md`
//! 附录 A/B）、种子也必须一起导入：`party_seed_apply` 一次事务内导 137 条，
//! 中途失败整体回滚，不留「往来导了一半」的半成品。
//!
//! 取号、白名单、`10 其他` 禁新增等判断全在 `voucher-core::services::{parties,projects}`。

use serde_json::{json, Value};

use voucher_core::services::{parties as party_svc, projects as project_svc};

use crate::{to_value, ApiResult, CoreContext};

/// 往来单位列表；`category` 不传即全部类别。
pub fn list(
    ctx: &CoreContext,
    category: Option<String>,
    include_inactive: bool,
) -> ApiResult<Value> {
    let rows = ctx
        .db
        .with_conn(|conn| party_svc::list_parties(conn, category.as_deref(), include_inactive))?;
    to_value(rows)
}

/// 新建往来单位（编码由服务层按 `{类别:2}-{序号:3}` 取，不复用空号）。
pub fn create(ctx: &CoreContext, input: party_svc::PartyInput) -> ApiResult<Value> {
    let row = ctx
        .db
        .with_conn(|conn| party_svc::create_party(conn, &input))?;
    to_value(row)
}

/// 预览下一个可用编码：表单「新建」时先展示，提交时服务层再算一次（以服务层为准）。
pub fn next_code(ctx: &CoreContext, category: String) -> ApiResult<Value> {
    let code = ctx
        .db
        .with_conn(|conn| party_svc::next_code(conn, &category))?;
    Ok(json!({ "code": code }))
}

/// 项目主数据列表；`type` 为七类之一（GY / GX / …），不传即全部。
pub fn list_projects(
    ctx: &CoreContext,
    type_code: Option<String>,
    include_inactive: bool,
) -> ApiResult<Value> {
    let rows = ctx.db.with_conn(|conn| {
        project_svc::list_projects(conn, type_code.as_deref(), include_inactive)
    })?;
    to_value(rows)
}

/// 新建项目主数据（编码 `{类型}-{年份:4}-{序号:3}`，同类型同年份 MAX+1）。
pub fn create_project(ctx: &CoreContext, input: project_svc::ProjectInput) -> ApiResult<Value> {
    let row = ctx
        .db
        .with_conn(|conn| project_svc::create_project(conn, &input))?;
    to_value(row)
}

/// 改项目主数据（按 `code` 或 `id`；九列 P4 字段一并透传）。
///
/// 命令层只解包：校验（投资比例 0–100、归档 0/1、并网日期格式）与「未传即保留旧值」
/// 全在 `voucher-core::services::projects::update_project`，这里不重复一遍口径。
pub fn update_project(
    ctx: &CoreContext,
    id: String,
    input: project_svc::ProjectInput,
) -> ApiResult<Value> {
    let row = ctx
        .db
        .with_conn(|conn| project_svc::update_project(conn, &id, &input))?;
    to_value(row)
}

/// 幂等导入 137 条种子（parties 74 + projects 63）。
///
/// 返回本次**实际新增**条数：第二次调用即 `0 / 0`，可用来验幂等；
/// 用户在种子行上的改动不会被覆盖（`INSERT OR IGNORE` 按 `code` 命中即跳过）。
pub fn seed_apply(ctx: &CoreContext) -> ApiResult<Value> {
    let (parties, projects) = ctx.db.with_tx(|tx| {
        Ok((
            party_svc::seed_defaults(tx)?,
            project_svc::seed_defaults(tx)?,
        ))
    })?;
    Ok(json!({ "parties": parties, "projects": projects }))
}

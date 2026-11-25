//! 主数据与附件干跑的 HTTP 命令层（批二模型半区）。
//!
//! 命名与既有命令一致：`*_list` / `*_create` / `*_update` / `*_deactivate`。
//! 客户与供应商共用 `counterparty_*`，用 `kind=customer|supplier` 区分——这是方案
//! §3.5「同一张表、type 区分」的直接映射，不另造两套命令。

use serde_json::{json, Value};

use voucher_core::services::{archive_migration, doc_kind, master_data as svc};

use crate::{core, to_value, ApiResult, CoreContext};

fn list_json<T: serde::Serialize>(rows: Vec<T>) -> ApiResult<Value> {
    to_value(rows)
}

pub fn doc_kinds() -> ApiResult<Value> {
    Ok(json!({
        "kinds": doc_kind::display_names()
            .into_iter()
            .map(|(code, display)| json!({ "code": code, "display": display }))
            .collect::<Vec<_>>(),
        "requiredFields": doc_kind::required_fields()
            .into_iter()
            .map(|(code, fields)| json!({ "code": code, "fields": fields }))
            .collect::<Vec<_>>(),
        "displayColumns": doc_kind::display_columns()
            .into_iter()
            .map(|(code, columns)| json!({ "code": code, "columns": columns }))
            .collect::<Vec<_>>(),
        "namingTemplates": doc_kind::naming_templates()
            .into_iter()
            .map(|(code, template)| json!({ "code": code, "template": template }))
            .collect::<Vec<_>>(),
    }))
}

pub fn list_counterparties(
    ctx: &CoreContext,
    kind: Option<String>,
    include_inactive: bool,
) -> ApiResult<Value> {
    let rows = ctx
        .db
        .with_conn(|conn| svc::list_counterparties(conn, kind.as_deref(), include_inactive))?;
    list_json(rows)
}

pub fn create_counterparty(ctx: &CoreContext, input: svc::CounterpartyInput) -> ApiResult<Value> {
    let row = ctx
        .db
        .with_conn(|conn| svc::create_counterparty(conn, &input))?;
    to_value(row)
}

pub fn update_counterparty(
    ctx: &CoreContext,
    id: String,
    input: svc::CounterpartyInput,
) -> ApiResult<Value> {
    let row = ctx
        .db
        .with_conn(|conn| svc::update_counterparty(conn, &id, &input))?;
    to_value(row)
}

pub fn deactivate_counterparty(ctx: &CoreContext, id: String) -> ApiResult<Value> {
    let row = ctx
        .db
        .with_conn(|conn| svc::deactivate_counterparty(conn, &id))?;
    to_value(row)
}

pub fn activate_counterparty(ctx: &CoreContext, id: String) -> ApiResult<Value> {
    let row = ctx
        .db
        .with_conn(|conn| svc::activate_counterparty(conn, &id))?;
    to_value(row)
}

pub fn list_projects(ctx: &CoreContext, include_inactive: bool) -> ApiResult<Value> {
    let rows = ctx
        .db
        .with_conn(|conn| svc::list_projects(conn, include_inactive))?;
    list_json(rows)
}

pub fn create_project(ctx: &CoreContext, input: svc::ProjectInput) -> ApiResult<Value> {
    let row = ctx.db.with_conn(|conn| svc::create_project(conn, &input))?;
    to_value(row)
}

pub fn update_project(ctx: &CoreContext, id: String, input: svc::ProjectInput) -> ApiResult<Value> {
    let row = ctx
        .db
        .with_conn(|conn| svc::update_project(conn, &id, &input))?;
    to_value(row)
}

pub fn deactivate_project(ctx: &CoreContext, id: String) -> ApiResult<Value> {
    let row = ctx
        .db
        .with_conn(|conn| svc::deactivate_project(conn, &id))?;
    to_value(row)
}

pub fn activate_project(ctx: &CoreContext, id: String) -> ApiResult<Value> {
    let row = ctx.db.with_conn(|conn| svc::activate_project(conn, &id))?;
    to_value(row)
}

/// 附件存量迁移干跑：只读，不执行任何改名。
pub fn archive_rename_preview(ctx: &CoreContext) -> ApiResult<Value> {
    let preview = core(archive_migration::preview(ctx))?;
    to_value(preview)
}

/// 命令层参数解析 helper：把 args 整体反序列化为输入结构（未知字段忽略）。
pub fn input<T: serde::de::DeserializeOwned>(args: &Value) -> ApiResult<T> {
    serde_json::from_value(args.clone())
        .map_err(|e| crate::ApiError::plain("invalid_args", format!("参数解析失败：{e}")))
}

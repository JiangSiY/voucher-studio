//! P1 单据（`documents`）命令层：应收 / 应付 / 库存单的增改查与核销状态。
//!
//! 这一层只做三件事：解包参数、调 `voucher-core::services::documents`、把结果拼成
//! 前端要的形状。**状态与未核销余额一律由服务层现算**，本层不复算、不缓存——
//! 口径只有一份，写在 `crates/voucher-core/src/services/documents.rs`。

use serde_json::{json, Value};

use voucher_core::services::{documents as svc, settlements};

use crate::{to_value, ApiResult, CoreContext};

/// 单据详情：单据本体 + 现算状态 + 核销记录。
///
/// `settlements` 给核销台直接用：既显示「这笔单被哪几笔收付款核了多少」，
/// 也让反核销拿到行 id（`settlement_delete` 要的就是它）。
fn detail(ctx: &CoreContext, doc: svc::Document) -> ApiResult<Value> {
    let (status, rows) = ctx.db.with_conn(|conn| {
        Ok((
            svc::status(conn, &doc.id)?,
            settlements::by_document(conn, &doc.id)?,
        ))
    })?;
    Ok(json!({
        "document": doc,
        "settledCents": status.settled_cents,
        "unsettledCents": status.unsettled_cents,
        "status": status.status,
        "statusCode": status.status_code,
        "settlements": rows,
    }))
}

/// 单据列表（筛选与排序全在服务层，本层照传）。
pub fn list(ctx: &CoreContext, filter: svc::DocumentFilter) -> ApiResult<Value> {
    let rows = ctx.db.with_conn(|conn| svc::list(conn, &filter))?;
    to_value(rows)
}

/// 单张单据详情。
pub fn get(ctx: &CoreContext, id: String) -> ApiResult<Value> {
    let doc = ctx.db.with_conn(|conn| svc::get(conn, &id))?;
    detail(ctx, doc)
}

/// 建单：单号由服务层取，不接受外部传入。
pub fn create(ctx: &CoreContext, input: svc::DocumentInput) -> ApiResult<Value> {
    let doc = ctx.db.with_conn(|conn| svc::create(conn, &input))?;
    detail(ctx, doc)
}

/// 改单：已有核销时改方向 / 把金额调到已核销以下会被服务层拒绝。
pub fn update(ctx: &CoreContext, id: String, input: svc::DocumentInput) -> ApiResult<Value> {
    let doc = ctx
        .db
        .with_conn(|conn| svc::update(conn, &ctx.paths, &id, &input))?;
    detail(ctx, doc)
}

/// 只要状态（核销台轮询 / 局部刷新用，比整单详情轻）。
pub fn status(ctx: &CoreContext, id: String) -> ApiResult<Value> {
    let status = ctx.db.with_conn(|conn| svc::status(conn, &id))?;
    to_value(status)
}

/// 只改调整额与其原因（挂账 #105 的窄入口）。
///
/// 入参只有 `id` / `adjCents` / `adjReason`：核销台不需要回传整份单据，
/// 后端 `documents` 加列也不会因为前端漏同步而被这条路径写空。
/// 校验与审计全在服务层 [`svc::update_adj`]，本层只解包与回详情。
pub fn update_adj(
    ctx: &CoreContext,
    id: String,
    adj_cents: i64,
    adj_reason: String,
) -> ApiResult<Value> {
    let doc = ctx
        .db
        .with_conn(|conn| svc::update_adj(conn, &ctx.paths, &id, adj_cents, &adj_reason))?;
    detail(ctx, doc)
}

/// 批量取单据状态（#110）：数据页按当前页凭证一次问完，不拉全表、不逐张查。
///
/// 返回 `{ "statuses": { "<voucherId>": {...} }, "missing": [<voucherId>…] }`：
/// - `statuses` 里没有的凭证 = **没有挂单据**（页面显示「—」），由 `missing` 明示；
/// - 服务层一次 `IN (…)` 查完整批，超过上限直接报错（不静默截断）。
pub fn status_bulk(ctx: &CoreContext, voucher_ids: Vec<i64>) -> ApiResult<Value> {
    let statuses = ctx
        .db
        .with_conn(|conn| svc::status_by_vouchers(conn, &voucher_ids))?;
    let mut missing: Vec<i64> = Vec::new();
    for &id in &voucher_ids {
        if !statuses.contains_key(&id) && !missing.contains(&id) {
            missing.push(id);
        }
    }
    Ok(json!({ "statuses": statuses, "missing": missing }))
}

//! P1 核销（`settlements`）命令层：一笔核销的建立与撤销（反核销）。
//!
//! 上限、重复对、方向校验都在 `voucher-core::services::settlements`；
//! 撤销要写 logbook 审计，故必须把 `ctx.paths` 一起传下去。

use serde_json::Value;

use voucher_core::services::settlements as svc;

use crate::{to_value, ApiResult, CoreContext};

/// 建一笔核销：把某笔收付款的 `amount_cents` 分核到某张单据上。
pub fn create(
    ctx: &CoreContext,
    document_id: String,
    payment_id: String,
    amount_cents: i64,
    note: String,
) -> ApiResult<Value> {
    let row = ctx
        .db
        .with_conn(|conn| svc::settle(conn, &document_id, &payment_id, amount_cents, &note))?;
    to_value(row)
}

/// 反核销：硬删核销行并留审计日志，返回单据回到的状态。
///
/// 用 `DELETE` 而不是撤销标记，是 P1 拍板口径（核销行不是会计凭证，
/// 撤销后由 logbook 承担可追溯性）；`reason` 会原样进审计记录。
pub fn delete(ctx: &CoreContext, id: String, reason: String) -> ApiResult<Value> {
    let status = ctx
        .db
        .with_conn(|conn| svc::unsettle(conn, &ctx.paths, &id, &reason))?;
    to_value(status)
}

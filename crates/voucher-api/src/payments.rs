//! P1 收付款（`payments`）命令层：收付款录入（可带核销分配）与列表。
//!
//! 「合计分配不得超过收付款金额」「核销前必须有单据」这类判断全在
//! `voucher-core::services::payments`，本层只解包与转错误。

use serde_json::Value;

use voucher_core::services::payments as svc;

use crate::{to_value, ApiResult, CoreContext};

/// 收付款列表（带已分配 / 可分配余额，服务层现算）。
pub fn list(ctx: &CoreContext, filter: svc::PaymentFilter) -> ApiResult<Value> {
    let rows = ctx.db.with_conn(|conn| svc::list(conn, &filter))?;
    to_value(rows)
}

/// 录入收付款；`allocations` 非空时在同一事务里逐笔核销。
///
/// 分配由前端在录入表单里填，所以走独立参数（`allocations` 数组），
/// 不塞进 `PaymentInput`——收付款本体与核销明细是两张表。
///
/// 台账「原单号」（P5-a）随 `PaymentInput` 一起进来、随 `Payment` 一起出去：
/// 本层不挑字段，`originalNo` 由 serde 直接透传（列表同理）。
pub fn create(
    ctx: &CoreContext,
    input: svc::PaymentInput,
    allocations: Vec<svc::AllocationInput>,
) -> ApiResult<Value> {
    let out = ctx
        .db
        .with_conn(|conn| svc::create_with_settlements(conn, &input, &allocations))?;
    to_value(out)
}

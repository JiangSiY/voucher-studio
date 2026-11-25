//! 导出域命令（历史桌面壳同名命令已随批一退役）。

use voucher_core::models::{ExportBatch, ExportFormat, Voucher};
use voucher_core::services::export;
use voucher_core::services::export::ExportOptions;
use voucher_core::services::query::VoucherQuery;

use crate::{core, ApiResult, CoreContext};

/// 批四-A：`filter` 存在时先按服务端筛选解析导出集合。
/// - `voucher_ids` 为空：导出全部筛选结果；
/// - `voucher_ids` 非空：只导出其中同时满足筛选的记录（筛选是安全边界）。
pub fn export_pdf_daily(
    ctx: &CoreContext,
    voucher_ids: Option<Vec<i64>>,
    options: Option<ExportOptions>,
    filter: Option<VoucherQuery>,
) -> ApiResult<Vec<ExportBatch>> {
    let ids = voucher_ids.unwrap_or_default();
    match (filter, options) {
        (Some(f), Some(o)) => core(export::export_vouchers_daily_filtered(ctx, &ids, &f, &o)),
        (Some(f), None) => core(export::export_daily_with_defaults_filtered(ctx, &ids, &f)),
        (None, Some(o)) => core(export::export_vouchers_daily(ctx, &ids, &o)),
        (None, None) => core(export::export_daily_with_defaults(ctx, &ids)),
    }
}

pub fn export_table(
    ctx: &CoreContext,
    voucher_ids: Option<Vec<i64>>,
    format: ExportFormat,
    filter: Option<VoucherQuery>,
) -> ApiResult<ExportBatch> {
    let ids = voucher_ids.unwrap_or_default();
    match filter {
        Some(f) => core(export::export_vouchers_table_filtered(
            ctx, &ids, &f, format,
        )),
        None => core(export::export_vouchers_table(ctx, &ids, format)),
    }
}

pub fn list_export_batches(ctx: &CoreContext, limit: Option<u32>) -> ApiResult<Vec<ExportBatch>> {
    core(export::list_batches(ctx, limit.unwrap_or(50)))
}

pub fn export_batch_vouchers(ctx: &CoreContext, batch_id: i64) -> ApiResult<Vec<Voucher>> {
    core(export::batch_vouchers(ctx, batch_id))
}

//! P6 单据/流水四色对账命令层：CSV 路，**只读、零计算**。
//!
//! 本层只做三件事——① 解包参数；② 调服务层 `voucher_core::services::recon::compare_csv`；
//! ③ 错误码映射。**颜色判定、金额换算、未结差提示全部在服务层**：本层不读表、不拼 SQL、
//! 不重算任何一分钱，`items` 里每个 `color` / `reason` / 金额都是服务层原值透传。
//!
//! 错误码口径：`CoreError::NotFound`（CSV 不存在）→ `not_found`；`CoreError::Invalid`
//! （容差为负、缺编号列之外的参数类问题）→ `invalid_args`；其余沿用
//! [`ApiError::from_core`] 的全局映射。参数缺失一律在进入服务层之前就报 `invalid_args`，
//! 免得用户看到「CSV 不存在：」这种由空路径推出来的误导文案。
//!
//! `scopeNote` 必须原样回给前端（服务层用它说明「本次只覆盖 CSV 这一段」）——
//! 本层不裁剪、不改写，测试里有逐字比对。

use serde::Deserialize;
use serde_json::Value;

use voucher_core::services::recon as svc;
use voucher_core::services::recon::Scope;
use voucher_core::CoreError;

use crate::{input, to_value, ApiError, ApiResult, CoreContext};

/// `recon_compare` 入参：`scope` / `csvPath` 必填，`toleranceCents` 缺省 0（单位：分）。
#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct ReconQuery {
    /// `document`（比 `documents`，键 = 台账单据号）或 `payment`（比 `payments`，键 = 流水序号）。
    pub scope: Option<Scope>,
    /// 台账导出的 CSV 路径（服务层按原样回显进报告）。
    pub csv_path: Option<String>,
    /// 金额容差（分）。缺省 0 = 一分不差才算绿。
    pub tolerance_cents: Option<i64>,
}

/// 服务层错误 → 命令层错误码：参数类统一 `invalid_args`，其余沿用全局映射（不新造码）。
fn map_core(e: CoreError) -> ApiError {
    match &e {
        CoreError::Invalid(_) => {
            let mut err = ApiError::from_core(e);
            err.code = "invalid_args";
            err
        }
        _ => ApiError::from_core(e),
    }
}

/// `recon_compare`：比对一份台账 CSV 与软件单据/流水，返回服务层 `ReconReport` 原样序列化。
pub fn compare(ctx: &CoreContext, args: &Value) -> ApiResult<Value> {
    let query: ReconQuery = input(args)?;

    let scope = query.scope.ok_or_else(|| {
        ApiError::plain(
            "invalid_args",
            "缺少 scope：只能取 document（3 单据）或 payment（4 资金流水）",
        )
    })?;

    // 空串与纯空白当没传：前端下拉/输入框未填时习惯送 ""，把它当路径会让服务层报
    // 「CSV 不存在：」，看起来像文件丢了，实际是参数没给。
    let csv_path = query
        .csv_path
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .ok_or_else(|| {
            ApiError::plain("invalid_args", "缺少 csvPath：请给出台账导出的 CSV 路径")
        })?;

    let report = svc::compare_csv(
        ctx,
        scope,
        std::path::Path::new(csv_path),
        query.tolerance_cents.unwrap_or(0),
    )
    .map_err(map_core)?;

    to_value(report)
}

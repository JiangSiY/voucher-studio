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
//! `recon_claim` 是同一模块的第二条命令：只把「认领」这件事交给服务层，
//! `dryRun:true` 时本层在同一连接上手开事务、跑完认领后 `ROLLBACK`——
//! 于是「会认领多少 / 跳过多少 / 冲突多少」与真实执行完全同源，而库里一行不变。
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

/// `recon_claim` 入参：`scope` 必填，`dryRun` 缺省 false（预演，零写入）。
#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct ClaimQuery {
    /// `document`（回填 `documents.ledger_no`）或 `payment`（回填 `payments.ledger_seq`）。
    pub scope: Option<Scope>,
    /// `true` = 只统计不落库（界面上的「先看看会认领多少」按钮）。
    pub dry_run: Option<bool>,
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

/// 从 WPS 索引把台账编号回填到单据/流水；`dryRun:true` 时统计后回滚，库内零写入。
pub fn claim(ctx: &CoreContext, args: &Value) -> ApiResult<Value> {
    let query: ClaimQuery = input(args)?;
    let scope = query.scope.ok_or_else(|| {
        ApiError::plain(
            "invalid_args",
            "缺少 scope：只能取 document（3 单据）或 payment（4 资金流水）",
        )
    })?;

    let outcome = if query.dry_run.unwrap_or(false) {
        dry_run_claim(ctx, scope)?
    } else {
        ctx.db
            .with_conn(|conn| svc::claim_ledger_keys_from_wps_index(conn, scope))
            .map_err(map_core)?
    };

    to_value(outcome)
}

/// 预演：手开事务 → 跑认领（服务层看到非 autocommit 连接，会跟着外层事务走）
/// → 统计完 `ROLLBACK`。回滚失败要单独报出来，不能假装成功（否则界面上
/// 「只是看看」的那个按钮会真的写库）。
fn dry_run_claim(ctx: &CoreContext, scope: Scope) -> ApiResult<svc::ClaimOutcome> {
    ctx.db
        .with_conn(|conn| {
            conn.execute_batch("BEGIN IMMEDIATE")?;
            let outcome = svc::claim_ledger_keys_from_wps_index(conn, scope);
            let rolled_back = conn.execute_batch("ROLLBACK");
            match outcome {
                Ok(outcome) => {
                    rolled_back?;
                    Ok(outcome)
                }
                // 认领本身失败：原样上抛，回滚尽力而为（失败也不覆盖原错误）。
                Err(err) => {
                    let _ = rolled_back;
                    Err(err)
                }
            }
        })
        .map_err(map_core)
}

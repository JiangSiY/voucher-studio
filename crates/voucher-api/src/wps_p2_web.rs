//! WPS 只读扫描的 Web 入口（默认关闭）。
//!
//! 授权口径（方案 §7.4 / C1-11）：A2 是**单次**只读授权；服务端定时扫描会把
//! 「一次授权」变成「长期只读」，必须由用户另行书面确认 C4-1。未确认前：
//! - `P2Gate` 固定 `Closed`，本模块**不会**发任何 WPS 请求；
//! - `wps_p2_scan` 即使被显式打开也只会返回 `p2_gate_closed`，把原因说清楚；
//! - `wps_p2_status` 是纯只读状态查询，可随时调用。
//!
//! 真正的发网实现留在 CLI（`voucher-cli` 的 `wps-p2-read`/`wps-p2-scan`），
//! 它需要签批授权单、隔离状态库与本机回环端点；Web 侧不复制这套高风险入口。

use serde_json::{json, Value};

use voucher_core::services::wps_p2::{P2Gate, P2_MAX_TOTAL_REQUESTS, P2_SCAN_MAX_TOTAL_REQUESTS};

use crate::{ApiError, ApiResult, CoreContext};

/// 每轮扫描的查询上限（方案「每轮查询上限」；单页授权另受 `P2_MAX_TOTAL_REQUESTS` 约束）。
pub const SCAN_MAX_QUERIES_PER_ROUND: u32 = P2_MAX_TOTAL_REQUESTS;

fn enabled() -> bool {
    std::env::var("CENTER_P2_ENABLE")
        .map(|v| v == "1" || v.eq_ignore_ascii_case("true"))
        .unwrap_or(false)
}

/// 当前 gate。C4-1 未书面确认前永远是 Closed；这里集中一处，便于将来替换为
/// 从签批单加载（届时必须同时补授权单解析与隔离状态库，不能只把 bool 打开）。
fn current_gate(_ctx: &CoreContext) -> P2Gate {
    P2Gate::Closed
}

pub fn status(_ctx: &CoreContext) -> ApiResult<Value> {
    let gate = current_gate(_ctx);
    let open = gate.grant().is_ok();
    Ok(json!({
        "gate": if open { "Open" } else { "Closed" },
        "enabled": enabled(),
        "readOnly": true,
        "action": voucher_core::services::wps_p2::P2_ACTION_LIST_RECORDS,
        "reason": "C4-1 未书面确认：服务端定时只读会把 A2 单次授权变成长期只读",
        "budgetPerRound": SCAN_MAX_QUERIES_PER_ROUND,
        "scanMaxRequests": P2_SCAN_MAX_TOTAL_REQUESTS,
    }))
}

/// 显式触发一轮（默认关闭）。`budget` 只能调小，不能超过常量上限。
pub fn scan(ctx: &CoreContext, budget: Option<u32>) -> ApiResult<Value> {
    if !enabled() {
        return Err(ApiError::plain(
            "p2_disabled",
            "WPS 只读扫描默认关闭；需用户书面确认 C4-1 并设置 CENTER_P2_ENABLE=1 后才可触发",
        ));
    }
    let gate = current_gate(ctx);
    if let Err(e) = gate.grant() {
        return Err(ApiError::plain(
            "p2_gate_closed",
            format!("P2Gate 保持 Closed（{e}）：未获 C4-1 书面确认前不得调用 WPS"),
        ));
    }
    let budget = budget
        .unwrap_or(SCAN_MAX_QUERIES_PER_ROUND)
        .min(SCAN_MAX_QUERIES_PER_ROUND);
    // 走到这里说明 gate 已 Open；当前实现刻意没有 Web 发网路径（见模块注释）。
    Err(ApiError::plain(
        "p2_not_wired",
        format!(
            "P2Gate 已 Open，但 Web 侧尚未接入签批授权单与隔离状态库；本轮预算 {budget} 次查询未执行"
        ),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn status_is_closed_and_read_only() {
        // status 不依赖 CoreContext；这里只验证 gate 判定逻辑本身。
        let gate = P2Gate::Closed;
        assert!(gate.grant().is_err(), "默认必须是 Closed");
        assert_eq!(
            voucher_core::services::wps_p2::P2_ACTION_LIST_RECORDS,
            "dbsheet.list_records"
        );
    }
}

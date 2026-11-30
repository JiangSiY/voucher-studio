//! WPS 只读扫描的 Web 入口（长期只读授权，C4-1）。
//!
//! 授权口径（方案 §7.4 / C1-11 / C4-1）：用户 2026-11-25 本人签署长期只读授权后，
//! 服务端按 `CENTER_P2_GRANT` 指向的 JSON 加载 `P2Gate`。只有配置完整、签名/时间/
//! file_id/表与字段/每日轮次时刻都匹配时才 Open；任何缺项或不一致都保持 Closed，
//! 并把原因写进 `status` 与 `logbook`（不得静默失败）。
//!
//! 只读红线：实际执行只走 `P2ReadOnlyEntry`，唯一动作是 `dbsheet.list_records`；
//! 每轮查询 ≤3、整场 ≤8；不构造任何 create/update 请求。

use std::path::{Path, PathBuf};

use serde_json::{json, Value};

use voucher_core::services::wps_p2::{
    load_long_term_grant, run_long_term_round, LongTermGrant, P2Gate, P2_MAX_TOTAL_REQUESTS,
};

use crate::{ApiError, ApiResult, CoreContext};

/// 每轮扫描的查询上限（授权单 §三：单轮 ≤3）。
pub const SCAN_MAX_QUERIES_PER_ROUND: u32 = 3;
/// 每日总请求上限（授权单 §三：整场 ≤8）。
pub const SCAN_MAX_REQUESTS_PER_DAY: u32 = P2_MAX_TOTAL_REQUESTS;

/// 授权加载结果；Closed 时带可读原因，供日志/状态/接口逐字返回。
#[derive(Debug, Clone)]
pub enum GateLoad {
    Open(Box<LongTermGrant>),
    Closed(String),
}

impl GateLoad {
    pub fn is_open(&self) -> bool {
        matches!(self, Self::Open(_))
    }

    pub fn reason(&self) -> &str {
        match self {
            Self::Open(_) => "签署授权有效",
            Self::Closed(reason) => reason,
        }
    }
}

/// 从指定 JSON 路径加载；纯函数，测试不需要改进程环境变量。
pub fn load_gate_from(path: &Path) -> GateLoad {
    match load_long_term_grant(path) {
        Ok(grant) => GateLoad::Open(Box::new(grant)),
        Err(reason) => GateLoad::Closed(reason),
    }
}

/// 按 `CENTER_P2_GRANT` 加载当前 gate；未配置/无效一律 Closed。
pub fn load_gate() -> GateLoad {
    match std::env::var("CENTER_P2_GRANT") {
        Ok(path) if !path.trim().is_empty() => load_gate_from(Path::new(path.trim())),
        _ => GateLoad::Closed("未设置 CENTER_P2_GRANT（签署授权 JSON 路径）".into()),
    }
}

/// 当前 gate。只从签署授权配置构造；不再硬编码 Closed。
pub fn current_gate(_ctx: &CoreContext) -> P2Gate {
    match load_gate() {
        GateLoad::Open(grant) => P2Gate::open(grant.grant),
        GateLoad::Closed(_) => P2Gate::Closed,
    }
}

pub fn enabled() -> bool {
    // 安全默认：未显式设置一律视为关闭。此前 Err(_) => true 会让手工启动
    // `cargo run -p center-server` 在存在旧 grant/token 时意外发网。
    match std::env::var("CENTER_P2_ENABLE") {
        Ok(value) => !(value == "0" || value.eq_ignore_ascii_case("false")),
        Err(_) => false,
    }
}

fn token_file() -> Option<PathBuf> {
    std::env::var("CENTER_P2_TOKEN_FILE")
        .ok()
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
}

fn state_file() -> Option<PathBuf> {
    std::env::var("CENTER_P2_STATE_DB")
        .ok()
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
}

/// 是否真的具备发网条件（token + 隔离状态库）。缺任一即视为未接线。
pub fn wired() -> bool {
    token_file().map(|p| p.is_file()).unwrap_or(false) && state_file().is_some()
}

fn status_value(load: &GateLoad) -> Value {
    match load {
        GateLoad::Open(grant) => json!({
            "gate": "Open",
            "enabled": enabled(),
            "wired": wired(),
            "source": grant.source,
            "reason": "签署授权有效（长期只读，C4-1）",
            "signedBy": grant.signed_by,
            "signedAt": grant.signed_at.to_rfc3339(),
            "dailyTime": format!("{:02}:{:02}", grant.daily_hour, grant.daily_minute),
            "tables": grant.grant.sheets.keys().copied().collect::<Vec<_>>(),
            "readOnly": true,
            "action": voucher_core::services::wps_p2::P2_ACTION_LIST_RECORDS,
            "budgetPerRound": SCAN_MAX_QUERIES_PER_ROUND,
            "scanMaxRequests": SCAN_MAX_REQUESTS_PER_DAY,
        }),
        GateLoad::Closed(reason) => json!({
            "gate": "Closed",
            "enabled": enabled(),
            "wired": false,
            "source": std::env::var("CENTER_P2_GRANT").unwrap_or_default(),
            "reason": reason,
            "signedBy": Value::Null,
            "signedAt": Value::Null,
            "dailyTime": Value::Null,
            "tables": [],
            "readOnly": true,
            "action": voucher_core::services::wps_p2::P2_ACTION_LIST_RECORDS,
            "budgetPerRound": SCAN_MAX_QUERIES_PER_ROUND,
            "scanMaxRequests": SCAN_MAX_REQUESTS_PER_DAY,
        }),
    }
}

pub fn status(_ctx: &CoreContext) -> ApiResult<Value> {
    Ok(status_value(&load_gate()))
}

/// 显式触发一轮（供人工/运维使用）。`budget` 只能调小，不能超过 3。
pub fn scan_paths() -> Option<(PathBuf, PathBuf)> {
    Some((token_file()?, state_file()?))
}

pub fn scan(_ctx: &CoreContext, budget: Option<u32>) -> ApiResult<Value> {
    if !enabled() {
        return Err(ApiError::plain(
            "p2_disabled",
            "WPS 只读扫描已被 CENTER_P2_ENABLE=0 显式关闭",
        ));
    }
    let load = load_gate();
    let grant = match load {
        GateLoad::Open(grant) => *grant,
        GateLoad::Closed(reason) => {
            return Err(ApiError::plain(
                "p2_gate_closed",
                format!("P2Gate 保持 Closed：{reason}"),
            ))
        }
    };
    let budget = budget
        .unwrap_or(SCAN_MAX_QUERIES_PER_ROUND)
        .min(SCAN_MAX_QUERIES_PER_ROUND);
    if !wired() {
        return Err(ApiError::plain(
            "p2_not_wired",
            "P2Gate 已 Open，但 Web 传输未接线：需 CENTER_P2_TOKEN_FILE 与 CENTER_P2_STATE_DB",
        ));
    }
    let Some((token, state)) = scan_paths() else {
        return Err(ApiError::plain("p2_not_wired", "缺少扫描凭据路径"));
    };
    match run_long_term_round(&grant, &token, &state, budget) {
        Ok(report) => Ok(json!({
            "queries": report.queries,
            "records": report.records,
            "budgetExhausted": report.budget_exhausted,
            "sheets": report.sheets,
        })),
        Err(err) => Err(ApiError::plain(err.code(), err.to_string())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    static SEQ: AtomicU64 = AtomicU64::new(0);

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "voucher-p2-web-{tag}-{}-{}",
            std::process::id(),
            SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&dir).expect("temp dir");
        dir
    }

    fn valid_grant() -> String {
        json!({
            "file_id": voucher_core::services::wps_p2::P2_LONG_TERM_FILE_ID,
            "sheets": [
                {"sheet_id": 3, "fields": ["*"]},
                {"sheet_id": 4, "fields": ["*"]}
            ],
            "daily_rounds": 1,
            "daily_time": "22:00",
            "signed_by": "用户本人",
            "signed_at": "2026-11-25T22:27:00Z"
        })
        .to_string()
    }

    fn write_grant(dir: &Path, body: &str) -> PathBuf {
        let path = dir.join("grant.json");
        std::fs::write(&path, body).expect("write grant");
        path
    }

    #[test]
    fn missing_or_invalid_grant_stays_closed() {
        let dir = temp_dir("closed");
        let missing = dir.join("missing.json");
        assert!(matches!(load_gate_from(&missing), GateLoad::Closed(_)));

        let invalid = write_grant(&dir, "not json");
        match load_gate_from(&invalid) {
            GateLoad::Closed(reason) => assert!(reason.contains("JSON"), "{reason}"),
            GateLoad::Open(_) => panic!("非法 JSON 不得打开 gate"),
        }

        let mut value: Value = serde_json::from_str(&valid_grant()).unwrap();
        value["file_id"] = json!("wrong-file");
        let wrong = write_grant(&dir, &value.to_string());
        match load_gate_from(&wrong) {
            GateLoad::Closed(reason) => assert!(reason.contains("file_id"), "{reason}"),
            GateLoad::Open(_) => panic!("file_id 不符不得打开 gate"),
        }

        let mut value: Value = serde_json::from_str(&valid_grant()).unwrap();
        value["signed_at"] = json!("");
        let no_time = write_grant(&dir, &value.to_string());
        match load_gate_from(&no_time) {
            GateLoad::Closed(reason) => assert!(reason.contains("signed_at"), "{reason}"),
            GateLoad::Open(_) => panic!("签署时间为空不得打开 gate"),
        }

        let mut value: Value = serde_json::from_str(&valid_grant()).unwrap();
        value.as_object_mut().unwrap().remove("daily_rounds");
        let no_rounds = write_grant(&dir, &value.to_string());
        match load_gate_from(&no_rounds) {
            GateLoad::Closed(reason) => assert!(reason.contains("daily_rounds"), "{reason}"),
            GateLoad::Open(_) => panic!("缺每日轮次不得打开 gate"),
        }

        let mut value: Value = serde_json::from_str(&valid_grant()).unwrap();
        value["daily_time"] = json!("21:00");
        let wrong_time = write_grant(&dir, &value.to_string());
        match load_gate_from(&wrong_time) {
            GateLoad::Closed(reason) => assert!(reason.contains("22:00"), "{reason}"),
            GateLoad::Open(_) => panic!("非 22:00 不得打开 gate"),
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn valid_signed_grant_opens_gate_with_real_tables() {
        let dir = temp_dir("open");
        let path = write_grant(&dir, &valid_grant());
        match load_gate_from(&path) {
            GateLoad::Open(grant) => {
                assert_eq!(grant.signed_by, "用户本人");
                assert_eq!(grant.daily_hour, 22);
                assert_eq!(grant.daily_minute, 0);
                assert_eq!(
                    grant.grant.sheets.keys().copied().collect::<Vec<_>>(),
                    vec![3, 4]
                );
                assert!(grant.grant.long_term);
                assert_eq!(grant.grant.max_total_requests, 8);
            }
            GateLoad::Closed(reason) => panic!("有效授权应 Open：{reason}"),
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn status_reports_closed_reason_or_open_source() {
        let closed = GateLoad::Closed("缺文件".into());
        let value = status_value(&closed);
        assert_eq!(value["gate"], "Closed");
        assert_eq!(value["reason"], "缺文件");

        let dir = temp_dir("status");
        let path = write_grant(&dir, &valid_grant());
        let load = load_gate_from(&path);
        let value = status_value(&load);
        assert_eq!(value["gate"], "Open");
        assert_eq!(value["signedBy"], "用户本人");
        assert_eq!(value["dailyTime"], "22:00");
        assert_eq!(value["tables"], json!([3, 4]));
        assert_eq!(value["budgetPerRound"], 3);
        assert_eq!(value["scanMaxRequests"], 8);
        let _ = std::fs::remove_dir_all(&dir);
    }
}

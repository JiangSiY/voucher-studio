//! 挂账 #107 的入口级回归：长期只读单在**本机预检**阶段被拒时，`--state` 指的位置
//! 不得留下 `state.db`（11-26 13:35 实跑观察到窗口外拒绝仍建了空库）。
//!
//! 这里只走公开入口 `run_long_term_round`：窗口判定发生在任何发网调用之前，所以
//! 本用例零网络、零凭据副作用，也不需要真实 config。

use std::collections::{BTreeMap, BTreeSet};

use chrono::{DateTime, Duration, Utc};
use voucher_core::services::wps_p2::{run_long_term_round, LongTermGrant, P2Endpoint, P2Grant};

fn endpoint() -> P2Endpoint {
    P2Endpoint::parse("https://wps.example.test/mcp").expect("endpoint")
}

/// 窗口已过期 1 小时的长期单（其余字段都合法，确保被拒的原因只有「窗口」）。
fn expired_long_term_grant() -> LongTermGrant {
    let endpoint = endpoint();
    let sheets = BTreeMap::from([(
        3_i64,
        ["单据号", "单据金额"]
            .iter()
            .map(|field| (*field).to_string())
            .collect::<BTreeSet<_>>(),
    )]);
    LongTermGrant {
        grant: P2Grant {
            grant_id: "A2-LT-20261126-CI".into(),
            approved_by: Some("owner".into()),
            approved_endpoint: endpoint.clone(),
            endpoint,
            approved_file_id: "dbsheet_replica_001".into(),
            file_id: "dbsheet_replica_001".into(),
            sheets,
            window_start: Utc::now() - Duration::hours(2),
            window_end: Utc::now() - Duration::hours(1),
            approved_subject: Some("tenant-a/reader".into()),
            page_size: 50,
            max_total_requests: 8,
            terminate_allowed: true,
            long_term: true,
        },
        signed_by: "owner".into(),
        signed_at: DateTime::parse_from_rfc3339("2026-11-25T22:27:00Z")
            .unwrap()
            .with_timezone(&Utc),
        daily_hour: 22,
        daily_minute: 0,
        source: "test".into(),
    }
}

#[test]
fn long_term_round_rejected_outside_window_creates_no_state_file() {
    let dir = tempfile::tempdir().expect("tempdir");
    let token = dir.path().join("token");
    std::fs::write(&token, "synthetic-p2-token\n").expect("token 落盘");

    // 路径先不存在：拒绝之后也得不出现。
    let state = dir.path().join("p2-state.db");
    assert!(!state.exists());

    let err = run_long_term_round(&expired_long_term_grant(), &token, &state, 1)
        .expect_err("窗口外必须拒绝");
    assert_eq!(err.code(), "P2_E_WINDOW", "错误码不许变：{err}");
    assert!(
        err.to_string().contains("当前时间不在签批执行窗口内"),
        "错误文案不许变：{err}"
    );

    assert!(
        !state.exists(),
        "预检拒绝不得创建 state 库（挂账 #107）：{}",
        state.display()
    );
    // SQLite 打开时可能顺手建边车文件，一并确认没有。
    for suffix in ["-wal", "-shm"] {
        let mut sidecar = state.as_os_str().to_os_string();
        sidecar.push(suffix);
        assert!(
            !std::path::Path::new(&sidecar).exists(),
            "不得留下 {suffix} 边车：{}",
            std::path::Path::new(&sidecar).display()
        );
    }

    // 目录里只应剩 token 一个文件。
    let entries = std::fs::read_dir(dir.path())
        .expect("目录可读")
        .map(|entry| entry.expect("dir entry").file_name())
        .collect::<Vec<_>>();
    assert_eq!(entries, vec![std::ffi::OsString::from("token")]);
}

//! `wps-p2-longterm` 的离线验收：只验参数契约与「检查模式零副作用」，
//! 全部场景都不建网、不读生产凭据、不写生产数据目录。

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use chrono::Utc;
use serde_json::{json, Value};

fn binary() -> &'static str {
    env!("CARGO_BIN_EXE_voucher-cli")
}

fn temp_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "voucher-p2lt-cli-{}-{}-{tag}",
        std::process::id(),
        Utc::now().timestamp_nanos_opt().unwrap_or_default()
    ));
    std::fs::create_dir_all(&dir).expect("创建临时目录");
    dir
}

/// 长期单（v0.1 形状）：file_id 固定为台账、只许表 3/4、每日 22:00 一轮。
fn long_term_grant(dir: &Path) -> PathBuf {
    let value = json!({
        "file_id": "Egynh1PRpxMFFnV5FZ1vxxAyznRrPuVmh",
        "signed_by": "owner",
        "signed_at": "2026-11-25T22:27:00Z",
        "daily_rounds": 1,
        "daily_time": "22:00",
        "endpoint": "https://mcp-center.wps.cn/skill_hub/mcp",
        "page_size": 50,
        "max_total_requests": 8,
        "approved_subject": "owner",
        "sheets": [
            {"sheet_id": 3, "fields": ["单据号", "单据金额"]},
            {"sheet_id": 4, "fields": ["流水序号", "金额"]}
        ]
    });
    let path = dir.join("p2_grant.json");
    std::fs::write(&path, serde_json::to_string_pretty(&value).unwrap()).expect("写长期单");
    path
}

fn run(args: &[&str]) -> Output {
    Command::new(binary())
        .args(args)
        .output()
        .expect("运行 voucher-cli")
}

fn stdout_json(output: &Output) -> Value {
    serde_json::from_slice(&output.stdout).expect("stdout 应为 JSON")
}

fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).to_string()
}

#[test]
fn check_mode_prints_contract_without_creating_state_db() {
    let dir = temp_dir("check");
    let grant = long_term_grant(&dir);
    let state = dir.join("state.db");
    let output = run(&[
        "wps-p2-longterm",
        "--grant",
        grant.to_str().unwrap(),
        "--state",
        state.to_str().unwrap(),
        "--check",
    ]);
    assert!(output.status.success(), "检查模式必须 exit 0");
    let value = stdout_json(&output);
    assert_eq!(value["ok"], json!(true));
    assert_eq!(value["check"], json!("longterm-preflight"));
    assert_eq!(value["network"], json!("none"), "检查模式零发网");
    assert_eq!(value["sheets"], json!([3, 4]));
    assert_eq!(value["daily_time"], json!("22:00"));
    assert_eq!(value["daily_rounds"], json!(1));
    assert_eq!(value["max_total_requests"], json!(8));
    assert_eq!(value["page_size"], json!(50));
    assert!(
        value["window_note"]
            .as_str()
            .unwrap_or("")
            .contains("15 分钟"),
        "要写明窗口长度：{value}"
    );
    assert!(
        !state.exists(),
        "检查模式不得建状态库（--state 只是给执行模式留的）"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn run_mode_without_token_file_fails_with_explicit_message() {
    let dir = temp_dir("no-token-arg");
    let grant = long_term_grant(&dir);
    let state = dir.join("state.db");
    let output = run(&[
        "wps-p2-longterm",
        "--grant",
        grant.to_str().unwrap(),
        "--state",
        state.to_str().unwrap(),
    ]);
    assert_eq!(output.status.code(), Some(2), "缺参数属参数错误（exit 2）");
    let text = stderr(&output);
    assert!(text.contains("--token-file"), "要指名缺哪个参数：{text}");
    assert!(!state.exists(), "参数错误不得建状态库");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn cursor_and_page_flags_are_rejected() {
    let dir = temp_dir("cursor");
    let grant = long_term_grant(&dir);
    for flag in ["--cursor", "--page"] {
        let output = run(&[
            "wps-p2-longterm",
            "--grant",
            grant.to_str().unwrap(),
            flag,
            "1",
        ]);
        assert_eq!(output.status.code(), Some(2), "{flag} 必须被拒绝");
        let text = stderr(&output);
        assert!(
            text.contains("--cursor/--page"),
            "{flag} 的拒绝文案要说清原因：{text}"
        );
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn missing_token_file_reports_credentials_error_and_keeps_no_state_db() {
    let dir = temp_dir("missing-token");
    let grant = long_term_grant(&dir);
    let state = dir.join("state.db");
    let output = run(&[
        "wps-p2-longterm",
        "--grant",
        grant.to_str().unwrap(),
        "--token-file",
        dir.join("no-such-token").to_str().unwrap(),
        "--state",
        state.to_str().unwrap(),
    ]);
    assert_eq!(
        output.status.code(),
        Some(1),
        "凭据缺失属业务错误（exit 1）"
    );
    let value = stdout_json(&output);
    assert_eq!(value["ok"], json!(false));
    assert_eq!(value["error"]["code"], json!("P2_E_CREDENTIALS"));
    assert!(
        value["error"]["message"]
            .as_str()
            .unwrap_or("")
            .contains("token 文件不可读"),
        "要说清缺的是凭据：{value}"
    );
    assert!(
        !state.exists(),
        "凭据缺失时先读凭据再开状态库，不该留下状态库"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

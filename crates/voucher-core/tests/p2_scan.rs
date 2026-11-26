//! 扫描运行（scan-run）的离线契约测试：不连真实端点，只用本地桩传输。

use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use chrono::{DateTime, TimeZone, Utc};
use serde_json::{json, Value};
use voucher_core::services::wps_p2::{
    MemoryConsumption, P2Credential, P2Endpoint, P2Error, P2ScanRun, P2ScanSpec, P2Transport,
};

/// 本文件专用临时目录：`pid + 进程内原子序号`（t69 / 终验 F3）。
///
/// 旧写法用 `SystemTime::now().as_nanos()` 参与命名，但 macOS 上该时钟粒度粗，
/// 并行用例可能取到同一纳秒 → 撞同一目录。这里改用原子计数器：同一进程内必不重复，
/// 跨进程由 pid 区分；计数从 0 递增，重跑也会拿到新目录，无需先删旧目录。
fn unique_dir(prefix: &str) -> std::path::PathBuf {
    use std::sync::atomic::AtomicU64;
    static SEQ: AtomicU64 = AtomicU64::new(0);
    let seq = SEQ.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("{prefix}-{}-{seq}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("建临时目录");
    dir
}

#[derive(Debug, Clone, Copy)]
enum Mode {
    Stable,
    LeakField,
    Alternate,
    ShortCursor,
    /// 200 但形状不符（缺 records），且响应体里回显 token / cookie。
    Malformed,
}

struct Scripted {
    calls: Arc<AtomicUsize>,
    mode: Mode,
    bodies: Mutex<Vec<Value>>,
}

impl Scripted {
    fn new(mode: Mode) -> Self {
        Self {
            calls: Arc::new(AtomicUsize::new(0)),
            mode,
            bodies: Mutex::new(Vec::new()),
        }
    }

    /// 传输被移进 `P2ScanRun` 后仍可观察调用次数：零请求断言靠它。
    fn handle(&self) -> Arc<AtomicUsize> {
        self.calls.clone()
    }
}

struct Tok;

impl P2Credential for Tok {
    fn access_token(&self) -> Result<String, P2Error> {
        Ok("synthetic-scan-token".into())
    }
    fn subject(&self) -> Option<String> {
        Some("tenant-a/reader".into())
    }
}

fn page(sheet_id: i64, cursor: Option<&str>, value: &str) -> Value {
    json!({
        "code": 0,
        "data": { "detail": {
            "records": [{ "id": format!("r{sheet_id}-{value}"), "fields": { "A": value } }],
            "offset": cursor,
        }}
    })
}

impl P2Transport for Scripted {
    fn initialize(
        &self,
        _endpoint: &P2Endpoint,
        _auth: Option<&str>,
        _deadline: Duration,
    ) -> Result<String, P2Error> {
        Ok("scan-session".into())
    }
    fn call(
        &self,
        _endpoint: &P2Endpoint,
        _session: &str,
        _action: &str,
        args: &Value,
        _auth: Option<&str>,
        _deadline: Duration,
    ) -> Result<Value, P2Error> {
        self.bodies.lock().unwrap().push(args.clone());
        let n = self.calls.fetch_add(1, Ordering::SeqCst);
        let sheet = args["sheet_id"].as_i64().unwrap_or_default();
        let offset = args["offset"].as_str().unwrap_or_default();
        match self.mode {
            Mode::LeakField => Ok(json!({
                "code": 0,
                "data": { "detail": { "records": [{ "id": "leak", "fields": { "A": "v", "C": "未批准" } }], "offset": null } }
            })),
            Mode::Stable => {
                let cursor = if sheet == 1 && offset.is_empty() {
                    Some("c1")
                } else {
                    None
                };
                Ok(page(sheet, cursor, "v"))
            }
            Mode::Alternate => Ok(page(sheet, None, &format!("v{n}"))),
            Mode::ShortCursor => {
                if sheet == 2 && offset.is_empty() {
                    Ok(page(sheet, None, "v"))
                } else {
                    Ok(page(sheet, Some("c2"), "v"))
                }
            }
            Mode::Malformed => Ok(json!({
                "code": 0,
                "message": "ok",
                "token": "synthetic-scan-token",
                "cookie": "session=scan",
                "data": { "detail": { "total": 0 } }
            })),
        }
    }
}

fn at(minute: u32) -> DateTime<Utc> {
    Utc.with_ymd_and_hms(2026, 11, 24, 2, minute, 0).unwrap()
}

fn spec(pages: &[(i64, u32)], max_reads: u32, max_total: u32) -> P2ScanSpec {
    let mut sheets = BTreeMap::new();
    let mut page_map = BTreeMap::new();
    for (sheet, count) in pages {
        sheets.insert(*sheet, BTreeSet::from(["A".to_string()]));
        page_map.insert(*sheet, *count);
    }
    P2ScanSpec {
        endpoint: P2Endpoint::parse("https://mcp-center.wps.cn/skill_hub/mcp").unwrap(),
        file_id: "file_scan_fixture".into(),
        approved_file_id: "file_scan_fixture".into(),
        grant_id: "A2-SCAN-TEST-01".into(),
        approved_by: "测试签批人".into(),
        approved_subject: Some("tenant-a/reader".into()),
        sheets,
        pages: page_map,
        page_size: 50,
        window_start: at(0),
        window_end: at(10),
        max_reads,
        max_total,
        terminate_allowed: true,
    }
}

#[test]
fn scan_spec_validation_rejects_out_of_contract_ranges() {
    let mut too_long = spec(&[(1, 1), (2, 1)], 4, 12);
    too_long.window_end = at(40);
    assert!(matches!(too_long.validate(), Err(P2Error::Window(_))));

    let too_few_reads = spec(&[(1, 2), (2, 2)], 6, 12);
    assert!(matches!(
        too_few_reads.validate(),
        Err(P2Error::ExecLimit(_))
    ));

    let mut pages_gap = spec(&[(1, 1), (2, 1)], 4, 12);
    pages_gap.pages.insert(3, 2);
    assert!(matches!(pages_gap.validate(), Err(P2Error::Scope(_))));

    let mut no_signer = spec(&[(1, 1)], 2, 12);
    no_signer.approved_by.clear();
    assert!(matches!(no_signer.validate(), Err(P2Error::NotApproved)));
}

#[test]
fn scan_reads_two_passes_and_consumes_grant_once() {
    let transport = Scripted::new(Mode::Stable);
    let consumption = Arc::new(MemoryConsumption::default());
    let run = P2ScanRun::new(transport, Some(Arc::new(Tok)))
        .with_state(consumption.clone())
        .with_clock(Arc::new(FixedClock(at(1))));
    let outcome = run.run(&spec(&[(1, 2), (2, 1)], 6, 14)).unwrap();
    assert!(outcome.stable);
    assert_eq!(outcome.reads, 6);
    assert_eq!(outcome.pass1.len(), 2);
    assert_eq!(outcome.pass1[0].digest, outcome.pass2[0].digest);

    let again = run.run(&spec(&[(1, 2), (2, 1)], 6, 14));
    assert!(matches!(again, Err(P2Error::AlreadyUsed(_))));
}

#[test]
fn scan_detects_digest_mismatch_between_passes() {
    let run = P2ScanRun::new(Scripted::new(Mode::Alternate), Some(Arc::new(Tok)))
        .with_state(Arc::new(MemoryConsumption::default()))
        .with_clock(Arc::new(FixedClock(at(1))));
    let err = run.run(&spec(&[(1, 1), (2, 1)], 4, 12)).unwrap_err();
    assert_eq!(err.code(), "P2_E_INCONSISTENT");
}

#[test]
fn scan_detects_missing_page_in_second_pass() {
    let run = P2ScanRun::new(Scripted::new(Mode::ShortCursor), Some(Arc::new(Tok)))
        .with_state(Arc::new(MemoryConsumption::default()))
        .with_clock(Arc::new(FixedClock(at(1))));
    let err = run.run(&spec(&[(2, 2)], 4, 12)).unwrap_err();
    assert_eq!(err.code(), "P2_E_INCOMPLETE");
}

#[test]
fn scan_rejects_unapproved_field_before_counting_records() {
    let spec = spec(&[(1, 1)], 2, 12);
    let run = P2ScanRun::new(Scripted::new(Mode::LeakField), Some(Arc::new(Tok)))
        .with_state(Arc::new(MemoryConsumption::default()))
        .with_clock(Arc::new(FixedClock(at(1))));
    let err = run.run(&spec).unwrap_err();
    assert_eq!(err.code(), "P2_E_SCOPE");
    assert!(err.to_string().contains("表 1"));
    assert!(!err.to_string().contains("未批准"));
}

#[test]
fn scan_rejects_file_id_outside_approved_target() {
    let mut spec = spec(&[(1, 1)], 2, 12);
    spec.file_id = "another_copy".into();
    assert!(matches!(spec.validate(), Err(P2Error::Target(_))));

    let transport = Scripted::new(Mode::Stable);
    let calls = transport.handle();
    let run = P2ScanRun::new(transport, Some(Arc::new(Tok)))
        .with_state(Arc::new(MemoryConsumption::default()))
        .with_clock(Arc::new(FixedClock(at(1))));
    let err = run.run(&spec).unwrap_err();
    assert_eq!(err.code(), "P2_E_TARGET");
    assert_eq!(calls.load(Ordering::SeqCst), 0, "目标越界不得产生任何请求");
}

#[test]
fn scan_without_approved_subject_refuses_before_consuming_grant() {
    let mut missing = spec(&[(1, 2)], 4, 12);
    missing.approved_subject = None;
    let consumption = Arc::new(MemoryConsumption::default());
    let run = P2ScanRun::new(Scripted::new(Mode::Stable), Some(Arc::new(Tok)))
        .with_state(consumption)
        .with_clock(Arc::new(FixedClock(at(1))));
    let err = run.run(&missing).unwrap_err();
    assert_eq!(err.code(), "P2_E_SCOPE_PENDING");

    // 关键：主体缺失属「本地可判」的拒绝，不得烧掉一次性授权。
    let outcome = run.run(&spec(&[(1, 2)], 4, 12)).unwrap();
    assert!(outcome.stable, "补正主体后同一 grant 仍可执行一次");
}

#[test]
fn scan_rejects_subject_mismatch_before_any_request() {
    struct OtherSubject;
    impl P2Credential for OtherSubject {
        fn access_token(&self) -> Result<String, P2Error> {
            Ok("synthetic-scan-token".into())
        }
        fn subject(&self) -> Option<String> {
            Some("tenant-b/reader".into())
        }
    }
    let transport = Scripted::new(Mode::Stable);
    let calls = transport.handle();
    let run = P2ScanRun::new(transport, Some(Arc::new(OtherSubject)))
        .with_state(Arc::new(MemoryConsumption::default()))
        .with_clock(Arc::new(FixedClock(at(1))));
    let err = run.run(&spec(&[(1, 1)], 2, 12)).unwrap_err();
    assert_eq!(err.code(), "P2_E_SCOPE");
    assert_eq!(calls.load(Ordering::SeqCst), 0, "主体不符不得发网");
}

#[test]
fn scan_keeps_redacted_raw_response_on_malformed_shape() {
    let dir = unique_dir("p2-raw-scan-test");
    let transport = Scripted::new(Mode::Malformed);
    let calls = transport.handle();
    let run = P2ScanRun::new(transport, Some(Arc::new(Tok)))
        .with_state(Arc::new(MemoryConsumption::default()))
        .with_clock(Arc::new(FixedClock(at(1))))
        .with_evidence_dir(dir.clone());
    let err = run.run(&spec(&[(1, 1)], 2, 12)).unwrap_err();
    let text = err.to_string();
    assert_eq!(err.code(), "P2_E_MALFORMED");
    assert!(
        text.contains("原始响应已存到"),
        "错误里要带出落盘路径：{text}"
    );
    assert!(
        text.contains("本单已消费、不可复用"),
        "错误里要说明单据已消费：{text}"
    );
    assert!(
        text.contains("先用已签的长期只读单验证链路"),
        "错误里要提示先验链路：{text}"
    );
    assert_eq!(calls.load(Ordering::SeqCst), 1, "只发一次读请求就停止");

    let files: Vec<_> = std::fs::read_dir(&dir)
        .expect("证据目录应存在")
        .map(|entry| entry.expect("dir entry").path())
        .collect();
    assert_eq!(files.len(), 1, "失败页只留一份现场：{files:?}");
    let name = files[0]
        .file_name()
        .expect("file name")
        .to_string_lossy()
        .to_string();
    assert!(name.contains("sheet1"), "文件名要含表号：{name}");
    assert!(name.contains("page1"), "文件名要含页码：{name}");
    assert!(text.contains(&name), "错误文案要含文件名：{text}");

    let content = std::fs::read_to_string(&files[0]).expect("现场可读");
    assert!(content.contains("<redacted>"), "凭据要打码：{content}");
    assert!(
        !content.contains("synthetic-scan-token"),
        "落盘不得含 token 明文：{content}"
    );
    assert!(
        !content.contains("session=scan"),
        "落盘不得含 cookie 明文：{content}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

struct FixedClock(DateTime<Utc>);

impl voucher_core::services::wps_p2::P2Clock for FixedClock {
    fn now(&self) -> DateTime<Utc> {
        self.0
    }
}

// ---------- 长期只读单（v0.1，表 3/4）手动跑一轮：离线边界 ----------

fn long_term_grant_value() -> Value {
    json!({
        "file_id": voucher_core::services::wps_p2::P2_LONG_TERM_FILE_ID,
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
    })
}

fn temp_path(tag: &str) -> std::path::PathBuf {
    unique_dir(&format!("p2-longterm-test-{tag}"))
}

#[test]
fn long_term_loader_rejects_sheet_outside_signed_scope() {
    let dir = temp_path("scope");
    let mut value = long_term_grant_value();
    value["sheets"] = json!([{"sheet_id": 5, "fields": ["电表编号"]}]);
    let path = dir.join("grant.json");
    std::fs::write(&path, serde_json::to_string_pretty(&value).unwrap()).expect("写授权单");
    let err = voucher_core::services::wps_p2::load_long_term_grant(&path)
        .expect_err("表 5 不在签署范围（仅 3 单据 / 4 资金流水），必须拒绝");
    assert!(
        err.contains("不在签署授权范围"),
        "拒绝原因要写清范围：{err}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn long_term_loader_derives_only_the_daily_2200_window() {
    let dir = temp_path("window");
    let path = dir.join("grant.json");
    std::fs::write(
        &path,
        serde_json::to_string_pretty(&long_term_grant_value()).unwrap(),
    )
    .expect("写授权单");
    let grant = voucher_core::services::wps_p2::load_long_term_grant(&path).expect("授权单可解析");
    assert_eq!(grant.daily_hour, 22);
    assert_eq!(grant.daily_minute, 0);
    assert_eq!(
        grant.grant.window_end - grant.grant.window_start,
        chrono::Duration::minutes(15),
        "长期单窗口固定 15 分钟"
    );
    assert!(grant.grant.long_term, "长期单必须标 long_term");
    assert_eq!(
        grant.grant.sheets.keys().copied().collect::<Vec<_>>(),
        vec![3, 4],
        "只许签名过的两张表"
    );
    assert_eq!(grant.grant.max_total_requests, 8);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn long_term_round_fails_on_missing_token_file_without_creating_state() {
    let dir = temp_path("notoken");
    let missing_token = dir.join("no-such-token");
    let state = dir.join("state.db");
    let grant_path = dir.join("grant.json");
    std::fs::write(
        &grant_path,
        serde_json::to_string_pretty(&long_term_grant_value()).unwrap(),
    )
    .expect("写授权单");
    let grant =
        voucher_core::services::wps_p2::load_long_term_grant(&grant_path).expect("授权单可解析");
    let err =
        voucher_core::services::wps_p2::run_long_term_round(&grant, &missing_token, &state, 8)
            .expect_err("缺凭据必须在发网前就报错");
    assert_eq!(err.code(), "P2_E_CREDENTIALS");
    assert!(
        err.to_string().contains("token 文件不可读"),
        "要说清是哪一步缺东西：{err}"
    );
    assert!(!state.exists(), "凭据缺失时不该建状态库（先读凭据再开库）");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn long_term_round_refuses_outside_window_before_any_request() {
    let dir = temp_path("window-out");
    let token = dir.join("token");
    std::fs::write(&token, "synthetic-longterm-token\n").expect("写 token");
    let state = dir.join("state.db");
    let grant_path = dir.join("grant.json");
    std::fs::write(
        &grant_path,
        serde_json::to_string_pretty(&long_term_grant_value()).unwrap(),
    )
    .expect("写授权单");
    let mut grant =
        voucher_core::services::wps_p2::load_long_term_grant(&grant_path).expect("解析");
    // 把窗口挪到过去：preflight 必须在建立会话之前拒绝，因此这一发零请求。
    grant.grant.window_start = Utc::now() - chrono::Duration::hours(2);
    grant.grant.window_end = Utc::now() - chrono::Duration::minutes(105);
    let err = voucher_core::services::wps_p2::run_long_term_round(&grant, &token, &state, 8)
        .expect_err("窗口外必须拒绝");
    assert_eq!(err.code(), "P2_E_WINDOW");
    assert!(
        err.to_string().contains("不在签批执行窗口内"),
        "拒绝理由要可核对：{err}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

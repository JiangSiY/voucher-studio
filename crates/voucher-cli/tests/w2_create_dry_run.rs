//! `w2-create-dry-run` 的离线验收：只证明「预检结论正确 + 一行 JSON + 零写入」。
//!
//! 四张同步表的 `COUNT(*)` 前后必须完全一致——这是「干跑没有偷偷写库」的硬证据；
//! 全部场景都不发任何远端请求（命令内传输层是 `OfflineDryRunTransport`，只报错）。

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use chrono::Utc;
use serde_json::{json, Value};

fn binary() -> &'static str {
    env!("CARGO_BIN_EXE_voucher-cli")
}

fn temp_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "voucher-w2dry-{}-{}-{tag}",
        std::process::id(),
        Utc::now().timestamp_nanos_opt().unwrap_or_default()
    ));
    std::fs::create_dir_all(&dir).expect("创建临时目录");
    dir
}

fn write_input(dir: &Path, value: &Value) -> PathBuf {
    let path = dir.join("input.json");
    std::fs::write(&path, serde_json::to_string_pretty(value).unwrap()).expect("写输入");
    path
}

fn run(args: &[&str]) -> Output {
    Command::new(binary())
        .args(args)
        .output()
        .expect("运行 voucher-cli")
}

fn stdout_json(out: &Output) -> Value {
    serde_json::from_slice(&out.stdout)
        .unwrap_or_else(|_| panic!("stdout 不是 JSON：{}", String::from_utf8_lossy(&out.stdout)))
}

/// 四张同步表的行数：wps_write_intents / wps_links / wps_idempotency_keys / wps_sync_runs。
fn sync_table_counts(path: &Path) -> [i64; 4] {
    let counts = {
        let conn = voucher_core::db::connection::open(path).expect("打开库");
        [
            "wps_write_intents",
            "wps_links",
            "wps_idempotency_keys",
            "wps_sync_runs",
        ]
        .map(|table| {
            conn.query_row(&format!("SELECT COUNT(*) FROM {table}"), (), |row| {
                row.get::<_, i64>(0)
            })
            .unwrap_or_else(|err| panic!("统计 {table} 失败：{err}"))
        })
    };
    // 辅助函数只查数，但 `open` 会把库切回 WAL；查完复原成 DELETE，
    // 否则下一次 `--allow-existing-db` 会被只读分支按 WAL 拒绝。
    reset_journal_mode(path);
    counts
}

fn table_names(path: &Path) -> Vec<String> {
    let names = {
        let conn = voucher_core::db::connection::open(path).expect("打开库");
        let mut stmt = conn
            .prepare("SELECT name FROM sqlite_master WHERE type = 'table' ORDER BY name")
            .expect("准备查询");
        stmt.query_map((), |row| row.get::<_, String>(0))
            .expect("查表名")
            .collect::<std::result::Result<Vec<_>, _>>()
            .expect("取表名")
    };
    reset_journal_mode(path);
    names
}

/// 把库切回 DELETE 日志模式：`connection::open` 会把 journal 模式设回 WAL，
/// 只读分支随后就会拒绝这个库。
fn reset_journal_mode(path: &Path) {
    let conn = voucher_core::db::connection::open(path).expect("打开库");
    conn.query_row("PRAGMA journal_mode = DELETE", [], |row| {
        row.get::<_, String>(0)
    })
    .expect("切回回滚日志模式");
}

#[test]
fn valid_batch_is_accepted_and_writes_nothing() {
    let dir = temp_dir("ok");
    let db = dir.join("w2.db");
    // 库文件不存在：命令自己建库 + 跑既有迁移，这也是验收的一部分。
    assert!(!db.exists(), "起点必须是空目录");
    let input = write_input(
        &dir,
        &json!({
            "sheet_id": 3,
            "records": [
                {"fields": {"应收单号": "AR-1001"}, "idempotency_key": "idem-AR-1001", "business_date": "2026-11-20"},
                {"fields": {"应收单号": "AR-1002"}, "idempotency_key": "idem-AR-1002", "business_date": "2026-11-20"}
            ]
        }),
    );

    let out = run(&[
        "w2-create-dry-run",
        "--db",
        db.to_str().unwrap(),
        "--input",
        input.to_str().unwrap(),
    ]);
    assert_eq!(
        out.status.code(),
        Some(0),
        "stderr：{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let payload = stdout_json(&out);
    assert_eq!(payload["ok"], json!(true));
    assert_eq!(payload["command"], json!("w2-create-dry-run"));
    assert_eq!(payload["transport"], json!("offline"));
    assert_eq!(payload["accepted"], json!(true));
    assert_eq!(payload["sheet_id"], json!(3));
    let outcomes = payload["outcomes"].as_array().expect("outcomes 数组");
    assert_eq!(outcomes.len(), 2);
    for outcome in outcomes {
        assert_eq!(outcome["status"], json!("would_create"));
        assert_eq!(outcome["code"], Value::Null);
    }
    assert_eq!(outcomes[0]["idempotency_key"], json!("idem-AR-1001"));
    assert_eq!(outcomes[1]["idempotency_key"], json!("idem-AR-1002"));

    assert_eq!(sync_table_counts(&db), [0, 0, 0, 0], "干跑不得写任何同步表");
}

#[test]
fn dedupe_only_sheet_is_rejected_but_still_exits_zero() {
    let dir = temp_dir("reject");
    let db = dir.join("w2.db");
    // 先建库，才能取到「运行前」的基线行数；既有库必须显式放行，且只读试跑。
    // 只读分支只接受回滚日志模式（WAL 会被拒），所以副本先切成 DELETE。
    seed_db(&db, "DELETE");
    let before = sync_table_counts(&db);
    let input = write_input(
        &dir,
        &json!({
            "sheet_id": 5,
            "records": [
                {"fields": {"调整编号": "ADJ-0001"}, "idempotency_key": "idem-ADJ-0001"},
                {"fields": {"调整编号": "ADJ-0002"}, "idempotency_key": "idem-ADJ-0002"}
            ]
        }),
    );

    let out = run(&[
        "w2-create-dry-run",
        "--db",
        db.to_str().unwrap(),
        "--input",
        input.to_str().unwrap(),
        "--allow-existing-db",
    ]);
    // 整批被拒是业务结果，不是程序错误。
    assert_eq!(
        out.status.code(),
        Some(0),
        "stderr：{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let payload = stdout_json(&out);
    assert_eq!(payload["accepted"], json!(false));
    let outcomes = payload["outcomes"].as_array().expect("outcomes 数组");
    assert_eq!(outcomes.len(), 2);
    for outcome in outcomes {
        assert_eq!(outcome["status"], json!("rejected"));
        assert_eq!(outcome["code"], json!("WPS_E_DEDUPE_ONLY"));
        assert!(
            outcome["message"].as_str().is_some_and(|m| !m.is_empty()),
            "拒绝必须带人话原因"
        );
    }
    assert_eq!(sync_table_counts(&db), before, "拒绝路径同样零写入");
}

#[test]
fn empty_records_is_a_usage_error_and_creates_no_db() {
    let dir = temp_dir("empty");
    let db = dir.join("w2.db");
    let input = write_input(&dir, &json!({"sheet_id": 3, "records": []}));

    let out = run(&[
        "w2-create-dry-run",
        "--db",
        db.to_str().unwrap(),
        "--input",
        input.to_str().unwrap(),
    ]);
    assert_eq!(out.status.code(), Some(2));
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("records 缺失或为空"), "stderr：{stderr}");
    assert!(out.stdout.is_empty(), "参数错误不得输出业务 JSON");
    assert!(!db.exists(), "输入校验必须先于建库");
}

#[test]
fn malformed_json_is_a_usage_error() {
    let dir = temp_dir("badjson");
    let db = dir.join("w2.db");
    let input = dir.join("input.json");
    std::fs::write(&input, "{not-json").expect("写坏输入");

    let out = run(&[
        "w2-create-dry-run",
        "--db",
        db.to_str().unwrap(),
        "--input",
        input.to_str().unwrap(),
    ]);
    assert_eq!(out.status.code(), Some(2));
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("输入不是合法 JSON"),
        "stderr：{}",
        String::from_utf8_lossy(&out.stderr)
    );
}

#[test]
fn missing_db_or_input_flag_is_a_usage_error() {
    let out = run(&["w2-create-dry-run"]);
    assert_eq!(out.status.code(), Some(2));
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("需要 --db 与 --input"),
        "stderr：{}",
        String::from_utf8_lossy(&out.stderr)
    );
}

#[test]
fn existing_non_empty_db_is_refused_without_flag_and_left_untouched() {
    let dir = temp_dir("existing");
    let db = dir.join("w2.db");
    // 只读分支只接受回滚日志模式（WAL 会被拒），所以副本先切成 DELETE。
    seed_db(&db, "DELETE");
    let before = std::fs::metadata(&db).expect("取元数据");
    assert!(before.len() > 0, "前提：既有库非空");
    let input = write_input(
        &dir,
        &json!({
            "sheet_id": 3,
            "records": [
                {"fields": {"应收单号": "AR-9001"}, "idempotency_key": "idem-AR-9001", "business_date": "2026-11-20"}
            ]
        }),
    );

    let out = run(&[
        "w2-create-dry-run",
        "--db",
        db.to_str().unwrap(),
        "--input",
        input.to_str().unwrap(),
    ]);
    assert_eq!(out.status.code(), Some(2));
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("干跑只接受新建库"), "stderr：{stderr}");
    assert!(stderr.contains("--allow-existing-db"), "stderr：{stderr}");
    assert!(out.stdout.is_empty(), "拒绝不得输出业务 JSON");

    let after = std::fs::metadata(&db).expect("取元数据");
    assert_eq!(after.len(), before.len(), "既有库大小不得变化");
    assert_eq!(
        after.modified().expect("mtime"),
        before.modified().expect("mtime"),
        "命令不得打开既有库：mtime 变化说明碰过它"
    );
}

#[test]
fn allow_existing_db_never_creates_tables_when_schema_is_missing() {
    let dir = temp_dir("allow-missing");
    let db = dir.join("w2.db");
    {
        let conn = voucher_core::db::connection::open(&db).expect("建库");
        conn.query_row("PRAGMA journal_mode = DELETE", [], |row| {
            row.get::<_, String>(0)
        })
        .expect("切回滚日志模式");
        // 只有一张无关表：非空、但不是 v0.28 的 WPS 库结构。
        conn.execute_batch("CREATE TABLE marker(id INTEGER)")
            .expect("建占位表");
    }
    let before = table_names(&db);
    let input = write_input(
        &dir,
        &json!({
            "sheet_id": 3,
            "records": [
                {"fields": {"应收单号": "AR-9101"}, "idempotency_key": "idem-AR-9101", "business_date": "2026-11-20"}
            ]
        }),
    );

    let out = run(&[
        "w2-create-dry-run",
        "--db",
        db.to_str().unwrap(),
        "--input",
        input.to_str().unwrap(),
        "--allow-existing-db",
    ]);
    assert_eq!(
        out.status.code(),
        Some(1),
        "stderr：{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("干跑不会自动建表"),
        "stderr：{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(table_names(&db), before, "既有库不得新增任何表");
}

#[test]
fn allow_existing_db_reads_a_valid_database_without_writing() {
    let dir = temp_dir("allow-valid");
    let db = dir.join("w2.db");
    // 只读分支只接受回滚日志模式（WAL 会被拒），所以副本先切成 DELETE。
    seed_db(&db, "DELETE");
    let before_tables = table_names(&db);
    let before_counts = sync_table_counts(&db);
    let input = write_input(
        &dir,
        &json!({
            "sheet_id": 3,
            "records": [
                {"fields": {"应收单号": "AR-9201"}, "idempotency_key": "idem-AR-9201", "business_date": "2026-11-20"}
            ]
        }),
    );

    let out = run(&[
        "w2-create-dry-run",
        "--db",
        db.to_str().unwrap(),
        "--input",
        input.to_str().unwrap(),
        "--allow-existing-db",
    ]);
    assert_eq!(
        out.status.code(),
        Some(0),
        "stderr：{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let payload = stdout_json(&out);
    assert_eq!(payload["accepted"], json!(true));
    assert_eq!(payload["outcomes"][0]["status"], json!("would_create"));
    assert_eq!(table_names(&db), before_tables, "不得新增表");
    assert_eq!(sync_table_counts(&db), before_counts, "四张同步表不得变化");
}

#[test]
fn required_refs_pointing_at_missing_record_is_rejected_by_reference_gate() {
    let dir = temp_dir("ref-missing");
    let db = dir.join("w2.db");
    // 只读分支只接受回滚日志模式（WAL 会被拒），所以副本先切成 DELETE。
    seed_db(&db, "DELETE");
    let before = sync_table_counts(&db);
    let input = write_input(
        &dir,
        &json!({
            "sheet_id": 3,
            "records": [{
                "fields": {"应收单号": "AR-9301"},
                "idempotency_key": "idem-AR-9301",
                "business_date": "2026-11-20",
                "required_refs": [{"sheet_id": 1, "business_key": "根本不存在的客户"}]
            }]
        }),
    );

    let out = run(&[
        "w2-create-dry-run",
        "--db",
        db.to_str().unwrap(),
        "--input",
        input.to_str().unwrap(),
        "--allow-existing-db",
    ]);
    assert_eq!(
        out.status.code(),
        Some(0),
        "stderr：{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let payload = stdout_json(&out);
    assert_eq!(payload["accepted"], json!(false));
    assert_eq!(payload["outcomes"][0]["status"], json!("rejected"));
    assert_eq!(payload["outcomes"][0]["code"], json!("WPS_E_REF_MISSING"));
    assert_eq!(payload["outcomes"][0]["gate"], json!("reference"));
    assert_eq!(sync_table_counts(&db), before, "引用门拒绝同样零写入");
}

#[test]
fn missing_target_voucher_is_rejected_by_target_voucher_gate() {
    let dir = temp_dir("target-missing");
    let db = dir.join("w2.db");
    // 只读分支只接受回滚日志模式（WAL 会被拒），所以副本先切成 DELETE。
    seed_db(&db, "DELETE");
    let before = sync_table_counts(&db);
    let input = write_input(
        &dir,
        &json!({
            "sheet_id": 3,
            "records": [{
                "fields": {"应收单号": "AR-9401"},
                "idempotency_key": "idem-AR-9401",
                "business_date": "2026-11-20",
                "target_voucher_id": 999_999
            }]
        }),
    );

    let out = run(&[
        "w2-create-dry-run",
        "--db",
        db.to_str().unwrap(),
        "--input",
        input.to_str().unwrap(),
        "--allow-existing-db",
    ]);
    assert_eq!(
        out.status.code(),
        Some(0),
        "stderr：{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let payload = stdout_json(&out);
    assert_eq!(payload["accepted"], json!(false));
    assert_eq!(
        payload["outcomes"][0]["code"],
        json!("WPS_E_TARGET_MISSING")
    );
    assert_eq!(payload["outcomes"][0]["gate"], json!("target_voucher"));
    assert_eq!(sync_table_counts(&db), before, "目标凭证门拒绝同样零写入");
}

#[test]
fn omitting_the_new_optional_fields_keeps_the_previous_output_shape() {
    let dir = temp_dir("regression");
    let db = dir.join("w2.db");
    let input = write_input(
        &dir,
        &json!({
            "sheet_id": 3,
            "records": [{
                "fields": {"应收单号": "AR-9501"},
                "idempotency_key": "idem-AR-9501",
                "business_date": "2026-11-20"
            }]
        }),
    );

    let out = run(&[
        "w2-create-dry-run",
        "--db",
        db.to_str().unwrap(),
        "--input",
        input.to_str().unwrap(),
    ]);
    assert_eq!(
        out.status.code(),
        Some(0),
        "stderr：{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let payload = stdout_json(&out);
    assert_eq!(payload["accepted"], json!(true));
    let outcome = &payload["outcomes"][0];
    assert_eq!(outcome["status"], json!("would_create"));
    assert_eq!(outcome["code"], json!(null));
    assert_eq!(outcome["gate"], json!(null), "无门拒绝时 gate 必须为 null");
    // 顶层与单条结果的键集合必须与扩展前一致（gate 是唯一新增，且固定出现）。
    let top_keys = payload
        .as_object()
        .expect("对象")
        .keys()
        .cloned()
        .collect::<Vec<_>>();
    assert_eq!(
        top_keys,
        vec![
            "accepted",
            "command",
            "ok",
            "outcomes",
            "sheet_id",
            "transport"
        ]
    );
    let outcome_keys = outcome
        .as_object()
        .expect("对象")
        .keys()
        .cloned()
        .collect::<Vec<_>>();
    assert_eq!(
        outcome_keys,
        vec!["code", "gate", "idempotency_key", "message", "status"]
    );
}

#[test]
fn malformed_required_refs_shape_is_a_usage_error_and_creates_no_db() {
    let dir = temp_dir("ref-shape");
    let db = dir.join("w2.db");
    let input = write_input(
        &dir,
        &json!({
            "sheet_id": 3,
            "records": [{
                "fields": {"应收单号": "AR-9601"},
                "idempotency_key": "idem-AR-9601",
                "business_date": "2026-11-20",
                "required_refs": "不是数组"
            }]
        }),
    );

    let out = run(&[
        "w2-create-dry-run",
        "--db",
        db.to_str().unwrap(),
        "--input",
        input.to_str().unwrap(),
    ]);
    assert_eq!(out.status.code(), Some(2));
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.contains("第 1 条记录 required_refs"),
        "stderr：{stderr}"
    );
    assert!(stderr.contains("必须是数组"), "stderr：{stderr}");
    assert!(!db.exists(), "形状错误必须在建库之前拒绝");
}

// ── 既有库只读分支（挂账 #77）────────────────────────────────────────────
//
// `--allow-existing-db` 不能再走 `connection::open`：那会 create_dir_all 并
// `PRAGMA journal_mode = WAL`，在目标库旁留下 `-wal`/`-shm`。下面的用例只认
// 「目录文件名集合 + 库文件 len/mtime」这类硬证据，不看 db 单文件。
//
// 另外：WAL 库的只读连接也会补 `-shm`、快照还会随写入方变化，所以只接受
// 独立、已关闭、已转成 DELETE 日志模式的副本；WAL 一律拒绝。

fn sidecar(path: &Path, suffix: &str) -> PathBuf {
    let mut raw = path.as_os_str().to_os_string();
    raw.push(suffix);
    PathBuf::from(raw)
}

fn dir_entries(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(dir)
        .expect("读目录")
        .map(|entry| {
            entry
                .expect("目录项")
                .file_name()
                .to_string_lossy()
                .into_owned()
        })
        .collect();
    names.sort();
    names
}

/// 库头第 18/19 字节都是 2 = WAL 模式（journal_mode 是写进文件头的持久设置）。
fn journal_mode_is_wal(path: &Path) -> bool {
    let header = std::fs::read(path).expect("读库头");
    header.len() > 19 && header[18] == 2 && header[19] == 2
}

fn seed_db(path: &Path, journal_mode: &str) {
    let conn = voucher_core::db::connection::open(path).expect("建库");
    let mode: String = conn
        .query_row(
            &format!("PRAGMA journal_mode = {journal_mode}"),
            [],
            |row| row.get(0),
        )
        .expect("切 journal 模式");
    assert_eq!(
        mode.to_lowercase(),
        journal_mode.to_lowercase(),
        "前提：库必须是 {journal_mode} 模式"
    );
    voucher_core::db::schema::init(&conn).expect("建表");
    // 连接在函数结束时关闭：干净关闭会删掉边车文件。
}

fn dry_run_input(dir: &Path, value: &Value) -> PathBuf {
    write_input(dir, value)
}

#[test]
fn existing_wal_database_is_refused_and_left_untouched() {
    let dir = temp_dir("ro-wal");
    let db = dir.join("w2.db");
    seed_db(&db, "WAL");
    assert!(journal_mode_is_wal(&db), "前提：既有库必须是 WAL 模式");
    assert!(
        !sidecar(&db, "-wal").exists() && !sidecar(&db, "-shm").exists(),
        "前提：关闭写连接后不应留下边车文件"
    );

    let input = dry_run_input(
        &dir,
        &json!({
            "sheet_id": 3,
            "records": [{
                "fields": {"应收单号": "AR-9701"},
                "idempotency_key": "idem-AR-9701",
                "business_date": "2026-11-20"
            }]
        }),
    );
    let before_entries = dir_entries(&dir);
    let before = std::fs::metadata(&db).expect("取元数据");

    let out = run(&[
        "w2-create-dry-run",
        "--db",
        db.to_str().unwrap(),
        "--input",
        input.to_str().unwrap(),
        "--allow-existing-db",
    ]);
    assert_eq!(out.status.code(), Some(1));
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.contains("WPS_E_DB_WAL"),
        "应明确拒绝 WAL 库：{stderr}"
    );
    assert!(
        stderr.contains("DELETE") && stderr.contains("副本"),
        "应提示改用 DELETE 日志模式的副本：{stderr}"
    );
    assert!(
        stderr.contains("不要对生产原库"),
        "文案必须劝阻对生产原库执行 PRAGMA：{stderr}"
    );
    assert!(out.stdout.is_empty(), "拒绝不得输出业务 JSON");

    assert_eq!(
        dir_entries(&dir),
        before_entries,
        "拒绝分支不得新建 voucher.db-wal / voucher.db-shm 或任何其他文件"
    );
    let after = std::fs::metadata(&db).expect("取元数据");
    assert_eq!(after.len(), before.len(), "库文件大小不得变化");
    assert_eq!(
        after.modified().expect("mtime"),
        before.modified().expect("mtime"),
        "库文件 mtime 不得变化"
    );
}

#[test]
fn existing_delete_mode_database_runs_read_only_without_sidecars() {
    let dir = temp_dir("ro-delete");
    let db = dir.join("w2.db");
    seed_db(&db, "DELETE");
    assert!(!journal_mode_is_wal(&db), "前提：副本已转成回滚日志模式");

    let input = dry_run_input(
        &dir,
        &json!({
            "sheet_id": 3,
            "records": [{
                "fields": {"应收单号": "AR-9751"},
                "idempotency_key": "idem-AR-9751",
                "business_date": "2026-11-20"
            }]
        }),
    );
    // 快照放在输入文件写完之后：`write_input` 复用同一个 input.json，不会再加新名字。
    let before_entries = dir_entries(&dir);
    let before = std::fs::metadata(&db).expect("取元数据");

    let out = run(&[
        "w2-create-dry-run",
        "--db",
        db.to_str().unwrap(),
        "--input",
        input.to_str().unwrap(),
        "--allow-existing-db",
    ]);
    assert_eq!(
        out.status.code(),
        Some(0),
        "stderr：{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(stdout_json(&out)["accepted"], json!(true));

    assert_eq!(
        dir_entries(&dir),
        before_entries,
        "只读分支不得新建 -wal / -shm / -journal 或任何其他文件"
    );
    let after = std::fs::metadata(&db).expect("取元数据");
    assert_eq!(after.len(), before.len(), "库文件大小不得变化");
    assert_eq!(
        after.modified().expect("mtime"),
        before.modified().expect("mtime"),
        "库文件 mtime 不得变化"
    );
}

#[test]
fn existing_database_reference_gate_still_works_through_read_only_store() {
    let dir = temp_dir("ro-ref");
    let db = dir.join("w2.db");
    seed_db(&db, "DELETE");
    {
        let conn = voucher_core::db::connection::open(&db).expect("打开库");
        conn.execute(
            "INSERT INTO wps_record_index
                (sheet_id, record_id, record_type, business_key,
                 business_key_kind, remote_modified_at, fields_json, pulled_at)
             VALUES (1, 'R-REF-1', '01', '项目甲', 'name', NULL, '{}', datetime('now'))",
            (),
        )
        .expect("写入索引行");
        // 插完索引后必须切回 DELETE：`connection::open` 会把库重新设成 WAL。
        conn.query_row("PRAGMA journal_mode = DELETE", [], |row| {
            row.get::<_, String>(0)
        })
        .expect("切回回滚日志模式");
    }

    let hit = dry_run_input(
        &dir,
        &json!({
            "sheet_id": 3,
            "records": [{
                "fields": {"应收单号": "AR-9801"},
                "idempotency_key": "idem-AR-9801",
                "business_date": "2026-11-20",
                "required_ref_ids": [{"sheet_id": 1, "record_id": "R-REF-1"}]
            }]
        }),
    );
    let before_entries = dir_entries(&dir);
    let out = run(&[
        "w2-create-dry-run",
        "--db",
        db.to_str().unwrap(),
        "--input",
        hit.to_str().unwrap(),
        "--allow-existing-db",
    ]);
    assert_eq!(
        out.status.code(),
        Some(0),
        "stderr：{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let payload = stdout_json(&out);
    assert_eq!(payload["accepted"], json!(true));
    assert_eq!(payload["outcomes"][0]["status"], json!("would_create"));

    let miss = dry_run_input(
        &dir,
        &json!({
            "sheet_id": 3,
            "records": [{
                "fields": {"应收单号": "AR-9802"},
                "idempotency_key": "idem-AR-9802",
                "business_date": "2026-11-20",
                "required_ref_ids": [{"sheet_id": 1, "record_id": "R-REF-MISSING"}]
            }]
        }),
    );
    let out = run(&[
        "w2-create-dry-run",
        "--db",
        db.to_str().unwrap(),
        "--input",
        miss.to_str().unwrap(),
        "--allow-existing-db",
    ]);
    assert_eq!(
        out.status.code(),
        Some(0),
        "业务拒绝仍是 exit 0；stderr：{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let payload = stdout_json(&out);
    assert_eq!(payload["accepted"], json!(false));
    assert_eq!(payload["outcomes"][0]["status"], json!("rejected"));
    assert_eq!(payload["outcomes"][0]["code"], json!("WPS_E_REF_STALE"));
    assert_eq!(payload["outcomes"][0]["gate"], json!("reference"));

    assert_eq!(
        dir_entries(&dir),
        before_entries,
        "引用门回归同样不得留下边车文件"
    );
}

#[test]
fn existing_database_with_pending_journal_is_refused_without_side_effects() {
    let dir = temp_dir("ro-pending");
    let db = dir.join("w2.db");
    seed_db(&db, "DELETE");
    // 模拟「写入方没正常关闭」：-journal 非空，只读快照可能不完整。
    std::fs::write(sidecar(&db, "-journal"), b"pending").expect("伪造热日志");
    let input = dry_run_input(
        &dir,
        &json!({
            "sheet_id": 3,
            "records": [{
                "fields": {"应收单号": "AR-9901"},
                "idempotency_key": "idem-AR-9901",
                "business_date": "2026-11-20"
            }]
        }),
    );
    let before_entries = dir_entries(&dir);
    let before = std::fs::metadata(&db).expect("取元数据");

    let out = run(&[
        "w2-create-dry-run",
        "--db",
        db.to_str().unwrap(),
        "--input",
        input.to_str().unwrap(),
        "--allow-existing-db",
    ]);
    assert_eq!(out.status.code(), Some(1));
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.contains("WPS_E_DB_PENDING_JOURNAL"),
        "应明确报出未合并日志：{stderr}"
    );
    assert_eq!(
        dir_entries(&dir),
        before_entries,
        "拒绝分支不得新建任何文件"
    );
    let after = std::fs::metadata(&db).expect("取元数据");
    assert_eq!(after.len(), before.len());
    assert_eq!(
        after.modified().expect("mtime"),
        before.modified().expect("mtime")
    );
}

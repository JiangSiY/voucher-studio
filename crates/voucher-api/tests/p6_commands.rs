//! P6 对账命令层端到端：`dispatch` → core（`services::recon`）→ `ReconReport`。
//!
//! 覆盖六件事：① 单据域四色（绿 / 黄 / 红两种方向）；② 流水域按流水序号比；
//! ③ 缺 `csvPath`（含空串）在进服务层之前就报 `invalid_args`；④ CSV 不存在报 `not_found`；
//! ⑤ 容差缺省 0 与显式传 1 的效果差一分；⑥ 命令层输出与服务层**逐字段一致**（除检查时刻），
//! 证「零计算、不裁剪 `scopeNote`」。
//!
//! 断言一律用服务层原值（整数分、`color` / `reason` 字符串、`scopeNote` 原文），
//! 命令层没有可复算的东西——这正是「只解包 + 错误映射」的验证方式。

use std::sync::OnceLock;

use serde_json::{json, Value};
use voucher_api::{dispatch, CoreContext};

fn force_secrets() {
    static INIT: OnceLock<()> = OnceLock::new();
    INIT.get_or_init(|| {
        std::env::set_var(
            "CENTER_SECRETS_FILE",
            std::env::temp_dir().join(format!(
                "voucher-p6-commands-secrets-{}.json",
                std::process::id()
            )),
        );
    });
}

fn ctx() -> (tempdir::TempDir, CoreContext) {
    force_secrets();
    let dir = tempdir::TempDir::new("voucher-p6-commands");
    let ctx = CoreContext::init(Some(dir.path().to_path_buf())).unwrap();
    (dir, ctx)
}

/// 不引入 tempfile（voucher-api 无 dev-deps）：最小临时目录。
mod tempdir {
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicU64, Ordering};

    pub struct TempDir(PathBuf);
    impl TempDir {
        pub fn new(prefix: &str) -> Self {
            static SEQ: AtomicU64 = AtomicU64::new(0);
            let seq = SEQ.fetch_add(1, Ordering::Relaxed);
            let path = std::env::temp_dir().join(format!("{prefix}-{}-{seq}", std::process::id()));
            std::fs::create_dir_all(&path).unwrap();
            Self(path)
        }
        pub fn path(&self) -> &Path {
            &self.0
        }
    }
    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
}

fn call(ctx: &CoreContext, cmd: &str, args: Value) -> Result<Value, voucher_api::ApiError> {
    dispatch(ctx, cmd, args)
}

/// 写一份 CSV 到临时目录，返回绝对路径字符串。
fn write_csv(dir: &tempdir::TempDir, name: &str, body: &str) -> String {
    let path = dir.path().join(name);
    std::fs::write(&path, body.as_bytes()).expect("写 CSV");
    path.to_string_lossy().into_owned()
}

/// 建一张单据（带 P6 台账编号 `ledgerNo`），返回单据 id。
fn create_doc(
    ctx: &CoreContext,
    ledger_no: &str,
    doc_date: &str,
    amount_cents: i64,
    material_name: &str,
) -> String {
    let v = call(
        ctx,
        "document_create",
        json!({
            "direction": "receivable",
            "bizType": "材料",
            "docDate": doc_date,
            "partyCode": "01-001",
            "projectCode": "GY-2026-001",
            "amountCents": amount_cents,
            "note": "对账用例",
            "materialName": material_name,
            "quantity": 1.0,
            "unit": "块",
            "ledgerNo": ledger_no,
        }),
    )
    .unwrap();
    v["document"]["id"].as_str().unwrap().to_string()
}

/// 建一笔收付款（带 P6 流水序号 `ledgerSeq`），返回流水 id。
fn create_payment(
    ctx: &CoreContext,
    ledger_seq: &str,
    pay_date: &str,
    amount_cents: i64,
) -> String {
    let v = call(
        ctx,
        "payment_create",
        json!({
            "direction": "in",
            "payDate": pay_date,
            "account": "农行",
            "amountCents": amount_cents,
            "partyCode": "01-001",
            "projectCode": "GY-2026-001",
            "note": "对账用例",
            "ledgerSeq": ledger_seq,
        }),
    )
    .unwrap();
    v["payment"]["id"].as_str().unwrap().to_string()
}

fn items(value: &Value) -> &Vec<Value> {
    value["items"].as_array().expect("items 应为数组")
}

/// 在 items 里按 `ledgerRef` 找一行。
fn item_by_ledger_ref<'a>(value: &'a Value, ledger_ref: &str) -> &'a Value {
    items(value)
        .iter()
        .find(|item| item["ledgerRef"].as_str() == Some(ledger_ref))
        .unwrap_or_else(|| panic!("没有 ledgerRef = {ledger_ref} 的行：{value}"))
}

/// ① 单据域：绿（对上）/ 黄（金额差）/ 红（台账独有 + 软件独有）。
#[test]
fn recon_compare_document_scope_reports_all_four_colors() {
    let (dir, ctx) = ctx();
    create_doc(&ctx, "M-001", "2026-11-01", 100_000, "光伏组件");
    create_doc(&ctx, "M-002", "2026-11-02", 60_000, "逆变器");
    // 软件有、台账没有 → software_only 红
    create_doc(&ctx, "M-003", "2026-11-03", 30_000, "支架");

    let path = write_csv(
        &dir,
        "documents.csv",
        "单据号,日期,单据金额\n\
         M-001,2026-11-01,1000.00\n\
         M-002,2026-11-02,601.00\n\
         M-888,2026-11-03,1.00\n",
    );

    let report = call(
        &ctx,
        "recon_compare",
        json!({"scope": "document", "csvPath": path}),
    )
    .unwrap();

    assert_eq!(report["scope"], "document");
    assert_eq!(report["csvPath"], path);
    assert_eq!(report["rows"], 3, "CSV 数据行数：{report}");
    assert_eq!(report["toleranceCents"], 0, "容差缺省 0");
    assert_eq!(report["green"], 1, "{report}");
    assert_eq!(report["yellow"], 1, "{report}");
    assert_eq!(report["red"], 2, "台账独有 1 + 软件独有 1：{report}");
    assert_eq!(report["gray"], 0, "{report}");
    assert_eq!(report["matched"], 2, "绿 + 黄");

    let green = item_by_ledger_ref(&report, "M-001");
    assert_eq!(green["color"], "green");
    assert_eq!(green["reason"], "matched");
    assert_eq!(green["docAmountCents"], 100_000, "金额是服务层整数分原值");

    let yellow = item_by_ledger_ref(&report, "M-002");
    assert_eq!(yellow["color"], "yellow");
    assert_eq!(yellow["reason"], "amount_gap");

    let ledger_only = item_by_ledger_ref(&report, "M-888");
    assert_eq!(ledger_only["color"], "red");
    assert_eq!(ledger_only["reason"], "ledger_only");

    let software_only = items(&report)
        .iter()
        .find(|item| item["reason"] == "software_only")
        .expect("应有软件独有行");
    assert_eq!(software_only["color"], "red");
    assert_eq!(software_only["docNo"], "M-003");

    // scopeNote 原样透传：服务层写了「只覆盖 CSV 这一段」，命令层不得裁掉
    let note = report["scopeNote"]
        .as_str()
        .expect("scopeNote 必须是字符串");
    assert!(!note.is_empty(), "scopeNote 不得为空");
    assert!(note.contains("单据"), "scopeNote 应说明单据域：{note}");
}

/// ② 流水域：按「流水序号」比 `payments.ledger_seq`。
#[test]
fn recon_compare_payment_scope_compares_ledger_seq() {
    let (dir, ctx) = ctx();
    create_payment(&ctx, "S-001", "2026-11-05", 50_000);

    let path = write_csv(
        &dir,
        "payments.csv",
        "流水序号,日期,金额,对方\n\
         S-001,2026-11-05,500.00,安国市津桓商贸有限公司\n",
    );

    let report = call(
        &ctx,
        "recon_compare",
        json!({"scope": "payment", "csvPath": path}),
    )
    .unwrap();

    assert_eq!(report["scope"], "payment");
    assert_eq!(report["rows"], 1);
    assert_eq!(report["green"], 1, "{report}");
    assert_eq!(report["red"], 0, "{report}");
    let row = item_by_ledger_ref(&report, "S-001");
    assert_eq!(row["color"], "green");
    assert_eq!(row["docNo"], "S-001");
    assert_eq!(row["docAmountCents"], 50_000);
    let note = report["scopeNote"]
        .as_str()
        .expect("scopeNote 必须是字符串");
    assert!(note.contains("流水"), "scopeNote 应说明流水域：{note}");
}

/// ③ 缺 `csvPath`（含空串/纯空白）与缺 `scope`：进服务层之前就报 `invalid_args`。
#[test]
fn recon_compare_requires_csv_path_and_scope() {
    let (_dir, ctx) = ctx();

    let missing = call(&ctx, "recon_compare", json!({"scope": "document"})).unwrap_err();
    assert_eq!(missing.code, "invalid_args");
    assert!(
        missing.message.contains("csvPath"),
        "应点名 csvPath：{}",
        missing.message
    );

    let blank = call(
        &ctx,
        "recon_compare",
        json!({"scope": "document", "csvPath": "   "}),
    )
    .unwrap_err();
    assert_eq!(blank.code, "invalid_args", "空串不得当成路径");
    assert!(blank.message.contains("csvPath"), "{}", blank.message);

    let no_scope = call(&ctx, "recon_compare", json!({"csvPath": "/tmp/x.csv"})).unwrap_err();
    assert_eq!(no_scope.code, "invalid_args");
    assert!(
        no_scope.message.contains("scope"),
        "应点名 scope：{}",
        no_scope.message
    );
}

/// ④ CSV 不存在 → `not_found`（服务层原文，命令层不改写）。
#[test]
fn recon_compare_missing_csv_is_not_found() {
    let (dir, ctx) = ctx();
    let missing_path = dir.path().join("does-not-exist.csv");
    let err = call(
        &ctx,
        "recon_compare",
        json!({"scope": "document", "csvPath": missing_path.to_string_lossy()}),
    )
    .unwrap_err();

    assert_eq!(err.code, "not_found");
    assert!(
        err.message.contains("CSV 不存在"),
        "应透传服务层文案：{}",
        err.message
    );
}

/// ⑤ 容差：缺省 0 时 1 分差算黄；显式传 1 时同一份 CSV 算绿；负数容差报 `invalid_args`。
#[test]
fn recon_compare_tolerance_defaults_to_zero_and_one_cent_flips_to_green() {
    let (dir, ctx) = ctx();
    create_doc(&ctx, "M-011", "2026-11-10", 100_000, "光伏组件");
    let path = write_csv(&dir, "one_cent.csv", "单据号,单据金额\nM-011,1000.01\n");

    let strict = call(
        &ctx,
        "recon_compare",
        json!({"scope": "document", "csvPath": path}),
    )
    .unwrap();
    assert_eq!(strict["toleranceCents"], 0);
    assert_eq!(strict["yellow"], 1, "缺省 0 = 一分不差：{strict}");
    assert_eq!(strict["green"], 0, "{strict}");
    assert_eq!(strict["items"][0]["reason"], "amount_gap");

    let lenient = call(
        &ctx,
        "recon_compare",
        json!({"scope": "document", "csvPath": path, "toleranceCents": 1}),
    )
    .unwrap();
    assert_eq!(lenient["toleranceCents"], 1);
    assert_eq!(lenient["green"], 1, "容差 1 分 → 绿：{lenient}");
    assert_eq!(lenient["yellow"], 0, "{lenient}");
    assert_eq!(lenient["items"][0]["reason"], "matched");

    let negative = call(
        &ctx,
        "recon_compare",
        json!({"scope": "document", "csvPath": path, "toleranceCents": -1}),
    )
    .unwrap_err();
    assert_eq!(
        negative.code, "invalid_args",
        "服务层 Invalid → invalid_args"
    );
}

/// ⑥ 命令层不重算：除检查时刻外，输出与服务层 `compare_csv` 逐字段一致。
#[test]
fn recon_compare_output_matches_service_layer_verbatim() {
    let (dir, ctx) = ctx();
    create_doc(&ctx, "M-021", "2026-11-12", 88_800, "电缆");
    let path = write_csv(
        &dir,
        "same.csv",
        "单据号,单据金额\nM-021,888.00\nM-777,9.99\n",
    );

    let report = call(
        &ctx,
        "recon_compare",
        json!({"scope": "document", "csvPath": path, "toleranceCents": 5}),
    )
    .unwrap();
    let direct = voucher_core::services::recon::compare_csv(
        &ctx,
        voucher_core::services::recon::Scope::Document,
        std::path::Path::new(&path),
        5,
    )
    .unwrap();
    let direct = serde_json::to_value(direct).unwrap();

    for key in [
        "scope",
        "csvPath",
        "rows",
        "matched",
        "green",
        "yellow",
        "red",
        "gray",
        "toleranceCents",
        "scopeNote",
        "items",
    ] {
        assert_eq!(
            report[key], direct[key],
            "字段 {key} 必须与服务层原值一致（命令层不许重算或裁剪）"
        );
    }
    assert_eq!(report["green"], 1, "{report}");
    assert_eq!(report["red"], 1, "{report}");
    assert!(
        report["checkedAt"].as_str().unwrap().ends_with('Z'),
        "检查时刻由服务层给（UTC）：{report}"
    );
}

// ---------------------------------------------------------------------------
// recon_claim：台账编号自动认领（含 dryRun 预演）
// ---------------------------------------------------------------------------

/// 造一张凭证，返回 id（`documents.voucher_id` 要指过来）。
fn insert_voucher(ctx: &CoreContext, voucher_no: &str) -> i64 {
    ctx.db
        .with_conn(|conn| {
            conn.execute(
                "INSERT INTO vouchers
                    (voucher_no, voucher_date, description, counterparty, amount_cents,
                     status, tags, note, created_at, updated_at)
                 VALUES (?1, '2026-11-01', '', '', 100000, 'draft', '[]', '', ?2, ?2)",
                (voucher_no, "2026-11-01T00:00:00.000Z"),
            )?;
            Ok(conn.last_insert_rowid())
        })
        .unwrap()
}

/// 造一条 WPS 链接 + 索引行（`business_key` 就是台账回读出来的编号）。
fn insert_wps_index(ctx: &CoreContext, voucher_id: i64, sheet_id: i64, record_id: &str, key: &str) {
    ctx.db
        .with_conn(|conn| {
            conn.execute(
                "INSERT INTO wps_links
                    (voucher_id, sheet_id, record_id, doc_type, idempotency_key, created_at, updated_at)
                 VALUES (?1, ?2, ?3, 'receivable', ?4, '2026-11-01T00:00:00.000Z', '2026-11-01T00:00:00.000Z')",
                (voucher_id, sheet_id, record_id, format!("idem-{record_id}")),
            )?;
            conn.execute(
                "INSERT INTO wps_record_index
                    (sheet_id, record_id, record_type, business_key, business_key_kind,
                     fields_json, pulled_at)
                 VALUES (?1, ?2, 'receivable', ?3, 'doc_no', '{}', '2026-11-01T00:00:00.000Z')",
                (sheet_id, record_id, key),
            )?;
            Ok(())
        })
        .unwrap()
}

/// 建一张挂着凭证的单据，可带已有台账编号（冲突用例用）。
fn create_linked_doc(
    ctx: &CoreContext,
    voucher_id: i64,
    ledger_no: Option<&str>,
    amount_cents: i64,
) -> String {
    let v = call(
        ctx,
        "document_create",
        json!({
            "direction": "receivable",
            "bizType": "材料",
            "docDate": "2026-11-01",
            "partyCode": "01-001",
            "projectCode": "GY-2026-001",
            "amountCents": amount_cents,
            "note": "认领用例",
            "voucherId": voucher_id,
            "ledgerNo": ledger_no,
        }),
    )
    .unwrap();
    v["document"]["id"].as_str().unwrap().to_string()
}

/// 建一笔挂着凭证的收付款。
fn create_linked_payment(ctx: &CoreContext, voucher_id: i64, amount_cents: i64) -> String {
    let v = call(
        ctx,
        "payment_create",
        json!({
            "direction": "in",
            "payDate": "2026-11-05",
            "account": "农行",
            "amountCents": amount_cents,
            "partyCode": "01-001",
            "projectCode": "GY-2026-001",
            "note": "认领用例",
            "voucherId": voucher_id,
        }),
    )
    .unwrap();
    v["payment"]["id"].as_str().unwrap().to_string()
}

/// 整表「编号 + updated_at」快照（认领只允许动这两列，用 `quote()` 把 NULL 变字面量）。
fn key_snapshot(ctx: &CoreContext, table: &str, column: &str) -> Vec<(String, String, String)> {
    ctx.db
        .with_conn(|conn| {
            let sql = format!(
                "SELECT id, COALESCE(quote({column}), 'NULL'), updated_at FROM {table} ORDER BY id"
            );
            let mut stmt = conn.prepare(&sql)?;
            let rows = stmt.query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                ))
            })?;
            let mut out = Vec::new();
            for row in rows {
                out.push(row?);
            }
            Ok(out)
        })
        .unwrap()
}

/// 取某行台账编号原值（`NULL` → `None`）。
fn ledger_of(ctx: &CoreContext, table: &str, column: &str, id: &str) -> Option<String> {
    ctx.db
        .with_conn(|conn| {
            let sql = format!("SELECT quote({column}) FROM {table} WHERE id = ?1");
            let quoted: String = conn.query_row(&sql, (id,), |r| r.get(0))?;
            Ok(if quoted == "NULL" {
                None
            } else {
                Some(quoted.trim_matches('\'').to_string())
            })
        })
        .unwrap()
}

/// ⑦ 真实认领：单据 → voucher_id → wps_links → wps_record_index（sheet 3）→ 回填 ledger_no。
#[test]
fn recon_claim_backfills_ledger_no_from_wps_index() {
    let (_dir, ctx) = ctx();
    let vid = insert_voucher(&ctx, "PZ-2026-101");
    insert_wps_index(&ctx, vid, 3, "rec-101", "TZ-2026-101");
    let doc_id = create_linked_doc(&ctx, vid, None, 100_000);
    assert_eq!(ledger_of(&ctx, "documents", "ledger_no", &doc_id), None);

    let out = call(&ctx, "recon_claim", json!({"scope": "document"})).unwrap();

    assert_eq!(out["claimed"], 1, "{out}");
    assert_eq!(out["skippedExisting"], 0, "{out}");
    assert_eq!(out["noIndex"], 0, "{out}");
    assert_eq!(out["conflicts"].as_array().unwrap().len(), 0, "{out}");
    assert_eq!(
        ledger_of(&ctx, "documents", "ledger_no", &doc_id).as_deref(),
        Some("TZ-2026-101"),
        "认领后库里必须真的填上"
    );
}

/// ⑧ `dryRun:true`：计数与真实执行同源，但库里一行没变（前后快照逐行相等）。
#[test]
fn recon_claim_dry_run_reports_counts_without_touching_any_row() {
    let (_dir, ctx) = ctx();
    // 两张可认领 + 一张已有相同号（幂等跳过）
    let vid_a = insert_voucher(&ctx, "PZ-2026-201");
    insert_wps_index(&ctx, vid_a, 3, "rec-201", "TZ-2026-201");
    let doc_a = create_linked_doc(&ctx, vid_a, None, 100_000);

    let vid_b = insert_voucher(&ctx, "PZ-2026-202");
    insert_wps_index(&ctx, vid_b, 3, "rec-202", "TZ-2026-202");
    let doc_b = create_linked_doc(&ctx, vid_b, None, 60_000);

    let vid_c = insert_voucher(&ctx, "PZ-2026-203");
    insert_wps_index(&ctx, vid_c, 3, "rec-203", "TZ-2026-203");
    let doc_c = create_linked_doc(&ctx, vid_c, Some("TZ-2026-203"), 30_000);

    let docs_before = key_snapshot(&ctx, "documents", "ledger_no");
    let payments_before = key_snapshot(&ctx, "payments", "ledger_seq");

    let preview = call(
        &ctx,
        "recon_claim",
        json!({"scope": "document", "dryRun": true}),
    )
    .unwrap();

    assert_eq!(preview["claimed"], 2, "预演应报出两张待认领：{preview}");
    assert_eq!(preview["skippedExisting"], 1, "{preview}");
    assert_eq!(preview["noIndex"], 0, "{preview}");
    assert_eq!(
        preview["conflicts"].as_array().unwrap().len(),
        0,
        "{preview}"
    );

    // 反证：dryRun 之后整表编号与 updated_at 逐行相等（更新过就会有新 updated_at）
    assert_eq!(
        key_snapshot(&ctx, "documents", "ledger_no"),
        docs_before,
        "dryRun 不得写 documents"
    );
    assert_eq!(
        key_snapshot(&ctx, "payments", "ledger_seq"),
        payments_before,
        "dryRun 不得写 payments"
    );
    assert_eq!(ledger_of(&ctx, "documents", "ledger_no", &doc_a), None);
    assert_eq!(ledger_of(&ctx, "documents", "ledger_no", &doc_b), None);
    assert_eq!(
        ledger_of(&ctx, "documents", "ledger_no", &doc_c).as_deref(),
        Some("TZ-2026-203"),
        "原本已有的号保持不变"
    );

    // 预演数 = 实际执行数：同一份数据真跑一遍
    let real = call(&ctx, "recon_claim", json!({"scope": "document"})).unwrap();
    assert_eq!(real["claimed"], preview["claimed"], "{real} vs {preview}");
    assert_eq!(
        real["skippedExisting"], preview["skippedExisting"],
        "{real} vs {preview}"
    );
    assert_eq!(
        ledger_of(&ctx, "documents", "ledger_no", &doc_a).as_deref(),
        Some("TZ-2026-201")
    );
    assert_eq!(
        ledger_of(&ctx, "documents", "ledger_no", &doc_b).as_deref(),
        Some("TZ-2026-202")
    );
    // 反向对照：真跑必须让快照变样，否则「快照没变」证明不了任何事
    assert_ne!(
        key_snapshot(&ctx, "documents", "ledger_no"),
        docs_before,
        "真实认领必须改变快照（证这份快照能察觉写入）"
    );
}

/// ⑨ 冲突：已有不同的号 → `conflicts` 一条，`id`/`current`/`target`/`reason` 原样透传且不覆盖。
#[test]
fn recon_claim_reports_conflicts_with_current_and_target() {
    let (_dir, ctx) = ctx();
    let vid = insert_voucher(&ctx, "PZ-2026-301");
    insert_wps_index(&ctx, vid, 3, "rec-301", "TZ-2026-301");
    let doc_id = create_linked_doc(&ctx, vid, Some("OLD-0001"), 100_000);

    let out = call(&ctx, "recon_claim", json!({"scope": "document"})).unwrap();

    assert_eq!(out["claimed"], 0, "{out}");
    let conflicts = out["conflicts"].as_array().expect("conflicts 应为数组");
    assert_eq!(conflicts.len(), 1, "{out}");
    let conflict = &conflicts[0];
    assert_eq!(conflict["id"], doc_id.as_str(), "{conflict}");
    assert_eq!(conflict["current"], "OLD-0001", "{conflict}");
    assert_eq!(conflict["target"], "TZ-2026-301", "{conflict}");
    let reason = conflict["reason"].as_str().expect("reason 必须是字符串");
    assert!(
        reason.contains("OLD-0001") && reason.contains("TZ-2026-301"),
        "原因要写出两边的号：{reason}"
    );
    assert!(
        conflict.get("holder").is_some(),
        "holder 字段不得被裁掉（无占用时为 null）：{conflict}"
    );
    assert_eq!(
        ledger_of(&ctx, "documents", "ledger_no", &doc_id).as_deref(),
        Some("OLD-0001"),
        "冲突不覆盖"
    );
}

/// ⑩ 流水域：sheet 4 的键回填 `payments.ledger_seq`（与单据域互不串）。
#[test]
fn recon_claim_payment_scope_backfills_ledger_seq() {
    let (_dir, ctx) = ctx();
    let vid = insert_voucher(&ctx, "PZ-2026-401");
    insert_wps_index(&ctx, vid, 4, "rec-401", "S-2026-401");
    let pay_id = create_linked_payment(&ctx, vid, 60_000);

    let out = call(&ctx, "recon_claim", json!({"scope": "payment"})).unwrap();

    assert_eq!(out["claimed"], 1, "{out}");
    assert_eq!(
        ledger_of(&ctx, "payments", "ledger_seq", &pay_id).as_deref(),
        Some("S-2026-401")
    );
    // 单据域的列没被动过
    assert_eq!(key_snapshot(&ctx, "documents", "ledger_no").len(), 0);
}

/// O1（t104）：命令层 `document_update` 里 `"ledgerNo": ""` 才表示清空。
///
/// 修前：服务层把空串归一成 `None`，而 `None` = 「沿用旧值」——界面传空串清不掉
/// 误认领的号。这里锁命令层两条路：不传 / 传 `null` 保持原值；传空串清成 NULL，
/// 且清空后号码能被另一张单据认领。
#[test]
fn document_update_clears_or_keeps_ledger_no_explicitly() {
    let (_dir, ctx) = ctx();
    let doc_id = create_doc(&ctx, "WHOLE-CMD-1", "2026-11-01", 100_000, "命令层清号用例");
    let base = json!({
        "id": doc_id,
        "direction": "receivable",
        "bizType": "材料",
        "docDate": "2026-11-01",
        "partyCode": "01-001",
        "projectCode": "GY-2026-001",
        "amountCents": 100_000,
        "materialName": "命令层清号用例",
        "quantity": 1.0,
        "unit": "块",
    });

    // ① 不传 → 不改。
    let kept = call(&ctx, "document_update", base.clone()).unwrap();
    assert_eq!(kept["document"]["ledgerNo"], json!("WHOLE-CMD-1"));

    // ② 传 null → 不改（null 等价于「没传」，不是清空）。
    let mut with_null = base.clone();
    with_null["ledgerNo"] = Value::Null;
    let kept_null = call(&ctx, "document_update", with_null).unwrap();
    assert_eq!(kept_null["document"]["ledgerNo"], json!("WHOLE-CMD-1"));

    // ③ 传空串 → 清成 NULL。
    let mut with_empty = base;
    with_empty["ledgerNo"] = json!("");
    let cleared = call(&ctx, "document_update", with_empty).unwrap();
    assert!(
        cleared["document"]["ledgerNo"].is_null(),
        "空串应清空：{}",
        cleared["document"]["ledgerNo"]
    );
    assert_eq!(ledger_of(&ctx, "documents", "ledger_no", &doc_id), None);

    // ④ 清空后号码可被另一张再认领（部分唯一索引放过多 NULL）。
    let other = create_doc(&ctx, "WHOLE-CMD-1", "2026-11-02", 200_000, "接号用例");
    assert_eq!(
        ledger_of(&ctx, "documents", "ledger_no", &other).as_deref(),
        Some("WHOLE-CMD-1")
    );
}

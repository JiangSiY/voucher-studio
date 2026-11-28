//! P6 自动认领：从 `wps_record_index.business_key` 把台账编号回填到单据/流水。
//!
//! 链路：`documents.voucher_id` / `payments.voucher_id` → `wps_links.voucher_id`
//! → (`sheet_id`, `record_id`) → `wps_record_index.business_key`。
//!
//! 锁住的语义（用户 2026-11-28 承诺「回填不必全手点」）：
//! 1. 没有号 → 回填；已有相同的号 → 幂等跳过（跑两遍结果不变）；
//! 2. 已有不同的号 / 目标号被别行占用 → 记冲突、**不覆盖**，原因可读；
//! 3. 取不到索引 → 计 `no_index`，一行不写；
//! 4. 只写「台账编号 + `updated_at`」两列，其余列逐列指纹不变。

mod common;

use common::*;
use voucher_core::services::recon::{self, Scope};
use voucher_core::CoreContext;

fn doc_input(voucher_id: Option<i64>) -> voucher_core::services::documents::DocumentInput {
    voucher_core::services::documents::DocumentInput {
        direction: "receivable".to_string(),
        biz_type: "工商业安装款".to_string(),
        doc_date: "2026-11-01".to_string(),
        party_code: "01-001".to_string(),
        amount_cents: 100_000,
        voucher_id,
        ..Default::default()
    }
}

fn payment_input(voucher_id: Option<i64>) -> voucher_core::services::payments::PaymentInput {
    voucher_core::services::payments::PaymentInput {
        direction: "in".to_string(),
        pay_date: "2026-11-05".to_string(),
        amount_cents: 60_000,
        party_code: "01-001".to_string(),
        voucher_id,
        ..Default::default()
    }
}

fn insert_voucher(ctx: &CoreContext, voucher_no: &str) -> i64 {
    ctx.db
        .with_conn(|c| {
            c.execute(
                "INSERT INTO vouchers
                    (voucher_no, voucher_date, description, counterparty, amount_cents,
                     status, tags, note, created_at, updated_at)
                 VALUES (?1, '2026-11-01', '', '', 100000, 'draft', '[]', '', ?2, ?2)",
                rusqlite::params![voucher_no, "2026-11-01T00:00:00.000Z"],
            )?;
            Ok(c.last_insert_rowid())
        })
        .expect("建凭证")
}

/// 建一条 WPS 链接 + 索引行（`business_key` 就是台账编号）。
fn insert_wps_index(ctx: &CoreContext, voucher_id: i64, sheet_id: i64, record_id: &str, key: &str) {
    ctx.db
        .with_conn(|c| {
            c.execute(
                "INSERT INTO wps_links
                    (voucher_id, sheet_id, record_id, doc_type, idempotency_key, created_at, updated_at)
                 VALUES (?1, ?2, ?3, 'receivable', ?4, '2026-11-01T00:00:00.000Z', '2026-11-01T00:00:00.000Z')",
                rusqlite::params![voucher_id, sheet_id, record_id, format!("idem-{record_id}")],
            )?;
            c.execute(
                "INSERT INTO wps_record_index
                    (sheet_id, record_id, record_type, business_key, business_key_kind,
                     fields_json, pulled_at)
                 VALUES (?1, ?2, 'receivable', ?3, 'doc_no', '{}', '2026-11-01T00:00:00.000Z')",
                rusqlite::params![sheet_id, record_id, key],
            )?;
            Ok(())
        })
        .expect("建 WPS 索引");
}

fn create_doc(ctx: &CoreContext, voucher_id: Option<i64>, ledger_no: Option<&str>) -> String {
    let mut input = doc_input(voucher_id);
    input.ledger_no = ledger_no.map(str::to_string);
    ctx.db
        .with_conn(|c| voucher_core::services::documents::create(c, &input))
        .expect("建单")
        .id
}

fn ledger_of(ctx: &CoreContext, table: &str, column: &str, id: &str) -> Option<String> {
    ctx.db
        .with_conn(|c| -> voucher_core::Result<Option<String>> {
            let quoted: String = c.query_row(
                &format!("SELECT quote({column}) FROM {table} WHERE id = ?1"),
                rusqlite::params![id],
                |r| r.get(0),
            )?;
            Ok(if quoted == "NULL" {
                None
            } else {
                Some(quoted.trim_matches('\'').to_string())
            })
        })
        .expect("读台账编号")
}

fn updated_at(ctx: &CoreContext, table: &str, id: &str) -> String {
    ctx.db
        .with_conn(|c| {
            Ok(c.query_row(
                &format!("SELECT updated_at FROM {table} WHERE id = ?1"),
                rusqlite::params![id],
                |r| r.get::<_, String>(0),
            )?)
        })
        .expect("updated_at")
}

/// 除台账编号与 `updated_at` 外，全部列的指纹（NULL 用 `quote()` 变成字面量）。
fn digest(ctx: &CoreContext, table: &str, key_column: &str, id: &str) -> String {
    ctx.db
        .with_conn(|c| {
            let mut cols: Vec<String> = Vec::new();
            {
                let mut stmt = c.prepare(&format!("PRAGMA table_info({table})"))?;
                let rows = stmt.query_map([], |r| r.get::<_, String>(1))?;
                for name in rows {
                    let name = name?;
                    if name != key_column && name != "updated_at" {
                        cols.push(format!("quote({name})"));
                    }
                }
            }
            let sql = format!(
                "SELECT {} FROM {table} WHERE id = ?1",
                cols.join(" || '|' || ")
            );
            Ok(c.query_row(&sql, rusqlite::params![id], |r| r.get::<_, String>(0))?)
        })
        .expect("指纹")
}

#[test]
fn claims_missing_keys_and_only_touches_key_column() {
    let (dir, ctx) = test_ctx();
    let vid = insert_voucher(&ctx, "PZ-2026-001");
    insert_wps_index(&ctx, vid, recon::SHEET_DOCUMENTS, "rec-1", "TZ-2026-001");
    let id = create_doc(&ctx, Some(vid), None);
    let before = digest(&ctx, "documents", "ledger_no", &id);

    let outcome = ctx
        .db
        .with_conn(|c| recon::claim_ledger_keys_from_wps_index(c, Scope::Document))
        .expect("自动认领");
    assert_eq!(outcome.claimed, 1);
    assert_eq!(outcome.skipped_existing, 0);
    assert!(outcome.conflicts.is_empty());
    assert_eq!(outcome.no_index, 0);
    assert_eq!(
        ledger_of(&ctx, "documents", "ledger_no", &id).as_deref(),
        Some("TZ-2026-001")
    );
    assert_eq!(
        digest(&ctx, "documents", "ledger_no", &id),
        before,
        "除 ledger_no/updated_at 外其余列不得变动"
    );
    drop(dir);
}

#[test]
fn claim_is_idempotent() {
    let (dir, ctx) = test_ctx();
    let vid = insert_voucher(&ctx, "PZ-2026-002");
    insert_wps_index(&ctx, vid, recon::SHEET_DOCUMENTS, "rec-2", "TZ-2026-002");
    let id = create_doc(&ctx, Some(vid), None);

    let first = ctx
        .db
        .with_conn(|c| recon::claim_ledger_keys_from_wps_index(c, Scope::Document))
        .expect("首跑");
    assert_eq!((first.claimed, first.skipped_existing), (1, 0));

    let stamp = updated_at(&ctx, "documents", &id);
    let second = ctx
        .db
        .with_conn(|c| recon::claim_ledger_keys_from_wps_index(c, Scope::Document))
        .expect("二跑");
    assert_eq!((second.claimed, second.skipped_existing), (0, 1));
    assert!(second.conflicts.is_empty());
    assert_eq!(
        updated_at(&ctx, "documents", &id),
        stamp,
        "幂等不应再触碰 updated_at"
    );
    drop(dir);
}

#[test]
fn existing_different_key_is_conflict_and_not_overwritten() {
    let (dir, ctx) = test_ctx();
    let vid = insert_voucher(&ctx, "PZ-2026-003");
    insert_wps_index(&ctx, vid, recon::SHEET_DOCUMENTS, "rec-3", "TZ-NEW");
    let id = create_doc(&ctx, Some(vid), Some("TZ-OLD"));

    let outcome = ctx
        .db
        .with_conn(|c| recon::claim_ledger_keys_from_wps_index(c, Scope::Document))
        .expect("自动认领");
    assert_eq!(outcome.claimed, 0);
    assert_eq!(outcome.conflicts.len(), 1);
    let conflict = &outcome.conflicts[0];
    assert_eq!(conflict.id, id);
    assert_eq!(conflict.current.as_deref(), Some("TZ-OLD"));
    assert_eq!(conflict.target, "TZ-NEW");
    assert!(conflict.reason.contains("TZ-OLD") && conflict.reason.contains("TZ-NEW"));
    assert_eq!(
        ledger_of(&ctx, "documents", "ledger_no", &id).as_deref(),
        Some("TZ-OLD"),
        "冲突不得覆盖既有号"
    );
    drop(dir);
}

#[test]
fn key_already_taken_by_another_row_is_conflict() {
    let (dir, ctx) = test_ctx();
    let holder_voucher = insert_voucher(&ctx, "PZ-2026-004");
    let holder = create_doc(&ctx, Some(holder_voucher), Some("TZ-SHARED"));

    let vid = insert_voucher(&ctx, "PZ-2026-005");
    insert_wps_index(&ctx, vid, recon::SHEET_DOCUMENTS, "rec-5", "TZ-SHARED");
    let id = create_doc(&ctx, Some(vid), None);

    let outcome = ctx
        .db
        .with_conn(|c| recon::claim_ledger_keys_from_wps_index(c, Scope::Document))
        .expect("自动认领");
    assert_eq!(outcome.claimed, 0);
    assert_eq!(outcome.conflicts.len(), 1);
    let conflict = &outcome.conflicts[0];
    assert_eq!(conflict.id, id);
    assert_eq!(conflict.holder.as_deref(), Some(holder.as_str()));
    assert!(conflict.reason.contains("TZ-SHARED") && conflict.reason.contains(&holder));
    assert_eq!(ledger_of(&ctx, "documents", "ledger_no", &id), None);
    assert_eq!(
        ledger_of(&ctx, "documents", "ledger_no", &holder).as_deref(),
        Some("TZ-SHARED")
    );
    drop(dir);
}

#[test]
fn rows_without_wps_index_are_counted_and_untouched() {
    let (dir, ctx) = test_ctx();
    let vid = insert_voucher(&ctx, "PZ-2026-006");
    let id = create_doc(&ctx, Some(vid), None);
    let stamp = updated_at(&ctx, "documents", &id);

    let outcome = ctx
        .db
        .with_conn(|c| recon::claim_ledger_keys_from_wps_index(c, Scope::Document))
        .expect("自动认领");
    assert_eq!(outcome.no_index, 1);
    assert_eq!(outcome.claimed, 0);
    assert_eq!(ledger_of(&ctx, "documents", "ledger_no", &id), None);
    assert_eq!(
        updated_at(&ctx, "documents", &id),
        stamp,
        "无索引行不得被写入"
    );
    drop(dir);
}

#[test]
fn payment_scope_claims_ledger_seq_from_sheet_4() {
    let (dir, ctx) = test_ctx();
    let vid = insert_voucher(&ctx, "PZ-2026-007");
    insert_wps_index(&ctx, vid, recon::SHEET_PAYMENTS, "rec-7", "LS-20261128-01");
    let payment = ctx
        .db
        .with_conn(|c| voucher_core::services::payments::create(c, &payment_input(Some(vid))))
        .expect("录款");
    let before = digest(&ctx, "payments", "ledger_seq", &payment.id);

    // 单据域跑一遍不应动付款（sheet 3 与 4 分开）。
    let docs = ctx
        .db
        .with_conn(|c| recon::claim_ledger_keys_from_wps_index(c, Scope::Document))
        .expect("单据域");
    assert_eq!((docs.claimed, docs.no_index), (0, 0));

    let outcome = ctx
        .db
        .with_conn(|c| recon::claim_ledger_keys_from_wps_index(c, Scope::Payment))
        .expect("流水域");
    assert_eq!(outcome.claimed, 1);
    assert_eq!(
        ledger_of(&ctx, "payments", "ledger_seq", &payment.id).as_deref(),
        Some("LS-20261128-01")
    );
    assert_eq!(digest(&ctx, "payments", "ledger_seq", &payment.id), before);
    drop(dir);
}

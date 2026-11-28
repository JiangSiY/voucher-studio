//! P6 地基：两张表各存一列台账编号（对账「钥匙」）。
//!
//! 用户 2026-11-28 拍板甲案：软件侧 `documents.ledger_no` 存台账「3 单据」的单据号，
//! `payments.ledger_seq` 存「4 资金流水」的流水序号；粘贴进台账后人工回填一次，
//! 此后「软件行 ↔ 台账行」精确对账，不再靠金额 + 日期猜。
//!
//! 本文件锁住五条硬性质：
//! 1. 写读往返；不传落 NULL（不是空串）；
//! 2. 老库（没有这两列）重跑 init 能把列补回来，不丢行、可重复执行、`SCHEMA_VERSION` 不变；
//! 3. 窄入口只改台账编号，其余列逐列不变（`PRAGMA table_info` + `quote()` 指纹）；
//! 4. 两行抢同一编号 → 人话报错且零写入（不抛 sqlite 原文）；
//! 5. 清空后号码可被另一行认领（部分唯一索引放过多 NULL）。

mod common;

use common::*;
use voucher_core::db::schema;
use voucher_core::services::documents::{self, DocumentInput};
use voucher_core::services::payments::{self, PaymentInput};
use voucher_core::{CoreContext, CoreError};

fn doc_input(amount_cents: i64) -> DocumentInput {
    DocumentInput {
        direction: "receivable".to_string(),
        biz_type: "工商业安装款".to_string(),
        doc_date: "2026-11-01".to_string(),
        party_code: "01-001".to_string(),
        project_code: "GY-2026-001".to_string(),
        amount_cents,
        ..Default::default()
    }
}

fn payment_input(amount_cents: i64) -> PaymentInput {
    PaymentInput {
        direction: "in".to_string(),
        pay_date: "2026-11-05".to_string(),
        amount_cents,
        party_code: "01-001".to_string(),
        ..Default::default()
    }
}

fn count(ctx: &CoreContext, table: &str) -> i64 {
    ctx.db
        .with_conn(|c| Ok(c.query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |r| r.get(0))?))
        .expect("count")
}

/// 除「台账编号 + `updated_at`」外，`documents` 全部列的取值拼成一个字符串。
///
/// `quote()` 让 NULL 变成可比较的字面量，避免「NULL 与 NULL 比不等」的假红。
fn documents_digest(ctx: &CoreContext, id: &str) -> String {
    ctx.db
        .with_conn(|c| {
            let mut cols: Vec<String> = Vec::new();
            {
                let mut stmt = c.prepare("PRAGMA table_info(documents)")?;
                let rows = stmt.query_map([], |r| r.get::<_, String>(1))?;
                for name in rows {
                    let name = name?;
                    if name != "ledger_no" && name != "updated_at" {
                        cols.push(format!("quote({name})"));
                    }
                }
            }
            let sql = format!(
                "SELECT {} FROM documents WHERE id = ?1",
                cols.join(" || '|' || ")
            );
            Ok(c.query_row(&sql, rusqlite::params![id], |r| r.get::<_, String>(0))?)
        })
        .expect("digest")
}

fn has_column(ctx: &CoreContext, table: &str, column: &str) -> bool {
    ctx.db
        .with_conn(|c| {
            let mut stmt = c.prepare(&format!("PRAGMA table_info({table})"))?;
            let names = stmt
                .query_map([], |r| r.get::<_, String>(1))?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            Ok(names.iter().any(|n| n == column))
        })
        .expect("table_info")
}

fn has_index(ctx: &CoreContext, index: &str) -> bool {
    ctx.db
        .with_conn(|c| {
            let n: i64 = c.query_row(
                "SELECT COUNT(*) FROM sqlite_master WHERE type = 'index' AND name = ?1",
                rusqlite::params![index],
                |r| r.get(0),
            )?;
            Ok(n == 1)
        })
        .expect("index lookup")
}

fn raw_ledger_no(ctx: &CoreContext, id: &str) -> Option<String> {
    ctx.db
        .with_conn(|c| -> voucher_core::Result<Option<String>> {
            let quoted: String = c.query_row(
                "SELECT quote(ledger_no) FROM documents WHERE id = ?1",
                rusqlite::params![id],
                |r| r.get::<_, String>(0),
            )?;
            Ok(if quoted == "NULL" {
                None
            } else {
                Some(quoted.trim_matches('\'').to_string())
            })
        })
        .expect("quote(ledger_no)")
}

#[test]
fn ledger_keys_round_trip_and_default_to_null() {
    let (dir, ctx) = test_ctx();

    let plain = ctx
        .db
        .with_conn(|c| documents::create(c, &doc_input(100_000)))
        .expect("建单");
    assert_eq!(plain.ledger_no, None, "不传台账编号应落 NULL");
    assert_eq!(raw_ledger_no(&ctx, &plain.id), None, "库里也必须是 NULL");

    let mut with_no = doc_input(200_000);
    with_no.ledger_no = Some(" 20261128001 ".to_string());
    let tagged = ctx
        .db
        .with_conn(|c| documents::create(c, &with_no))
        .expect("建单（带台账号）");
    assert_eq!(
        tagged.ledger_no.as_deref(),
        Some("20261128001"),
        "应去掉首尾空白后原样存回"
    );
    let reread = ctx
        .db
        .with_conn(|c| documents::get(c, &tagged.id))
        .expect("回读");
    assert_eq!(reread.ledger_no, tagged.ledger_no, "写读往返一致");

    let mut pay_in = payment_input(50_000);
    pay_in.ledger_seq = Some("88".to_string());
    let pay = ctx
        .db
        .with_conn(|c| payments::create(c, &pay_in))
        .expect("录款");
    assert_eq!(pay.ledger_seq.as_deref(), Some("88"));
    assert!(has_index(&ctx, "idx_documents_ledger_no"));
    assert!(has_index(&ctx, "idx_payments_ledger_seq"));
    drop(dir);
}

#[test]
fn old_database_gains_both_columns_without_losing_rows() {
    let (dir, ctx) = test_ctx();
    let mut input = doc_input(100_000);
    input.ledger_no = Some("OLD-1".to_string());
    let doc = ctx
        .db
        .with_conn(|c| documents::create(c, &input))
        .expect("建单");
    let pay = ctx
        .db
        .with_conn(|c| payments::create(c, &payment_input(60_000)))
        .expect("录款");

    // 模拟老库：先摘索引（SQLite 不许直接 DROP 有索引的列），再删两列。
    ctx.db
        .with_conn(|c| {
            c.execute_batch(
                "DROP INDEX IF EXISTS idx_documents_ledger_no;
                 DROP INDEX IF EXISTS idx_payments_ledger_seq;
                 ALTER TABLE documents DROP COLUMN ledger_no;
                 ALTER TABLE payments DROP COLUMN ledger_seq;",
            )?;
            Ok(())
        })
        .expect("模拟老库");
    assert!(!has_column(&ctx, "documents", "ledger_no"));
    assert!(!has_column(&ctx, "payments", "ledger_seq"));

    // 重跑迁移：列补回、索引重建、行数不变、老数据取到 NULL。
    ctx.db.with_conn(schema::init).expect("老库重跑 init");
    assert!(has_column(&ctx, "documents", "ledger_no"));
    assert!(has_column(&ctx, "payments", "ledger_seq"));
    assert!(has_index(&ctx, "idx_documents_ledger_no"));
    assert!(has_index(&ctx, "idx_payments_ledger_seq"));
    assert_eq!(count(&ctx, "documents"), 1, "迁移不得丢行");
    assert_eq!(count(&ctx, "payments"), 1, "迁移不得丢行");
    assert_eq!(raw_ledger_no(&ctx, &doc.id), None, "补列后是 NULL，不回填");
    assert_eq!(
        ctx.db
            .with_conn(|c| payments::get(c, &pay.id))
            .expect("回读收付款")
            .ledger_seq,
        None
    );

    // 再跑一遍：幂等，不报错、不重复建列。
    ctx.db.with_conn(schema::init).expect("二次 init 仍应成功");
    let version: i64 = ctx
        .db
        .with_conn(|c| Ok(c.query_row("PRAGMA user_version", [], |r| r.get(0))?))
        .expect("user_version");
    assert_eq!(version, 4, "SCHEMA_VERSION 不得 bump");
    let column_count: i64 = ctx
        .db
        .with_conn(|c| {
            let mut stmt = c.prepare("PRAGMA table_info(documents)")?;
            let n = stmt.query_map([], |_| Ok(()))?.count() as i64;
            Ok(n)
        })
        .expect("列数");
    assert_eq!(
        column_count, 27,
        "documents 27 列（26 + ledger_no），不重复建列"
    );
    drop(dir);
}

#[test]
fn narrow_entry_changes_only_ledger_no() {
    let (dir, ctx) = test_ctx();
    let mut input = doc_input(100_000);
    input.ledger_no = Some("BEFORE-1".to_string());
    input.note = "满字段".to_string();
    let doc = ctx
        .db
        .with_conn(|c| documents::create(c, &input))
        .expect("建单");
    let before = documents_digest(&ctx, &doc.id);

    let touched = ctx
        .db
        .with_conn(|c| documents::update_ledger_no(c, &doc.id, Some("TZ-20261128-007")))
        .expect("回填台账编号");
    assert_eq!(touched.ledger_no.as_deref(), Some("TZ-20261128-007"));
    assert_eq!(
        documents_digest(&ctx, &doc.id),
        before,
        "窄入口只该动 ledger_no（updated_at 已排除）"
    );

    // None = 不改；Some("") = 清空成 NULL。
    let kept = ctx
        .db
        .with_conn(|c| documents::update_ledger_no(c, &doc.id, None))
        .expect("None 不改");
    assert_eq!(kept.ledger_no.as_deref(), Some("TZ-20261128-007"));
    let cleared = ctx
        .db
        .with_conn(|c| documents::update_ledger_no(c, &doc.id, Some("  ")))
        .expect("清空");
    assert_eq!(cleared.ledger_no, None, "空白应清成 NULL 而不是空串");
    drop(dir);
}

#[test]
fn duplicate_ledger_no_is_rejected_with_human_message_and_zero_writes() {
    let (dir, ctx) = test_ctx();
    let mut first = doc_input(100_000);
    first.ledger_no = Some("20261128001".to_string());
    let doc = ctx
        .db
        .with_conn(|c| documents::create(c, &first))
        .expect("第一张");

    let mut second = doc_input(200_000);
    second.ledger_no = Some("20261128001".to_string());
    let err = ctx
        .db
        .with_conn(|c| documents::create(c, &second))
        .expect_err("同一台账号不能被第二张认领");
    let message = match err {
        CoreError::Invalid(m) => m,
        other => panic!("应报人话（Invalid），实际：{other:?}"),
    };
    assert!(
        message.contains("台账单据号 20261128001 已被另一张单据认领"),
        "文案应点名号码与被认领事实：{message}"
    );
    assert!(message.contains(&doc.id), "文案应给出占用者 id：{message}");
    assert!(
        !message.contains("UNIQUE constraint failed"),
        "不得把 sqlite 原文抛给用户：{message}"
    );
    assert_eq!(count(&ctx, "documents"), 1, "被拒时零写入");
    drop(dir);
}

#[test]
fn cleared_ledger_no_can_be_reclaimed() {
    let (dir, ctx) = test_ctx();
    let mut first = doc_input(100_000);
    first.ledger_no = Some("REUSE-1".to_string());
    let doc = ctx
        .db
        .with_conn(|c| documents::create(c, &first))
        .expect("第一张");

    let mut second = doc_input(200_000);
    second.ledger_no = Some("REUSE-1".to_string());
    assert!(
        ctx.db.with_conn(|c| documents::create(c, &second)).is_err(),
        "先占着时应被拒"
    );

    ctx.db
        .with_conn(|c| documents::update_ledger_no(c, &doc.id, Some("")))
        .expect("清空");
    let taken = ctx
        .db
        .with_conn(|c| documents::create(c, &second))
        .expect("清空后号码应可被另一张占用");
    assert_eq!(taken.ledger_no.as_deref(), Some("REUSE-1"));
    drop(dir);
}

#[test]
fn payment_ledger_seq_is_unique_and_reclaimable() {
    let (dir, ctx) = test_ctx();
    let mut first = payment_input(60_000);
    first.ledger_seq = Some("1024".to_string());
    let pay = ctx
        .db
        .with_conn(|c| payments::create(c, &first))
        .expect("第一笔");

    let mut second = payment_input(70_000);
    second.ledger_seq = Some("1024".to_string());
    let err = ctx
        .db
        .with_conn(|c| payments::create(c, &second))
        .expect_err("流水序号不能重复");
    let message = match err {
        CoreError::Invalid(m) => m,
        other => panic!("应报人话（Invalid），实际：{other:?}"),
    };
    assert!(
        message.contains("台账流水序号 1024 已被另一笔收付款认领"),
        "文案应点名序号：{message}"
    );
    assert!(!message.contains("UNIQUE constraint failed"), "{message}");
    assert_eq!(count(&ctx, "payments"), 1);

    let cleared = ctx
        .db
        .with_conn(|c| payments::update_ledger_seq(c, &pay.id, Some("")))
        .expect("清空");
    assert_eq!(cleared.ledger_seq, None);
    let reclaimed = ctx
        .db
        .with_conn(|c| payments::create(c, &second))
        .expect("清空后可占用");
    assert_eq!(reclaimed.ledger_seq.as_deref(), Some("1024"));
    drop(dir);
}

/// O1（t104）：整单改单（`documents::update`）里 `Some("")` 才是「显式清空」，`None` 仍是「不改」。
///
/// 旧实现把空串也归一成 `None`，而 `None` = 沿用旧值 → 界面传 `ledgerNo: ""` 清不掉
/// 误认领的号，用户只能直连库改。这里锁两条：清空必须落 NULL 且号码能被别行再认领；
/// 不传则原值纹丝不动（不能因为修清空就顺手把 None 当清空）。
#[test]
fn whole_update_clears_ledger_no_only_when_explicitly_empty() {
    let (dir, ctx) = test_ctx();
    let mut input = doc_input(100_000);
    input.ledger_no = Some("WHOLE-1".to_string());
    let doc = ctx
        .db
        .with_conn(|c| documents::create(c, &input))
        .expect("建单");

    // ① 不传 ledger_no（None）→ 沿用旧值。
    let mut keep = doc_input(100_000);
    keep.note = "只改备注".to_string();
    let kept = ctx
        .db
        .with_conn(|c| documents::update(c, &ctx.paths, &doc.id, &keep))
        .expect("不传 ledgerNo 的改单");
    assert_eq!(
        kept.ledger_no.as_deref(),
        Some("WHOLE-1"),
        "不传台账编号时不得清空"
    );

    // ② 显式空串（Some("")）→ 清成 NULL。
    let mut clear = doc_input(100_000);
    clear.ledger_no = Some(String::new());
    let cleared = ctx
        .db
        .with_conn(|c| documents::update(c, &ctx.paths, &doc.id, &clear))
        .expect("显式清空");
    assert_eq!(cleared.ledger_no, None, "空串应清成 NULL 而不是空串");
    let quoted: String = ctx
        .db
        .with_conn(|c| {
            Ok(c.query_row(
                "SELECT quote(ledger_no) FROM documents WHERE id = ?1",
                (doc.id.as_str(),),
                |r| r.get(0),
            )?)
        })
        .expect("读库值");
    assert_eq!(quoted, "NULL", "库里必须是 NULL，不能留空字符串");

    // ③ 清空后号码可被另一张单据认领（部分唯一索引放过多 NULL）。
    let mut second = doc_input(200_000);
    second.ledger_no = Some("WHOLE-1".to_string());
    let taken = ctx
        .db
        .with_conn(|c| documents::create(c, &second))
        .expect("清空后号码应可被另一张占用");
    assert_eq!(taken.ledger_no.as_deref(), Some("WHOLE-1"));
    drop(dir);
}

//! P6 单据/流水层四色对账（t96）：只读、按台账编号配对 CSV 与软件。
//!
//! 覆盖用户 2026-11-28 的口径：
//! 1. 全绿；
//! 2. 金额差 > 容差 → 黄，等于容差 → 绿（严格大于才算差）；
//! 3. 台账有软件无 / 软件有台账无 → 红，且 `scope_note` 说明「CSV 只覆盖一段」；
//! 4. 软件行无编号 / 台账行无编号 / 台账内同号重复 → 灰，不算红；
//! 5. 未结差只回显 `unsettled_gap_cents`，不参与颜色；> 100 分在 message 提示尾差；
//! 6. 缺编号列 → 整批灰；缺日期/金额列 → 跳过对应判定；
//! 7. 日期/对方差异 → 黄；对方允许剥一层「收款方：」前缀；
//! 8. 流水域按 `payments.ledger_seq` 比；
//! 9. 全函数只读：比对前后 documents / payments / settlements 行数不变。

mod common;

use std::path::PathBuf;

use common::*;
use voucher_core::services::documents::{self, DocumentInput};
use voucher_core::services::parties::{self, PartyInput};
use voucher_core::services::payments::{self, PaymentInput};
use voucher_core::services::recon::{compare_csv, Scope};
use voucher_core::CoreContext;

fn write_csv(dir: &tempfile::TempDir, name: &str, body: &str) -> PathBuf {
    let path = dir.path().join(name);
    std::fs::write(&path, body.as_bytes()).expect("write csv");
    path
}

fn seed_party(ctx: &CoreContext) -> String {
    let input = PartyInput {
        name: "安国市津桓商贸有限公司".into(),
        category: "01".into(),
        short_name: "津桓商贸".into(),
        ..Default::default()
    };
    ctx.db
        .with_conn(|conn| parties::create_party(conn, &input))
        .expect("party")
        .code
}

fn new_doc(
    ctx: &CoreContext,
    ledger_no: Option<&str>,
    date: &str,
    amount_cents: i64,
    party_code: &str,
    adj_cents: i64,
) -> String {
    let input = DocumentInput {
        direction: "receivable".into(),
        biz_type: "工商业安装款".into(),
        doc_date: date.into(),
        party_code: party_code.into(),
        amount_cents,
        adj_cents,
        adj_reason: if adj_cents == 0 {
            String::new()
        } else {
            "业务调整".into()
        },
        ledger_no: ledger_no.map(str::to_string),
        ..Default::default()
    };
    ctx.db
        .with_conn(|conn| documents::create(conn, &input))
        .expect("doc")
        .id
}

fn new_payment(
    ctx: &CoreContext,
    ledger_seq: Option<&str>,
    date: &str,
    amount_cents: i64,
) -> String {
    let input = PaymentInput {
        direction: "in".into(),
        pay_date: date.into(),
        account: "农行".into(),
        amount_cents,
        ledger_seq: ledger_seq.map(str::to_string),
        ..Default::default()
    };
    ctx.db
        .with_conn(|conn| payments::create(conn, &input))
        .expect("payment")
        .id
}

fn count_rows(ctx: &CoreContext, table: &str) -> i64 {
    ctx.db
        .with_conn(|conn| {
            Ok(
                conn.query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |r| {
                    r.get::<_, i64>(0)
                })?,
            )
        })
        .expect("count")
}

#[test]
fn all_green_when_key_amount_date_party_match() {
    let (dir, ctx) = test_ctx();
    let code = seed_party(&ctx);
    new_doc(&ctx, Some("M-001"), "2026-11-01", 100_000, &code, 0);
    new_doc(&ctx, Some("M-002"), "2026-11-02", 200_000, &code, 0);

    let csv = write_csv(
        &dir,
        "all_green.csv",
        "单据号,日期,单据金额,对方\n\
         M-001,2026-11-01,1000.00,安国市津桓商贸有限公司\n\
         M-002,2026-11-02,2000.00,津桓商贸\n",
    );
    let report = compare_csv(&ctx, Scope::Document, &csv, 0).expect("compare");

    assert_eq!(report.rows, 2);
    assert_eq!(report.matched, 2, "红黄灰: {:?}", report.items);
    assert_eq!(
        (report.green, report.yellow, report.red, report.gray),
        (2, 0, 0, 0)
    );
    assert!(report.items.iter().all(|i| i.color == "green"));
    assert!(report.scope_note.contains("只覆盖一段"));
}

#[test]
fn amount_gap_over_tolerance_is_yellow() {
    let (dir, ctx) = test_ctx();
    let code = seed_party(&ctx);
    new_doc(&ctx, Some("M-010"), "2026-11-01", 100_000, &code, 0);

    let csv = write_csv(&dir, "amount_gap.csv", "单据号,单据金额\nM-010,1200.00\n");
    let report = compare_csv(&ctx, Scope::Document, &csv, 0).expect("compare");

    assert_eq!(
        (report.green, report.yellow, report.red, report.gray),
        (0, 1, 0, 0)
    );
    let item = &report.items[0];
    assert_eq!(item.color, "yellow");
    assert_eq!(item.reason, "amount_gap");
    assert_eq!(item.ledger_amount_cents, Some(120_000));
    assert_eq!(item.doc_amount_cents, Some(100_000));
    assert!(
        item.message.contains("金额差 200.00 元"),
        "{}",
        item.message
    );
}

#[test]
fn amount_gap_equal_to_tolerance_stays_green() {
    let (dir, ctx) = test_ctx();
    let code = seed_party(&ctx);
    new_doc(&ctx, Some("M-011"), "2026-11-01", 100_000, &code, 0);
    // 差 100 分：容差 100 → 绿；容差 99 → 黄（严格大于才算差）
    let csv = write_csv(&dir, "tol.csv", "单据号,单据金额\nM-011,1001.00\n");

    let green = compare_csv(&ctx, Scope::Document, &csv, 100).expect("compare");
    assert_eq!(green.green, 1);
    assert_eq!(green.yellow, 0);

    let yellow = compare_csv(&ctx, Scope::Document, &csv, 99).expect("compare");
    assert_eq!(yellow.green, 0);
    assert_eq!(yellow.yellow, 1);
}

#[test]
fn missing_on_each_side_is_red_and_scope_note_is_explicit() {
    let (dir, ctx) = test_ctx();
    let code = seed_party(&ctx);
    new_doc(&ctx, Some("M-020"), "2026-11-01", 100_000, &code, 0);

    let csv = write_csv(&dir, "one_side.csv", "单据号,单据金额\nM-999,500.00\n");
    let report = compare_csv(&ctx, Scope::Document, &csv, 0).expect("compare");

    assert_eq!(report.red, 2, "红黄灰: {:?}", report.items);
    let ledger_only = report
        .items
        .iter()
        .find(|i| i.reason == "ledger_only")
        .expect("ledger_only");
    assert!(ledger_only.message.contains("台账有、软件无"));
    let software_only = report
        .items
        .iter()
        .find(|i| i.reason == "software_only")
        .expect("software_only");
    assert_eq!(software_only.ledger_ref.as_deref(), Some("M-020"));
    assert!(software_only.message.contains("软件有、台账无"));
    assert!(report.scope_note.contains("不等于台账漏记"));
}

#[test]
fn software_row_without_key_is_gray_not_red() {
    let (dir, ctx) = test_ctx();
    let code = seed_party(&ctx);
    new_doc(&ctx, None, "2026-11-01", 100_000, &code, 0);

    let csv = write_csv(&dir, "empty.csv", "单据号,单据金额\n");
    let report = compare_csv(&ctx, Scope::Document, &csv, 0).expect("compare");

    assert_eq!(report.rows, 0);
    assert_eq!(report.red, 0);
    assert_eq!(report.gray, 1);
    assert_eq!(report.items[0].reason, "software_missing_key");
    assert!(report.items[0].message.contains("还没登记台账单据号"));
}

#[test]
fn duplicate_ledger_ref_marks_group_gray() {
    let (dir, ctx) = test_ctx();
    let code = seed_party(&ctx);
    new_doc(&ctx, Some("M-030"), "2026-11-01", 100_000, &code, 0);

    let csv = write_csv(
        &dir,
        "dup.csv",
        "单据号,单据金额\nM-030,1000.00\nM-030,1000.00\n",
    );
    let report = compare_csv(&ctx, Scope::Document, &csv, 0).expect("compare");

    assert_eq!(report.red, 0, "重复号不得算红: {:?}", report.items);
    assert_eq!(report.matched, 0);
    assert_eq!(report.gray, 2);
    assert!(report
        .items
        .iter()
        .all(|i| i.reason == "ledger_duplicate" && i.message.contains("重复出现")));
}

#[test]
fn unsettled_column_reports_gap_without_changing_color() {
    let (dir, ctx) = test_ctx();
    let code = seed_party(&ctx);
    // 金额 1000.00，调整 +50.00 → 软件未结 950.00
    new_doc(&ctx, Some("M-040"), "2026-11-01", 100_000, &code, 5_000);

    let csv = write_csv(
        &dir,
        "unsettled.csv",
        "单据号,单据金额,未结\nM-040,1000.00,960.00\n",
    );
    let report = compare_csv(&ctx, Scope::Document, &csv, 0).expect("compare");

    assert_eq!(report.green, 1, "未结差不改颜色: {:?}", report.items);
    let item = &report.items[0];
    assert_eq!(item.unsettled_cents, Some(95_000));
    assert_eq!(item.unsettled_gap_cents, Some(1_000));
    assert!(item.message.contains("未结差 10.00 元"), "{}", item.message);
    assert!(item.message.contains("尾差"));
}

#[test]
fn ledger_row_without_ref_is_gray_not_red() {
    let (dir, ctx) = test_ctx();
    let code = seed_party(&ctx);
    new_doc(&ctx, Some("M-070"), "2026-11-01", 100_000, &code, 0);

    // 第一行台账没编号 → 灰；第二行正常对上 → 绿
    let csv = write_csv(
        &dir,
        "no_ref_row.csv",
        "单据号,单据金额
,1000.00
M-070,1000.00
",
    );
    let report = compare_csv(&ctx, Scope::Document, &csv, 0).expect("compare");

    assert_eq!((report.green, report.red, report.gray), (1, 0, 1));
    let gray = report
        .items
        .iter()
        .find(|i| i.color == "gray")
        .expect("gray");
    assert_eq!(gray.reason, "missing_ledger_ref");
    assert!(gray.ledger_ref.is_none());
}

#[test]
fn unsettled_gap_of_one_cent_is_reported_without_hint() {
    let (dir, ctx) = test_ctx();
    let code = seed_party(&ctx);
    new_doc(&ctx, Some("M-071"), "2026-11-01", 100_000, &code, 0);

    let csv = write_csv(
        &dir,
        "one_cent.csv",
        "单据号,单据金额,未结\nM-071,1000.00,1000.01\n",
    );
    let report = compare_csv(&ctx, Scope::Document, &csv, 0).expect("compare");

    let item = &report.items[0];
    assert_eq!(item.color, "green");
    assert_eq!(item.unsettled_gap_cents, Some(1), "1 分尾差也要报出来");
    assert!(
        !item.message.contains("未结差"),
        "≤100 分不提示: {}",
        item.message
    );
}

#[test]
fn csv_without_ref_column_is_all_gray() {
    let (dir, ctx) = test_ctx();
    let csv = write_csv(
        &dir,
        "no_ref.csv",
        "日期,单据金额\n2026-11-01,1000.00\n2026-11-02,2000.00\n",
    );
    let report = compare_csv(&ctx, Scope::Document, &csv, 0).expect("compare");

    assert_eq!(report.rows, 2);
    assert_eq!(report.gray, 2);
    assert_eq!(report.matched, 0);
    assert!(report
        .items
        .iter()
        .all(|i| i.reason == "no_ref_column" && i.message.contains("没有编号列")));
    assert!(report.items[0].ledger_amount_cents.is_some());
}

#[test]
fn date_and_party_gap_are_yellow_and_prefix_is_stripped() {
    let (dir, ctx) = test_ctx();
    let code = seed_party(&ctx);
    new_doc(&ctx, Some("M-050"), "2026-11-01", 100_000, &code, 0);
    new_doc(&ctx, Some("M-051"), "2026-11-02", 100_000, &code, 0);

    // M-050：对方带「收款方：」前缀 → 剥一层后命中，绿
    // M-051：日期与对方都不一致 → 黄（date_gap + party_gap）
    let csv = write_csv(
        &dir,
        "date_party.csv",
        "单据号,日期,单据金额,对方\n\
         M-050,2026-11-01,1000.00,收款方：安国市津桓商贸有限公司\n\
         M-051,2026-11-09,1000.00,别的公司\n",
    );
    let report = compare_csv(&ctx, Scope::Document, &csv, 0).expect("compare");

    assert_eq!((report.green, report.yellow), (1, 1));
    assert_eq!(report.items[0].color, "green");
    let item = &report.items[1];
    assert_eq!(item.color, "yellow");
    assert!(item.reason.contains("date_gap"), "{}", item.reason);
    assert!(item.reason.contains("party_gap"), "{}", item.reason);
    assert!(item.message.contains("日期差"));
    assert!(item.message.contains("对方不一致"));
}

#[test]
fn payments_scope_compares_ledger_seq() {
    let (dir, ctx) = test_ctx();
    let code = seed_party(&ctx);
    new_payment(&ctx, Some("S-001"), "2026-11-05", 50_000);

    let csv = write_csv(
        &dir,
        "pay.csv",
        "流水序号,日期,金额,对方\nS-001,2026-11-05,500.00,安国市津桓商贸有限公司\n",
    );
    let report = compare_csv(&ctx, Scope::Payment, &csv, 0).expect("compare");

    assert_eq!(report.green, 1, "红黄灰: {:?}", report.items);
    assert_eq!(report.items[0].doc_no.as_deref(), Some("S-001"));
    assert_eq!(report.items[0].doc_amount_cents, Some(50_000));
    assert_eq!(report.items[0].unsettled_cents, Some(50_000));
    assert!(report.scope_note.contains("流水"));
    let _ = code;
}

#[test]
fn compare_is_read_only() {
    let (dir, ctx) = test_ctx();
    let code = seed_party(&ctx);
    new_doc(&ctx, Some("M-060"), "2026-11-01", 100_000, &code, 0);
    new_payment(&ctx, Some("S-002"), "2026-11-05", 50_000);

    let before = [
        count_rows(&ctx, "documents"),
        count_rows(&ctx, "payments"),
        count_rows(&ctx, "settlements"),
    ];
    let csv = write_csv(
        &dir,
        "ro.csv",
        "单据号,单据金额\nM-060,1000.00\nM-777,1.00\n",
    );
    let _ = compare_csv(&ctx, Scope::Document, &csv, 0).expect("compare");
    let _ = compare_csv(&ctx, Scope::Payment, &csv, 0).expect("compare");
    let after = [
        count_rows(&ctx, "documents"),
        count_rows(&ctx, "payments"),
        count_rows(&ctx, "settlements"),
    ];
    assert_eq!(before, after, "对账必须只读");
}

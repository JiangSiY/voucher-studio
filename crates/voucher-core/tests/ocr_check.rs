//! P4-3 OCR 二次校验（挂账 #91）的集成用例：金额大小写互校、主数据存在性、同类先例区间。
//!
//! 全部走 `test_ctx()`（临时库 + 内存钥匙串），只用只读路径：
//! 校验函数只 SELECT，不写库、不改单据状态——用例同时断言「库里没被改」。
//!
//! 三类都是**只提示不阻断**，所以断言的重点是「三态可区分」：
//! `Pass` 验过没问题 / `Warn` 有问题要标黄 / `Unknown` 材料不足无法判断，
//! 其中「样本不足」必须是 `Unknown` 而不是 `Pass`（否则界面会把「没比过」当成「比过了没问题」）。

mod common;

use common::*;
use rusqlite::params;

use voucher_core::models::NewVoucher;
use voucher_core::services::documents::{self, DocumentInput};
use voucher_core::services::ocr_check::{self, CheckState, OcrCheckInput, PRECEDENT_MIN_SAMPLES};
use voucher_core::services::{ocr_fields, period, voucher_mgr};

/// 建一张「工程款」应收单（先例样本用），返回单据 id。
fn seed_doc(
    ctx: &voucher_core::CoreContext,
    party_code: &str,
    amount_cents: i64,
    biz_type: &str,
) -> String {
    let input = DocumentInput {
        direction: "receivable".to_string(),
        biz_type: biz_type.to_string(),
        doc_date: "2026-03-01".to_string(),
        party_code: party_code.to_string(),
        project_code: String::new(),
        amount_cents,
        ..Default::default()
    };
    ctx.db
        .with_conn(|conn| Ok(documents::create(conn, &input)?.id))
        .expect("建样本单")
}

/// 建一张「库存」单据（采购入库），用来验证先例不把库存混进工程款。
fn seed_stock_doc(ctx: &voucher_core::CoreContext, party_code: &str, amount_cents: i64) {
    let input = DocumentInput {
        direction: "stock".to_string(),
        biz_type: "材料".to_string(),
        sub_type: Some("采购入库".to_string()),
        doc_date: "2026-03-02".to_string(),
        party_code: party_code.to_string(),
        amount_cents,
        ..Default::default()
    };
    ctx.db
        .with_conn(|conn| Ok(documents::create(conn, &input)?.id))
        .expect("建库存单");
}

fn seed_party(ctx: &voucher_core::CoreContext, code: &str, name: &str, short_name: &str) {
    ctx.db
        .with_conn(|conn| {
            conn.execute(
                "INSERT INTO parties (id, code, name, category, roles, short_name, status, created_at, updated_at) \
                 VALUES (?1, ?2, ?3, '01', '[\"customer\"]', ?4, 'active', '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z')",
                params![format!("party-{code}"), code, name, short_name],
            )?;
            Ok(())
        })
        .expect("建往来");
}

fn seed_project(ctx: &voucher_core::CoreContext, code: &str, name: &str) {
    ctx.db
        .with_conn(|conn| {
            conn.execute(
                "INSERT INTO projects (id, name, code, type, year, status, created_at, updated_at) \
                 VALUES (?1, ?2, ?3, 'GY', 2026, 'active', '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z')",
                params![format!("proj-{code}"), name, code],
            )?;
            Ok(())
        })
        .expect("建项目");
}

fn base_input(amount_cents: Option<i64>, text: &str) -> OcrCheckInput {
    OcrCheckInput {
        amount_cents,
        text: text.to_string(),
        ..Default::default()
    }
}

// ---------------------------------------------------------------- ① 金额大小写互校

#[test]
fn amount_case_agrees_and_mismatch_reports_both_numbers() {
    let text = "价税合计（大写）：壹万贰仟元整";
    let ok = ocr_check::check_amount_case(Some(1_200_000), text);
    assert_eq!(ok.state, CheckState::Pass);
    assert_eq!(ok.amount_cents, Some(1_200_000));
    assert_eq!(ok.uppercase_cents, Some(1_200_000));

    let bad = ocr_check::check_amount_case(Some(120_000), text);
    assert_eq!(bad.state, CheckState::Warn);
    assert_eq!(bad.amount_cents, Some(120_000));
    assert_eq!(bad.uppercase_cents, Some(1_200_000));
    // 两个数都要报出来，用户点开就能看出差在哪
    assert!(bad.message.contains("1200.00"), "{}", bad.message);
    assert!(bad.message.contains("12000.00"), "{}", bad.message);
}

#[test]
fn amount_case_zero_negative_and_no_uppercase_are_unknown_not_pass() {
    let text = "价税合计（大写）：壹仟元整";
    for amount in [Some(0_i64), Some(-100)] {
        let r = ocr_check::check_amount_case(amount, text);
        assert_eq!(r.state, CheckState::Unknown, "amount={amount:?}");
        assert!(r.message.contains("不参与互校") || r.message.contains("不是正数"));
    }
    // 没有大写 → 无法判断，不是通过
    let r = ocr_check::check_amount_case(Some(100_000), "只有小写 1000.00");
    assert_eq!(r.state, CheckState::Unknown);
}

// ---------------------------------------------------------------- ② 主数据存在性

#[test]
fn master_data_missing_party_is_warn_and_does_not_block() {
    let (_dir, ctx) = test_ctx();
    let mut input = base_input(Some(100_000), "");
    input.counterparty = "没建档的公司".to_string();
    let report = ctx
        .db
        .with_conn(|conn| ocr_check::check(conn, &input))
        .expect("校验不应阻断");
    assert_eq!(report.master_data.party.state, CheckState::Warn);
    assert!(report.master_data.party.matched_name.is_none());
    assert_eq!(
        report.master_data.party.attempted_name.as_deref(),
        Some("没建档的公司")
    );
    assert!(report.has_warnings());
}

#[test]
fn master_data_matches_by_name_short_name_and_code() {
    let (_dir, ctx) = test_ctx();
    seed_party(&ctx, "98-901", "安国市津桓商贸有限公司", "津桓商贸");
    let check = |input: &OcrCheckInput| {
        ctx.db
            .with_conn(|conn| ocr_check::check(conn, input))
            .expect("校验")
            .master_data
            .party
    };

    let mut by_name = base_input(Some(100_000), "");
    by_name.counterparty = "安国市津桓商贸有限公司".to_string();
    let hit = check(&by_name);
    assert_eq!(hit.state, CheckState::Pass);
    assert_eq!(hit.matched_by.as_deref(), Some("name"));
    assert_eq!(hit.matched_name.as_deref(), Some("安国市津桓商贸有限公司"));

    let mut by_short = base_input(Some(100_000), "");
    by_short.counterparty = "津桓商贸".to_string();
    let hit = check(&by_short);
    assert_eq!(hit.state, CheckState::Pass);
    assert_eq!(hit.matched_by.as_deref(), Some("short_name"));
    assert_eq!(hit.matched_name.as_deref(), Some("津桓商贸"));

    let mut by_code = base_input(Some(100_000), "");
    by_code.party_code = "98-901".to_string();
    let hit = check(&by_code);
    assert_eq!(hit.state, CheckState::Pass);
    assert_eq!(hit.matched_by.as_deref(), Some("code"));
}

#[test]
fn prefix_stripping_turns_ocr_label_into_a_hit() {
    let (_dir, ctx) = test_ctx();
    seed_party(&ctx, "98-901", "安国市津桓商贸有限公司", "津桓商贸");
    let mut input = base_input(Some(100_000), "");
    input.counterparty = "收款方：安国市津桓商贸有限公司".to_string();
    let party = ctx
        .db
        .with_conn(|conn| ocr_check::check(conn, &input))
        .expect("校验")
        .master_data
        .party;
    assert_eq!(party.state, CheckState::Pass);
    assert_eq!(party.matched_by.as_deref(), Some("name"));
    assert_eq!(
        party.attempted_name.as_deref(),
        Some("收款方：安国市津桓商贸有限公司")
    );
    assert_eq!(
        party.stripped_name.as_deref(),
        Some("安国市津桓商贸有限公司")
    );
}

#[test]
fn prefix_stripped_but_still_missing_stays_warn_with_both_names() {
    let (_dir, ctx) = test_ctx();
    seed_party(&ctx, "98-901", "安国市津桓商贸有限公司", "津桓商贸");
    let mut input = base_input(Some(100_000), "");
    input.counterparty = "付款方：石家庄某某贸易".to_string();
    let party = ctx
        .db
        .with_conn(|conn| ocr_check::check(conn, &input))
        .expect("校验")
        .master_data
        .party;
    assert_eq!(party.state, CheckState::Warn);
    assert_eq!(
        party.attempted_name.as_deref(),
        Some("付款方：石家庄某某贸易")
    );
    assert_eq!(party.stripped_name.as_deref(), Some("石家庄某某贸易"));
    assert!(
        party.message.contains("石家庄某某贸易"),
        "{}",
        party.message
    );
}

#[test]
fn master_data_project_missing_is_warn_and_existing_project_passes() {
    let (_dir, ctx) = test_ctx();
    seed_project(&ctx, "GX-2026-901", "安国市津桓商贸 120kW");
    let mut miss = base_input(Some(100_000), "");
    miss.project_name = "查无此项目".to_string();
    let r = ctx
        .db
        .with_conn(|conn| ocr_check::check(conn, &miss))
        .expect("校验");
    assert_eq!(r.master_data.project.state, CheckState::Warn);

    let mut hit = base_input(Some(100_000), "");
    hit.project_name = "安国市津桓商贸 120kW".to_string();
    let r = ctx
        .db
        .with_conn(|conn| ocr_check::check(conn, &hit))
        .expect("校验");
    assert_eq!(r.master_data.project.state, CheckState::Pass);
    assert_eq!(r.master_data.project.matched_by.as_deref(), Some("name"));
}

// ---------------------------------------------------------------- ③ 同类先例弱校验

#[test]
fn precedent_two_samples_is_unknown_not_pass() {
    let (_dir, ctx) = test_ctx();
    seed_doc(&ctx, "98-901", 100_000, "工程款");
    seed_doc(&ctx, "98-901", 120_000, "工程款");
    let r = ctx
        .db
        .with_conn(|conn| ocr_check::check_precedent(conn, "98-901", "工程款", 110_000))
        .expect("先例");
    assert_eq!(r.state, CheckState::Unknown);
    assert_eq!(r.sample_size, 2);
    assert!(r.message.contains("样本不足（2 笔"), "{}", r.message);
    assert!(r.message.contains(&PRECEDENT_MIN_SAMPLES.to_string()));
}

#[test]
fn precedent_three_samples_outside_range_warns_with_range() {
    let (_dir, ctx) = test_ctx();
    seed_doc(&ctx, "98-901", 100_000, "工程款");
    seed_doc(&ctx, "98-901", 120_000, "工程款");
    seed_doc(&ctx, "98-901", 150_000, "工程款");
    let r = ctx
        .db
        .with_conn(|conn| ocr_check::check_precedent(conn, "98-901", "工程款", 500_000))
        .expect("先例");
    assert_eq!(r.state, CheckState::Warn);
    assert_eq!(r.sample_size, 3);
    assert_eq!(r.min_cents, Some(100_000));
    assert_eq!(r.max_cents, Some(150_000));
    assert!(r.message.contains("1000.00–1500.00"), "{}", r.message);
}

#[test]
fn precedent_three_samples_inside_range_passes_and_bounds_are_inclusive() {
    let (_dir, ctx) = test_ctx();
    seed_doc(&ctx, "98-901", 100_000, "工程款");
    seed_doc(&ctx, "98-901", 120_000, "工程款");
    seed_doc(&ctx, "98-901", 150_000, "工程款");
    for amount in [110_000_i64, 100_000, 150_000] {
        let r = ctx
            .db
            .with_conn(|conn| ocr_check::check_precedent(conn, "98-901", "工程款", amount))
            .expect("先例");
        assert_eq!(r.state, CheckState::Pass, "amount={amount}");
    }
}

#[test]
fn precedent_ignores_stock_documents_and_other_biz_types() {
    let (_dir, ctx) = test_ctx();
    // 库存两笔 + 同往来不同业务类型两笔：都不该算进「工程款」的先例
    seed_stock_doc(&ctx, "98-901", 900_000);
    seed_stock_doc(&ctx, "98-901", 950_000);
    seed_doc(&ctx, "98-901", 300_000, "材料");
    seed_doc(&ctx, "98-901", 310_000, "材料");
    seed_doc(&ctx, "98-901", 100_000, "工程款");
    let r = ctx
        .db
        .with_conn(|conn| ocr_check::check_precedent(conn, "98-901", "工程款", 100_000))
        .expect("先例");
    assert_eq!(r.state, CheckState::Unknown);
    assert_eq!(r.sample_size, 1, "只有一张工程款单可作先例");
    // 换个往来码：一笔都没有
    let r = ctx
        .db
        .with_conn(|conn| ocr_check::check_precedent(conn, "98-999", "工程款", 100_000))
        .expect("先例");
    assert_eq!(r.sample_size, 0);
    assert_eq!(r.state, CheckState::Unknown);
}

#[test]
fn precedent_missing_party_or_biz_type_is_unknown() {
    let (_dir, ctx) = test_ctx();
    for (party, biz) in [("", "工程款"), ("98-901", "")] {
        let r = ctx
            .db
            .with_conn(|conn| ocr_check::check_precedent(conn, party, biz, 100_000))
            .expect("先例");
        assert_eq!(r.state, CheckState::Unknown);
        assert!(r.message.contains("缺少往来码或业务类型"));
    }
}

// ---------------------------------------------------------------- 汇总与只读

#[test]
fn report_combines_three_checks_without_writing_anything() {
    let (_dir, ctx) = test_ctx();
    seed_party(&ctx, "98-901", "安国市津桓商贸有限公司", "津桓商贸");
    seed_doc(&ctx, "98-901", 100_000, "工程款");
    seed_doc(&ctx, "98-901", 120_000, "工程款");
    let mut input = base_input(Some(120_000), "价税合计（大写）：壹仟元整");
    input.counterparty = "收款方：安国市津桓商贸有限公司".to_string();
    input.party_code = "98-901".to_string();
    input.biz_type = "工程款".to_string();
    input.project_name = "查无此项目".to_string();

    let report = ctx
        .db
        .with_conn(|conn| {
            let before: i64 = conn.query_row("SELECT COUNT(*) FROM documents", [], |r| r.get(0))?;
            let report = ocr_check::check(conn, &input)?;
            let after: i64 = conn.query_row("SELECT COUNT(*) FROM documents", [], |r| r.get(0))?;
            assert_eq!(before, after, "校验不得写库（单据数不变）");
            Ok(report)
        })
        .expect("校验");

    assert_eq!(report.amount_case.state, CheckState::Warn); // 1200 元 vs 大写 1000 元
    assert_eq!(report.master_data.party.state, CheckState::Pass); // 剥前缀命中
    assert_eq!(report.master_data.project.state, CheckState::Warn); // 项目查无
    assert_eq!(report.precedent.state, CheckState::Unknown); // 2 笔不够
    assert!(report.has_warnings());
}

// ------------------------------------------------- 期间已锁的警示要能被详情读到（#92）

fn new_voucher(ctx: &voucher_core::CoreContext, date: &str) -> i64 {
    voucher_mgr::create_voucher(
        ctx,
        NewVoucher {
            voucher_date: date.to_string(),
            description: "OCR 自动填单".to_string(),
            amount_cents: Some(120_000),
            ..Default::default()
        },
    )
    .expect("建凭证")
    .id
}

#[test]
fn detail_surfaces_period_lock_warning_and_stays_silent_when_open() {
    let (_dir, ctx) = test_ctx();
    let locked_id = new_voucher(&ctx, "2026-03-15");
    let open_id = new_voucher(&ctx, "2026-04-15");
    period::lock_period(&ctx, "2026-03").expect("锁 2026-03");

    let locked = voucher_mgr::get_detail(&ctx, locked_id).expect("详情");
    // 只提示：日期与金额一个都没被改
    assert_eq!(locked.voucher.voucher_date, "2026-03-15");
    assert_eq!(locked.voucher.amount_cents, Some(120_000));
    assert_eq!(locked.warnings.len(), 1, "{:?}", locked.warnings);
    let w = &locked.warnings[0];
    assert_eq!(w.field, "date");
    assert_eq!(w.code, ocr_fields::WARNING_PERIOD_LOCKED);
    assert_eq!(w.message, "期间已锁，请确认"); // 与预览路一字不差

    // 未锁期间：不得有警示（防「永远有警告」）
    let open = voucher_mgr::get_detail(&ctx, open_id).expect("详情");
    assert!(open.warnings.is_empty(), "{:?}", open.warnings);

    // 读时派生：解锁后警示自动消失，说明没有落库、没有第二份状态
    period::unlock_period(&ctx, "2026-03").expect("解锁 2026-03");
    let after = voucher_mgr::get_detail(&ctx, locked_id).expect("详情");
    assert!(after.warnings.is_empty(), "{:?}", after.warnings);
}

#[test]
fn detail_warning_is_identical_to_preview_path_for_same_date() {
    let (_dir, ctx) = test_ctx();
    let id = new_voucher(&ctx, "2026-03-20");
    period::lock_period(&ctx, "2026-03").expect("锁 2026-03");

    let from_detail = voucher_mgr::get_detail(&ctx, id).expect("详情").warnings;
    let from_preview = ctx
        .db
        .with_conn(|conn| ocr_fields::period_lock_warnings_conn(conn, Some("2026-03-20")))
        .expect("预览路");
    assert_eq!(from_detail, from_preview, "详情与预览必须同源同文案");
    assert!(!from_detail.is_empty());
}

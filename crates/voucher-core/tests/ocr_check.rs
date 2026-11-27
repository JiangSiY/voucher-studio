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

use voucher_core::db::repos::attachment_repo;
use voucher_core::models::{NewVoucher, OcrStatus};
use voucher_core::services::documents::{self, DocumentInput};
use voucher_core::services::ocr_check::{self, CheckState, OcrCheckInput, PRECEDENT_MIN_SAMPLES};
use voucher_core::services::{ingestion, ocr_fields, period, voucher_mgr};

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
    seed_stock_doc_with(ctx, party_code, amount_cents, "采购入库");
}

/// 库存单据的可配置版本：用来证明 5 个库存子类型在「先例」里同等计入。
fn seed_stock_doc_with(
    ctx: &voucher_core::CoreContext,
    party_code: &str,
    amount_cents: i64,
    sub_type: &str,
) {
    let input = DocumentInput {
        direction: "stock".to_string(),
        biz_type: "材料".to_string(),
        sub_type: Some(sub_type.to_string()),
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
    seed_doc(&ctx, "98-901", 100_000, "工商业安装款");
    seed_doc(&ctx, "98-901", 120_000, "工商业安装款");
    let r = ctx
        .db
        .with_conn(|conn| ocr_check::check_precedent(conn, "98-901", "工商业安装款", 110_000))
        .expect("先例");
    assert_eq!(r.state, CheckState::Unknown);
    assert_eq!(r.sample_size, 2);
    assert!(r.message.contains("样本不足（2 笔"), "{}", r.message);
    assert!(r.message.contains(&PRECEDENT_MIN_SAMPLES.to_string()));
}

#[test]
fn precedent_three_samples_outside_range_warns_with_range() {
    let (_dir, ctx) = test_ctx();
    seed_doc(&ctx, "98-901", 100_000, "工商业安装款");
    seed_doc(&ctx, "98-901", 120_000, "工商业安装款");
    seed_doc(&ctx, "98-901", 150_000, "工商业安装款");
    let r = ctx
        .db
        .with_conn(|conn| ocr_check::check_precedent(conn, "98-901", "工商业安装款", 500_000))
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
    seed_doc(&ctx, "98-901", 100_000, "工商业安装款");
    seed_doc(&ctx, "98-901", 120_000, "工商业安装款");
    seed_doc(&ctx, "98-901", 150_000, "工商业安装款");
    for amount in [110_000_i64, 100_000, 150_000] {
        let r = ctx
            .db
            .with_conn(|conn| ocr_check::check_precedent(conn, "98-901", "工商业安装款", amount))
            .expect("先例");
        assert_eq!(r.state, CheckState::Pass, "amount={amount}");
    }
}

#[test]
fn precedent_counts_stock_documents_and_keeps_biz_types_apart() {
    let (_dir, ctx) = test_ctx();
    // 同一往来：库存两笔「材料」+ 应收一笔「材料」+ 应收两笔「工程款」
    // 两笔库存故意取不同子类型：先例只看 biz_type，5 个子类型同等计入
    seed_stock_doc_with(&ctx, "98-901", 900_000, "领用出库");
    seed_stock_doc_with(&ctx, "98-901", 950_000, "盘盈");
    seed_doc(&ctx, "98-901", 300_000, "材料");
    seed_doc(&ctx, "98-901", 310_000, "工商业安装款");
    seed_doc(&ctx, "98-901", 100_000, "工商业安装款");
    // 库存同等计入：材料 = 2 库存 + 1 应收 = 3 笔，达到门槛就进入比较
    let r = ctx
        .db
        .with_conn(|conn| ocr_check::check_precedent(conn, "98-901", "材料", 300_000))
        .expect("先例");
    assert_eq!(
        r.sample_size, 3,
        "库存两笔（领用出库/盘盈）必须计入「材料」样本"
    );
    assert_eq!(r.min_cents, Some(300_000));
    assert_eq!(r.max_cents, Some(950_000));
    assert_eq!(
        r.state,
        CheckState::Pass,
        "300000 落在 300000–950000 闭区间内"
    );
    // 不同业务类型不混算：工程款只看自己的 2 笔（材料/库存不掺进来），仍判样本不足
    let r = ctx
        .db
        .with_conn(|conn| ocr_check::check_precedent(conn, "98-901", "工商业安装款", 310_000))
        .expect("先例");
    assert_eq!(r.sample_size, 2, "工程款不得吸收「材料」的 3 笔");
    assert_eq!(r.state, CheckState::Unknown);
    assert!(r.message.contains("样本不足"));
    // 换个往来码：一笔都没有
    let r = ctx
        .db
        .with_conn(|conn| ocr_check::check_precedent(conn, "98-999", "工商业安装款", 100_000))
        .expect("先例");
    assert_eq!(r.sample_size, 0);
    assert_eq!(r.state, CheckState::Unknown);
}

#[test]
fn precedent_two_receivables_plus_one_stock_reach_three_samples() {
    let (_dir, ctx) = test_ctx();
    // 2 笔应收 + 1 笔库存（同往来同 biz_type）= 3 笔：旧实现排除库存会只剩 2 笔，判样本不足
    seed_doc(&ctx, "98-901", 300_000, "材料");
    seed_doc(&ctx, "98-901", 310_000, "材料");
    seed_stock_doc(&ctx, "98-901", 900_000);
    let r = ctx
        .db
        .with_conn(|conn| ocr_check::check_precedent(conn, "98-901", "材料", 500_000))
        .expect("先例");
    assert_eq!(r.sample_size, 3, "库存那笔必须凑满 3 笔门槛");
    // 库存那笔把上界从 310 拉到 900：500 元只在「计入库存」的区间里才判通过
    assert_eq!(r.min_cents, Some(300_000));
    assert_eq!(r.max_cents, Some(900_000));
    assert_eq!(
        r.state,
        CheckState::Pass,
        "500000 落进 300000–900000 闭区间"
    );
    // 区间外仍然只提示：库存计入不改变「区间外才 Warn」这条
    let r = ctx
        .db
        .with_conn(|conn| ocr_check::check_precedent(conn, "98-901", "材料", 1_200_000))
        .expect("先例");
    assert_eq!(r.state, CheckState::Warn);
    assert!(r.message.contains("偏离历史区间"));
}

#[test]
fn precedent_missing_party_or_biz_type_is_unknown() {
    let (_dir, ctx) = test_ctx();
    for (party, biz) in [("", "工商业安装款"), ("98-901", "")] {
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
    seed_doc(&ctx, "98-901", 100_000, "工商业安装款");
    seed_doc(&ctx, "98-901", 120_000, "工商业安装款");
    let mut input = base_input(Some(120_000), "价税合计（大写）：壹仟元整");
    input.counterparty = "收款方：安国市津桓商贸有限公司".to_string();
    input.party_code = "98-901".to_string();
    input.biz_type = "工商业安装款".to_string();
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

// ----------------------------------- 期间已锁的警示只给「OCR 真填过的日期」（#92 / t63）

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

/// 建一张「导入单 + OCR 真改过日期」的凭证，返回凭证 id。
///
/// 必须走真写路径（`import_images` → 附件写 OCR 文本 → `apply_for_attachment(Import)`）：
/// 手写 `snapshots` 行证明不了写路径真的会写，而 t63 的判据正建立在
/// 「`apply_fields` 会留下一条 `ocr_fill` 快照」之上。
fn ocr_filled_voucher(
    ctx: &voucher_core::CoreContext,
    dir: &std::path::Path,
    ocr_date: &str,
    shade: u8,
) -> i64 {
    let img = dir.join(format!("ocr-date-{shade}.png"));
    make_png_variant(&img, shade);
    let imported =
        ingestion::import_images(ctx, std::slice::from_ref(&img), None, false).expect("导入图片");
    let v = imported.vouchers[0].clone();
    let att = v.attachment.clone();
    // 注意「开票日期」标签 + ISO 日期：走标签命中，置信度够 Import 门控。
    let text = format!("增值税普通发票\n开票日期 {ocr_date}\n价税合计 1200.00");
    ctx.db
        .with_conn(|conn| attachment_repo::set_ocr(conn, att.id, OcrStatus::Done, Some(&text)))
        .expect("写 OCR 文本");
    ocr_fields::apply_for_attachment(ctx, v.voucher_id, att.id, ocr_fields::FillMode::Import)
        .expect("Import 回填");
    let d = voucher_mgr::get_detail(ctx, v.voucher_id).expect("详情");
    assert_eq!(
        d.voucher.voucher_date, ocr_date,
        "前置：日期必须真的被 OCR 改写（否则本用例没覆盖到判据）"
    );
    v.voucher_id
}

/// ①历史手录单：日期落在已锁期间 → **不提示**（t62 的满屏噪音就在这条）。
#[test]
fn manual_voucher_in_locked_period_stays_silent() {
    let (_dir, ctx) = test_ctx();
    let id = new_voucher(&ctx, "2026-03-15");
    period::lock_period(&ctx, "2026-03").expect("锁 2026-03");

    let detail = voucher_mgr::get_detail(&ctx, id).expect("详情");
    assert_eq!(detail.voucher.voucher_date, "2026-03-15");
    assert!(
        detail.warnings.is_empty(),
        "手录单不该挂期间锁警示：{:?}",
        detail.warnings
    );
    // 手录单也不该因为「有无附件」被误判：这里没有快照，也就没有 ocr_fill。
    let ocr_fill = ctx
        .db
        .with_conn(|conn| {
            conn.query_row(
                "SELECT COUNT(*) FROM snapshots WHERE voucher_id = ?1 AND reason = 'ocr_fill'",
                params![id],
                |r| r.get::<_, i64>(0),
            )
            .map_err(Into::into)
        })
        .expect("数快照");
    assert_eq!(ocr_fill, 0);
}

/// ②OCR 真改过日期 + 该期间已锁 → **恰好一条** `period_locked`。
#[test]
fn ocr_filled_date_in_locked_period_warns_exactly_once() {
    let (dir, ctx) = test_ctx();
    let id = ocr_filled_voucher(&ctx, dir.path(), "2026-03-15", 10);
    period::lock_period(&ctx, "2026-03").expect("锁 2026-03");

    const WANT: &str = "期间已锁，请确认";
    let detail = voucher_mgr::get_detail(&ctx, id).expect("详情");
    assert_eq!(detail.warnings.len(), 1, "{:?}", detail.warnings);
    let w = &detail.warnings[0];
    assert_eq!(w.field, "date");
    assert_eq!(w.code, ocr_fields::WARNING_PERIOD_LOCKED);
    assert_eq!(w.message, WANT); // 与预览路一字不差

    // 详情与预览同源同文案（预览路按日期派生，详情路先判来源）。
    let from_preview = ctx
        .db
        .with_conn(|conn| ocr_fields::period_lock_warnings_conn(conn, Some("2026-03-15")))
        .expect("预览路");
    assert_eq!(detail.warnings, from_preview);

    // 写路径证据：OCR 确实留下了 ocr_fill 快照（判据的数据来源）。
    let ocr_fill = ctx
        .db
        .with_conn(|conn| {
            conn.query_row(
                "SELECT COUNT(*) FROM snapshots WHERE voucher_id = ?1 AND reason = 'ocr_fill'",
                params![id],
                |r| r.get::<_, i64>(0),
            )
            .map_err(Into::into)
        })
        .expect("数快照");
    assert_eq!(ocr_fill, 1, "Import 回填应恰好留一条 ocr_fill 快照");
}

/// ③OCR 单但日期在未锁期间 → 不提示（防「只要 OCR 过就永远有警告」）。
#[test]
fn ocr_filled_date_in_open_period_stays_silent() {
    let (dir, ctx) = test_ctx();
    let id = ocr_filled_voucher(&ctx, dir.path(), "2026-04-15", 20);
    period::lock_period(&ctx, "2026-03").expect("只锁 2026-03");

    let detail = voucher_mgr::get_detail(&ctx, id).expect("详情");
    assert!(detail.warnings.is_empty(), "{:?}", detail.warnings);
}

/// ④读时派生：解锁后警示自动消失（没有落库、没有第二份状态）。
#[test]
fn warning_disappears_after_unlock_of_ocr_filled_date() {
    let (dir, ctx) = test_ctx();
    let id = ocr_filled_voucher(&ctx, dir.path(), "2026-03-15", 30);
    period::lock_period(&ctx, "2026-03").expect("锁 2026-03");
    assert_eq!(
        voucher_mgr::get_detail(&ctx, id)
            .expect("详情")
            .warnings
            .len(),
        1
    );

    period::unlock_period(&ctx, "2026-03").expect("解锁 2026-03");
    let after = voucher_mgr::get_detail(&ctx, id).expect("详情");
    assert!(after.warnings.is_empty(), "{:?}", after.warnings);
}

/// ⑤OCR 只填了金额、没动日期 → 不提示（判据必须比「跑过 OCR」更窄）。
#[test]
fn ocr_that_only_filled_amount_does_not_warn_for_locked_period() {
    let (dir, ctx) = test_ctx();
    let img = dir.path().join("ocr-amount-only.png");
    make_png_variant(&img, 40);
    let imported =
        ingestion::import_images(&ctx, std::slice::from_ref(&img), None, false).expect("导入图片");
    let v = imported.vouchers[0].clone();
    let att = v.attachment.clone();
    // 正文没有可解析日期 → 只回填金额，日期保持建单默认值。
    let text = "收款收据\n价税合计 1200.00";
    ctx.db
        .with_conn(|conn| attachment_repo::set_ocr(conn, att.id, OcrStatus::Done, Some(text)))
        .expect("写 OCR 文本");
    let before = voucher_mgr::get_detail(&ctx, v.voucher_id)
        .expect("详情")
        .voucher
        .voucher_date;
    ocr_fields::apply_for_attachment(&ctx, v.voucher_id, att.id, ocr_fields::FillMode::Import)
        .expect("Import 回填");

    let filled = voucher_mgr::get_detail(&ctx, v.voucher_id).expect("详情");
    assert_eq!(filled.voucher.voucher_date, before, "日期不该被 OCR 改写");
    assert!(filled.voucher.amount_cents.is_some(), "金额应已被回填");

    // 锁住这张单自己的期间（建单默认日期所在月）。
    let period_of_voucher: String = filled.voucher.voucher_date[..7].to_string();
    period::lock_period(&ctx, &period_of_voucher).expect("锁该期间");
    let after = voucher_mgr::get_detail(&ctx, v.voucher_id).expect("详情");
    assert!(
        after.warnings.is_empty(),
        "OCR 只填金额不该挂期间锁警示：{:?}",
        after.warnings
    );
}

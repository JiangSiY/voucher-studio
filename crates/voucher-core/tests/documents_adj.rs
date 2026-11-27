//! P1 调整额（`adj_cents`）的服务层口径：非 0 必须写原因、改动必须留痕。
//!
//! 用户 2026-11-26 定稿：超额核销一律拒绝，极少特例用「调整额」放开额度
//! （`unsettled = amount − adj − settled`，应收 1000 实收 1200 → `adj_cents = −200` 元
//! 使上限变 1200），且必须写明原因、放到核销台里操作。本文件断言四件事：
//! 1. `adj_cents != 0` 而原因为空 → 建单/改单都被拒，且一行都没写；
//! 2. 调整额由 0 改 −200 元并写原因 → 成功、可核销上限变 1200 元、`logbook.jsonl` 有审计；
//! 3. 调整额没变、只改别的字段 → 不写审计（单条审计只回答「额度为什么被放开/收回」）；
//! 4. 既有两条守卫仍生效：已核销禁改方向、改后上限不得低于已核销。

mod common;

use common::*;
use voucher_core::services::documents::{self, DocumentInput};
use voucher_core::services::{logbook, payments, settlements};
use voucher_core::CoreContext;

fn doc_input(amount_cents: i64) -> DocumentInput {
    DocumentInput {
        direction: "receivable".to_string(),
        biz_type: "工商业安装款".to_string(),
        doc_date: "2026-11-01".to_string(),
        party_code: "CUST-001".to_string(),
        project_code: "GY-2026-001".to_string(),
        amount_cents,
        ..Default::default()
    }
}

fn payment_input(amount_cents: i64) -> payments::PaymentInput {
    payments::PaymentInput {
        direction: "in".to_string(),
        pay_date: "2026-11-02".to_string(),
        account: "对公账户".to_string(),
        amount_cents,
        party_code: "CUST-001".to_string(),
        project_code: "GY-2026-001".to_string(),
        ..Default::default()
    }
}

fn error_text(err: &voucher_core::CoreError) -> String {
    err.to_string()
}

/// 建一张无调整额的应收单。
fn fresh_doc(ctx: &CoreContext, amount_cents: i64) -> documents::Document {
    ctx.db
        .with_conn(|c| documents::create(c, &doc_input(amount_cents)))
        .expect("create doc")
}

fn doc_count(ctx: &CoreContext) -> i64 {
    ctx.db
        .with_conn(|c| Ok(c.query_row("SELECT COUNT(*) FROM documents", [], |r| r.get(0))?))
        .expect("count")
}

/// `logbook.jsonl` 里带「调整额变更」的条目（kind = document）。
fn adj_audits(ctx: &CoreContext) -> Vec<String> {
    logbook::tail(&ctx.paths, 50)
        .expect("tail logbook")
        .into_iter()
        .map(|v| v.to_string())
        .filter(|line| line.contains("调整额变更"))
        .collect()
}

#[test]
fn adj_without_reason_is_rejected_and_writes_nothing() {
    let (_dir, ctx) = test_ctx();

    // 建单：调整额 −200 元但没写原因 → 拒，不让写
    let mut bad = doc_input(100_000);
    bad.adj_cents = -20_000;
    bad.adj_reason = "   ".to_string();
    let err = ctx
        .db
        .with_conn(|c| documents::create(c, &bad))
        .expect_err("调整额非 0 必须有原因");
    let text = error_text(&err);
    assert!(text.contains("调整额非 0 时必须写明原因"), "{text}");
    assert!(text.contains("差额 200.00 元"), "{text}");
    assert!(
        text.contains("当前调整额 -20000 分（-200.00 元）"),
        "{text}"
    );
    assert_eq!(doc_count(&ctx), 0, "被拒的建单不能落库");

    // 改单：同样被拒，且原单据的调整额一分没动
    let doc = fresh_doc(&ctx, 100_000);
    let mut bad_update = doc_input(100_000);
    bad_update.adj_cents = -5_000;
    bad_update.adj_reason = String::new();
    let err = ctx
        .db
        .with_conn(|c| documents::update(c, &ctx.paths, &doc.id, &bad_update))
        .expect_err("改单同样必须写原因");
    assert!(
        error_text(&err).contains("调整额非 0 时必须写明原因"),
        "{}",
        error_text(&err)
    );
    let after = ctx
        .db
        .with_conn(|c| documents::get(c, &doc.id))
        .expect("get");
    assert_eq!(after.adj_cents, 0);
    assert_eq!(after.adj_reason, "");
    assert!(adj_audits(&ctx).is_empty(), "被拒的改动不能留审计");
}

#[test]
fn adj_change_is_audited_and_raises_settleable_ceiling() {
    let (_dir, ctx) = test_ctx();
    let doc = fresh_doc(&ctx, 100_000);

    let mut input = doc_input(100_000);
    input.adj_cents = -20_000;
    input.adj_reason = "实收 1200 多于应收 1000".to_string();
    ctx.db
        .with_conn(|c| documents::update(c, &ctx.paths, &doc.id, &input))
        .expect("调整额可改");

    // 上限 = 金额 − 调整 = 1200 元；未结余额同口径
    let ceiling = ctx
        .db
        .with_conn(|c| settlements::settleable_cents(c, &doc.id))
        .expect("ceiling");
    assert_eq!(ceiling, 120_000);
    let status = ctx
        .db
        .with_conn(|c| documents::status(c, &doc.id))
        .expect("status");
    assert_eq!(status.adj_cents, -20_000);
    assert_eq!(status.settled_cents, 0);
    assert_eq!(status.unsettled_cents, 120_000);
    assert_eq!(status.status_code, "open");

    // 审计一条，含单据 id、旧 → 新、原因、旧上限 → 新上限
    let audits = adj_audits(&ctx);
    assert_eq!(audits.len(), 1, "{audits:?}");
    let line = &audits[0];
    assert!(line.contains(&doc.id), "{line}");
    assert!(
        line.contains("调整 0 分（0.00 元，原因「」）→ -20000 分（-200.00 元"),
        "{line}"
    );
    assert!(line.contains("原因「实收 1200 多于应收 1000」"), "{line}");
    assert!(
        line.contains("核销上限 100000 分（1000.00 元）→ 120000 分（1200.00 元）"),
        "{line}"
    );
}

#[test]
fn update_other_fields_without_adj_change_writes_no_audit() {
    let (_dir, ctx) = test_ctx();
    let doc = fresh_doc(&ctx, 100_000);

    let mut input = doc_input(100_000);
    input.note = "只改备注，不动调整额".to_string();
    input.material_name = "组件".to_string();
    ctx.db
        .with_conn(|c| documents::update(c, &ctx.paths, &doc.id, &input))
        .expect("改单");

    let after = ctx
        .db
        .with_conn(|c| documents::get(c, &doc.id))
        .expect("get");
    assert_eq!(after.note, "只改备注，不动调整额");
    assert_eq!(after.adj_cents, 0);
    assert!(adj_audits(&ctx).is_empty(), "调整额没变就不该留痕");
}

#[test]
fn adj_change_below_settled_is_still_rejected() {
    let (_dir, ctx) = test_ctx();
    let doc = fresh_doc(&ctx, 100_000);
    let pay = ctx
        .db
        .with_conn(|c| payments::create(c, &payment_input(100_000)))
        .expect("pay");
    ctx.db
        .with_conn(|c| settlements::settle(c, &doc.id, &pay.id, 100_000, ""))
        .expect("settle");

    // 已有核销：改方向仍被拒
    let mut flipped = doc_input(100_000);
    flipped.direction = "payable".to_string();
    flipped.biz_type = "材料".to_string();
    let err = ctx
        .db
        .with_conn(|c| documents::update(c, &ctx.paths, &doc.id, &flipped))
        .expect_err("有核销不能改方向");
    assert!(
        error_text(&err).contains("不能改方向"),
        "{}",
        error_text(&err)
    );

    // 把调整额调到让上限低于已核销（100000 → 95000）也被拒
    let mut shrink = doc_input(100_000);
    shrink.adj_cents = 5_000;
    shrink.adj_reason = "要与实收对齐".to_string();
    let err = ctx
        .db
        .with_conn(|c| documents::update(c, &ctx.paths, &doc.id, &shrink))
        .expect_err("上限不得低于已核销");
    assert!(
        error_text(&err).contains("低于已核销"),
        "{}",
        error_text(&err)
    );
    assert!(adj_audits(&ctx).is_empty(), "被拒的调整不能留痕");
}

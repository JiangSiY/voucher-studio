//! P4-a：`documents::update_adj` —— 只改调整额的窄入口（挂账 #105）。
//!
//! 起因：核销台保存调整额时走的是 `document_update`（整份 `DocumentInput` 回传），
//! 前端把 23 个输入字段手抄了一遍；后端 `documents` 一加列而前端忘同步，保存调整额
//! 就会把新列写空。本文件断言窄入口的四条硬性质：
//! 1. 只改 `adj_cents` / `adj_reason`，其余 20+ 列逐列不变（`SELECT *` 逐列比对）；
//! 2. `adj_cents != 0` 而原因为空白 → 拒绝且一行都不写；
//! 3. 调整后上限低于已核销 → 拒绝并把上限/已核销一起报出来；
//! 4. 真改了才写 `logbook` 审计（文案含旧→新分/元、原因、旧→新上限）；
//!
//! 并锁住「`document_update` 的整体替换语义没被删」（两条路都能改 adj）。

mod common;

use common::*;
use voucher_core::services::documents::{self, Document, DocumentInput};
use voucher_core::services::{logbook, payments, settlements};
use voucher_core::CoreContext;

/// 一张**每个字段都填满**的应收单：窄入口若误写别的列，逐列比对立刻能抓到。
fn full_doc() -> DocumentInput {
    DocumentInput {
        direction: "receivable".to_string(),
        biz_type: "工商业安装款".to_string(),
        sub_type: None,
        doc_date: "2026-11-01".to_string(),
        due_date: Some("2026-12-01".to_string()),
        party_code: "01-001".to_string(),
        project_code: "GY-2026-001".to_string(),
        amount_cents: 100_000,
        adj_cents: 0,
        adj_reason: String::new(),
        invoice_no: "INV-2026-0001".to_string(),
        invoice_date: Some("2026-11-02".to_string()),
        ticket_type: "增值税专用发票".to_string(),
        quantity: Some(12.5),
        unit: "台".to_string(),
        material_name: "支架".to_string(),
        gl_voucher_no: "记-0007".to_string(),
        archive_status: "已归档".to_string(),
        archive_date: Some("2026-11-03".to_string()),
        archive_location: "档案室 A-3".to_string(),
        voucher_id: None,
        source_doc_ref: "SRC-2026-11-01-01".to_string(),
        note: "一期工程款（满字段）".to_string(),
        ledger_no: Some("TZ-0007".to_string()),
    }
}

fn payment_input(amount_cents: i64) -> payments::PaymentInput {
    payments::PaymentInput {
        direction: "in".to_string(),
        pay_date: "2026-11-05".to_string(),
        account: "对公账户".to_string(),
        amount_cents,
        party_code: "01-001".to_string(),
        project_code: "GY-2026-001".to_string(),
        ..Default::default()
    }
}

/// 除「调整额两列 + `updated_at`」外，`documents` 全部列的取值拼成一个字符串。
///
/// 用 `quote()` 让 NULL 也变成可比较的字面量（`NULL`），避免「NULL 与 NULL 比不等」的假红。
fn other_columns_digest(ctx: &CoreContext, id: &str) -> String {
    ctx.db
        .with_conn(|c| {
            let mut cols: Vec<String> = Vec::new();
            {
                let mut stmt = c.prepare("PRAGMA table_info(documents)")?;
                let rows = stmt.query_map([], |r| r.get::<_, String>(1))?;
                for name in rows {
                    let name = name?;
                    if name != "adj_cents" && name != "adj_reason" && name != "updated_at" {
                        cols.push(format!("quote({name})"));
                    }
                }
            }
            let sql = format!(
                "SELECT {} FROM documents WHERE id = ?1",
                cols.join(" || '|' || ")
            );
            let digest: String = c.query_row(&sql, rusqlite::params![id], |r| r.get(0))?;
            Ok(digest)
        })
        .expect("digest")
}

fn adj_of(ctx: &CoreContext, id: &str) -> (i64, String) {
    ctx.db
        .with_conn(|c| {
            let row = c.query_row(
                "SELECT adj_cents, adj_reason FROM documents WHERE id = ?1",
                rusqlite::params![id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )?;
            Ok(row)
        })
        .expect("adj")
}

/// 审计条目：`logbook.jsonl` 里带「调整额变更」的行。
fn adj_audits(ctx: &CoreContext) -> Vec<String> {
    logbook::tail(&ctx.paths, 50)
        .expect("tail logbook")
        .into_iter()
        .map(|v| v.to_string())
        .filter(|line| line.contains("调整额变更"))
        .collect()
}

fn create_full(ctx: &CoreContext) -> Document {
    ctx.db
        .with_conn(|c| documents::create(c, &full_doc()))
        .expect("create")
}

#[test]
fn only_adj_columns_change_and_every_other_column_stays() {
    let (_dir, ctx) = test_ctx();
    let doc = create_full(&ctx);
    let before = other_columns_digest(&ctx, &doc.id);

    let updated = ctx
        .db
        .with_conn(|c| {
            documents::update_adj(c, &ctx.paths, &doc.id, -20_000, "实收 1200 多于应收 1000")
        })
        .expect("update_adj");

    // 逐列比对：除调整额两列与 updated_at，一处都不能变
    let after = other_columns_digest(&ctx, &doc.id);
    assert_eq!(before, after, "窄入口不得改动调整额以外的任何列");

    // 只有目标两列变了
    assert_eq!(updated.adj_cents, -20_000);
    assert_eq!(updated.adj_reason, "实收 1200 多于应收 1000");
    assert_eq!(
        adj_of(&ctx, &doc.id),
        (-20_000, "实收 1200 多于应收 1000".to_string())
    );
    // 返回结构与库内一致（命令层直接把它给前端）
    assert_eq!(updated.amount_cents, 100_000);
    assert_eq!(updated.id, doc.id);
    assert_ne!(updated.updated_at, "", "updated_at 应被刷新");
}

#[test]
fn nonzero_adj_without_reason_is_rejected_and_writes_nothing() {
    let (_dir, ctx) = test_ctx();
    let doc = create_full(&ctx);
    let before = ctx
        .db
        .with_conn(|c| documents::get(c, &doc.id))
        .expect("get");

    let err = ctx
        .db
        .with_conn(|c| documents::update_adj(c, &ctx.paths, &doc.id, -20_000, "   "))
        .expect_err("空白原因必须被拒");
    let text = err.to_string();
    assert!(text.contains("调整额非 0 时必须写明原因"), "{text}");
    assert!(text.contains("差额 200.00 元"), "{text}");

    let after = ctx
        .db
        .with_conn(|c| documents::get(c, &doc.id))
        .expect("get");
    assert_eq!(after.adj_cents, before.adj_cents, "被拒时零写入");
    assert_eq!(after.adj_reason, before.adj_reason);
    assert_eq!(
        after.updated_at, before.updated_at,
        "被拒时连 updated_at 都不能动"
    );
    assert!(adj_audits(&ctx).is_empty(), "被拒的请求不应留审计");
}

#[test]
fn adj_that_pushes_limit_below_settled_is_rejected_with_numbers() {
    let (_dir, ctx) = test_ctx();
    let doc = create_full(&ctx);
    let payment = ctx
        .db
        .with_conn(|c| payments::create(c, &payment_input(60_000)))
        .expect("payment");
    ctx.db
        .with_conn(|c| settlements::settle(c, &doc.id, &payment.id, 60_000, "首款"))
        .expect("settle 600");

    // 上限 100000 − 50000 = 50000 < 已核销 60000 → 拒
    let err = ctx
        .db
        .with_conn(|c| documents::update_adj(c, &ctx.paths, &doc.id, 50_000, "抹零"))
        .expect_err("不得把上限压到已核销以下");
    let text = err.to_string();
    assert!(text.contains("低于已核销 60000 分"), "{text}");
    assert!(text.contains("调整后上限"), "{text}");
    assert!(text.contains("50000 分"), "{text}");
    assert_eq!(adj_of(&ctx, &doc.id).0, 0, "被拒后调整额保持 0");

    // 反向放开（adj = −200 元）是允许的：上限 1200 元 ≥ 已核销 600 元
    let ok = ctx
        .db
        .with_conn(|c| documents::update_adj(c, &ctx.paths, &doc.id, -20_000, "实收 1200"))
        .expect("放开额度应成功");
    assert_eq!(ok.adj_cents, -20_000);
    assert_eq!(ok.amount_cents - ok.adj_cents, 120_000);
}

#[test]
fn adj_change_writes_one_audit_with_old_and_new_values() {
    let (_dir, ctx) = test_ctx();
    let doc = create_full(&ctx);
    // 先由 0 → −200 元（产生第一条审计）
    ctx.db
        .with_conn(|c| {
            documents::update_adj(c, &ctx.paths, &doc.id, -20_000, "实收 1200 多于应收 1000")
        })
        .expect("first");
    // 再 −200 → −50 元（第二条审计）
    ctx.db
        .with_conn(|c| documents::update_adj(c, &ctx.paths, &doc.id, -5_000, "抹零 50 元"))
        .expect("second");

    let audits = adj_audits(&ctx);
    assert_eq!(audits.len(), 2, "两次真改动 = 两条审计：{audits:?}");
    let first = &audits[0];
    assert!(first.contains("调整额变更"), "{first}");
    assert!(first.contains("0 分（0.00 元"), "{first}");
    assert!(first.contains("-20000 分（-200.00 元"), "{first}");
    assert!(first.contains("实收 1200 多于应收 1000"), "{first}");
    assert!(
        first.contains("核销上限 100000 分（1000.00 元）"),
        "{first}"
    );
    assert!(first.contains("120000 分（1200.00 元）"), "{first}");

    let second = &audits[1];
    assert!(second.contains("-20000 分（-200.00 元"), "{second}");
    assert!(second.contains("-5000 分（-50.00 元"), "{second}");
    assert!(second.contains("抹零 50 元"), "{second}");

    // 同样的值再写一次：不是「真改动」，不产生新审计
    ctx.db
        .with_conn(|c| documents::update_adj(c, &ctx.paths, &doc.id, -5_000, "抹零 50 元"))
        .expect("noop");
    assert_eq!(adj_audits(&ctx).len(), 2, "值没变不应再记审计");
}

#[test]
fn whole_document_update_still_works_beside_the_narrow_entry() {
    let (_dir, ctx) = test_ctx();
    let doc = create_full(&ctx);

    // 窄入口：只给 id + 两个字段就够（不需要构造 DocumentInput）
    let narrow = ctx
        .db
        .with_conn(|c| documents::update_adj(c, &ctx.paths, &doc.id, -20_000, "窄入口"))
        .expect("narrow");
    assert_eq!(narrow.adj_cents, -20_000);

    // 整体替换语义未删：编辑器仍回传整份 DocumentInput 改别的字段
    let mut edit = full_doc();
    edit.note = "整体替换（改备注）".to_string();
    edit.adj_cents = -30_000;
    edit.adj_reason = "整体替换改调整额".to_string();
    let whole = ctx
        .db
        .with_conn(|c| documents::update(c, &ctx.paths, &doc.id, &edit))
        .expect("document_update 仍可用");
    assert_eq!(whole.note, "整体替换（改备注）");
    assert_eq!(whole.adj_cents, -30_000);
    assert_eq!(whole.adj_reason, "整体替换改调整额");
    // 两条路径都写审计（第三次改动：−200 → −300）
    assert_eq!(adj_audits(&ctx).len(), 2, "-20_000→-30_000 只算一条新审计");
}

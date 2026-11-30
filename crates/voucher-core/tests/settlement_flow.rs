//! P1 服务层验收（t2）：核销三表的**唯一计算入口**——建单、收付款、核销、反核销。
//!
//! 覆盖的是服务层自己的口径与写路径（表层约束、视图手算、种子、取号已在
//! `settlement_schema.rs` 里断言，这里不重复）：
//! 1. 验收①：应收 1000 元 + 收款 600/400 → 已结清，视图与 `documents::status` 同口径；
//! 2. 验收②：超额核销被拒，报出可核销余额，且一行都没落库（含「收付款一起核销」的原子性）；
//! 3. 验收③：反核销硬删后回到未结清，并在 `logbook.jsonl` 留下审计；
//! 4. 同一对单据+收付款重复核销 → 可读错误（不是 SQL UNIQUE 原文）；
//! 5. 白名单在服务层就拦住（方向 / 业务类型 / 库存子类型），不靠表上 CHECK；
//! 6. 「核销前必须有单据」与候选集方向映射；待抹零单据仍算未结清候选；
//! 7. 已有核销的单据改方向 / 把金额改到低于已核销都被拒。
//! 8. `adj_cents != 0` 时核销上限取「金额 − 调整」（与未结余额同向，挂账 #98）；
//!    调整额可正可负、不与收/付方向绑定，应收与应付 × 正/负四处都断言
//!    上限值、结清状态与拒绝余额。
//! 9. 款项侧额度（挂账 #100）：同一笔收付款的核销合计不得超过它自己的金额，
//!    600 元收款分给 A 之后给 B 只剩 0；撤销核销后额度恢复；付款侧文案对称；
//!    两边同时超时先报单据侧（顺序固定「先单据、后款项」）。

mod common;

use common::*;
use rusqlite::params;
use voucher_core::services::documents::{self, DocumentFilter, DocumentInput, Status};
use voucher_core::services::{logbook, payments, settlements};
use voucher_core::{CoreContext, CoreError};

fn doc_input(direction: &str, amount_cents: i64) -> DocumentInput {
    DocumentInput {
        direction: direction.to_string(),
        biz_type: "工商业安装款".to_string(),
        doc_date: "2026-11-01".to_string(),
        amount_cents,
        ..Default::default()
    }
}

fn receivable(amount_cents: i64) -> DocumentInput {
    let mut input = doc_input("receivable", amount_cents);
    input.party_code = "CUST-001".to_string();
    input.project_code = "GY-2026-001".to_string();
    input
}

fn payment_input(direction: &str, amount_cents: i64) -> payments::PaymentInput {
    payments::PaymentInput {
        direction: direction.to_string(),
        pay_date: "2026-11-02".to_string(),
        account: "对公账户".to_string(),
        amount_cents,
        party_code: "CUST-001".to_string(),
        project_code: "GY-2026-001".to_string(),
        ..Default::default()
    }
}

/// `payments` 一行的指纹：除 `original_no` 与 `updated_at` 外，每列都 `quote()` 拼起来。
///
/// 用 `quote()` 而不是 `CAST(... AS TEXT)`：它会区分 NULL 与空串（NULL → `NULL`、
/// 空串 → `''`），字段被悄悄改成另一种「空」也能一眼看出来。
fn payment_fingerprint(ctx: &CoreContext, id: &str) -> String {
    ctx.db
        .with_conn(|c| {
            Ok::<_, voucher_core::CoreError>(c.query_row(
                "SELECT quote(direction) || '|' || quote(pay_date) || '|' || quote(account) \
                       || '|' || quote(amount_cents) || '|' || quote(party_code) \
                       || '|' || quote(project_code) || '|' || quote(COALESCE(voucher_id, -1)) \
                       || '|' || quote(note) || '|' || quote(created_at) \
                       FROM payments WHERE id = ?1",
                params![id],
                |r| r.get::<_, String>(0),
            )?)
        })
        .expect("payments fingerprint")
}

/// 一行状态的服务层出口。
fn status_of(ctx: &CoreContext, id: &str) -> documents::DocumentStatus {
    ctx.db
        .with_conn(|c| documents::status(c, id))
        .expect("status")
}

/// 视图里的状态（只读 `v_document_status`，验证服务层写入能被视图看见）。
fn view_status(ctx: &CoreContext, id: &str) -> (i64, i64, String) {
    ctx.db
        .with_conn(|c| {
            Ok(c.query_row(
                "SELECT settled_cents, unsettled_cents, status_code
                   FROM v_document_status WHERE document_id = ?1",
                params![id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )?)
        })
        .expect("view")
}

fn error_text(err: &CoreError) -> String {
    err.to_string()
}

fn count(ctx: &CoreContext, table: &str) -> i64 {
    ctx.db
        .with_conn(|c| Ok(c.query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |r| r.get(0))?))
        .expect("count")
}

#[test]
fn two_payments_settle_receivable_and_view_agrees() {
    let (_dir, ctx) = test_ctx();
    let doc = ctx
        .db
        .with_conn(|c| documents::create(c, &receivable(100_000)))
        .expect("create doc");
    assert_eq!(doc.direction, "receivable");

    let first = ctx
        .db
        .with_conn(|c| payments::create(c, &payment_input("in", 60_000)))
        .expect("pay 600");
    let second = ctx
        .db
        .with_conn(|c| payments::create(c, &payment_input("in", 40_000)))
        .expect("pay 400");

    let mid = ctx
        .db
        .with_conn(|c| settlements::settle(c, &doc.id, &first.id, 60_000, "首款"))
        .expect("settle 600");
    assert_eq!(status_of(&ctx, &doc.id).status_code, "open");
    assert_eq!(status_of(&ctx, &doc.id).unsettled_cents, 40_000);

    ctx.db
        .with_conn(|c| settlements::settle(c, &doc.id, &second.id, 40_000, "尾款"))
        .expect("settle 400");

    let status = status_of(&ctx, &doc.id);
    assert_eq!(status.status, "已结清");
    assert_eq!(status.status_code, Status::Settled.code());
    assert_eq!(status.settled_cents, 100_000);
    assert_eq!(status.unsettled_cents, 0);

    // 视图（t1 交付）必须与服务层现算结果一致：服务层写进去的行，视图看得见。
    let (view_settled, view_unsettled, view_code) = view_status(&ctx, &doc.id);
    assert_eq!(view_settled, status.settled_cents);
    assert_eq!(view_unsettled, status.unsettled_cents);
    assert_eq!(view_code, status.status_code);

    // 收付款侧派生：一笔收付款被全额分配后 available = 0。
    let payments = ctx
        .db
        .with_conn(|c| payments::list(c, &payments::PaymentFilter::default()))
        .expect("list payments");
    assert_eq!(payments.len(), 2);
    assert!(payments.iter().all(|p| p.available_cents == 0));

    // 已结清的单据不再出现在核销候选里：此时「没有可核销单据」，按口径应拦下。
    let err = ctx
        .db
        .with_conn(|c| payments::require_documents_before_settle(c, "in"))
        .expect_err("全部结清后不该再有候选");
    assert!(
        error_text(&err).contains("核销前必须有单据"),
        "{}",
        error_text(&err)
    );
    let candidates = ctx
        .db
        .with_conn(|c| payments::settlement_candidates(c, "in", None, None))
        .expect("candidates");
    assert!(
        candidates.is_empty(),
        "已结清单据不该再推荐：{candidates:?}"
    );
    let history = ctx
        .db
        .with_conn(|c| settlements::by_document(c, &doc.id))
        .expect("by_document");
    assert_eq!(history.len(), 2);
    assert_eq!(history[0].payment_id, first.id);
    assert_eq!(history[1].amount_cents, 40_000);
    assert_eq!(mid.amount_cents, 60_000);
}

#[test]
fn over_settle_is_rejected_with_balance_and_writes_nothing() {
    let (_dir, ctx) = test_ctx();
    let doc = ctx
        .db
        .with_conn(|c| documents::create(c, &receivable(100_000)))
        .expect("doc");
    let pay = ctx
        .db
        .with_conn(|c| payments::create(c, &payment_input("in", 120_000)))
        .expect("pay");

    let err = ctx
        .db
        .with_conn(|c| settlements::settle(c, &doc.id, &pay.id, 120_000, ""))
        .expect_err("超额必须拒绝");
    let text = error_text(&err);
    assert!(text.contains("超额核销"), "{text}");
    assert!(
        text.contains("可核销余额 100000 分（1000.00 元）"),
        "{text}"
    );
    assert_eq!(count(&ctx, "settlements"), 0);
    assert_eq!(status_of(&ctx, &doc.id).unsettled_cents, 100_000);
}

#[test]
fn unsettle_deletes_row_returns_open_and_audits() {
    let (_dir, ctx) = test_ctx();
    let doc = ctx
        .db
        .with_conn(|c| documents::create(c, &receivable(100_000)))
        .expect("doc");
    let pay = ctx
        .db
        .with_conn(|c| payments::create(c, &payment_input("in", 100_000)))
        .expect("pay");
    let record = ctx
        .db
        .with_conn(|c| settlements::settle(c, &doc.id, &pay.id, 100_000, ""))
        .expect("settle");
    assert_eq!(status_of(&ctx, &doc.id).status_code, "settled");

    let after = ctx
        .db
        .with_conn(|c| settlements::unsettle(c, &ctx.paths, &record.id, "金额录错"))
        .expect("unsettle");
    assert_eq!(after.status, "未结清");
    assert_eq!(after.unsettled_cents, 100_000);
    assert_eq!(count(&ctx, "settlements"), 0);
    // 单据本身没被动过
    assert!(ctx
        .db
        .with_conn(|c| documents::find(c, &doc.id))
        .unwrap()
        .is_some());

    // 审计：logbook.jsonl 里要有「哪张单据 × 哪笔收付款 × 多少分 × 原因」
    let entries = logbook::tail(&ctx.paths, 10).expect("tail");
    let audit = entries
        .iter()
        .find(|e| e["kind"] == "settlement")
        .unwrap_or_else(|| panic!("没有审计记录：{entries:?}"));
    assert_eq!(audit["level"], "info");
    let message = audit["message"].as_str().unwrap();
    assert!(message.contains(&record.id), "{message}");
    assert!(message.contains(&doc.id), "{message}");
    assert!(message.contains(&pay.id), "{message}");
    assert!(message.contains("100000 分（1000.00 元）"), "{message}");
    assert!(message.contains("金额录错"), "{message}");
}

#[test]
fn duplicate_pair_is_rejected_readably() {
    let (_dir, ctx) = test_ctx();
    let doc = ctx
        .db
        .with_conn(|c| documents::create(c, &receivable(100_000)))
        .expect("doc");
    let pay = ctx
        .db
        .with_conn(|c| payments::create(c, &payment_input("in", 100_000)))
        .expect("pay");
    ctx.db
        .with_conn(|c| settlements::settle(c, &doc.id, &pay.id, 30_000, ""))
        .expect("first");

    let err = ctx
        .db
        .with_conn(|c| settlements::settle(c, &doc.id, &pay.id, 20_000, ""))
        .expect_err("重复必须拒绝");
    let text = error_text(&err);
    assert!(text.contains("已核销过"), "{text}");
    assert!(text.contains("反核销"), "{text}");
    assert!(!text.contains("UNIQUE"), "不该把 SQL 原文抛给用户：{text}");
    assert_eq!(count(&ctx, "settlements"), 1);
}

#[test]
fn whitelists_are_enforced_in_service_layer() {
    let (_dir, ctx) = test_ctx();

    // 方向白名单
    let err = ctx
        .db
        .with_conn(|c| documents::create(c, &doc_input("应收", 100)))
        .expect_err("方向必须英文枚举");
    assert!(
        error_text(&err).contains("未知的单据方向"),
        "{}",
        error_text(&err)
    );

    // 业务类型白名单
    let mut bad_biz = receivable(100);
    bad_biz.biz_type = "随便写".to_string();
    let err = ctx
        .db
        .with_conn(|c| documents::create(c, &bad_biz))
        .expect_err("业务类型必须白名单");
    let text = error_text(&err);
    assert!(text.contains("未知的业务类型"), "{text}");
    assert!(text.contains("工商业安装款"), "错误里要列出可用值：{text}");

    // 库存单必须填子类型，且子类型必须白名单
    let mut stock = doc_input("stock", 100);
    stock.biz_type = "材料".to_string();
    let err = ctx
        .db
        .with_conn(|c| documents::create(c, &stock))
        .expect_err("库存单缺子类型");
    assert!(
        error_text(&err).contains("库存子类型"),
        "{}",
        error_text(&err)
    );

    let mut stock = doc_input("stock", 100);
    stock.biz_type = "材料".to_string();
    stock.sub_type = Some("随便出库".to_string());
    let err = ctx
        .db
        .with_conn(|c| documents::create(c, &stock))
        .expect_err("子类型必须白名单");
    assert!(
        error_text(&err).contains("未知的库存子类型"),
        "{}",
        error_text(&err)
    );

    // 非库存单不许填子类型
    let mut receivable_with_sub = receivable(100);
    receivable_with_sub.sub_type = Some("领用出库".to_string());
    let err = ctx
        .db
        .with_conn(|c| documents::create(c, &receivable_with_sub))
        .expect_err("应收单不能带库存子类型");
    assert!(
        error_text(&err).contains("只有库存单"),
        "{}",
        error_text(&err)
    );

    // #93（2026-11-30 用户拍板「全部放开」）：金额符号不再拦，0 与负数都能建单
    let zero = ctx
        .db
        .with_conn(|c| documents::create(c, &receivable(0)))
        .expect("0 元单据允许（只做类型校验）");
    assert_eq!(zero.amount_cents, 0);
    let negative = ctx
        .db
        .with_conn(|c| documents::create(c, &receivable(-500)))
        .expect("负数（红字）单据允许");
    assert_eq!(negative.amount_cents, -500);

    // 合法的库存单能建
    let mut ok = doc_input("stock", 12_000);
    ok.biz_type = "材料".to_string();
    ok.sub_type = Some("采购入库".to_string());
    ok.material_name = "电缆".to_string();
    let stock_doc = ctx
        .db
        .with_conn(|c| documents::create(c, &ok))
        .expect("库存单");
    assert_eq!(stock_doc.sub_type.as_deref(), Some("采购入库"));

    // 收付款也有方向白名单与正金额
    let err = ctx
        .db
        .with_conn(|c| payments::create(c, &payment_input("收", 100)))
        .expect_err("收付款方向必须 in/out");
    assert!(
        error_text(&err).contains("未知的收付款方向"),
        "{}",
        error_text(&err)
    );
    let err = ctx
        .db
        .with_conn(|c| payments::create(c, &payment_input("in", 0)))
        .expect_err("收付款金额必须为正");
    assert!(
        error_text(&err).contains("收付款金额必须为正"),
        "{}",
        error_text(&err)
    );
}

#[test]
fn settlements_require_documents_and_candidates_follow_direction() {
    let (_dir, ctx) = test_ctx();

    // 一张单据都没有：收款方向直接拦下，并引导先建单据。
    let err = ctx
        .db
        .with_conn(|c| payments::require_documents_before_settle(c, "in"))
        .expect_err("无单据必须拦下");
    let text = error_text(&err);
    assert!(text.contains("核销前必须有单据"), "{text}");
    assert!(text.contains("应收"), "{text}");

    // 核销不存在的单据：同样报「核销前必须有单据」。
    let pay = ctx
        .db
        .with_conn(|c| payments::create(c, &payment_input("in", 100_000)))
        .expect("pay");
    let err = ctx
        .db
        .with_conn(|c| settlements::settle(c, "doc-不存在", &pay.id, 100, ""))
        .expect_err("单据不存在");
    assert!(
        error_text(&err).contains("核销前必须有单据"),
        "{}",
        error_text(&err)
    );

    // 方向映射：收款(in)只推荐应收单，付款(out)只推荐应付单。
    let ar = ctx
        .db
        .with_conn(|c| documents::create(c, &receivable(100_000)))
        .expect("ar");
    let mut ap_input = doc_input("payable", 80_000);
    ap_input.party_code = "SUP-001".to_string();
    let ap = ctx
        .db
        .with_conn(|c| documents::create(c, &ap_input))
        .expect("ap");

    let incoming = ctx
        .db
        .with_conn(|c| payments::settlement_candidates(c, "in", None, None))
        .expect("candidates in");
    assert_eq!(incoming.len(), 1);
    assert_eq!(incoming[0].document.id, ar.id);
    let outgoing = ctx
        .db
        .with_conn(|c| payments::settlement_candidates(c, "out", None, None))
        .expect("candidates out");
    assert_eq!(outgoing.len(), 1);
    assert_eq!(outgoing[0].document.id, ap.id);

    // 待抹零（余 200 分）仍算未结清候选：只差 2 元，允许再收或直接抹零。
    ctx.db
        .with_conn(|c| {
            let pay = payments::create(c, &payment_input("in", 99_800))?;
            settlements::settle(c, &ar.id, &pay.id, 99_800, "")
        })
        .expect("settle 998");
    let rounding = status_of(&ctx, &ar.id);
    assert_eq!(rounding.status, "待抹零");
    assert_eq!(rounding.unsettled_cents, 200);
    let still_open = ctx
        .db
        .with_conn(|c| payments::settlement_candidates(c, "in", Some("CUST-001"), None))
        .expect("candidates");
    assert_eq!(still_open.len(), 1, "待抹零单据应仍在候选里");
    let only_open = ctx
        .db
        .with_conn(|c| {
            documents::list(
                c,
                &DocumentFilter {
                    only_open: true,
                    ..Default::default()
                },
            )
        })
        .expect("list open");
    assert_eq!(only_open.len(), 2, "应收(待抹零) + 应付(未结清)");
}

#[test]
fn create_payment_with_allocations_is_atomic() {
    let (_dir, ctx) = test_ctx();
    let doc = ctx
        .db
        .with_conn(|c| documents::create(c, &receivable(100_000)))
        .expect("doc");

    // 失败路径：分配额超过单据可核销余额 → 整笔回滚，收付款不能留下半截。
    // （收付款 2000 元足够覆盖，拒绝原因只可能是「单据超额」这一条。）
    let err = ctx
        .db
        .with_conn(|c| {
            payments::create_with_settlements(
                c,
                &payment_input("in", 200_000),
                &[payments::AllocationInput {
                    document_id: doc.id.clone(),
                    amount_cents: 120_000,
                    note: String::new(),
                }],
            )
        })
        .expect_err("超额必须整体失败");
    assert!(
        error_text(&err).contains("超额核销"),
        "{}",
        error_text(&err)
    );
    assert_eq!(count(&ctx, "payments"), 0, "收付款必须随事务回滚");
    assert_eq!(count(&ctx, "settlements"), 0);
    assert_eq!(status_of(&ctx, &doc.id).unsettled_cents, 100_000);

    // 成功路径：一笔收款分给两张单据，available 精确为 0。
    let other = ctx
        .db
        .with_conn(|c| documents::create(c, &receivable(50_000)))
        .expect("doc2");
    let saved = ctx
        .db
        .with_conn(|c| {
            payments::create_with_settlements(
                c,
                &payment_input("in", 150_000),
                &[
                    payments::AllocationInput {
                        document_id: doc.id.clone(),
                        amount_cents: 100_000,
                        note: "全额".to_string(),
                    },
                    payments::AllocationInput {
                        document_id: other.id.clone(),
                        amount_cents: 50_000,
                        note: "全额".to_string(),
                    },
                ],
            )
        })
        .expect("复合录入");
    assert_eq!(saved.settlements.len(), 2);
    assert_eq!(status_of(&ctx, &doc.id).status_code, "settled");
    assert_eq!(status_of(&ctx, &other.id).status_code, "settled");
    let allocated = ctx
        .db
        .with_conn(|c| payments::allocated_cents(c, &saved.payment.id))
        .expect("allocated");
    assert_eq!(allocated, 150_000);
}

#[test]
fn settled_document_cannot_change_direction_or_shrink_below_settled() {
    let (_dir, ctx) = test_ctx();
    let doc = ctx
        .db
        .with_conn(|c| documents::create(c, &receivable(100_000)))
        .expect("doc");
    let pay = ctx
        .db
        .with_conn(|c| payments::create(c, &payment_input("in", 60_000)))
        .expect("pay");
    ctx.db
        .with_conn(|c| settlements::settle(c, &doc.id, &pay.id, 60_000, ""))
        .expect("settle");

    // 改方向：收付语义会错位，直接拒绝
    let mut flipped = receivable(100_000);
    flipped.direction = "payable".to_string();
    let err = ctx
        .db
        .with_conn(|c| documents::update(c, &ctx.paths, &doc.id, &flipped))
        .expect_err("有核销不能改方向");
    let text = error_text(&err);
    assert!(text.contains("不能改方向"), "{text}");
    assert!(text.contains("反核销"), "{text}");

    // 改金额到低于已核销：拒绝
    let err = ctx
        .db
        .with_conn(|c| documents::update(c, &ctx.paths, &doc.id, &receivable(50_000)))
        .expect_err("不能低于已核销");
    assert!(
        error_text(&err).contains("低于已核销"),
        "{}",
        error_text(&err)
    );

    // 合法改单：调高金额 + 记调整额，状态随之变化
    let mut raised = receivable(120_000);
    raised.adj_cents = -20_000;
    raised.adj_reason = "追加".to_string();
    ctx.db
        .with_conn(|c| documents::update(c, &ctx.paths, &doc.id, &raised))
        .expect("合法改单");
    let status = status_of(&ctx, &doc.id);
    assert_eq!(status.amount_cents, 120_000);
    assert_eq!(status.adj_cents, -20_000);
    assert_eq!(status.unsettled_cents, 120_000 + 20_000 - 60_000);
    assert_eq!(status.status_code, "open");
}

/// 调整额是业务约定（可正可负，不与收/付方向绑定）：上限一律「金额 − 调整」，
/// 结清判定与拒绝余额都按这个口径。
fn assert_adj_ceiling_case(direction: &str, adj_cents: i64) {
    let (_dir, ctx) = test_ctx();
    let pay_direction = if direction == "receivable" {
        "in"
    } else {
        "out"
    };
    let mut input = doc_input(direction, 100_000);
    input.biz_type = if direction == "payable" {
        "材料".to_string()
    } else {
        "工商业安装款".to_string()
    };
    input.party_code = "CUST-001".to_string();
    input.project_code = "GY-2026-001".to_string();
    input.adj_cents = adj_cents;
    input.adj_reason = "业务调整".to_string();
    let doc = ctx
        .db
        .with_conn(|c| documents::create(c, &input))
        .expect("doc");
    let ceiling = 100_000 - adj_cents;

    // ① 上限 = 金额 − 调整
    assert_eq!(
        ctx.db
            .with_conn(|c| settlements::settleable_cents(c, &doc.id))
            .expect("settleable"),
        ceiling,
        "方向 {direction}、调整 {adj_cents} 分的上限应为 {ceiling} 分"
    );

    // ② 核销到上限 → 未结 0、状态已结清
    let pay = ctx
        .db
        .with_conn(|c| payments::create(c, &payment_input(pay_direction, ceiling + 1_000)))
        .expect("pay");
    ctx.db
        .with_conn(|c| settlements::settle(c, &doc.id, &pay.id, ceiling, "结清"))
        .expect("settle ceiling");
    let status = status_of(&ctx, &doc.id);
    assert_eq!(status.status_code, "settled");
    assert_eq!(status.settled_cents, ceiling);
    assert_eq!(status.unsettled_cents, 0);
    assert_eq!(
        ctx.db
            .with_conn(|c| settlements::settleable_cents(c, &doc.id))
            .expect("settleable after"),
        0
    );

    // ③ 再多核销 1 分被拒，报出的可核销余额为 0
    let extra = ctx
        .db
        .with_conn(|c| payments::create(c, &payment_input(pay_direction, 1_000)))
        .expect("pay extra");
    let err = ctx
        .db
        .with_conn(|c| settlements::settle(c, &doc.id, &extra.id, 1, "多核销 1 分"))
        .expect_err("上限已用完，1 分也不能再核销");
    let text = error_text(&err);
    assert!(text.contains("超额核销"), "{text}");
    assert!(text.contains("可核销余额 0 分（0.00 元）"), "{text}");
    assert_eq!(count(&ctx, "settlements"), 1);
    assert_eq!(status_of(&ctx, &doc.id).unsettled_cents, 0);
}

#[test]
fn receivable_adj_positive_lowers_ceiling() {
    assert_adj_ceiling_case("receivable", 5_000);
}

#[test]
fn receivable_adj_negative_raises_ceiling() {
    assert_adj_ceiling_case("receivable", -5_000);
}

#[test]
fn payable_adj_positive_lowers_ceiling() {
    assert_adj_ceiling_case("payable", 5_000);
}

#[test]
fn payable_adj_negative_raises_ceiling() {
    assert_adj_ceiling_case("payable", -5_000);
}

#[test]
fn payment_side_blocks_over_allocation_and_recovers_on_unsettle() {
    let (_dir, ctx) = test_ctx();
    let doc_a = ctx
        .db
        .with_conn(|c| documents::create(c, &receivable(100_000)))
        .expect("doc a");
    let doc_b = ctx
        .db
        .with_conn(|c| documents::create(c, &receivable(100_000)))
        .expect("doc b");
    let pay = ctx
        .db
        .with_conn(|c| payments::create(c, &payment_input("in", 60_000)))
        .expect("pay");

    // 600 元收款先全额分配给 A：单据侧（A 还差 1000 元）不拦，款项侧刚好用完
    let first = ctx
        .db
        .with_conn(|c| settlements::settle(c, &doc_a.id, &pay.id, 60_000, "A 全额"))
        .expect("settle a");
    assert_eq!(
        ctx.db
            .with_conn(|c| payments::allocated_cents(c, &pay.id))
            .expect("allocated"),
        60_000
    );
    assert_eq!(
        ctx.db
            .with_conn(|c| settlements::payment_settleable_cents(c, &pay.id))
            .expect("payment settleable"),
        0
    );

    // 再给 B 核销 1 分：B 单据侧还有 1000 元，但这笔收款已经分不出 1 分了
    let err = ctx
        .db
        .with_conn(|c| settlements::settle(c, &doc_b.id, &pay.id, 1, "超分配"))
        .expect_err("款项侧已用完");
    let text = error_text(&err);
    assert!(
        text.contains("该笔收款剩余可核销 0 分（0.00 元）"),
        "{text}"
    );
    assert_eq!(count(&ctx, "settlements"), 1);

    // 撤销核销是硬删：款项侧额度随之恢复，同一笔收款可以改分给 B
    ctx.db
        .with_conn(|c| settlements::unsettle(c, &ctx.paths, &first.id, "改分配"))
        .expect("unsettle");
    assert_eq!(
        ctx.db
            .with_conn(|c| settlements::payment_settleable_cents(c, &pay.id))
            .expect("restored"),
        60_000
    );
    ctx.db
        .with_conn(|c| settlements::settle(c, &doc_b.id, &pay.id, 60_000, "改分配给 B"))
        .expect("settle b after unsettle");
    // B 只分到 600，仍差 400：额度恢复的是款项侧，不改单据侧欠款
    assert_eq!(status_of(&ctx, &doc_b.id).unsettled_cents, 40_000);
    assert_eq!(status_of(&ctx, &doc_b.id).status_code, "open");
    assert_eq!(status_of(&ctx, &doc_a.id).unsettled_cents, 100_000);
}

#[test]
fn payment_side_allows_split_allocation_until_zero() {
    let (_dir, ctx) = test_ctx();
    let doc_a = ctx
        .db
        .with_conn(|c| documents::create(c, &receivable(100_000)))
        .expect("doc a");
    let doc_b = ctx
        .db
        .with_conn(|c| documents::create(c, &receivable(100_000)))
        .expect("doc b");
    let pay = ctx
        .db
        .with_conn(|c| payments::create(c, &payment_input("in", 60_000)))
        .expect("pay");

    // 600 元分成 200 给 A、400 给 B：同一对单据+收付款只能核销一次，
    // 所以「分笔」是同一笔款分给不同单据，而不是同一对反复核销。
    ctx.db
        .with_conn(|c| settlements::settle(c, &doc_a.id, &pay.id, 20_000, "首笔 200"))
        .expect("settle 200");
    assert_eq!(
        ctx.db
            .with_conn(|c| settlements::payment_settleable_cents(c, &pay.id))
            .expect("after 200"),
        40_000
    );
    ctx.db
        .with_conn(|c| settlements::settle(c, &doc_b.id, &pay.id, 40_000, "次笔 400"))
        .expect("settle 400");
    assert_eq!(
        ctx.db
            .with_conn(|c| settlements::payment_settleable_cents(c, &pay.id))
            .expect("after 400"),
        0
    );

    // 换一张新单据、只挤 1 分：单据侧不拦（还差 1000 元），款项侧已为 0
    let doc_c = ctx
        .db
        .with_conn(|c| documents::create(c, &receivable(100_000)))
        .expect("doc c");
    let err = ctx
        .db
        .with_conn(|c| settlements::settle(c, &doc_c.id, &pay.id, 1, "再挤 1 分"))
        .expect_err("款项侧已用完");
    let text = error_text(&err);
    assert!(
        text.contains("该笔收款剩余可核销 0 分（0.00 元）"),
        "{text}"
    );
    assert_eq!(status_of(&ctx, &doc_a.id).unsettled_cents, 80_000);
    assert_eq!(status_of(&ctx, &doc_b.id).unsettled_cents, 60_000);
    assert_eq!(count(&ctx, "settlements"), 2);
}

#[test]
fn payment_side_payable_is_symmetric_and_document_side_reports_first() {
    let (_dir, ctx) = test_ctx();

    // 付款侧文案与收款侧对称
    let payable = ctx
        .db
        .with_conn(|c| documents::create(c, &doc_input("payable", 100_000)))
        .expect("payable doc");
    let out = ctx
        .db
        .with_conn(|c| payments::create(c, &payment_input("out", 50_000)))
        .expect("out pay");
    ctx.db
        .with_conn(|c| settlements::settle(c, &payable.id, &out.id, 50_000, "付清"))
        .expect("settle payable");
    let another = ctx
        .db
        .with_conn(|c| documents::create(c, &doc_input("payable", 100_000)))
        .expect("payable doc 2");
    let err = ctx
        .db
        .with_conn(|c| settlements::settle(c, &another.id, &out.id, 1, "超分配"))
        .expect_err("付款侧已用完");
    let text = error_text(&err);
    assert!(
        text.contains("该笔付款剩余可核销 0 分（0.00 元）"),
        "{text}"
    );

    // 单据侧与款项侧同时超：先报单据侧（顺序固定，不随 SQL 变化）
    let small = ctx
        .db
        .with_conn(|c| documents::create(c, &receivable(10_000)))
        .expect("small doc");
    let small_pay = ctx
        .db
        .with_conn(|c| payments::create(c, &payment_input("in", 5_000)))
        .expect("small pay");
    let err = ctx
        .db
        .with_conn(|c| settlements::settle(c, &small.id, &small_pay.id, 20_000, "两边都超"))
        .expect_err("两边都超");
    let text = error_text(&err);
    assert!(text.contains("超额核销"), "应先报单据侧：{text}");
    assert!(!text.contains("该笔收款"), "不应先报款项侧：{text}");
    assert_eq!(count(&ctx, "settlements"), 1);
}

/// 直插一张凭证（`documents.voucher_id` 有外键，测试里必须真有这几行）。
fn insert_voucher(ctx: &CoreContext, voucher_no: &str) -> i64 {
    ctx.db
        .with_conn(|conn| {
            conn.execute(
                "INSERT INTO vouchers (voucher_no, voucher_date, description, created_at, updated_at) \
                 VALUES (?1, ?2, ?3, ?4, ?5)",
                params![
                    voucher_no,
                    "2026-11-01",
                    "批量状态测试",
                    "2026-11-01T00:00:00Z",
                    "2026-11-01T00:00:00Z"
                ],
            )?;
            Ok(conn.last_insert_rowid())
        })
        .expect("插入凭证失败")
}

/// 给一张凭证挂一张应收单（1000 元），返回单据 id。
fn doc_on_voucher(ctx: &CoreContext, voucher_id: i64) -> String {
    let mut input = receivable(100_000);
    input.voucher_id = Some(voucher_id);
    ctx.db
        .with_conn(|c| documents::create(c, &input))
        .expect("建单")
        .id
}

/// #110 回归：一次批量取 520 张凭证的状态，第 511 张之后不得被截断。
#[test]
fn bulk_status_reads_beyond_500_vouchers_without_truncation() {
    let (_dir, ctx) = test_ctx();
    let mut vouchers = Vec::new();
    let mut docs = Vec::new();
    for i in 1..=520 {
        let vid = insert_voucher(&ctx, &format!("PZ-BULK-{i:04}"));
        vouchers.push(vid);
        docs.push(doc_on_voucher(&ctx, vid));
    }
    // 把最后两张结清：如果批量接口有 500 行截断，它们会显示成「无单据」。
    let pay = ctx
        .db
        .with_conn(|c| payments::create(c, &payment_input("in", 200_000)))
        .expect("pay");
    for doc_id in &docs[518..] {
        ctx.db
            .with_conn(|c| settlements::settle(c, doc_id, &pay.id, 100_000, "批量最后一页"))
            .expect("settle");
    }

    let map = ctx
        .db
        .with_conn(|c| documents::status_by_vouchers(c, &vouchers))
        .expect("bulk status");

    assert_eq!(map.len(), 520, "520 张凭证都应查回状态，不得截断");
    for vid in &vouchers[..518] {
        let st = map.get(vid).expect("前 518 张都应有单据");
        assert_eq!(st.status_code, "open", "凭证 {vid} 应为未结清");
        assert_eq!(st.unsettled_cents, 100_000);
    }
    for vid in &vouchers[518..] {
        let st = map
            .get(vid)
            .expect("第 519/520 张也必须有状态（#110 回归点）");
        assert_eq!(st.status_code, "settled", "凭证 {vid} 应为已结清：{st:?}");
        assert_eq!(st.unsettled_cents, 0);
        assert_eq!(st.settled_cents, 100_000);
        assert_eq!(st.status, "已结清");
    }
    // 与单张出口同口径（服务层只有一个算式）。
    let single = status_of(&ctx, &docs[519]);
    let bulk = map.get(&vouchers[519]).expect("最后一页");
    assert_eq!(single.status_code, bulk.status_code);
    assert_eq!(single.unsettled_cents, bulk.unsettled_cents);
}

/// 空入参**不发 SQL**：在一个空库上调用也必须直接返回空 map。
#[test]
fn bulk_status_empty_input_skips_sql() {
    let empty = rusqlite::Connection::open_in_memory().expect("memory db");
    let map = documents::status_by_vouchers(&empty, &[]).expect("空入参必须不发 SQL");
    assert!(map.is_empty());
    // 反证：同一空库上给一个 id 就会因为没有 documents 表而报错，说明上面那次真没查库。
    assert!(
        documents::status_by_vouchers(&empty, &[1]).is_err(),
        "非空入参应真的查库（空库没有 documents 表，必然报错）"
    );
}

/// 超过上限明确报错（不静默截断）；重复 id 只查一次。
#[test]
fn bulk_status_rejects_over_limit_and_dedupes() {
    let (_dir, ctx) = test_ctx();
    let too_many: Vec<i64> = (1..=1001).collect();
    let err = ctx
        .db
        .with_conn(|c| documents::status_by_vouchers(c, &too_many))
        .expect_err("超过 1000 张必须报错");
    let text = error_text(&err);
    assert!(
        text.contains("一次最多查询 1000 张凭证"),
        "文案应说明上限：{text}"
    );
    assert!(text.contains("请分批调用"), "文案应给出办法：{text}");

    let a = insert_voucher(&ctx, "PZ-DUP-A");
    let b = insert_voucher(&ctx, "PZ-DUP-B");
    doc_on_voucher(&ctx, a);
    doc_on_voucher(&ctx, b);
    let map = ctx
        .db
        .with_conn(|c| documents::status_by_vouchers(c, &[a, a, b, 99_999]))
        .expect("bulk");
    assert_eq!(
        map.len(),
        2,
        "重复 id 只留一条，未挂单据的凭证不出现在 map 里"
    );
    assert!(map.contains_key(&a) && map.contains_key(&b));
    assert!(!map.contains_key(&99_999));
}

// ---------------------------------------------------------------------------
// P5-a：资金流水补「原单号」（2026-11-27 用户拍板：软件侧先补全、台账侧不动）
// ---------------------------------------------------------------------------

/// 幂等加列：重复 `schema::init` 不报错，列只加一次，`SCHEMA_VERSION` 仍是 4。
///
/// bump 版本会触发「v<4 清库」分支，把用户的库清空——这是本用例真正守的东西。
#[test]
fn original_no_column_is_idempotent_and_schema_version_stays_4() {
    let (_dir, ctx) = test_ctx();
    ctx.db
        .with_conn(voucher_core::db::schema::init)
        .expect("重复 schema::init 应幂等（has_column 探测后再加列）");

    let (columns, version) = ctx
        .db
        .with_conn(|c| {
            let mut stmt =
                c.prepare("SELECT name FROM pragma_table_info('payments') ORDER BY cid")?;
            let names = stmt
                .query_map([], |r| r.get::<_, String>(0))?
                .collect::<std::result::Result<Vec<_>, _>>()?;
            let version: i64 = c.query_row("PRAGMA user_version", [], |r| r.get(0))?;
            Ok::<_, voucher_core::CoreError>((names, version))
        })
        .expect("pragma_table_info");

    assert_eq!(
        version,
        voucher_core::db::schema::SCHEMA_VERSION,
        "库版本应与常量一致"
    );
    assert_eq!(version, 4, "P5-a 只加列，bump 版本会触发清库分支");
    assert_eq!(
        columns.last().map(String::as_str),
        Some("original_no"),
        "P5-a 的 `original_no` 仍是末列（P6 的 `ledger_seq` 排在它前面）：{columns:?}"
    );
    // P6 地基又加了一列 `ledger_seq`（台账「4 资金流水」流水序号），12 → 13。
    assert_eq!(columns.len(), 13, "payments 应为 13 列：{columns:?}");
}

/// 建单带原单号能回读；没填的落 NULL（不是空串）。
#[test]
fn payment_original_no_round_trips_and_absent_stays_null() {
    let (_dir, ctx) = test_ctx();

    let mut input = payment_input("in", 60_000);
    input.original_no = Some("  原-sd-001  ".to_string());
    let created = ctx
        .db
        .with_conn(|c| payments::create(c, &input))
        .expect("create with original_no");
    assert_eq!(
        created.original_no.as_deref(),
        Some("原-sd-001"),
        "首尾空白应去掉"
    );

    let plain = ctx
        .db
        .with_conn(|c| payments::create(c, &payment_input("in", 5_000)))
        .expect("create without original_no");
    assert_eq!(plain.original_no, None);

    let stored: Option<String> = ctx
        .db
        .with_conn(|c| {
            Ok::<_, voucher_core::CoreError>(c.query_row(
                "SELECT original_no FROM payments WHERE id = ?1",
                params![plain.id],
                |r| r.get(0),
            )?)
        })
        .expect("read raw original_no");
    assert_eq!(stored, None, "没填原单号，库里应是 NULL 而不是空串");

    let listed = ctx
        .db
        .with_conn(|c| payments::list(c, &payments::PaymentFilter::default()))
        .expect("list");
    assert_eq!(listed.len(), 2);
    let row = |id: &str| {
        listed
            .iter()
            .find(|v| v.payment.id == id)
            .cloned()
            .expect("listed row")
    };
    assert_eq!(
        row(&created.id).payment.original_no.as_deref(),
        Some("原-sd-001")
    );
    assert_eq!(row(&plain.id).payment.original_no, None);
}

/// 给已存在的一笔只改原单号，金额/方向/凭证关联/备注/创建时间一个都不许动。
#[test]
fn setting_only_original_no_keeps_other_columns_untouched() {
    let (_dir, ctx) = test_ctx();
    let voucher_id = insert_voucher(&ctx, "PZ-P5A-0001");

    let mut input = payment_input("out", 88_800);
    input.voucher_id = Some(voucher_id);
    input.note = "付供应商首款".to_string();
    let created = ctx
        .db
        .with_conn(|c| payments::create(c, &input))
        .expect("create");
    let before = payment_fingerprint(&ctx, &created.id);

    let updated = ctx
        .db
        .with_conn(|c| payments::update_original_no(c, &created.id, Some("YSD-2026-0007")))
        .expect("set original_no");
    assert_eq!(updated.original_no.as_deref(), Some("YSD-2026-0007"));
    assert_eq!(updated.amount_cents, 88_800);
    assert_eq!(updated.direction, "out");
    assert_eq!(updated.voucher_id, Some(voucher_id));
    assert_eq!(
        payment_fingerprint(&ctx, &created.id),
        before,
        "只改原单号：其余列（quote() 逐列比对）必须一字不变"
    );

    // None = 不改：沿用旧值，不回退成 NULL。
    let same = ctx
        .db
        .with_conn(|c| payments::update_original_no(c, &created.id, None))
        .expect("None is a no-op");
    assert_eq!(same.original_no.as_deref(), Some("YSD-2026-0007"));

    // 空白 = 清空为 NULL（与建单的归一规则一致）。
    let cleared = ctx
        .db
        .with_conn(|c| payments::update_original_no(c, &created.id, Some("   ")))
        .expect("blank clears");
    assert_eq!(cleared.original_no, None);
    assert_eq!(payment_fingerprint(&ctx, &created.id), before);
}

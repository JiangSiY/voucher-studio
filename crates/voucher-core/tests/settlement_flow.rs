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
//!    折让（adj>0）压低下限、加价（adj<0）抬高上限，拒绝信息里的余额同口径。

mod common;

use common::*;
use rusqlite::params;
use voucher_core::services::documents::{self, DocumentFilter, DocumentInput, Status};
use voucher_core::services::{logbook, payments, settlements};
use voucher_core::{CoreContext, CoreError};

fn doc_input(direction: &str, amount_cents: i64) -> DocumentInput {
    DocumentInput {
        direction: direction.to_string(),
        biz_type: "工程款".to_string(),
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
    assert!(text.contains("工程款"), "错误里要列出可用值：{text}");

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

    // 金额恒正
    let err = ctx
        .db
        .with_conn(|c| documents::create(c, &receivable(0)))
        .expect_err("金额必须为正");
    assert!(
        error_text(&err).contains("单据金额必须为正"),
        "{}",
        error_text(&err)
    );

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
        .with_conn(|c| documents::update(c, &doc.id, &flipped))
        .expect_err("有核销不能改方向");
    let text = error_text(&err);
    assert!(text.contains("不能改方向"), "{text}");
    assert!(text.contains("反核销"), "{text}");

    // 改金额到低于已核销：拒绝
    let err = ctx
        .db
        .with_conn(|c| documents::update(c, &doc.id, &receivable(50_000)))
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
        .with_conn(|c| documents::update(c, &doc.id, &raised))
        .expect("合法改单");
    let status = status_of(&ctx, &doc.id);
    assert_eq!(status.amount_cents, 120_000);
    assert_eq!(status.adj_cents, -20_000);
    assert_eq!(status.unsettled_cents, 120_000 + 20_000 - 60_000);
    assert_eq!(status.status_code, "open");
}

#[test]
fn adj_discount_lowers_ceiling_and_rejection_reports_zero_balance() {
    let (_dir, ctx) = test_ctx();
    // 金额 1000 元、折让 50 元 → 可核销上限 950 元；若按「金额 + 调整」会错成 1050 元。
    let mut input = receivable(100_000);
    input.adj_cents = 5_000;
    input.adj_reason = "折让".to_string();
    let doc = ctx
        .db
        .with_conn(|c| documents::create(c, &input))
        .expect("doc");
    let first = ctx
        .db
        .with_conn(|c| payments::create(c, &payment_input("in", 100_000)))
        .expect("pay 1000");

    let settleable = ctx
        .db
        .with_conn(|c| settlements::settleable_cents(c, &doc.id))
        .expect("settleable");
    assert_eq!(settleable, 95_000);

    // 950 元刚好用完上限 → 已结清；再核销 1 分必须被拒，且余额报 0。
    ctx.db
        .with_conn(|c| settlements::settle(c, &doc.id, &first.id, 95_000, "折让后全额"))
        .expect("settle 950");
    let status = status_of(&ctx, &doc.id);
    assert_eq!(status.status_code, "settled");
    assert_eq!(status.settled_cents, 95_000);
    assert_eq!(status.unsettled_cents, 0);
    assert_eq!(
        ctx.db
            .with_conn(|c| settlements::settleable_cents(c, &doc.id))
            .expect("settleable after"),
        0
    );

    let second = ctx
        .db
        .with_conn(|c| payments::create(c, &payment_input("in", 1_000)))
        .expect("pay 10");
    let err = ctx
        .db
        .with_conn(|c| settlements::settle(c, &doc.id, &second.id, 1, "多收 1 分"))
        .expect_err("上限已用完，1 分也不能再核销");
    let text = error_text(&err);
    assert!(text.contains("超额核销"), "{text}");
    assert!(text.contains("可核销余额 0 分（0.00 元）"), "{text}");
    assert_eq!(count(&ctx, "settlements"), 1);
    assert_eq!(status_of(&ctx, &doc.id).unsettled_cents, 0);
}

#[test]
fn adj_surcharge_raises_ceiling_to_amount_plus_adjustment() {
    let (_dir, ctx) = test_ctx();
    // 金额 1000 元、加价 50 元 → 可核销上限 1050 元，未结 = 金额 − 调整 − 已核销。
    let mut input = receivable(100_000);
    input.adj_cents = -5_000;
    input.adj_reason = "加价".to_string();
    let doc = ctx
        .db
        .with_conn(|c| documents::create(c, &input))
        .expect("doc");
    assert_eq!(
        ctx.db
            .with_conn(|c| settlements::settleable_cents(c, &doc.id))
            .expect("settleable"),
        105_000
    );

    let first = ctx
        .db
        .with_conn(|c| payments::create(c, &payment_input("in", 200_000)))
        .expect("pay");
    ctx.db
        .with_conn(|c| settlements::settle(c, &doc.id, &first.id, 100_000, "本金"))
        .expect("settle 1000");
    let status = status_of(&ctx, &doc.id);
    assert_eq!(status.unsettled_cents, 5_000);
    assert_eq!(status.status_code, "open");

    // 余下 50 元仍可核销（另一笔收付款），用完才结清。
    let second = ctx
        .db
        .with_conn(|c| payments::create(c, &payment_input("in", 5_000)))
        .expect("pay surcharge");
    ctx.db
        .with_conn(|c| settlements::settle(c, &doc.id, &second.id, 5_000, "加价"))
        .expect("settle 50");
    assert_eq!(status_of(&ctx, &doc.id).status_code, "settled");
    assert_eq!(status_of(&ctx, &doc.id).unsettled_cents, 0);

    // 反向确认：另一张同金额加价单据可以一次核销 1050 元，但 1051 元会被上限拦住。
    let other = ctx
        .db
        .with_conn(|c| documents::create(c, &input))
        .expect("doc2");
    let third = ctx
        .db
        .with_conn(|c| payments::create(c, &payment_input("in", 105_100)))
        .expect("pay 1051");
    ctx.db
        .with_conn(|c| settlements::settle(c, &other.id, &third.id, 105_000, "全额"))
        .expect("settle 1050");
    assert_eq!(status_of(&ctx, &other.id).unsettled_cents, 0);

    let over = ctx
        .db
        .with_conn(|c| documents::create(c, &input))
        .expect("doc3");
    let fourth = ctx
        .db
        .with_conn(|c| payments::create(c, &payment_input("in", 105_100)))
        .expect("pay again");
    let err = ctx
        .db
        .with_conn(|c| settlements::settle(c, &over.id, &fourth.id, 105_100, "越界 1 分"))
        .expect_err("超过 1050 元上限");
    let text = error_text(&err);
    assert!(text.contains("超额核销"), "{text}");
    assert!(
        text.contains("可核销余额 105000 分（1050.00 元）"),
        "{text}"
    );
}

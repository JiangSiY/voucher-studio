//! P2 聚合视图服务验收（计划 §5 的 A1–A12 + #102 voucher_id 过滤）
//!
//! 断言口径：金额一律整数分；视图与服务层必须同源（A7），服务层不重算余额。

mod common;

use common::test_ctx;
use voucher_core::services::{aggregate, documents, payments, settlements};
use voucher_core::CoreError;

const PARTY: &str = "01-001";
const PROJECT: &str = "GY-2026-001";
const STATION: &str = "ZC-2026-001";

fn doc_input(
    direction: &str,
    biz_type: &str,
    party_code: &str,
    project_code: &str,
    amount_cents: i64,
    adj_cents: i64,
) -> documents::DocumentInput {
    documents::DocumentInput {
        direction: direction.to_string(),
        biz_type: biz_type.to_string(),
        doc_date: "2026-11-10".to_string(),
        party_code: party_code.to_string(),
        project_code: project_code.to_string(),
        amount_cents,
        adj_cents,
        adj_reason: if adj_cents == 0 {
            String::new()
        } else {
            "验收用例调整".to_string()
        },
        ..Default::default()
    }
}

fn new_doc(
    ctx: &voucher_core::CoreContext,
    direction: &str,
    biz_type: &str,
    party_code: &str,
    project_code: &str,
    amount_cents: i64,
    adj_cents: i64,
) -> String {
    ctx.db
        .with_conn(|conn| {
            documents::create(
                conn,
                &doc_input(
                    direction,
                    biz_type,
                    party_code,
                    project_code,
                    amount_cents,
                    adj_cents,
                ),
            )
        })
        .expect("建单")
        .id
}

fn new_pay(
    ctx: &voucher_core::CoreContext,
    direction: &str,
    amount_cents: i64,
    project_code: &str,
    voucher_id: Option<i64>,
) -> String {
    ctx.db
        .with_conn(|conn| {
            payments::create(
                conn,
                &payments::PaymentInput {
                    direction: direction.to_string(),
                    pay_date: "2026-11-20".to_string(),
                    account: "工商银行".to_string(),
                    amount_cents,
                    party_code: PARTY.to_string(),
                    project_code: project_code.to_string(),
                    voucher_id,
                    note: String::new(),
                    original_no: None,
                    ledger_seq: None,
                },
            )
        })
        .expect("录款")
        .id
}

fn settle(ctx: &voucher_core::CoreContext, doc: &str, pay: &str, cents: i64) -> String {
    ctx.db
        .with_conn(|conn| settlements::settle(conn, doc, pay, cents, "验收核销"))
        .expect("核销")
        .id
}

/// 直插一张最小凭证（关联凭证必须有 FK 目标；凭证 26 列里只有这几列 NOT NULL）
fn new_voucher(ctx: &voucher_core::CoreContext) -> i64 {
    ctx.db
        .with_conn(|conn| {
            let n = conn
                .query_row("SELECT COUNT(*) FROM vouchers", [], |r| r.get::<_, i64>(0))
                .map_err(CoreError::from)?;
            conn.execute(
                "INSERT INTO vouchers (voucher_no, voucher_date, description, counterparty, status, tags, note, created_at, updated_at)
                 VALUES (?1, '2026-11-10', '验收凭证', '', 'draft', '[]', '', '2026-11-10T00:00:00Z', '2026-11-10T00:00:00Z')",
                rusqlite::params![format!("P2-T24-{n}")],
            )
            .map_err(CoreError::from)?;
            Ok(conn.last_insert_rowid())
        })
        .expect("建凭证")
}

fn arap_row(ctx: &voucher_core::CoreContext, party: &str) -> aggregate::ArapRow {
    ctx.db
        .with_conn(|conn| {
            aggregate::counterparty_arap(
                conn,
                &aggregate::ArapFilter {
                    party_code: Some(party.to_string()),
                    ..Default::default()
                },
            )
        })
        .expect("往来聚合")
        .into_iter()
        .next()
        .expect("应有该往来对象")
}

fn pl_row(ctx: &voucher_core::CoreContext, project: &str) -> aggregate::PlRow {
    ctx.db
        .with_conn(|conn| {
            aggregate::project_pl(
                conn,
                &aggregate::PlFilter {
                    only_with_activity: true,
                    ..Default::default()
                },
            )
        })
        .expect("项目聚合")
        .into_iter()
        .find(|r| r.project_code == project)
        .expect("应有该项目")
}

fn station_row(ctx: &voucher_core::CoreContext, project: &str) -> aggregate::StationRow {
    ctx.db
        .with_conn(|conn| {
            aggregate::station_cash(
                conn,
                &aggregate::StationFilter {
                    only_with_activity: true,
                    ..Default::default()
                },
            )
        })
        .expect("电站聚合")
        .into_iter()
        .find(|r| r.project_code == project)
        .expect("应有该电站")
}

// A1 全额核销：应收 100000，收款 60000 + 40000 → 已结清，视图与合计一致
#[test]
fn a1_full_settlement_view_agrees() {
    let (_dir, ctx) = test_ctx();
    let doc = new_doc(
        &ctx,
        "receivable",
        "工商业安装款",
        PARTY,
        PROJECT,
        100_000,
        0,
    );
    let p1 = new_pay(&ctx, "in", 60_000, PROJECT, None);
    let p2 = new_pay(&ctx, "in", 40_000, PROJECT, None);
    settle(&ctx, &doc, &p1, 60_000);
    settle(&ctx, &doc, &p2, 40_000);

    let status = ctx
        .db
        .with_conn(|conn| documents::status(conn, &doc))
        .expect("状态");
    assert_eq!(status.status_code, "settled");
    assert_eq!(status.unsettled_cents, 0);

    let row = arap_row(&ctx, PARTY);
    assert_eq!(row.receivable_cents, 100_000);
    assert_eq!(row.received_cents, 100_000);
    assert_eq!(row.receivable_unsettled_cents, 0);
    assert_eq!(row.receivable_docs, 1);
    assert_eq!(row.receivable_open_docs, 0);
    assert_eq!(row.net_unsettled_cents, 0);

    let totals = ctx.db.with_conn(aggregate::totals).expect("合计");
    assert_eq!(totals.receivable_unsettled_cents, 0);
}

// A2 部分核销：未结 = 70000，未结张数 1
#[test]
fn a2_partial_settlement_keeps_unsettled() {
    let (_dir, ctx) = test_ctx();
    let doc = new_doc(
        &ctx,
        "receivable",
        "工商业安装款",
        PARTY,
        PROJECT,
        100_000,
        0,
    );
    let pay = new_pay(&ctx, "in", 30_000, PROJECT, None);
    settle(&ctx, &doc, &pay, 30_000);

    let row = arap_row(&ctx, PARTY);
    assert_eq!(row.receivable_unsettled_cents, 70_000);
    assert_eq!(row.receivable_open_docs, 1);
    assert_eq!(row.received_cents, 30_000);
}

// A3 超额被拒：服务层拒绝，视图余额不动
#[test]
fn a3_over_settle_rejected_and_view_unchanged() {
    let (_dir, ctx) = test_ctx();
    let doc = new_doc(
        &ctx,
        "receivable",
        "工商业安装款",
        PARTY,
        PROJECT,
        100_000,
        0,
    );
    let pay = new_pay(&ctx, "in", 120_000, PROJECT, None);
    let err = ctx
        .db
        .with_conn(|conn| settlements::settle(conn, &doc, &pay, 120_000, "超额"))
        .expect_err("超额必须被拒");
    let text = err.to_string();
    assert!(text.contains("超额核销"), "{text}");
    assert!(
        text.contains("可核销余额 100000 分（1000.00 元）"),
        "{text}"
    );

    let row = arap_row(&ctx, PARTY);
    assert_eq!(row.receivable_unsettled_cents, 100_000);
    assert_eq!(row.received_cents, 0);
}

// A4 抹零：未结 200 分 → rounding，视图仍计 200
#[test]
fn a4_rounding_tolerance_keeps_200_cents() {
    let (_dir, ctx) = test_ctx();
    let doc = new_doc(
        &ctx,
        "receivable",
        "工商业安装款",
        PARTY,
        PROJECT,
        100_000,
        0,
    );
    let pay = new_pay(&ctx, "in", 99_800, PROJECT, None);
    settle(&ctx, &doc, &pay, 99_800);

    let status = ctx
        .db
        .with_conn(|conn| documents::status(conn, &doc))
        .expect("状态");
    assert_eq!(status.status_code, "rounding");
    assert_eq!(status.unsettled_cents, 200);

    let row = arap_row(&ctx, PARTY);
    assert_eq!(row.receivable_unsettled_cents, 200);
    assert_eq!(row.receivable_open_docs, 1);
}

// A5 多收负值：核销合计超过「金额 − 调整」时 unsettled 为负（多收待处理），视图同步为负。
// 服务层双向拒绝超额，故用直插 settlements 模拟历史/导入数据（视图是口径契约，必须扛住）。
#[test]
fn a5_overpaid_negative_unsettled_flows_to_view() {
    let (_dir, ctx) = test_ctx();
    let doc = new_doc(
        &ctx,
        "receivable",
        "工商业安装款",
        PARTY,
        PROJECT,
        100_000,
        0,
    );
    let pay = new_pay(&ctx, "in", 100_000, PROJECT, None);
    let extra = new_pay(&ctx, "in", 20_000, PROJECT, None);
    settle(&ctx, &doc, &pay, 100_000);
    ctx.db
        .with_conn(|conn| {
            conn.execute(
                "INSERT INTO settlements (id, document_id, payment_id, amount_cents, settled_at, note)
                 VALUES ('set-legacy-over', ?1, ?2, 20000, '2026-11-21', '历史多收')",
                rusqlite::params![doc, extra],
            )
            .map(|_| ())
            .map_err(CoreError::from)
        })
        .expect("直插历史多收核销");

    let status = ctx
        .db
        .with_conn(|conn| documents::status(conn, &doc))
        .expect("状态");
    assert_eq!(status.status_code, "overpaid");
    assert_eq!(status.unsettled_cents, -20_000);

    let row = arap_row(&ctx, PARTY);
    assert_eq!(row.receivable_unsettled_cents, -20_000);
    assert_eq!(row.net_unsettled_cents, -20_000);
}

// A6 期间发生额：窗口内才有本期已收，余额不随窗口变
#[test]
fn a6_period_occurrences() {
    let (_dir, ctx) = test_ctx();
    let doc = new_doc(
        &ctx,
        "receivable",
        "工商业安装款",
        PARTY,
        PROJECT,
        100_000,
        0,
    );
    let pay = new_pay(&ctx, "in", 40_000, PROJECT, None);
    settle(&ctx, &doc, &pay, 40_000);

    let window = ctx
        .db
        .with_conn(|conn| {
            aggregate::counterparty_arap(
                conn,
                &aggregate::ArapFilter {
                    period: aggregate::Period {
                        from: Some("2026-11".into()),
                        to: Some("2026-11".into()),
                    },
                    party_code: Some(PARTY.to_string()),
                    ..Default::default()
                },
            )
        })
        .expect("带期间聚合");
    let row = window.first().expect("应有一行");
    assert_eq!(row.period_receivable_cents, 100_000);
    assert_eq!(row.period_received_cents, 40_000);
    assert_eq!(row.receivable_unsettled_cents, 60_000);

    let other = ctx
        .db
        .with_conn(|conn| {
            aggregate::counterparty_arap(
                conn,
                &aggregate::ArapFilter {
                    period: aggregate::Period {
                        from: Some("2026-12".into()),
                        to: Some("2026-12".into()),
                    },
                    party_code: Some(PARTY.to_string()),
                    ..Default::default()
                },
            )
        })
        .expect("窗口外聚合");
    let row = other.first().expect("应有一行");
    assert_eq!(row.period_receivable_cents, 0);
    assert_eq!(row.period_received_cents, 0);
    // 余额与窗口无关
    assert_eq!(row.receivable_unsettled_cents, 60_000);
}

// A7 一致性：视图合计 == v_document_status 合计（应收/应付两侧）
#[test]
fn a7_views_agree_with_document_status() {
    let (_dir, ctx) = test_ctx();
    let d1 = new_doc(
        &ctx,
        "receivable",
        "工商业安装款",
        PARTY,
        PROJECT,
        100_000,
        0,
    );
    let d2 = new_doc(
        &ctx,
        "receivable",
        "电费",
        "01-002",
        STATION,
        30_000,
        -5_000,
    );
    let d3 = new_doc(&ctx, "payable", "材料", "05-001", PROJECT, 80_000, 2_000);
    let p1 = new_pay(&ctx, "in", 60_000, PROJECT, None);
    let p2 = new_pay(&ctx, "out", 20_000, PROJECT, None);
    settle(&ctx, &d1, &p1, 60_000);
    settle(&ctx, &d3, &p2, 20_000);

    let (view_recv, view_pay) = ctx
        .db
        .with_conn(|conn| {
            conn.query_row(
                "SELECT COALESCE(SUM(receivable_unsettled_cents),0),
                        COALESCE(SUM(payable_unsettled_cents),0)
                   FROM v_counterparty_arap",
                [],
                |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?)),
            )
            .map_err(CoreError::from)
        })
        .expect("视图合计");
    let (doc_recv, doc_pay) = ctx
        .db
        .with_conn(|conn| {
            conn.query_row(
                "SELECT COALESCE(SUM(CASE WHEN direction='receivable' THEN unsettled_cents END),0),
                        COALESCE(SUM(CASE WHEN direction='payable'    THEN unsettled_cents END),0)
                   FROM v_document_status
                  WHERE party_code <> ''",
                [],
                |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?)),
            )
            .map_err(CoreError::from)
        })
        .expect("单据状态合计");

    assert_eq!(view_recv, doc_recv);
    assert_eq!(view_pay, doc_pay);
    // d1 未结 40000 + d2（30000 −(−5000)）未结 35000 = 75000
    assert_eq!(view_recv, 75_000);
    assert_eq!(view_pay, 80_000 - 2_000 - 20_000);
    let _ = d2;
}

// A8 未挂对象：party_code='' 不进视图，但由 totals 计数
#[test]
fn a8_unassigned_documents_excluded_from_view_but_counted() {
    let (_dir, ctx) = test_ctx();
    let _d = new_doc(&ctx, "receivable", "工商业安装款", "", "", 50_000, 0);
    let _p = new_doc(&ctx, "payable", "材料", PARTY, "", 10_000, 0);

    let totals = ctx.db.with_conn(aggregate::totals).expect("合计");
    assert_eq!(totals.receivable_unsettled_cents, 0);
    assert_eq!(totals.unassigned_receivable_docs, 1);
    assert_eq!(totals.unassigned_payable_docs, 0);
    assert_eq!(totals.unassigned_project_docs, 2);

    let rows = ctx
        .db
        .with_conn(|conn| aggregate::counterparty_arap(conn, &aggregate::ArapFilter::default()))
        .expect("全量往来");
    assert!(rows.iter().all(|r| r.receivable_cents == 0));
}

// A9 项目毛利：收入 200000 / 成本 120000 → 毛利 80000、margin 4000 bp
#[test]
fn a9_project_gross_profit() {
    let (_dir, ctx) = test_ctx();
    new_doc(
        &ctx,
        "receivable",
        "工商业安装款",
        PARTY,
        PROJECT,
        200_000,
        0,
    );
    new_doc(&ctx, "payable", "材料", "05-001", PROJECT, 120_000, 0);

    let row = pl_row(&ctx, PROJECT);
    assert_eq!(row.revenue_cents, 200_000);
    assert_eq!(row.cost_cents, 120_000);
    assert_eq!(row.gross_profit_cents, 80_000);
    assert_eq!(row.margin_bp, Some(4_000));
    assert_eq!(row.revenue_docs, 1);
    assert_eq!(row.cost_docs, 1);
}

// A10 只有成本：毛利为负、margin 不适用（None，不除零）
#[test]
fn a10_cost_only_has_no_margin() {
    let (_dir, ctx) = test_ctx();
    new_doc(&ctx, "payable", "施工外包", "05-001", PROJECT, 60_000, 0);

    let row = pl_row(&ctx, PROJECT);
    assert_eq!(row.revenue_cents, 0);
    assert_eq!(row.gross_profit_cents, -60_000);
    assert_eq!(row.margin_bp, None);
}

// A11 电站：电费不入项目毛利，只见 v_station_cash；现金流直读收付款
#[test]
fn a11_station_electricity_and_cash() {
    let (_dir, ctx) = test_ctx();
    let d = new_doc(&ctx, "receivable", "电费", "07-001", STATION, 30_000, 0);
    let p = new_pay(&ctx, "in", 10_000, STATION, None);
    settle(&ctx, &d, &p, 10_000);
    let _in = new_pay(&ctx, "in", 50_000, STATION, None);
    let _out = new_pay(&ctx, "out", 20_000, STATION, None);

    let row = station_row(&ctx, STATION);
    assert_eq!(row.electricity_receivable_cents, 30_000);
    assert_eq!(row.electricity_received_cents, 10_000);
    assert_eq!(row.electricity_unsettled_cents, 20_000);
    assert_eq!(row.electricity_docs, 1);
    assert_eq!(row.cash_in_cents, 60_000);
    assert_eq!(row.cash_out_cents, 20_000);
    assert_eq!(row.payback_bp, None);

    // 电费不进项目毛利（项目无收入/成本活动，直接查不带 only_with_activity 的视图）
    let pl = ctx
        .db
        .with_conn(|conn| {
            aggregate::project_pl(
                conn,
                &aggregate::PlFilter {
                    ..Default::default()
                },
            )
        })
        .expect("项目聚合全量")
        .into_iter()
        .find(|r| r.project_code == STATION)
        .expect("应有该电站项目");
    assert_eq!(pl.revenue_cents, 0);
    assert_eq!(pl.gross_profit_cents, 0);
    assert_eq!(pl.margin_bp, None);
}

// A12 电表期间：P3 起改为查 `v_meter_period`（t40），空库返回空数组而不是 NotImplemented
#[test]
fn a12_meter_period_reads_view_after_p3() {
    let (_dir, ctx) = test_ctx();
    let rows = ctx
        .db
        .with_conn(|conn| aggregate::meter_period(conn, &aggregate::MeterPeriodFilter::default()))
        .expect("P3 起应查视图，不再 NotImplemented");
    assert!(rows.is_empty(), "空库不应有电表读数行：{rows:?}");
}

// #102 单据按凭证过滤
#[test]
fn voucher_id_filter_on_documents() {
    let (_dir, ctx) = test_ctx();
    let vid = new_voucher(&ctx);
    let with_voucher = ctx
        .db
        .with_conn(|conn| {
            documents::create(
                conn,
                &documents::DocumentInput {
                    voucher_id: Some(vid),
                    ..doc_input("receivable", "工商业安装款", PARTY, PROJECT, 100_000, 0)
                },
            )
        })
        .expect("建单");
    new_doc(
        &ctx,
        "receivable",
        "工商业安装款",
        PARTY,
        PROJECT,
        20_000,
        0,
    );

    let hit = ctx
        .db
        .with_conn(|conn| {
            documents::list(
                conn,
                &documents::DocumentFilter {
                    voucher_id: Some(vid),
                    ..Default::default()
                },
            )
        })
        .expect("按凭证过滤");
    assert_eq!(hit.len(), 1);
    assert_eq!(hit[0].document.id, with_voucher.id);

    let miss = ctx
        .db
        .with_conn(|conn| {
            documents::list(
                conn,
                &documents::DocumentFilter {
                    voucher_id: Some(9_000_999),
                    ..Default::default()
                },
            )
        })
        .expect("无匹配凭证");
    assert!(miss.is_empty());

    let all = ctx
        .db
        .with_conn(|conn| documents::list(conn, &documents::DocumentFilter::default()))
        .expect("不过滤");
    assert_eq!(all.len(), 2, "None 时行为不变");
}

// #102 收付款按凭证过滤
#[test]
fn voucher_id_filter_on_payments() {
    let (_dir, ctx) = test_ctx();
    let vid = new_voucher(&ctx);
    let hit_id = new_pay(&ctx, "in", 10_000, PROJECT, Some(vid));
    new_pay(&ctx, "in", 20_000, PROJECT, None);

    let hit = ctx
        .db
        .with_conn(|conn| {
            payments::list(
                conn,
                &payments::PaymentFilter {
                    voucher_id: Some(vid),
                    ..Default::default()
                },
            )
        })
        .expect("按凭证过滤");
    assert_eq!(hit.len(), 1);
    assert_eq!(hit[0].payment.id, hit_id);

    let all = ctx
        .db
        .with_conn(|conn| payments::list(conn, &payments::PaymentFilter::default()))
        .expect("不过滤");
    assert_eq!(all.len(), 2, "None 时行为不变");
}

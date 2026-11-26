//! P3 服务层验收（t40）：`services::meters` 的录读数开单联动与三条口径。
//!
//! 覆盖服务层自己的写路径与守卫（表层列序/视图公式手算已在 `meter_schema.rs` 断言，这里不重复）：
//! 1. 录读数 → 自动开一张电费应收单（方向/业务类型/金额/电站/往来对象全断言）并回填 `document_id`；
//! 2. 缺 `party_code` → 拒绝且**零写入**（单据表与读数表行数都不变）；
//! 3. 电表无电价 / 本期读数小于上期 / 账期非法 / 分成比例越界 → 各自拒绝；
//! 4. 电价是**录入时快照**：改电价后历史月的电费不变，新月份用新价；
//! 5. 未核销删读数 → 读数与它开的单一起删（两表行数归零，不留孤儿单）；
//! 6. 已核销删读数 → 拒绝，两表行数不变；
//! 7. 已核销改读数 → 金额相关字段拒绝、只改备注成功；
//! 8. 同表同月第二条 → 可读拒绝；
//! 9. `aggregate::meter_period` 查 `v_meter_period`，电量/电费/分成与视图、与手算三值对齐。

mod common;

use common::*;
use rusqlite::params;
use voucher_core::services::aggregate::{self, MeterPeriodFilter, Period};
use voucher_core::services::meters::{self, MeterInput, ReadingInput, ReadingUpdate};
use voucher_core::services::{documents, payments, settlements};
use voucher_core::{CoreContext, CoreError};

const PROJECT: &str = "GY-2026-001";
const PARTY: &str = "CUST-001";

fn new_meter(
    conn: &rusqlite::Connection,
    no: &str,
    price: Option<f64>,
    ratio: f64,
) -> meters::Meter {
    meters::create_meter(
        conn,
        &MeterInput {
            meter_no: no.to_string(),
            project_code: PROJECT.to_string(),
            price,
            ratio: Some(ratio),
            ..Default::default()
        },
    )
    .expect("建电表")
}

fn set_share_ratio(ctx: &CoreContext, ratio: f64) {
    ctx.db
        .with_conn(|conn| {
            let changed = conn.execute(
                "UPDATE projects SET share_ratio = ?1 WHERE code = ?2",
                params![ratio, PROJECT],
            )?;
            assert_eq!(changed, 1, "测试电站 {PROJECT} 应在种子里");
            Ok(())
        })
        .expect("设置分成比例");
}

fn reading_input(meter_id: &str, period: &str, prev: f64, curr: f64) -> ReadingInput {
    ReadingInput {
        meter_id: meter_id.to_string(),
        period: period.to_string(),
        prev_reading: prev,
        curr_reading: curr,
        party_code: PARTY.to_string(),
        note: String::new(),
    }
}

/// (单据数, 读数数)
fn counts(ctx: &CoreContext) -> (i64, i64) {
    ctx.db
        .with_conn(|conn| {
            let docs: i64 = conn.query_row("SELECT COUNT(*) FROM documents", [], |r| r.get(0))?;
            let reads: i64 =
                conn.query_row("SELECT COUNT(*) FROM meter_readings", [], |r| r.get(0))?;
            Ok((docs, reads))
        })
        .expect("计数")
}

fn error_text(err: &CoreError) -> String {
    err.to_string()
}

// 1. 录读数 → 自动开电费应收单并回填 document_id
#[test]
fn reading_creates_electricity_receivable_document() {
    let (_dir, ctx) = test_ctx();
    let view = ctx
        .db
        .with_conn(|conn| {
            let meter = new_meter(conn, "DB-0001", Some(0.65), 20.0);
            meters::create_reading(conn, &reading_input(&meter.id, "2026-11", 1000.0, 1200.0))
        })
        .expect("录读数应成功");

    // 200 度差 × 20 倍 = 4000 度；× 0.65 = 2600.00 元
    assert_eq!(view.quantity, 4000.0);
    assert_eq!(view.amount_cents, 260_000);
    let doc_id = view.reading.document_id.expect("必须回填 document_id");

    let doc = ctx
        .db
        .with_conn(|conn| documents::get(conn, &doc_id))
        .expect("取电费单");
    assert_eq!(doc.direction, "receivable");
    assert_eq!(doc.biz_type, "电费");
    assert_eq!(doc.amount_cents, 260_000);
    assert_eq!(doc.project_code, PROJECT);
    assert_eq!(doc.party_code, PARTY);
    assert_eq!(doc.doc_date, "2026-11-30", "电费单取账期月末");
    assert_eq!(
        doc.source_doc_ref,
        format!("meter_reading:{}", view.reading.id),
        "单据反查读数"
    );
}

// 2. 缺往来对象 → 拒绝且零写入
#[test]
fn missing_party_code_rejects_with_zero_writes() {
    let (_dir, ctx) = test_ctx();
    let before = counts(&ctx);
    let err = ctx
        .db
        .with_conn(|conn| {
            let meter = new_meter(conn, "DB-0002", Some(0.65), 1.0);
            let mut input = reading_input(&meter.id, "2026-11", 1000.0, 1200.0);
            input.party_code = "   ".to_string();
            meters::create_reading(conn, &input)
        })
        .expect_err("缺 party_code 必须拒绝");
    assert!(matches!(err, CoreError::RequiredMissing(_)), "{err:?}");
    assert!(error_text(&err).contains("往来对象"), "{err}");
    assert_eq!(counts(&ctx), before, "拒绝时单据表与读数表都不许动");
}

// 3. 四条前置校验各自拒绝，且都不落库
#[test]
fn preconditions_are_rejected_before_any_write() {
    let (_dir, ctx) = test_ctx();
    let before = counts(&ctx);

    let no_price = ctx
        .db
        .with_conn(|conn| {
            let meter = new_meter(conn, "DB-0003", None, 1.0);
            meters::create_reading(conn, &reading_input(&meter.id, "2026-11", 10.0, 20.0))
        })
        .expect_err("无电价必须拒绝");
    assert!(error_text(&no_price).contains("还没定价"), "{no_price}");

    let backwards = ctx
        .db
        .with_conn(|conn| {
            let meter = new_meter(conn, "DB-0004", Some(0.5), 1.0);
            meters::create_reading(conn, &reading_input(&meter.id, "2026-11", 200.0, 100.0))
        })
        .expect_err("表倒走必须拒绝");
    assert!(error_text(&backwards).contains("表倒走"), "{backwards}");

    let bad_period = ctx
        .db
        .with_conn(|conn| {
            let meter = new_meter(conn, "DB-0005", Some(0.5), 1.0);
            meters::create_reading(conn, &reading_input(&meter.id, "2026-13", 10.0, 20.0))
        })
        .expect_err("账期非法必须拒绝");
    assert!(error_text(&bad_period).contains("账期"), "{bad_period}");

    let (docs, reads) = counts(&ctx);
    assert_eq!((docs, reads), before, "四条拒绝都不许留下半条数据");
}

// 3b. 分成比例越界 → 录读数拒绝（比例来自电站主数据）
#[test]
fn share_ratio_out_of_range_is_rejected() {
    let (_dir, ctx) = test_ctx();
    set_share_ratio(&ctx, 1.5);
    let before = counts(&ctx);
    let err = ctx
        .db
        .with_conn(|conn| {
            let meter = new_meter(conn, "DB-0006", Some(0.5), 1.0);
            meters::create_reading(conn, &reading_input(&meter.id, "2026-11", 10.0, 20.0))
        })
        .expect_err("分成比例 1.5 必须拒绝");
    assert!(error_text(&err).contains("分成比例"), "{err}");
    assert_eq!(counts(&ctx), before);
}

// 4. 电价快照：改电价后历史月金额不变，新月份用新价
#[test]
fn price_snapshot_freezes_history_when_price_changes() {
    let (_dir, ctx) = test_ctx();
    let (first_doc, meter_id) = ctx
        .db
        .with_conn(|conn| {
            let meter = new_meter(conn, "DB-0007", Some(0.65), 1.0);
            let view =
                meters::create_reading(conn, &reading_input(&meter.id, "2026-11", 1000.0, 1200.0))?;
            // 改电价：0.65 → 1.00，倍率不动
            meters::update_meter(
                conn,
                &meter.id,
                &MeterInput {
                    meter_no: "DB-0007".to_string(),
                    project_code: PROJECT.to_string(),
                    price: Some(1.0),
                    ratio: Some(1.0),
                    ..Default::default()
                },
            )?;
            let second =
                meters::create_reading(conn, &reading_input(&meter.id, "2026-12", 1200.0, 1400.0))?;
            assert_eq!(second.amount_cents, 20_000, "新月份按新价 200×1.00");
            Ok((
                view.reading.document_id.expect("首月单据"),
                meter.id.clone(),
            ))
        })
        .expect("两次录读数");

    let (old_amount, old_snapshot) = ctx
        .db
        .with_conn(|conn| {
            let doc = documents::get(conn, &first_doc)?;
            let snap: f64 = conn.query_row(
                "SELECT price_snapshot FROM meter_readings WHERE document_id = ?1",
                params![first_doc],
                |r| r.get(0),
            )?;
            Ok((doc.amount_cents, snap))
        })
        .expect("历史单据仍在");
    assert_eq!(
        old_amount, 13_000,
        "历史月金额不随改电价变化（200 度 × 0.65）"
    );
    assert_eq!(old_snapshot, 0.65, "快照仍记着当时的电价");

    let snapshots = ctx
        .db
        .with_conn(|conn| {
            meters::list_readings(
                conn,
                &meters::ReadingFilter {
                    meter_id: Some(meter_id),
                    ..Default::default()
                },
            )
        })
        .expect("列读数");
    assert_eq!(snapshots.len(), 2);
}

// 5. 未核销删读数 → 读数与单据一起删
#[test]
fn deleting_unsettled_reading_removes_its_document() {
    let (_dir, ctx) = test_ctx();
    let (reading_id, doc_id) = ctx
        .db
        .with_conn(|conn| {
            let meter = new_meter(conn, "DB-0008", Some(0.65), 1.0);
            let view =
                meters::create_reading(conn, &reading_input(&meter.id, "2026-11", 100.0, 200.0))?;
            let doc_id = view.reading.document_id.clone().expect("单据");
            meters::delete_reading(conn, &view.reading.id)?;
            assert!(meters::find_reading(conn, &view.reading.id)?.is_none());
            assert!(documents::find(conn, &doc_id)?.is_none(), "不许留孤儿单");
            Ok((view.reading.id, doc_id))
        })
        .expect("未核销可删");
    assert_eq!(counts(&ctx), (0, 0));
    let _ = (reading_id, doc_id);
}

// 6. 已核销删读数 → 拒绝，两表行数不变
#[test]
fn deleting_settled_reading_is_rejected() {
    let (_dir, ctx) = test_ctx();
    let err = ctx
        .db
        .with_conn(|conn| {
            let meter = new_meter(conn, "DB-0009", Some(0.65), 1.0);
            let view =
                meters::create_reading(conn, &reading_input(&meter.id, "2026-11", 100.0, 200.0))?;
            let doc_id = view.reading.document_id.clone().expect("单据");
            let pay = payments::create(
                conn,
                &payments::PaymentInput {
                    direction: "in".to_string(),
                    pay_date: "2026-11-30".to_string(),
                    amount_cents: 65_000,
                    party_code: PARTY.to_string(),
                    ..Default::default()
                },
            )?;
            settlements::settle(conn, &doc_id, &pay.id, 3_000, "先核一部分")?;
            meters::delete_reading(conn, &view.reading.id)
        })
        .expect_err("已核销必须拒删");
    assert!(error_text(&err).contains("已核销"), "{err}");
    assert!(error_text(&err).contains("反核销"), "要给出下一步：{err}");
    assert_eq!(counts(&ctx).1, 1, "读数仍在");
}

// 7. 已核销改读数：金额相关字段拒绝、只改备注成功
#[test]
fn settled_reading_rejects_amount_edits_but_allows_note() {
    let (_dir, ctx) = test_ctx();
    let (reading_id, note_ok) = ctx
        .db
        .with_conn(|conn| {
            let meter = new_meter(conn, "DB-0010", Some(0.65), 1.0);
            let view =
                meters::create_reading(conn, &reading_input(&meter.id, "2026-11", 100.0, 200.0))?;
            let doc_id = view.reading.document_id.clone().expect("单据");
            let pay = payments::create(
                conn,
                &payments::PaymentInput {
                    direction: "in".to_string(),
                    pay_date: "2026-11-30".to_string(),
                    amount_cents: 65_000,
                    party_code: PARTY.to_string(),
                    ..Default::default()
                },
            )?;
            settlements::settle(conn, &doc_id, &pay.id, 1_000, "核一点")?;

            let err = meters::update_reading(
                conn,
                &ctx.paths,
                &view.reading.id,
                &ReadingUpdate {
                    curr_reading: Some(300.0),
                    ..Default::default()
                },
            )
            .expect_err("已核销不能改读数");
            assert!(error_text(&err).contains("只能改备注"), "{err}");

            let ok = meters::update_reading(
                conn,
                &ctx.paths,
                &view.reading.id,
                &ReadingUpdate {
                    note: Some("现场已核对".to_string()),
                    ..Default::default()
                },
            )?;
            Ok((view.reading.id, ok))
        })
        .expect("只改备注应成功");
    assert_eq!(note_ok.reading.note, "现场已核对");
    assert_eq!(note_ok.reading.curr_reading, 200.0, "读数没被改");
    let _ = reading_id;
}

// 7b. 未核销改读数 → 电费单金额同步重算（仍从视图取）
#[test]
fn editing_unsettled_reading_resyncs_document_amount() {
    let (_dir, ctx) = test_ctx();
    let (doc_amount, settled) = ctx
        .db
        .with_conn(|conn| {
            let meter = new_meter(conn, "DB-0011", Some(0.65), 1.0);
            let view =
                meters::create_reading(conn, &reading_input(&meter.id, "2026-11", 100.0, 200.0))?;
            let doc_id = view.reading.document_id.clone().expect("单据");
            let updated = meters::update_reading(
                conn,
                &ctx.paths,
                &view.reading.id,
                &ReadingUpdate {
                    curr_reading: Some(300.0),
                    ..Default::default()
                },
            )?;
            assert_eq!(updated.amount_cents, 13_000, "300-100=200 度 ×0.65");
            let doc = documents::get(conn, &doc_id)?;
            Ok((doc.amount_cents, documents::settled_cents(conn, &doc_id)?))
        })
        .expect("未核销可改");
    assert_eq!(doc_amount, 13_000);
    assert_eq!(settled, 0);
}

// 8. 同表同月第二条 → 可读拒绝
#[test]
fn duplicate_meter_period_is_rejected_readably() {
    let (_dir, ctx) = test_ctx();
    let err = ctx
        .db
        .with_conn(|conn| {
            let meter = new_meter(conn, "DB-0012", Some(0.65), 1.0);
            meters::create_reading(conn, &reading_input(&meter.id, "2026-11", 100.0, 200.0))?;
            meters::create_reading(conn, &reading_input(&meter.id, "2026-11", 200.0, 300.0))
        })
        .expect_err("同表同月必须拒");
    assert!(error_text(&err).contains("已录过"), "{err}");
    assert!(error_text(&err).contains("2026-11"), "{err}");
    assert_eq!(counts(&ctx), (1, 1), "第二条零写入");
}

// 9. meter_period 查视图：电量/电费/分成与视图、与手算三值对齐
#[test]
fn meter_period_rows_agree_with_view_and_hand_calc() {
    let (_dir, ctx) = test_ctx();
    set_share_ratio(&ctx, 0.5);
    let rows = ctx
        .db
        .with_conn(|conn| {
            let meter = new_meter(conn, "DB-0013", Some(0.65), 20.0);
            meters::create_reading(conn, &reading_input(&meter.id, "2026-11", 1000.0, 1200.0))?;
            let mine = aggregate::meter_period(
                conn,
                &MeterPeriodFilter {
                    meter_no: Some("DB-0013".to_string()),
                    project_code: Some(PROJECT.to_string()),
                    period: Period {
                        from: Some("2026-11".to_string()),
                        to: Some("2026-12".to_string()),
                    },
                    ..Default::default()
                },
            )?;
            let from_view: (f64, i64, i64) = conn.query_row(
                "SELECT quantity, amount_cents, share_cents FROM v_meter_period
                  WHERE meter_no = 'DB-0013' AND period = '2026-11'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )?;
            Ok((mine, from_view))
        })
        .expect("meter_period 查视图");

    let (rows, view) = rows;
    assert_eq!(rows.len(), 1, "窗口内应只有 2026-11 这一行");
    let row = &rows[0];
    // 手算：(1200-1000)×20 = 4000 度；×0.65 = 2600.00 元；分成 50% = 1300.00 元
    assert_eq!(row.quantity, 4000.0);
    assert_eq!(row.amount_cents, 260_000);
    assert_eq!(row.share_ratio, Some(0.5));
    assert_eq!(row.share_cents, 130_000);
    assert_eq!(
        (row.quantity, row.amount_cents, row.share_cents),
        view,
        "与视图逐值一致"
    );
}

// 9b. 期间窗口左闭右开（按 YYYY-MM 整月比较）
#[test]
fn meter_period_window_is_half_open_by_month() {
    let (_dir, ctx) = test_ctx();
    let periods = ctx
        .db
        .with_conn(|conn| {
            let meter = new_meter(conn, "DB-0014", Some(1.0), 1.0);
            meters::create_reading(conn, &reading_input(&meter.id, "2026-10", 0.0, 10.0))?;
            meters::create_reading(conn, &reading_input(&meter.id, "2026-11", 10.0, 20.0))?;
            let rows = aggregate::meter_period(
                conn,
                &MeterPeriodFilter {
                    period: Period {
                        from: Some("2026-11".to_string()),
                        to: Some("2026-12".to_string()),
                    },
                    ..Default::default()
                },
            )?;
            Ok(rows.into_iter().map(|r| r.period).collect::<Vec<_>>())
        })
        .expect("窗口过滤");
    assert_eq!(periods, vec!["2026-11".to_string()], "12 月起不在窗口内");
}

// ---------------------------------------------------------------------------
// t42：读数列举下推（电站 / 账期区间）与电表列表读数统计（还 #111）
// ---------------------------------------------------------------------------

/// 第 `index` 个自然月（从 2000-01 起），用于造跨多期的读数。
fn period_at(index: usize) -> String {
    let year = 2000 + index / 12;
    let month = index % 12 + 1;
    format!("{year:04}-{month:02}")
}

/// 直插读数（不走服务层：这里只在测「查询路径」的过滤与上限，不需要开单）。
fn bulk_insert_readings(conn: &rusqlite::Connection, meter_id: &str, count: usize) {
    let tx = conn.unchecked_transaction().expect("开事务");
    for index in 0..count {
        tx.execute(
            "INSERT INTO meter_readings
             (id, meter_id, period, prev_reading, curr_reading, price_snapshot, ratio_snapshot,
              share_ratio, note, created_at, updated_at)
             VALUES (?1, ?2, ?3, 0, 1, 0.65, 1, 0, '', '2026-11-26T00:00:00.000Z',
                     '2026-11-26T00:00:00.000Z')",
            params![
                format!("rdg-{meter_id}-{index}"),
                meter_id,
                period_at(index)
            ],
        )
        .expect("插读数");
    }
    tx.commit().expect("提交");
}

fn list_filter(
    ctx: &CoreContext,
    filter: meters::ReadingFilter,
) -> Vec<voucher_core::services::meters::Reading> {
    ctx.db
        .with_conn(|conn| meters::list_readings(conn, &filter))
        .expect("列读数")
}

// 10. 520 条跨两表读数：早区间仍能查到（旧实现先截 500 行再内存过滤，会一行都查不到）
#[test]
fn reading_list_pushes_period_window_into_sql() {
    let (_dir, ctx) = test_ctx();
    let (a, b) = ctx
        .db
        .with_conn(|conn| {
            let a = new_meter(conn, "DB-0101", Some(0.65), 1.0);
            let b = new_meter(conn, "DB-0102", Some(0.65), 1.0);
            bulk_insert_readings(conn, &a.id, 260);
            bulk_insert_readings(conn, &b.id, 260);
            Ok((a.id, b.id))
        })
        .expect("造 520 条读数");

    assert_eq!(
        list_filter(&ctx, meters::ReadingFilter::default()).len(),
        520,
        "全量 520 条在 2000 上限内应全部返回"
    );

    // 最早 3 期（2000-01..2000-03 × 2 只表 = 6 行，`to` 含该月）。旧实现按 period DESC 截 500 行后
    // 再内存过滤，这 6 行必然被截掉 → 0 行；能查到 6 行即证明窗口下推到 SQL。
    let early = list_filter(
        &ctx,
        meters::ReadingFilter {
            period_from: Some("2000-01".to_string()),
            period_to: Some("2000-03".to_string()),
            ..Default::default()
        },
    );
    assert_eq!(early.len(), 6, "末 3 期区间应命中 6 行：{early:?}");
    let periods: Vec<&str> = early.iter().map(|r| r.period.as_str()).collect();
    for p in &periods {
        assert!(("2000-01".."2000-04").contains(p), "区间外不许出现：{p}");
    }
    let mut meter_ids: Vec<&str> = early.iter().map(|r| r.meter_id.as_str()).collect();
    meter_ids.sort_unstable();
    meter_ids.dedup();
    assert_eq!(meter_ids.len(), 2, "两只表都要有：{meter_ids:?}");
    assert!(
        a.starts_with("meter-") && b.starts_with("meter-"),
        "两只表 id 都应存在"
    );
}

// 11. 电站过滤只出该电站的表，两只电站各 260 条互不串
#[test]
fn reading_list_filters_by_project_code_in_sql() {
    let (_dir, ctx) = test_ctx();
    let (gy, zc) = ctx
        .db
        .with_conn(|conn| {
            let gy = new_meter(conn, "DB-0111", Some(0.65), 1.0);
            let zc = meters::create_meter(
                conn,
                &MeterInput {
                    meter_no: "DB-0112".to_string(),
                    project_code: "ZC-2026-001".to_string(),
                    price: Some(0.5),
                    ratio: Some(1.0),
                    ..Default::default()
                },
            )?;
            bulk_insert_readings(conn, &gy.id, 260);
            bulk_insert_readings(conn, &zc.id, 260);
            Ok((gy.id, zc.id))
        })
        .expect("两只电站各 260 条");

    let only_gy = list_filter(
        &ctx,
        meters::ReadingFilter {
            project_code: Some(PROJECT.to_string()),
            ..Default::default()
        },
    );
    assert_eq!(only_gy.len(), 260);
    assert!(only_gy.iter().all(|r| r.meter_id == gy), "不许串到 ZC 的表");

    let only_zc = list_filter(
        &ctx,
        meters::ReadingFilter {
            project_code: Some("ZC-2026-001".to_string()),
            ..Default::default()
        },
    );
    assert_eq!(only_zc.len(), 260);
    assert!(only_zc.iter().all(|r| r.meter_id == zc), "不许串到 GY 的表");
}

// 12. 电表列表带读数条数与最近期间（与 COUNT/MAX 一致；无读数为 0/None）
#[test]
fn meter_list_carries_reading_count_and_last_period() {
    let (_dir, ctx) = test_ctx();
    let stats = ctx
        .db
        .with_conn(|conn| {
            let with_reads = new_meter(conn, "DB-0121", Some(0.65), 1.0);
            let empty = new_meter(conn, "DB-0122", Some(0.65), 1.0);
            meters::create_reading(conn, &reading_input(&with_reads.id, "2026-10", 0.0, 10.0))?;
            meters::create_reading(conn, &reading_input(&with_reads.id, "2026-11", 10.0, 20.0))?;
            let stats = meters::list_meters_with_stats(conn, Some(PROJECT))?;
            let (count, last): (i64, Option<String>) = conn.query_row(
                "SELECT COUNT(*), MAX(period) FROM meter_readings WHERE meter_id = ?1",
                params![with_reads.id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )?;
            Ok((stats, empty.id, with_reads.id, count, last))
        })
        .expect("列表带统计");

    let (items, empty_id, with_id, count, last) = stats;
    assert_eq!(items.len(), 2, "该电站两只表");
    let with_item = items
        .iter()
        .find(|i| i.meter.id == with_id)
        .expect("有读数的表");
    assert_eq!(with_item.reading_count, count, "与 SELECT COUNT(*) 一致");
    assert_eq!(with_item.last_period, last, "与 MAX(period) 一致");
    assert_eq!(with_item.reading_count, 2);
    assert_eq!(with_item.last_period.as_deref(), Some("2026-11"));
    let empty_item = items
        .iter()
        .find(|i| i.meter.id == empty_id)
        .expect("无读数的表");
    assert_eq!(empty_item.reading_count, 0);
    assert_eq!(empty_item.last_period, None);
}

// 13. 超过单次上限直接报错，并提示用 from/to 缩小范围（不静默截断）
#[test]
fn reading_list_over_limit_errors_with_narrowing_hint() {
    let (_dir, ctx) = test_ctx();
    let err = ctx
        .db
        .with_conn(|conn| {
            let meter = new_meter(conn, "DB-0131", Some(0.65), 1.0);
            bulk_insert_readings(conn, &meter.id, 2001);
            meters::list_readings(conn, &meters::ReadingFilter::default())
        })
        .expect_err("2001 > 2000 必须报错");
    let text = err.to_string();
    assert!(text.contains("2000"), "要点出上限：{text}");
    assert!(text.contains("from/to"), "要给出缩小范围的入口：{text}");
    assert!(text.contains("静默截断"), "要点明为什么不能截断：{text}");
}

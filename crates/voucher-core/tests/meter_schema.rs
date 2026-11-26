//! P3-1 表层验收（t39）：`meters` / `meter_readings` / `v_meter_period` / `projects.share_ratio`。
//!
//! 覆盖的验收点（t39 任务书 + 2026-11-26 用户四条拍板）：
//! 1. 两表与视图建成，视图 11 列列名与列序与规格逐字一致（`PRAGMA table_info`）；
//! 2. 金额口径：(1200−1000)×20×0.65 → 电量 4000、电费 260000 分；分成 0.5 → 130000 分；
//! 3. 四舍五入边界：乘积带小数时按 `ROUND(...*100)` 落到分，不留浮点尾差；
//! 4. `UNIQUE(meter_id, period)` 拒绝同表同月第二条；
//! 5. `meter_no` 唯一，重复插入报错；
//! 6. `SCHEMA_VERSION` 仍 4；对已有 P1/P2 数据的库重跑 `init()` 不清库不删行；
//! 7. 派生不落列：`meter_readings` 没有 `qty` / `amount_cents` / `share_cents` 三列（Q5）。

mod common;

use common::*;
use rusqlite::{params, Connection};
use voucher_core::db::schema;

fn ts() -> String {
    "2026-11-26T00:00:00.000Z".to_string()
}

fn insert_meter(conn: &Connection, id: &str, meter_no: &str, project_code: &str) {
    conn.execute(
        "INSERT INTO meters (id, meter_no, project_code, price, ratio, created_at, updated_at)
         VALUES (?1, ?2, ?3, 0.65, 20, ?4, ?4)",
        params![id, meter_no, project_code, ts()],
    )
    .unwrap();
}

#[allow(clippy::too_many_arguments)]
fn insert_reading(
    conn: &Connection,
    id: &str,
    meter_id: &str,
    period: &str,
    prev: f64,
    curr: f64,
    price: f64,
    ratio: f64,
    share_ratio: f64,
) {
    conn.execute(
        "INSERT INTO meter_readings
             (id, meter_id, period, prev_reading, curr_reading,
              price_snapshot, ratio_snapshot, share_ratio, created_at, updated_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?9)",
        params![
            id,
            meter_id,
            period,
            prev,
            curr,
            price,
            ratio,
            share_ratio,
            ts()
        ],
    )
    .unwrap();
}

/// 1) 两表 + 视图建成；视图 11 列列名与列序照规格。
#[test]
fn tables_and_view_exist_with_expected_columns() {
    let (_dir, ctx) = test_ctx();
    ctx.db
        .with_conn(|conn| {
            for table in ["meters", "meter_readings"] {
                let exists: i64 = conn.query_row(
                    "SELECT COUNT(*) FROM sqlite_master WHERE type='table' AND name=?1",
                    params![table],
                    |r| r.get(0),
                )?;
                assert_eq!(exists, 1, "表 {table} 应存在");
            }

            let cols: Vec<String> = conn
                .prepare("SELECT name FROM pragma_table_info('v_meter_period')")?
                .query_map([], |r| r.get(0))?
                .collect::<Result<_, _>>()?;
            assert_eq!(
                cols,
                vec![
                    "meter_no",
                    "project_code",
                    "period",
                    "prev_reading",
                    "curr_reading",
                    "ratio",
                    "price",
                    "quantity",
                    "amount_cents",
                    "share_ratio",
                    "share_cents",
                ],
                "v_meter_period 必须 11 列且列序照规格"
            );

            // 派生不落列（Q5）：读数表里不许出现电量/电费/分成金额。
            let reading_cols: Vec<String> = conn
                .prepare("SELECT name FROM pragma_table_info('meter_readings')")?
                .query_map([], |r| r.get(0))?
                .collect::<Result<_, _>>()?;
            for banned in ["qty", "amount_cents", "share_cents"] {
                assert!(
                    !reading_cols.iter().any(|c| c == banned),
                    "meter_readings 不应有列 {banned}（派生不落列）"
                );
            }

            // projects 新增列：存量行为默认 0。
            let share: Option<f64> = conn.query_row(
                "SELECT share_ratio FROM projects WHERE code = 'GY-2026-001'",
                [],
                |r| r.get(0),
            )?;
            assert_eq!(share, Some(0.0), "存量项目 share_ratio 应默认 0");
            Ok(())
        })
        .unwrap();
}

/// 2) 金额手算：(1200−1000)×20×0.65 = 2600.00 元；分成 0.5 → 1300.00 元。
#[test]
fn amounts_match_manual_calculation() {
    let (_dir, ctx) = test_ctx();
    ctx.db
        .with_conn(|conn| {
            insert_meter(conn, "m1", "DB-0001", "GY-2026-001");
            insert_reading(conn, "r1", "m1", "2026-11", 1000.0, 1200.0, 0.65, 20.0, 0.5);

            let (qty, amount, share): (f64, i64, i64) = conn.query_row(
                "SELECT quantity, amount_cents, share_cents FROM v_meter_period WHERE meter_no='DB-0001' AND period='2026-11'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )?;
            assert_eq!(qty, 4000.0, "电量 =（1200−1000）×20");
            assert_eq!(amount, 260_000, "电费 = 4000 kWh × 0.65 元 = 2600.00 元");
            assert_eq!(share, 130_000, "分成 = 2600.00 × 0.5 = 1300.00 元");

            // 视图只读：快照字段就是读数录入时的值，改表上的 price 不影响历史。
            conn.execute("UPDATE meters SET price = 0.99 WHERE id='m1'", [])?;
            let price_after: f64 = conn.query_row(
                "SELECT price FROM v_meter_period WHERE meter_no='DB-0001' AND period='2026-11'",
                [],
                |r| r.get(0),
            )?;
            assert_eq!(price_after, 0.65, "电价快照：后改电价不影响历史读数");
            Ok(())
        })
        .unwrap();
}

/// 3) 四舍五入边界：乘积带小数时按分四舍五入，且金额永远是整数分（不留浮点尾差）。
///
/// 取 (1201.007−1000)×1×0.37 = 74.37259 元 = 7437.259 分 → 7437 分；
/// 期望值用 Rust 侧 `f64::round` 独立算一遍，避免「拿 SQL 验 SQL」。
#[test]
fn rounding_lands_on_cents_without_float_tail() {
    let (_dir, ctx) = test_ctx();
    ctx.db
        .with_conn(|conn| {
            insert_meter(conn, "m2", "DB-0002", "");
            insert_reading(conn, "r2", "m2", "2026-11", 1000.0, 1201.007, 0.37, 1.0, 0.0);

            let (qty, amount, share): (f64, i64, i64) = conn.query_row(
                "SELECT quantity, amount_cents, share_cents FROM v_meter_period WHERE meter_no='DB-0002'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )?;
            let expected_cents = ((1201.007_f64 - 1000.0) * 1.0 * 0.37 * 100.0).round() as i64;
            assert!(qty > 201.0 && qty < 201.01, "电量按原始浮点算：{qty}");
            assert_eq!(amount, expected_cents, "金额应等于按分四舍五入的结果");
            assert_eq!(amount, 7_437, "74.37259 元 → 7437 分");
            assert_eq!(share, 0, "share_ratio=0 时分成金额恒 0");
            // 视图列声明为 INTEGER，取出来必然是整数分（不是 74.37259 这种元口径的实数）。
            Ok(())
        })
        .unwrap();
}

/// 4) 同一只表同一月只能一条读数。
#[test]
fn duplicate_reading_per_meter_and_period_is_rejected() {
    let (_dir, ctx) = test_ctx();
    ctx.db
        .with_conn(|conn| {
            insert_meter(conn, "m3", "DB-0003", "");
            insert_reading(conn, "r3", "m3", "2026-11", 1000.0, 1100.0, 0.5, 1.0, 0.0);
            let err = conn
                .execute(
                    "INSERT INTO meter_readings
                         (id, meter_id, period, prev_reading, curr_reading,
                          price_snapshot, ratio_snapshot, share_ratio, created_at, updated_at)
                     VALUES ('r4', 'm3', '2026-11', 1100.0, 1200.0, 0.5, 1.0, 0.0, ?1, ?1)",
                    params![ts()],
                )
                .unwrap_err();
            assert!(
                err.to_string().to_lowercase().contains("unique"),
                "同表同月第二条应被 UNIQUE 拦：{err}"
            );
            Ok(())
        })
        .unwrap();
}

/// 5) 表号唯一。
#[test]
fn duplicate_meter_no_is_rejected() {
    let (_dir, ctx) = test_ctx();
    ctx.db
        .with_conn(|conn| {
            insert_meter(conn, "m4", "DB-0004", "");
            let err = conn
                .execute(
                    "INSERT INTO meters (id, meter_no, created_at, updated_at) VALUES ('m5', 'DB-0004', ?1, ?1)",
                    params![ts()],
                )
                .unwrap_err();
            assert!(
                err.to_string().to_lowercase().contains("unique"),
                "重复表号应被 UNIQUE 拦：{err}"
            );
            Ok(())
        })
        .unwrap();
}

/// 6) SCHEMA_VERSION 仍 4；对已有 P1/P2 数据的库重跑 init 不清库、不删行。
#[test]
fn init_is_idempotent_and_preserves_existing_data() {
    assert_eq!(schema::SCHEMA_VERSION, 4, "本批绝不 bump SCHEMA_VERSION");

    let (_dir, ctx) = test_ctx();
    let docs_before: i64 = ctx
        .db
        .with_conn(|conn| Ok(conn.query_row("SELECT COUNT(*) FROM documents", [], |r| r.get(0))?))
        .unwrap();
    ctx.db
        .with_conn(|conn| {
            insert_meter(conn, "m6", "DB-0006", "GY-2026-001");
            insert_reading(conn, "r6", "m6", "2026-10", 900.0, 1000.0, 0.6, 20.0, 0.0);
            schema::init(conn)?;
            schema::init(conn)?;
            let meters: i64 =
                conn.query_row("SELECT COUNT(*) FROM meters WHERE id='m6'", [], |r| {
                    r.get(0)
                })?;
            let readings: i64 =
                conn.query_row("SELECT COUNT(*) FROM meter_readings", [], |r| r.get(0))?;
            let docs: i64 = conn.query_row("SELECT COUNT(*) FROM documents", [], |r| r.get(0))?;
            let version: i64 = conn.query_row("PRAGMA user_version", [], |r| r.get(0))?;
            assert_eq!(meters, 1, "重跑 init 后读数/电表行必须还在");
            assert_eq!(readings, 1);
            assert_eq!(docs, docs_before, "重跑 init 不得清掉 P1 单据");
            assert_eq!(version, 4);
            Ok(())
        })
        .unwrap();
}

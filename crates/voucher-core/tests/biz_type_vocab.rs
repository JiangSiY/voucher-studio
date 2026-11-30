//! P5-c 验收：业务类型从 8 值扩到台账 21 分类（2026-11-27 用户逐条拍板）。
//!
//! 六条：①21 值逐个可写入；②非法值被 DB 拒；③旧库（8 值 CHECK）迁移后改名且行数不变、
//! 二次 init 不重建；④`v_biz_type_role` 21 行、角色分布 3/6/1/8/1/1/1；⑤投资不计成本、
//! 不进毛利、单列展示；⑥回本率按投资额算、投资额 0 时 NULL。
//!
//! 迁移用的是「重建表」而不是 `ALTER`：SQLite 不能改 CHECK；`SCHEMA_VERSION` 仍 4，
//! 不走清库（清库会丢用户数据）。

mod common;

use common::*;
use rusqlite::{params, Connection};
use voucher_core::db::schema;
use voucher_core::services::documents::{self, DocumentInput};
use voucher_core::services::payments::{self, PaymentInput};

fn doc_input(
    direction: &str,
    biz_type: &str,
    project_code: &str,
    amount_cents: i64,
) -> DocumentInput {
    DocumentInput {
        direction: direction.to_string(),
        biz_type: biz_type.to_string(),
        doc_date: "2026-11-01".to_string(),
        amount_cents,
        party_code: "03-001".to_string(),
        project_code: project_code.to_string(),
        ..Default::default()
    }
}

/// 旧 v4 的 documents 建表语句（8 值 CHECK），只在迁移用例里用来「造一个老库」。
/// 列与顺序必须与当前 schema 一致，否则 `INSERT … SELECT` 会错位。
const LEGACY_DOCUMENTS_DDL: &str = r#"
CREATE TABLE documents (
    id                TEXT PRIMARY KEY,
    direction         TEXT NOT NULL CHECK (direction IN ('receivable','payable','stock')),
    biz_type          TEXT NOT NULL CHECK (biz_type IN
                          ('工程款','并网款','材料','施工','业务','运输','上料','电费')),
    sub_type          TEXT CHECK (sub_type IS NULL OR sub_type IN
                          ('领用出库','采购入库','退货入库','盘亏','盘盈')),
    doc_date          TEXT NOT NULL,
    due_date          TEXT,
    party_code        TEXT NOT NULL DEFAULT '',
    project_code      TEXT NOT NULL DEFAULT '',
    amount_cents      INTEGER NOT NULL CHECK (amount_cents >= 0),
    adj_cents         INTEGER NOT NULL DEFAULT 0,
    adj_reason        TEXT NOT NULL DEFAULT '',
    invoice_no        TEXT NOT NULL DEFAULT '',
    invoice_date      TEXT,
    ticket_type       TEXT NOT NULL DEFAULT '',
    quantity          REAL,
    unit              TEXT NOT NULL DEFAULT '',
    material_name     TEXT NOT NULL DEFAULT '',
    gl_voucher_no     TEXT NOT NULL DEFAULT '',
    archive_status    TEXT NOT NULL DEFAULT '',
    archive_date      TEXT,
    archive_location  TEXT NOT NULL DEFAULT '',
    voucher_id        INTEGER REFERENCES vouchers(id) ON DELETE SET NULL,
    source_doc_ref    TEXT NOT NULL DEFAULT '',
    note              TEXT NOT NULL DEFAULT '',
    created_at        TEXT NOT NULL,
    updated_at        TEXT NOT NULL
);
"#;

/// ①21 个值逐个都能落库（CHECK 是 21 值白名单，不是 8 值 + 例外）。
#[test]
fn all_twenty_one_biz_types_are_accepted() {
    let (_dir, ctx) = test_ctx();
    ctx.db
        .with_conn(|conn| {
            for (i, biz_type) in schema::BIZ_TYPES.iter().enumerate() {
                let amount = 1000 + i as i64;
                documents::create(conn, &doc_input("receivable", biz_type, "", amount))
                    .unwrap_or_else(|e| panic!("业务类型 {biz_type} 应当可写入：{e}"));
            }
            let n: i64 = conn.query_row("SELECT COUNT(*) FROM documents", [], |r| r.get(0))?;
            assert_eq!(n, 21, "21 个业务类型各写一张单");
            Ok(())
        })
        .unwrap();
}

/// ②白名单外的值 DB 必须拒（服务层白名单与 CHECK 同源，这里直写 SQL 考 CHECK 本身）。
#[test]
fn unknown_biz_type_is_rejected_by_the_check_constraint() {
    let (_dir, ctx) = test_ctx();
    let err = ctx
        .db
        .with_conn(|conn| {
            conn.execute(
                "INSERT INTO documents (id, direction, biz_type, doc_date, amount_cents,
                                        created_at, updated_at)
                 VALUES ('bad-biz', 'receivable', '不存在的分类', '2026-11-01', 100,
                         '2026-11-01T00:00:00Z', '2026-11-01T00:00:00Z')",
                [],
            )?;
            Ok(())
        })
        .unwrap_err();
    let msg = err.to_string();
    assert!(
        msg.contains("CHECK constraint failed"),
        "应被 CHECK 拒：{msg}"
    );
    assert!(msg.contains("biz_type"), "错误应指向 biz_type 列：{msg}");
}

/// ③旧库迁移：只有旧 CHECK 的 documents + 5 个旧值各一行 → init 后行数不变、值已改名、
/// 二次 init 不重建（DDL 逐字不变、行数不翻倍）。
#[test]
fn legacy_documents_are_renamed_once_without_losing_rows() {
    let dir = tempfile::TempDir::new().unwrap();
    let conn = Connection::open(dir.path().join("legacy.db")).unwrap();
    // 老库里 vouchers 也还没建（升级路径就是这样：documents 先于 vouchers 存在过），
    // 开着外键建这张带 `REFERENCES vouchers(id)` 的表会被 SQLite 直接拒，故先关。
    conn.execute_batch("PRAGMA foreign_keys = OFF;").unwrap();
    // 造一个「v4 老库」：只有 documents（旧 CHECK）+ 5 行旧值单据，其余表交给 init 建。
    conn.execute_batch(LEGACY_DOCUMENTS_DDL).unwrap();
    for (id, biz_type, amount) in [
        ("old-1", "工程款", 100_000_i64),
        ("old-2", "施工", 20_000),
        ("old-3", "业务", 30_000),
        ("old-4", "运输", 4_000),
        ("old-5", "材料", 5_000),
    ] {
        conn.execute(
            "INSERT INTO documents (id, direction, biz_type, doc_date, amount_cents, note,
                                    created_at, updated_at)
             VALUES (?1, 'receivable', ?2, '2026-10-01', ?3, ?4, '2026-10-01T00:00:00Z',
                     '2026-10-01T00:00:00Z')",
            params![id, biz_type, amount, format!("备注-{id}")],
        )
        .unwrap();
    }
    conn.execute_batch("PRAGMA foreign_keys = ON;").unwrap();

    schema::init(&conn).unwrap();

    let mut rows: Vec<(String, String, i64, String)> = Vec::new();
    {
        let mut stmt = conn
            .prepare("SELECT id, biz_type, amount_cents, note FROM documents ORDER BY id")
            .unwrap();
        let iter = stmt
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))
            .unwrap();
        for r in iter {
            rows.push(r.unwrap());
        }
    }
    assert_eq!(rows.len(), 5, "迁移不得丢行");
    assert_eq!(
        rows.iter().map(|r| r.1.as_str()).collect::<Vec<_>>(),
        vec!["工商业安装款", "施工外包", "业务费", "运费", "材料"],
        "四个旧值按 BIZ_TYPE_RENAMES 改名，材料本来就叫材料"
    );
    // 其余列原样（金额/备注/日期）
    assert_eq!(rows[0].2, 100_000);
    assert_eq!(rows[0].3, "备注-old-1");

    // 迁移后 CHECK 已是 21 值：新值能写、旧值写不进
    conn.execute(
        "INSERT INTO documents (id, direction, biz_type, doc_date, amount_cents,
                                created_at, updated_at)
         VALUES ('new-1', 'receivable', '运维服务', '2026-11-01', 100,
                 '2026-11-01T00:00:00Z', '2026-11-01T00:00:00Z')",
        [],
    )
    .unwrap();
    assert!(conn
        .execute(
            "INSERT INTO documents (id, direction, biz_type, doc_date, amount_cents,
                                    created_at, updated_at)
             VALUES ('new-2', 'receivable', '工程款', '2026-11-01', 100,
                     '2026-11-01T00:00:00Z', '2026-11-01T00:00:00Z')",
            [],
        )
        .is_err());

    // 索引被重建（DROP TABLE 会连带删索引）
    let idx: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM sqlite_master WHERE type='index' AND name='idx_documents_voucher'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(
        idx, 1,
        "重建后必须补回 idx_documents_voucher（部分唯一索引）"
    );

    // 二次 init：不重建（DDL 一字不变、行数不翻倍、旧值也不会被二次改名）
    let ddl_before: String = conn
        .query_row(
            "SELECT sql FROM sqlite_master WHERE type='table' AND name='documents'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    schema::init(&conn).unwrap();
    let ddl_after: String = conn
        .query_row(
            "SELECT sql FROM sqlite_master WHERE type='table' AND name='documents'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(ddl_before, ddl_after, "已是 21 值的库不得再重建");
    let n: i64 = conn
        .query_row("SELECT COUNT(*) FROM documents", [], |r| r.get(0))
        .unwrap();
    assert_eq!(n, 6, "二次 init 不得插行");
    let user_version: i64 = conn
        .query_row("PRAGMA user_version", [], |r| r.get(0))
        .unwrap();
    assert_eq!(
        user_version,
        schema::SCHEMA_VERSION,
        "SCHEMA_VERSION 仍为 4"
    );
    assert_eq!(user_version, 4);
}

/// ④角色表 21 行，分布 3/6/1/8/1/1/1（七角色）。
#[test]
fn role_view_has_twenty_one_rows_with_expected_distribution() {
    let (_dir, ctx) = test_ctx();
    ctx.db
        .with_conn(|conn| {
            let mut stmt = conn
                .prepare("SELECT role, COUNT(*) FROM v_biz_type_role GROUP BY role ORDER BY role")
                .unwrap();
            let rows: Vec<(String, i64)> = stmt
                .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
                .unwrap()
                .collect::<rusqlite::Result<Vec<_>>>()
                .unwrap();
            assert_eq!(
                rows,
                vec![
                    ("cost".to_string(), 6),
                    ("electricity".to_string(), 1),
                    ("expense".to_string(), 8),
                    ("investment".to_string(), 1),
                    ("revenue".to_string(), 3),
                    ("transfer".to_string(), 1),
                    ("unclassified".to_string(), 1),
                ],
                "七个角色：收入 3 / 成本 6 / 投资 1 / 期间费用 8 / 电费 1 / 往来 1 / 未分类 1"
            );
            Ok(())
        })
        .unwrap();
}

/// ⑤收入 1000 / 成本 200 / 投资 5000 / 期间费用 300 → 成本 200、投资 5000、毛利 800。
/// 期间费用与投资都不得混进成本或毛利（混进去会让自持电站永远显示巨亏）。
#[test]
fn investment_and_expenses_stay_out_of_cost_and_gross_profit() {
    let (_dir, ctx) = test_ctx();
    ctx.db
        .with_conn(|conn| {
            documents::create(
                conn,
                &doc_input("receivable", "工商业安装款", "GY-2026-001", 100_000),
            )?;
            documents::create(conn, &doc_input("payable", "材料", "GY-2026-001", 20_000))?;
            documents::create(
                conn,
                &doc_input("payable", "自持电站建设", "GY-2026-001", 500_000),
            )?;
            documents::create(
                conn,
                &doc_input("payable", "并网费用", "GY-2026-001", 30_000),
            )?;

            let (revenue, cost, investment, gross, margin): (i64, i64, i64, i64, Option<i64>) =
                conn.query_row(
                    "SELECT revenue_cents - revenue_adj_cents,
                            cost_cents - cost_adj_cents,
                            investment_cents,
                            gross_profit_cents,
                            margin_bp
                     FROM v_project_pl WHERE project_code = 'GY-2026-001'",
                    [],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
                )?;
            assert_eq!(revenue, 100_000, "收入只算 role='revenue'");
            assert_eq!(cost, 20_000, "成本只算 role='cost'：投资与期间费用都不进");
            assert_eq!(investment, 500_000, "投资单列 5000 元");
            assert_eq!(gross, 80_000, "毛利 = 收入 − 成本 = 800 元（不含投资）");
            assert_eq!(margin, Some(8_000), "800/1000 = 80% → 8000 bp");
            Ok(())
        })
        .unwrap();
}

/// ⑥回本率 = 现金回流 ÷ 投资额；投资额 0 时 NULL（不除零、也不给 0）。
#[test]
fn payback_is_cash_over_investment_and_null_when_no_investment() {
    let (_dir, ctx) = test_ctx();
    ctx.db
        .with_conn(|conn| {
            // GY-2026-001：投资 5000 元、进账 2500 元 → 50% = 5000 bp
            documents::create(
                conn,
                &doc_input("payable", "自持电站建设", "GY-2026-001", 500_000),
            )?;
            payments::create(
                conn,
                &PaymentInput {
                    direction: "in".to_string(),
                    pay_date: "2026-11-02".to_string(),
                    amount_cents: 250_000,
                    party_code: "03-001".to_string(),
                    project_code: "GY-2026-001".to_string(),
                    ..Default::default()
                },
            )?;
            // ZC-2026-002：没有投资单据 → payback 必须 NULL
            payments::create(
                conn,
                &PaymentInput {
                    direction: "in".to_string(),
                    pay_date: "2026-11-02".to_string(),
                    amount_cents: 100_000,
                    party_code: "03-001".to_string(),
                    project_code: "ZC-2026-002".to_string(),
                    ..Default::default()
                },
            )?;

            let with_inv: Option<i64> = conn.query_row(
                "SELECT payback_bp FROM v_station_cash WHERE project_code = 'GY-2026-001'",
                [],
                |r| r.get(0),
            )?;
            assert_eq!(with_inv, Some(5_000), "2500 / 5000 = 50% → 5000 bp");

            let without_inv: Option<i64> = conn.query_row(
                "SELECT payback_bp FROM v_station_cash WHERE project_code = 'ZC-2026-002'",
                [],
                |r| r.get(0),
            )?;
            assert_eq!(without_inv, None, "投资额 0 → NULL（不除零、不给 0）");
            Ok(())
        })
        .unwrap();
}

/// #93（2026-11-30 用户拍板「金额符号全部放开」）：老库表上的
/// `CHECK (amount_cents >= 0)` 必须被重建迁移摘掉，否则服务层放开后写负数会被 DB 拒。
#[test]
fn old_amount_check_is_dropped_and_negative_amounts_are_accepted() {
    let dir = tempfile::TempDir::new().unwrap();
    let conn = Connection::open(dir.path().join("legacy-amount.db")).unwrap();
    conn.execute_batch("PRAGMA foreign_keys = OFF;").unwrap();
    conn.execute_batch(LEGACY_DOCUMENTS_DDL).unwrap();
    conn.execute(
        "INSERT INTO documents (id, direction, biz_type, doc_date, amount_cents,
                                created_at, updated_at)
         VALUES ('old-1','receivable','工程款','2026-10-01',100000,
                 '2026-10-01T00:00:00Z','2026-10-01T00:00:00Z')",
        [],
    )
    .unwrap();
    // 旧表确实拦负数（证明重建前约束在、重建后消失）
    assert!(
        conn.execute(
            "UPDATE documents SET amount_cents = -100 WHERE id='old-1'",
            []
        )
        .is_err(),
        "旧库应拦负数"
    );
    conn.execute_batch("PRAGMA foreign_keys = ON;").unwrap();

    schema::init(&conn).unwrap();

    conn.execute(
        "UPDATE documents SET amount_cents = -100 WHERE id='old-1'",
        [],
    )
    .expect("重建后负数（红字）应可写入");
    let amount: i64 = conn
        .query_row(
            "SELECT amount_cents FROM documents WHERE id='old-1'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(amount, -100);

    // 幂等：再 init 一次不重建、不丢行
    schema::init(&conn).unwrap();
    let count: i64 = conn
        .query_row("SELECT COUNT(*) FROM documents", [], |r| r.get(0))
        .unwrap();
    assert_eq!(count, 1);
}

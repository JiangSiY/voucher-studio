//! P2 聚合视图验收（t23）：四视图幂等建成 + 口径三条硬约束。
//!
//! 覆盖的验收点（方案 `docs/方案-P2-聚合视图-一页计划.md` §7 的 A7/A13/A14 与 §12 拍板）：
//! 1. A7：`SUM(v_counterparty_arap.receivable_unsettled_cents)` 与
//!    `SUM(v_document_status.unsettled_cents)`（`direction='receivable'` 且挂了往来对象）对齐，
//!    且每行满足 `receivable_unsettled = receivable_cents - receivable_adj - received_cents`；
//! 2. A13：重复 `schema::init` 幂等（视图不重建失败、定义不变、`user_version` 仍 4）；
//! 3. A14：空库（只有主数据种子）下三张明细视图可查，`parties=74` / `projects=63`；
//! 4. Q2 硬约束：`biz_type='电费'` 绝不进 `v_project_pl.revenue_cents`，电费只在 `v_station_cash`；
//! 5. Q1 拍板：`业务` 算成本（毛利按 `amount - adj` 净额扣减）；
//! 6. 映射表与主数据标签同源（`v_biz_type_role` 覆盖八值、`category_label`/`type_label` 与 Rust 常量一致）。

mod common;

use common::*;
use rusqlite::{params, Connection};
use voucher_core::db::schema;
use voucher_core::services::{parties, projects};

fn ts() -> String {
    "2026-11-26T00:00:00.000Z".to_string()
}

#[allow(clippy::too_many_arguments)]
fn insert_doc(
    conn: &Connection,
    id: &str,
    direction: &str,
    biz_type: &str,
    party_code: &str,
    project_code: &str,
    amount: i64,
    adj: i64,
) {
    conn.execute(
        "INSERT INTO documents
             (id, direction, biz_type, doc_date, party_code, project_code,
              amount_cents, adj_cents, created_at, updated_at)
         VALUES (?1, ?2, ?3, '2026-11-01', ?4, ?5, ?6, ?7, ?8, ?8)",
        params![
            id,
            direction,
            biz_type,
            party_code,
            project_code,
            amount,
            adj,
            ts()
        ],
    )
    .unwrap();
}

fn insert_payment(conn: &Connection, id: &str, direction: &str, project_code: &str, amount: i64) {
    conn.execute(
        "INSERT INTO payments
             (id, direction, pay_date, project_code, amount_cents, created_at, updated_at)
         VALUES (?1, ?2, '2026-11-02', ?3, ?4, ?5, ?5)",
        params![id, direction, project_code, amount, ts()],
    )
    .unwrap();
}

fn settle(conn: &Connection, document_id: &str, payment_id: &str, amount: i64) {
    conn.execute(
        "INSERT INTO settlements (id, document_id, payment_id, amount_cents, settled_at)
         VALUES (?1, ?2, ?3, ?4, '2026-11-02')",
        params![
            format!("{document_id}@{payment_id}"),
            document_id,
            payment_id,
            amount
        ],
    )
    .unwrap();
}

fn count(conn: &Connection, sql: &str) -> i64 {
    conn.query_row(sql, [], |r| r.get(0)).unwrap()
}

fn view_sql(conn: &Connection, name: &str) -> Option<String> {
    conn.query_row(
        "SELECT sql FROM sqlite_master WHERE type = 'view' AND name = ?1",
        params![name],
        |r| r.get(0),
    )
    .ok()
}

fn column_names(conn: &Connection, view: &str) -> Vec<String> {
    let mut stmt = conn.prepare(&format!("PRAGMA table_info({view})")).unwrap();
    let rows = stmt
        .query_map([], |r| r.get::<_, String>(1))
        .unwrap()
        .collect::<rusqlite::Result<Vec<_>>>()
        .unwrap();
    rows
}

#[test]
fn views_exist_and_reinit_is_idempotent() {
    let (_tmp, ctx) = test_ctx();
    ctx.db
        .with_conn(|conn| {
            for name in [
                "v_biz_type_role",
                "v_counterparty_arap",
                "v_project_pl",
                "v_station_cash",
            ] {
                assert!(
                    view_sql(conn, name).is_some(),
                    "视图 {name} 应已随 schema::init 建好"
                );
            }
            // P3-1（t39）起 meters 表与 v_meter_period 视图随 init 建好；
            // P2 当时的断言是「不得建」，口径前移后改为「建成且依赖先于视图」——
            // 视图若先于表建，init 会直接报 no such table。
            assert!(
                view_sql(conn, "v_meter_period").is_some(),
                "P3 起 v_meter_period 应随 init 建好"
            );
            assert_eq!(
                count(
                    conn,
                    "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = 'meters'"
                ),
                1,
                "meters 表应随 P3 建好（v_meter_period 依赖它）"
            );

            let before: Vec<String> = [
                "v_biz_type_role",
                "v_counterparty_arap",
                "v_project_pl",
                "v_station_cash",
            ]
            .iter()
            .map(|n| view_sql(conn, n).unwrap())
            .collect();

            // A13：再跑一次 init 不得因「视图已存在」失败，也不得换定义
            schema::init(conn).expect("重复 init 必须幂等");
            let after: Vec<String> = [
                "v_biz_type_role",
                "v_counterparty_arap",
                "v_project_pl",
                "v_station_cash",
            ]
            .iter()
            .map(|n| view_sql(conn, n).unwrap())
            .collect();
            assert_eq!(before, after, "重复 init 不得改写视图定义");

            let version: i64 = conn.query_row("PRAGMA user_version", [], |r| r.get(0))?;
            assert_eq!(
                version, 4,
                "SCHEMA_VERSION 必须仍为 4（不得 bump 触发清库）"
            );
            Ok(())
        })
        .unwrap();
}

#[test]
fn empty_db_views_are_queryable_with_seeded_master_data() {
    let (_tmp, ctx) = test_ctx();
    ctx.db
        .with_conn(|conn| {
            assert_eq!(count(conn, "SELECT COUNT(*) FROM parties"), 74);
            assert_eq!(count(conn, "SELECT COUNT(*) FROM projects"), 63);
            // A14：没有任何单据时三视图仍可查，行数 = 主数据行数（视图按项目/往来全量出行）
            assert_eq!(count(conn, "SELECT COUNT(*) FROM v_counterparty_arap"), 74);
            assert_eq!(count(conn, "SELECT COUNT(*) FROM v_project_pl"), 63);
            assert_eq!(count(conn, "SELECT COUNT(*) FROM v_station_cash"), 63);
            assert_eq!(
                count(
                    conn,
                    "SELECT COUNT(*) FROM v_project_pl WHERE revenue_cents <> 0 OR cost_cents <> 0"
                ),
                0,
                "空库下项目收支必须全为 0"
            );
            assert_eq!(
                count(
                    conn,
                    "SELECT COUNT(*) FROM v_counterparty_arap WHERE net_unsettled_cents <> 0"
                ),
                0
            );
            Ok(())
        })
        .unwrap();
}

#[test]
fn arap_totals_match_document_status() {
    let (_tmp, ctx) = test_ctx();
    ctx.db
        .with_conn(|conn| {
            // 客户 01-009：应收 1000 元（adj 0，收 600）→ 未收 400
            insert_doc(
                conn,
                "d1",
                "receivable",
                "工商业安装款",
                "01-009",
                "GY-2024-001",
                100_000,
                0,
            );
            insert_payment(conn, "p1", "in", "GY-2024-001", 60_000);
            settle(conn, "d1", "p1", 60_000);
            // 同一客户：调整额 +200 元、未收款，未收 = 300 - 200 = 100 元
            insert_doc(
                conn,
                "d2",
                "receivable",
                "并网款",
                "01-009",
                "GY-2024-001",
                30_000,
                20_000,
            );
            // 供应商 05-001：应付 500、已付 200 → 未付 300
            insert_doc(
                conn,
                "d3",
                "payable",
                "材料",
                "05-001",
                "GY-2024-001",
                50_000,
                0,
            );
            insert_payment(conn, "p2", "out", "GY-2024-001", 20_000);
            settle(conn, "d3", "p2", 20_000);
            // 未挂往来对象的单据必须被 ARAP 排除（否则「未收合计」被无名金额污染）
            insert_doc(conn, "d4", "receivable", "材料", "", "", 7_000, 0);

            let row = |conn: &Connection, code: &str| -> (i64, i64, i64, i64, i64, i64) {
                conn.query_row(
                    "SELECT receivable_cents, receivable_adj_cents, received_cents,
                            receivable_unsettled_cents, receivable_docs, payable_unsettled_cents
                     FROM v_counterparty_arap WHERE party_code = ?1",
                    params![code],
                    |r| {
                        Ok((
                            r.get(0)?,
                            r.get(1)?,
                            r.get(2)?,
                            r.get(3)?,
                            r.get(4)?,
                            r.get(5)?,
                        ))
                    },
                )
                .unwrap()
            };
            let cust = row(conn, "01-009");
            assert_eq!(cust, (130_000, 20_000, 60_000, 50_000, 2, 0), "客户行口径");
            let supp = row(conn, "05-001");
            assert_eq!(supp.5, 30_000, "供应商未付 300 元");

            // A7：视图未收合计 = v_document_status 同口径合计（排除未挂对象的 d4）
            let arap_sum = count(
                conn,
                "SELECT COALESCE(SUM(receivable_unsettled_cents), 0) FROM v_counterparty_arap",
            );
            let status_sum = count(
                conn,
                "SELECT COALESCE(SUM(unsettled_cents), 0) FROM v_document_status
                 WHERE direction = 'receivable' AND party_code <> ''",
            );
            assert_eq!(
                arap_sum, status_sum,
                "A7：ARAP 未收合计必须与 v_document_status 对齐"
            );
            assert_eq!(arap_sum, 40_000 + 10_000, "手算：400 元 + 100 元");

            // 每行不变式：未收 = 原额 - 调整 - 已收
            assert_eq!(
                count(
                    conn,
                    "SELECT COUNT(*) FROM v_counterparty_arap
                     WHERE receivable_unsettled_cents
                           <> receivable_cents - receivable_adj_cents - received_cents
                        OR payable_unsettled_cents
                           <> payable_cents - payable_adj_cents - paid_cents"
                ),
                0,
                "每行必须满足 未收 = 原额 - 调整 - 已收"
            );
            Ok(())
        })
        .unwrap();
}

#[test]
fn electricity_is_never_project_revenue() {
    let (_tmp, ctx) = test_ctx();
    ctx.db
        .with_conn(|conn| {
            // 项目 GY-2026-001：工程款 1000（收 400），电费 300（收 100）
            insert_doc(
                conn,
                "e1",
                "receivable",
                "工商业安装款",
                "01-001",
                "GY-2026-001",
                100_000,
                0,
            );
            insert_payment(conn, "ep1", "in", "GY-2026-001", 40_000);
            settle(conn, "e1", "ep1", 40_000);
            insert_doc(
                conn,
                "e2",
                "receivable",
                "电费",
                "01-001",
                "GY-2026-001",
                30_000,
                0,
            );
            insert_payment(conn, "ep2", "in", "GY-2026-001", 10_000);
            settle(conn, "e2", "ep2", 10_000);

            let (rev, cost, profit): (i64, i64, i64) = conn
                .query_row(
                    "SELECT revenue_cents, cost_cents, gross_profit_cents
                     FROM v_project_pl WHERE project_code = 'GY-2026-001'",
                    [],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                )
                .unwrap();
            assert_eq!(rev, 100_000, "项目收入只含工程款/并网款，电费不得进");
            assert_eq!(cost, 0);
            assert_eq!(profit, 100_000, "毛利 = 净收入 - 净成本，电费不参与");
            assert_eq!(
                count(
                    conn,
                    "SELECT COUNT(*) FROM v_project_pl
                     WHERE project_code = 'GY-2026-001'
                       AND revenue_cents <> (SELECT SUM(amount_cents - adj_cents)
                                             FROM v_document_status
                                             WHERE project_code = 'GY-2026-001'
                                               AND direction = 'receivable'
                                               AND biz_type IN ('工商业安装款','并网款'))"
                ),
                0
            );

            // 电费只在电站视图出现一次：应收 300、已收 100、缺口 200
            let (e_ar, e_recv, e_open, docs): (i64, i64, i64, i64) = conn
                .query_row(
                    "SELECT electricity_receivable_cents, electricity_received_cents,
                            electricity_unsettled_cents, electricity_docs
                     FROM v_station_cash WHERE project_code = 'GY-2026-001'",
                    [],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
                )
                .unwrap();
            assert_eq!((e_ar, e_recv, e_open, docs), (30_000, 10_000, 20_000, 1));
            assert_eq!(
                count(
                    conn,
                    "SELECT COUNT(*) FROM v_station_cash WHERE project_code = 'GY-2026-001'"
                ),
                1,
                "一台电费单据只能在一行电站视图里出现一次"
            );
            Ok(())
        })
        .unwrap();
}

#[test]
fn business_type_counts_as_cost() {
    let (_tmp, ctx) = test_ctx();
    ctx.db
        .with_conn(|conn| {
            // 项目 GY-2026-002：工程款 5000（净额），业务 1000（净额），材料 500 收 0
            insert_doc(
                conn,
                "b1",
                "receivable",
                "工商业安装款",
                "01-002",
                "GY-2026-002",
                500_000,
                0,
            );
            insert_doc(
                conn,
                "b2",
                "payable",
                "业务费",
                "01-002",
                "GY-2026-002",
                100_000,
                0,
            );
            insert_doc(
                conn,
                "b3",
                "payable",
                "材料",
                "01-002",
                "GY-2026-002",
                50_000,
                0,
            );

            let (rev, cost, profit, margin): (i64, i64, i64, Option<i64>) = conn
                .query_row(
                    "SELECT revenue_cents, cost_cents, gross_profit_cents, margin_bp
                     FROM v_project_pl WHERE project_code = 'GY-2026-002'",
                    [],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
                )
                .unwrap();
            assert_eq!(rev, 500_000);
            assert_eq!(cost, 150_000, "业务必须算成本（Q1 拍板），与材料同列");
            assert_eq!(profit, 350_000);
            assert_eq!(
                margin,
                Some(7_000),
                "3500 / 5000 = 70% → 7000 bp（整数万分比）"
            );
            Ok(())
        })
        .unwrap();
}

#[test]
fn biz_type_role_map_covers_all_twenty_one_types() {
    let (_tmp, ctx) = test_ctx();
    ctx.db
        .with_conn(|conn| {
            let mut stmt = conn
                .prepare("SELECT biz_type, role FROM v_biz_type_role ORDER BY role, biz_type")
                .unwrap();
            let rows: Vec<(String, String)> = stmt
                .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
                .unwrap()
                .collect::<rusqlite::Result<Vec<_>>>()
                .unwrap();
            assert_eq!(rows.len(), 21, "映射表必须覆盖台账 21 分类（P5-c）");

            let types: Vec<String> = rows.iter().map(|(t, _)| t.clone()).collect();
            let expected: Vec<String> = schema::BIZ_TYPES.iter().map(|s| s.to_string()).collect();
            for t in &expected {
                assert!(types.contains(t), "映射表缺 {t}");
            }
            // 视图与 Rust 常量必须一字不差（两个真源会各自漂）
            for (t, role) in &rows {
                let want = schema::BIZ_TYPE_ROLES
                    .iter()
                    .find(|(name, _)| name == t)
                    .unwrap_or_else(|| panic!("BIZ_TYPE_ROLES 缺 {t}"))
                    .1;
                assert_eq!(role, want, "{t} 的角色与 BIZ_TYPE_ROLES 不一致");
            }
            let revenue: Vec<&str> = rows
                .iter()
                .filter(|(_, r)| r == "revenue")
                .map(|(t, _)| t.as_str())
                .collect();
            assert_eq!(
                revenue,
                vec!["工商业安装款", "并网款", "运维服务"],
                "收入三值：工商业安装款/并网款/运维服务（Q2）"
            );
            let electricity: Vec<&str> = rows
                .iter()
                .filter(|(_, r)| r == "electricity")
                .map(|(t, _)| t.as_str())
                .collect();
            assert_eq!(electricity, vec!["电费"], "电费单列，既不进收入也不进成本");
            assert_eq!(
                rows.iter().filter(|(_, r)| r == "cost").count(),
                6,
                "成本六值：材料/施工外包/上料/业务费/运费/合作方分成"
            );
            assert_eq!(
                rows.iter().filter(|(_, r)| r == "investment").count(),
                1,
                "投资单列一值：自持电站建设（不进成本、不进毛利）"
            );
            assert_eq!(
                rows.iter().filter(|(_, r)| r == "expense").count(),
                8,
                "期间费用八值（不摊到单个项目毛利）"
            );
            assert_eq!(
                rows.iter().filter(|(_, r)| r == "transfer").count(),
                1,
                "往来款不进损益"
            );
            assert_eq!(
                rows.iter().filter(|(_, r)| r == "unclassified").count(),
                1,
                "未分类不参与任何统计"
            );
            Ok(())
        })
        .unwrap();
}

#[test]
fn view_labels_match_master_data_constants() {
    let (_tmp, ctx) = test_ctx();
    ctx.db
        .with_conn(|conn| {
            // category_label 与 parties::CATEGORIES 同源：11 类逐个插一行再比标签
            for (code, label) in parties::CATEGORIES {
                conn.execute(
                    "INSERT INTO parties (id, code, name, category, roles, created_at, updated_at)
                     VALUES (?1, ?1, ?2, ?3, '[]', ?4, ?4)",
                    params![format!("T-{code}"), format!("测试{code}"), code, ts()],
                )
                .unwrap();
                let got: String = conn
                    .query_row(
                        "SELECT category_label FROM v_counterparty_arap WHERE party_code = ?1",
                        params![format!("T-{code}")],
                        |r| r.get(0),
                    )
                    .unwrap();
                assert_eq!(&got, label, "类别 {code} 的标签必须与 Rust 常量一致");
            }

            // type_label 与 projects::TYPES 同源：7 类种子各取一行比标签
            for (code, label) in projects::TYPES {
                let got: String = conn
                    .query_row(
                        "SELECT type_label FROM v_project_pl WHERE type = ?1 LIMIT 1",
                        params![code],
                        |r| r.get(0),
                    )
                    .unwrap();
                assert_eq!(&got, label, "项目类型 {code} 的标签必须与 Rust 常量一致");
            }

            // 列清单按方案 §2.1/§2.2/§2.3 落地（规格即验收：少一列/改名都算违约）
            assert_eq!(
                column_names(conn, "v_biz_type_role"),
                vec!["biz_type", "role"]
            );
            assert_eq!(column_names(conn, "v_counterparty_arap").len(), 17);
            assert_eq!(
                column_names(conn, "v_project_pl").len(),
                15,
                "P5-c 新增 investment_cents 一列（投资单列、不进毛利）"
            );
            assert_eq!(column_names(conn, "v_station_cash").len(), 13);
            Ok(())
        })
        .unwrap();
}

//! P1 表层验收（t1）：核销三表 + `v_document_status` 视图 + `parties`/`projects` 与 137 条种子。
//!
//! 覆盖的验收点：
//! 1. 种子计数与抽查（parties=74 / projects=63）；
//! 2. 种子幂等（重复导入不覆盖用户改过的行）；
//! 3. 新增实体取下一序号、连续、不复用空号（往来与项目各一组）；
//! 4. `v_document_status` 与手算一致（含 `adj_cents` 正负与 2 元抹零容差、多收）；
//! 5. `biz_type` / `sub_type` / `direction` 白名单与金额恒正；
//! 6. 硬删/改历史凭证不因新表缺行失败（`ON DELETE SET NULL`）。

mod common;

use common::*;
use rusqlite::{params, Connection};
use voucher_core::services::{parties, projects};

fn ts() -> String {
    "2026-11-26T00:00:00.000Z".to_string()
}

fn insert_document(conn: &Connection, id: &str, amount: i64, adj: i64, date: &str) {
    conn.execute(
        "INSERT INTO documents
             (id, direction, biz_type, doc_date, amount_cents, adj_cents, created_at, updated_at)
         VALUES (?1, 'receivable', '工程款', ?2, ?3, ?4, ?5, ?5)",
        params![id, date, amount, adj, ts()],
    )
    .unwrap();
}

fn insert_payment(conn: &Connection, id: &str, amount: i64) {
    conn.execute(
        "INSERT INTO payments
             (id, direction, pay_date, amount_cents, created_at, updated_at)
         VALUES (?1, 'in', '2026-11-01', ?2, ?3, ?3)",
        params![id, amount, ts()],
    )
    .unwrap();
}

fn settle(conn: &Connection, document_id: &str, payment_id: &str, amount: i64) {
    conn.execute(
        "INSERT INTO settlements
             (id, document_id, payment_id, amount_cents, settled_at)
         VALUES (?1, ?2, ?3, ?4, '2026-11-01')",
        params![
            format!("{document_id}@{payment_id}"),
            document_id,
            payment_id,
            amount
        ],
    )
    .unwrap();
}

fn count(conn: &Connection, table: &str) -> i64 {
    conn.query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |r| r.get(0))
        .unwrap()
}

#[test]
fn seeds_are_imported_with_expected_counts_and_values() {
    let (_tmp, ctx) = test_ctx();
    ctx.db
        .with_conn(|conn| {
            assert_eq!(count(conn, "parties"), 74, "附录 A 应有 74 条往来");
            assert_eq!(count(conn, "projects"), 63, "附录 B 应有 63 个项目");

            // 抽查：职员 + 借款债权人双角色
            let jiang = parties::get_party(conn, "08-001")?;
            assert_eq!(jiang.name, "蒋永辉");
            assert_eq!(jiang.category, "08");
            assert_eq!(jiang.category_label, "职员");
            assert_eq!(jiang.roles, vec!["employee", "lender"]);
            assert_eq!(jiang.legacy_kis_code.as_deref(), Some("8-001"));

            // 抽查：银行角色（§1.3 借款债权人）
            let bank = parties::get_party(conn, "11-001")?;
            assert_eq!(bank.name, "建设银行-安国支行-保定慕轩");
            assert_eq!(bank.roles, vec!["lender"]);

            // 抽查：同类不同号（02-009 由旧 10-001 迁入）
            let wang = parties::get_party(conn, "02-009")?;
            assert_eq!(wang.name, "平泰用户王汗斌");
            assert_eq!(wang.legacy_kis_code.as_deref(), Some("10-001"));

            // 项目抽查：附录 B 的口径（纤丝美 2026-11-26 由 2024 改判 2025，接 006；
            // GY-2026-001 是津桓）
            let fiber = projects::get_project(conn, "GY-2025-006")?;
            assert_eq!(fiber.name, "蠡县纤丝美针织毛巾厂");
            assert_eq!(fiber.type_code, "GY");
            assert_eq!(fiber.year, 2025);
            assert_eq!(fiber.legacy_kis_code.as_deref(), Some("GY-2024-001"));

            let jinhuan = projects::get_project(conn, "GY-2026-001")?;
            assert_eq!(jinhuan.name, "安国市津桓商贸有限公司");
            assert_eq!(jinhuan.capacity_kw, Some(10.875));

            // 容量口径：ZC-2026-002 = 434 kW（原 4340000 为误录）
            let sinuo = projects::get_project(conn, "ZC-2026-002")?;
            assert_eq!(sinuo.capacity_kw, Some(434.0));

            // 父项目：DL-2026-002 → DL-2026-001
            let dl2 = projects::get_project(conn, "DL-2026-002")?;
            assert_eq!(dl2.parent_code.as_deref(), Some("DL-2026-001"));

            // 项目类型分布以附录 B 逐行为准：GY 45 = 2024:2 + 2025:6 + 2026:37
            // （2026-11-26 定稿：纤丝美 GY-2024-001 → GY-2025-006，2024 余 002/003 不顺移）
            let by_type = |type_code: &str| -> i64 {
                conn.query_row(
                    "SELECT COUNT(*) FROM projects WHERE type = ?1",
                    [type_code],
                    |r| r.get(0),
                )
                .unwrap()
            };
            assert_eq!(by_type("GY"), 45);
            assert_eq!(by_type("ZC"), 11);
            assert_eq!(by_type("CQ"), 1);
            assert_eq!(by_type("DQ"), 1);
            assert_eq!(by_type("DL"), 2);
            assert_eq!(by_type("HZ"), 2);
            assert_eq!(by_type("XM"), 1);
            let gy_by_year = |year: i64| -> i64 {
                conn.query_row(
                    "SELECT COUNT(*) FROM projects WHERE type = 'GY' AND year = ?1",
                    [year],
                    |r| r.get(0),
                )
                .unwrap()
            };
            assert_eq!(gy_by_year(2024), 2);
            assert_eq!(gy_by_year(2025), 6);
            assert_eq!(gy_by_year(2026), 37);
            let legacy_rows: i64 = conn.query_row(
                "SELECT COUNT(*) FROM projects WHERE code IS NULL",
                [],
                |r| r.get(0),
            )?;
            assert_eq!(legacy_rows, 0, "新库不该有 code 为 NULL 的存量项目");
            Ok(())
        })
        .unwrap();
}

#[test]
fn seeding_is_idempotent_and_keeps_user_edits() {
    let (_tmp, ctx) = test_ctx();
    ctx.db
        .with_conn(|conn| {
            // 第二次导入：一条都不新增
            assert_eq!(parties::seed_defaults(conn)?, 0);
            assert_eq!(projects::seed_defaults(conn)?, 0);
            assert_eq!(count(conn, "parties"), 74);
            assert_eq!(count(conn, "projects"), 63);

            // 用户改过的名称不会被下次启动覆盖
            conn.execute(
                "UPDATE parties SET name = '蒋永辉（改名）' WHERE code = '08-001'",
                [],
            )?;
            conn.execute(
                "UPDATE projects SET capacity_kw = 435.5 WHERE code = 'ZC-2026-002'",
                [],
            )?;
            assert_eq!(parties::seed_defaults(conn)?, 0);
            assert_eq!(projects::seed_defaults(conn)?, 0);
            assert_eq!(parties::get_party(conn, "08-001")?.name, "蒋永辉（改名）");
            assert_eq!(
                projects::get_project(conn, "ZC-2026-002")?.capacity_kw,
                Some(435.5)
            );

            // 新增的行也不影响种子计数（幂等键是 code）
            parties::create_party(
                conn,
                &parties::PartyInput {
                    name: "新增客户".into(),
                    category: "01".into(),
                    ..Default::default()
                },
            )?;
            assert_eq!(parties::seed_defaults(conn)?, 0);
            assert_eq!(count(conn, "parties"), 75);
            Ok(())
        })
        .unwrap();
}

#[test]
fn party_codes_are_sequential_and_never_fill_gaps() {
    let (_tmp, ctx) = test_ctx();
    ctx.db
        .with_conn(|conn| {
            // 02 类别种子到 009 → 下一个 010
            assert_eq!(parties::next_code(conn, "02")?, "02-010");

            // 删掉中间号，不能回填
            conn.execute("DELETE FROM parties WHERE code = '02-005'", [])?;
            assert_eq!(parties::next_code(conn, "02")?, "02-010");

            let first = parties::create_party(
                conn,
                &parties::PartyInput {
                    name: "新个人客户".into(),
                    category: "02".into(),
                    ..Default::default()
                },
            )?;
            assert_eq!(first.code, "02-010");
            assert_eq!(first.roles, vec!["customer"]);
            assert_eq!(first.id, first.code);

            let second = parties::create_party(
                conn,
                &parties::PartyInput {
                    name: "又一个新客户".into(),
                    category: "02".into(),
                    ..Default::default()
                },
            )?;
            assert_eq!(second.code, "02-011");

            // 删掉刚建的 010，下一个仍是 012：MAX+1 只往前，不回填空号
            conn.execute("DELETE FROM parties WHERE code = '02-010'", [])?;
            assert_eq!(parties::next_code(conn, "02")?, "02-012");

            // 类别校验：11 银行下一个 006
            assert_eq!(parties::next_code(conn, "11")?, "11-006");
            // 04 业务默认角色是 business（设计 §3 的角色表未列 business，此处按类别语义补齐）
            let biz = parties::create_party(
                conn,
                &parties::PartyInput {
                    name: "新业务员".into(),
                    category: "04".into(),
                    ..Default::default()
                },
            )?;
            assert_eq!(biz.roles, vec!["business"]);
            // 10 其他 不再新增
            assert!(parties::create_party(
                conn,
                &parties::PartyInput {
                    name: "杂项".into(),
                    category: "10".into(),
                    ..Default::default()
                },
            )
            .is_err());
            Ok(())
        })
        .unwrap();
}

#[test]
fn project_codes_are_sequential_per_type_and_year() {
    let (_tmp, ctx) = test_ctx();
    ctx.db
        .with_conn(|conn| {
            // GY 2026 种子到 037 → 038；ZC 到 011 → 012
            assert_eq!(projects::next_code(conn, "GY", 2026)?, "GY-2026-038");
            assert_eq!(projects::next_code(conn, "ZC", 2026)?, "ZC-2026-012");

            // 历史空号不复用：GY-2024 现只有 002/003（001 已改判 2025），取号仍按 max+1
            assert_eq!(projects::next_code(conn, "GY", 2024)?, "GY-2024-004");

            // 删中间号不回填：GY-2025 最大 006，删 002 后仍是 007
            conn.execute("DELETE FROM projects WHERE code = 'GY-2025-002'", [])?;
            assert_eq!(projects::next_code(conn, "GY", 2025)?, "GY-2025-007");

            let created = projects::create_project(
                conn,
                &projects::ProjectInput {
                    name: "新年工商业项目".into(),
                    type_code: "GY".into(),
                    year: Some(2026),
                    sign_date: Some("2026-05-20".into()),
                    capacity_kw: Some(123.456),
                    ..Default::default()
                },
            )?;
            assert_eq!(created.code, "GY-2026-038");
            assert_eq!(created.year, 2026);
            assert_eq!(created.type_label, "工商业安装");
            assert_eq!(created.capacity_kw, Some(123.456));
            assert_eq!(projects::next_code(conn, "GY", 2026)?, "GY-2026-039");

            // 年份取签约日期年：新类型 DL 2027 从 001 起
            let dl = projects::create_project(
                conn,
                &projects::ProjectInput {
                    name: "新增户用项目".into(),
                    type_code: "DL".into(),
                    sign_date: Some("2027-01-03".into()),
                    ..Default::default()
                },
            )?;
            assert_eq!(dl.code, "DL-2027-001");
            assert_eq!(dl.year, 2027);

            // 年份与签约日期冲突要拒绝，而不是悄悄改一个
            assert!(projects::create_project(
                conn,
                &projects::ProjectInput {
                    name: "冲突项目".into(),
                    type_code: "GY".into(),
                    year: Some(2025),
                    sign_date: Some("2026-05-20".into()),
                    ..Default::default()
                },
            )
            .is_err());

            // 父项目不存在要拒绝
            assert!(projects::create_project(
                conn,
                &projects::ProjectInput {
                    name: "孤儿项目".into(),
                    type_code: "DL".into(),
                    year: Some(2026),
                    parent_code: Some("DL-2026-999".into()),
                    ..Default::default()
                },
            )
            .is_err());
            Ok(())
        })
        .unwrap();
}

#[test]
fn document_status_matches_manual_calculation() {
    let (_tmp, ctx) = test_ctx();
    ctx.db
        .with_conn(|conn| {
            // 已结清：1000 元，600 + 400 两笔收齐
            insert_document(conn, "d-settled", 100_000, 0, "2026-11-01");
            insert_payment(conn, "p-600", 60_000);
            insert_payment(conn, "p-400", 40_000);
            settle(conn, "d-settled", "p-600", 60_000);
            settle(conn, "d-settled", "p-400", 40_000);

            // 抹零容差：2 元（200 分）以内算待抹零；1 分以内算已结清
            insert_document(conn, "d-round-200", 100_000, 0, "2026-11-01");
            insert_payment(conn, "p-99800", 99_800);
            settle(conn, "d-round-200", "p-99800", 99_800);

            insert_document(conn, "d-round-199", 100_000, 0, "2026-11-01");
            insert_payment(conn, "p-99801", 99_801);
            settle(conn, "d-round-199", "p-99801", 99_801);

            insert_document(conn, "d-round-1", 100_000, 0, "2026-11-01");
            insert_payment(conn, "p-99999", 99_999);
            settle(conn, "d-round-1", "p-99999", 99_999);

            // 201 分已经超出抹零容差 → 未结清
            insert_document(conn, "d-open-201", 100_000, 0, "2026-11-01");
            insert_payment(conn, "p-99799", 99_799);
            settle(conn, "d-open-201", "p-99799", 99_799);

            // 多收 2 分 → 多收待处理（-1 分仍算已结清，被第一条规则吃掉）
            insert_document(conn, "d-over", 100_000, 0, "2026-11-01");
            insert_payment(conn, "p-100002", 100_002);
            settle(conn, "d-over", "p-100002", 100_002);

            // 调整额为正：少收 50 元
            insert_document(conn, "d-adj", 100_000, 5_000, "2026-11-01");
            insert_payment(conn, "p-95000", 95_000);
            settle(conn, "d-adj", "p-95000", 95_000);

            // 调整额为负：补收 20 元
            insert_document(conn, "d-adj-neg", 100_000, -2_000, "2026-11-01");
            insert_payment(conn, "p-102000", 102_000);
            settle(conn, "d-adj-neg", "p-102000", 102_000);

            // 完全未收
            insert_document(conn, "d-open", 100_000, 0, "2026-11-01");

            let status = |id: &str| -> (i64, i64, String, String) {
                conn.query_row(
                    "SELECT settled_cents, unsettled_cents, status, status_code
                     FROM v_document_status WHERE document_id = ?1",
                    params![id],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
                )
                .unwrap()
            };

            assert_eq!(
                status("d-settled"),
                (100_000, 0, "已结清".into(), "settled".into())
            );
            assert_eq!(
                status("d-round-200"),
                (99_800, 200, "待抹零".into(), "rounding".into())
            );
            assert_eq!(
                status("d-round-199"),
                (99_801, 199, "待抹零".into(), "rounding".into())
            );
            assert_eq!(
                status("d-round-1"),
                (99_999, 1, "已结清".into(), "settled".into())
            );
            assert_eq!(
                status("d-open-201"),
                (99_799, 201, "未结清".into(), "open".into())
            );
            assert_eq!(
                status("d-over"),
                (100_002, -2, "多收待处理".into(), "overpaid".into())
            );
            // 100000 - 5000 - 95000 = 0
            assert_eq!(
                status("d-adj"),
                (95_000, 0, "已结清".into(), "settled".into())
            );
            // 100000 - (-2000) - 102000 = 0
            assert_eq!(
                status("d-adj-neg"),
                (102_000, 0, "已结清".into(), "settled".into())
            );
            assert_eq!(
                status("d-open"),
                (0, 100_000, "未结清".into(), "open".into())
            );
            Ok(())
        })
        .unwrap();
}

#[test]
fn whitelists_and_positive_amounts_are_enforced_by_the_db() {
    let (_tmp, ctx) = test_ctx();
    ctx.db
        .with_conn(|conn| {
            let bad_direction = conn.execute(
                "INSERT INTO documents
                     (id, direction, biz_type, doc_date, amount_cents, created_at, updated_at)
                 VALUES ('bad-1', 'unknown', '工程款', '2026-11-01', 100, 't', 't')",
                [],
            );
            assert!(bad_direction.is_err(), "direction 白名单必须由 DB 拦下");

            let bad_biz = conn.execute(
                "INSERT INTO documents
                     (id, direction, biz_type, doc_date, amount_cents, created_at, updated_at)
                 VALUES ('bad-2', 'receivable', '乱填类型', '2026-11-01', 100, 't', 't')",
                [],
            );
            assert!(bad_biz.is_err(), "biz_type 白名单必须由 DB 拦下");

            let bad_sub = conn.execute(
                "INSERT INTO documents
                     (id, direction, biz_type, sub_type, doc_date, amount_cents, created_at, updated_at)
                 VALUES ('bad-3', 'stock', '材料', '乱填子类', '2026-11-01', 100, 't', 't')",
                [],
            );
            assert!(bad_sub.is_err(), "sub_type 白名单必须由 DB 拦下");

            let negative = conn.execute(
                "INSERT INTO documents
                     (id, direction, biz_type, doc_date, amount_cents, created_at, updated_at)
                 VALUES ('bad-4', 'receivable', '工程款', '2026-11-01', -1, 't', 't')",
                [],
            );
            assert!(negative.is_err(), "单据金额恒为正（方向由 direction 表达）");

            // 合法库存单：5 个子类型之一
            conn.execute(
                "INSERT INTO documents
                     (id, direction, biz_type, sub_type, doc_date, amount_cents, quantity, unit,
                      material_name, created_at, updated_at)
                 VALUES ('stock-1', 'stock', '材料', '领用出库', '2026-11-01', 100, 2.5, '米',
                         '电缆', 't', 't')",
                [],
            )?;

            let bad_pay_direction = conn.execute(
                "INSERT INTO payments (id, direction, pay_date, amount_cents, created_at, updated_at)
                 VALUES ('pbad-1', 'sideways', '2026-11-01', 100, 't', 't')",
                [],
            );
            assert!(bad_pay_direction.is_err(), "payments.direction 只允许 in/out");

            insert_document(conn, "d-zero", 100, 0, "2026-11-01");
            insert_payment(conn, "p-zero", 100);
            let zero_settlement = conn.execute(
                "INSERT INTO settlements (id, document_id, payment_id, amount_cents, settled_at)
                 VALUES ('s-zero', 'd-zero', 'p-zero', 0, '2026-11-01')",
                [],
            );
            assert!(zero_settlement.is_err(), "核销金额必须大于 0");

            // 同一 (单据, 收付款) 只能核销一次
            insert_document(conn, "d-dup", 100, 0, "2026-11-01");
            conn.execute(
                "INSERT INTO settlements (id, document_id, payment_id, amount_cents, settled_at)
                 VALUES ('s-1', 'd-dup', 'p-zero', 50, '2026-11-01')",
                [],
            )?;
            let dup = conn.execute(
                "INSERT INTO settlements (id, document_id, payment_id, amount_cents, settled_at)
                 VALUES ('s-2', 'd-dup', 'p-zero', 50, '2026-11-01')",
                [],
            );
            assert!(dup.is_err(), "UNIQUE(document_id, payment_id) 必须拦住重复核销");
            Ok(())
        })
        .unwrap();
}

#[test]
fn history_vouchers_can_be_updated_and_deleted_without_new_rows() {
    let (_tmp, ctx) = test_ctx();
    ctx.db
        .with_conn(|conn| {
            // 存量 368 张凭证的情形：没有任何单据/收付款指向它
            conn.execute(
                "INSERT INTO vouchers (voucher_no, voucher_date, created_at, updated_at)
                 VALUES ('V-LEGACY-1', '2026-01-01', 't', 't')",
                [],
            )?;
            let legacy_id: i64 = conn.query_row(
                "SELECT id FROM vouchers WHERE voucher_no = 'V-LEGACY-1'",
                [],
                |r| r.get(0),
            )?;
            // 修改与硬删都必须成功（新表缺行不能反过来卡住历史凭证）
            conn.execute(
                "UPDATE vouchers SET amount_cents = 12345 WHERE id = ?1",
                params![legacy_id],
            )?;
            conn.execute("DELETE FROM vouchers WHERE id = ?1", params![legacy_id])?;

            // 已挂单据的凭证：删除时只把 documents.voucher_id 置 NULL，不级联删单据
            conn.execute(
                "INSERT INTO vouchers (voucher_no, voucher_date, created_at, updated_at)
                 VALUES ('V-LINKED-1', '2026-02-01', 't', 't')",
                [],
            )?;
            let linked_id: i64 = conn.query_row(
                "SELECT id FROM vouchers WHERE voucher_no = 'V-LINKED-1'",
                [],
                |r| r.get(0),
            )?;
            insert_document(conn, "d-linked", 50_000, 0, "2026-02-01");
            insert_payment(conn, "p-linked", 50_000);
            conn.execute(
                "UPDATE documents SET voucher_id = ?1 WHERE id = 'd-linked'",
                params![linked_id],
            )?;
            conn.execute(
                "UPDATE payments SET voucher_id = ?1 WHERE id = 'p-linked'",
                params![linked_id],
            )?;

            conn.execute("DELETE FROM vouchers WHERE id = ?1", params![linked_id])?;
            let doc_voucher: Option<i64> = conn.query_row(
                "SELECT voucher_id FROM documents WHERE id = 'd-linked'",
                [],
                |r| r.get(0),
            )?;
            let pay_voucher: Option<i64> = conn.query_row(
                "SELECT voucher_id FROM payments WHERE id = 'p-linked'",
                [],
                |r| r.get(0),
            )?;
            assert_eq!(doc_voucher, None, "删凭证后单据应保留、指针置 NULL");
            assert_eq!(pay_voucher, None, "删凭证后收付款应保留、指针置 NULL");
            assert_eq!(count(conn, "documents"), 1);
            Ok(())
        })
        .unwrap();
}

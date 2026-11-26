//! P4 服务层验收（t56）：`projects` 九列扩展 + 校验口径。
//!
//! 用户 2026-11-26 已拍板四条口径，本文件按这四条压测：
//! 1. **投资比例 = 百分比 0–100，独资默认 100**（与 `share_ratio` 的 0–1 小数是两码事）；
//! 2. **付款条件 = 自由文本不解析**（条款怎么写就怎么存，不从中抽结构）；
//! 3. **归档三件套 = 三个「是否已完成」标记**（0/1；文件本体仍走附件体系）；
//! 4. `grid_date` 非空必须是 `YYYY-MM-DD`。
//!
//! 覆盖点：
//! - 老库迁移后九列取默认值、63 条种子 code 不变、`SCHEMA_VERSION` 仍 4、迁移可重复执行；
//! - 新建/回读九列逐列相等（含列表路径）；
//! - 越界与非法值各自拒绝且**零写入**（行数不变）；
//! - 更新语义：不传即保留旧值、`Some("")` 才清空（不能靠缺省把地址/备注冲掉）。

mod common;

use common::*;
use rusqlite::params;
use voucher_core::db::schema::{self, SCHEMA_VERSION};
use voucher_core::services::projects::{self, ProjectInput};
use voucher_core::{CoreError, Result};

/// 九列名（顺序同 DDL），用于迁移断言。
const P4_COLUMNS: [&str; 9] = [
    "contract_no",
    "payment_terms",
    "invest_ratio",
    "grid_date",
    "salesperson",
    "build_team",
    "archive_contract",
    "archive_acceptance",
    "archive_invoice",
];

fn count_projects(conn: &rusqlite::Connection) -> Result<i64> {
    Ok(conn.query_row("SELECT COUNT(*) FROM projects", [], |r| r.get(0))?)
}

/// 九列全填的入参（类型 GY / 2027，避免撞种子年份）。
fn full_input() -> ProjectInput {
    ProjectInput {
        name: "P4 全字段项目".into(),
        type_code: "GY".into(),
        year: Some(2027),
        sign_date: Some("2027-01-15".into()),
        capacity_kw: Some(120.5),
        component_spec: "585W".into(),
        contract_no: Some("HT-2027-009".into()),
        payment_terms: Some("预付 30%，到货 50%，并网 20%（文本原样存，不解析）".into()),
        invest_ratio: Some(45.5),
        grid_date: Some("2027-03-01".into()),
        salesperson: Some("蒋永辉".into()),
        build_team: Some("恒通施工队".into()),
        archive_contract: Some(1),
        archive_acceptance: Some(0),
        archive_invoice: Some(1),
        ..Default::default()
    }
}

#[test]
fn seeds_take_p4_defaults_and_keep_codes() {
    let (dir, ctx) = test_ctx();
    let _ = &dir;
    ctx.db
        .with_conn(|conn| {
            // ① 63 条种子行：投资比例 100（独资）、归档全 0、文本空串、并网日期 NULL
            let total = count_projects(conn)?;
            assert_eq!(total, 63, "附录 B 共 63 条");
            for column in ["contract_no", "payment_terms", "salesperson", "build_team"] {
                let bad: i64 = conn.query_row(
                    &format!("SELECT COUNT(*) FROM projects WHERE {column} <> ''"),
                    [],
                    |r| r.get(0),
                )?;
                assert_eq!(bad, 0, "{column} 迁移后应为空串，实测 {bad} 行非空");
            }
            let ratio_not_100: i64 = conn.query_row(
                "SELECT COUNT(*) FROM projects WHERE invest_ratio <> 100",
                [],
                |r| r.get(0),
            )?;
            assert_eq!(ratio_not_100, 0, "独资默认 100%，实测有行不为 100");
            for column in ["archive_contract", "archive_acceptance", "archive_invoice"] {
                let bad: i64 = conn.query_row(
                    &format!("SELECT COUNT(*) FROM projects WHERE {column} <> 0"),
                    [],
                    |r| r.get(0),
                )?;
                assert_eq!(bad, 0, "{column} 存量应为 0（未归档）");
            }
            let null_dates: i64 = conn.query_row(
                "SELECT COUNT(*) FROM projects WHERE grid_date IS NOT NULL",
                [],
                |r| r.get(0),
            )?;
            assert_eq!(null_dates, 0, "存量没有并网日期，应为 NULL 而不是空串");
            // ② code 不变（取号结果不被迁移改写）
            let codes: i64 = conn.query_row(
                "SELECT COUNT(*) FROM projects WHERE code IN ('GY-2026-001','GY-2024-001','XM-2026-001')",
                [],
                |r| r.get(0),
            )?;
            assert_eq!(codes, 3, "存量编码应原样保留");
            Ok(())
        })
        .expect("读种子默认值");
}

#[test]
fn migration_is_idempotent_and_keeps_schema_version_4() {
    let (dir, ctx) = test_ctx();
    let _ = &dir;
    assert_eq!(SCHEMA_VERSION, 4, "扩列不 bump 版本");
    ctx.db
        .with_conn(|conn| {
            // 连跑两遍：只增列、不重建表、不清数据
            schema::init(conn)?;
            schema::init(conn)?;
            let version: i64 = conn.query_row("PRAGMA user_version", [], |r| r.get(0))?;
            assert_eq!(version, 4);
            for column in P4_COLUMNS {
                let n: i64 = conn.query_row(
                    "SELECT COUNT(*) FROM pragma_table_info('projects') WHERE name = ?1",
                    params![column],
                    |r| r.get(0),
                )?;
                assert_eq!(n, 1, "{column} 应恰有一列（重复 ALTER 会产生重名列）");
            }
            assert_eq!(count_projects(conn)?, 63, "重跑迁移不得增删数据");
            Ok(())
        })
        .expect("幂等迁移");
}

#[test]
fn old_database_regains_columns_with_defaults() {
    let (dir, ctx) = test_ctx();
    let _ = &dir;
    ctx.db
        .with_conn(|conn| {
            // 模拟「老库」：把九列删掉，回到 P3 时的表结构
            for column in P4_COLUMNS {
                conn.execute_batch(&format!("ALTER TABLE projects DROP COLUMN {column}"))?;
            }
            let missing: i64 = conn.query_row(
                "SELECT COUNT(*) FROM pragma_table_info('projects') WHERE name IN
                     ('contract_no','payment_terms','invest_ratio','grid_date','salesperson',
                      'build_team','archive_contract','archive_acceptance','archive_invoice')",
                [],
                |r| r.get(0),
            )?;
            assert_eq!(missing, 0, "九列应已删除（模拟老库）");

            // 再跑一次迁移：应逐列补回，存量行取默认值
            schema::init(conn)?;
            let restored: i64 = conn.query_row(
                "SELECT COUNT(*) FROM pragma_table_info('projects') WHERE name IN
                     ('contract_no','payment_terms','invest_ratio','grid_date','salesperson',
                      'build_team','archive_contract','archive_acceptance','archive_invoice')",
                [],
                |r| r.get(0),
            )?;
            assert_eq!(restored, 9, "九列应全部补回");
            let ratio: f64 = conn.query_row(
                "SELECT invest_ratio FROM projects WHERE code = 'GY-2026-001'",
                [],
                |r| r.get(0),
            )?;
            assert_eq!(ratio, 100.0, "老库迁移后投资比例应为 100（独资）");
            let (flag, text): (i64, String) = conn.query_row(
                "SELECT archive_invoice, contract_no FROM projects WHERE code = 'GY-2026-001'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )?;
            assert_eq!((flag, text.as_str()), (0, ""), "归档 0、文本空串");
            assert_eq!(count_projects(conn)?, 63, "迁移不动行数");
            Ok(())
        })
        .expect("老库迁移");
}

#[test]
fn create_and_read_back_all_nine_columns() {
    let (_dir, ctx) = test_ctx();
    let created = ctx
        .db
        .with_conn(|conn| projects::create_project(conn, &full_input()))
        .expect("建项目");
    assert_eq!(created.code, "GY-2027-001");
    assert_eq!(created.contract_no, "HT-2027-009");
    assert_eq!(
        created.payment_terms,
        "预付 30%，到货 50%，并网 20%（文本原样存，不解析）"
    );
    assert_eq!(created.invest_ratio, 45.5);
    assert_eq!(created.grid_date.as_deref(), Some("2027-03-01"));
    assert_eq!(created.salesperson, "蒋永辉");
    assert_eq!(created.build_team, "恒通施工队");
    assert_eq!(
        (
            created.archive_contract,
            created.archive_acceptance,
            created.archive_invoice
        ),
        (1, 0, 1)
    );

    // 回读路径（get / list）必须逐列一致：命令层列表就是走 list_projects。
    ctx.db
        .with_conn(|conn| {
            let fetched = projects::get_project(conn, &created.code)?;
            assert_eq!(fetched.contract_no, created.contract_no);
            assert_eq!(fetched.payment_terms, created.payment_terms);
            assert_eq!(fetched.invest_ratio, created.invest_ratio);
            assert_eq!(fetched.grid_date, created.grid_date);
            assert_eq!(fetched.salesperson, created.salesperson);
            assert_eq!(fetched.build_team, created.build_team);
            assert_eq!(fetched.archive_contract, created.archive_contract);
            assert_eq!(fetched.archive_acceptance, created.archive_acceptance);
            assert_eq!(fetched.archive_invoice, created.archive_invoice);

            let listed = projects::list_projects(conn, Some("GY"), false)?;
            let row = listed
                .iter()
                .find(|p| p.code == created.code)
                .expect("列表应含新项目");
            assert_eq!(row.invest_ratio, 45.5);
            assert_eq!(row.grid_date.as_deref(), Some("2027-03-01"));
            assert_eq!(row.archive_invoice, 1);
            Ok(())
        })
        .expect("回读九列");
}

#[test]
fn invest_ratio_accepts_bounds_and_rejects_outside() {
    let (_dir, ctx) = test_ctx();
    ctx.db
        .with_conn(|conn| {
            // 端点含在内：0（全部外部投资）与 100（独资）都合法
            for (idx, ratio) in [0.0f64, 100.0f64].iter().enumerate() {
                let input = ProjectInput {
                    name: format!("比例端点 {ratio}"),
                    type_code: "GY".into(),
                    year: Some(2028),
                    invest_ratio: Some(*ratio),
                    ..Default::default()
                };
                let row = projects::create_project(conn, &input)?;
                assert_eq!(row.invest_ratio, *ratio, "端点 {ratio} 应被接受");
                assert!(row.code.ends_with(&format!("{:03}", idx + 1)));
            }
            let before = count_projects(conn)?;
            for ratio in [101.0f64, -1.0f64, 100.5, f64::NAN] {
                let input = ProjectInput {
                    name: format!("比例越界 {ratio}"),
                    type_code: "GY".into(),
                    year: Some(2028),
                    invest_ratio: Some(ratio),
                    ..Default::default()
                };
                let err = projects::create_project(conn, &input).unwrap_err();
                match err {
                    CoreError::Invalid(msg) => assert!(
                        msg.contains("0–100") && msg.contains(&ratio.to_string()),
                        "文案应点名区间与收到的值：{msg}"
                    ),
                    other => panic!("应报 Invalid，实际 {other:?}"),
                }
            }
            assert_eq!(count_projects(conn)?, before, "被拒的创建不得留下半行");
            Ok(())
        })
        .expect("投资比例校验");
}

#[test]
fn grid_date_must_be_iso_yyyy_mm_dd() {
    let (_dir, ctx) = test_ctx();
    ctx.db
        .with_conn(|conn| {
            let before = count_projects(conn)?;
            for bad in [
                "2026-13-01",
                "2026-02-30",
                "2026/03/01",
                "20260301",
                "2026-3-1",
            ] {
                let input = ProjectInput {
                    name: format!("并网日期非法 {bad}"),
                    type_code: "GY".into(),
                    year: Some(2029),
                    grid_date: Some(bad.into()),
                    ..Default::default()
                };
                let err = projects::create_project(conn, &input).unwrap_err();
                match err {
                    CoreError::Invalid(msg) => {
                        assert!(
                            msg.contains("并网日期") && msg.contains("YYYY-MM-DD"),
                            "{msg}"
                        )
                    }
                    other => panic!("应报 Invalid，实际 {other:?}"),
                }
            }
            assert_eq!(count_projects(conn)?, before, "被拒的创建不得留下半行");

            // 合法日期写入并按字符串原样回读（不做时区换算）
            let ok = projects::create_project(
                conn,
                &ProjectInput {
                    name: "并网日期合法".into(),
                    type_code: "GY".into(),
                    year: Some(2029),
                    grid_date: Some("2029-02-28".into()),
                    ..Default::default()
                },
            )?;
            assert_eq!(ok.grid_date.as_deref(), Some("2029-02-28"));

            // 空串 = 未并网（NULL），不是「空字符串日期」
            let empty = projects::create_project(
                conn,
                &ProjectInput {
                    name: "并网日期空串".into(),
                    type_code: "GY".into(),
                    year: Some(2029),
                    grid_date: Some("   ".into()),
                    ..Default::default()
                },
            )?;
            assert_eq!(empty.grid_date, None, "空白串应归一成 NULL");
            Ok(())
        })
        .expect("并网日期校验");
}

#[test]
fn archive_flags_accept_only_zero_and_one() {
    let (_dir, ctx) = test_ctx();
    ctx.db
        .with_conn(|conn| {
            let before = count_projects(conn)?;
            for bad in [2i64, -1, 9] {
                let input = ProjectInput {
                    name: format!("归档标记非法 {bad}"),
                    type_code: "GY".into(),
                    year: Some(2030),
                    archive_acceptance: Some(bad),
                    ..Default::default()
                };
                let err = projects::create_project(conn, &input).unwrap_err();
                match err {
                    CoreError::Invalid(msg) => assert!(
                        msg.contains("0 或 1") && msg.contains(&bad.to_string()),
                        "文案应说明只接受 0/1：{msg}"
                    ),
                    other => panic!("应报 Invalid，实际 {other:?}"),
                }
            }
            assert_eq!(count_projects(conn)?, before, "被拒的创建不得留下半行");

            let ok = projects::create_project(
                conn,
                &ProjectInput {
                    name: "归档三件套全打勾".into(),
                    type_code: "GY".into(),
                    year: Some(2030),
                    archive_contract: Some(1),
                    archive_acceptance: Some(1),
                    archive_invoice: Some(1),
                    ..Default::default()
                },
            )?;
            assert_eq!(
                (
                    ok.archive_contract,
                    ok.archive_acceptance,
                    ok.archive_invoice
                ),
                (1, 1, 1)
            );
            Ok(())
        })
        .expect("归档标记校验");
}

#[test]
fn update_keeps_absent_fields_and_clears_only_when_explicit() {
    let (_dir, ctx) = test_ctx();
    ctx.db
        .with_conn(|conn| {
            let created = projects::create_project(conn, &full_input())?;

            // ① 只传合同编号：其余八列与老列（地址/备注）必须原样保留
            let patched = projects::update_project(
                conn,
                &created.code,
                &ProjectInput {
                    contract_no: Some("HT-2027-010".into()),
                    ..Default::default()
                },
            )?;
            assert_eq!(patched.contract_no, "HT-2027-010");
            assert_eq!(patched.payment_terms, created.payment_terms);
            assert_eq!(patched.invest_ratio, 45.5);
            assert_eq!(patched.grid_date, created.grid_date);
            assert_eq!(patched.salesperson, created.salesperson);
            assert_eq!(patched.build_team, created.build_team);
            assert_eq!(patched.archive_contract, 1);
            assert_eq!(patched.archive_invoice, 1);

            // ② 显式空串才清空；显式 None 不动
            let cleared = projects::update_project(
                conn,
                &created.code,
                &ProjectInput {
                    payment_terms: Some("".into()),
                    grid_date: Some("".into()),
                    ..Default::default()
                },
            )?;
            assert_eq!(cleared.payment_terms, "");
            assert_eq!(cleared.grid_date, None, "显式空串应清成 NULL");
            assert_eq!(cleared.contract_no, "HT-2027-010", "没传的列不得被冲掉");

            // ③ 比例/归档可改，且校验仍在更新路径生效
            let changed = projects::update_project(
                conn,
                &created.code,
                &ProjectInput {
                    invest_ratio: Some(0.0),
                    archive_acceptance: Some(1),
                    ..Default::default()
                },
            )?;
            assert_eq!(changed.invest_ratio, 0.0);
            assert_eq!(changed.archive_acceptance, 1);
            assert_eq!(changed.archive_contract, 1, "没传的归档标记保持旧值");

            let err = projects::update_project(
                conn,
                &created.code,
                &ProjectInput {
                    invest_ratio: Some(101.0),
                    ..Default::default()
                },
            )
            .unwrap_err();
            assert!(matches!(err, CoreError::Invalid(_)), "{err:?}");
            let err = projects::update_project(
                conn,
                &created.code,
                &ProjectInput {
                    archive_invoice: Some(7),
                    ..Default::default()
                },
            )
            .unwrap_err();
            assert!(matches!(err, CoreError::Invalid(_)), "{err:?}");
            // 被拒的更新不得改动任何列
            let after = projects::get_project(conn, &created.code)?;
            assert_eq!(after.invest_ratio, 0.0);
            assert_eq!(after.archive_invoice, 1);

            // ④ 不存在的项目码 → NotFound
            let err = projects::update_project(
                conn,
                "GY-2099-999",
                &ProjectInput {
                    contract_no: Some("X".into()),
                    ..Default::default()
                },
            )
            .unwrap_err();
            assert!(matches!(err, CoreError::NotFound(_)), "{err:?}");
            Ok(())
        })
        .expect("更新语义");
}

// ---------------------------------------------------------------------------
// P4-i（t68，终验 F1）：部分更新不许把「有储能」等带默认值的列清零
//
// 复现：项目 `has_storage=1`，前端只提交 `{"id":…,"salesperson":"…"}`（只发改动字段是
// 刻意设计，避免覆盖并发修改），旧实现里 `has_storage: bool` 被 serde 缺省成 `false`
// 原样写库 → 储能标记被悄悄抹掉。同型字段（容量/投资比例/归档三件套）一并钉住。

#[test]
fn partial_update_never_clears_storage_capacity_ratio_archive() {
    let (_dir, ctx) = test_ctx();
    ctx.db
        .with_conn(|conn| {
            let created = projects::create_project(
                conn,
                &ProjectInput {
                    has_storage: Some(true),
                    ..full_input()
                },
            )?;
            assert!(created.has_storage, "建单时显式 true 要写进去");

            // ① 终验 F1 的原始姿势：只改业务员
            let patched = projects::update_project(
                conn,
                &created.code,
                &ProjectInput {
                    salesperson: Some("宋大江".into()),
                    ..Default::default()
                },
            )?;
            assert_eq!(patched.salesperson, "宋大江");
            assert!(patched.has_storage, "只改业务员不得清零储能标记（F1）");
            assert_eq!(patched.capacity_kw, Some(120.5), "容量保持");
            assert_eq!(patched.invest_ratio, 45.5, "投资比例保持");
            assert_eq!(patched.archive_contract, 1, "合同归档保持");
            assert_eq!(
                patched.archive_acceptance, 0,
                "验收归档保持 0（本来就是 0）"
            );
            assert_eq!(patched.archive_invoice, 1, "发票归档保持");

            // ② 逐个字段单独改：改A不动B
            let by_capacity = projects::update_project(
                conn,
                &created.code,
                &ProjectInput {
                    capacity_kw: Some(200.0),
                    ..Default::default()
                },
            )?;
            assert_eq!(by_capacity.capacity_kw, Some(200.0));
            assert!(by_capacity.has_storage, "改容量不动储能");
            assert_eq!(by_capacity.invest_ratio, 45.5, "改容量不动比例");

            let by_ratio = projects::update_project(
                conn,
                &created.code,
                &ProjectInput {
                    invest_ratio: Some(30.0),
                    ..Default::default()
                },
            )?;
            assert_eq!(by_ratio.invest_ratio, 30.0);
            assert_eq!(by_ratio.capacity_kw, Some(200.0), "改比例不动容量");
            assert!(by_ratio.has_storage, "改比例不动储能");

            let by_archive = projects::update_project(
                conn,
                &created.code,
                &ProjectInput {
                    archive_contract: Some(0),
                    ..Default::default()
                },
            )?;
            assert_eq!(by_archive.archive_contract, 0);
            assert_eq!(by_archive.archive_invoice, 1, "只改合同归档，发票归档不动");
            assert_eq!(by_archive.invest_ratio, 30.0, "改归档不动比例");

            // ③ 只有显式传 false 才清零（清空必须显式表达，不能靠缺省猜）
            let off = projects::update_project(
                conn,
                &created.code,
                &ProjectInput {
                    has_storage: Some(false),
                    ..Default::default()
                },
            )?;
            assert!(!off.has_storage, "显式 false 才允许清零");
            assert_eq!(off.capacity_kw, Some(200.0), "清零储能不动容量");
            Ok(())
        })
        .expect("部分更新");
}

// ---------------------------------------------------------------------------
// P4-d（t61）：`code` 为 NULL 的历史项目行不得让读取侧整表报错
//
// `projects.code`/`type`/`year` 是 P1 才加的列、允许 NULL：存量项目与 P4 之前用户
// 在软件里建的项目都可能三者皆 NULL。读取侧若直接 `row.get::<String>`，只要库里有一行
// NULL，`project_master_list` / `list_projects` 就整表失败。以下用例钉住修复后的行为：
// - NULL code 行照常列出，且**不自动补号**（补号属业务口径，要用户定）；
// - 从 code 派生的 `type`/`year` 给明确空值语义（`""` / `0`），不从名称或 biz_type 猜；
// - 九项资料（`project_master_update`）对这类行仍可写。

/// 造一行「P1 之前就存在、没有 code、type/year 也为 NULL」的项目。
fn insert_legacy_project(ctx: &voucher_core::CoreContext, id: &str, name: &str, status: &str) {
    ctx.db
        .with_conn(|conn| {
            conn.execute(
                "INSERT INTO projects (id, customer_key, name, biz_type, module_spec,
                                       status, created_at, updated_at)
                 VALUES (?1, '', ?2, '', '', ?3, '2026-01-01T00:00:00.000Z', '2026-01-01T00:00:00.000Z')",
                params![id, name, status],
            )?;
            Ok(())
        })
        .expect("插入历史项目行失败");
}

#[test]
fn legacy_row_without_code_is_listed_and_keeps_null_code() {
    let (_tmp, ctx) = test_ctx();
    insert_legacy_project(&ctx, "legacy-001", "老项目·无编码", "active");

    let rows = ctx
        .db
        .with_conn(|conn| projects::list_projects(conn, None, false))
        .expect("列表读取不应因 code 为 NULL 而报错");

    let row = rows
        .iter()
        .find(|p| p.id == "legacy-001")
        .expect("code 为 NULL 的历史项目必须照常列出");

    assert_eq!(row.name, "老项目·无编码");
    // 空值语义：code 为空 → 不给臆造编码；type/year 也不猜。
    assert_eq!(row.code, "", "历史行没有编码，不许自动补");
    assert_eq!(row.type_code, "", "code 为空时不得猜类型");
    assert_eq!(row.type_label, "", "类型标签同样为空");
    assert_eq!(row.year, 0, "code 为空时年份取 0（未知），不得臆造");

    // 库里仍是 NULL：读取侧只做 COALESCE，绝不回写补号。
    let raw: Option<String> = ctx
        .db
        .with_conn(|conn| {
            Ok(conn.query_row(
                "SELECT code FROM projects WHERE id = 'legacy-001'",
                [],
                |r| r.get(0),
            )?)
        })
        .expect("回读 code 失败");
    assert_eq!(raw, None, "不得给历史行自动补 code（补号属业务口径）");
}

#[test]
fn mixed_rows_listed_together_with_and_without_code() {
    let (_tmp, ctx) = test_ctx();
    insert_legacy_project(&ctx, "legacy-002", "老项目·无编码二", "active");
    insert_legacy_project(&ctx, "legacy-003", "老项目·已停用", "inactive");

    let active = ctx
        .db
        .with_conn(|conn| projects::list_projects(conn, None, false))
        .expect("默认列表（不含停用）不应报错");
    // 63 条种子 + 1 条 active 历史行。
    assert_eq!(active.len(), 64, "种子 63 + 无编码历史行 1");
    assert!(active
        .iter()
        .any(|p| p.code == "GY-2026-001" && p.type_code == "GY"));
    assert!(active
        .iter()
        .any(|p| p.id == "legacy-002" && p.code.is_empty()));
    assert!(!active.iter().any(|p| p.id == "legacy-003"));

    let all = ctx
        .db
        .with_conn(|conn| projects::list_projects(conn, None, true))
        .expect("含停用列表不应报错");
    assert_eq!(all.len(), 65);
    assert!(all
        .iter()
        .any(|p| p.id == "legacy-003" && p.status == "inactive"));
}

#[test]
fn type_filter_does_not_pull_in_code_less_rows() {
    let (_tmp, ctx) = test_ctx();
    insert_legacy_project(&ctx, "legacy-004", "老项目·无编码三", "active");

    let gy = ctx
        .db
        .with_conn(|conn| projects::list_projects(conn, Some("GY"), false))
        .expect("按类型过滤不应报错");
    assert!(gy.iter().all(|p| p.type_code == "GY"));
    assert!(
        !gy.iter().any(|p| p.id == "legacy-004"),
        "无编码行不属于任何类型"
    );
}

#[test]
fn nine_fields_of_code_less_row_are_editable() {
    let (_tmp, ctx) = test_ctx();
    insert_legacy_project(&ctx, "legacy-005", "老项目·可编辑", "active");

    let updated = ctx
        .db
        .with_conn(|conn| {
            let input = projects::ProjectInput {
                name: "老项目·改名后".into(),
                contract_no: Some("HT-LEGACY-01".into()),
                payment_terms: Some("预付 30%、货到 60%".into()),
                invest_ratio: Some(60.0),
                grid_date: Some("2026-07-01".into()),
                salesperson: Some("李业务".into()),
                build_team: Some("施工一队".into()),
                archive_contract: Some(1),
                archive_acceptance: Some(0),
                archive_invoice: Some(1),
                ..Default::default()
            };
            projects::update_project(conn, "legacy-005", &input)
        })
        .expect("无编码行的九项资料应可保存");

    assert_eq!(updated.id, "legacy-005");
    assert_eq!(updated.code, "", "改九项不得顺手补编码");
    assert_eq!(updated.name, "老项目·改名后");
    assert_eq!(updated.contract_no, "HT-LEGACY-01");
    assert_eq!(updated.payment_terms, "预付 30%、货到 60%");
    assert_eq!(updated.invest_ratio, 60.0);
    assert_eq!(updated.grid_date.as_deref(), Some("2026-07-01"));
    assert_eq!(updated.salesperson, "李业务");
    assert_eq!(updated.build_team, "施工一队");
    assert_eq!(updated.archive_contract, 1);
    assert_eq!(updated.archive_acceptance, 0);
    assert_eq!(updated.archive_invoice, 1);

    // 再读一遍列表：历史行仍在，内容已是新值；库里 code 仍为 NULL。
    let again = ctx
        .db
        .with_conn(|conn| projects::list_projects(conn, None, false))
        .expect("保存后列表仍应可用");
    let row = again.iter().find(|p| p.id == "legacy-005").expect("行还在");
    assert_eq!(row.contract_no, "HT-LEGACY-01");
    assert_eq!(row.code, "");
}

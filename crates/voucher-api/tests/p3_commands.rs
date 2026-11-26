//! P3 电表与读数命令层端到端：dispatch → `services::meters` / `services::aggregate` → `v_meter_period`。
//!
//! 断言口径：**电量 / 电费 / 分成只认视图**——命令返回的三值与直接查 `v_meter_period`
//! 的结果、与手算三方对齐；命令层若偷偷重算，这两侧就会分叉。
//! 金额一律整数分，不做元/分换算。

use std::sync::OnceLock;

use serde_json::{json, Value};
use voucher_api::{dispatch, CoreContext};

/// 种子项目（`CoreContext::init` 幂等导入 63 条）与种子往来对象（74 条里的 `01-001`）。
const PROJECT: &str = "GY-2026-001";
const PARTY: &str = "01-001";

fn force_secrets() {
    static INIT: OnceLock<()> = OnceLock::new();
    INIT.get_or_init(|| {
        std::env::set_var(
            "CENTER_SECRETS_FILE",
            std::env::temp_dir().join(format!(
                "voucher-p3-commands-secrets-{}.json",
                std::process::id()
            )),
        );
    });
}

fn ctx() -> (tempdir::TempDir, CoreContext) {
    force_secrets();
    let dir = tempdir::TempDir::new("voucher-p3-commands");
    let ctx = CoreContext::init(Some(dir.path().to_path_buf())).unwrap();
    (dir, ctx)
}

/// 不引入 tempfile（voucher-api 无 dev-deps）：最小临时目录。
mod tempdir {
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicU64, Ordering};

    pub struct TempDir(PathBuf);
    impl TempDir {
        pub fn new(prefix: &str) -> Self {
            static SEQ: AtomicU64 = AtomicU64::new(0);
            let seq = SEQ.fetch_add(1, Ordering::Relaxed);
            let path = std::env::temp_dir().join(format!("{prefix}-{}-{seq}", std::process::id()));
            std::fs::create_dir_all(&path).unwrap();
            Self(path)
        }
        pub fn path(&self) -> &Path {
            &self.0
        }
    }
    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
}

fn call(ctx: &CoreContext, cmd: &str, args: Value) -> Result<Value, voucher_api::ApiError> {
    dispatch(ctx, cmd, args)
}

/// 建一只电表，返回 `id`。
fn create_meter(
    ctx: &CoreContext,
    meter_no: &str,
    price: Option<f64>,
    ratio: Option<f64>,
    project: &str,
) -> String {
    let v = call(
        ctx,
        "meter_create",
        json!({
            "meterNo": meter_no,
            "projectCode": project,
            "price": price,
            "ratio": ratio,
            "remark": "P3 命令层测试",
        }),
    )
    .expect("建电表失败");
    v["id"].as_str().expect("缺电表 id").to_string()
}

/// 录一条读数（走命令层的 upsert）。
fn upsert_reading(ctx: &CoreContext, meter_id: &str, period: &str, prev: f64, curr: f64) -> Value {
    call(
        ctx,
        "meter_reading_upsert",
        json!({
            "meterId": meter_id,
            "period": period,
            "prevReading": prev,
            "currReading": curr,
            "partyCode": PARTY,
            "note": "P3 命令层测试",
        }),
    )
    .expect("录读数失败")
}

fn count_rows(ctx: &CoreContext, table: &str) -> i64 {
    let sql = format!("SELECT COUNT(*) FROM {table}");
    ctx.db
        .with_conn(|conn| Ok(conn.query_row(&sql, [], |r| r.get(0))?))
        .expect("计数失败")
}

/// 直接查视图，作为「命令层没有重算」的对照组。
fn view_row(ctx: &CoreContext, meter_no: &str, period: &str) -> (f64, i64, i64) {
    ctx.db
        .with_conn(|conn| {
            Ok(conn.query_row(
                "SELECT quantity, amount_cents, share_cents FROM v_meter_period
                  WHERE meter_no = ?1 AND period = ?2",
                [meter_no, period],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )?)
        })
        .expect("查视图失败")
}

/// 给种子项目配分成比例（`projects.share_ratio`），用来验分成公式。
fn set_share_ratio(ctx: &CoreContext, code: &str, ratio: f64) {
    ctx.db
        .with_conn(|conn| {
            conn.execute(
                "UPDATE projects SET share_ratio = ?1 WHERE code = ?2",
                (ratio, code),
            )?;
            Ok(())
        })
        .expect("设置分成比例失败");
}

// 1. 建表 + 列表：电站过滤与状态过滤都在命令层收口
#[test]
fn meter_create_and_list_filter_by_project_and_status() {
    let (_dir, ctx) = ctx();
    let mine = create_meter(&ctx, "DB-0001", Some(0.65), Some(1.0), PROJECT);
    create_meter(&ctx, "DB-0002", Some(0.55), Some(1.0), "GY-2026-002");

    let all = call(&ctx, "meter_list", json!({})).expect("电表列表失败");
    assert_eq!(all["meters"].as_array().unwrap().len(), 2, "{all}");

    let filtered = call(&ctx, "meter_list", json!({ "projectCode": PROJECT })).unwrap();
    let list = filtered["meters"].as_array().unwrap();
    assert_eq!(list.len(), 1, "电站过滤应只留一只表：{filtered}");
    assert_eq!(list[0]["meterNo"], "DB-0001");
    assert_eq!(list[0]["id"], mine.as_str());
    assert_eq!(list[0]["status"], "active");
    assert_eq!(list[0]["price"].as_f64(), Some(0.65));
    assert_eq!(list[0]["ratio"].as_f64(), Some(1.0));

    let none = call(&ctx, "meter_list", json!({ "status": "inactive" })).unwrap();
    assert!(
        none["meters"].as_array().unwrap().is_empty(),
        "还没停用：{none}"
    );
}

// 2. 改表只改传入字段；停用只翻状态、原值不丢
#[test]
fn meter_update_keeps_untouched_fields_and_deactivate_only_flips_status() {
    let (_dir, ctx) = ctx();
    let id = create_meter(&ctx, "DB-0003", Some(0.65), Some(1.0), PROJECT);

    let updated = call(&ctx, "meter_update", json!({ "id": id, "ratio": 3.0 })).unwrap();
    assert_eq!(updated["ratio"].as_f64(), Some(3.0));
    assert_eq!(
        updated["price"].as_f64(),
        Some(0.65),
        "只改倍率不该清掉电价"
    );
    assert_eq!(updated["meterNo"], "DB-0003");
    assert_eq!(updated["status"], "active");

    let off = call(&ctx, "meter_deactivate", json!({ "id": id })).unwrap();
    assert_eq!(off["status"], "inactive");
    assert_eq!(off["price"].as_f64(), Some(0.65), "停用不该动电价");
    assert_eq!(count_rows(&ctx, "meters"), 1, "停用不物理删");

    let rows = call(&ctx, "meter_list", json!({ "status": "inactive" })).unwrap();
    assert_eq!(rows["meters"].as_array().unwrap().len(), 1, "{rows}");
}

// 3. 录读数 → 自动开电费应收单，三值与视图一致（含手算）
#[test]
fn reading_upsert_opens_electricity_document_and_matches_view() {
    let (_dir, ctx) = ctx();
    set_share_ratio(&ctx, PROJECT, 0.5);
    let meter = create_meter(&ctx, "DB-0005", Some(0.65), Some(2.0), PROJECT);

    let out = upsert_reading(&ctx, &meter, "2026-11", 1000.0, 1200.0);
    // 手算：(1200−1000) × 2 倍率 = 400 度；400 × 0.65 = 260 元 = 26000 分；× 0.5 = 13000 分
    assert_eq!(out["quantity"].as_f64(), Some(400.0), "{out}");
    assert_eq!(out["amountCents"].as_i64(), Some(26_000), "{out}");
    assert_eq!(out["shareCents"].as_i64(), Some(13_000), "{out}");
    assert_eq!(
        view_row(&ctx, "DB-0005", "2026-11"),
        (400.0, 26_000, 13_000)
    );

    let doc_id = out["reading"]["documentId"]
        .as_str()
        .expect("录读数没回填单据 id")
        .to_string();
    let doc = call(&ctx, "document_get", json!({ "id": doc_id })).expect("取电费单失败");
    assert_eq!(doc["document"]["direction"], "receivable");
    assert_eq!(doc["document"]["bizType"], "电费");
    assert_eq!(doc["document"]["amountCents"].as_i64(), Some(26_000));
    assert_eq!(doc["document"]["projectCode"], PROJECT);
    assert_eq!(doc["document"]["partyCode"], PARTY);
}

// 4. meter_period_list：入参 from/to 归一成 Period，出参与视图逐列一致
#[test]
fn meter_period_list_returns_view_values_for_from_to_window() {
    let (_dir, ctx) = ctx();
    set_share_ratio(&ctx, PROJECT, 0.5);
    let meter = create_meter(&ctx, "DB-0006", Some(0.65), Some(2.0), PROJECT);
    upsert_reading(&ctx, &meter, "2026-11", 1000.0, 1200.0);

    let rows = call(
        &ctx,
        "meter_period_list",
        json!({ "meterNo": "DB-0006", "projectCode": PROJECT, "from": "2026-11", "to": "2026-12" }),
    )
    .expect("查电表期间失败");
    let list = rows.as_array().unwrap();
    assert_eq!(list.len(), 1, "{rows}");
    let row = &list[0];
    assert_eq!(row["meterNo"], "DB-0006");
    assert_eq!(row["projectCode"], PROJECT);
    assert_eq!(row["period"], "2026-11");
    assert_eq!(row["prevReading"].as_f64(), Some(1000.0));
    assert_eq!(row["currReading"].as_f64(), Some(1200.0));
    assert_eq!(row["ratio"].as_f64(), Some(2.0));
    assert_eq!(row["price"].as_f64(), Some(0.65));
    assert_eq!(row["quantity"].as_f64(), Some(400.0));
    assert_eq!(row["amountCents"].as_i64(), Some(26_000));
    assert_eq!(row["shareRatio"].as_f64(), Some(0.5));
    assert_eq!(row["shareCents"].as_i64(), Some(13_000));
    assert_eq!(
        view_row(&ctx, "DB-0006", "2026-11"),
        (400.0, 26_000, 13_000)
    );
}

// 5. period 的两种旧形状仍然可用（单月字符串 / {from,to} 对象）
#[test]
fn meter_period_list_accepts_single_month_and_nested_period() {
    let (_dir, ctx) = ctx();
    let meter = create_meter(&ctx, "DB-0007", Some(0.65), Some(2.0), PROJECT);
    upsert_reading(&ctx, &meter, "2026-11", 1000.0, 1200.0);
    upsert_reading(&ctx, &meter, "2026-12", 1200.0, 1300.0);

    let single = call(&ctx, "meter_period_list", json!({ "period": "2026-11" })).unwrap();
    let list = single.as_array().unwrap();
    assert_eq!(list.len(), 1, "单月只该命中 11 月：{single}");
    assert_eq!(list[0]["period"], "2026-11");

    let nested = call(
        &ctx,
        "meter_period_list",
        json!({ "period": { "from": "2026-12", "to": "2027-01" } }),
    )
    .unwrap();
    let list = nested.as_array().unwrap();
    assert_eq!(list.len(), 1, "嵌套区间只该命中 12 月：{nested}");
    assert_eq!(list[0]["period"], "2026-12");
}

// 6. 同表同账期再录 = 改（不是新增一行的重复），单据金额随之重算
#[test]
fn reading_upsert_updates_existing_row_in_place() {
    let (_dir, ctx) = ctx();
    let meter = create_meter(&ctx, "DB-0008", Some(0.65), Some(1.0), PROJECT);

    let first = upsert_reading(&ctx, &meter, "2026-11", 1000.0, 1200.0);
    let reading_id = first["reading"]["id"]
        .as_str()
        .expect("缺读数 id")
        .to_string();
    let second = upsert_reading(&ctx, &meter, "2026-11", 1000.0, 1500.0);

    assert_eq!(
        second["reading"]["id"],
        reading_id.as_str(),
        "应就地改而不是新增"
    );
    assert_eq!(
        second["amountCents"].as_i64(),
        Some(32_500),
        "500 度 × 0.65 = 32500 分"
    );
    assert_eq!(count_rows(&ctx, "meter_readings"), 1);
    assert_eq!(count_rows(&ctx, "documents"), 1, "改读数不该多开一张单");
}

// 7. 删读数：读数与它开的电费单一起消失
#[test]
fn deleting_reading_removes_its_document() {
    let (_dir, ctx) = ctx();
    let meter = create_meter(&ctx, "DB-0009", Some(0.65), Some(1.0), PROJECT);
    let out = upsert_reading(&ctx, &meter, "2026-11", 1000.0, 1200.0);
    let reading_id = out["reading"]["id"].as_str().unwrap().to_string();
    let doc_id = out["reading"]["documentId"].as_str().unwrap().to_string();

    let deleted = call(&ctx, "meter_reading_delete", json!({ "id": reading_id })).unwrap();
    assert_eq!(deleted["deleted"], true);

    let err = call(&ctx, "document_get", json!({ "id": doc_id })).expect_err("单据应一并删掉");
    assert_eq!(err.code, "not_found", "{err:?}");
    assert_eq!(count_rows(&ctx, "meter_readings"), 0);
    assert_eq!(count_rows(&ctx, "documents"), 0);

    let rows = call(&ctx, "meter_period_list", json!({})).unwrap();
    assert!(rows.as_array().unwrap().is_empty(), "{rows}");
}

// 8. 缺 partyCode：invalid_args 且库内零新增（读数与单据都不许落）
#[test]
fn upsert_without_party_code_is_invalid_and_writes_nothing() {
    let (_dir, ctx) = ctx();
    let meter = create_meter(&ctx, "DB-0010", Some(0.65), Some(1.0), PROJECT);

    let err = call(
        &ctx,
        "meter_reading_upsert",
        json!({
            "meterId": meter,
            "period": "2026-11",
            "prevReading": 1000.0,
            "currReading": 1200.0,
        }),
    )
    .expect_err("缺往来对象应被拒");
    assert_eq!(err.code, "invalid_args", "{err:?}");
    assert!(err.message.contains("partyCode"), "{err:?}");
    assert_eq!(count_rows(&ctx, "meter_readings"), 0);
    assert_eq!(count_rows(&ctx, "documents"), 0);
}

// 9. 非法账期：invalid_args，零写入
#[test]
fn invalid_period_is_invalid_args_and_writes_nothing() {
    let (_dir, ctx) = ctx();
    let meter = create_meter(&ctx, "DB-0011", Some(0.65), Some(1.0), PROJECT);

    let err = call(
        &ctx,
        "meter_reading_upsert",
        json!({
            "meterId": meter,
            "period": "2026-13",
            "prevReading": 1000.0,
            "currReading": 1200.0,
            "partyCode": PARTY,
        }),
    )
    .expect_err("13 月应被拒");
    assert_eq!(err.code, "invalid_args", "{err:?}");
    assert!(
        err.message.contains("01–12") || err.message.contains("YYYY-MM"),
        "{err:?}"
    );
    assert_eq!(count_rows(&ctx, "meter_readings"), 0);
    assert_eq!(count_rows(&ctx, "documents"), 0);
}

// 10. 读数列表：表号 / 电站 / 区间 / 单月四种过滤
#[test]
fn reading_list_filters_by_meter_project_and_period() {
    let (_dir, ctx) = ctx();
    let meter = create_meter(&ctx, "DB-0012", Some(0.65), Some(1.0), PROJECT);
    upsert_reading(&ctx, &meter, "2026-10", 900.0, 1000.0);
    upsert_reading(&ctx, &meter, "2026-11", 1000.0, 1100.0);

    let by_meter = call(&ctx, "meter_reading_list", json!({ "meterNo": "DB-0012" })).unwrap();
    assert_eq!(
        by_meter["readings"].as_array().unwrap().len(),
        2,
        "{by_meter}"
    );

    // 区间语义与 meter_period_list 统一：`from`/`to` 两端都含该月
    let by_range = call(
        &ctx,
        "meter_reading_list",
        json!({ "meterNo": "DB-0012", "from": "2026-10", "to": "2026-11" }),
    )
    .unwrap();
    assert_eq!(
        by_range["readings"].as_array().unwrap().len(),
        2,
        "两端都含该月的区间应留 10/11 两个月：{by_range}"
    );

    let one_month = call(
        &ctx,
        "meter_reading_list",
        json!({ "meterNo": "DB-0012", "from": "2026-11", "to": "2026-11" }),
    )
    .unwrap();
    let list = one_month["readings"].as_array().unwrap();
    assert_eq!(list.len(), 1, "from=to 就是单月：{one_month}");
    assert_eq!(list[0]["period"], "2026-11");

    let by_single = call(
        &ctx,
        "meter_reading_list",
        json!({ "meterNo": "DB-0012", "period": "2026-10" }),
    )
    .unwrap();
    assert_eq!(
        by_single["readings"].as_array().unwrap().len(),
        1,
        "{by_single}"
    );

    let by_project = call(
        &ctx,
        "meter_reading_list",
        json!({ "projectCode": PROJECT }),
    )
    .unwrap();
    assert_eq!(
        by_project["readings"].as_array().unwrap().len(),
        2,
        "{by_project}"
    );

    let missing = call(&ctx, "meter_reading_list", json!({ "meterNo": "DB-9999" })).unwrap();
    assert!(
        missing["readings"].as_array().unwrap().is_empty(),
        "{missing}"
    );
}

// 11. 快照类字段不许逐条覆盖：电价/倍率/分成传了就明确拒，且零写入
#[test]
fn snapshot_override_keys_are_rejected() {
    let (_dir, ctx) = ctx();
    let meter = create_meter(&ctx, "DB-0013", Some(0.65), Some(1.0), PROJECT);

    let err = call(
        &ctx,
        "meter_reading_upsert",
        json!({
            "meterId": meter,
            "period": "2026-11",
            "prevReading": 1000.0,
            "currReading": 1200.0,
            "partyCode": PARTY,
            "price": 0.70,
        }),
    )
    .expect_err("逐条覆盖电价应被拒");
    assert_eq!(err.code, "invalid_args", "{err:?}");
    assert!(err.message.contains("快照"), "{err:?}");
    assert_eq!(count_rows(&ctx, "meter_readings"), 0);
    assert_eq!(count_rows(&ctx, "documents"), 0);
}

// 12. meter_list 带读数统计：有读数 → N 期 + 最近账期；没读数 → 0 / null
#[test]
fn meter_list_exposes_reading_count_and_last_period() {
    let (_dir, ctx) = ctx();
    let used = create_meter(&ctx, "DB-0014", Some(0.65), Some(1.0), PROJECT);
    create_meter(&ctx, "DB-0015", Some(0.65), Some(1.0), PROJECT);

    upsert_reading(&ctx, &used, "2026-10", 900.0, 1000.0);
    upsert_reading(&ctx, &used, "2026-11", 1000.0, 1100.0);

    let rows = call(&ctx, "meter_list", json!({ "projectCode": PROJECT })).unwrap();
    let list = rows["meters"].as_array().unwrap();
    assert_eq!(list.len(), 2, "{rows}");

    let with_readings = list
        .iter()
        .find(|m| m["meterNo"] == "DB-0014")
        .expect("缺 DB-0014");
    assert_eq!(
        with_readings["readingCount"].as_i64(),
        Some(2),
        "{with_readings}"
    );
    assert_eq!(with_readings["lastPeriod"], "2026-11", "{with_readings}");
    // 服务层聚合出的统计与直接查视图/表一致（反向核对，不是命令层算的）
    let (count, last) = ctx
        .db
        .with_conn(|conn| {
            Ok(conn.query_row(
                "SELECT COUNT(*), MAX(period) FROM meter_readings WHERE meter_id = ?1",
                [used.as_str()],
                |r| Ok((r.get::<_, i64>(0)?, r.get::<_, Option<String>>(1)?)),
            )?)
        })
        .expect("查读数统计失败");
    assert_eq!(count, 2);
    assert_eq!(last.as_deref(), Some("2026-11"));

    let untouched = list
        .iter()
        .find(|m| m["meterNo"] == "DB-0015")
        .expect("缺 DB-0015");
    assert_eq!(untouched["readingCount"].as_i64(), Some(0), "{untouched}");
    assert!(
        untouched["lastPeriod"].is_null(),
        "无读数应为 null：{untouched}"
    );
}

// 13. 区间下推：窗口外的行必须一行都不出现（反向断言），且 limit 不再靠内存截断
#[test]
fn reading_list_window_excludes_rows_outside_range() {
    let (_dir, ctx) = ctx();
    let meter = create_meter(&ctx, "DB-0016", Some(0.65), Some(1.0), PROJECT);
    for (period, prev, curr) in [
        ("2026-09", 700.0, 800.0),
        ("2026-10", 800.0, 900.0),
        ("2026-11", 900.0, 1000.0),
        ("2026-12", 1000.0, 1100.0),
    ] {
        upsert_reading(&ctx, &meter, period, prev, curr);
    }

    let window = call(
        &ctx,
        "meter_reading_list",
        json!({ "meterNo": "DB-0016", "from": "2026-10", "to": "2026-11" }),
    )
    .unwrap();
    let list = window["readings"].as_array().unwrap();
    assert_eq!(list.len(), 2, "窗口内应恰 2 行：{window}");
    for row in list {
        let period = row["period"].as_str().unwrap();
        assert!(
            ("2026-10"..="2026-11").contains(&period),
            "区间外行漏出来了：{period}"
        );
    }
    // 反向断言：把窗口挪到只有 12 月，前面三个月一行都不许出现
    let december_only = call(
        &ctx,
        "meter_reading_list",
        json!({ "meterNo": "DB-0016", "from": "2026-12", "to": "2026-12" }),
    )
    .unwrap();
    let list = december_only["readings"].as_array().unwrap();
    assert_eq!(list.len(), 1, "只该剩 12 月：{december_only}");
    assert_eq!(list[0]["period"], "2026-12");
    assert!(
        !december_only["readings"]
            .as_array()
            .unwrap()
            .iter()
            .any(|r| r["period"] == "2026-11"),
        "11 月的行不该在这个窗口里出现"
    );

    let limit_one = call(
        &ctx,
        "meter_reading_list",
        json!({ "meterNo": "DB-0016", "limit": 1 }),
    )
    .unwrap();
    assert_eq!(
        limit_one["readings"].as_array().unwrap().len(),
        1,
        "limit 应下推到服务层：{limit_one}"
    );
}

// 14. 电站过滤下推：两只表分属两个电站，按电站查互不串行
#[test]
fn reading_list_does_not_leak_across_projects() {
    let (_dir, ctx) = ctx();
    let a = create_meter(&ctx, "DB-0017", Some(0.65), Some(1.0), PROJECT);
    let b = create_meter(&ctx, "DB-0018", Some(0.65), Some(1.0), "GY-2026-002");
    upsert_reading(&ctx, &a, "2026-11", 1000.0, 1200.0);
    upsert_reading(&ctx, &b, "2026-11", 1000.0, 1200.0);

    let mine = call(
        &ctx,
        "meter_reading_list",
        json!({ "projectCode": PROJECT }),
    )
    .unwrap();
    let list = mine["readings"].as_array().unwrap();
    assert_eq!(list.len(), 1, "只该有本项目一只表的读数：{mine}");
    assert_eq!(list[0]["meterId"], a.as_str());

    let other = call(
        &ctx,
        "meter_reading_list",
        json!({ "projectCode": "GY-2026-002" }),
    )
    .unwrap();
    let list = other["readings"].as_array().unwrap();
    assert_eq!(list.len(), 1, "{other}");
    assert_eq!(list[0]["meterId"], b.as_str());

    let both = call(&ctx, "meter_reading_list", json!({})).unwrap();
    assert_eq!(both["readings"].as_array().unwrap().len(), 2, "{both}");
}

// 15. 超上限：服务层直接报错，命令层只改错误码、文案原样带出（不静默截断）
#[test]
fn reading_list_over_limit_reports_service_message_verbatim() {
    let (_dir, ctx) = ctx();
    let meter = create_meter(&ctx, "DB-0019", Some(0.65), Some(1.0), PROJECT);

    // 直接灌 2001 条读数（只为压上限；周期跨 166 年保证 UNIQUE(meter_id, period) 不冲突）
    let inserted = ctx
        .db
        .with_conn(|conn| {
            Ok(conn.execute(
                "INSERT INTO meter_readings
                   (id, meter_id, period, prev_reading, curr_reading,
                    price_snapshot, ratio_snapshot, share_ratio, note, created_at, updated_at)
                 WITH RECURSIVE seq(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM seq WHERE i < 2001)
                 SELECT 'rdg-bulk-' || i, ?1,
                        printf('%04d-%02d', 1900 + (i / 12), (i % 12) + 1),
                        0, 1, 0.65, 1.0, 0.0, '', '2026-11-26T00:00:00Z', '2026-11-26T00:00:00Z'
                   FROM seq",
                [meter.as_str()],
            )?)
        })
        .expect("灌读数失败");
    assert_eq!(inserted, 2001);

    let err = call(&ctx, "meter_reading_list", json!({})).expect_err("应超上限报错");
    assert_eq!(err.code, "invalid_args", "{err:?}");
    assert!(err.message.contains("2000"), "文案应带上限值：{err:?}");
    assert!(
        err.message.contains("from/to") && err.message.contains("静默截断"),
        "文案应原样带出服务层指路：{err:?}"
    );

    // 缩小窗口后不再超限（下推生效），且只回窗口内那一行
    let narrowed = call(
        &ctx,
        "meter_reading_list",
        json!({ "meterNo": "DB-0019", "from": "1900-02", "to": "1900-03" }),
    )
    .expect("窄窗口应能查");
    assert_eq!(
        narrowed["readings"].as_array().unwrap().len(),
        2,
        "{narrowed}"
    );
}

// ---------------------------------------------------------------------------
// A6 / #111：命令层不得伪造默认值——「只改备注」必须可达（P3-10 修复回归）
// ---------------------------------------------------------------------------

/// 把读数开的电费单全额核销（走命令层：`payment_create` + `settlement_create`）。
fn settle_document(ctx: &CoreContext, doc_id: &str, amount_cents: i64) {
    let pay = call(
        ctx,
        "payment_create",
        json!({
            "direction": "in",
            "payDate": "2026-11-26",
            "account": "农行",
            "amountCents": amount_cents,
            "partyCode": PARTY,
            "projectCode": PROJECT,
            "note": "A6 回归：电费收款",
        }),
    )
    .expect("建收付款失败");
    let payment_id = pay["payment"]["id"].as_str().expect("缺收付款 id");
    call(
        ctx,
        "settlement_create",
        json!({
            "documentId": doc_id,
            "paymentId": payment_id,
            "amountCents": amount_cents,
            "note": "A6 回归：核销",
        }),
    )
    .expect("核销失败");
}

/// 只带 `note` 地 upsert（不传 prev/curr/partyCode），返回结果。
fn note_only_upsert(
    ctx: &CoreContext,
    meter_id: &str,
    period: &str,
    note: &str,
) -> Result<Value, voucher_api::ApiError> {
    call(
        ctx,
        "meter_reading_upsert",
        json!({ "meterId": meter_id, "period": period, "note": note }),
    )
}

// 16. 只传 note（未核销）：成功，读数与金额都不动
#[test]
fn note_only_upsert_keeps_amount_on_unsettled_reading() {
    let (_dir, ctx) = ctx();
    let meter = create_meter(&ctx, "DB-0030", Some(0.65), Some(1.0), PROJECT);
    let out = upsert_reading(&ctx, &meter, "2026-11", 1000.0, 1200.0);
    assert_eq!(out["amountCents"], 13_000, "{out}");
    let doc_id = out["reading"]["documentId"].as_str().unwrap().to_string();
    let (qty_before, amount_before, share_before) = view_row(&ctx, "DB-0030", "2026-11");

    let after = note_only_upsert(&ctx, &meter, "2026-11", "现场已核对").expect("只改备注应成功");

    assert_eq!(after["reading"]["note"], "现场已核对", "{after}");
    assert_eq!(
        after["reading"]["prevReading"].as_f64(),
        Some(1000.0),
        "{after}"
    );
    assert_eq!(
        after["reading"]["currReading"].as_f64(),
        Some(1200.0),
        "{after}"
    );
    assert_eq!(after["amountCents"], 13_000, "金额不该变：{after}");
    assert_eq!(after["reading"]["documentId"], doc_id.as_str());
    let (qty_after, amount_after, share_after) = view_row(&ctx, "DB-0030", "2026-11");
    assert_eq!(
        (qty_before, amount_before, share_before),
        (qty_after, amount_after, share_after),
        "视图三值不该变"
    );
    assert_eq!(count_rows(&ctx, "documents"), 1, "不该多开单据");
}

// 17. 只传 note（已核销）：成功——修复前这里必红（缺省 0.0 被当成改读数）
#[test]
fn note_only_upsert_succeeds_on_settled_reading() {
    let (_dir, ctx) = ctx();
    let meter = create_meter(&ctx, "DB-0031", Some(0.65), Some(1.0), PROJECT);
    let out = upsert_reading(&ctx, &meter, "2026-11", 1000.0, 1200.0);
    let doc_id = out["reading"]["documentId"].as_str().unwrap().to_string();
    settle_document(&ctx, &doc_id, 13_000);
    let status = call(&ctx, "document_status", json!({ "id": doc_id.clone() })).unwrap();
    assert_eq!(status["statusCode"], "settled", "{status}");

    let after =
        note_only_upsert(&ctx, &meter, "2026-11", "已核销后补备注").expect("已核销只改备注应成功");

    assert_eq!(after["reading"]["note"], "已核销后补备注", "{after}");
    assert_eq!(
        after["reading"]["prevReading"].as_f64(),
        Some(1000.0),
        "{after}"
    );
    assert_eq!(
        after["reading"]["currReading"].as_f64(),
        Some(1200.0),
        "{after}"
    );
    assert_eq!(after["amountCents"], 13_000, "金额不该变：{after}");
    let status_after = call(&ctx, "document_status", json!({ "id": doc_id })).unwrap();
    assert_eq!(status_after["statusCode"], "settled", "{status_after}");
    assert_eq!(status_after["amountCents"], 13_000, "{status_after}");
}

// 18. note + 改 curr（已核销）：拒绝且原文含「已核销」
#[test]
fn settled_reading_rejects_amount_change_even_with_note() {
    let (_dir, ctx) = ctx();
    let meter = create_meter(&ctx, "DB-0032", Some(0.65), Some(1.0), PROJECT);
    let out = upsert_reading(&ctx, &meter, "2026-11", 1000.0, 1200.0);
    let doc_id = out["reading"]["documentId"].as_str().unwrap().to_string();
    settle_document(&ctx, &doc_id, 13_000);

    let err = call(
        &ctx,
        "meter_reading_upsert",
        json!({
            "meterId": meter,
            "period": "2026-11",
            "currReading": 1300.0,
            "note": "顺手改读数",
        }),
    )
    .expect_err("已核销改读数应被拒");
    assert_eq!(err.code, "invalid_args", "{err:?}");
    assert!(err.message.contains("已核销"), "应点名已核销：{err:?}");
    assert!(err.message.contains("只能改备注"), "{err:?}");

    // 被拒后：读数没动、单据金额没动
    let rows = call(
        &ctx,
        "meter_reading_list",
        json!({ "meterId": meter.clone() }),
    )
    .unwrap();
    let row = &rows["readings"][0];
    assert_eq!(row["currReading"].as_f64(), Some(1200.0), "{rows}");
    let status = call(&ctx, "document_status", json!({ "id": doc_id })).unwrap();
    assert_eq!(status["amountCents"], 13_000, "{status}");
}

// 19. 只传 note 但电表不存在：not_found 且零写入
#[test]
fn note_only_upsert_on_unknown_meter_is_not_found_and_writes_nothing() {
    let (_dir, ctx) = ctx();
    let before = (
        count_rows(&ctx, "meters"),
        count_rows(&ctx, "meter_readings"),
        count_rows(&ctx, "documents"),
    );

    let err = note_only_upsert(&ctx, "meter-does-not-exist", "2026-11", "幽灵备注")
        .expect_err("电表不存在应报 not_found");
    assert_eq!(err.code, "not_found", "{err:?}");

    let after = (
        count_rows(&ctx, "meters"),
        count_rows(&ctx, "meter_readings"),
        count_rows(&ctx, "documents"),
    );
    assert_eq!(before, after, "不该落任何行");
}

// 20. 新建读数不传读数：invalid_args，绝不把缺省当 0 造 0 元单
#[test]
fn creating_reading_without_values_is_invalid_not_zero_amount() {
    let (_dir, ctx) = ctx();
    let meter = create_meter(&ctx, "DB-0033", Some(0.65), Some(1.0), PROJECT);

    let err = call(
        &ctx,
        "meter_reading_upsert",
        json!({ "meterId": meter, "period": "2026-11", "partyCode": PARTY, "note": "只给备注" }),
    )
    .expect_err("新建缺读数应被拒");
    assert_eq!(err.code, "invalid_args", "{err:?}");
    assert!(err.message.contains("prevReading"), "{err:?}");
    assert_eq!(count_rows(&ctx, "meter_readings"), 0);
    assert_eq!(count_rows(&ctx, "documents"), 0);
}

// 21. 建电表不传 projectCode：invalid_args（此前会静默建成「不属于任何电站」）
#[test]
fn creating_meter_without_project_is_invalid() {
    let (_dir, ctx) = ctx();
    let err = call(
        &ctx,
        "meter_create",
        json!({ "meterNo": "DB-0034", "price": 0.65, "ratio": 1.0 }),
    )
    .expect_err("缺电站应被拒");
    assert_eq!(err.code, "invalid_args", "{err:?}");
    assert!(err.message.contains("projectCode"), "{err:?}");
    assert_eq!(count_rows(&ctx, "meters"), 0);
}

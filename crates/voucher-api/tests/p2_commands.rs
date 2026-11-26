//! P2 聚合视图命令层端到端：dispatch → core（`services::aggregate`）→ 视图。
//!
//! 覆盖验收四件事：五条聚合命令各一例（含 `meter_period_list` 报 `not_implemented`、
//! `aggregate_totals` 与列表一致）、`biz_type_list` 下发 8 + 5、`document_list` /
//! `payment_list` 的 `voucherId` 透传命中与不命中。
//!
//! 断言一律用**整数分**与**视图口径**（`amount - adj - settled`），不复算业务公式。

use std::sync::OnceLock;

use serde_json::{json, Value};
use voucher_api::{dispatch, CoreContext};

fn force_secrets() {
    static INIT: OnceLock<()> = OnceLock::new();
    INIT.get_or_init(|| {
        std::env::set_var(
            "CENTER_SECRETS_FILE",
            std::env::temp_dir().join(format!(
                "voucher-p2-commands-secrets-{}.json",
                std::process::id()
            )),
        );
    });
}

fn ctx() -> (tempdir::TempDir, CoreContext) {
    force_secrets();
    let dir = tempdir::TempDir::new("voucher-p2-commands");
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

/// 建一张单据，返回单据 id。
fn create_doc(ctx: &CoreContext, direction: &str, biz_type: &str, amount_cents: i64) -> String {
    let v = call(
        ctx,
        "document_create",
        json!({
            "direction": direction,
            "bizType": biz_type,
            "docDate": "2026-11-01",
            "partyCode": "01-001",
            "projectCode": "GY-2026-001",
            "amountCents": amount_cents,
        }),
    )
    .expect("建单失败");
    v["document"]["id"]
        .as_str()
        .expect("缺 document.id")
        .to_string()
}

/// 录一笔收付款，带一条核销分配。
fn create_payment_with_settlement(
    ctx: &CoreContext,
    direction: &str,
    amount_cents: i64,
    document_id: &str,
    settle_cents: i64,
) -> String {
    let v = call(
        ctx,
        "payment_create",
        json!({
            "direction": direction,
            "payDate": "2026-11-05",
            "account": "银行",
            "amountCents": amount_cents,
            "partyCode": "01-001",
            "projectCode": "GY-2026-001",
            "allocations": [{ "documentId": document_id, "amountCents": settle_cents }],
        }),
    )
    .expect("录收付款失败");
    v["payment"]["id"]
        .as_str()
        .expect("缺 payment.id")
        .to_string()
}

/// 直插一张凭证（`documents.voucher_id` 有外键，测试里必须真有这几行）。
fn insert_voucher(ctx: &CoreContext, voucher_no: &str) -> i64 {
    ctx.db
        .with_conn(|conn| {
            conn.execute(
                "INSERT INTO vouchers (voucher_no, voucher_date, description, created_at, updated_at) \
                 VALUES (?1, ?2, ?3, ?4, ?5)",
                [
                    voucher_no,
                    "2026-11-01",
                    "P2 命令层测试",
                    "2026-11-01T00:00:00Z",
                    "2026-11-01T00:00:00Z",
                ],
            )?;
            Ok(conn.last_insert_rowid())
        })
        .expect("插入凭证失败")
}

#[test]
fn counterparty_arap_reports_unsettled_and_totals_agree() {
    let (_dir, ctx) = ctx();
    let doc = create_doc(&ctx, "receivable", "工程款", 100_000);
    create_payment_with_settlement(&ctx, "in", 100_000, &doc, 60_000);

    let rows = call(&ctx, "counterparty_arap_list", json!({})).expect("ARAP 列表失败");
    let row = rows
        .as_array()
        .expect("ARAP 应为数组")
        .iter()
        .find(|r| r["partyCode"] == "01-001")
        .expect("缺 01-001 行");

    assert_eq!(row["receivableCents"], 100_000, "应收原额");
    assert_eq!(row["receivedCents"], 60_000, "已收");
    assert_eq!(
        row["receivableUnsettledCents"], 40_000,
        "未收 = 100000-0-60000"
    );
    assert_eq!(row["receivableDocs"], 1);
    assert_eq!(row["receivableOpenDocs"], 1, "未结清，计一张 open");
    assert_eq!(row["payableUnsettledCents"], 0);
    assert_eq!(row["netUnsettledCents"], 40_000);

    // 合计必须与列表逐项相加一致（防第二套算法）
    let totals = call(&ctx, "aggregate_totals", json!({})).expect("合计失败");
    assert_eq!(totals["receivableUnsettledCents"], 40_000);
    assert_eq!(totals["payableUnsettledCents"], 0);
    assert_eq!(totals["netUnsettledCents"], 40_000);
    assert_eq!(totals["unassignedReceivableDocs"], 0);
    assert_eq!(totals["unassignedProjectDocs"], 0);
}

#[test]
fn project_pl_excludes_electricity_and_reports_gross_profit() {
    let (_dir, ctx) = ctx();
    create_doc(&ctx, "receivable", "工程款", 100_000);
    create_doc(&ctx, "payable", "材料", 60_000);
    // 电费不进项目收入（方案 Q2 的拍板结论），单独进电站页
    create_doc(&ctx, "receivable", "电费", 50_000);

    let rows = call(&ctx, "project_pl_list", json!({ "type": "GY" })).expect("项目毛利失败");
    let row = rows
        .as_array()
        .expect("项目毛利应为数组")
        .iter()
        .find(|r| r["projectCode"] == "GY-2026-001")
        .expect("缺 GY-2026-001 行");

    assert_eq!(row["revenueCents"], 100_000, "电费不得计入项目收入");
    assert_eq!(row["costCents"], 60_000);
    assert_eq!(row["grossProfitCents"], 40_000);
    assert_eq!(row["marginBp"], 4_000, "40.00% 用整数万分比");
    assert_eq!(row["revenueDocs"], 1);
    assert_eq!(row["costDocs"], 1);
}

#[test]
fn station_cash_reports_electricity_gap_and_leaves_payback_null() {
    let (_dir, ctx) = ctx();
    let doc = create_doc(&ctx, "receivable", "电费", 50_000);
    create_payment_with_settlement(&ctx, "in", 20_000, &doc, 20_000);

    let rows = call(&ctx, "station_cash_list", json!({})).expect("电站列表失败");
    let row = rows
        .as_array()
        .expect("电站应为数组")
        .iter()
        .find(|r| r["projectCode"] == "GY-2026-001")
        .expect("缺 GY-2026-001 行");

    assert_eq!(row["electricityReceivableCents"], 50_000);
    assert_eq!(row["electricityReceivedCents"], 20_000);
    assert_eq!(row["electricityUnsettledCents"], 30_000);
    assert_eq!(row["cashInCents"], 20_000);
    assert_eq!(row["cashOutCents"], 0);
    assert!(
        row["paybackBp"].is_null(),
        "paybackBp 在 P2 必须是 null（依赖 P4 的两列）"
    );
}

#[test]
fn meter_period_is_not_implemented_before_p3() {
    let (_dir, ctx) = ctx();
    let err = call(&ctx, "meter_period_list", json!({ "period": "2026-11" }))
        .expect_err("P3 前必须报错，不得返回空数组");
    assert_eq!(err.code, "not_implemented", "错误码应为 not_implemented");
    assert!(
        err.message.contains("P3") || err.message.contains("meter_period"),
        "错误文案应指明未实装对象，实际：{}",
        err.message
    );
}

#[test]
fn biz_type_list_exposes_backend_whitelist() {
    let (_dir, ctx) = ctx();
    let out = call(&ctx, "biz_type_list", json!({})).expect("白名单下发失败");

    let biz = out["bizTypes"].as_array().expect("bizTypes 应为数组");
    assert_eq!(biz.len(), 8, "biz_type CHECK 是八值");
    for expected in [
        "工程款",
        "并网款",
        "材料",
        "施工",
        "业务",
        "运输",
        "上料",
        "电费",
    ] {
        assert!(biz.iter().any(|v| v == expected), "缺 bizType {expected}");
    }

    let subs = out["stockSubTypes"]
        .as_array()
        .expect("stockSubTypes 应为数组");
    assert_eq!(subs.len(), 5, "库存子类型是五值");
    for expected in ["领用出库", "采购入库", "退货入库", "盘亏", "盘盈"] {
        assert!(subs.iter().any(|v| v == expected), "缺 subType {expected}");
    }
}

#[test]
fn document_list_filters_by_voucher_id() {
    let (_dir, ctx) = ctx();
    let voucher_id = insert_voucher(&ctx, "V-P2-0001");

    let attached = call(
        &ctx,
        "document_create",
        json!({
            "direction": "receivable",
            "bizType": "工程款",
            "docDate": "2026-11-01",
            "partyCode": "01-001",
            "amountCents": 10_000,
            "voucherId": voucher_id,
        }),
    )
    .expect("建单（挂凭证）失败");
    assert_eq!(attached["document"]["voucherId"], voucher_id);
    let spare = create_doc(&ctx, "receivable", "材料", 5_000);

    let hit =
        call(&ctx, "document_list", json!({ "voucherId": voucher_id })).expect("按凭证筛单据失败");
    let hit = hit.as_array().expect("document_list 应为数组");
    assert_eq!(hit.len(), 1, "应只命中挂了该凭证的那一张");
    assert_eq!(
        hit[0]["document"]["id"],
        attached["document"]["id"].as_str().unwrap(),
        "document_list 返回 DocumentView（单据在 document 里）"
    );

    let miss =
        call(&ctx, "document_list", json!({ "voucherId": 999_999 })).expect("不命中也应正常返回");
    assert!(miss.as_array().unwrap().is_empty(), "不存在的凭证应返回空");

    // 不带 voucherId 时行为不变：两张都在
    let all = call(&ctx, "document_list", json!({})).expect("无过滤列表失败");
    assert_eq!(all.as_array().unwrap().len(), 2);
    assert!(all
        .as_array()
        .unwrap()
        .iter()
        .any(|d| d["document"]["id"] == spare.as_str()));
}

#[test]
fn payment_list_filters_by_voucher_id() {
    let (_dir, ctx) = ctx();
    let voucher_id = insert_voucher(&ctx, "V-P2-0002");
    let doc = create_doc(&ctx, "receivable", "工程款", 10_000);

    let attached = call(
        &ctx,
        "payment_create",
        json!({
            "direction": "in",
            "payDate": "2026-11-05",
            "amountCents": 10_000,
            "partyCode": "01-001",
            "voucherId": voucher_id,
            "allocations": [{ "documentId": doc, "amountCents": 10_000 }],
        }),
    )
    .expect("录收付款（挂凭证）失败");
    assert_eq!(attached["payment"]["voucherId"], voucher_id);
    // 第二笔不带核销（核销金额必须为正，不能拿 0 凑数）
    call(
        &ctx,
        "payment_create",
        json!({
            "direction": "in",
            "payDate": "2026-11-06",
            "amountCents": 5_000,
            "partyCode": "01-001",
        }),
    )
    .expect("录第二笔收付款失败");

    let hit =
        call(&ctx, "payment_list", json!({ "voucherId": voucher_id })).expect("按凭证筛收付款失败");
    let hit = hit.as_array().expect("payment_list 应为数组");
    assert_eq!(hit.len(), 1);
    assert_eq!(
        hit[0]["payment"]["id"],
        attached["payment"]["id"].as_str().unwrap()
    );

    let miss = call(&ctx, "payment_list", json!({ "voucherId": 999_999 })).expect("不命中也应正常");
    assert!(miss.as_array().unwrap().is_empty());

    let all = call(&ctx, "payment_list", json!({})).expect("无过滤列表失败");
    assert_eq!(all.as_array().unwrap().len(), 2);
}

//! P2 聚合视图命令层端到端：dispatch → core（`services::aggregate`）→ 视图。
//!
//! 覆盖验收四件事：五条聚合命令各一例（`meter_period_list` 自 P3（t40）起查 `v_meter_period`、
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
    let doc = create_doc(&ctx, "receivable", "工商业安装款", 100_000);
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
    create_doc(&ctx, "receivable", "工商业安装款", 100_000);
    create_doc(&ctx, "payable", "材料", 60_000);
    // 电费不进项目收入（方案 Q2 的拍板结论），单独进电站页
    create_doc(&ctx, "receivable", "电费", 50_000);

    let rows = call(&ctx, "project_pl_list", json!({ "typeCode": "GY" })).expect("项目毛利失败");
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

// P3（t40）起 `meter_period_list` 查 `v_meter_period`：期间窗口按 `Period`（from/to，左闭右开），
// 空库返回空数组；未实装时的 `not_implemented` 分支已随表落地撤掉。
#[test]
fn meter_period_reads_view_after_p3() {
    let (_dir, ctx) = ctx();
    let rows = call(
        &ctx,
        "meter_period_list",
        json!({ "period": { "from": "2026-11", "to": "2026-12" } }),
    )
    .expect("P3 起应查视图");
    let list = rows.as_array().expect("应回数组");
    assert!(list.is_empty(), "空库不应有电表读数行：{rows}");
}

#[test]
fn biz_type_list_exposes_backend_whitelist() {
    let (_dir, ctx) = ctx();
    let out = call(&ctx, "biz_type_list", json!({})).expect("白名单下发失败");

    let biz = out["bizTypes"].as_array().expect("bizTypes 应为数组");
    // P5-c（2026-11-27 用户拍板）：8 值 → 台账 21 分类，命令层下发必须与 schema 白名单同源。
    assert_eq!(biz.len(), 21, "biz_type CHECK 已扩到 21 值");
    for expected in [
        "工商业安装款",
        "并网款",
        "运维服务",
        "材料",
        "施工外包",
        "上料",
        "业务费",
        "运费",
        "合作方分成",
        "自持电站建设",
        "并网费用",
        "电站运维成本",
        "电站租金",
        "职工薪酬",
        "业务招待",
        "车辆费用",
        "施工意外险",
        "其他报销",
        "电费",
        "往来款",
        "未分类",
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
            "bizType": "工商业安装款",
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
    let doc = create_doc(&ctx, "receivable", "工商业安装款", 10_000);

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

// ---------------------------------------------------------------------------
// B2 收口：词表下沉后端（`party_category_list` / `project_type_list`）
// 与筛选真正生效（`typeCode`、`category`）——这三条要能拦住 B1/B2 那类错。
// ---------------------------------------------------------------------------

/// 后端下发的 11 个类别：码与标签都必须与主数据常量逐字一致。
///
/// 刻意把期望值写死在测试里：这份词表是**对外契约**，改了就得连测试一起改，
/// 而不是像 B2 那样前后各抄一份、错了也无人发现。
const EXPECTED_CATEGORIES: &[(&str, &str)] = &[
    ("01", "工商业客户-企业"),
    ("02", "工商业客户-个人"),
    ("03", "施工"),
    ("04", "业务"),
    ("05", "供应商"),
    ("06", "资方/品牌方"),
    ("07", "电网公司"),
    ("08", "职员"),
    ("09", "户用EPC分包"),
    ("10", "其他"),
    ("11", "银行/金融机构"),
];

const EXPECTED_PROJECT_TYPES: &[(&str, &str)] = &[
    ("GY", "工商业安装"),
    ("ZC", "自持项目"),
    ("CQ", "电站长期经营权"),
    ("DQ", "电站短期经营权"),
    ("DL", "户用代理"),
    ("HZ", "合资项目"),
    ("XM", "项目公司"),
];

#[test]
fn party_category_list_exposes_backend_taxonomy() {
    let (_dir, ctx) = ctx();
    let items = call(&ctx, "party_category_list", json!({})).expect("类别字典失败");
    let items = items.as_array().expect("应为数组");
    assert_eq!(items.len(), 11, "主数据类别是 11 类");
    for (i, (code, label)) in EXPECTED_CATEGORIES.iter().enumerate() {
        assert_eq!(items[i]["code"], *code, "第 {i} 项码");
        assert_eq!(items[i]["label"], *label, "第 {i} 项标签（码 {code}）");
    }
}

#[test]
fn project_type_list_exposes_backend_taxonomy() {
    let (_dir, ctx) = ctx();
    let items = call(&ctx, "project_type_list", json!({})).expect("项目类型字典失败");
    let items = items.as_array().expect("应为数组");
    assert_eq!(items.len(), 7, "项目类型是 7 类");
    for (i, (code, label)) in EXPECTED_PROJECT_TYPES.iter().enumerate() {
        assert_eq!(items[i]["code"], *code, "第 {i} 项码");
        assert_eq!(items[i]["label"], *label, "第 {i} 项标签（码 {code}）");
    }
    // B3 的直接回归：CQ 不是「村企」
    let cq = items.iter().find(|v| v["code"] == "CQ").expect("缺 CQ");
    assert_eq!(cq["label"], "电站长期经营权", "CQ 必须由后端定名");
}

#[test]
fn arap_row_carries_category_label_consistent_with_code() {
    let (_dir, ctx) = ctx();
    // 01-001 企业客户、02-001 个人客户，两类各一张单
    call(
        &ctx,
        "document_create",
        json!({
            "direction": "receivable",
            "bizType": "工商业安装款",
            "docDate": "2026-11-01",
            "partyCode": "01-001",
            "amountCents": 10_000,
        }),
    )
    .expect("建单 01 失败");
    call(
        &ctx,
        "document_create",
        json!({
            "direction": "receivable",
            "bizType": "工商业安装款",
            "docDate": "2026-11-01",
            "partyCode": "02-001",
            "amountCents": 20_000,
        }),
    )
    .expect("建单 02 失败");

    let dict = call(&ctx, "party_category_list", json!({})).expect("类别字典失败");
    let dict = dict.as_array().expect("应为数组");

    let rows = call(&ctx, "counterparty_arap_list", json!({})).expect("ARAP 失败");
    let rows = rows.as_array().expect("ARAP 应为数组");
    assert!(!rows.is_empty(), "种子 74 个往来对象，不应为空");

    for row in rows {
        let code = row["category"].as_str().expect("缺 category");
        let label = row["categoryLabel"]
            .as_str()
            .expect("ArapRow 必须带 categoryLabel（B2 根因）");
        let expected = dict
            .iter()
            .find(|d| d["code"] == code)
            .unwrap_or_else(|| panic!("类别码 {code} 不在后端字典里"));
        assert_eq!(
            label,
            expected["label"].as_str().unwrap(),
            "往来 {} 的 categoryLabel 与类别码 {code} 不一致",
            row["partyCode"]
        );
        assert_ne!(label, code, "标签不能退化成码（前端会显示「02」）");
    }

    // B2 里错得最狠的一条：02 曾经被前端叫「供应商」
    let personal = rows
        .iter()
        .find(|r| r["partyCode"] == "02-001")
        .expect("缺 02-001 行");
    assert_eq!(personal["categoryLabel"], "工商业客户-个人");
}

#[test]
fn project_pl_filters_by_type_code_and_excludes_other_types() {
    let (_dir, ctx) = ctx();
    // 两种类型各挂一张单：GY（工商业安装）与 ZC（自持项目）
    for (project, cents) in [("GY-2026-001", 100_000_i64), ("ZC-2026-001", 60_000)] {
        call(
            &ctx,
            "document_create",
            json!({
                "direction": "receivable",
                "bizType": "工商业安装款",
                "docDate": "2026-11-01",
                "partyCode": "01-001",
                "projectCode": project,
                "amountCents": cents,
            }),
        )
        .unwrap_or_else(|e| panic!("建单 {project} 失败：{}", e.message));
    }

    // 不带筛选：两种类型都在（证明后面的「只剩 GY」不是空列表假绿）
    let all = call(&ctx, "project_pl_list", json!({})).expect("全量项目毛利失败");
    let all = all.as_array().expect("应为数组");
    assert!(
        all.iter().any(|r| r["projectCode"] == "ZC-2026-001"),
        "不筛选时应含 ZC-2026-001"
    );

    // S3：`typeCode` 筛选必须真的过滤，而不只是「碰巧第一行对」
    let gy =
        call(&ctx, "project_pl_list", json!({ "typeCode": "GY" })).expect("按 typeCode 筛选失败");
    let gy = gy.as_array().expect("应为数组");
    assert!(!gy.is_empty(), "GY 有 37 个种子项目，不应为空");
    assert!(
        !gy.iter().any(|r| r["projectCode"] == "ZC-2026-001"),
        "选了 GY 却回了 ZC——筛选键被静默丢弃（B1）"
    );
    for row in gy {
        let code = row["projectCode"].as_str().expect("缺 projectCode");
        assert!(code.starts_with("GY-"), "非 GY 项目混入：{code}");
        assert_eq!(row["type"], "GY", "type 字段应为 GY：{code}");
    }
}

#[test]
fn counterparty_arap_filters_by_category() {
    let (_dir, ctx) = ctx();
    for party in ["01-001", "02-001"] {
        call(
            &ctx,
            "document_create",
            json!({
                "direction": "receivable",
                "bizType": "工商业安装款",
                "docDate": "2026-11-01",
                "partyCode": party,
                "amountCents": 10_000,
            }),
        )
        .unwrap_or_else(|e| panic!("建单 {party} 失败：{}", e.message));
    }

    let rows =
        call(&ctx, "counterparty_arap_list", json!({ "category": "02" })).expect("按类别筛选失败");
    let rows = rows.as_array().expect("应为数组");
    assert!(!rows.is_empty(), "02 类有种子对象，不应为空");
    for row in rows {
        assert_eq!(row["category"], "02", "选 02 却回了别的类别");
    }
    assert!(
        !rows.iter().any(|r| r["partyCode"] == "01-001"),
        "选 02 却回了 01-001——类别筛选没生效"
    );
}

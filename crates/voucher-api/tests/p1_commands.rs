//! P1 命令层端到端：dispatch → voucher-core 服务 → schema。
//!
//! 只验「命令接通、参数解包正确、错误能翻成人话」，业务口径的正反例在
//! `crates/voucher-core/tests/settlement_flow.rs` 里已经压过一遍，这里不重复。

use std::sync::OnceLock;

use serde_json::{json, Value};
use voucher_api::{dispatch, CoreContext};

fn force_secrets() {
    static INIT: OnceLock<()> = OnceLock::new();
    INIT.get_or_init(|| {
        // 进程级稳定路径：OnceLock 只设一次，不能绑在任一用例的 TempDir 上，
        // 否则该目录被删后其余并行用例会指向不存在的 secrets 文件。
        std::env::set_var(
            "CENTER_SECRETS_FILE",
            std::env::temp_dir().join(format!(
                "voucher-p1-commands-secrets-{}.json",
                std::process::id()
            )),
        );
    });
}

fn ctx() -> (tempdir::TempDir, CoreContext) {
    force_secrets();
    let dir = tempdir::TempDir::new("voucher-p1-commands");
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

fn arr(v: &Value) -> &Vec<Value> {
    v.as_array().expect("应为数组")
}

fn s(v: &Value) -> &str {
    v.as_str().expect("应为字符串")
}

/// 一张应收单的建单入参（100000 分 = 1000 元）。
fn receivable_doc(amount_cents: i64) -> Value {
    json!({
        "direction": "receivable",
        "bizType": "工程款",
        "docDate": "2026-11-26",
        "partyCode": "01-001",
        "projectCode": "GY-2026-001",
        "amountCents": amount_cents,
        "note": "一期工程款",
    })
}

#[test]
fn seed_apply_is_idempotent_and_master_data_is_preloaded() {
    let (_d, ctx) = ctx();

    // 启动时（CoreContext::init）已幂等导入 137 条，这里再调两次都应是 0 / 0。
    for _ in 0..2 {
        let out = call(&ctx, "party_seed_apply", json!({})).unwrap();
        assert_eq!(out["parties"], 0, "种子应已导入：{out}");
        assert_eq!(out["projects"], 0, "种子应已导入：{out}");
    }

    let parties = call(&ctx, "party_list", json!({})).unwrap();
    assert_eq!(arr(&parties).len(), 74, "附录 A 共 74 条往来");
    let jiang = parties
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["code"] == "08-001")
        .expect("08-001 应在种子里");
    assert_eq!(jiang["name"], "蒋永辉");

    let projects = call(&ctx, "project_master_list", json!({})).unwrap();
    assert_eq!(arr(&projects).len(), 63, "附录 B 共 63 条项目");
    let gy = projects
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["code"] == "GY-2026-001")
        .expect("GY-2026-001 应在种子里");
    assert_eq!(gy["name"], "安国市津桓商贸有限公司");

    // 类别过滤也走通（08 职员：蒋永辉在，且不带出别的类别）。
    let staff = call(&ctx, "party_list", json!({"category":"08"})).unwrap();
    assert!(!arr(&staff).is_empty());
    assert!(staff
        .as_array()
        .unwrap()
        .iter()
        .all(|p| p["category"] == "08"));

    // 非法类别由服务层白名单拦下，错误码仍是 invalid。
    let err = call(&ctx, "party_list", json!({"category":"99"})).unwrap_err();
    assert_eq!(err.code, "invalid", "{}", err.message);
}

#[test]
fn party_and_project_create_take_next_codes() {
    let (_d, ctx) = ctx();

    // 往来：先预览下号，再新建，编码必须一致；建完后下号继续 +1（不复用空号）。
    let next = call(&ctx, "party_next_code", json!({"category":"01"})).unwrap();
    let code = s(&next["code"]).to_string();
    assert!(code.starts_with("01-"), "{code}");
    let created = call(
        &ctx,
        "party_create",
        json!({"name":"验收-新增往来单位","category":"01","remark":"P1 命令层用例"}),
    )
    .unwrap();
    assert_eq!(created["code"], code.as_str());
    assert_eq!(created["categoryLabel"], "工商业客户-企业");
    // 未传 roles → 按类别给默认角色（01 → customer）
    assert_eq!(arr(&created["roles"]).len(), 1);
    assert_eq!(created["roles"][0], "customer");
    let next2 = call(&ctx, "party_next_code", json!({"category":"01"})).unwrap();
    assert_ne!(s(&next2["code"]), code.as_str());

    // 10 其他只作历史映射，不许新增。
    let err = call(
        &ctx,
        "party_create",
        json!({"name":"验收-其他","category":"10"}),
    )
    .unwrap_err();
    assert_eq!(err.code, "invalid");
    assert!(err.message.contains("10 其他"), "{}", err.message);

    // 项目：GY 2026 种子到 037，新项目应取 038。
    let project = call(
        &ctx,
        "project_master_create",
        json!({
            "type":"GY",
            "year":2026,
            "name":"验收-新增项目",
            "customerCode":"01-001",
            "capacityKw":585.0,
            "componentSpec":"585W",
            "signDate":"2026-11-26",
        }),
    )
    .unwrap();
    assert_eq!(project["code"], "GY-2026-038");
    assert_eq!(project["type"], "GY");
    assert_eq!(project["year"], 2026);

    // 列表按类型过滤，新项目在列。
    let gy = call(&ctx, "project_master_list", json!({"type":"GY"})).unwrap();
    assert!(gy
        .as_array()
        .unwrap()
        .iter()
        .any(|p| p["code"] == "GY-2026-038"));

    // 年份与签约日期矛盾时服务层拒绝（错误码 invalid，不是 500）。
    let err = call(
        &ctx,
        "project_master_create",
        json!({"type":"GY","year":2025,"signDate":"2026-11-26","name":"验收-年份矛盾"}),
    )
    .unwrap_err();
    assert_eq!(err.code, "invalid");
    assert!(err.message.contains("不一致"), "{}", err.message);
}

#[test]
fn document_payment_settlement_roundtrip() {
    let (_d, ctx) = ctx();

    // ① 建应收单 1000 元 → 未结清
    let doc = call(&ctx, "document_create", receivable_doc(100_000)).unwrap();
    let doc_id = s(&doc["document"]["id"]).to_string();
    assert_eq!(doc["statusCode"], "open");
    assert_eq!(doc["status"], "未结清");
    assert_eq!(doc["settledCents"], 0);
    assert_eq!(doc["unsettledCents"], 100_000);
    assert!(arr(&doc["settlements"]).is_empty());

    // ② 两笔收款 600 + 400，各自核销 → 结清
    let pay1 = call(
        &ctx,
        "payment_create",
        json!({
            "direction":"in","payDate":"2026-11-26","account":"农行","amountCents":60_000,
            "partyCode":"01-001","projectCode":"GY-2026-001","note":"首款",
        }),
    )
    .unwrap();
    let pay1_id = s(&pay1["payment"]["id"]).to_string();
    let s1 = call(
        &ctx,
        "settlement_create",
        json!({"documentId":doc_id,"paymentId":pay1_id,"amountCents":60_000,"note":"首款"}),
    )
    .unwrap();
    let s1_id = s(&s1["id"]).to_string();

    let status = call(&ctx, "document_status", json!({"id":doc_id.clone()})).unwrap();
    assert_eq!(status["settledCents"], 60_000);
    assert_eq!(status["unsettledCents"], 40_000);
    assert_eq!(status["statusCode"], "open");

    let pay2 = call(
        &ctx,
        "payment_create",
        json!({
            "direction":"in","payDate":"2026-11-26","account":"农行","amountCents":40_000,
            "partyCode":"01-001","projectCode":"GY-2026-001","note":"尾款",
        }),
    )
    .unwrap();
    let pay2_id = s(&pay2["payment"]["id"]).to_string();

    // 超额核销：上限是「可核销余额 40000 分」，被拒后不留核销行，余额仍可用。
    let err = call(
        &ctx,
        "settlement_create",
        json!({"documentId":doc_id,"paymentId":pay2_id,"amountCents":40_001}),
    )
    .unwrap_err();
    assert_eq!(err.code, "invalid");
    assert!(err.message.contains("可核销余额"), "{}", err.message);

    let s2 = call(
        &ctx,
        "settlement_create",
        json!({"documentId":doc_id,"paymentId":pay2_id,"amountCents":40_000}),
    )
    .unwrap();
    let s2_id = s(&s2["id"]).to_string();

    let status = call(&ctx, "document_status", json!({"id":doc_id.clone()})).unwrap();
    assert_eq!(status["statusCode"], "settled");
    assert_eq!(status["status"], "已结清");
    assert_eq!(status["settledCents"], 100_000);
    assert_eq!(status["unsettledCents"], 0);

    // ③ 单据详情带核销明细（核销台靠它显示与反核销）
    let detail = call(&ctx, "document_get", json!({"id":doc_id.clone()})).unwrap();
    assert_eq!(arr(&detail["settlements"]).len(), 2);
    assert!(detail["settlements"]
        .as_array()
        .unwrap()
        .iter()
        .any(|r| r["id"] == s1_id.as_str()));

    // ④ 收付款列表带已分配 / 可分配余额（派生，服务层现算）
    let pays = call(&ctx, "payment_list", json!({})).unwrap();
    assert_eq!(arr(&pays).len(), 2);
    let view = pays
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["payment"]["id"] == pay1_id.as_str())
        .expect("第一笔收款应在列表里");
    assert_eq!(view["allocatedCents"], 60_000);
    assert_eq!(view["availableCents"], 0);

    // ⑤ 单据列表过滤：已结清 1 条，未结清 0 条
    let settled = call(&ctx, "document_list", json!({"statusCode":"settled"})).unwrap();
    assert_eq!(arr(&settled).len(), 1);
    let open = call(&ctx, "document_list", json!({"onlyOpen":true})).unwrap();
    assert!(arr(&open).is_empty());

    // ⑥ 反核销第二笔 → 回到未结清 40000，明细剩 1 条
    let rolled = call(
        &ctx,
        "settlement_delete",
        json!({"id":s2_id,"reason":"尾款录错金额"}),
    )
    .unwrap();
    assert_eq!(rolled["statusCode"], "open");
    assert_eq!(rolled["unsettledCents"], 40_000);
    let detail = call(&ctx, "document_get", json!({"id":doc_id.clone()})).unwrap();
    assert_eq!(arr(&detail["settlements"]).len(), 1);
    assert_eq!(detail["settlements"][0]["id"], s1_id.as_str());

    // ⑦ 改单：整单入参（前端把详情原样回传），备注生效
    let mut edit = receivable_doc(100_000);
    edit["note"] = json!("一期工程款（改）");
    edit["id"] = json!(doc_id);
    let updated = call(&ctx, "document_update", edit).unwrap();
    assert_eq!(updated["document"]["note"], "一期工程款（改）");
    assert_eq!(updated["statusCode"], "open");
    assert_eq!(updated["unsettledCents"], 40_000);
}

#[test]
fn bad_input_maps_to_invalid_not_db_error() {
    let (_d, ctx) = ctx();

    // 方向不在白名单：应报 invalid 且给人话（可用值），不是 db / 500
    let err = call(
        &ctx,
        "document_create",
        json!({
            "direction":"sideways","bizType":"工程款","docDate":"2026-11-26",
            "partyCode":"01-001","projectCode":"GY-2026-001","amountCents":1000,
        }),
    )
    .unwrap_err();
    assert_eq!(err.code, "invalid");
    assert!(err.message.contains("receivable"), "{}", err.message);

    // 金额 0 分：正金额口径由服务层拒绝
    let err = call(&ctx, "document_create", receivable_doc(0)).unwrap_err();
    assert_eq!(err.code, "invalid");

    // 缺必填参数：命令层报 invalid_args（参数名会写成 camelCase）
    let err = call(&ctx, "settlement_create", json!({"documentId":"doc-x"})).unwrap_err();
    assert_eq!(err.code, "invalid_args");
    assert!(err.message.contains("paymentId"), "{}", err.message);

    // 不存在的单据：not_found，而不是空对象
    let err = call(&ctx, "document_get", json!({"id":"doc-missing"})).unwrap_err();
    assert_eq!(err.code, "not_found");

    // 未知命令仍走兜底分支
    let err = call(&ctx, "document_teleport", json!({})).unwrap_err();
    assert_eq!(err.code, "unknown_command");
}

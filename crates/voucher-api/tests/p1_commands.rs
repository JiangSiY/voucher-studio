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
        "bizType": "工商业安装款",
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
fn project_master_list_carries_share_ratio_for_meter_entry() {
    // t44 遗留①：录读数前要能看到「本次按多少分成比例快照」，故列表必须下发 shareRatio。
    let (_d, ctx) = ctx();
    ctx.db
        .with_conn(|conn| {
            conn.execute(
                "UPDATE projects SET share_ratio = 0.5 WHERE code = 'GY-2026-001'",
                [],
            )?;
            Ok(())
        })
        .unwrap();

    let projects = call(&ctx, "project_master_list", json!({})).unwrap();
    let row = projects
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["code"] == "GY-2026-001")
        .expect("GY-2026-001 应在种子里");
    assert_eq!(
        row["shareRatio"].as_f64(),
        Some(0.5),
        "share_ratio=0.5 必须原样下发：{}",
        row["shareRatio"]
    );

    // 详情命令（按 id 建单后回读）也要一致，避免两个入口两种口径。
    let created = call(
        &ctx,
        "project_master_create",
        json!({"type":"GY","name":"验收-分成比例","year":2026}),
    )
    .unwrap();
    let id = s(&created["id"]).to_string();
    ctx.db
        .with_conn(|conn| {
            conn.execute(
                "UPDATE projects SET share_ratio = 0.35 WHERE id = ?1",
                [&id],
            )?;
            Ok(())
        })
        .unwrap();
    let listed = call(&ctx, "project_master_list", json!({"type":"GY"})).unwrap();
    let row = listed
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["code"] == created["code"])
        .expect("新建项目应在列表里");
    assert_eq!(row["shareRatio"].as_f64(), Some(0.35));
}

#[test]
fn project_master_list_defaults_share_ratio_to_zero_not_null() {
    // 未配置（DEFAULT 0）与历史行 NULL 两种情形都要给出 0，而不是缺键或 null。
    let (_d, ctx) = ctx();
    let projects = call(&ctx, "project_master_list", json!({})).unwrap();
    let seed = projects
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["code"] == "ZC-2026-001")
        .expect("ZC-2026-001 应在种子里");
    assert!(
        seed["shareRatio"].is_number(),
        "默认必须是数字 0 而非 null/缺键：{}",
        seed["shareRatio"]
    );
    assert_eq!(seed["shareRatio"].as_f64(), Some(0.0));

    // 列本身是 `REAL NOT NULL DEFAULT 0`：NULL 根本写不进去，服务层仍用 COALESCE 兜底
    // （历史库若被外部工具 ALTER 出可空列，也不会把 null 漏给前端）。
    let (notnull, default_value): (i64, String) = ctx
        .db
        .with_conn(|conn| -> Result<(i64, String), voucher_core::CoreError> {
            Ok(conn.query_row(
                "SELECT \"notnull\", COALESCE(dflt_value, '') FROM pragma_table_info('projects')
                  WHERE name = 'share_ratio'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )?)
        })
        .unwrap();
    assert_eq!(notnull, 1, "share_ratio 必须 NOT NULL");
    assert_eq!(default_value, "0", "share_ratio 默认值必须是 0");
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
            "direction":"sideways","bizType":"工商业安装款","docDate":"2026-11-26",
            "partyCode":"01-001","projectCode":"GY-2026-001","amountCents":1000,
        }),
    )
    .unwrap_err();
    assert_eq!(err.code, "invalid");
    assert!(err.message.contains("receivable"), "{}", err.message);

    // #93（2026-11-30 用户拍板「全部放开」）：金额符号不再拦，0 与负数都能建单
    let zero = call(&ctx, "document_create", receivable_doc(0)).expect("0 分单据允许");
    assert_eq!(zero["document"]["amountCents"], 0);
    let negative = call(&ctx, "document_create", receivable_doc(-500)).expect("负数（红字）允许");
    assert_eq!(negative["document"]["amountCents"], -500);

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
                    "P1 批量状态测试",
                    "2026-11-01T00:00:00Z",
                    "2026-11-01T00:00:00Z",
                ],
            )?;
            Ok(conn.last_insert_rowid())
        })
        .expect("插入凭证失败")
}

/// 给凭证挂一张 1000 元应收单，返回单据 id。
fn doc_on_voucher(ctx: &CoreContext, voucher_id: i64) -> String {
    let mut doc = receivable_doc(100_000);
    doc["voucherId"] = json!(voucher_id);
    let out = call(ctx, "document_create", doc).expect("建单");
    s(&out["document"]["id"]).to_string()
}

/// 批量状态：空数组、有单据、无单据、重复 id 四种情形一次说清。
#[test]
fn document_status_bulk_returns_statuses_and_missing() {
    let (_d, ctx) = ctx();

    // 空数组：空 map + 空 missing（不查库，不报错）。
    let empty = call(&ctx, "document_status_bulk", json!({ "voucherIds": [] })).unwrap();
    assert_eq!(empty["statuses"], json!({}), "空入参应为空 map：{empty}");
    assert_eq!(empty["missing"], json!([]));

    let with_doc = insert_voucher(&ctx, "PZ-BULK-1");
    let doc_id = doc_on_voucher(&ctx, with_doc);
    let bare = insert_voucher(&ctx, "PZ-BULK-2");

    let out = call(
        &ctx,
        "document_status_bulk",
        json!({ "voucherIds": [with_doc, bare, with_doc] }),
    )
    .unwrap();
    let statuses = out["statuses"].as_object().expect("statuses 应为对象");
    assert_eq!(statuses.len(), 1, "重复 id 只留一条：{out}");
    let row = &statuses[&with_doc.to_string()];
    assert_eq!(s(&row["documentId"]), doc_id);
    assert_eq!(s(&row["statusCode"]), "open");
    assert_eq!(row["unsettledCents"], json!(100_000));
    assert_eq!(
        out["missing"],
        json!([bare]),
        "无单据的凭证必须出现在 missing，不能与「未查到」混为一谈：{out}"
    );

    // 单张出口与批量出口同口径。
    let single = call(&ctx, "document_status", json!({ "id": doc_id })).unwrap();
    assert_eq!(single["statusCode"], row["statusCode"]);
    assert_eq!(single["unsettledCents"], row["unsettledCents"]);
}

/// #110 回归：520 张凭证各挂单据，批量接口必须把第 511 张之后也查对；
/// 同时证明旧的「全表 limit=500」会丢掉尾页（这正是被修掉的静默错标）。
#[test]
fn document_status_bulk_beyond_500_keeps_late_rows_correct() {
    let (_d, ctx) = ctx();
    let mut vouchers = Vec::new();
    let mut docs = Vec::new();
    for i in 1..=520 {
        let vid = insert_voucher(&ctx, &format!("PZ-500-{i:04}"));
        vouchers.push(vid);
        docs.push(doc_on_voucher(&ctx, vid));
    }
    // 最后两张结清（顶到第 11 页）：批量接口应给出 settled。
    let pay = call(
        &ctx,
        "payment_create",
        json!({
            "direction":"in","payDate":"2026-11-26","account":"农行","amountCents":200_000,
            "partyCode":"01-001","projectCode":"GY-2026-001","note":"尾页核销",
        }),
    )
    .unwrap();
    let pay_id = s(&pay["payment"]["id"]).to_string();
    for doc_id in &docs[518..] {
        call(
            &ctx,
            "settlement_create",
            json!({"documentId":doc_id,"paymentId":pay_id,"amountCents":100_000}),
        )
        .unwrap();
    }

    let out = call(
        &ctx,
        "document_status_bulk",
        json!({ "voucherIds": vouchers }),
    )
    .unwrap();
    let statuses = out["statuses"].as_object().expect("statuses 应为对象");
    assert_eq!(statuses.len(), 520, "520 张都要有状态：{}", statuses.len());
    assert_eq!(out["missing"], json!([]));
    for vid in &vouchers[518..] {
        let row = &statuses[&vid.to_string()];
        assert_eq!(
            s(&row["statusCode"]),
            "settled",
            "第 511 张之后也必须正确（#110）：{row}"
        );
        assert_eq!(row["unsettledCents"], json!(0));
    }

    // 旧路径的缺陷取证：document_list 默认 limit=500，520 张里必有 20 张查不到，
    // 那 20 行在数据页上就会被显示成「—」（无单据），哪怕库里早已结清——这就是 #110。
    let listed = call(&ctx, "document_list", json!({ "limit": 500 })).unwrap();
    let rows = arr(&listed);
    assert_eq!(rows.len(), 500, "旧路径只回 500 行");
    let seen: Vec<i64> = rows
        .iter()
        .filter_map(|r| r["document"]["voucherId"].as_i64())
        .collect();
    assert_eq!(seen.len(), 500, "500 行都挂着凭证：{seen:?}");
    let covered = vouchers.iter().filter(|v| seen.contains(v)).count();
    assert_eq!(covered, 500, "520 张里只有 500 张能被旧路径看到");
    let dropped: Vec<i64> = vouchers
        .iter()
        .copied()
        .filter(|v| !seen.contains(v))
        .collect();
    assert_eq!(dropped.len(), 20, "有 20 张凭证被旧路径丢掉：{dropped:?}");
    // 批量接口对这 20 张照样有答案（它们的单据状态不是「—」）。
    for vid in &dropped {
        assert!(
            statuses.contains_key(&vid.to_string()),
            "被旧路径丢掉的凭证 {vid} 在批量接口里必须有状态"
        );
    }
}

/// 挂账 #105：`document_update_adj` 只需 id + 两个字段就能改调整额。
///
/// 这条用例存在的理由不是「命令能跑」，而是**它不再依赖整份 `DocumentInput`**：
/// 前端核销台过去靠回传 23 个输入字段的 `document_update` 保存调整额，
/// 后端加列而前端漏同步就会把新列写空。这里只发三个参数，其余字段一律不传。
#[test]
fn document_update_adj_changes_only_adj_with_three_args() {
    let (_d, ctx) = ctx();

    let created = call(&ctx, "document_create", receivable_doc(100_000)).unwrap();
    let id = s(&created["document"]["id"]).to_string();
    assert_eq!(created["document"]["note"], "一期工程款");

    // 只发 id / adjCents / adjReason：不传 note、不传方向、不传任何其余字段
    let updated = call(
        &ctx,
        "document_update_adj",
        json!({"id": id, "adjCents": -20_000, "adjReason": "实收 1200 多于应收 1000"}),
    )
    .unwrap();
    assert_eq!(updated["document"]["adjCents"], -20_000);
    assert_eq!(updated["document"]["adjReason"], "实收 1200 多于应收 1000");
    // 其余字段原样保留（命令层没有把它们清空）
    assert_eq!(updated["document"]["note"], "一期工程款");
    assert_eq!(updated["document"]["amountCents"], 100_000);
    assert_eq!(updated["document"]["partyCode"], "01-001");
    // 上限被放开：1000 − (−200) = 1200 元，未结仍是 1200 元
    assert_eq!(updated["unsettledCents"], 120_000);
    assert_eq!(updated["statusCode"], "open");

    // 原因为空白且调整额非 0：命令层透出 invalid（人话），不是 500
    let err = call(
        &ctx,
        "document_update_adj",
        json!({"id": id, "adjCents": -5_000, "adjReason": "  "}),
    )
    .unwrap_err();
    assert_eq!(err.code, "invalid");
    assert!(
        err.message.contains("调整额非 0 时必须写明原因"),
        "{}",
        err.message
    );

    // 整体替换语义未被删：`document_update` 仍能改 adj
    let mut edit = receivable_doc(100_000);
    edit["id"] = json!(id);
    edit["adjCents"] = json!(-30_000);
    edit["adjReason"] = json!("整单改调整额");
    let whole = call(&ctx, "document_update", edit).unwrap();
    assert_eq!(whole["document"]["adjCents"], -30_000);
    assert_eq!(whole["document"]["adjReason"], "整单改调整额");

    // 未知命令名仍走兜底（确认 `document_update_adj` 是注册名而不是前缀匹配）
    let err = call(&ctx, "document_update_adj_x", json!({"id": id})).unwrap_err();
    assert_eq!(err.code, "unknown_command", "{}", err.message);
}

#[test]
fn project_master_list_carries_p4_nine_fields() {
    // P4-1：列表必须下发九列（camelCase），否则主数据页看不到投资比例/归档进度。
    let (_d, ctx) = ctx();
    let projects = call(&ctx, "project_master_list", json!({"type":"GY"})).unwrap();
    let row = arr(&projects)
        .iter()
        .find(|p| p["code"] == "GY-2026-001")
        .expect("种子里应有 GY-2026-001")
        .clone();
    // 存量行取默认值：独资 100%、归档全 0、文本空串、并网日期 null（不是空字符串）
    assert_eq!(row["investRatio"], 100.0, "{row}");
    assert_eq!(row["archiveContract"], 0, "{row}");
    assert_eq!(row["archiveAcceptance"], 0, "{row}");
    assert_eq!(row["archiveInvoice"], 0, "{row}");
    assert_eq!(row["contractNo"], "", "{row}");
    assert_eq!(row["paymentTerms"], "", "{row}");
    assert_eq!(row["salesperson"], "", "{row}");
    assert_eq!(row["buildTeam"], "", "{row}");
    assert!(row["gridDate"].is_null(), "未并网应为 null：{row}");
    // 与既有列并存（shareRatio 仍是 0–1 的分成比例，不是投资比例）
    assert_eq!(row["shareRatio"], 0.0, "{row}");
    assert!(row["typeLabel"].is_string());
}

#[test]
fn project_master_create_and_update_roundtrip_p4_fields() {
    // P4-1：三命令九字段透传，命令层零重算（校验口径在 core，错误码只是 from_core 映射）。
    let (_d, ctx) = ctx();

    let created = call(
        &ctx,
        "project_master_create",
        json!({
            "type":"GY",
            "year":2027,
            "name":"P4 命令层项目",
            "contractNo":"HT-2027-101",
            "paymentTerms":"预付 30%，并网付清",
            "investRatio":45.5,
            "gridDate":"2027-03-01",
            "salesperson":"蒋永辉",
            "buildTeam":"恒通施工队",
            "archiveContract":1,
            "archiveAcceptance":0,
            "archiveInvoice":1,
        }),
    )
    .unwrap();
    assert_eq!(created["code"], "GY-2027-001");
    assert_eq!(created["contractNo"], "HT-2027-101");
    assert_eq!(created["paymentTerms"], "预付 30%，并网付清");
    assert_eq!(created["investRatio"], 45.5);
    assert_eq!(created["gridDate"], "2027-03-01");
    assert_eq!(created["salesperson"], "蒋永辉");
    assert_eq!(created["buildTeam"], "恒通施工队");
    assert_eq!(created["archiveContract"], 1);
    assert_eq!(created["archiveAcceptance"], 0);
    assert_eq!(created["archiveInvoice"], 1);
    let code = s(&created["code"]).to_string();

    // 只改合同编号：其余八列不得被缺省值冲掉
    let patched = call(
        &ctx,
        "project_master_update",
        json!({"id": code, "contractNo":"HT-2027-102"}),
    )
    .unwrap();
    assert_eq!(patched["contractNo"], "HT-2027-102");
    assert_eq!(patched["paymentTerms"], "预付 30%，并网付清");
    assert_eq!(patched["investRatio"], 45.5);
    assert_eq!(patched["gridDate"], "2027-03-01");
    assert_eq!(patched["salesperson"], "蒋永辉");
    assert_eq!(patched["buildTeam"], "恒通施工队");
    assert_eq!(patched["archiveContract"], 1);

    // 显式空串才清空（并网日期清成 null）
    let cleared = call(
        &ctx,
        "project_master_update",
        json!({"id": code, "contractNo":"", "gridDate":""}),
    )
    .unwrap();
    assert_eq!(cleared["contractNo"], "");
    assert!(cleared["gridDate"].is_null(), "{cleared}");
    assert_eq!(cleared["investRatio"], 45.5, "没传的比例保持旧值");

    // 校验在服务层：越界比例/非法日期/非法归档都翻成 invalid（人话），不是 500
    for bad in [
        json!({"id": code, "investRatio": 101}),
        json!({"id": code, "investRatio": -1}),
        json!({"id": code, "gridDate": "2027-13-01"}),
        json!({"id": code, "archiveInvoice": 2}),
    ] {
        let err = call(&ctx, "project_master_update", bad.clone()).unwrap_err();
        assert_eq!(err.code, "invalid", "{bad} → {}", err.message);
    }
    // 不存在的项目 → not_found
    let err = call(
        &ctx,
        "project_master_update",
        json!({"id":"GY-2099-999", "contractNo":"X"}),
    )
    .unwrap_err();
    assert_eq!(err.code, "not_found", "{}", err.message);
}

/// 终验 F1（t68）：只发改动字段的部分更新，不许把「有储能」等带默认值的列清零。
///
/// 这条走命令层，复现的正是前端真实载荷 `{"id":…,"salesperson":"…"}`——问题原本
/// 出在反序列化：`has_storage: bool` 缺省成 `false` 后被原样写库。
#[test]
fn project_master_update_partial_keeps_has_storage_and_defaulted_columns() {
    let (_dir, ctx) = ctx();
    let created = call(
        &ctx,
        "project_master_create",
        json!({
            "name":"F1 储能项目",
            "type":"GY",
            "year":2027,
            "hasStorage":true,
            "capacityKw":150.0,
            "investRatio":40.0,
            "archiveContract":1,
        }),
    )
    .unwrap();
    let code = s(&created["code"]).to_string();
    assert_eq!(created["hasStorage"], true);

    // 前端只改业务员
    let patched = call(
        &ctx,
        "project_master_update",
        json!({"id": code, "salesperson":"宋大江"}),
    )
    .unwrap();
    assert_eq!(patched["salesperson"], "宋大江");
    assert_eq!(patched["hasStorage"], true, "只改业务员不得清零储能（F1）");
    assert_eq!(patched["capacityKw"], 150.0);
    assert_eq!(patched["investRatio"], 40.0);
    assert_eq!(patched["archiveContract"], 1);

    // 回读也一样（确认落库没变，不是只有返回值好看）
    let listed = call(&ctx, "project_master_list", json!({"type":"GY"})).unwrap();
    let row = arr(&listed)
        .iter()
        .find(|p| s(&p["code"]) == code)
        .expect("列表里应有该项目");
    assert_eq!(row["hasStorage"], true, "回读 hasStorage 仍是 true");
    assert_eq!(row["capacityKw"], 150.0);

    // 显式 false 才清零
    let off = call(
        &ctx,
        "project_master_update",
        json!({"id": code, "hasStorage": false}),
    )
    .unwrap();
    assert_eq!(off["hasStorage"], false);
    assert_eq!(off["capacityKw"], 150.0, "清零储能不动容量");
}

/// P5-a：台账「原单号」经命令层透传——`payment_create` 写、`payment_list` 读。
///
/// 前端不在本单，这里只证明「命令层不挑字段」：`originalNo` 随 `PaymentInput`
/// 进来、随 `Payment` 出去，没填就是 `null`。
#[test]
fn payment_original_no_round_trips_through_commands() {
    let (_d, ctx) = ctx();

    let created = call(
        &ctx,
        "payment_create",
        json!({
            "direction":"in","payDate":"2026-11-27","account":"农行","amountCents":12_345,
            "partyCode":"01-001","projectCode":"GY-2026-001","originalNo":"YD-2026-0042",
        }),
    )
    .unwrap();
    assert_eq!(created["payment"]["originalNo"], "YD-2026-0042");

    let plain = call(
        &ctx,
        "payment_create",
        json!({
            "direction":"out","payDate":"2026-11-27","account":"农行","amountCents":6_000,
            "partyCode":"01-001","projectCode":"GY-2026-001",
        }),
    )
    .unwrap();
    assert!(
        plain["payment"]["originalNo"].is_null(),
        "没填原单号应回 null，实际 {}",
        plain["payment"]["originalNo"]
    );

    let list = call(&ctx, "payment_list", json!({})).unwrap();
    let rows = arr(&list);
    let row = |id: &str| {
        rows.iter()
            .find(|r| r["payment"]["id"] == id)
            .cloned()
            .expect("listed payment")
    };
    assert_eq!(
        row(s(&created["payment"]["id"]))["payment"]["originalNo"],
        "YD-2026-0042"
    );
    assert!(row(s(&plain["payment"]["id"]))["payment"]["originalNo"].is_null());
}

/// H1：会计域命令收到非法期间时必须在 core 层被拒，不能拼出数据目录外路径。
#[test]
fn accounting_commands_reject_invalid_period() {
    let (_dir, ctx) = ctx();
    for cmd in [
        "gl_post_period",
        "gl_list_entries",
        "gl_export_kis",
        "gl_export_copy_sheet",
        "gl_export_v5_entries",
    ] {
        let err = call(&ctx, cmd, json!({ "period": "../evil" })).unwrap_err();
        assert_eq!(err.code, "invalid", "{cmd} 应返回 invalid，实际 {err:?}");
        assert!(
            err.message.contains("YYYY-MM"),
            "{cmd} 的错误应说明期间格式，实际：{}",
            err.message
        );
    }
}

/// H3：`webdav.passwordSet` 必须反映当前凭据后端的真实状态，而不是 UI 打标。
#[test]
fn webdav_password_set_reflects_active_secret_store() {
    use serde_json::Value;

    let (_dir, ctx) = ctx();
    let _ = call(&ctx, "delete_secret", json!({ "alias": "webdav_password" }));

    let mut cfg: Value = call(&ctx, "get_config", json!({})).unwrap();
    cfg["backup"]["webdav"]["enabled"] = json!(true);
    cfg["backup"]["webdav"]["passwordSet"] = json!(true);
    call(&ctx, "save_config", json!({ "config": cfg })).unwrap();

    let got: Value = call(&ctx, "get_config", json!({})).unwrap();
    assert_eq!(
        got["backup"]["webdav"]["passwordSet"],
        json!(false),
        "没有真实密钥时不得显示已设置"
    );

    call(
        &ctx,
        "set_secret",
        json!({ "alias": "webdav_password", "value": "test-password" }),
    )
    .unwrap();
    let got: Value = call(&ctx, "get_config", json!({})).unwrap();
    assert_eq!(
        got["backup"]["webdav"]["passwordSet"],
        json!(true),
        "写入密钥后应显示已设置"
    );

    let _ = call(&ctx, "delete_secret", json!({ "alias": "webdav_password" }));
}

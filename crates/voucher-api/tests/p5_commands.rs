//! P5 粘贴模板命令层端到端：`dispatch` → core（`services::paste`）→ TSV 文本。
//!
//! 覆盖四件事：① 两表都能出 TSV，列数与行数对得上；② `ids` 超限直接报错并指路
//! （不许静默截断）；③ 行内有制表符时 `problems` 非空且**不返回 tsv**；
//! ④ `biz_type_list` 新增的角色字典与 core 常量逐项一致、既有键不变。
//!
//! 断言只用服务层原值（单元格文本、整数分、列名），本层没有可复算的东西——
//! 这正是「命令层零重算」的验证方式。

use std::sync::OnceLock;

use serde_json::{json, Value};
use voucher_api::{dispatch, CoreContext};
use voucher_core::db::schema::{BIZ_TYPES, BIZ_TYPE_ROLES, STOCK_SUB_TYPES};

fn force_secrets() {
    static INIT: OnceLock<()> = OnceLock::new();
    INIT.get_or_init(|| {
        std::env::set_var(
            "CENTER_SECRETS_FILE",
            std::env::temp_dir().join(format!(
                "voucher-p5-commands-secrets-{}.json",
                std::process::id()
            )),
        );
    });
}

fn ctx() -> (tempdir::TempDir, CoreContext) {
    force_secrets();
    let dir = tempdir::TempDir::new("voucher-p5-commands");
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
fn create_doc(
    ctx: &CoreContext,
    direction: &str,
    biz_type: &str,
    amount_cents: i64,
    material_name: &str,
) -> String {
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
            "note": "首款",
            "materialName": material_name,
            "quantity": 12.0,
            "unit": "块",
        }),
    )
    .unwrap();
    v["document"]["id"].as_str().unwrap().to_string()
}

fn arr(value: &Value) -> &Vec<Value> {
    value.as_array().expect("应为数组")
}

fn s(value: &Value) -> &str {
    value.as_str().expect("应为字符串")
}

/// ① 造 2 张单据 + 1 笔流水 → 两表 TSV 的首行与列数正确。
#[test]
fn paste_render_outputs_tsv_for_both_tables() {
    let (_dir, ctx) = ctx();
    create_doc(&ctx, "receivable", "材料", 100_000, "光伏组件");
    create_doc(&ctx, "payable", "施工外包", 60_000, "光伏组件");
    call(
        &ctx,
        "payment_create",
        json!({
            "direction": "in",
            "payDate": "2026-11-26",
            "account": "农行",
            "amountCents": 60_000,
            "partyCode": "01-001",
            "projectCode": "GY-2026-001",
            "note": "首款",
        }),
    )
    .unwrap();

    // ---- T1「3 单据」：17 列 ----
    let docs = call(&ctx, "paste_render", json!({"table": "documents"})).unwrap();
    assert_eq!(docs["rowCount"], 2);
    assert!(
        docs.get("problems").is_none(),
        "无问题时不该有 problems 键：{docs}"
    );
    let header = arr(&docs["header"]);
    assert_eq!(header.len(), 17, "T1 应 17 列：{header:?}");
    assert_eq!(s(&header[0]), "日期");
    assert_eq!(s(&header[1]), "类型");
    assert_eq!(s(&header[16]), "备注");

    let rows = arr(&docs["rows"]);
    assert_eq!(rows.len(), 2);
    for row in rows {
        assert_eq!(arr(row).len(), 17, "每行必须 17 个单元格：{row}");
    }
    // 第一行（日期倒序：两张同为 2026-11-01，再看 created_at/id 倒序，故不锁定是哪一张）
    let first = arr(&rows[0]);
    assert_eq!(s(&first[0]), "2026/11/01", "日期要归一到台账格式");
    assert!(
        s(&first[1]) == "应收" || s(&first[1]) == "应付",
        "类型只能是应收/应付：{}",
        s(&first[1])
    );
    // 列序：0 日期 / 1 类型 / 2 分类 / 3 去向 / 4 单据金额 / 5 摘要 / 6 物料名称 / 7 数量
    assert_eq!(s(&first[6]), "光伏组件", "物料名称来自 material_name");
    assert_eq!(s(&first[7]), "12", "数量按数值渲染，不带单位");

    let tsv = s(&docs["tsv"]);
    let lines: Vec<&str> = tsv.split('\n').collect();
    assert_eq!(lines.len(), 2, "两行数据 → 两条 TSV 行：{tsv:?}");
    for line in &lines {
        assert_eq!(line.split('\t').count(), 17, "每行 17 段：{line:?}");
    }
    assert!(!tsv.ends_with('\n'), "TSV 不带尾随换行（直接粘）");

    // ---- T2「4 资金流水」：8 列 ----
    let pays = call(&ctx, "paste_render", json!({"table": "payments"})).unwrap();
    assert_eq!(pays["rowCount"], 1);
    let pay_header = arr(&pays["header"]);
    assert_eq!(pay_header.len(), 8, "T2 应 8 列：{pay_header:?}");
    assert_eq!(s(&pay_header[0]), "原单号");
    assert_eq!(s(&pay_header[2]), "方向");
    let pay_rows = arr(&pays["rows"]);
    assert_eq!(pay_rows.len(), 1);
    let pay_row = arr(&pay_rows[0]);
    assert_eq!(pay_row.len(), 8);
    assert_eq!(s(&pay_row[1]), "2026/11/26");
    assert_eq!(s(&pay_row[2]), "收");
    assert_eq!(s(&pay_row[3]), "600.00");
    assert_eq!(s(&pay_row[4]), "农行");

    let pay_tsv = s(&pays["tsv"]);
    assert_eq!(pay_tsv.split('\n').count(), 1);
    assert_eq!(pay_tsv.split('\t').count(), 8);
}

/// ② `ids` 超限 → 直接报错并指路；空数组也不算「全量」。
#[test]
fn paste_render_rejects_oversized_or_empty_ids() {
    let (_dir, ctx) = ctx();
    let doc_id = create_doc(&ctx, "receivable", "材料", 100_000, "光伏组件");
    create_doc(&ctx, "payable", "施工外包", 60_000, "光伏组件");

    let too_many: Vec<String> = (0..=voucher_api::paste::PASTE_MAX_ROWS)
        .map(|i| format!("doc-{i}"))
        .collect();
    assert_eq!(too_many.len(), 2001);
    let err = call(
        &ctx,
        "paste_render",
        json!({"table": "documents", "ids": too_many}),
    )
    .unwrap_err();
    assert_eq!(err.code, "invalid_args");
    assert!(err.message.contains("2000"), "要点明上限：{}", err.message);
    assert!(
        err.message.contains("缩小范围"),
        "要给缩小范围的办法：{}",
        err.message
    );
    assert!(
        err.message.contains("不做静默截断"),
        "要明说没有偷偷截断：{}",
        err.message
    );

    // 空数组：不能退化成「导出全部」
    let err = call(
        &ctx,
        "paste_render",
        json!({"table": "documents", "ids": []}),
    )
    .unwrap_err();
    assert_eq!(err.code, "invalid_args");
    assert!(err.message.contains("ids 为空"), "{}", err.message);

    // 不存在的 id → not_found（不是空表）
    let err = call(
        &ctx,
        "paste_render",
        json!({"table": "documents", "ids": ["doc-not-exist"]}),
    )
    .unwrap_err();
    assert_eq!(err.code, "not_found");
    assert!(err.message.contains("doc-not-exist"), "{}", err.message);

    // 合法 ids：两张里只导出选中的那一张（证明 ids 是真在挑行，不是全量）
    let all = call(&ctx, "paste_render", json!({"table": "documents"})).unwrap();
    assert_eq!(all["rowCount"], 2);
    let picked = call(
        &ctx,
        "paste_render",
        json!({"table": "documents", "ids": [doc_id]}),
    )
    .unwrap();
    assert_eq!(picked["rowCount"], 1, "只选一张就只回一行：{picked}");
    assert_eq!(s(&arr(&picked["rows"])[0][1]), "应收");
}

/// ③ 物料名含制表符 → `problems` 非空、`tsv` 不返回、rows 清空（整批拒出）。
#[test]
fn paste_render_withholds_tsv_when_a_row_has_control_chars() {
    let (_dir, ctx) = ctx();
    let doc_id = create_doc(&ctx, "receivable", "材料", 100_000, "带\t制表符");
    assert!(!doc_id.is_empty());

    let out = call(
        &ctx,
        "paste_render",
        json!({"table": "documents", "ids": [doc_id]}),
    )
    .unwrap();

    assert!(
        out.get("tsv").is_none(),
        "有问题的批次不许给 TSV（连 null 都不给）：{out}"
    );
    assert_eq!(out["rowCount"], 0);
    assert_eq!(arr(&out["rows"]).len(), 0, "有问题时不回行内容");
    assert_eq!(arr(&out["header"]).len(), 0);
    let problems = arr(&out["problems"]);
    assert_eq!(problems.len(), 1, "该行应有且只有一处 tab 问题：{out}");
    let problem = &problems[0];
    assert_eq!(problem["row"], 1, "行号按导出顺序重编，1 基");
    assert_eq!(s(&problem["column"]), "物料名称");
    assert!(
        s(&problem["message"]).contains("制表符"),
        "文案要点名制表符：{}",
        s(&problem["message"])
    );
}

/// ④ `biz_type_list` 新增的角色字典与 core 常量逐项一致，既有两键不变。
#[test]
fn biz_type_list_exposes_roles_and_labels() {
    let (_dir, ctx) = ctx();
    let out = call(&ctx, "biz_type_list", json!({})).unwrap();

    // 既有键：形状不变（前端已在用）
    let biz_types = arr(&out["bizTypes"]);
    assert_eq!(biz_types.len(), BIZ_TYPES.len());
    assert_eq!(biz_types.len(), 21);
    for (index, value) in biz_types.iter().enumerate() {
        assert_eq!(
            s(value),
            BIZ_TYPES[index],
            "第 {index} 项应与 BIZ_TYPES 一致"
        );
    }
    let stock = arr(&out["stockSubTypes"]);
    assert_eq!(stock.len(), STOCK_SUB_TYPES.len());
    assert_eq!(stock.len(), 5);

    // 新增键 1：21 项「业务类型 → 角色」，逐对与 BIZ_TYPE_ROLES 一致
    let roles = out["bizTypeRoles"]
        .as_object()
        .expect("bizTypeRoles 应为对象");
    assert_eq!(roles.len(), 21);
    assert_eq!(roles.len(), BIZ_TYPE_ROLES.len());
    for (biz_type, role) in BIZ_TYPE_ROLES {
        assert_eq!(
            roles.get(*biz_type).map(s),
            Some(*role),
            "{biz_type} 的角色应为 {role}"
        );
    }

    // 新增键 2：7 项角色中文名
    let labels = out["roleLabels"].as_object().expect("roleLabels 应为对象");
    assert_eq!(labels.len(), 7);
    for (role, label) in voucher_api::paste::ROLE_LABELS {
        assert_eq!(labels.get(*role).map(s), Some(*label), "{role}");
    }
    // 每个角色都能查到组名（不多不少）
    for role in roles.values() {
        assert!(
            labels.contains_key(s(role)),
            "角色 {} 没有中文名，界面组头会空",
            s(role)
        );
    }
}

// ---------- P5-i：filter 入参（按当前筛选导出） ----------

/// 建一笔收付款，返回 id。
fn create_payment(ctx: &CoreContext, direction: &str, amount_cents: i64, account: &str) -> String {
    let v = call(
        ctx,
        "payment_create",
        json!({
            "direction": direction,
            "payDate": "2026-11-26",
            "account": account,
            "amountCents": amount_cents,
            "partyCode": "01-001",
            "projectCode": "GY-2026-001",
            "note": "首款",
        }),
    )
    .unwrap();
    v["payment"]["id"].as_str().unwrap().to_string()
}

/// ① filter 生效：3 张单据里只导出「应付」那 1 张（TSV 只有 1 行数据）。
#[test]
fn filter_narrows_rows_before_rendering() {
    let (_dir, ctx) = ctx();
    create_doc(&ctx, "receivable", "材料", 100_000, "光伏组件");
    create_doc(&ctx, "payable", "施工外包", 60_000, "支架安装");
    create_doc(&ctx, "receivable", "材料", 20_000, "逆变器");

    let out = call(
        &ctx,
        "paste_render",
        json!({"table": "documents", "filter": {"direction": "payable"}}),
    )
    .unwrap();

    assert_eq!(out["rowCount"], 1, "filter 应筛出 1 行：{out}");
    assert!(out.get("problems").is_none(), "不该有 problems：{out}");
    let rows = arr(&out["rows"]);
    assert_eq!(rows.len(), 1, "rows 也应只有 1 行：{rows:?}");
    assert_eq!(s(&rows[0][1]), "应付", "第 2 列应为类型：{:?}", rows[0]);
    assert_eq!(s(&rows[0][4]), "600.00", "金额应是那笔应付：{:?}", rows[0]);
    let tsv = s(&out["tsv"]);
    assert_eq!(tsv.lines().count(), 1, "TSV 只有 1 行数据：{tsv:?}");
    assert!(
        !tsv.contains("逆变器") && !tsv.contains("光伏组件"),
        "应收行不该出现在 TSV：{tsv:?}"
    );
}

/// ② ids 越出 filter → `invalid_args`（不静默丢弃），且点名是哪一行。
#[test]
fn ids_outside_filter_are_invalid_args_not_silently_dropped() {
    let (_dir, ctx) = ctx();
    let receivable = create_doc(&ctx, "receivable", "材料", 100_000, "光伏组件");
    let payable = create_doc(&ctx, "payable", "施工外包", 60_000, "支架安装");

    // 全越出：勾的是应付，筛的是应收。
    let err = call(
        &ctx,
        "paste_render",
        json!({
            "table": "documents",
            "filter": {"direction": "receivable"},
            "ids": [payable],
        }),
    )
    .unwrap_err();
    assert_eq!(err.code, "invalid_args", "应报参数矛盾：{}", err.message);
    assert!(
        err.message.contains(&payable) && err.message.contains("不在本次筛选结果内"),
        "应点名越出的那行并说明原因：{}",
        err.message
    );

    // 部分越出：挑两个、只有一个在筛选内 → 同样拒（否则会被悄悄导成 1 行）。
    let err = call(
        &ctx,
        "paste_render",
        json!({
            "table": "documents",
            "filter": {"direction": "receivable"},
            "ids": [receivable, payable],
        }),
    )
    .unwrap_err();
    assert_eq!(err.code, "invalid_args", "部分越出也要拒：{}", err.message);
    assert!(
        err.message.contains(&payable),
        "应点名越出的那个 id：{}",
        err.message
    );
}

/// ③ ids ∩ filter：只挑筛选内的那行，导出行数与 TSV 行数一致。
#[test]
fn ids_intersect_filter_keeps_only_filtered_rows() {
    let (_dir, ctx) = ctx();
    let _first = create_doc(&ctx, "receivable", "材料", 100_000, "光伏组件");
    let second = create_doc(&ctx, "receivable", "材料", 20_000, "逆变器");
    let _payable = create_doc(&ctx, "payable", "施工外包", 60_000, "支架安装");

    let out = call(
        &ctx,
        "paste_render",
        json!({
            "table": "documents",
            "filter": {"direction": "receivable"},
            "ids": [second],
        }),
    )
    .unwrap();

    assert_eq!(out["rowCount"], 1, "只应挑出 1 行：{out}");
    let rows = arr(&out["rows"]);
    assert_eq!(s(&rows[0][4]), "200.00", "应是勾中的那笔：{:?}", rows[0]);
    assert_eq!(s(&out["tsv"]).lines().count(), 1, "TSV 1 行：{out}");
}

/// ④ filter 缺省（含显式 null）仍取全量——与加 filter 之前行为一致。
#[test]
fn filter_defaults_to_full_list_when_absent() {
    let (_dir, ctx) = ctx();
    create_doc(&ctx, "receivable", "材料", 100_000, "光伏组件");
    create_doc(&ctx, "payable", "施工外包", 60_000, "支架安装");
    create_doc(&ctx, "receivable", "材料", 20_000, "逆变器");

    let absent = call(&ctx, "paste_render", json!({"table": "documents"})).unwrap();
    assert_eq!(absent["rowCount"], 3, "不带 filter 应是全量：{absent}");

    let explicit_null = call(
        &ctx,
        "paste_render",
        json!({"table": "documents", "filter": null}),
    )
    .unwrap();
    assert_eq!(
        explicit_null["rowCount"], 3,
        "filter: null 视同不传（前端可选对象常见写法）：{explicit_null}"
    );
}

/// ⑤ T2 资金流水同样吃 filter，且只导筛中的方向。
#[test]
fn payment_filter_applies_to_t2() {
    let (_dir, ctx) = ctx();
    create_payment(&ctx, "in", 60_000, "农行");
    create_payment(&ctx, "out", 30_000, "工行");

    let out = call(
        &ctx,
        "paste_render",
        json!({"table": "payments", "filter": {"direction": "out"}}),
    )
    .unwrap();

    assert_eq!(out["rowCount"], 1, "应只筛出付款那笔：{out}");
    let rows = arr(&out["rows"]);
    assert_eq!(arr(&rows[0]).len(), 8, "T2 仍 8 列：{:?}", rows[0]);
    // T2 列序：0 原单号（空）/ 1 日期 / 2 方向 / 3 金额 / 4 账户 …
    assert_eq!(s(&rows[0][2]), "付", "第 3 列是方向：{:?}", rows[0]);
    assert_eq!(s(&rows[0][3]), "300.00", "金额是筛中那笔：{:?}", rows[0]);
    assert_eq!(s(&out["tsv"]).lines().count(), 1, "TSV 1 行：{out}");
}

/// ⑥ filter 里的 limit 不生效（上限由命令层定，否则就是第二种静默截断）；
///    坏 filter 仍按 `invalid_args` 报，不是 500。
#[test]
fn filter_limit_is_ignored_and_bad_filter_is_invalid_args() {
    let (_dir, ctx) = ctx();
    create_doc(&ctx, "receivable", "材料", 100_000, "光伏组件");
    create_doc(&ctx, "receivable", "材料", 20_000, "逆变器");
    create_doc(&ctx, "receivable", "材料", 5_000, "线缆");

    let out = call(
        &ctx,
        "paste_render",
        json!({"table": "documents", "filter": {"direction": "receivable", "limit": 1}}),
    )
    .unwrap();
    assert_eq!(
        out["rowCount"], 3,
        "filter.limit 不该生效（会被当成静默截断）：{out}"
    );

    let err = call(
        &ctx,
        "paste_render",
        json!({"table": "documents", "filter": {"direction": 123}}),
    )
    .unwrap_err();
    assert_eq!(
        err.code, "invalid_args",
        "坏 filter 应是参数错误：{}",
        err.message
    );
    assert!(
        err.message.contains("参数解析失败"),
        "应复用既有解包函数的文案：{}",
        err.message
    );
}

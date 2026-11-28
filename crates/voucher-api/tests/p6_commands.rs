//! P6 对账命令层端到端：`dispatch` → core（`services::recon`）→ `ReconReport`。
//!
//! 覆盖六件事：① 单据域四色（绿 / 黄 / 红两种方向）；② 流水域按流水序号比；
//! ③ 缺 `csvPath`（含空串）在进服务层之前就报 `invalid_args`；④ CSV 不存在报 `not_found`；
//! ⑤ 容差缺省 0 与显式传 1 的效果差一分；⑥ 命令层输出与服务层**逐字段一致**（除检查时刻），
//! 证「零计算、不裁剪 `scopeNote`」。
//!
//! 断言一律用服务层原值（整数分、`color` / `reason` 字符串、`scopeNote` 原文），
//! 命令层没有可复算的东西——这正是「只解包 + 错误映射」的验证方式。

use std::sync::OnceLock;

use serde_json::{json, Value};
use voucher_api::{dispatch, CoreContext};

fn force_secrets() {
    static INIT: OnceLock<()> = OnceLock::new();
    INIT.get_or_init(|| {
        std::env::set_var(
            "CENTER_SECRETS_FILE",
            std::env::temp_dir().join(format!(
                "voucher-p6-commands-secrets-{}.json",
                std::process::id()
            )),
        );
    });
}

fn ctx() -> (tempdir::TempDir, CoreContext) {
    force_secrets();
    let dir = tempdir::TempDir::new("voucher-p6-commands");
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

/// 写一份 CSV 到临时目录，返回绝对路径字符串。
fn write_csv(dir: &tempdir::TempDir, name: &str, body: &str) -> String {
    let path = dir.path().join(name);
    std::fs::write(&path, body.as_bytes()).expect("写 CSV");
    path.to_string_lossy().into_owned()
}

/// 建一张单据（带 P6 台账编号 `ledgerNo`），返回单据 id。
fn create_doc(
    ctx: &CoreContext,
    ledger_no: &str,
    doc_date: &str,
    amount_cents: i64,
    material_name: &str,
) -> String {
    let v = call(
        ctx,
        "document_create",
        json!({
            "direction": "receivable",
            "bizType": "材料",
            "docDate": doc_date,
            "partyCode": "01-001",
            "projectCode": "GY-2026-001",
            "amountCents": amount_cents,
            "note": "对账用例",
            "materialName": material_name,
            "quantity": 1.0,
            "unit": "块",
            "ledgerNo": ledger_no,
        }),
    )
    .unwrap();
    v["document"]["id"].as_str().unwrap().to_string()
}

/// 建一笔收付款（带 P6 流水序号 `ledgerSeq`），返回流水 id。
fn create_payment(
    ctx: &CoreContext,
    ledger_seq: &str,
    pay_date: &str,
    amount_cents: i64,
) -> String {
    let v = call(
        ctx,
        "payment_create",
        json!({
            "direction": "in",
            "payDate": pay_date,
            "account": "农行",
            "amountCents": amount_cents,
            "partyCode": "01-001",
            "projectCode": "GY-2026-001",
            "note": "对账用例",
            "ledgerSeq": ledger_seq,
        }),
    )
    .unwrap();
    v["payment"]["id"].as_str().unwrap().to_string()
}

fn items(value: &Value) -> &Vec<Value> {
    value["items"].as_array().expect("items 应为数组")
}

/// 在 items 里按 `ledgerRef` 找一行。
fn item_by_ledger_ref<'a>(value: &'a Value, ledger_ref: &str) -> &'a Value {
    items(value)
        .iter()
        .find(|item| item["ledgerRef"].as_str() == Some(ledger_ref))
        .unwrap_or_else(|| panic!("没有 ledgerRef = {ledger_ref} 的行：{value}"))
}

/// ① 单据域：绿（对上）/ 黄（金额差）/ 红（台账独有 + 软件独有）。
#[test]
fn recon_compare_document_scope_reports_all_four_colors() {
    let (dir, ctx) = ctx();
    create_doc(&ctx, "M-001", "2026-11-01", 100_000, "光伏组件");
    create_doc(&ctx, "M-002", "2026-11-02", 60_000, "逆变器");
    // 软件有、台账没有 → software_only 红
    create_doc(&ctx, "M-003", "2026-11-03", 30_000, "支架");

    let path = write_csv(
        &dir,
        "documents.csv",
        "单据号,日期,单据金额\n\
         M-001,2026-11-01,1000.00\n\
         M-002,2026-11-02,601.00\n\
         M-888,2026-11-03,1.00\n",
    );

    let report = call(
        &ctx,
        "recon_compare",
        json!({"scope": "document", "csvPath": path}),
    )
    .unwrap();

    assert_eq!(report["scope"], "document");
    assert_eq!(report["csvPath"], path);
    assert_eq!(report["rows"], 3, "CSV 数据行数：{report}");
    assert_eq!(report["toleranceCents"], 0, "容差缺省 0");
    assert_eq!(report["green"], 1, "{report}");
    assert_eq!(report["yellow"], 1, "{report}");
    assert_eq!(report["red"], 2, "台账独有 1 + 软件独有 1：{report}");
    assert_eq!(report["gray"], 0, "{report}");
    assert_eq!(report["matched"], 2, "绿 + 黄");

    let green = item_by_ledger_ref(&report, "M-001");
    assert_eq!(green["color"], "green");
    assert_eq!(green["reason"], "matched");
    assert_eq!(green["docAmountCents"], 100_000, "金额是服务层整数分原值");

    let yellow = item_by_ledger_ref(&report, "M-002");
    assert_eq!(yellow["color"], "yellow");
    assert_eq!(yellow["reason"], "amount_gap");

    let ledger_only = item_by_ledger_ref(&report, "M-888");
    assert_eq!(ledger_only["color"], "red");
    assert_eq!(ledger_only["reason"], "ledger_only");

    let software_only = items(&report)
        .iter()
        .find(|item| item["reason"] == "software_only")
        .expect("应有软件独有行");
    assert_eq!(software_only["color"], "red");
    assert_eq!(software_only["docNo"], "M-003");

    // scopeNote 原样透传：服务层写了「只覆盖 CSV 这一段」，命令层不得裁掉
    let note = report["scopeNote"]
        .as_str()
        .expect("scopeNote 必须是字符串");
    assert!(!note.is_empty(), "scopeNote 不得为空");
    assert!(note.contains("单据"), "scopeNote 应说明单据域：{note}");
}

/// ② 流水域：按「流水序号」比 `payments.ledger_seq`。
#[test]
fn recon_compare_payment_scope_compares_ledger_seq() {
    let (dir, ctx) = ctx();
    create_payment(&ctx, "S-001", "2026-11-05", 50_000);

    let path = write_csv(
        &dir,
        "payments.csv",
        "流水序号,日期,金额,对方\n\
         S-001,2026-11-05,500.00,安国市津桓商贸有限公司\n",
    );

    let report = call(
        &ctx,
        "recon_compare",
        json!({"scope": "payment", "csvPath": path}),
    )
    .unwrap();

    assert_eq!(report["scope"], "payment");
    assert_eq!(report["rows"], 1);
    assert_eq!(report["green"], 1, "{report}");
    assert_eq!(report["red"], 0, "{report}");
    let row = item_by_ledger_ref(&report, "S-001");
    assert_eq!(row["color"], "green");
    assert_eq!(row["docNo"], "S-001");
    assert_eq!(row["docAmountCents"], 50_000);
    let note = report["scopeNote"]
        .as_str()
        .expect("scopeNote 必须是字符串");
    assert!(note.contains("流水"), "scopeNote 应说明流水域：{note}");
}

/// ③ 缺 `csvPath`（含空串/纯空白）与缺 `scope`：进服务层之前就报 `invalid_args`。
#[test]
fn recon_compare_requires_csv_path_and_scope() {
    let (_dir, ctx) = ctx();

    let missing = call(&ctx, "recon_compare", json!({"scope": "document"})).unwrap_err();
    assert_eq!(missing.code, "invalid_args");
    assert!(
        missing.message.contains("csvPath"),
        "应点名 csvPath：{}",
        missing.message
    );

    let blank = call(
        &ctx,
        "recon_compare",
        json!({"scope": "document", "csvPath": "   "}),
    )
    .unwrap_err();
    assert_eq!(blank.code, "invalid_args", "空串不得当成路径");
    assert!(blank.message.contains("csvPath"), "{}", blank.message);

    let no_scope = call(&ctx, "recon_compare", json!({"csvPath": "/tmp/x.csv"})).unwrap_err();
    assert_eq!(no_scope.code, "invalid_args");
    assert!(
        no_scope.message.contains("scope"),
        "应点名 scope：{}",
        no_scope.message
    );
}

/// ④ CSV 不存在 → `not_found`（服务层原文，命令层不改写）。
#[test]
fn recon_compare_missing_csv_is_not_found() {
    let (dir, ctx) = ctx();
    let missing_path = dir.path().join("does-not-exist.csv");
    let err = call(
        &ctx,
        "recon_compare",
        json!({"scope": "document", "csvPath": missing_path.to_string_lossy()}),
    )
    .unwrap_err();

    assert_eq!(err.code, "not_found");
    assert!(
        err.message.contains("CSV 不存在"),
        "应透传服务层文案：{}",
        err.message
    );
}

/// ⑤ 容差：缺省 0 时 1 分差算黄；显式传 1 时同一份 CSV 算绿；负数容差报 `invalid_args`。
#[test]
fn recon_compare_tolerance_defaults_to_zero_and_one_cent_flips_to_green() {
    let (dir, ctx) = ctx();
    create_doc(&ctx, "M-011", "2026-11-10", 100_000, "光伏组件");
    let path = write_csv(&dir, "one_cent.csv", "单据号,单据金额\nM-011,1000.01\n");

    let strict = call(
        &ctx,
        "recon_compare",
        json!({"scope": "document", "csvPath": path}),
    )
    .unwrap();
    assert_eq!(strict["toleranceCents"], 0);
    assert_eq!(strict["yellow"], 1, "缺省 0 = 一分不差：{strict}");
    assert_eq!(strict["green"], 0, "{strict}");
    assert_eq!(strict["items"][0]["reason"], "amount_gap");

    let lenient = call(
        &ctx,
        "recon_compare",
        json!({"scope": "document", "csvPath": path, "toleranceCents": 1}),
    )
    .unwrap();
    assert_eq!(lenient["toleranceCents"], 1);
    assert_eq!(lenient["green"], 1, "容差 1 分 → 绿：{lenient}");
    assert_eq!(lenient["yellow"], 0, "{lenient}");
    assert_eq!(lenient["items"][0]["reason"], "matched");

    let negative = call(
        &ctx,
        "recon_compare",
        json!({"scope": "document", "csvPath": path, "toleranceCents": -1}),
    )
    .unwrap_err();
    assert_eq!(
        negative.code, "invalid_args",
        "服务层 Invalid → invalid_args"
    );
}

/// ⑥ 命令层不重算：除检查时刻外，输出与服务层 `compare_csv` 逐字段一致。
#[test]
fn recon_compare_output_matches_service_layer_verbatim() {
    let (dir, ctx) = ctx();
    create_doc(&ctx, "M-021", "2026-11-12", 88_800, "电缆");
    let path = write_csv(
        &dir,
        "same.csv",
        "单据号,单据金额\nM-021,888.00\nM-777,9.99\n",
    );

    let report = call(
        &ctx,
        "recon_compare",
        json!({"scope": "document", "csvPath": path, "toleranceCents": 5}),
    )
    .unwrap();
    let direct = voucher_core::services::recon::compare_csv(
        &ctx,
        voucher_core::services::recon::Scope::Document,
        std::path::Path::new(&path),
        5,
    )
    .unwrap();
    let direct = serde_json::to_value(direct).unwrap();

    for key in [
        "scope",
        "csvPath",
        "rows",
        "matched",
        "green",
        "yellow",
        "red",
        "gray",
        "toleranceCents",
        "scopeNote",
        "items",
    ] {
        assert_eq!(
            report[key], direct[key],
            "字段 {key} 必须与服务层原值一致（命令层不许重算或裁剪）"
        );
    }
    assert_eq!(report["green"], 1, "{report}");
    assert_eq!(report["red"], 1, "{report}");
    assert!(
        report["checkedAt"].as_str().unwrap().ends_with('Z'),
        "检查时刻由服务层给（UTC）：{report}"
    );
}

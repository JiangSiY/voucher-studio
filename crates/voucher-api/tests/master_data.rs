//! 批二主数据命令的端到端（dispatch → core → schema）冒烟。

use std::sync::OnceLock;

use serde_json::{json, Value};
use voucher_api::{dispatch, CoreContext};
use voucher_core::CoreError;

fn force_secrets() {
    static INIT: OnceLock<()> = OnceLock::new();
    INIT.get_or_init(|| {
        // 进程级稳定路径：OnceLock 只设一次，不能绑在任一用例的 TempDir 上，
        // 否则该目录被删后其余并行用例会指向不存在的 secrets 文件。
        std::env::set_var(
            "CENTER_SECRETS_FILE",
            std::env::temp_dir().join(format!(
                "voucher-master-data-secrets-{}.json",
                std::process::id()
            )),
        );
    });
}

fn ctx() -> (tempdir::TempDir, CoreContext) {
    force_secrets();
    let dir = tempdir::TempDir::new("voucher-master-data");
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

#[test]
fn doc_kind_list_exposes_all_four_tables() {
    let (_d, ctx) = ctx();
    let v = call(&ctx, "doc_kind_list", json!({})).unwrap();
    assert_eq!(v["kinds"].as_array().unwrap().len(), 7);
    assert_eq!(v["requiredFields"].as_array().unwrap().len(), 7);
    assert_eq!(v["displayColumns"].as_array().unwrap().len(), 7);
    assert_eq!(v["namingTemplates"].as_array().unwrap().len(), 7);
    assert!(v["kinds"]
        .as_array()
        .unwrap()
        .iter()
        .any(|k| k["code"] == "contract"));
}

#[test]
fn counterparty_and_project_lifecycle_and_dry_run() {
    let (_d, ctx) = ctx();
    let c = call(
        &ctx,
        "counterparty_create",
        json!({"kind":"customer","name":"凯诗蓝德","shortName":"凯诗","taxNo":"9133"}),
    )
    .unwrap();
    let cid = c["id"].as_str().unwrap().to_string();
    assert_eq!(c["status"], "active");
    // 同名 + 空备注 → 拒绝
    let err = call(
        &ctx,
        "counterparty_create",
        json!({"kind":"customer","name":"凯诗蓝德"}),
    )
    .unwrap_err();
    assert!(err.message.contains("备注"), "{}", err.message);
    // 同名 + 备注 → 允许
    call(
        &ctx,
        "counterparty_create",
        json!({"kind":"customer","name":"凯诗蓝德","remark":"另一个项目"}),
    )
    .unwrap();

    // P1 起 `projects` 里有 63 条项目种子（启动时幂等导入），先取基线再比增量，
    // 避免把「种子条数」写死进这个批二的冒烟用例。
    let baseline = call(&ctx, "project_list", json!({}))
        .unwrap()
        .as_array()
        .unwrap()
        .len();
    let p = call(
        &ctx,
        "project_create",
        json!({"customerKey":cid,"name":"张帅-585kW","bizType":"工商业"}),
    )
    .unwrap();
    let pid = p["id"].as_str().unwrap().to_string();
    // 项目重名不阻止（只由周巡检报警）
    call(
        &ctx,
        "project_create",
        json!({"customerKey":cid,"name":"张帅-585kW"}),
    )
    .unwrap();
    call(&ctx, "project_deactivate", json!({"id":pid})).unwrap();
    let active = call(&ctx, "project_list", json!({})).unwrap();
    assert_eq!(active.as_array().unwrap().len(), baseline + 1);
    let all = call(&ctx, "project_list", json!({"includeInactive":true})).unwrap();
    assert_eq!(all.as_array().unwrap().len(), baseline + 2);

    // 附件干跑：空库不报错，也不改任何文件
    let preview = call(&ctx, "archive_rename_preview", json!({})).unwrap();
    assert_eq!(preview["total"], 0);
    assert_eq!(preview["changed"], 0);
}

#[test]
fn unknown_doc_kind_is_rejected_by_whitelist() {
    let (_d, ctx) = ctx();
    let err = call(
        &ctx,
        "counterparty_create",
        json!({"kind":"warehouse","name":"X"}),
    )
    .unwrap_err();
    assert!(
        err.message.contains("customer / supplier"),
        "{}",
        err.message
    );
    // 直接验核心白名单（不经过 HTTP）
    assert!(matches!(
        voucher_core::services::doc_kind::DocKind::parse("warehouse"),
        Err(CoreError::Invalid(_))
    ));
}

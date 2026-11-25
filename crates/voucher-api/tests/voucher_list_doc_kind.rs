//! 批二列表侧补口：`RowMeta.doc_kind` 派生 + `VoucherQuery.doc_kinds` 服务端筛选。

use std::sync::OnceLock;

use voucher_api::vouchers::{list_voucher_ids, list_vouchers, VoucherListResult};
use voucher_core::models::biz::BizFields;
use voucher_core::models::{NewVoucher, Voucher};
use voucher_core::services::query::VoucherQuery;
use voucher_core::{services::biz, CoreContext};

fn force_secrets(dir: &std::path::Path) {
    static INIT: OnceLock<()> = OnceLock::new();
    INIT.get_or_init(|| {
        std::env::set_var(
            "CENTER_SECRETS_FILE",
            dir.join(format!("secrets-{}.json", std::process::id())),
        );
    });
}

fn ctx() -> (tempdir::TempDir, CoreContext) {
    let dir = tempdir::TempDir::new("voucher-doc-kinds");
    force_secrets(dir.path());
    let ctx = CoreContext::init(Some(dir.path().to_path_buf())).unwrap();
    (dir, ctx)
}

mod tempdir {
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicU64, Ordering};

    static TEMP_SEQ: AtomicU64 = AtomicU64::new(0);

    pub struct TempDir(PathBuf);
    impl TempDir {
        pub fn new(prefix: &str) -> Self {
            let nanos = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos();
            let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
            let path =
                std::env::temp_dir().join(format!("{prefix}-{}-{nanos}-{seq}", std::process::id()));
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

fn create(ctx: &CoreContext, no: &str) -> Voucher {
    voucher_core::services::voucher_mgr::create_voucher(
        ctx,
        NewVoucher {
            voucher_no: no.to_string(),
            voucher_date: "2026-07-16".to_string(),
            description: format!("doc-kind-test-{no}"),
            ..Default::default()
        },
    )
    .unwrap()
}

fn save_doc_type(ctx: &CoreContext, id: i64, doc_type: &str) {
    ctx.db
        .with_conn(|conn| {
            biz::save(
                conn,
                id,
                &BizFields {
                    doc_type: doc_type.to_string(),
                    ..Default::default()
                },
            )
        })
        .unwrap();
}

fn query(kinds: &[&str]) -> VoucherQuery {
    VoucherQuery {
        page: 1,
        page_size: 50,
        doc_kinds: kinds.iter().map(|s| s.to_string()).collect(),
        ..Default::default()
    }
}

#[test]
fn doc_kind_is_derived_and_filters_rows_total_and_meta_consistently() {
    let (_d, ctx) = ctx();
    let r = create(&ctx, "DK-001");
    let p = create(&ctx, "DK-002");
    let u = create(&ctx, "DK-003");
    save_doc_type(&ctx, r.id, "应收");
    save_doc_type(&ctx, p.id, "应付");
    // u 没有 voucher_ext 行 → 未分类。

    // 不筛：三条都在，meta.doc_kind 分别为 receivable / payable / ""。
    let all: VoucherListResult = list_vouchers(&ctx, query(&[])).unwrap();
    assert_eq!(all.total, 3);
    assert_eq!(all.items.len(), 3);
    assert_eq!(all.meta[&r.id].doc_kind, "receivable");
    assert_eq!(all.meta[&p.id].doc_kind, "payable");
    assert_eq!(all.meta[&u.id].doc_kind, "");

    // 单类：行数、total、meta 三者一致。
    let recv: VoucherListResult = list_vouchers(&ctx, query(&["receivable"])).unwrap();
    assert_eq!(recv.total, 1);
    assert_eq!(recv.items.len(), 1);
    assert_eq!(recv.items[0].id, r.id);
    assert_eq!(recv.meta[&r.id].doc_kind, "receivable");

    // 多类：OR。
    let both: VoucherListResult = list_vouchers(&ctx, query(&["receivable", "payable"])).unwrap();
    assert_eq!(both.total, 2);
    assert_eq!(both.items.len(), 2);
    let mut ids: Vec<i64> = both.items.iter().map(|v| v.id).collect();
    ids.sort_unstable();
    let mut want = vec![r.id, p.id];
    want.sort_unstable();
    assert_eq!(ids, want);

    // 未分类（空串）：只命中无 ext 的 u。
    let unclassified: VoucherListResult = list_vouchers(&ctx, query(&[""])).unwrap();
    assert_eq!(unclassified.total, 1);
    assert_eq!(unclassified.items.len(), 1);
    assert_eq!(unclassified.items[0].id, u.id);
    assert_eq!(unclassified.meta[&u.id].doc_kind, "");

    // list_ids 与 list 同口径。
    let ids = list_voucher_ids(&ctx, query(&["receivable", "payable"])).unwrap();
    assert_eq!(ids.len(), 2);
}

#[test]
fn invalid_doc_kind_is_rejected_with_available_values() {
    let (_d, ctx) = ctx();
    let err = list_vouchers(&ctx, query(&["not-a-kind"])).expect_err("非法 doc_kind 必须报错");
    assert!(
        err.message.contains("未知的 doc_kind 筛选") && err.message.contains("receivable"),
        "unexpected error: {err:?}"
    );
    // list_ids 走同一校验入口。
    let err = list_voucher_ids(&ctx, query(&["还是不对"])).expect_err("非法 doc_kind 必须报错");
    assert!(err.message.contains("未知的 doc_kind 筛选"));
}

#[test]
fn explain_query_plan_has_no_temp_btree() {
    let (_d, ctx) = ctx();
    let unfiltered = plan(&ctx, "SELECT COUNT(*) FROM vouchers");
    let filtered = plan(
        &ctx,
        "SELECT COUNT(*) FROM vouchers \
         WHERE (SELECT ve.doc_type FROM voucher_ext ve \
                WHERE ve.voucher_id = vouchers.id AND ve.deleted_at IS NULL) = '应收'",
    );
    println!("EXPLAIN QUERY PLAN unfiltered:\n{}", unfiltered.join("\n"));
    println!(
        "EXPLAIN QUERY PLAN doc_kinds=receivable:\n{}",
        filtered.join("\n")
    );
    for p in unfiltered.iter().chain(filtered.iter()) {
        assert!(!p.contains("TEMP B-TREE"), "筛选不应引入全表临时表：{p}");
    }
    assert!(filtered.iter().any(|p| p.contains("SEARCH ve")));
}

fn plan(ctx: &CoreContext, sql: &str) -> Vec<String> {
    ctx.db
        .with_conn(|conn| {
            let mut stmt = conn.prepare(&format!("EXPLAIN QUERY PLAN {sql}"))?;
            let rows = stmt.query_map([], |r| r.get::<_, String>(3))?;
            let mut out = Vec::new();
            for r in rows {
                out.push(r?);
            }
            Ok(out)
        })
        .unwrap()
}

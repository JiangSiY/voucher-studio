//! 批三：排序白名单、分组下推（C1-14 B 案）与 biz_fields_batch。

use std::sync::OnceLock;

use serde_json::json;
use voucher_api::vouchers::get_biz_fields_batch;
use voucher_api::vouchers::{list_voucher_ids, list_vouchers, VoucherListResult};
use voucher_core::models::biz::BizFields;
use voucher_core::models::{NewVoucher, Voucher, VoucherStatus};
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
    let dir = tempdir::TempDir::new("voucher-list-group");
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

fn create(
    ctx: &CoreContext,
    no: &str,
    date: &str,
    amount: Option<i64>,
    status: VoucherStatus,
) -> Voucher {
    voucher_core::services::voucher_mgr::create_voucher(
        ctx,
        NewVoucher {
            voucher_no: no.to_string(),
            voucher_date: date.to_string(),
            description: format!("group-test-{no}"),
            amount_cents: amount,
            status: Some(status),
            ..Default::default()
        },
    )
    .unwrap()
}

fn save_doc_type(ctx: &CoreContext, id: i64, doc_type: &str, category: &str) {
    ctx.db
        .with_conn(|conn| {
            biz::save(
                conn,
                id,
                &BizFields {
                    doc_type: doc_type.to_string(),
                    category: category.to_string(),
                    ..Default::default()
                },
            )
        })
        .unwrap();
}

fn base_query() -> VoucherQuery {
    VoucherQuery {
        page: 1,
        page_size: 50,
        ..Default::default()
    }
}

#[test]
fn sort_whitelist_covers_columns_and_keeps_amount_nulls_last() {
    let (_d, ctx) = ctx();
    let a = create(&ctx, "S-100", "2026-07-01", Some(100), VoucherStatus::Draft);
    let b = create(&ctx, "S-300", "2026-07-02", Some(300), VoucherStatus::Draft);
    let c = create(&ctx, "S-NULL", "2026-07-03", None, VoucherStatus::Draft);
    let d = create(&ctx, "S-200", "2026-07-04", Some(200), VoucherStatus::Draft);

    let asc = list_vouchers(
        &ctx,
        VoucherQuery {
            sort: Some("amount_asc".into()),
            ..base_query()
        },
    )
    .unwrap();
    assert_eq!(
        asc.items.iter().map(|v| v.id).collect::<Vec<_>>(),
        vec![a.id, d.id, b.id, c.id]
    );

    let desc = list_vouchers(
        &ctx,
        VoucherQuery {
            sort: Some("amount_desc".into()),
            ..base_query()
        },
    )
    .unwrap();
    assert_eq!(
        desc.items.iter().map(|v| v.id).collect::<Vec<_>>(),
        vec![b.id, d.id, a.id, c.id]
    );

    // 固定列集合逐列至少走通一次（非法值另测）。
    for sort in [
        "date_asc",
        "date_desc",
        "counterparty_asc",
        "counterparty_desc",
        "description_asc",
        "description_desc",
        "created_at_asc",
        "created_at_desc",
        "updated_at_asc",
        "updated_at_desc",
        "exported_at_asc",
        "exported_at_desc",
        "status_asc",
        "status_desc",
    ] {
        let r = list_vouchers(
            &ctx,
            VoucherQuery {
                sort: Some(sort.into()),
                ..base_query()
            },
        )
        .unwrap_or_else(|e| panic!("sort {sort} 应通过：{e:?}"));
        assert_eq!(r.total, 4, "sort {sort}");
    }
}

#[test]
fn invalid_sort_and_group_are_rejected_with_available_values() {
    let (_d, ctx) = ctx();
    let err = list_vouchers(
        &ctx,
        VoucherQuery {
            sort: Some("amount_sideways".into()),
            ..base_query()
        },
    )
    .expect_err("非法排序必须报错");
    assert!(err.message.contains("未知的排序值"), "{err:?}");
    assert!(err.message.contains("counterparty_asc"), "{err:?}");

    let err = list_vouchers(
        &ctx,
        VoucherQuery {
            group_by: Some("bogus".into()),
            ..base_query()
        },
    )
    .expect_err("非法分组必须报错");
    assert!(err.message.contains("未知的分组键"), "{err:?}");
    assert!(err.message.contains("date_month"), "{err:?}");
}

#[test]
fn grouped_pages_are_contiguous_and_totals_are_consistent() {
    let (_d, ctx) = ctx();
    // 3 个月份组，每组 2 行；page_size=3 → 第 2 页会从上一页同组中间续上。
    let r1 = create(
        &ctx,
        "G-0701",
        "2026-07-01",
        Some(100),
        VoucherStatus::Draft,
    );
    let r2 = create(
        &ctx,
        "G-0702",
        "2026-07-02",
        Some(200),
        VoucherStatus::Draft,
    );
    let p1 = create(
        &ctx,
        "G-0601",
        "2026-06-01",
        Some(300),
        VoucherStatus::Reviewed,
    );
    let p2 = create(
        &ctx,
        "G-0602",
        "2026-06-02",
        Some(400),
        VoucherStatus::Reviewed,
    );
    let u1 = create(
        &ctx,
        "G-0501",
        "2026-05-01",
        Some(500),
        VoucherStatus::Exported,
    );
    let u2 = create(
        &ctx,
        "G-0502",
        "2026-05-02",
        Some(600),
        VoucherStatus::Exported,
    );
    save_doc_type(&ctx, r1.id, "应收", "服务");
    save_doc_type(&ctx, r2.id, "应收", "服务");
    save_doc_type(&ctx, p1.id, "应付", "采购");
    save_doc_type(&ctx, p2.id, "应付", "采购");
    // u1/u2 无 ext → 未分类。

    let page1 = list_vouchers(
        &ctx,
        VoucherQuery {
            group_by: Some("date_month".into()),
            sort: Some("date_asc".into()),
            page: 1,
            page_size: 3,
            ..Default::default()
        },
    )
    .unwrap();
    let page2 = list_vouchers(
        &ctx,
        VoucherQuery {
            group_by: Some("date_month".into()),
            sort: Some("date_asc".into()),
            page: 2,
            page_size: 3,
            ..Default::default()
        },
    )
    .unwrap();

    assert_eq!(page1.total, 6);
    assert_eq!(page1.group_total, 3);
    assert_eq!(
        page1
            .groups
            .iter()
            .map(|g| (g.key.as_str(), g.count))
            .collect::<Vec<_>>(),
        vec![("2026-05", 2), ("2026-06", 2), ("2026-07", 2)]
    );
    assert_eq!(page1.items.len(), 3);
    assert_eq!(page2.items.len(), 3);

    let keys1: Vec<String> = page1
        .items
        .iter()
        .map(|v| page1.group_keys[&v.id].clone())
        .collect();
    let keys2: Vec<String> = page2
        .items
        .iter()
        .map(|v| page2.group_keys[&v.id].clone())
        .collect();
    assert_eq!(keys1, vec!["2026-05", "2026-05", "2026-06"]);
    assert_eq!(keys2, vec!["2026-06", "2026-07", "2026-07"]);
    assert_eq!(
        keys1.last(),
        keys2.first(),
        "第 2 页首行若延续第 1 页末组，组头不应重复"
    );

    let mut all: Vec<i64> = page1.items.iter().map(|v| v.id).collect();
    all.extend(page2.items.iter().map(|v| v.id));
    all.sort_unstable();
    let mut want = vec![r1.id, r2.id, p1.id, p2.id, u1.id, u2.id];
    want.sort_unstable();
    assert_eq!(all, want, "跨页行不丢不重");

    // 组内排序：07 组内 date_asc 应为 0701、0702（在第 2 页尾部）。
    assert_eq!(
        page2
            .items
            .iter()
            .filter(|v| page2.group_keys[&v.id] == "2026-07")
            .map(|v| v.id)
            .collect::<Vec<_>>(),
        vec![r1.id, r2.id]
    );

    // list_ids 与分组列表同序（跨页全量）。
    let ids = list_voucher_ids(
        &ctx,
        VoucherQuery {
            group_by: Some("date_month".into()),
            sort: Some("date_asc".into()),
            ..base_query()
        },
    )
    .unwrap();
    assert_eq!(ids, vec![r2.id, r1.id, p2.id, p1.id, u2.id, u1.id]);

    // doc_kind 分组同样要返回组键与组数（三个组：应收/未分类/应付）。
    let by_kind = list_vouchers(
        &ctx,
        VoucherQuery {
            group_by: Some("doc_kind".into()),
            ..base_query()
        },
    )
    .unwrap();
    assert_eq!(by_kind.group_total, 3);
    assert_eq!(by_kind.items.len(), 6);
    assert_eq!(by_kind.meta[&r1.id].doc_kind, "receivable");
    assert_eq!(by_kind.group_keys[&r1.id], "receivable");
    assert_eq!(by_kind.group_keys[&u1.id], "");
}

#[test]
fn no_group_keeps_legacy_sql_and_does_not_return_groups() {
    let (_d, ctx) = ctx();
    create(&ctx, "N-1", "2026-07-01", Some(100), VoucherStatus::Draft);
    let r: VoucherListResult = list_vouchers(&ctx, base_query()).unwrap();
    assert_eq!(r.total, 1);
    assert_eq!(r.group_total, 0);
    assert!(r.groups.is_empty());
    assert!(r.group_keys.is_empty());
}

#[test]
fn explain_group_query_has_no_full_table_temp_btree() {
    let (_d, ctx) = ctx();
    for (label, sql) in [
        (
            "unfiltered-count",
            "SELECT COUNT(*) FROM vouchers".to_string(),
        ),
        (
            "group-date-month",
            "SELECT vouchers.id, substr(vouchers.voucher_date, 1, 7) AS group_key \
             FROM vouchers ORDER BY voucher_date ASC, id ASC LIMIT 20"
                .to_string(),
        ),
        (
            "group-status",
            "SELECT vouchers.id, vouchers.status AS group_key FROM vouchers \
             ORDER BY vouchers.status ASC, id ASC LIMIT 20"
                .to_string(),
        ),
        (
            // 两阶段分组的「组内页查询」：先按组过滤，再按日期排序；
            // 组汇总的 GROUP BY 只产生组键临时表，不物化全表行。
            "group-doc-kind-page",
            "SELECT vouchers.id FROM vouchers WHERE (CASE \
             (SELECT ve.doc_type FROM voucher_ext ve WHERE ve.voucher_id = vouchers.id \
             AND ve.deleted_at IS NULL) WHEN '应收' THEN 'receivable' ELSE '' END) = 'receivable' \
             ORDER BY voucher_date ASC, id ASC LIMIT 20"
                .to_string(),
        ),
    ] {
        let plan = plan(&ctx, &sql);
        println!("EXPLAIN QUERY PLAN {label}:\n{}", plan.join("\n"));
        for p in &plan {
            assert!(
                !p.contains("TEMP B-TREE"),
                "{label} 不应出现 TEMP B-TREE：{p}"
            );
        }
    }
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

#[test]
fn biz_fields_batch_matches_single_and_rejects_over_500() {
    let (_d, ctx) = ctx();
    let a = create(&ctx, "B-1", "2026-07-01", Some(100), VoucherStatus::Draft);
    let b = create(
        &ctx,
        "B-2",
        "2026-07-02",
        Some(200),
        VoucherStatus::Reviewed,
    );
    let c = create(&ctx, "B-3", "2026-07-03", None, VoucherStatus::Draft);
    save_doc_type(&ctx, a.id, "应收", "服务");
    save_doc_type(&ctx, b.id, "应付", "采购");

    let ids = vec![a.id, b.id, c.id];
    let batch = get_biz_fields_batch(&ctx, ids.clone()).unwrap();
    assert_eq!(batch.len(), 3);
    for id in ids {
        let single = voucher_api::biz::get_biz_fields(&ctx, id).unwrap();
        let want = serde_json::to_value(single).unwrap();
        let got = serde_json::to_value(&batch[&id]).unwrap();
        assert_eq!(got, want, "id {id} 批量与单条必须逐字段一致");
    }

    // 不存在的 id 与单条命令同口径：NotFound。
    let err = get_biz_fields_batch(&ctx, vec![999_999]).expect_err("不存在必须报错");
    assert_eq!(err.code, "not_found");

    // 上限 500：501 个 id 直接拒绝，不做任何查询。
    let too_many: Vec<i64> = (1..=501).collect();
    let err = get_biz_fields_batch(&ctx, too_many).expect_err("超 500 必须拒绝");
    assert!(err.message.contains("最多 500"), "{err:?}");
    assert_eq!(err.code, "invalid");

    // 命令层 dispatch 也可用（参数名 ids，camelCase 由 get 统一处理）。
    let out = voucher_api::dispatch(
        &ctx,
        "biz_fields_batch",
        json!({ "ids": [a.id, b.id, c.id] }),
    )
    .unwrap();
    assert_eq!(out.as_object().unwrap().len(), 3);
}

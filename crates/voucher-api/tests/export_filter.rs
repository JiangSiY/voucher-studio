//! 批四-A：导出批次落库前的四类筛选（日期区间 / 状态多选 / 有无附件 / 是否已导出）。

use voucher_api::export::export_table;
use voucher_core::db::repos::attachment_repo;
use voucher_core::models::{ExportFormat, NewAttachment, NewVoucher, Voucher, VoucherStatus};
use voucher_core::services::query::VoucherQuery;
use voucher_core::CoreContext;

fn force_secrets(dir: &std::path::Path) {
    static INIT: std::sync::OnceLock<()> = std::sync::OnceLock::new();
    INIT.get_or_init(|| {
        std::env::set_var(
            "CENTER_SECRETS_FILE",
            dir.join(format!("secrets-{}.json", std::process::id())),
        );
    });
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

fn ctx() -> (tempdir::TempDir, CoreContext) {
    let dir = tempdir::TempDir::new("voucher-export-filter");
    force_secrets(dir.path());
    let ctx = CoreContext::init(Some(dir.path().to_path_buf())).unwrap();
    (dir, ctx)
}

fn create(ctx: &CoreContext, no: &str, date: &str) -> Voucher {
    voucher_core::services::voucher_mgr::create_voucher(
        ctx,
        NewVoucher {
            voucher_no: no.to_string(),
            voucher_date: date.to_string(),
            description: format!("export-filter-{no}"),
            amount_cents: Some(10_000),
            status: Some(VoucherStatus::Draft),
            ..Default::default()
        },
    )
    .unwrap()
}

fn attach(ctx: &CoreContext, voucher_id: i64) {
    ctx.db
        .with_conn(|conn| {
            attachment_repo::insert(
                conn,
                &NewAttachment {
                    voucher_id,
                    file_name: format!("{voucher_id}.jpg"),
                    file_path: format!("2026/07/{voucher_id}.jpg"),
                    file_hash: format!("hash-{voucher_id}"),
                    file_size: 10,
                    mime_type: "image/jpeg".into(),
                    is_pdf: Some(false),
                    page_count: Some(1),
                },
            )
        })
        .unwrap();
}

fn set_status(ctx: &CoreContext, id: i64, status: &str) {
    ctx.db
        .with_conn(|conn| {
            conn.execute(
                "UPDATE vouchers SET status = ?1 WHERE id = ?2",
                [status, &id.to_string()],
            )?;
            Ok(())
        })
        .unwrap();
}

fn query() -> VoucherQuery {
    VoucherQuery {
        page: 1,
        page_size: 50,
        ..Default::default()
    }
}

fn batch_ids(ctx: &CoreContext, batch_id: i64) -> Vec<i64> {
    voucher_core::services::export::batch_vouchers(ctx, batch_id)
        .unwrap()
        .into_iter()
        .map(|v| v.id)
        .collect()
}

#[test]
fn date_range_exports_only_matching_days_and_keeps_bare_voucher() {
    let (_d, ctx) = ctx();
    let a = create(&ctx, "F-A", "2026-07-01"); // 无附件
    let b = create(&ctx, "F-B", "2026-07-15");
    let _c = create(&ctx, "F-C", "2026-08-01");
    attach(&ctx, b.id);

    let mut f = query();
    f.date_from = Some("2026-07-01".into());
    f.date_to = Some("2026-07-31".into());
    let batch = export_table(&ctx, None, ExportFormat::Csv, Some(f)).unwrap();

    // 日期区间命中 2 条；无附件的 F-A 不被跳过（沿用 fetch_items 口径）
    assert_eq!(batch.voucher_count, 2);
    let ids = batch_ids(&ctx, batch.id);
    assert_eq!(ids.len(), 2);
    assert!(ids.contains(&a.id));
    assert!(ids.contains(&b.id));
}

#[test]
fn status_multi_select_exports_only_matching_statuses() {
    let (_d, ctx) = ctx();
    let a = create(&ctx, "S-A", "2026-07-01");
    let b = create(&ctx, "S-B", "2026-07-02");
    let _c = create(&ctx, "S-C", "2026-07-03");
    set_status(&ctx, a.id, "reviewed");
    set_status(&ctx, b.id, "reviewed");

    let mut f = query();
    f.statuses = vec!["reviewed".into()];
    let batch = export_table(&ctx, None, ExportFormat::Csv, Some(f)).unwrap();
    assert_eq!(batch.voucher_count, 2);
    assert_eq!(batch_ids(&ctx, batch.id), vec![a.id, b.id]);
}

#[test]
fn attachment_dimension_both_directions() {
    let (_d, ctx) = ctx();
    let bare = create(&ctx, "H-BARE", "2026-07-01");
    let attached = create(&ctx, "H-ATT", "2026-07-02");
    attach(&ctx, attached.id);

    let mut only_attached = query();
    only_attached.has_attachment = true;
    let batch = export_table(&ctx, None, ExportFormat::Csv, Some(only_attached)).unwrap();
    assert_eq!(batch.voucher_count, 1);
    assert_eq!(batch_ids(&ctx, batch.id), vec![attached.id]);

    let mut only_bare = query();
    only_bare.no_image = true;
    let batch = export_table(&ctx, None, ExportFormat::Csv, Some(only_bare)).unwrap();
    assert_eq!(batch.voucher_count, 1);
    assert_eq!(batch_ids(&ctx, batch.id), vec![bare.id]);
}

#[test]
fn exported_dimension_never_and_any() {
    let (_d, ctx) = ctx();
    let a = create(&ctx, "E-A", "2026-07-01");
    let b = create(&ctx, "E-B", "2026-07-02");

    // 先只导出 A：A 变 exported，B 仍从未导出。
    export_table(&ctx, Some(vec![a.id]), ExportFormat::Csv, None).unwrap();

    let mut never = query();
    never.exported = Some("never".into());
    let batch = export_table(&ctx, None, ExportFormat::Csv, Some(never)).unwrap();
    assert_eq!(batch.voucher_count, 1);
    assert_eq!(batch_ids(&ctx, batch.id), vec![b.id]);

    let mut any = query();
    any.exported = Some("any".into());
    let batch = export_table(&ctx, None, ExportFormat::Csv, Some(any)).unwrap();
    // 上一步「从未导出」又导出了 B，因此此刻 A、B 都是 exported。
    assert_eq!(batch.voucher_count, 2);
    assert_eq!(batch_ids(&ctx, batch.id), vec![a.id, b.id]);
}

#[test]
fn selected_ids_are_intersected_with_filter() {
    let (_d, ctx) = ctx();
    let a = create(&ctx, "I-A", "2026-07-01");
    let b = create(&ctx, "I-B", "2026-07-02");
    set_status(&ctx, a.id, "reviewed");

    let mut f = query();
    f.statuses = vec!["reviewed".into()];
    // 选中 A+B，但筛选只要 reviewed → 只导出 A；筛选不能被选中列表绕过。
    let batch = export_table(&ctx, Some(vec![a.id, b.id]), ExportFormat::Csv, Some(f)).unwrap();
    assert_eq!(batch.voucher_count, 1);
    assert_eq!(batch_ids(&ctx, batch.id), vec![a.id]);
}

#[test]
fn dispatch_accepts_filter_without_voucher_ids() {
    let (_d, ctx) = ctx();
    let a = create(&ctx, "W-A", "2026-07-01");
    let _b = create(&ctx, "W-B", "2026-08-01");

    let out = voucher_api::dispatch(
        &ctx,
        "export_table",
        serde_json::json!({
            "format": "csv",
            "filter": { "dateFrom": "2026-07-01", "dateTo": "2026-07-31" }
        }),
    )
    .unwrap();
    assert_eq!(out["voucherCount"], 1);
    let batch_id = out["id"].as_i64().unwrap();
    assert_eq!(batch_ids(&ctx, batch_id), vec![a.id]);
}

//! 批三补口：`hasAttachment` 服务端筛选（与 `thumbs` 旧口径逐条等价）。

use std::collections::HashSet;
use std::sync::OnceLock;

use voucher_api::vouchers::{list_vouchers, VoucherListResult};
use voucher_core::db::repos::attachment_repo;
use voucher_core::models::{NewAttachment, NewVoucher, Voucher, VoucherStatus};
use voucher_core::services::query::VoucherQuery;
use voucher_core::CoreContext;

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
    let dir = tempdir::TempDir::new("voucher-list-attachment");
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
            voucher_date: "2026-07-01".to_string(),
            description: format!("attachment-test-{no}"),
            amount_cents: Some(100),
            status: Some(VoucherStatus::Draft),
            ..Default::default()
        },
    )
    .unwrap()
}

fn attach(ctx: &CoreContext, voucher_id: i64, mime: &str) {
    ctx.db
        .with_conn(|conn| {
            attachment_repo::insert(
                conn,
                &NewAttachment {
                    voucher_id,
                    file_name: format!("{voucher_id}.bin"),
                    file_path: format!("2026/07/{voucher_id}.bin"),
                    file_hash: format!("hash-{voucher_id}"),
                    file_size: 10,
                    mime_type: mime.to_string(),
                    is_pdf: Some(mime == "application/pdf"),
                    page_count: Some(1),
                },
            )
        })
        .unwrap();
}

fn mark_booked(ctx: &CoreContext, voucher_id: i64) {
    ctx.db
        .with_conn(|conn| {
            conn.execute(
                "UPDATE vouchers SET ledger_booked_at = '2026-07-02T00:00:00.000Z' WHERE id = ?1",
                [voucher_id],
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

fn ids(r: &VoucherListResult) -> HashSet<i64> {
    r.items.iter().map(|v| v.id).collect()
}

#[test]
fn has_attachment_serializes_camel_case_and_defaults_false() {
    let v = serde_json::to_value(VoucherQuery {
        has_attachment: true,
        ..Default::default()
    })
    .unwrap();
    assert_eq!(v["hasAttachment"], true);
    assert_eq!(v["noImage"], false);
    let d: VoucherQuery = serde_json::from_value(serde_json::json!({})).unwrap();
    assert!(!d.has_attachment);
}

#[test]
fn booked_false_with_attachment_is_one_and_without_is_two() {
    let (_d, ctx) = ctx();
    // 有附件 + 已入账、有附件（PDF，非图片）+ 未入账、无附件 + 未入账。
    let booked_attached = create(&ctx, "A-BOOKED");
    let pending_attached = create(&ctx, "A-PENDING");
    let pending_bare = create(&ctx, "A-BARE");
    attach(&ctx, booked_attached.id, "image/jpeg");
    attach(&ctx, pending_attached.id, "application/pdf");
    mark_booked(&ctx, booked_attached.id);

    // 历史行为：不传筛选 = 3 条。
    let all = list_vouchers(&ctx, query()).unwrap();
    assert_eq!(all.total, 3);
    assert_eq!(all.items.len(), 3);

    // booked=false 单独：2 条。
    let pending = list_vouchers(
        &ctx,
        VoucherQuery {
            booked: Some(false),
            ..query()
        },
    )
    .unwrap();
    assert_eq!(pending.total, 2, "booked=false 应为 2 条");
    assert_eq!(
        ids(&pending),
        HashSet::from([pending_attached.id, pending_bare.id])
    );

    // booked=false + hasAttachment=true：只剩「有附件 + 未入账」1 条。
    let pending_with_att = list_vouchers(
        &ctx,
        VoucherQuery {
            booked: Some(false),
            has_attachment: true,
            ..query()
        },
    )
    .unwrap();
    assert_eq!(pending_with_att.total, 1);
    assert_eq!(pending_with_att.items.len(), 1);
    assert_eq!(ids(&pending_with_att), HashSet::from([pending_attached.id]));
    assert_eq!(
        pending.total - pending_with_att.total,
        1,
        "差异必须来自新维度：2 - 1 = 1"
    );

    // no_image 是反面：只有无附件的 1 条。
    let no_image = list_vouchers(
        &ctx,
        VoucherQuery {
            no_image: true,
            ..query()
        },
    )
    .unwrap();
    assert_eq!(no_image.total, 1);
    assert_eq!(ids(&no_image), HashSet::from([pending_bare.id]));

    // 两者同时为 true：语义矛盾，返回空集（不报错）。
    let contradictory = list_vouchers(
        &ctx,
        VoucherQuery {
            no_image: true,
            has_attachment: true,
            ..query()
        },
    )
    .unwrap();
    assert_eq!(contradictory.total, 0);
    assert!(contradictory.items.is_empty());

    // 与前端「待入账」旧口径逐条等价：booked=false 且 thumbs[id] 存在。
    // thumbs 取每张凭证 id 最小的附件，不筛 mime；这里 PDF 附件也必须算。
    let thumb_ids: HashSet<i64> = pending
        .thumbs
        .keys()
        .copied()
        .filter(|id| ids(&pending).contains(id))
        .collect();
    assert_eq!(thumb_ids, HashSet::from([pending_attached.id]));
    assert_eq!(
        thumb_ids,
        ids(&pending_with_att),
        "hasAttachment 必须与旧 thumbs 口径逐条等价"
    );

    let rows = ctx
        .db
        .with_conn(|conn| {
            attachment_repo::first_thumb_for_vouchers(
                conn,
                &[booked_attached.id, pending_attached.id, pending_bare.id],
            )
        })
        .unwrap();
    assert_eq!(rows.len(), 2, "两个有附件凭证都应有 thumb（不筛 mime）");
    assert!(rows.iter().any(|r| r.0 == pending_attached.id));

    // 分组 + hasAttachment 可叠加（共用 build_filter_where）。
    let grouped = list_vouchers(
        &ctx,
        VoucherQuery {
            has_attachment: true,
            group_by: Some("doc_kind".into()),
            ..query()
        },
    )
    .unwrap();
    assert_eq!(grouped.total, 2);
    assert_eq!(
        grouped.group_total, 1,
        "两条都无 voucher_ext，归入未分类一组"
    );
    assert_eq!(grouped.groups.len(), 1);
    assert_eq!(grouped.groups[0].key, "");
    assert_eq!(grouped.groups[0].count, 2);
    assert_eq!(
        ids(&grouped),
        HashSet::from([booked_attached.id, pending_attached.id])
    );
}

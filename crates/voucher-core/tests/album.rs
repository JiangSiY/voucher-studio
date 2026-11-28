//! P7a-① 册子骨架：`album_plan` / `album_build` 的验收用例。
//!
//! 覆盖：页码连续（四段页脚 `<月> 第 N / 共 M 页`，M == 实际页数）、空月份、
//! 跨月边界、一页 4 张/9 张、长中文摘要折行分页、368 张附件一次只解码一张、
//! 零写入（不改库/不记批次/SCHEMA_VERSION 仍 4）、四段可开关、参数校验。

mod common;

use common::test_ctx;
use rusqlite::params;

use voucher_core::services::album::{
    album_build, album_build_observed, album_plan, AlbumObserver, AlbumSpec, ImageQuality,
    SectionKind, Sections,
};
use voucher_core::services::documents::{self, DocumentInput};

#[derive(Default)]
struct Counter {
    active: usize,
    peak: usize,
    started: usize,
    pages: Vec<(u32, u32, String)>,
}

impl AlbumObserver for Counter {
    fn decode_started(&mut self) {
        self.active += 1;
        self.started += 1;
        self.peak = self.peak.max(self.active);
    }
    fn decode_finished(&mut self) {
        self.active -= 1;
    }
    fn page_finished(&mut self, page: u32, total: u32, footer: &str) {
        self.pages.push((page, total, footer.to_string()));
    }
}

/// 插一张凭证，返回 id
fn add_voucher(
    ctx: &voucher_core::CoreContext,
    no: &str,
    date: &str,
    desc: &str,
    party: &str,
    cents: Option<i64>,
) -> i64 {
    ctx.db
        .with_conn(|conn| {
            conn.execute(
                "INSERT INTO vouchers (voucher_no, voucher_date, description, counterparty, amount_cents, created_at, updated_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, '2026-11-01T00:00:00Z', '2026-11-01T00:00:00Z')",
                params![no, date, desc, party, cents],
            )?;
            Ok(conn.last_insert_rowid())
        })
        .expect("insert voucher")
}

/// 写一张可再生的小 PNG（8×8），返回相对路径
fn write_png(ctx: &voucher_core::CoreContext, name: &str) -> String {
    let rel = format!("2026/11/{name}.png");
    let abs = ctx.paths.attachments.join(&rel);
    std::fs::create_dir_all(abs.parent().expect("parent")).expect("mkdir");
    let img = image::RgbImage::from_pixel(8, 8, image::Rgb([200, 60, 60]));
    img.save_with_format(&abs, image::ImageFormat::Png)
        .expect("save png");
    rel
}

/// 给凭证挂一张图附件（attachments 对 voucher_id 有 UNIQUE 索引 → 每张凭证一张）
fn add_image(ctx: &voucher_core::CoreContext, voucher_id: i64, name: &str) {
    let rel = write_png(ctx, name);
    ctx.db
        .with_conn(|conn| {
            conn.execute(
                "INSERT INTO attachments (voucher_id, file_name, file_path, file_hash, file_size, mime_type, created_at)
                 VALUES (?1, ?2, ?3, ?4, 64, 'image/png', '2026-11-01T00:00:00Z')",
                params![voucher_id, format!("{name}.png"), rel, name],
            )?;
            Ok(())
        })
        .expect("insert attachment");
}

fn add_document(ctx: &voucher_core::CoreContext, date: &str, biz: &str, party: &str, cents: i64) {
    let input = DocumentInput {
        direction: "receivable".into(),
        biz_type: biz.into(),
        doc_date: date.into(),
        party_code: party.into(),
        amount_cents: cents,
        ..Default::default()
    };
    ctx.db
        .with_conn(|conn| documents::create(conn, &input).map(|_| ()))
        .expect("create document");
}

fn spec(month: &str, per_page: usize) -> AlbumSpec {
    AlbumSpec {
        month: month.into(),
        sections: Sections::default(),
        attachment_per_page: per_page,
        ..Default::default()
    }
}

fn pdf_page_count(path: &std::path::Path) -> usize {
    let bytes = std::fs::read(path).expect("read pdf");
    let mut warnings = Vec::new();
    let doc =
        printpdf::PdfDocument::parse(&bytes, &printpdf::PdfParseOptions::default(), &mut warnings)
            .expect("parse pdf");
    doc.pages.len()
}

#[test]
fn plan_and_build_pages_are_continuous_and_footer_carries_month_and_total() {
    let (_tmp, ctx) = test_ctx();
    for i in 0..30 {
        let id = add_voucher(
            &ctx,
            &format!("PZ-11-{i:04}"),
            "2026-11-05",
            "办公用品采购",
            "某供应商",
            Some(10_000),
        );
        if i % 3 == 0 {
            add_image(&ctx, id, &format!("pz-{i}"));
        }
    }
    add_document(&ctx, "2026-11-05", "工商业安装款", "01-001", 300_000);
    add_document(&ctx, "2026-11-20", "材料", "05-001", 120_000);

    let s = spec("2026-11", 4);
    let plan = ctx
        .db
        .with_conn(|conn| album_plan(conn, &ctx.paths, &s))
        .expect("plan");
    assert_eq!(plan.voucher_count, 30);
    assert_eq!(plan.attachment_count, 10);
    assert_eq!(plan.by_biz_type.len(), 2, "两种业务类型各一行");

    // 四段连续：每段的 page_from = 上一段 page_to + 1
    let kinds: Vec<SectionKind> = plan.sections.iter().map(|s| s.kind).collect();
    assert_eq!(
        kinds,
        vec![
            SectionKind::Cover,
            SectionKind::Summary,
            SectionKind::Detail,
            SectionKind::Attachment
        ]
    );
    let mut expect = 1;
    for sec in &plan.sections {
        assert_eq!(sec.page_from, expect, "{:?} 起页应接上一段", sec.kind);
        assert!(sec.page_to >= sec.page_from);
        expect = sec.page_to + 1;
    }
    assert_eq!(plan.total_pages, expect - 1);
    // 附件 10 张 / 每页 4 张 = 3 页
    assert_eq!(
        plan.sections.last().unwrap().page_to - plan.sections.last().unwrap().page_from + 1,
        3
    );

    let out = ctx.paths.exports.join("album-2026-11.pdf");
    std::fs::create_dir_all(&ctx.paths.exports).unwrap();
    let mut counter = Counter::default();
    let built = ctx
        .db
        .with_conn(|conn| album_build_observed(conn, &ctx.paths, &s, &out, &mut counter))
        .expect("build");

    assert_eq!(built.total_pages, plan.total_pages);
    assert_eq!(pdf_page_count(&built.path), plan.total_pages as usize);
    assert!(built.bytes > 1_000, "PDF 不应是空文件");
    // 页脚：每页都印 `<月> 第 N / 共 M 页`，N 从 1 连续到 M，M == 总页数
    assert_eq!(counter.pages.len(), plan.total_pages as usize);
    for (i, (page, total, footer)) in counter.pages.iter().enumerate() {
        assert_eq!(*page, i as u32 + 1);
        assert_eq!(*total, plan.total_pages);
        assert_eq!(footer, &format!("2026-11 第 {} / 共 {} 页", page, total));
    }
}

#[test]
fn empty_month_builds_cover_only_and_reports_zero() {
    let (_tmp, ctx) = test_ctx();
    let s = spec("2026-11", 4);
    let plan = ctx
        .db
        .with_conn(|conn| album_plan(conn, &ctx.paths, &s))
        .expect("plan");
    assert_eq!(plan.voucher_count, 0);
    assert_eq!(plan.attachment_count, 0);
    assert_eq!(plan.total_pages, 1, "空月份只出封面（汇总/明细/附件 0 页）");
    assert_eq!(plan.sections.len(), 1);
    assert_eq!(plan.sections[0].kind, SectionKind::Cover);

    let out = ctx.paths.exports.join("album-empty.pdf");
    std::fs::create_dir_all(&ctx.paths.exports).unwrap();
    let mut counter = Counter::default();
    let built = ctx
        .db
        .with_conn(|conn| album_build_observed(conn, &ctx.paths, &s, &out, &mut counter))
        .expect("build");
    assert_eq!(built.total_pages, 1);
    assert_eq!(pdf_page_count(&built.path), 1);
    assert_eq!(counter.pages[0].2, "2026-11 第 1 / 共 1 页");
}

#[test]
fn month_boundary_excludes_neighbour_months() {
    let (_tmp, ctx) = test_ctx();
    add_voucher(&ctx, "PZ-10", "2026-10-31", "上月最后一天", "甲", Some(100));
    add_voucher(&ctx, "PZ-11a", "2026-11-01", "本月第一天", "乙", Some(200));
    add_voucher(
        &ctx,
        "PZ-11b",
        "2026-11-30",
        "本月最后一天",
        "丙",
        Some(300),
    );
    add_voucher(&ctx, "PZ-12", "2026-12-01", "下月第一天", "丁", Some(400));
    add_document(&ctx, "2026-10-31", "工商业安装款", "01-001", 100);
    add_document(&ctx, "2026-11-01", "工商业安装款", "01-001", 200);
    add_document(&ctx, "2026-11-30", "材料", "05-001", 300);
    add_document(&ctx, "2026-12-01", "材料", "05-001", 400);

    let plan = ctx
        .db
        .with_conn(|conn| album_plan(conn, &ctx.paths, &spec("2026-11", 4)))
        .expect("plan");
    assert_eq!(plan.voucher_count, 2, "只收 11-01 与 11-30");
    let total: i64 = plan.by_biz_type.iter().map(|s| s.amount_cents).sum();
    assert_eq!(total, 500, "10 月与 12 月的单据不得混进来");
}

#[test]
fn attachment_per_page_four_and_nine_round_up() {
    let (_tmp, ctx) = test_ctx();
    for i in 0..10 {
        let id = add_voucher(
            &ctx,
            &format!("PZ-{i:02}"),
            "2026-11-09",
            "票据",
            "商户",
            Some(100),
        );
        add_image(&ctx, id, &format!("a{i}"));
    }
    let pages = |per: usize| {
        let plan = ctx
            .db
            .with_conn(|conn| album_plan(conn, &ctx.paths, &spec("2026-11", per)))
            .expect("plan");
        let sec = plan
            .sections
            .iter()
            .find(|s| s.kind == SectionKind::Attachment)
            .expect("attachment section");
        sec.page_to - sec.page_from + 1
    };
    assert_eq!(pages(4), 3, "10 张 / 4 张每页 = 3 页（向上取整）");
    assert_eq!(pages(9), 2, "10 张 / 9 张每页 = 2 页");
}

#[test]
fn long_chinese_summary_wraps_and_paginates_by_height() {
    let (_tmp, ctx) = test_ctx();
    let long = "很长的中文摘要".repeat(20); // 140 字，必然折两行以上
    for i in 0..30 {
        add_voucher(
            &ctx,
            &format!("PZ-L-{i:03}"),
            "2026-11-15",
            &long,
            "对方",
            Some(12_345),
        );
    }
    // 明细页数由「折两行 → 行高 12mm」决定：不能用 24/28 行简单估算
    let plan = ctx
        .db
        .with_conn(|conn| album_plan(conn, &ctx.paths, &spec("2026-11", 4)))
        .expect("plan");
    let detail = plan
        .sections
        .iter()
        .find(|s| s.kind == SectionKind::Detail)
        .expect("detail section");
    let detail_pages = detail.page_to - detail.page_from + 1;
    // 首页可用高度 232mm → 19 行两行式；剩余 11 行落在第 2 页
    assert_eq!(
        detail_pages, 2,
        "30 行长摘要应排 2 页（19 + 11），而不是 2 页都按 24 行算"
    );
    assert!(plan.total_pages >= detail_pages);
}

#[test]
fn three_hundred_sixty_eight_attachments_decode_one_at_a_time() {
    let (_tmp, ctx) = test_ctx();
    for i in 0..368 {
        let id = add_voucher(
            &ctx,
            &format!("PZ-368-{i:04}"),
            "2026-11-16",
            "批量票据",
            "批量商户",
            Some(1_000),
        );
        add_image(&ctx, id, &format!("bulk-{i}"));
    }
    let s = spec("2026-11", 4);
    let plan = ctx
        .db
        .with_conn(|conn| album_plan(conn, &ctx.paths, &s))
        .expect("plan");
    assert_eq!(plan.voucher_count, 368);
    assert_eq!(plan.attachment_count, 368);
    assert_eq!(
        plan.sections
            .iter()
            .find(|x| x.kind == SectionKind::Attachment)
            .map(|x| x.page_to - x.page_from + 1),
        Some(92),
        "368 / 4 = 92 页"
    );

    let out = ctx.paths.exports.join("album-368.pdf");
    std::fs::create_dir_all(&ctx.paths.exports).unwrap();
    let mut counter = Counter::default();
    let built = ctx
        .db
        .with_conn(|conn| album_build_observed(conn, &ctx.paths, &s, &out, &mut counter))
        .expect("build");
    assert_eq!(counter.started, 368, "368 张都解码一次");
    assert_eq!(
        counter.peak, 1,
        "同时解码张数必须 ≤ 1（峰值不随附件数增长）"
    );
    assert_eq!(built.total_pages, plan.total_pages);
    assert_eq!(pdf_page_count(&built.path), plan.total_pages as usize);
}

#[test]
fn build_is_read_only_and_schema_version_stays_4() {
    let (_tmp, ctx) = test_ctx();
    for i in 0..3 {
        let id = add_voucher(
            &ctx,
            &format!("PZ-R-{i}"),
            "2026-11-07",
            "只读校验",
            "商户",
            Some(500),
        );
        add_image(&ctx, id, &format!("ro-{i}"));
    }
    add_document(&ctx, "2026-11-07", "工商业安装款", "01-001", 50_000);

    let count = |table: &str| -> i64 {
        ctx.db
            .with_conn(|conn| {
                Ok(conn.query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |r| r.get(0))?)
            })
            .expect("count")
    };
    let before = (
        count("vouchers"),
        count("attachments"),
        count("documents"),
        count("export_batches"),
    );
    let out = ctx.paths.exports.join("album-ro.pdf");
    std::fs::create_dir_all(&ctx.paths.exports).unwrap();
    ctx.db
        .with_conn(|conn| album_build(conn, &ctx.paths, &spec("2026-11", 9), &out))
        .expect("build");
    let after = (
        count("vouchers"),
        count("attachments"),
        count("documents"),
        count("export_batches"),
    );
    assert_eq!(before, after, "产册不得写库（含导出批次）");
    assert_eq!(voucher_core::db::schema::SCHEMA_VERSION, 4);
}

#[test]
fn invalid_month_or_attachment_per_page_is_rejected() {
    let (_tmp, ctx) = test_ctx();
    for (month, per) in [
        ("2026-13", 4),
        ("2026-1", 4),
        ("202611", 4),
        ("2026-11", 6),
        ("2026-11", 0),
    ] {
        let s = spec(month, per);
        let err = ctx
            .db
            .with_conn(|conn| album_plan(conn, &ctx.paths, &s))
            .expect_err("应拒绝");
        assert!(
            matches!(err, voucher_core::CoreError::Invalid(_)),
            "{month}/{per} 应是 Invalid，实得 {err:?}"
        );
    }
}

#[test]
fn sections_can_be_switched_off() {
    let (_tmp, ctx) = test_ctx();
    for i in 0..5 {
        let id = add_voucher(
            &ctx,
            &format!("PZ-S-{i}"),
            "2026-11-11",
            "分段开关",
            "商户",
            Some(100),
        );
        add_image(&ctx, id, &format!("s-{i}"));
    }
    let off = |sections: Sections| AlbumSpec {
        month: "2026-11".into(),
        sections,
        attachment_per_page: 4,
        ..Default::default()
    };
    // 只留明细：不应有封面/汇总/附件段
    let plan = ctx
        .db
        .with_conn(|conn| {
            album_plan(
                conn,
                &ctx.paths,
                &off(Sections {
                    cover: false,
                    summary: false,
                    detail: true,
                    attachment: false,
                }),
            )
        })
        .expect("plan");
    assert_eq!(plan.sections.len(), 1);
    assert_eq!(plan.sections[0].kind, SectionKind::Detail);
    assert_eq!(plan.attachment_count, 0);

    // 四段全关 → 报错而不是产出 0 页 PDF
    let err = ctx
        .db
        .with_conn(|conn| {
            album_plan(
                conn,
                &ctx.paths,
                &off(Sections {
                    cover: false,
                    summary: false,
                    detail: false,
                    attachment: false,
                }),
            )
        })
        .expect_err("全关应报错");
    assert!(matches!(err, voucher_core::CoreError::Invalid(_)));
}

/// 写一张指定尺寸的 JPEG（噪声像素，避免纯色被压成极小文件），返回 (相对路径, 源字节)
fn write_jpeg(
    ctx: &voucher_core::CoreContext,
    name: &str,
    w: u32,
    h: u32,
    quality: u8,
) -> (String, u64) {
    let rel = format!("2026/11/{name}.jpg");
    let abs = ctx.paths.attachments.join(&rel);
    std::fs::create_dir_all(abs.parent().expect("parent")).expect("mkdir");
    let mut img = image::RgbImage::new(w, h);
    let mut seed: u32 = 0x1234_5678;
    for px in img.pixels_mut() {
        seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        *px = image::Rgb([(seed >> 16) as u8, (seed >> 8) as u8, seed as u8]);
    }
    img.save_with_format(&abs, image::ImageFormat::Jpeg)
        .expect("save jpeg");
    let _ = quality;
    (rel, std::fs::metadata(&abs).expect("meta").len())
}

/// 给凭证挂一张 JPEG 附件
fn add_jpeg(ctx: &voucher_core::CoreContext, voucher_id: i64, name: &str, w: u32, h: u32) -> u64 {
    let (rel, bytes) = write_jpeg(ctx, name, w, h, 90);
    ctx.db
        .with_conn(|conn| {
            conn.execute(
                "INSERT INTO attachments (voucher_id, file_name, file_path, file_hash, file_size, mime_type, created_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, 'image/jpeg', '2026-11-01T00:00:00Z')",
                params![voucher_id, format!("{name}.jpg"), rel, name, bytes as i64],
            )?;
            Ok(())
        })
        .expect("insert jpeg attachment");
    bytes
}

#[test]
fn shrink_quality_caps_long_edge_at_1600_and_beats_original_bytes() {
    let (_tmp, ctx) = test_ctx();
    let id = add_voucher(&ctx, "SZ-1", "2026-11-05", "大图", "商户", Some(100));
    add_jpeg(&ctx, id, "big", 2000, 1400);

    let out_s = ctx.paths.exports.join("shrink.pdf");
    let shrink = ctx
        .db
        .with_conn(|conn| album_build(conn, &ctx.paths, &spec("2026-11", 4), &out_s))
        .expect("build shrink");
    assert_eq!(shrink.image_long_edge_max, 1600, "Shrink 应缩到长边 1600");

    let out_o = ctx.paths.exports.join("original.pdf");
    let original = ctx
        .db
        .with_conn(|conn| {
            album_build(
                conn,
                &ctx.paths,
                &AlbumSpec {
                    image_quality: ImageQuality::Original,
                    ..spec("2026-11", 4)
                },
                &out_o,
            )
        })
        .expect("build original");
    assert_eq!(original.image_long_edge_max, 2000, "Original 不得缩放");
    assert!(
        shrink.bytes < original.bytes,
        "压缩后整册应更小：shrink={} original={}",
        shrink.bytes,
        original.bytes
    );
}

#[test]
fn small_jpeg_is_embedded_verbatim_without_reencode() {
    let (_tmp, ctx) = test_ctx();
    let id = add_voucher(&ctx, "SZ-2", "2026-11-06", "小图", "商户", Some(100));
    let source = add_jpeg(&ctx, id, "small", 1253, 743);

    let out = ctx.paths.exports.join("verbatim.pdf");
    let built = ctx
        .db
        .with_conn(|conn| album_build(conn, &ctx.paths, &spec("2026-11", 4), &out))
        .expect("build");
    assert_eq!(built.image_long_edge_max, 1253, "≤1600 的图不得放大/缩小");
    assert_eq!(
        built.embedded_image_bytes, source,
        "≤1600 的 JPEG 应原字节嵌入（零重编码）"
    );
}

#[test]
fn jpeg_over_target_is_downscaled_and_smaller_than_source() {
    let (_tmp, ctx) = test_ctx();
    let id = add_voucher(&ctx, "SZ-3", "2026-11-07", "4K", "商户", Some(100));
    let source = add_jpeg(&ctx, id, "wide", 2400, 1600);

    let out = ctx.paths.exports.join("wide.pdf");
    let built = ctx
        .db
        .with_conn(|conn| album_build(conn, &ctx.paths, &spec("2026-11", 4), &out))
        .expect("build");
    assert_eq!(built.image_long_edge_max, 1600);
    assert!(
        built.embedded_image_bytes < source,
        "q80 后应小于源：{} vs {}",
        built.embedded_image_bytes,
        source
    );
}

#[test]
fn estimate_is_pure_calibrated_and_stable_without_remembering_builds() {
    let (_tmp, ctx) = test_ctx();
    let id = add_voucher(&ctx, "SZ-4", "2026-11-08", "估算", "商户", Some(100));
    add_jpeg(&ctx, id, "est", 1800, 1200);
    let plan = ctx
        .db
        .with_conn(|conn| album_plan(conn, &ctx.paths, &spec("2026-11", 4)))
        .expect("plan");
    assert_eq!(
        plan.estimate_basis, "calibrated",
        "有可读附件时应按标定系数估"
    );
    assert!(plan.estimated_bytes > 0, "估算不应为 0");

    // 纯函数：同一份数据连问两次，数字必须一模一样（旧实现会把上一本册子的均值记进来）。
    let again = ctx
        .db
        .with_conn(|conn| album_plan(conn, &ctx.paths, &spec("2026-11", 4)))
        .expect("plan");
    assert_eq!(plan.estimated_bytes, again.estimated_bytes);
    assert_eq!(plan.estimate_basis, again.estimate_basis);

    // 产一本册子也不该改变下一次的估算（没有进程级记忆）。
    let out = ctx.paths.exports.join("est.pdf");
    ctx.db
        .with_conn(|conn| album_build(conn, &ctx.paths, &spec("2026-11", 4), &out))
        .expect("build");
    let after = ctx
        .db
        .with_conn(|conn| album_plan(conn, &ctx.paths, &spec("2026-11", 4)))
        .expect("plan");
    assert_eq!(plan.estimated_bytes, after.estimated_bytes);
    assert_eq!(after.estimate_basis, "calibrated");
}

#[test]
fn estimate_is_within_35_percent_of_actual_album_bytes() {
    // 这是「量级可信」，不是「精确预测」：实际字节随图片内容、字体子集化波动。
    let (_tmp, ctx) = test_ctx();
    let a = add_voucher(&ctx, "SZ-5", "2026-11-09", "估算-小图", "商户", Some(100));
    add_jpeg(&ctx, a, "est-small", 1200, 900);
    let b = add_voucher(&ctx, "SZ-6", "2026-11-10", "估算-大图", "商户", Some(200));
    add_jpeg(&ctx, b, "est-large", 2400, 1600);

    let plan = ctx
        .db
        .with_conn(|conn| album_plan(conn, &ctx.paths, &spec("2026-11", 4)))
        .expect("plan");
    let out = ctx.paths.exports.join("estimate.pdf");
    let built = ctx
        .db
        .with_conn(|conn| album_build(conn, &ctx.paths, &spec("2026-11", 4), &out))
        .expect("build");
    let diff = (plan.estimated_bytes as f64 - built.bytes as f64).abs() / built.bytes as f64;
    assert!(
        diff <= 0.35,
        "估算与实际偏差应 ≤35%（量级可信即可）：est={} actual={} diff={:.1}%",
        plan.estimated_bytes,
        built.bytes,
        diff * 100.0
    );
}

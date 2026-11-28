//! P7a-③ 月册命令层端到端：`dispatch` → core（`services::album`）→ `AlbumPlan` / `AlbumBuilt`。
//!
//! 覆盖五件事：① `album_plan` 输出与服务层**逐字段一致**（零计算的硬证据）；
//! ② `album_build` 只往导出目录写一个 PDF、四键结果与文件一致、库一行不改；
//! ③ 四段开关：关掉附件段后总页数变小、附件数归零；
//! ④ 月份形状错 / `attachmentPerPage` 不是 4 或 9 → `invalid_args` 且是人话（不是 serde 原文）；
//! ⑤ `imageQuality:"original"` 产出的册子比 `"shrink"` 大（同一批附件对照）。
//!
//! 断言只用服务层原值或文件事实（存在、字节数），命令层没有可复算的东西——
//! 这正是「只解包 + 错误映射」的验证方式。

use std::path::Path;
use std::sync::OnceLock;

use serde_json::{json, Value};
use voucher_api::{dispatch, ApiError, CoreContext};

use voucher_core::services::album::AlbumSpec;

fn force_secrets() {
    static INIT: OnceLock<()> = OnceLock::new();
    INIT.get_or_init(|| {
        std::env::set_var(
            "CENTER_SECRETS_FILE",
            std::env::temp_dir().join(format!(
                "voucher-p7-commands-secrets-{}.json",
                std::process::id()
            )),
        );
    });
}

fn ctx() -> (tempdir::TempDir, CoreContext) {
    force_secrets();
    let dir = tempdir::TempDir::new("voucher-p7-commands");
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

fn call(ctx: &CoreContext, cmd: &str, args: Value) -> Result<Value, ApiError> {
    dispatch(ctx, cmd, args)
}

/// 建一张单据（声呐：单据进汇总段的小计，`amount_cents` 是整数分）。
fn create_doc(ctx: &CoreContext, biz: &str, date: &str, party: &str, cents: i64) {
    call(
        ctx,
        "document_create",
        json!({
            "direction": "receivable",
            "bizType": biz,
            "docDate": date,
            "partyCode": party,
            "amountCents": cents,
        }),
    )
    .expect("建单据");
}

/// 插一张凭证，返回 id（月册的「凭证数」与附件都挂在这张表上）。
fn add_voucher(ctx: &CoreContext, no: &str, date: &str, party: &str, cents: i64) -> i64 {
    ctx.db
        .with_conn(|conn| {
            conn.execute(
                "INSERT INTO vouchers (voucher_no, voucher_date, description, counterparty, amount_cents, created_at, updated_at)
                 VALUES (?1, ?2, '月册取证', ?3, ?4, '2026-11-01T00:00:00Z', '2026-11-01T00:00:00Z')",
                (no, date, party, cents),
            )?;
            Ok(conn.last_insert_rowid())
        })
        .expect("插凭证")
}

/// 给凭证挂一张图（attachments 对 voucher_id 有 UNIQUE 索引 → 每张凭证最多一张）。
fn add_attachment(ctx: &CoreContext, voucher_id: i64, rel: &str, mime: &str, size: usize) {
    ctx.db
        .with_conn(|conn| {
            conn.execute(
                "INSERT INTO attachments (voucher_id, file_name, file_path, file_hash, file_size, mime_type, created_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, '2026-11-01T00:00:00Z')",
                (
                    voucher_id,
                    rel.rsplit('/').next().unwrap_or(rel),
                    rel,
                    rel,
                    size as i64,
                    mime,
                ),
            )?;
            Ok(())
        })
        .expect("挂附件");
}

/// 手搓一张 8 位 RGB PNG（stored deflate，无需引入 `image` 依赖）。
///
/// 长边 1700 > 1600 很关键：`shrink` 会缩到 1600 再按 JPEG q80 编码，
/// 而 `original` 走 RawImage（Flate 无损）——两者体积才有确定的高下。
fn png_bytes(width: u32, height: u32) -> Vec<u8> {
    let stride = (width * 3) as usize;
    let mut raw = Vec::with_capacity((stride + 1) * height as usize);
    let mut row = vec![0u8; stride + 1]; // 首字节是 PNG 行 filter（0 = none）
    let mut seed: u32 = 0x9e37_79b9;
    for _ in 0..height {
        for px in row[1..].chunks_mut(3) {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            px[0] = (seed >> 16) as u8;
            px[1] = (seed >> 8) as u8;
            px[2] = seed as u8;
        }
        raw.extend_from_slice(&row);
    }
    let mut zlib = vec![0x78, 0x01];
    let mut chunks = raw.chunks(65_535).peekable();
    if chunks.peek().is_none() {
        zlib.extend_from_slice(&[0x01, 0x00, 0x00, 0xff, 0xff]);
    }
    while let Some(block) = chunks.next() {
        let last = chunks.peek().is_none();
        zlib.push(if last { 0x01 } else { 0x00 });
        let len = block.len() as u16;
        zlib.extend_from_slice(&len.to_le_bytes());
        zlib.extend_from_slice(&(!len).to_le_bytes());
        zlib.extend_from_slice(block);
    }
    zlib.extend_from_slice(&adler32(&raw).to_be_bytes());

    let mut png = vec![0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a];
    let mut ihdr = Vec::new();
    ihdr.extend_from_slice(&width.to_be_bytes());
    ihdr.extend_from_slice(&height.to_be_bytes());
    ihdr.extend_from_slice(&[8, 2, 0, 0, 0]); // 8 位、真彩、无隔行
    push_chunk(&mut png, b"IHDR", &ihdr);
    push_chunk(&mut png, b"IDAT", &zlib);
    push_chunk(&mut png, b"IEND", &[]);
    png
}

fn push_chunk(out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
    out.extend_from_slice(&(data.len() as u32).to_be_bytes());
    let mut body = kind.to_vec();
    body.extend_from_slice(data);
    out.extend_from_slice(&body);
    out.extend_from_slice(&crc32(&body).to_be_bytes());
}

fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = 0xffff_ffffu32;
    for &b in bytes {
        crc ^= b as u32;
        for _ in 0..8 {
            let mask = (crc & 1).wrapping_neg();
            crc = (crc >> 1) ^ (0xedb8_8320 & mask);
        }
    }
    !crc
}

fn adler32(bytes: &[u8]) -> u32 {
    let (mut a, mut b) = (1u32, 0u32);
    for &byte in bytes {
        a = (a + byte as u32) % 65_521;
        b = (b + a) % 65_521;
    }
    (b << 16) | a
}

/// 把一张大 PNG 写进附件目录并挂到凭证上，返回相对路径。
fn attach_big_png(ctx: &CoreContext, voucher_id: i64, name: &str) {
    let rel = format!("2026/11/{name}.png");
    let abs = ctx.paths.attachments.join(&rel);
    std::fs::create_dir_all(abs.parent().expect("父目录")).expect("建附件目录");
    let bytes = png_bytes(1700, 40);
    std::fs::write(&abs, &bytes).expect("写 PNG");
    add_attachment(ctx, voucher_id, &rel, "image/png", bytes.len());
}

fn meta(path: &str) -> std::fs::Metadata {
    std::fs::metadata(path).unwrap_or_else(|e| panic!("读文件 {path} 失败：{e}"))
}

#[test]
fn album_plan_matches_service_output_field_by_field() {
    let (_dir, ctx) = ctx();
    create_doc(&ctx, "工商业安装款", "2026-11-03", "01-001", 100_000);
    create_doc(&ctx, "材料", "2026-11-04", "01-001", 60_000);
    add_voucher(
        &ctx,
        "PZ-A-1",
        "2026-11-03",
        "安国市津桓商贸有限公司",
        100_000,
    );

    let out = call(&ctx, "album_plan", json!({ "month": "2026-11" })).expect("出册计划");

    // 服务层同一入参的同一次计算，逐字段对照——命令层不得有任何增减或重排
    let spec = AlbumSpec {
        month: "2026-11".into(),
        ..Default::default()
    };
    let direct = ctx
        .db
        .with_conn(|conn| voucher_core::services::album::album_plan(conn, &ctx.paths, &spec))
        .expect("服务层直算");
    let expected = serde_json::to_value(&direct).expect("序列化");
    assert_eq!(out, expected, "命令层输出必须与服务层逐字段一致");

    assert!(out["totalPages"].as_u64().expect("页数") >= 1);
    assert_eq!(out["month"], "2026-11");
    assert_eq!(out["voucherCount"], 1);
    let kinds: Vec<String> = out["sections"]
        .as_array()
        .expect("四段")
        .iter()
        .map(|s| s["kind"].as_str().expect("段名").to_string())
        .collect();
    assert!(
        kinds.contains(&"cover".to_string()) && kinds.contains(&"summary".to_string()),
        "默认四段全开，实得 {kinds:?}"
    );
    assert!(
        out["byBizType"]
            .as_array()
            .expect("小计")
            .iter()
            .any(|s| s["label"]
                .as_str()
                .unwrap_or_default()
                .contains("工商业安装款")),
        "小计应由服务层按业务类型给出：{}",
        out["byBizType"]
    );
}

#[test]
fn album_build_writes_one_pdf_into_exports_and_leaves_db_alone() {
    let (_dir, ctx) = ctx();
    create_doc(&ctx, "工商业安装款", "2026-11-05", "01-001", 100_000);
    add_voucher(
        &ctx,
        "PZ-B-1",
        "2026-11-05",
        "安国市津桓商贸有限公司",
        100_000,
    );

    let before = row_counts(&ctx);
    let out = call(&ctx, "album_build", json!({ "month": "2026-11" })).expect("产册");

    let path = out["path"].as_str().expect("路径").to_string();
    assert_eq!(
        Path::new(&path).parent(),
        Some(ctx.paths.exports.as_path()),
        "PDF 必须落在导出目录：{path}"
    );
    assert!(
        path.ends_with("album-2026-11.pdf"),
        "缺省文件名应是 album-<month>.pdf：{path}"
    );
    assert!(Path::new(&path).is_file(), "文件应存在：{path}");
    let bytes = out["bytes"].as_u64().expect("字节");
    assert!(bytes > 0, "字节数应 > 0");
    assert_eq!(bytes, meta(&path).len(), "bytes 必须与磁盘上的文件一致");
    assert!(out["totalPages"].as_u64().expect("页数") >= 1);
    assert!(out.get("elapsedMs").is_some(), "耗时原样透传服务层");

    assert_eq!(
        row_counts(&ctx),
        before,
        "产册不得写库（不记批次、不动单据）"
    );
    let pdfs: Vec<_> = std::fs::read_dir(&ctx.paths.exports)
        .expect("读导出目录")
        .filter_map(|e| e.ok())
        .filter(|e| e.path().extension().map(|x| x == "pdf").unwrap_or(false))
        .collect();
    assert_eq!(pdfs.len(), 1, "只应产出一个 PDF，实得 {}", pdfs.len());
}

#[test]
fn sections_switch_off_attachment_shrinks_total_pages() {
    let (_dir, ctx) = ctx();
    add_voucher(
        &ctx,
        "PZ-C-1",
        "2026-11-06",
        "安国市津桓商贸有限公司",
        100_000,
    );
    add_voucher(
        &ctx,
        "PZ-C-2",
        "2026-11-07",
        "安国市津桓商贸有限公司",
        80_000,
    );
    let full = call(&ctx, "album_plan", json!({ "month": "2026-11" })).expect("全开");
    let no_attachment = call(
        &ctx,
        "album_plan",
        json!({
            "month": "2026-11",
            "sections": { "cover": true, "summary": true, "detail": true, "attachment": false },
        }),
    )
    .expect("关附件");

    // 这一轮还没挂图（附件段本来就 0 页），先证「开关确实传到了服务层」：段表里没有附件段
    assert!(
        full["sections"]
            .as_array()
            .unwrap()
            .iter()
            .any(|s| s["kind"] == "attachment")
            || full["attachmentCount"] == 0
    );
    let kinds: Vec<&str> = no_attachment["sections"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| s["kind"].as_str().unwrap())
        .collect();
    assert!(
        !kinds.contains(&"attachment"),
        "关掉后不该有附件段：{kinds:?}"
    );

    // 挂了图再对照一次：这次页数必须真的减少
    for (i, no) in ["PZ-C-3", "PZ-C-4"].iter().enumerate() {
        let id = add_voucher(&ctx, no, "2026-11-08", "安国市津桓商贸有限公司", 50_000);
        attach_big_png(&ctx, id, &format!("c-{i}"));
    }
    let with_images = call(&ctx, "album_plan", json!({ "month": "2026-11" })).expect("有图全开");
    let without = call(
        &ctx,
        "album_plan",
        json!({
            "month": "2026-11",
            "sections": { "cover": true, "summary": true, "detail": true, "attachment": false },
        }),
    )
    .expect("有图但关附件");
    assert_eq!(with_images["attachmentCount"], 2, "两张附件");
    assert_eq!(without["attachmentCount"], 0);
    assert!(
        without["totalPages"].as_u64().unwrap() < with_images["totalPages"].as_u64().unwrap(),
        "关附件后页数必须变少：with={} without={}",
        with_images["totalPages"],
        without["totalPages"]
    );
}

#[test]
fn bad_month_or_attachment_per_page_reports_invalid_args_in_plain_words() {
    let (_dir, ctx) = ctx();
    for month in ["2026-1", "202611", "26-11", "", "  "] {
        let err = call(&ctx, "album_plan", json!({ "month": month })).expect_err("应拒绝");
        assert_eq!(
            err.code, "invalid_args",
            "{month:?} 应是 invalid_args：{err:?}"
        );
        assert!(
            err.message.contains("YYYY-MM") || err.message.contains("月份"),
            "文案要点明格式：{month:?} → {}",
            err.message
        );
        assert!(
            !err.message.contains("invalid type") && !err.message.contains("expected"),
            "不得把 serde 原文甩给用户：{}",
            err.message
        );
    }

    // 缺少 month 与「月份数字越界」都由本层/服务层给人话
    let err = call(&ctx, "album_plan", json!({})).expect_err("缺 month");
    assert_eq!(err.code, "invalid_args", "{err:?}");
    let err = call(&ctx, "album_plan", json!({ "month": "2026-13" })).expect_err("13 月");
    assert_eq!(err.code, "invalid_args");
    assert!(
        err.message.contains("01") || err.message.contains("月份"),
        "{}",
        err.message
    );

    // 附件每页张数是 4 或 9，其余值服务层给的是人话
    for per_page in [6, 0, 1, 12] {
        for cmd in ["album_plan", "album_build"] {
            let err = call(
                &ctx,
                cmd,
                json!({ "month": "2026-11", "attachmentPerPage": per_page }),
            )
            .expect_err("应拒绝");
            assert_eq!(err.code, "invalid_args", "{cmd}/{per_page}：{err:?}");
            assert!(
                err.message.contains('4') && err.message.contains('9'),
                "文案要点明 4 与 9：{}",
                err.message
            );
        }
    }
}

#[test]
fn original_quality_is_bigger_than_shrink_on_the_same_attachment() {
    let (_dir, ctx) = ctx();
    let id = add_voucher(
        &ctx,
        "PZ-D-1",
        "2026-11-09",
        "安国市津桓商贸有限公司",
        100_000,
    );
    attach_big_png(&ctx, id, "big");

    // 显式给两个文件名：缺省名同为 album-<month>.pdf，后一次会覆盖前一次的产物，
    // 那样就分不清「字节更大」是画质差异还是覆盖（本用例要的正是同批数据的对照）。
    let shrink = call(
        &ctx,
        "album_build",
        json!({ "month": "2026-11", "imageQuality": "shrink", "fileName": "shrink.pdf" }),
    )
    .expect("shrink 产册");
    let original = call(
        &ctx,
        "album_build",
        json!({ "month": "2026-11", "imageQuality": "original", "fileName": "original.pdf" }),
    )
    .expect("original 产册");

    let s = shrink["bytes"].as_u64().expect("shrink 字节");
    let o = original["bytes"].as_u64().expect("original 字节");
    assert_eq!(s, meta(shrink["path"].as_str().unwrap()).len());
    assert_eq!(o, meta(original["path"].as_str().unwrap()).len());
    assert!(
        o > s,
        "original 应比 shrink 大（无损 vs JPEG q80）：shrink={s} original={o}"
    );

    // 文件名可由前端指定，仍然只许落在导出目录
    let named = call(
        &ctx,
        "album_build",
        json!({ "month": "2026-11", "fileName": "2026-11月册.pdf" }),
    )
    .expect("自定义文件名");
    assert!(named["path"].as_str().unwrap().ends_with("2026-11月册.pdf"));
    for bad in ["../逃逸.pdf", "子目录/月册.pdf", ""] {
        let err = call(
            &ctx,
            "album_build",
            json!({ "month": "2026-11", "fileName": bad }),
        )
        .expect_err("应拒绝");
        assert_eq!(err.code, "invalid_args", "{bad:?}：{err:?}");
    }
}

/// 库里的行计数快照：证「产册零写入」。
fn row_counts(ctx: &CoreContext) -> Vec<i64> {
    ctx.db
        .with_conn(|conn| {
            let mut counts = Vec::new();
            let sqls = [
                "SELECT COUNT(*) FROM vouchers",
                "SELECT COUNT(*) FROM documents",
                "SELECT COUNT(*) FROM payments",
                "SELECT COUNT(*) FROM settlements",
                "SELECT COUNT(*) FROM attachments",
            ];
            for sql in sqls {
                counts.push(conn.query_row(sql, [], |r| r.get::<_, i64>(0))?);
            }
            Ok(counts)
        })
        .expect("计数")
}

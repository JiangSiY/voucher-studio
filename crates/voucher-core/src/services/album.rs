//! P7a-①：按月打印册子的骨架（只排版与页码，不做附件压缩编码、不含命令/界面）
//!
//! 一本月册四段：封面 → 月汇总表 → 凭证明细表 → 附件页。两孔装订把左边距从日报的
//! 10mm 提到 [`ALBUM_MARGIN_LEFT`]（18mm），页脚统一 `<月> 第 N / 共 M 页`，
//! M 在开写之前由 [`album_plan`] 算定（先算页数再落页，绝不留空）。
//!
//! **为什么另起一套绘制层**：`services/pdf.rs` 的 `PdfBuild`/`Canvas`/`place_image`
//! 全是模块私有，逐日导出那条链已验收、本单明确不许动它；这里只复制必要的
//! 「文字/线/表格/贴图」四类算子，版式常量按册子口径另立（见下方常量）。
//!
//! 两条硬约束：
//! - **内存**：附件一次只解码一张（`RawImage::decode_from_bytes` → `add_image` → 立即丢弃），
//!   并发张数通过 [`AlbumObserver`] 的 `decode_started/finished` 可测；不把整月附件预解码。
//! - **零写入**：本模块只读库、只写调用方给的 PDF 文件；不记批次、不建表、不改 schema。

use std::path::{Path, PathBuf};
use std::time::Instant;

use printpdf::{
    Color, DictItem, ExternalStream, ExternalXObject, Line, LinePoint, Mm, Op, ParsedFont,
    PdfDocument, PdfFontHandle, PdfPage, PdfSaveOptions, Point, Pt, Px, RawImage, Rgb, TextItem,
    XObjectTransform,
};
use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};

use crate::utils::paths::AppPaths;
use crate::{CoreError, Result};

// ---------- 版式常量（mm / pt）----------

const PAGE_W: f32 = 210.0;
const PAGE_H: f32 = 297.0;
/// 两孔装订边：册子左侧留 18mm（日报是 10mm，那条链不动）
pub const ALBUM_MARGIN_LEFT: f32 = 18.0;
/// 右侧与上下仍按 10mm
const MARGIN_RIGHT: f32 = 10.0;
const MARGIN_TOP: f32 = 10.0;
/// 页脚基线（从页顶往下），与日报一致
const FOOTER_TOP: f32 = PAGE_H - 7.0;
/// 表格/图片内容的最低可达线（页脚之上）
const CONTENT_BOTTOM: f32 = 272.0;
/// 表头行高
const THEAD_H: f32 = 6.0;
/// 标题区高度（标题基线 18mm、表头从 26mm 起）
const HEADER_BLOCK: f32 = 26.0;
/// 每页行数上限：首页 24、后续 28（与 `pdf.rs` 同口径，不许改这两个数）
pub const DETAIL_ROWS_FIRST_PAGE: usize = 24;
pub const DETAIL_ROWS_NEXT_PAGE: usize = 28;
/// 行高：单行 8mm，摘要折两行 12mm
const ROW_H: f32 = 8.0;
const ROW_H_2LINE: f32 = 12.0;
/// 表格每页都预留合计行高度（末页真画）
const TOTAL_LINE_H: f32 = 8.0;

const TITLE_PT: f32 = 16.0;
const HEAD_PT: f32 = 12.0;
const BODY_PT: f32 = 12.0;
const FOOTER_PT: f32 = 9.0;
const CAPTION_PT: f32 = 9.0;
const AMOUNT_PT: f32 = 11.0;

/// 明细表列宽（可用宽 = 210 - 18 - 10 = 182mm）
///
/// 金额列 26mm：`80,000.00元` 在 11pt 下约 21.4mm，右对齐后需要整列装得下才不会向左
/// 溢出压住对方名（t116 真数据实测：18mm 时 2026-10 有 16 张凭证可见叠字）。
/// 这 8mm 从摘要列挪（摘要本来就折两行，最不缺宽度）；对方列同步 28→36mm，
/// 让 8 字中文名（约 33.9mm）不被截断。四列合计仍 182mm。
const DCOL_DATE: f32 = 28.0;
const DCOL_NO: f32 = 34.0;
const DCOL_DESC: f32 = 58.0;
const DCOL_PARTY: f32 = 36.0;
const DCOL_AMOUNT: f32 = 26.0;

/// 明细表列宽合计必须正好填满可用宽 182mm（少了右侧留空、多了溢出到页边）。
#[cfg(test)]
const _: () = assert!(DCOL_DATE + DCOL_NO + DCOL_DESC + DCOL_PARTY + DCOL_AMOUNT == 182.0);

/// 汇总表列宽
const SCOL_NAME: f32 = 106.0;
const SCOL_COUNT: f32 = 20.0;
const SCOL_AMOUNT: f32 = 56.0;

/// ②段才做编码；这里只按「长边 ≤1600、JPEG q80」估体积（单张经验上限 220KB）
pub const ALBUM_JPEG_TARGET_LONG_EDGE: u32 = 1600;
pub const ALBUM_JPEG_QUALITY: u8 = 80;

/// 压缩后 / 源文件 的字节比（只对长边超过 [`ALBUM_JPEG_TARGET_LONG_EDGE`] 的图生效）。
///
/// **标定样本（2026-11-29，真实 2026-10 月）**：129 张图片附件，源文件合计 47,461,775 B，
/// 其中长边 >1600 的 124 张（46,865,270 B）、≤1600 的 5 张（596,505 B，原字节直嵌）。
/// 同月整册实测 14,224,251 B / 39 页（134 张凭证明细 5 页 + 附件 33 页 + 封面）；
/// 扣掉 6 个文本页（`TEXT_PAGE_BYTES`）与 5 张小图原字节，按本函数公式反解得
/// `(14,224,251 − 18,000 − 596,505) / 46,865,270 = 0.2904`，取 **0.29**（略保守）。
/// 整册/源文件毛比是 0.2997；两者差在「小图按原字节嵌入」这一项，不要混用。
///
/// 重标算法：①同一月真数据产一本 shrink 册子，记 `bytes` 与页数；②SQL 取该月
/// `count/sum(file_size)`，按长边 1600 分成大/小两堆；③`ratio = (bytes − 文本页×3000
/// − 小图字节) / 大图字节`。换编码库、改 q80/1600 任一参数、或附件构成明显变化
/// （手机照片 ↔ 扫描件/截图）都要重跑一次。
const IMAGE_SHRINK_RATIO: f64 = 0.29;

/// 文本页（封面/汇总/明细）平均字节。
///
/// 标定样本同上：整册 PDF 字节减去嵌入图字节，再除以非附件页数。
/// 改版式、字号、表格列数或页脚文案都要重标。
const TEXT_PAGE_BYTES: u64 = 3_000;

// ---------- 规格与产物 ----------

/// 四个部分各自要不要（默认全开）
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Sections {
    pub cover: bool,
    pub summary: bool,
    pub detail: bool,
    pub attachment: bool,
}

impl Default for Sections {
    fn default() -> Self {
        Self {
            cover: true,
            summary: true,
            detail: true,
            attachment: true,
        }
    }
}

/// 附件图的处理口径
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ImageQuality {
    /// 长边 >1600 的先缩到 1600 再按 JPEG q80 编码（DCTDecode 原样嵌入）；
    /// 长边 ≤1600 的 JPEG 直接嵌原字节，不重编码、不解码
    #[default]
    Shrink,
    /// 不缩放不重编码：原像素走 Flate（体积大，但一个像素都不丢）
    Original,
}

/// 一本月册的输入
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct AlbumSpec {
    /// `YYYY-MM`
    pub month: String,
    pub sections: Sections,
    /// 附件每页张数：4（2×2）或 9（3×3）
    pub attachment_per_page: usize,
    pub image_quality: ImageQuality,
}

impl Default for AlbumSpec {
    fn default() -> Self {
        Self {
            month: String::new(),
            sections: Sections::default(),
            attachment_per_page: 4,
            image_quality: ImageQuality::Shrink,
        }
    }
}

/// 册子的四段
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SectionKind {
    Cover,
    Summary,
    Detail,
    Attachment,
}

impl SectionKind {
    pub fn label(self) -> &'static str {
        match self {
            SectionKind::Cover => "封面",
            SectionKind::Summary => "月汇总表",
            SectionKind::Detail => "凭证明细表",
            SectionKind::Attachment => "附件",
        }
    }
}

/// 一段在整册里的页区间（1 起、闭区间）
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SectionPlan {
    pub kind: SectionKind,
    pub page_from: u32,
    pub page_to: u32,
}

/// 汇总表的一行
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Subtotal {
    pub label: String,
    pub count: i64,
    pub amount_cents: i64,
}

/// 只算不产 PDF 的排版计划
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AlbumPlan {
    pub month: String,
    pub total_pages: u32,
    pub sections: Vec<SectionPlan>,
    pub by_biz_type: Vec<Subtotal>,
    pub by_party: Vec<Subtotal>,
    pub voucher_count: usize,
    pub attachment_count: usize,
    /// ②段编码后的体积估算：附件源文件字节 × 标定系数 + 文本页常数（纯函数，不看历史册子）
    pub estimated_bytes: u64,
    /// 估算依据：`calibrated` = 按标定系数折算；`source-bytes` = 没有附件或读不出源字节时的兜底
    pub estimate_basis: String,
}

/// 产册结果
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AlbumBuilt {
    pub path: PathBuf,
    pub total_pages: u32,
    pub bytes: u64,
    pub elapsed_ms: u64,
    /// 实际嵌进 PDF 的图片里，长边的最大值（验证 ≤1600 用；无附件为 0）
    pub image_long_edge_max: u32,
    /// 图片字节合计（JPEG 为嵌入的字节数，Raw 为像素字节数）
    pub embedded_image_bytes: u64,
}

/// 观测口：测试用它证明「同时解码张数 ≤ 1」与「每页页脚连续」
pub trait AlbumObserver {
    fn decode_started(&mut self) {}
    fn decode_finished(&mut self) {}
    fn page_finished(&mut self, _page: u32, _total: u32, _footer: &str) {}
}

/// 默认空观测器
pub struct NoopObserver;
impl AlbumObserver for NoopObserver {}

// ---------- 内部数据 ----------

struct AlbumVoucher {
    voucher_no: String,
    voucher_date: String,
    description: String,
    counterparty: String,
    amount_cents: Option<i64>,
}

struct AlbumImage {
    caption: String,
    path: PathBuf,
}

struct AlbumData {
    vouchers: Vec<AlbumVoucher>,
    by_biz_type: Vec<Subtotal>,
    by_party: Vec<Subtotal>,
    images: Vec<AlbumImage>,
}

/// 明细表的一行（已折行、算好高度）
struct DetailRow {
    date: String,
    no: String,
    desc1: String,
    desc2: Option<String>,
    party: String,
    amount: String,
    h: f32,
}

/// 汇总表的行：标题行 / 数据行 / 合计行
enum SummaryRow {
    Section(String),
    Item(Subtotal),
    Total { count: i64, amount_cents: i64 },
}

// ---------- 月份 ----------

/// `YYYY-MM` → `(当月 1 日, 次月 1 日)`（左闭右开）
pub fn month_bounds(month: &str) -> Result<(String, String)> {
    let b = month.as_bytes();
    if b.len() != 7 || b[4] != b'-' {
        return Err(CoreError::Invalid(format!(
            "月份应为 YYYY-MM（如 2026-11），收到 {month:?}"
        )));
    }
    let year: i32 = month[0..4]
        .parse()
        .map_err(|_| CoreError::Invalid(format!("月份里的年份不是数字：{month:?}")))?;
    let mon: u32 = month[5..7]
        .parse()
        .map_err(|_| CoreError::Invalid(format!("月份里的月份不是数字：{month:?}")))?;
    if !(1..=12).contains(&mon) {
        return Err(CoreError::Invalid(format!(
            "月份里的月份应在 01–12，收到 {month:?}"
        )));
    }
    let (ny, nm) = if mon == 12 {
        (year + 1, 1)
    } else {
        (year, mon + 1)
    };
    Ok((format!("{month}-01"), format!("{ny:04}-{nm:02}-01")))
}

/// 页脚文案：`2026-11 第 N / 共 M 页`
pub fn footer_label(month: &str, page: u32, total: u32) -> String {
    format!("{month} 第 {page} / 共 {total} 页")
}

// ---------- 取数（只读） ----------

fn load_data(
    conn: &Connection,
    spec: &AlbumSpec,
    month_from: &str,
    month_to: &str,
) -> Result<AlbumData> {
    let mut vouchers = Vec::new();
    {
        let mut stmt = conn.prepare(
            "SELECT voucher_no, voucher_date, description, counterparty, amount_cents
               FROM vouchers
              WHERE voucher_date >= ?1 AND voucher_date < ?2
              ORDER BY voucher_date ASC, voucher_no ASC",
        )?;
        let rows = stmt.query_map(params![month_from, month_to], |r| {
            Ok(AlbumVoucher {
                voucher_no: r.get(0)?,
                voucher_date: r.get(1)?,
                description: r.get(2)?,
                counterparty: r.get(3)?,
                amount_cents: r.get(4)?,
            })
        })?;
        for row in rows {
            vouchers.push(row?);
        }
    }

    let mut by_biz_type = Vec::new();
    {
        let mut stmt = conn.prepare(
            "SELECT biz_type, COUNT(*), SUM(amount_cents - adj_cents)
               FROM v_document_status
              WHERE doc_date >= ?1 AND doc_date < ?2
              GROUP BY biz_type
              ORDER BY SUM(amount_cents - adj_cents) DESC, biz_type ASC",
        )?;
        let rows = stmt.query_map(params![month_from, month_to], |r| {
            Ok(Subtotal {
                label: r.get::<_, String>(0)?,
                count: r.get(1)?,
                amount_cents: r.get::<_, Option<i64>>(2)?.unwrap_or(0),
            })
        })?;
        for row in rows {
            by_biz_type.push(row?);
        }
    }

    let mut by_party = Vec::new();
    {
        let mut stmt = conn.prepare(
            "SELECT d.party_code, COALESCE(p.name, ''), COUNT(*), SUM(d.amount_cents - d.adj_cents)
               FROM v_document_status d
               LEFT JOIN parties p ON p.code = d.party_code
              WHERE d.doc_date >= ?1 AND d.doc_date < ?2
              GROUP BY d.party_code
              ORDER BY SUM(d.amount_cents - d.adj_cents) DESC, d.party_code ASC",
        )?;
        let rows = stmt.query_map(params![month_from, month_to], |r| {
            let code: String = r.get(0)?;
            let name: String = r.get(1)?;
            let label = if name.trim().is_empty() {
                if code.trim().is_empty() {
                    "（未挂往来）".to_string()
                } else {
                    code
                }
            } else {
                name
            };
            Ok(Subtotal {
                label,
                count: r.get(2)?,
                amount_cents: r.get::<_, Option<i64>>(3)?.unwrap_or(0),
            })
        })?;
        for row in rows {
            by_party.push(row?);
        }
    }

    let images = if spec.sections.attachment {
        load_images(conn, month_from, month_to, spec)?
    } else {
        Vec::new()
    };

    Ok(AlbumData {
        vouchers,
        by_biz_type,
        by_party,
        images,
    })
}

/// 附件图（缺文件的行也保留：图贴不上，但页数与计数按「有图」算，
/// 免得册子页码与界面上预告的页数不一致；缺文件的槽位画一句提示）
fn load_images(
    conn: &Connection,
    month_from: &str,
    month_to: &str,
    spec: &AlbumSpec,
) -> Result<Vec<AlbumImage>> {
    let _ = spec;
    let mut stmt = conn.prepare(
        "SELECT v.voucher_no, a.file_path
           FROM attachments a
           JOIN vouchers v ON v.id = a.voucher_id
          WHERE v.voucher_date >= ?1 AND v.voucher_date < ?2
            AND a.mime_type LIKE 'image/%'
          ORDER BY v.voucher_date ASC, v.voucher_no ASC",
    )?;
    let rows = stmt.query_map(params![month_from, month_to], |r| {
        Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
    })?;
    let mut out = Vec::new();
    for row in rows {
        let (no, rel) = row?;
        // 路径安全校验与日报同口径（拒绝绝对路径/`..`）；非法路径跳到下一张
        match AppPaths::is_safe_rel(&rel) {
            true => out.push(AlbumImage {
                caption: format!("附件：{no}"),
                path: PathBuf::from(rel),
            }),
            false => log::warn!("附件相对路径非法，已跳过：{rel:?}"),
        }
    }
    Ok(out)
}

// ---------- 计划 ----------

/// 只算页数与汇总，不产 PDF；不读附件文件（不碰磁盘图片）。
pub fn album_plan(conn: &Connection, paths: &AppPaths, spec: &AlbumSpec) -> Result<AlbumPlan> {
    let (from, to) = month_bounds(&spec.month)?;
    validate_spec(spec)?;

    let data = load_data(conn, spec, &from, &to)?;
    let detail_rows = detail_rows(&data.vouchers);
    let summary_rows = summary_rows(&data.by_biz_type, &data.by_party);

    let detail_pages = if spec.sections.detail {
        paginate(&detail_rows.iter().map(|r| r.h).collect::<Vec<_>>())
    } else {
        0
    };
    // 空月份不出「本月没有单据」的空汇总页：整册只留封面（打印时不浪费纸）
    let summary_pages =
        if spec.sections.summary && !(data.by_biz_type.is_empty() && data.by_party.is_empty()) {
            paginate(&summary_rows.iter().map(row_h).collect::<Vec<_>>())
        } else {
            0
        };
    let attachment_pages = if spec.sections.attachment && !data.images.is_empty() {
        data.images.len().div_ceil(spec.attachment_per_page)
    } else {
        0
    };

    let mut sections = Vec::new();
    let mut next = 1u32;
    let push =
        |kind: SectionKind, pages: usize, sections: &mut Vec<SectionPlan>, next: &mut u32| {
            if pages == 0 {
                return;
            }
            let from_page = *next;
            let to_page = from_page + pages as u32 - 1;
            sections.push(SectionPlan {
                kind,
                page_from: from_page,
                page_to: to_page,
            });
            *next = to_page + 1;
        };
    if spec.sections.cover {
        push(SectionKind::Cover, 1, &mut sections, &mut next);
    }
    if spec.sections.summary {
        push(
            SectionKind::Summary,
            summary_pages,
            &mut sections,
            &mut next,
        );
    }
    if spec.sections.detail {
        push(SectionKind::Detail, detail_pages, &mut sections, &mut next);
    }
    push(
        SectionKind::Attachment,
        attachment_pages,
        &mut sections,
        &mut next,
    );

    let total_pages = next - 1;
    if total_pages == 0 {
        return Err(CoreError::Invalid(
            "册子没有任何页：封面/汇总/明细/附件四段都关掉了，或本月没有凭证与附件".into(),
        ));
    }
    let text_pages = total_pages as usize - attachment_pages;
    let (estimated_bytes, estimate_basis) = estimate_bytes(paths, &data.images, text_pages);
    Ok(AlbumPlan {
        month: spec.month.clone(),
        total_pages,
        sections,
        by_biz_type: data.by_biz_type,
        by_party: data.by_party,
        voucher_count: data.vouchers.len(),
        attachment_count: data.images.len(),
        estimated_bytes,
        estimate_basis: estimate_basis.to_string(),
    })
}

/// 体积估算：源文件字节 × 标定系数（大图）+ 原字节（小图直接嵌入）+ 文本页常数。
///
/// 纯函数：不读任何跨调用状态——同一份数据、同一个库，估出来的数永远一样。
/// 之前用进程级静态缓存记住上一本的实测均值，会把别的月份、别的数据目录
/// 的样本套进来，测试之间也互相污染。
///
/// 返回 `(估算字节, 依据)`；依据只有两种：`calibrated` / `source-bytes`。
fn estimate_bytes(
    paths: &AppPaths,
    images: &[AlbumImage],
    text_pages: usize,
) -> (u64, &'static str) {
    let text_bytes = TEXT_PAGE_BYTES.saturating_mul(text_pages as u64);
    if images.is_empty() {
        return (text_bytes, "source-bytes");
    }
    let mut image_bytes: u64 = 0;
    let mut unreadable = false;
    for img in images {
        match image_estimate(paths, img) {
            Some(bytes) => image_bytes += bytes,
            None => unreadable = true,
        }
    }
    if unreadable {
        // 有图读不出字节：整册退回「源文件字节和 + 文本页」口径，并如实标注依据。
        return (source_bytes(paths, images) + text_bytes, "source-bytes");
    }
    (image_bytes + text_bytes, "calibrated")
}

/// 单张附件的预计嵌入字节：长边超 1600 按标定系数折算，其余按源文件原字节（直接嵌入）。
fn image_estimate(paths: &AppPaths, img: &AlbumImage) -> Option<u64> {
    let abs = abs_of(paths, &img.path);
    let len = std::fs::metadata(&abs).ok()?.len();
    let (w, h) = image::image_dimensions(&abs).ok()?;
    Some(if w.max(h) > ALBUM_JPEG_TARGET_LONG_EDGE {
        (len as f64 * IMAGE_SHRINK_RATIO).round() as u64
    } else {
        len
    })
}

fn source_bytes(paths: &AppPaths, images: &[AlbumImage]) -> u64 {
    images
        .iter()
        .filter_map(|img| std::fs::metadata(abs_of(paths, &img.path)).ok())
        .map(|m| m.len())
        .sum()
}

fn validate_spec(spec: &AlbumSpec) -> Result<()> {
    if !matches!(spec.attachment_per_page, 4 | 9) {
        return Err(CoreError::Invalid(format!(
            "附件每页张数只能是 4（2×2）或 9（3×3），收到 {}",
            spec.attachment_per_page
        )));
    }
    Ok(())
}

fn summary_rows(biz: &[Subtotal], party: &[Subtotal]) -> Vec<SummaryRow> {
    let mut rows = Vec::new();
    rows.push(SummaryRow::Section("按业务类型".to_string()));
    if biz.is_empty() {
        rows.push(SummaryRow::Section("（本月没有单据）".to_string()));
    }
    for s in biz {
        rows.push(SummaryRow::Item(s.clone()));
    }
    rows.push(SummaryRow::Section("按往来对象".to_string()));
    if party.is_empty() {
        rows.push(SummaryRow::Section("（本月没有单据）".to_string()));
    }
    for s in party {
        rows.push(SummaryRow::Item(s.clone()));
    }
    let count: i64 = biz.iter().map(|s| s.count).sum();
    let amount: i64 = biz.iter().map(|s| s.amount_cents).sum();
    rows.push(SummaryRow::Total {
        count,
        amount_cents: amount,
    });
    rows
}

fn row_h(r: &SummaryRow) -> f32 {
    match r {
        SummaryRow::Section(_) => ROW_H,
        SummaryRow::Item(_) => ROW_H,
        SummaryRow::Total { .. } => TOTAL_LINE_H,
    }
}

fn detail_rows(vouchers: &[AlbumVoucher]) -> Vec<DetailRow> {
    vouchers
        .iter()
        .map(|v| {
            let desc = if v.description.trim().is_empty() {
                "—".to_string()
            } else {
                v.description.clone()
            };
            let (desc1, desc2) = wrap_two_lines(&desc, BODY_PT, DCOL_DESC - 2.0);
            let h = if desc2.is_some() { ROW_H_2LINE } else { ROW_H };
            DetailRow {
                date: v.voucher_date.clone(),
                no: v.voucher_no.clone(),
                desc1,
                desc2,
                party: if v.counterparty.trim().is_empty() {
                    "—".to_string()
                } else {
                    v.counterparty.clone()
                },
                amount: match v.amount_cents {
                    Some(c) => format!("{}元", crate::models::voucher::format_money(c)),
                    None => "—".to_string(),
                },
                h,
            }
        })
        .collect()
}

/// 贪心分页：首页 ≤24 行、后续 ≤28 行，且行高之和不得越过合计行预留线。
fn paginate(heights: &[f32]) -> usize {
    if heights.is_empty() {
        return 0;
    }
    let mut pages = 0usize;
    let mut idx = 0usize;
    while idx < heights.len() {
        let cap = if pages == 0 {
            DETAIL_ROWS_FIRST_PAGE
        } else {
            DETAIL_ROWS_NEXT_PAGE
        };
        let mut top = HEADER_BLOCK + THEAD_H;
        let limit = CONTENT_BOTTOM - TOTAL_LINE_H;
        let mut taken = 0usize;
        while idx < heights.len() && taken < cap && top + heights[idx] <= limit {
            top += heights[idx];
            idx += 1;
            taken += 1;
        }
        if taken == 0 {
            // 单行就超过整页可用高度（理论上不会：行高最大 12mm）——强行前进一行，避免死循环
            idx += 1;
        }
        pages += 1;
    }
    pages
}

// ---------- 文字测量 ----------

fn chars_for_width(s: &str, pt: f32, cap_mm: f32) -> usize {
    let char_mm = pt * 0.3528;
    let width_chars = cap_mm / char_mm;
    let mut units = 0.0;
    let mut n = 0usize;
    for c in s.chars() {
        units += if c.is_ascii() { 0.55 } else { 1.0 };
        if units > width_chars {
            break;
        }
        n += 1;
    }
    n
}

fn wrap_two_lines(s: &str, pt: f32, cap_mm: f32) -> (String, Option<String>) {
    let fits = chars_for_width(s, pt, cap_mm);
    if fits >= s.chars().count() {
        return (s.to_string(), None);
    }
    let cut: String = s.chars().take(fits).collect();
    let rest: String = s.chars().skip(fits).collect();
    let rest_fits = chars_for_width(&rest, pt, cap_mm);
    if rest_fits >= rest.chars().count() {
        (cut, Some(rest))
    } else {
        let keep = rest_fits.saturating_sub(1);
        let head: String = rest.chars().take(keep).collect();
        (cut, Some(format!("{head}…")))
    }
}

fn fit_one_line(s: &str, pt: f32, cap_mm: f32) -> String {
    let (first, rest) = wrap_two_lines(s, pt, cap_mm);
    match rest {
        None => first,
        Some(_) => {
            // 截断要连省略号一起算：`wrap_two_lines` 返回的首行已占满列宽，再补「…」
            // 就比列宽多出 1 个字宽，会压进下一列（t116 金额溢出的同类问题）。
            let ellipsis_mm = pt * 0.3528;
            let keep = chars_for_width(s, pt, (cap_mm - ellipsis_mm).max(0.0));
            if keep == 0 {
                "…".to_string()
            } else {
                let head: String = s.chars().take(keep).collect();
                format!("{head}…")
            }
        }
    }
}

// ---------- 绘制层 ----------

struct AlbumDoc {
    doc: PdfDocument,
    pages: Vec<Vec<Op>>,
    font: PdfFontHandle,
}

impl AlbumDoc {
    fn new(title: &str) -> Result<Self> {
        let mut doc = PdfDocument::new(title);
        let font = album_font(&mut doc)?;
        Ok(Self {
            doc,
            pages: Vec::new(),
            font,
        })
    }

    fn add_page(&mut self) -> usize {
        self.pages.push(Vec::new());
        self.pages.len() - 1
    }

    fn canvas(&mut self, page: usize) -> AlbumCanvas<'_> {
        AlbumCanvas {
            doc: &mut self.doc,
            ops: &mut self.pages[page],
            font: self.font.clone(),
        }
    }

    fn save(self, path: &Path) -> Result<()> {
        let pages: Vec<PdfPage> = self
            .pages
            .into_iter()
            .map(|ops| PdfPage::new(Mm(PAGE_W), Mm(PAGE_H), ops))
            .collect();
        let mut doc = self.doc;
        doc.with_pages(pages);
        let mut warnings = Vec::new();
        let bytes = doc.save(
            &PdfSaveOptions {
                // 字体子集化 + 压缩；`image_optimization: None` 很关键——printpdf 的默认值
                // 会用 q0.85 把大图再缩到 ~1024 长边，Shrink 的 1600 会被它二次偷缩。
                // 图片体积由 `prepare_image` 在贴图前就压好（DCTDecode 原样嵌入），
                // 这里的 None 同时保证 `Original` 模式一个像素都不丢（Flate 原像素）。
                subset_fonts: true,
                image_optimization: None,
                optimize: true,
                ..Default::default()
            },
            &mut warnings,
        );
        std::fs::write(path, &bytes)?;
        for w in warnings {
            log::warn!("册子 PDF 生成警告（第 {} 页）: {}", w.page + 1, w.msg);
        }
        Ok(())
    }
}

/// 一张已备好的图：要么是 printpdf 的原始像素（走 Flate），要么是编码好的 JPEG 字节
/// （走 DCTDecode 原样嵌入，不经过解码/重编码）
enum PreparedImage {
    Raw(RawImage),
    Jpeg {
        data: Vec<u8>,
        width: u32,
        height: u32,
    },
}

impl PreparedImage {
    fn dims(&self) -> (u32, u32) {
        match self {
            PreparedImage::Raw(raw) => (raw.width as u32, raw.height as u32),
            PreparedImage::Jpeg { width, height, .. } => (*width, *height),
        }
    }

    /// 计入体积统计的字节数：JPEG 就是嵌入字节，Raw 按 RGB 像素字节算
    fn weight_bytes(&self) -> u64 {
        match self {
            PreparedImage::Jpeg { data, .. } => data.len() as u64,
            PreparedImage::Raw(raw) => (raw.width * raw.height * 3) as u64,
        }
    }
}

/// 按 `quality` 备图。`Shrink` 的三条路：
/// 1. JPEG 且长边 ≤1600 → 原字节直嵌（零解码、零重编码，画质一点不掉）；
/// 2. 其它且长边 ≤1600 → 原样交 `RawImage`（无损 Flate；小 PNG 重编码成 JPEG 只会更糊）；
/// 3. 长边 >1600 → 解码 → CatmullRom 缩到长边 1600 → JPEG q80。
///
/// 滤镜为什么用 CatmullRom：它和 Triangle 同属快档（4K→1600 约 75ms/张、1216×2688 约
/// 50ms/张，Lanczos 要慢一倍多）；票据扫描件上细字边缘比 Triangle 干净，368 张也只多
/// 几秒。真要再快一档把这里换成 Triangle 即可，其它逻辑不用动。
fn prepare_image(
    path: &Path,
    quality: ImageQuality,
    observer: &mut dyn AlbumObserver,
) -> std::result::Result<PreparedImage, String> {
    let bytes = std::fs::read(path).map_err(|e| e.to_string())?;
    match quality {
        ImageQuality::Original => {
            observer.decode_started();
            let raw = RawImage::decode_from_bytes(&bytes, &mut Vec::new());
            observer.decode_finished();
            raw.map(PreparedImage::Raw).map_err(|e| e.to_string())
        }
        ImageQuality::Shrink => {
            let format = image::guess_format(&bytes).ok();
            let dims = image::io::Reader::new(std::io::Cursor::new(&bytes))
                .with_guessed_format()
                .ok()
                .and_then(|r| r.into_dimensions().ok());
            let (w, h) = match dims {
                Some(d) => d,
                None => {
                    // 读不出头信息就退回整图解码，交给下面统一处理
                    observer.decode_started();
                    let decoded = image::load_from_memory(&bytes);
                    observer.decode_finished();
                    return encode_jpeg(decoded.map_err(|e| e.to_string())?);
                }
            };
            let long = w.max(h);
            if format == Some(image::ImageFormat::Jpeg) && long <= ALBUM_JPEG_TARGET_LONG_EDGE {
                return Ok(PreparedImage::Jpeg {
                    data: bytes,
                    width: w,
                    height: h,
                });
            }
            if long <= ALBUM_JPEG_TARGET_LONG_EDGE {
                observer.decode_started();
                let raw = RawImage::decode_from_bytes(&bytes, &mut Vec::new());
                observer.decode_finished();
                return raw.map(PreparedImage::Raw).map_err(|e| e.to_string());
            }
            observer.decode_started();
            let decoded = image::load_from_memory(&bytes);
            observer.decode_finished();
            encode_jpeg(decoded.map_err(|e| e.to_string())?)
        }
    }
}

fn encode_jpeg(img: image::DynamicImage) -> std::result::Result<PreparedImage, String> {
    let (w, h) = (img.width(), img.height());
    let long = w.max(h);
    let fitted = if long > ALBUM_JPEG_TARGET_LONG_EDGE {
        let scale = ALBUM_JPEG_TARGET_LONG_EDGE as f32 / long as f32;
        let nw = ((w as f32 * scale).round() as u32).max(1);
        let nh = ((h as f32 * scale).round() as u32).max(1);
        img.resize_exact(nw, nh, image::imageops::FilterType::CatmullRom)
    } else {
        img
    };
    let (fw, fh) = (fitted.width(), fitted.height());
    let mut data = Vec::new();
    fitted
        .to_rgb8()
        .write_to(
            &mut std::io::Cursor::new(&mut data),
            image::ImageOutputFormat::Jpeg(ALBUM_JPEG_QUALITY),
        )
        .map_err(|e| e.to_string())?;
    Ok(PreparedImage::Jpeg {
        data,
        width: fw,
        height: fh,
    })
}

struct AlbumCanvas<'a> {
    doc: &'a mut PdfDocument,
    ops: &'a mut Vec<Op>,
    font: PdfFontHandle,
}

impl AlbumCanvas<'_> {
    fn text(&mut self, s: &str, pt: f32, x: f32, top: f32, color: (f32, f32, f32)) {
        self.ops.push(Op::SetFillColor {
            col: rgb(color.0, color.1, color.2),
        });
        self.ops.push(Op::StartTextSection);
        self.ops.push(Op::SetFont {
            font: self.font.clone(),
            size: Pt(pt),
        });
        self.ops.push(Op::SetTextCursor {
            pos: Point::new(Mm(x), y(top)),
        });
        self.ops.push(Op::ShowText {
            items: vec![TextItem::Text(s.to_string())],
        });
        self.ops.push(Op::EndTextSection);
    }

    fn text_right(&mut self, s: &str, pt: f32, right: f32, top: f32, color: (f32, f32, f32)) {
        let x = right - text_width_mm(s, pt);
        self.text(s, pt, x, top, color);
    }

    fn hline(&mut self, x1: f32, x2: f32, top: f32, thickness: f32, color: (f32, f32, f32)) {
        self.ops.push(Op::SetOutlineThickness { pt: Pt(thickness) });
        self.ops.push(Op::SetOutlineColor {
            col: rgb(color.0, color.1, color.2),
        });
        self.ops.push(Op::DrawLine {
            line: Line {
                points: vec![
                    LinePoint {
                        p: Point::new(Mm(x1), y(top)),
                        bezier: false,
                    },
                    LinePoint {
                        p: Point::new(Mm(x2), y(top)),
                        bezier: false,
                    },
                ],
                is_closed: false,
            },
        });
    }

    /// 贴一张图：`(x, top)` 槽位左上角，等比 contain 居中。
    /// JPEG 走 `ExternalXObject`（DCTDecode 原样嵌入，不再经 printpdf 重编码）。
    fn image(&mut self, prepared: &PreparedImage, x: f32, top: f32, max_w: f32, max_h: f32) {
        let (w_u32, h_u32) = prepared.dims();
        let w_px = w_u32 as f32;
        let h_px = h_u32 as f32;
        if w_px <= 0.0 || h_px <= 0.0 {
            return;
        }
        let id = match prepared {
            PreparedImage::Raw(raw) => self.doc.add_image(raw),
            PreparedImage::Jpeg { data, .. } => {
                let mut dict = std::collections::BTreeMap::new();
                dict.insert("Type".to_string(), DictItem::Name(b"XObject".to_vec()));
                dict.insert("Subtype".to_string(), DictItem::Name(b"Image".to_vec()));
                dict.insert("Width".to_string(), DictItem::Int(w_u32 as i64));
                dict.insert("Height".to_string(), DictItem::Int(h_u32 as i64));
                dict.insert(
                    "ColorSpace".to_string(),
                    DictItem::Name(b"DeviceRGB".to_vec()),
                );
                dict.insert("BitsPerComponent".to_string(), DictItem::Int(8));
                dict.insert("Filter".to_string(), DictItem::Name(b"DCTDecode".to_vec()));
                let xobj = ExternalXObject {
                    stream: ExternalStream {
                        dict,
                        content: data.clone(),
                        // 已经是压缩过的 JPEG，别再让 lopdf 压一遍
                        compress: false,
                    },
                    width: Some(Px(w_u32 as usize)),
                    height: Some(Px(h_u32 as usize)),
                    dpi: Some(300.0),
                };
                self.doc.add_xobject(&xobj)
            }
        };
        let default_w = w_px * 25.4 / 300.0;
        let default_h = h_px * 25.4 / 300.0;
        let ratio = (max_w / default_w).min(max_h / default_h);
        let w = default_w * ratio;
        let h = default_h * ratio;
        let dx = x + (max_w - w) / 2.0;
        let dy_top = top + (max_h - h) / 2.0;
        self.ops.push(Op::UseXobject {
            id,
            transform: XObjectTransform {
                translate_x: Some(Mm(dx).into()),
                translate_y: Some(Mm(PAGE_H - dy_top - h).into()),
                scale_x: Some(ratio),
                scale_y: Some(ratio),
                dpi: Some(300.0),
                ..Default::default()
            },
        });
    }
}

fn y(top: f32) -> Mm {
    Mm(PAGE_H - top)
}

fn rgb(r: f32, g: f32, b: f32) -> Color {
    Color::Rgb(Rgb {
        r,
        g,
        b,
        icc_profile: None,
    })
}

fn text_width_mm(s: &str, pt: f32) -> f32 {
    let char_mm = pt * 0.3528;
    s.chars()
        .map(|c| {
            if c.is_ascii() {
                char_mm * 0.55
            } else {
                char_mm
            }
        })
        .sum()
}

const DARK: (f32, f32, f32) = (0.12, 0.12, 0.12);
const BODY: (f32, f32, f32) = (0.25, 0.25, 0.25);
const GREY: (f32, f32, f32) = (0.5, 0.5, 0.5);
const ACCENT: (f32, f32, f32) = (0.0, 0.47, 0.83);
const STROKE: (f32, f32, f32) = (0.72, 0.72, 0.72);

fn content_w() -> f32 {
    PAGE_W - ALBUM_MARGIN_LEFT - MARGIN_RIGHT
}

fn draw_page_head(c: &mut AlbumCanvas<'_>, title: &str) {
    c.text(title, TITLE_PT, ALBUM_MARGIN_LEFT, MARGIN_TOP + 8.0, ACCENT);
    c.hline(
        ALBUM_MARGIN_LEFT,
        PAGE_W - MARGIN_RIGHT,
        MARGIN_TOP + 11.0,
        0.8,
        ACCENT,
    );
}

fn draw_table_head(c: &mut AlbumCanvas<'_>, top: f32, cols: &[(&str, f32, bool)]) {
    let mut x = ALBUM_MARGIN_LEFT;
    for (name, w, right) in cols {
        if *right {
            c.text_right(name, HEAD_PT, x + w, top + 4.0, BODY);
        } else {
            c.text(name, HEAD_PT, x + 0.5, top + 4.0, BODY);
        }
        x += w;
    }
    c.hline(
        ALBUM_MARGIN_LEFT,
        PAGE_W - MARGIN_RIGHT,
        top + THEAD_H,
        0.6,
        STROKE,
    );
}

// ---------- 产册 ----------

/// 产 PDF。页码在开写前由同一套排版规则算定，页脚一次写全，绝不留空。
pub fn album_build(
    conn: &Connection,
    paths: &AppPaths,
    spec: &AlbumSpec,
    out_path: &Path,
) -> Result<AlbumBuilt> {
    let mut observer = NoopObserver;
    album_build_observed(conn, paths, spec, out_path, &mut observer)
}

/// 带观测口的产册（`album_build` 的测试/统计版；`paths` 用来把附件相对路径拼成绝对路径）
pub fn album_build_observed(
    conn: &Connection,
    paths: &AppPaths,
    spec: &AlbumSpec,
    out_path: &Path,
    observer: &mut dyn AlbumObserver,
) -> Result<AlbumBuilt> {
    let started = Instant::now();
    let (from, to) = month_bounds(&spec.month)?;
    validate_spec(spec)?;
    let plan = album_plan(conn, paths, spec)?;
    let data = load_data(conn, spec, &from, &to)?;

    // 页数分配（与 album_plan 同一函数，保证 M 与实际页数一致）
    let detail = detail_rows(&data.vouchers);
    let summary = summary_rows(&data.by_biz_type, &data.by_party);
    let detail_pages = if spec.sections.detail {
        split_pages(&detail.iter().map(|r| r.h).collect::<Vec<_>>())
    } else {
        Vec::new()
    };
    let summary_pages =
        if spec.sections.summary && !(data.by_biz_type.is_empty() && data.by_party.is_empty()) {
            split_pages(&summary.iter().map(row_h).collect::<Vec<_>>())
        } else {
            Vec::new()
        };
    let per = spec.attachment_per_page;
    let image_pages = if spec.sections.attachment {
        data.images.len().div_ceil(per)
    } else {
        0
    };

    let total = plan.total_pages;
    debug_assert_eq!(
        total as usize,
        (spec.sections.cover as usize) + summary_pages.len() + detail_pages.len() + image_pages
    );

    let mut doc = AlbumDoc::new(&format!("{} 凭证册", spec.month))?;
    let mut page_no = 0u32;
    let mut stats = ImageStats::default();

    // 1) 封面
    if spec.sections.cover {
        page_no += 1;
        let idx = doc.add_page();
        {
            let mut c = doc.canvas(idx);
            draw_cover(&mut c, spec, &plan);
        }
        finish_page(observer, &mut doc, idx, page_no, total, &spec.month);
    }

    // 2) 月汇总表
    for (pi, range) in summary_pages.iter().enumerate() {
        page_no += 1;
        let idx = doc.add_page();
        {
            let mut c = doc.canvas(idx);
            draw_page_head(&mut c, &format!("{} 月汇总表", spec.month));
            draw_summary_page(
                &mut c,
                &summary,
                range.clone(),
                pi + 1 == summary_pages.len(),
            );
        }
        finish_page(observer, &mut doc, idx, page_no, total, &spec.month);
    }

    // 3) 凭证明细表
    for (pi, range) in detail_pages.iter().enumerate() {
        page_no += 1;
        let idx = doc.add_page();
        {
            let mut c = doc.canvas(idx);
            draw_page_head(&mut c, &format!("{} 凭证明细", spec.month));
            draw_detail_page(
                &mut c,
                &detail,
                range.clone(),
                pi + 1 == detail_pages.len(),
                &spec.month,
            );
        }
        finish_page(observer, &mut doc, idx, page_no, total, &spec.month);
    }

    // 4) 附件页（一次解码一张，写完即释放）
    for pi in 0..image_pages {
        page_no += 1;
        let idx = doc.add_page();
        {
            let mut c = doc.canvas(idx);
            draw_page_head(&mut c, &format!("{} 附件", spec.month));
            let start = pi * per;
            let end = (start + per).min(data.images.len());
            draw_attachment_page(
                &mut c,
                &data.images[start..end],
                paths,
                per,
                spec.image_quality,
                observer,
                &mut stats,
            );
        }
        finish_page(observer, &mut doc, idx, page_no, total, &spec.month);
    }

    if page_no != total {
        return Err(CoreError::Invalid(format!(
            "册子页数不自洽：计划 {total} 页，实际写了 {page_no} 页"
        )));
    }
    doc.save(out_path)?;
    let bytes = std::fs::metadata(out_path)?.len();
    Ok(AlbumBuilt {
        path: out_path.to_path_buf(),
        total_pages: total,
        bytes,
        elapsed_ms: started.elapsed().as_millis() as u64,
        image_long_edge_max: stats.long_edge_max,
        embedded_image_bytes: stats.embedded_bytes,
    })
}

/// 页脚 + 观测回调
fn finish_page(
    observer: &mut dyn AlbumObserver,
    doc: &mut AlbumDoc,
    idx: usize,
    page_no: u32,
    total: u32,
    month: &str,
) {
    let label = footer_label(month, page_no, total);
    {
        let mut c = doc.canvas(idx);
        c.text(&label, FOOTER_PT, ALBUM_MARGIN_LEFT, FOOTER_TOP, GREY);
        c.text(
            "两孔装订",
            FOOTER_PT,
            PAGE_W - MARGIN_RIGHT - text_width_mm("两孔装订", FOOTER_PT),
            FOOTER_TOP,
            GREY,
        );
    }
    observer.page_finished(page_no, total, &label);
}

fn split_pages(heights: &[f32]) -> Vec<std::ops::Range<usize>> {
    if heights.is_empty() {
        return Vec::new();
    }
    let mut out = Vec::new();
    let mut idx = 0usize;
    while idx < heights.len() {
        let cap = if out.is_empty() {
            DETAIL_ROWS_FIRST_PAGE
        } else {
            DETAIL_ROWS_NEXT_PAGE
        };
        let limit = CONTENT_BOTTOM - TOTAL_LINE_H;
        let start = idx;
        let mut top = HEADER_BLOCK + THEAD_H;
        let mut taken = 0usize;
        while idx < heights.len() && taken < cap && top + heights[idx] <= limit {
            top += heights[idx];
            idx += 1;
            taken += 1;
        }
        if taken == 0 {
            idx += 1;
        }
        out.push(start..idx);
    }
    out
}

fn draw_cover(c: &mut AlbumCanvas<'_>, spec: &AlbumSpec, plan: &AlbumPlan) {
    let left = ALBUM_MARGIN_LEFT;
    c.text(&format!("{} 凭证册", spec.month), 26.0, left, 62.0, ACCENT);
    c.hline(left, PAGE_W - MARGIN_RIGHT, 70.0, 1.0, ACCENT);
    c.text(
        &format!(
            "本月凭证 {} 张 · 附件 {} 张 · 共 {} 页",
            plan.voucher_count, plan.attachment_count, plan.total_pages
        ),
        BODY_PT,
        left,
        84.0,
        DARK,
    );
    c.text("A4 单面 · 两孔装订", BODY_PT, left, 94.0, BODY);
    c.text(
        "目录：封面 / 月汇总表 / 凭证明细表 / 附件",
        BODY_PT,
        left,
        104.0,
        BODY,
    );
    let mut top = 120.0;
    for s in &plan.sections {
        c.text(
            &format!(
                "{}  ……  第 {}–{} 页",
                s.kind.label(),
                s.page_from,
                s.page_to
            ),
            BODY_PT,
            left,
            top,
            DARK,
        );
        top += 8.0;
    }
}

fn draw_summary_page(
    c: &mut AlbumCanvas<'_>,
    rows: &[SummaryRow],
    range: std::ops::Range<usize>,
    last: bool,
) {
    let cols = [
        ("名称", SCOL_NAME, false),
        ("张数", SCOL_COUNT, true),
        ("金额", SCOL_AMOUNT, true),
    ];
    draw_table_head(c, HEADER_BLOCK, &cols);
    let mut top = HEADER_BLOCK + THEAD_H;
    let mut last_top = top;
    for r in &rows[range.clone()] {
        match r {
            SummaryRow::Section(text) => {
                c.text(text, HEAD_PT, ALBUM_MARGIN_LEFT + 0.5, top + 5.2, ACCENT);
            }
            SummaryRow::Item(s) => {
                c.text(
                    &fit_one_line(&s.label, BODY_PT, SCOL_NAME - 2.0),
                    BODY_PT,
                    ALBUM_MARGIN_LEFT + 0.5,
                    top + 5.2,
                    BODY,
                );
                c.text_right(
                    &s.count.to_string(),
                    BODY_PT,
                    ALBUM_MARGIN_LEFT + SCOL_NAME + SCOL_COUNT,
                    top + 5.2,
                    BODY,
                );
                c.text_right(
                    &format!("{}元", crate::models::voucher::format_money(s.amount_cents)),
                    AMOUNT_PT,
                    PAGE_W - MARGIN_RIGHT,
                    top + 5.2,
                    DARK,
                );
            }
            SummaryRow::Total {
                count,
                amount_cents,
            } => {
                last_top = top;
                c.text(
                    "本月合计",
                    HEAD_PT,
                    ALBUM_MARGIN_LEFT + 0.5,
                    top + 5.6,
                    DARK,
                );
                c.text_right(
                    &title_case_count(*count),
                    HEAD_PT,
                    ALBUM_MARGIN_LEFT + SCOL_NAME + SCOL_COUNT,
                    top + 5.6,
                    DARK,
                );
                c.text_right(
                    &format!("{}元", crate::models::voucher::format_money(*amount_cents)),
                    HEAD_PT,
                    PAGE_W - MARGIN_RIGHT,
                    top + 5.6,
                    DARK,
                );
            }
        }
        top += row_h(r);
    }
    if last {
        c.hline(
            ALBUM_MARGIN_LEFT,
            PAGE_W - MARGIN_RIGHT,
            last_top,
            0.6,
            STROKE,
        );
    }
}

fn title_case_count(n: i64) -> String {
    format!("{n} 张")
}

fn draw_detail_page(
    c: &mut AlbumCanvas<'_>,
    rows: &[DetailRow],
    range: std::ops::Range<usize>,
    last: bool,
    month: &str,
) {
    let cols = [
        ("日期", DCOL_DATE, false),
        ("编号", DCOL_NO, false),
        ("摘要", DCOL_DESC, false),
        ("对方", DCOL_PARTY, false),
        ("金额", DCOL_AMOUNT, true),
    ];
    draw_table_head(c, HEADER_BLOCK, &cols);
    if last {
        // 末页表头上方说明本月合计张数（汇总在月汇总表，这里只提示）
        let n = rows.len();
        c.text(
            &format!("{month} 共 {n} 张凭证（按日期升序）"),
            CAPTION_PT,
            ALBUM_MARGIN_LEFT,
            HEADER_BLOCK - 3.0,
            GREY,
        );
    }
    let mut top = HEADER_BLOCK + THEAD_H;
    for r in &rows[range] {
        c.text(&r.date, BODY_PT, ALBUM_MARGIN_LEFT + 0.5, top + 5.2, BODY);
        c.text(
            &fit_one_line(&r.no, BODY_PT, DCOL_NO - 2.0),
            BODY_PT,
            ALBUM_MARGIN_LEFT + DCOL_DATE + 0.5,
            top + 5.2,
            BODY,
        );
        let desc_x = ALBUM_MARGIN_LEFT + DCOL_DATE + DCOL_NO;
        c.text(&r.desc1, BODY_PT, desc_x + 0.5, top + 5.2, DARK);
        if let Some(second) = &r.desc2 {
            c.text(second, BODY_PT, desc_x + 0.5, top + 9.6, DARK);
        }
        let party_x = desc_x + DCOL_DESC;
        c.text(
            &fit_one_line(&r.party, BODY_PT, DCOL_PARTY - 2.0),
            BODY_PT,
            party_x + 0.5,
            top + 5.2,
            BODY,
        );
        let amount_x = party_x + DCOL_PARTY;
        c.text_right(
            &r.amount,
            AMOUNT_PT,
            amount_x + DCOL_AMOUNT,
            top + 5.2,
            DARK,
        );
        c.hline(
            ALBUM_MARGIN_LEFT,
            PAGE_W - MARGIN_RIGHT,
            top + r.h,
            0.3,
            STROKE,
        );
        top += r.h;
    }
}

/// 附件处理统计（给 `AlbumBuilt` 与体积实测用）
#[derive(Default)]
struct ImageStats {
    embedded_bytes: u64,
    long_edge_max: u32,
}

fn draw_attachment_page(
    c: &mut AlbumCanvas<'_>,
    images: &[AlbumImage],
    paths: &AppPaths,
    per_page: usize,
    quality: ImageQuality,
    observer: &mut dyn AlbumObserver,
    stats: &mut ImageStats,
) {
    let (cols, rows) = if per_page >= 9 {
        (3usize, 3usize)
    } else {
        (2usize, 2usize)
    };
    let top0 = HEADER_BLOCK;
    let gap = 3.0;
    let caption_h = 7.0;
    let grid_h = CONTENT_BOTTOM - top0;
    let cell_w = (content_w() - gap * (cols as f32 - 1.0)) / cols as f32;
    let cell_h = (grid_h - gap * (rows as f32 - 1.0)) / rows as f32;
    let mut slot = 0usize;
    for r in 0..rows {
        for cidx in 0..cols {
            if slot >= images.len() {
                return;
            }
            let img = &images[slot];
            let x = ALBUM_MARGIN_LEFT + cidx as f32 * (cell_w + gap);
            let top = top0 + r as f32 * (cell_h + gap);
            let box_h = cell_h - caption_h;
            // 一次只处理一张：prepare → 贴图 → 离开作用域即丢弃（解码并发由 observer 计数）
            match prepare_image(&abs_of(paths, &img.path), quality, observer) {
                Ok(prepared) => {
                    let (pw, ph) = prepared.dims();
                    stats.embedded_bytes += prepared.weight_bytes();
                    stats.long_edge_max = stats.long_edge_max.max(pw.max(ph));
                    c.image(&prepared, x, top, cell_w, box_h);
                }
                Err(e) => {
                    log::warn!("册子附件解码失败 {}: {e}", img.path.display());
                    c.text("（附件无法读取）", CAPTION_PT, x + 1.0, top + 10.0, GREY);
                }
            }
            c.text(
                &fit_one_line(&img.caption, CAPTION_PT, cell_w - 2.0),
                CAPTION_PT,
                x + 1.0,
                top + cell_h - 1.5,
                BODY,
            );
            slot += 1;
        }
    }
}

/// 附件相对路径 → 绝对路径（`AppPaths.attachments` 下）
fn abs_of(paths: &AppPaths, rel: &Path) -> PathBuf {
    paths.attachments.join(rel)
}

// ---------- 字体 ----------

fn album_font(doc: &mut PdfDocument) -> Result<PdfFontHandle> {
    let mut candidates: Vec<PathBuf> = std::env::var("VOUCHER_PDF_FONT")
        .ok()
        .map(PathBuf::from)
        .into_iter()
        .collect();
    candidates.extend(
        [
            "/System/Library/Fonts/Hiragino Sans GB.ttc",
            "/System/Library/Fonts/STHeiti Light.ttc",
            "/System/Library/Fonts/Supplemental/Songti.ttc",
            "/System/Library/Fonts/Supplemental/Arial Unicode.ttf",
            "/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc",
            "/usr/share/fonts/truetype/droid/DroidSansFallbackFull.ttf",
        ]
        .iter()
        .map(PathBuf::from),
    );
    let mut last_err = "未找到系统中文字体".to_string();
    for path in candidates {
        if !path.is_file() {
            continue;
        }
        match std::fs::read(&path) {
            Ok(bytes) => {
                if let Some(parsed) = ParsedFont::from_bytes(&bytes, 0, &mut Vec::new()) {
                    let id = doc.add_font(&parsed);
                    return Ok(PdfFontHandle::External(id));
                }
                last_err = format!("{}: 无法解析", path.display());
            }
            Err(e) => last_err = format!("{}: {e}", path.display()),
        }
    }
    Err(CoreError::Invalid(format!(
        "未找到可用的系统中文字体（{last_err}）"
    )))
}

#[cfg(test)]
// 这三条断言故意针对编译期常量：列宽一旦被改窄，测试期就要立刻红（t116 溢出缺陷）。
#[allow(clippy::assertions_on_constants)]
mod column_tests {
    use super::*;

    /// 11pt 下的最坏金额串宽度（实测口径：数字约 0.5em = 1.94mm/位，逗号更窄，
    /// CJK「元」1em = 3.88mm）。`80,000.00元` ≈ 21.4mm；`999,999.99元` ≈ 22.3mm。
    const WORST_AMOUNT_MM: f32 = 22.3;

    #[test]
    fn amount_column_fits_worst_amount_without_overflow() {
        assert!(
            DCOL_AMOUNT >= 24.0,
            "金额列 {DCOL_AMOUNT}mm 小于 24mm，右对齐会让 5–6 位数金额向左溢出压住对方名（t116 缺陷）"
        );
        assert!(
            DCOL_AMOUNT > WORST_AMOUNT_MM,
            "金额列 {DCOL_AMOUNT}mm 装不下最坏金额 {WORST_AMOUNT_MM}mm"
        );
    }

    #[test]
    fn party_column_keeps_eight_chinese_chars_before_truncating() {
        // 8 字中文 = 8em = 8 × 4.233mm ≈ 33.9mm；fit_one_line 用列宽 − 2mm
        assert!(
            DCOL_PARTY - 2.0 >= 33.9,
            "对方列 {}mm 会在 8 字名（33.9mm）处截断",
            DCOL_PARTY
        );
    }

    #[test]
    fn ellipsis_never_exceeds_the_column_cap() {
        let cap = DCOL_PARTY - 2.0;
        let out = fit_one_line("中国人民财产保险股份有限公司河北省", BODY_PT, cap);
        assert!(out.ends_with('…'), "长名应截断并带省略号：{out}");
        assert_eq!(
            chars_for_width(&out, BODY_PT, cap),
            out.chars().count(),
            "截断后（含省略号）仍超出 {cap}mm 列宽：{out}"
        );
    }

    #[test]
    fn detail_columns_fill_the_content_width_exactly() {
        let sum = DCOL_DATE + DCOL_NO + DCOL_DESC + DCOL_PARTY + DCOL_AMOUNT;
        assert!(
            (sum - 182.0).abs() < f32::EPSILON,
            "列宽合计 {sum}mm ≠ 182mm"
        );
    }
}

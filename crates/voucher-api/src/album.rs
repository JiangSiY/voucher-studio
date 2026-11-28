//! P7a 月册命令层：`album_plan` / `album_build`，**零计算**。
//!
//! 本层只做三件事——① 解包参数；② 调服务层
//! （`voucher_core::services::album::album_plan` / `album_build`）；③ 错误码映射。
//!
//! **页数、四段页区间、两档小计、凭证数、附件数、估算体积、耗时全部是服务层原值**：
//! 本层不向上取整、不求和、不按业务类型分支、不重排分段，也不估算体积；
//! `album_build` 只把服务层算好的结果按 `{path, totalPages, bytes, elapsedMs}` 透传。
//!
//! 唯一属于本层的判断是**月份字面形状**与**输出文件名**：月份形状错要在进服务层之前
//! 就报人话（否则用户会看到由空产物推出来的文案）；文件名只许落在导出目录里，
//! 带路径分隔符或上跳一律拒，免得写到别处。
//!
//! 错误码口径：`CoreError::Invalid`（月份数字/范围、`attachmentPerPage` 不是 4 或 9）
//! → `invalid_args`；其余沿用 [`ApiError::from_core`] 的全局映射（如 `pdf` / `io`）。

use std::path::{Path, PathBuf};

use serde::Deserialize;
use serde_json::{json, Value};

use voucher_core::services::album as svc;
use voucher_core::services::album::{AlbumSpec, ImageQuality, Sections};
use voucher_core::CoreError;

use crate::{input, to_value, ApiError, ApiResult, CoreContext};

/// `album_plan` / `album_build` 的入参（`AlbumSpec` 的 `Option` 版：缺省项交给服务层默认）。
#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct AlbumArgs {
    /// `YYYY-MM`，必填。
    pub month: String,
    /// 四段开关（缺省全开，由服务层 `Sections::default()` 决定）。
    pub sections: Option<Sections>,
    /// 附件每页张数：4（2×2）或 9（3×3），缺省由服务层决定（4）。
    pub attachment_per_page: Option<usize>,
    /// `shrink`（默认）或 `original`。
    pub image_quality: Option<ImageQuality>,
    /// 输出文件名（仅 `album_build`）；缺省 `album-<month>.pdf`，必须落在导出目录内。
    pub file_name: Option<String>,
}

/// 月份字面形状校验：只查 `YYYY-MM` 的形状，数字/范围由服务层 `month_bounds` 判。
fn check_month(month: &str) -> ApiResult<()> {
    let bytes = month.as_bytes();
    let shaped = bytes.len() == 7
        && bytes[4] == b'-'
        && bytes[..4].iter().all(u8::is_ascii_digit)
        && bytes[5..].iter().all(u8::is_ascii_digit);
    if !shaped {
        return Err(ApiError::plain(
            "invalid_args",
            format!("月份应为 YYYY-MM（如 2026-11），收到「{month}」"),
        ));
    }
    Ok(())
}

/// 组装服务层 `AlbumSpec`：缺省项用服务层默认值，本层不另定一套默认。
fn spec_of(
    month: &str,
    sections: Option<Sections>,
    attachment_per_page: Option<usize>,
    image_quality: Option<ImageQuality>,
) -> ApiResult<AlbumSpec> {
    let month = month.trim().to_string();
    if month.is_empty() {
        return Err(ApiError::plain(
            "invalid_args",
            "缺少 month：请给账期月份 YYYY-MM（如 2026-11）",
        ));
    }
    check_month(&month)?;
    let mut spec = AlbumSpec {
        month,
        ..Default::default()
    };
    if let Some(sections) = sections {
        spec.sections = sections;
    }
    if let Some(per_page) = attachment_per_page {
        spec.attachment_per_page = per_page;
    }
    if let Some(quality) = image_quality {
        spec.image_quality = quality;
    }
    Ok(spec)
}

/// 输出文件：缺省 `album-<月份>.pdf`，落导出目录；带分隔符或上跳一律拒。
fn out_path_of(exports: &Path, spec: &AlbumSpec, file_name: Option<String>) -> ApiResult<PathBuf> {
    let name = match file_name {
        Some(raw) => raw.trim().to_string(),
        None => format!("album-{}.pdf", spec.month),
    };
    if name.is_empty() {
        return Err(ApiError::plain(
            "invalid_args",
            "file_name 为空：要么不传（用默认文件名），要么给一个文件名",
        ));
    }
    if name.contains('/') || name.contains('\\') || name == "." || name == ".." {
        return Err(ApiError::plain(
            "invalid_args",
            format!("file_name 只能是文件名，不能带目录分隔符或上跳，收到「{name}」"),
        ));
    }
    Ok(exports.join(name))
}

fn map_core(e: CoreError) -> ApiError {
    match &e {
        CoreError::Invalid(_) => {
            let mut err = ApiError::from_core(e);
            err.code = "invalid_args";
            err
        }
        _ => ApiError::from_core(e),
    }
}

/// `album_plan`：只回服务层算好的册子结构（页数、四段、两档小计、凭证/附件数、估算体积）。
pub fn plan(ctx: &CoreContext, args: Value) -> ApiResult<Value> {
    let req = input::<AlbumArgs>(&args)?;
    let spec = spec_of(
        &req.month,
        req.sections,
        req.attachment_per_page,
        req.image_quality,
    )?;
    let plan = ctx
        .db
        .with_conn(|conn| svc::album_plan(conn, &ctx.paths, &spec))
        .map_err(map_core)?;
    to_value(plan)
}

/// `album_build`：产一本 PDF 到导出目录，只回四键结果，其余（长边、嵌入字节数）留在服务层。
pub fn build(ctx: &CoreContext, args: Value) -> ApiResult<Value> {
    let req = input::<AlbumArgs>(&args)?;
    let spec = spec_of(
        &req.month,
        req.sections,
        req.attachment_per_page,
        req.image_quality,
    )?;
    let out_path = out_path_of(&ctx.paths.exports, &spec, req.file_name)?;
    let built = ctx
        .db
        .with_conn(|conn| svc::album_build(conn, &ctx.paths, &spec, &out_path))
        .map_err(map_core)?;
    Ok(json!({
        "path": built.path.to_string_lossy(),
        "totalPages": built.total_pages,
        "bytes": built.bytes,
        "elapsedMs": built.elapsed_ms,
    }))
}

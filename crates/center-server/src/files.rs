//! 静态文件与受保护资源：前端 SPA + 附件/导出/备份的按需读取。
//!
//! 安全边界：`/api/asset` 与 `/api/download` 只允许读取**数据目录内**的文件
//! （附件、导出、备份、临时目录），先 canonicalize 再比对前缀，
//! 因此 `?path=../../etc/passwd` 这类路径穿越会被直接拒绝。

use std::path::{Path, PathBuf};

use crate::state::{ApiErr, AppState};

pub fn mime_of(path: &Path) -> &'static str {
    match path
        .extension()
        .map(|e| e.to_string_lossy().to_ascii_lowercase())
        .as_deref()
    {
        Some("html") | Some("htm") => "text/html; charset=utf-8",
        Some("js") | Some("mjs") => "text/javascript; charset=utf-8",
        Some("css") => "text/css; charset=utf-8",
        Some("json") => "application/json; charset=utf-8",
        Some("webmanifest") => "application/manifest+json; charset=utf-8",
        Some("svg") => "image/svg+xml",
        Some("png") => "image/png",
        Some("jpg") | Some("jpeg") => "image/jpeg",
        Some("webp") => "image/webp",
        Some("bmp") => "image/bmp",
        Some("gif") => "image/gif",
        Some("pdf") => "application/pdf",
        Some("woff2") => "font/woff2",
        Some("woff") => "font/woff",
        Some("ttf") => "font/ttf",
        Some("otf") => "font/otf",
        Some("txt") | Some("csv") => "text/plain; charset=utf-8",
        Some("xlsx") => "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
        Some("zip") => "application/zip",
        _ => "application/octet-stream",
    }
}

/// 资源接口的允许根（M5）：数据目录内的 `config/`、`voucher.db*`、`models/` 等
/// 不能被 `/api/asset` 或 `/api/download` 读走。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DataScope {
    /// 图片/PDF 预览：附件 + 导出（导出 PDF 可能被前端预览）
    Asset,
    /// 下载：附件 + 导出 + 备份 + 临时（台账 CSV stage）
    Download,
}

/// 校验并解析数据目录内的绝对路径
pub fn resolve_in_data_dir(st: &AppState, raw: &str, scope: DataScope) -> Result<PathBuf, ApiErr> {
    if raw.is_empty() {
        return Err(ApiErr::bad_request("invalid", "缺少 path 参数"));
    }
    let p = PathBuf::from(raw);
    let canon = p
        .canonicalize()
        .map_err(|_| ApiErr::not_found("文件不存在"))?;
    let base = st
        .ctx
        .paths
        .base
        .canonicalize()
        .map_err(|e| ApiErr::internal(format!("数据目录不可用：{e}")))?;
    if !canon.starts_with(&base) {
        return Err(ApiErr::bad_request("invalid", "只能访问数据目录内的文件"));
    }
    let roots: Vec<PathBuf> = match scope {
        DataScope::Asset => vec![
            st.ctx.paths.attachments.clone(),
            st.ctx.paths.exports.clone(),
        ],
        DataScope::Download => vec![
            st.ctx.paths.attachments.clone(),
            st.ctx.paths.exports.clone(),
            st.ctx.paths.backups.clone(),
            st.ctx.paths.temp.clone(),
        ],
    };
    let allowed = roots.iter().any(|root| {
        root.canonicalize()
            .map(|r| canon.starts_with(r))
            .unwrap_or(false)
    });
    if !allowed {
        return Err(ApiErr::bad_request(
            "invalid",
            "该目录不允许通过资源接口访问",
        ));
    }
    Ok(canon)
}

/// 前端静态文件：`/` 与未知路径回 index.html（SPA 路由）。
///
/// 唯一例外是 `/assets/**`：这些是 Vite 产物的带哈希文件名，**不存在就必须 404**。
/// 早先一律回退 index.html，导致刚 build 完、浏览器还拿着旧 index 时会去取旧哈希的 chunk，
/// 服务端却回一坨 HTML —— 浏览器按 MIME 校验直接报「Failed to fetch dynamically imported module」，
/// 页面白屏且极难看出原因（真实踩坑：2026-11-18 网页版走查）。
///
/// 返回值第三项表示能否长缓存：assets 带内容哈希，可以 immutable；index.html 必须每次回源。
pub async fn read_spa(st: &AppState, path: &str) -> Option<(Vec<u8>, &'static str, bool)> {
    let rel = path.trim_start_matches('/');
    if rel.contains("..") {
        return None;
    }
    let candidate = if rel.is_empty() {
        st.web_dir.join("index.html")
    } else {
        st.web_dir.join(rel)
    };
    let assets = rel.starts_with("assets/");
    let target = if candidate.is_file() {
        candidate
    } else if assets {
        return None;
    } else {
        st.web_dir.join("index.html")
    };
    let bytes = tokio::fs::read(&target).await.ok()?;
    let is_index = target
        .file_name()
        .map(|n| n == "index.html")
        .unwrap_or(false);
    let mime = if is_index {
        "text/html; charset=utf-8"
    } else {
        mime_of(&target)
    };
    Some((bytes, mime, assets && !is_index))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use voucher_core::CoreContext;

    fn state(tag: &str) -> (PathBuf, Arc<AppState>) {
        let dir = std::env::temp_dir().join(format!(
            "center-files-{tag}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        std::fs::create_dir_all(&dir).expect("create temp dir");
        let ctx = CoreContext::init(Some(dir.clone())).expect("init ctx");
        let st = Arc::new(AppState {
            ctx: Arc::new(ctx),
            web_dir: dir.clone(),
            cookie_secure: false,
            events: crate::events::new_channel(),
        });
        (dir, st)
    }

    #[test]
    fn asset_and_download_scopes_exclude_config_and_db() {
        let (dir, st) = state("scope");
        let paths = &st.ctx.paths;
        std::fs::write(paths.config_dir.join("app.json"), b"{}").unwrap();
        std::fs::write(paths.attachments.join("a.png"), b"x").unwrap();
        std::fs::write(paths.exports.join("x.pdf"), b"x").unwrap();
        std::fs::write(paths.backups.join("b.zip"), b"x").unwrap();
        std::fs::write(paths.temp.join("t.csv"), b"x").unwrap();
        let s = |p: &std::path::Path| p.to_string_lossy().to_string();

        for p in [
            paths.config_dir.join("app.json"),
            paths.db_file(),
            paths.logs.join("x.log"),
        ] {
            assert!(
                resolve_in_data_dir(&st, &s(&p), DataScope::Asset).is_err(),
                "Asset 不得读 {}",
                p.display()
            );
            assert!(
                resolve_in_data_dir(&st, &s(&p), DataScope::Download).is_err(),
                "Download 不得读 {}",
                p.display()
            );
        }

        for p in [paths.attachments.join("a.png"), paths.exports.join("x.pdf")] {
            assert!(
                resolve_in_data_dir(&st, &s(&p), DataScope::Asset).is_ok(),
                "Asset 应放行 {}",
                p.display()
            );
        }
        assert!(
            resolve_in_data_dir(&st, &s(&paths.backups.join("b.zip")), DataScope::Asset).is_err(),
            "Asset 不应读备份"
        );
        for p in [
            paths.attachments.join("a.png"),
            paths.exports.join("x.pdf"),
            paths.backups.join("b.zip"),
            paths.temp.join("t.csv"),
        ] {
            assert!(
                resolve_in_data_dir(&st, &s(&p), DataScope::Download).is_ok(),
                "Download 应放行 {}",
                p.display()
            );
        }

        drop(st);
        let _ = std::fs::remove_dir_all(&dir);
    }
}

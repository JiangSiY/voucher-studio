//! 附件存量迁移「干跑」：只算「旧名 → 新名」，不改任何文件（方案 §9 批二 ⑩）。
//!
//! 执行改名必须由用户单独授权；本模块刻意不提供 apply 入口，避免一次误调用
//! 把整库附件改名。输出同时统计冲突（目标文件已存在）与重复（多张附件撞同一新名）。

use std::collections::BTreeMap;
use std::path::Path;

use serde::Serialize;

use crate::CoreContext;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RenamePreviewItem {
    pub attachment_id: i64,
    pub voucher_id: i64,
    pub old_name: String,
    pub new_name: String,
    /// `ready` / `unchanged` / `conflict` / `duplicate` / `no_target`
    pub status: String,
}

#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RenamePreview {
    pub total: usize,
    pub changed: usize,
    pub unchanged: usize,
    pub conflicts: usize,
    pub duplicates: usize,
    pub missing_target: usize,
    pub items: Vec<RenamePreviewItem>,
}

fn with_extension(base: &str, old_name: &str) -> String {
    let ext = Path::new(old_name)
        .extension()
        .map(|e| format!(".{}", e.to_string_lossy().to_lowercase()))
        .unwrap_or_default();
    if base.to_lowercase().ends_with(&ext) {
        base.to_string()
    } else {
        format!("{base}{ext}")
    }
}

/// 干跑：读取附件当前文件名与已算好的 `archive_name`，输出改名清单与统计。
pub fn preview(ctx: &CoreContext) -> crate::Result<RenamePreview> {
    log::info!("附件改名干跑：只输出旧名→新名，不执行任何改名；执行改名需用户单独授权");
    let mut rows: Vec<(i64, i64, String, String, String)> = Vec::new();
    ctx.db.with_conn(|conn| {
        let mut stmt = conn.prepare(
            "SELECT a.id, a.voucher_id, a.file_name, a.file_path,
                    COALESCE(NULLIF(e.archive_name, ''), NULLIF(x.archive_name, ''), '')
               FROM attachments a
               LEFT JOIN attachment_ext e ON e.attachment_id = a.id
               LEFT JOIN voucher_ext x ON x.voucher_id = a.voucher_id
              ORDER BY a.id",
        )?;
        let mapped = stmt.query_map([], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, i64>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
                r.get::<_, String>(4)?,
            ))
        })?;
        for row in mapped {
            rows.push(row?);
        }
        Ok(())
    })?;

    let mut preview = RenamePreview {
        total: rows.len(),
        ..Default::default()
    };
    let mut by_target: BTreeMap<String, Vec<i64>> = BTreeMap::new();
    let mut items = Vec::with_capacity(rows.len());
    for (attachment_id, voucher_id, old_name, file_path, base) in rows {
        if base.trim().is_empty() {
            preview.missing_target += 1;
            items.push(RenamePreviewItem {
                attachment_id,
                voucher_id,
                old_name,
                new_name: String::new(),
                status: "no_target".into(),
            });
            continue;
        }
        let new_name = with_extension(base.trim(), &old_name);
        let src = ctx.paths.attachment_abs(&file_path);
        let dest = src.with_file_name(&new_name);
        if new_name == old_name {
            preview.unchanged += 1;
            items.push(RenamePreviewItem {
                attachment_id,
                voucher_id,
                old_name,
                new_name,
                status: "unchanged".into(),
            });
            continue;
        }
        by_target
            .entry(dest.to_string_lossy().to_string())
            .or_default()
            .push(attachment_id);
        let conflict = dest.exists() && dest != src;
        if conflict {
            preview.conflicts += 1;
        }
        items.push(RenamePreviewItem {
            attachment_id,
            voucher_id,
            old_name,
            new_name,
            status: if conflict {
                "conflict".into()
            } else {
                "ready".into()
            },
        });
    }
    for ids in by_target.values() {
        if ids.len() > 1 {
            preview.duplicates += 1;
            for id in ids {
                if let Some(item) = items.iter_mut().find(|i| i.attachment_id == *id) {
                    if item.status == "ready" {
                        item.status = "duplicate".into();
                    }
                }
            }
        }
    }
    preview.changed = items
        .iter()
        .filter(|i| i.status == "ready" || i.status == "conflict" || i.status == "duplicate")
        .count();
    preview.items = items;
    Ok(preview)
}

/// 给测试/调用方一个不依赖 `CoreContext` 的路径格式化 helper。
pub fn target_name(base: &str, old_name: &str) -> String {
    with_extension(base, old_name)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::NewVoucher;

    #[test]
    fn target_name_keeps_original_extension() {
        assert_eq!(
            target_name("260716-张帅-应付0001", "IMG_01.JPG"),
            "260716-张帅-应付0001.jpg"
        );
        assert_eq!(
            target_name("260716-张帅-应付0001.jpg", "x.jpg"),
            "260716-张帅-应付0001.jpg"
        );
        assert_eq!(target_name("无扩展", "noext"), "无扩展");
    }

    #[test]
    fn preview_lists_old_to_new_and_never_renames() {
        let dir = tempfile::tempdir().unwrap();
        let ctx = crate::CoreContext::init(Some(dir.path().to_path_buf())).unwrap();
        let voucher = ctx
            .db
            .with_conn(|conn| crate::db::repos::voucher_repo::insert(conn, &NewVoucher::default()))
            .unwrap();
        let rel = "2026/07/IMG_01.JPG";
        let abs = ctx.paths.attachments.join(rel);
        std::fs::create_dir_all(abs.parent().unwrap()).unwrap();
        std::fs::write(&abs, b"x").unwrap();
        ctx.db
            .with_conn(|conn| {
                conn.execute(
                    "INSERT INTO attachments (voucher_id, file_name, file_path, file_hash, created_at)
                     VALUES (?1, 'IMG_01.JPG', ?2, 'h1', '2026-07-16T00:00:00Z')",
                    rusqlite::params![voucher.id, rel],
                )?;
                let attachment_id = conn.last_insert_rowid();
                conn.execute(
                    "INSERT INTO attachment_ext (attachment_id, original_file_name, archive_name)
                     VALUES (?1, 'IMG_01.JPG', '260716-张帅-应付0001')",
                    rusqlite::params![attachment_id],
                )?;
                Ok(())
            })
            .unwrap();
        let preview = preview(&ctx).unwrap();
        assert_eq!(preview.total, 1);
        assert_eq!(preview.changed, 1);
        assert_eq!(preview.items[0].old_name, "IMG_01.JPG");
        assert_eq!(preview.items[0].new_name, "260716-张帅-应付0001.jpg");
        assert_eq!(preview.items[0].status, "ready");
        // 干跑：旧文件仍在，新文件不存在
        assert!(abs.exists());
        assert!(!abs.with_file_name("260716-张帅-应付0001.jpg").exists());
    }
}

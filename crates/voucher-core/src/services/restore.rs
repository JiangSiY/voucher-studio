//! 恢复落位（B5）：把 `restore.pending` 指向的备份在**服务开始监听之前**真正落位。
//!
//! 历史桌面壳的落位在 `platform` 模块（已退役）；网页版没有壳，`center-server`
//! 启动时必须自己消费这个标记，否则「点恢复 → 重启」会静默失效（接口 200、数据没变）。
//!
//! 数据安全铁律（沿用 2026-09-23 审计修复）：落位前必须校验，失败必须回滚；
//! 绝不能「先删活库再改名」。失败时保留 `restore.pending` 与全部 `.pending` 文件，
//! 否则用户既没恢复成功、也失去了重试的机会。
//!
//! 顺序（`startup_restore`）：
//! 1. 解析 `AppPaths`，看有没有 `restore.pending`；
//! 2. 临时 `CoreContext::init`（只为拿 temp/backups 做解包）；`stage_pending_restore`
//!    校验 zip → 解到 temp → 复制为 `voucher.db.pending` / `app.json.pending` /
//!    `attachments.pending`；随后 **drop 掉临时 ctx**，关闭活库连接；
//! 3. `apply_pending_files` 在没有任何数据库连接时换入文件；
//! 4. 全部成功才删 `restore.pending` 并写 logbook；失败保留标记。

use std::path::PathBuf;

use serde::Serialize;

use super::backup::{self, RestoreSummary};
use super::logbook;
use crate::utils::paths::AppPaths;
use crate::{CoreContext, CoreError, Result};

/// `restore.pending` 文件名（内容为备份 zip 的绝对路径）
pub const PENDING_MARKER: &str = "restore.pending";

/// 启动恢复结果：失败不返回 `Err`，让服务仍能起来并把原因写进日志。
#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StartupRestore {
    /// 本次启动是否发现并尝试了 `restore.pending`
    pub pending: bool,
    /// 是否真正落位成功（失败时原库未动、标记保留）
    pub applied: bool,
    /// 落位时各文件的处理结果
    pub report: ApplyReport,
    /// 备份清单（成功解包时才有）
    pub summary: Option<RestoreSummary>,
    /// 失败原因（人话；同时写 stderr 与 logbook）
    pub error: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ApplyReport {
    pub db_applied: bool,
    pub config_applied: bool,
    pub attachments_applied: bool,
    pub errors: Vec<String>,
}

impl ApplyReport {
    pub fn ok(&self) -> bool {
        self.errors.is_empty()
    }
}

pub fn pending_marker(paths: &AppPaths) -> PathBuf {
    paths.base.join(PENDING_MARKER)
}

pub fn has_pending(paths: &AppPaths) -> bool {
    pending_marker(paths).is_file()
}

/// 读标记里的 zip 路径；空内容/相对路径按 `base` 解析（CLI 写的是绝对路径，兼容手写）。
fn read_marker(paths: &AppPaths) -> Result<PathBuf> {
    let raw = std::fs::read_to_string(pending_marker(paths))?;
    let raw = raw.trim();
    if raw.is_empty() {
        return Err(CoreError::Invalid("restore.pending 内容为空".into()));
    }
    let path = PathBuf::from(raw);
    let path = if path.is_absolute() {
        path
    } else {
        paths.base.join(path)
    };
    if !path.is_file() {
        return Err(CoreError::Invalid(format!(
            "待恢复备份不存在：{}",
            path.display()
        )));
    }
    Ok(path)
}

fn unique_staging(paths: &AppPaths) -> PathBuf {
    paths.temp.join(format!(
        "restore-stage-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0)
    ))
}

/// 解包 + 校验 + 生成 `.pending` 文件。成功后**不**删除 `restore.pending`。
pub fn stage_pending_restore(ctx: &CoreContext) -> Result<Option<RestoreSummary>> {
    if !has_pending(&ctx.paths) {
        return Ok(None);
    }
    let zip = read_marker(&ctx.paths)?;
    let staging = unique_staging(&ctx.paths);
    let _ = std::fs::remove_dir_all(&staging);

    // 上一次中断留下的 `.pending` 必须先清，否则本次失败时会被下次启动误落位。
    // 只清 pending 文件，不动活库。
    clear_stale_pending(&ctx.paths);

    let summary = match backup::restore_backup(ctx, &zip, &staging) {
        Ok(s) => s,
        Err(e) => {
            let _ = std::fs::remove_dir_all(&staging);
            return Err(e);
        }
    };

    let result = (|| -> Result<()> {
        let staged_db = staging.join("data").join("voucher.db");
        if !staged_db.is_file() {
            return Err(CoreError::Invalid(
                "备份中没有 data/voucher.db，无法恢复".into(),
            ));
        }
        let pending_db = ctx.paths.base.join("voucher.db.pending");
        let tmp = ctx.paths.base.join("voucher.db.pending.tmp");
        std::fs::copy(&staged_db, &tmp)?;
        crate::utils::jsonio::commit_file(&tmp, &pending_db)?;

        let staged_cfg = staging.join("config").join("app.json");
        if staged_cfg.is_file() {
            let pending_cfg = ctx.paths.config_dir.join("app.json.pending");
            let tmp = ctx.paths.config_dir.join("app.json.pending.tmp");
            std::fs::copy(&staged_cfg, &tmp)?;
            crate::utils::jsonio::commit_file(&tmp, &pending_cfg)?;
        }

        let staged_att = staging.join("attachments");
        if staged_att.is_dir() {
            let pending_att = ctx.paths.attachments.with_extension("pending");
            let _ = std::fs::remove_dir_all(&pending_att);
            std::fs::rename(&staged_att, &pending_att)?;
        }
        Ok(())
    })();

    let _ = std::fs::remove_dir_all(&staging);
    result?;
    Ok(Some(summary))
}

/// 把 `.pending` 文件换入活库/配置/附件。调用方必须保证**没有**数据库连接正打开活库。
///
/// 关键不变量（P1 修复）：三类产物要么全部落位，要么把已落位的部分回滚。
/// 绝不允许出现「数据库已换入、配置/附件失败、marker 仍留着」——那会让下一次启动
/// 重放旧备份，覆盖用户在两次启动之间新录入的数据。
pub fn apply_pending_files(paths: &AppPaths) -> ApplyReport {
    let mut report = ApplyReport::default();
    let db_pending = paths.base.join("voucher.db.pending");
    let mut db_applied = false;
    if db_pending.is_file() {
        if let Err(e) = apply_db(paths) {
            report.errors.push(e);
            // 数据库没落位就不要再换配置/附件，避免出现「库是旧的、配置是新的」
            return report;
        }
        db_applied = true;
    }

    let mut config_applied = false;
    match apply_config(paths) {
        Ok(applied) => config_applied = applied,
        Err(e) => {
            report.errors.push(e);
            rollback_after_failure(paths, db_applied, config_applied, false);
            return report;
        }
    }

    let mut attachments_applied = false;
    match apply_attachments(paths) {
        Ok(applied) => attachments_applied = applied,
        Err(e) => {
            report.errors.push(e);
            rollback_after_failure(paths, db_applied, config_applied, attachments_applied);
            return report;
        }
    }

    // 全部成功才删除覆盖前副本；任何一步失败上面的分支会回滚并保留 marker。
    cleanup_restore_backups(paths);
    report.db_applied = db_applied;
    report.config_applied = config_applied;
    report.attachments_applied = attachments_applied;
    report
}

/// 失败后回滚已落位的部分。回滚本身失败时**隔离 marker**，宁可让本次恢复停在
/// “需要人工确认”的状态，也不让下一次启动无声重放旧备份。
fn rollback_after_failure(
    paths: &AppPaths,
    db_applied: bool,
    config_applied: bool,
    attachments_applied: bool,
) {
    let db_ok = !db_applied || rollback_db(paths);
    let config_ok = !config_applied || rollback_config(paths);
    let attachments_ok = !attachments_applied || rollback_attachments(paths);
    if db_ok && config_ok && attachments_ok {
        log::warn!("恢复落位失败：已回滚本次已落位的部分，保留 restore.pending 供重试");
        return;
    }
    log::error!(
        "恢复落位失败且回滚不完整（db={db_ok} config={config_ok} attachments={attachments_ok}）；\
         已隔离 restore.pending，禁止下次启动自动重放"
    );
    let _ = quarantine_pending_marker(paths);
    clear_stale_pending(paths);
}

fn apply_db(paths: &AppPaths) -> std::result::Result<(), String> {
    let pending = paths.base.join("voucher.db.pending");
    backup::validate_db_file(&pending)
        .map_err(|e| format!("待恢复数据库未通过校验，已放弃落位并保留当前数据：{e}"))?;

    let live = paths.db_file();
    let wal = paths.base.join("voucher.db-wal");
    let shm = paths.base.join("voucher.db-shm");
    let backup = paths.base.join("voucher.db.old-restore");
    let wal_old = paths.base.join("voucher.db-wal.old-restore");
    let shm_old = paths.base.join("voucher.db-shm.old-restore");

    let _ = std::fs::remove_file(&backup);
    if live.exists() && std::fs::rename(&live, &backup).is_err() {
        return Err(format!(
            "待恢复数据库落位失败：无法移开当前数据库 {}，已保持原状",
            live.display()
        ));
    }
    let _ = std::fs::rename(&wal, &wal_old);
    let _ = std::fs::rename(&shm, &shm_old);

    if std::fs::rename(&pending, &live).is_ok() {
        log::info!("已应用待恢复的数据库备份（覆盖前副本保留到本次恢复整体成功）");
        Ok(())
    } else {
        log::error!("待恢复数据库落位失败，正在回滚到原数据库");
        let _ = rollback_db(paths);
        Err(format!(
            "待恢复数据库落位失败（rename 失败），已回滚原库；{} 保留待重试",
            pending.display()
        ))
    }
}

/// 回滚数据库落位：删除新库，恢复 `.old-restore`。返回是否恢复到可用状态。
fn rollback_db(paths: &AppPaths) -> bool {
    let live = paths.db_file();
    let wal = paths.base.join("voucher.db-wal");
    let shm = paths.base.join("voucher.db-shm");
    let backup = paths.base.join("voucher.db.old-restore");
    let wal_old = paths.base.join("voucher.db-wal.old-restore");
    let shm_old = paths.base.join("voucher.db-shm.old-restore");

    let _ = std::fs::remove_file(&live);
    let _ = std::fs::remove_file(&wal);
    let _ = std::fs::remove_file(&shm);
    let mut ok = true;
    if backup.exists() {
        if let Err(e) = std::fs::rename(&backup, &live) {
            log::error!("恢复回滚：无法还原数据库 {}：{e}", backup.display());
            ok = false;
        }
    }
    if wal_old.exists() {
        let _ = std::fs::rename(&wal_old, &wal);
    }
    if shm_old.exists() {
        let _ = std::fs::rename(&shm_old, &shm);
    }
    ok
}

fn apply_config(paths: &AppPaths) -> std::result::Result<bool, String> {
    let pending = paths.config_dir.join("app.json.pending");
    if !pending.is_file() {
        return Ok(false);
    }
    let parsed = std::fs::read_to_string(&pending)
        .map_err(|e| e.to_string())
        .and_then(|s| {
            serde_json::from_str::<serde_json::Value>(&s)
                .map(|_| ())
                .map_err(|e| e.to_string())
        });
    if let Err(e) = parsed {
        return Err(format!(
            "待恢复配置未通过校验，已放弃落位并保留当前配置：{e}（{}）",
            pending.display()
        ));
    }
    let live = paths.config_file();
    let backup = paths.config_dir.join("app.json.old-restore");
    let _ = std::fs::remove_file(&backup);
    if live.exists() && std::fs::rename(&live, &backup).is_err() {
        return Err("待恢复配置落位失败：无法移开当前配置，已保持原状".into());
    }
    if std::fs::rename(&pending, &live).is_ok() {
        log::info!("已应用待恢复的配置（覆盖前副本保留到本次恢复整体成功）");
        Ok(true)
    } else {
        log::error!("待恢复配置落位失败，正在回滚");
        let _ = rollback_config(paths);
        Err("待恢复配置落位失败（rename 失败），已回滚原配置".into())
    }
}

fn rollback_config(paths: &AppPaths) -> bool {
    let live = paths.config_file();
    let backup = paths.config_dir.join("app.json.old-restore");
    let _ = std::fs::remove_file(&live);
    if backup.exists() {
        if let Err(e) = std::fs::rename(&backup, &live) {
            log::error!("恢复回滚：无法还原配置 {}：{e}", backup.display());
            return false;
        }
    }
    true
}

fn apply_attachments(paths: &AppPaths) -> std::result::Result<bool, String> {
    let pending_att = paths.attachments.with_extension("pending");
    if !pending_att.is_dir() {
        return Ok(false);
    }
    let old = paths.attachments.with_extension("old-restore");
    let _ = std::fs::remove_dir_all(&old);
    if paths.attachments.is_dir() {
        let _ = std::fs::rename(&paths.attachments, &old);
    }
    if std::fs::rename(&pending_att, &paths.attachments).is_ok() {
        log::info!("已应用待恢复的附件目录（覆盖前副本保留到本次恢复整体成功）");
        Ok(true)
    } else if old.is_dir() {
        let _ = std::fs::rename(&old, &paths.attachments);
        Err("待恢复附件目录落位失败，已回滚原附件目录".into())
    } else {
        Err("待恢复附件目录落位失败，且没有可回滚的旧目录".into())
    }
}

fn rollback_attachments(paths: &AppPaths) -> bool {
    let old = paths.attachments.with_extension("old-restore");
    let _ = std::fs::remove_dir_all(&paths.attachments);
    if old.is_dir() {
        if let Err(e) = std::fs::rename(&old, &paths.attachments) {
            log::error!("恢复回滚：无法还原附件目录 {}：{e}", old.display());
            return false;
        }
    }
    true
}

fn cleanup_restore_backups(paths: &AppPaths) {
    for p in [
        paths.base.join("voucher.db.old-restore"),
        paths.base.join("voucher.db-wal.old-restore"),
        paths.base.join("voucher.db-shm.old-restore"),
        paths.config_dir.join("app.json.old-restore"),
    ] {
        let _ = std::fs::remove_file(&p);
    }
    let _ = std::fs::remove_dir_all(paths.attachments.with_extension("old-restore"));
}

fn quarantine_pending_marker(paths: &AppPaths) -> std::io::Result<()> {
    let marker = pending_marker(paths);
    if !marker.exists() {
        return Ok(());
    }
    let stamp = chrono::Local::now().format("%Y%m%dT%H%M%S");
    let dest = paths.base.join(format!("{PENDING_MARKER}.failed-{stamp}"));
    std::fs::rename(marker, dest)
}

/// 清掉 `.pending` 残留（只清 pending，不动活库）。staging 前调用。
pub fn clear_stale_pending(paths: &AppPaths) {
    let pending_att = paths.attachments.with_extension("pending");
    let _ = std::fs::remove_dir_all(&pending_att);
    for p in [
        paths.base.join("voucher.db.pending"),
        paths.base.join("voucher.db.pending.tmp"),
        paths.config_dir.join("app.json.pending"),
        paths.config_dir.join("app.json.pending.tmp"),
    ] {
        let _ = std::fs::remove_file(&p);
    }
}

/// 全部落位成功后才删标记；失败必须保留，供下次启动重试。
pub fn finish_pending(paths: &AppPaths) -> Result<()> {
    let marker = pending_marker(paths);
    if marker.exists() {
        std::fs::remove_file(marker)?;
    }
    Ok(())
}

/// 服务启动入口：有标记才动作；任何恢复失败都返回 `Ok(StartupRestore{error:Some})`，
/// 让 `center-server` 记日志后继续起服务（否则一个坏备份就能把服务永久锁死）。
pub fn startup_restore(data_dir: Option<PathBuf>) -> Result<StartupRestore> {
    let paths = AppPaths::resolve(data_dir.clone())?;
    paths.ensure_all()?;
    if !has_pending(&paths) {
        return Ok(StartupRestore::default());
    }

    // 解包需要 CoreContext（只用到 temp/backups）；解完立即 drop，落位时不能有连接指着活库。
    // 若主场库本身已损坏，先把它移到 `voucher.db.broken-*`，用空库完成解包/落位，
    // 否则「数据库坏了 → 想恢复 → 打不开数据库」会永远走不到恢复。
    let (ctx, broken) = init_for_restore(&paths, data_dir)?;
    let staged = stage_pending_restore(&ctx);
    drop(ctx);

    match staged {
        Ok(Some(summary)) => {
            let report = apply_pending_files(&paths);
            if report.ok() {
                if let Some(path) = &broken {
                    log::warn!("恢复成功；原损坏主库保留在 {}", path.display());
                }
                finish_pending(&paths)?;
                let msg = format!("恢复落位成功：{}", summary.batch);
                log::info!("{msg}");
                logbook::record(&paths, "restore", "info", &msg)?;
                Ok(StartupRestore {
                    pending: true,
                    applied: true,
                    report,
                    summary: Some(summary),
                    error: None,
                })
            } else {
                if !report.db_applied {
                    put_back_broken(&paths, &broken);
                }
                let msg = report.errors.join("；");
                log::error!("恢复落位失败（已保留 restore.pending 供重试）：{msg}");
                logbook::record(&paths, "restore", "error", &msg)?;
                Ok(StartupRestore {
                    pending: true,
                    applied: false,
                    report,
                    summary: Some(summary),
                    error: Some(msg),
                })
            }
        }
        Ok(None) => {
            put_back_broken(&paths, &broken);
            Ok(StartupRestore::default())
        }
        Err(e) => {
            put_back_broken(&paths, &broken);
            let msg = format!("恢复解包失败（已保留 restore.pending 供重试）：{e}");
            log::error!("{msg}");
            let _ = logbook::record(&paths, "restore", "error", &msg);
            Ok(StartupRestore {
                pending: true,
                applied: false,
                report: ApplyReport::default(),
                summary: None,
                error: Some(msg),
            })
        }
    }
}

/// 打开用于恢复的上下文。客场库损坏时先隔离再重试；失败则把原库放回。
fn init_for_restore(
    paths: &AppPaths,
    data_dir: Option<PathBuf>,
) -> Result<(CoreContext, Option<PathBuf>)> {
    match CoreContext::init(data_dir.clone()) {
        Ok(ctx) => Ok((ctx, None)),
        Err(first) => {
            // 只有「数据库打不开」才隔离主库；凭据库/IO/配置错误不得动数据。
            if !matches!(first, CoreError::Db(_)) {
                return Err(first);
            }
            let live = paths.db_file();
            if !live.is_file() {
                return Err(first);
            }
            let stamp = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0);
            let aside = paths.base.join(format!("voucher.db.broken-{stamp}"));
            if let Err(e) = std::fs::rename(&live, &aside) {
                log::warn!("主场库打不开，且无法移开（{e}），放弃恢复");
                return Err(first);
            }
            for suffix in ["-wal", "-shm"] {
                let src = paths.base.join(format!("voucher.db{suffix}"));
                if src.exists() {
                    let dst = paths
                        .base
                        .join(format!("voucher.db.broken-{stamp}{suffix}"));
                    let _ = std::fs::rename(src, dst);
                }
            }
            log::warn!(
                "主场库无法打开（{first}），已移到 {}，用空库完成恢复落位",
                aside.display()
            );
            match CoreContext::init(data_dir) {
                Ok(ctx) => Ok((ctx, Some(aside))),
                Err(second) => {
                    let _ = std::fs::rename(&aside, &live);
                    Err(second)
                }
            }
        }
    }
}

/// 恢复失败且没换入新库时，把隔离的原库放回原处，避免服务空库启动。
fn put_back_broken(paths: &AppPaths, broken: &Option<PathBuf>) {
    let Some(aside) = broken else { return };
    let live = paths.db_file();
    let _ = std::fs::remove_file(&live);
    let _ = std::fs::remove_file(paths.base.join("voucher.db-wal"));
    let _ = std::fs::remove_file(paths.base.join("voucher.db-shm"));
    if let Err(e) = std::fs::rename(aside, &live) {
        log::error!("无法把原损坏主库放回 {}：{e}", live.display());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::NewVoucher;
    use std::path::Path;

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "voucher-restore-{tag}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        std::fs::create_dir_all(&dir).expect("create temp dir");
        dir
    }

    fn create_live_db(dir: &Path, description: &str) {
        let ctx = CoreContext::init(Some(dir.to_path_buf())).expect("init ctx");
        crate::services::voucher_mgr::create_voucher(
            &ctx,
            NewVoucher {
                description: description.into(),
                ..Default::default()
            },
        )
        .expect("create voucher");
    }

    fn voucher_count(db: &Path) -> i64 {
        let conn = crate::db::connection::open(db).expect("open db");
        conn.query_row("SELECT COUNT(*) FROM vouchers", [], |r| r.get(0))
            .expect("count")
    }

    #[test]
    fn corrupt_zip_failure_keeps_live_db_and_marker() {
        let dir = temp_dir("corrupt");
        create_live_db(&dir, "恢复前数据");
        let paths = AppPaths::resolve(Some(dir.clone())).expect("paths");
        let live = paths.db_file();
        let before = std::fs::read(&live).expect("read live db");
        let bad_zip = dir.join("bad.zip");
        std::fs::write(&bad_zip, b"not a zip").expect("write bad zip");
        std::fs::write(pending_marker(&paths), bad_zip.to_string_lossy().as_bytes())
            .expect("write marker");

        let outcome = startup_restore(Some(dir.clone())).expect("startup restore");
        assert!(outcome.pending, "应发现 restore.pending");
        assert!(!outcome.applied, "坏 zip 不得落位");
        assert!(outcome.error.is_some(), "必须给出失败原因");
        assert_eq!(
            std::fs::read(&live).expect("read live after"),
            before,
            "失败时活库必须一字节不动"
        );
        assert!(pending_marker(&paths).is_file(), "失败时标记必须保留");
        let logs = logbook::tail(&paths, 10).expect("logbook");
        assert!(
            logs.iter()
                .any(|r| r["kind"] == "restore" && r["level"] == "error"),
            "失败要写 logbook"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn corrupt_pending_db_is_rejected_and_live_db_survives() {
        let dir = temp_dir("corrupt-pending");
        create_live_db(&dir, "落位前数据");
        let paths = AppPaths::resolve(Some(dir.clone())).expect("paths");
        let live = paths.db_file();
        let before = std::fs::read(&live).expect("read live db");
        let pending = paths.base.join("voucher.db.pending");
        std::fs::write(&pending, b"not a sqlite database").expect("write corrupt pending");

        let report = apply_pending_files(&paths);
        assert!(!report.db_applied, "损坏的待恢复库不得落位");
        assert!(!report.ok(), "必须报告失败");
        assert_eq!(
            std::fs::read(&live).expect("read live after"),
            before,
            "落位失败时活库必须一字节不动"
        );
        assert!(pending.is_file(), "失败时 pending 必须保留");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn config_failure_rolls_back_db_so_marker_can_retry_safely() {
        let dir = temp_dir("partial-config");
        create_live_db(&dir, "原库数据");
        let paths = AppPaths::resolve(Some(dir.clone())).expect("paths");
        let live = paths.db_file();
        let before = std::fs::read(&live).expect("read live db");

        // 把同一份库复制成待恢复库；config 故意写坏，让 DB 先落位、config 后失败。
        std::fs::copy(&live, paths.base.join("voucher.db.pending")).expect("copy pending db");
        std::fs::write(paths.config_dir.join("app.json.pending"), b"not-json{{")
            .expect("write bad pending config");

        let report = apply_pending_files(&paths);
        assert!(
            !report.db_applied,
            "配置失败后数据库必须回滚，不能留下半恢复状态"
        );
        assert!(!report.ok(), "必须报告配置错误");
        assert_eq!(
            std::fs::read(&live).expect("read live after"),
            before,
            "回滚后活库必须与恢复前逐字节一致"
        );
        assert!(
            !paths.base.join("voucher.db.old-restore").exists(),
            "回滚后不应残留覆盖前副本"
        );
    }

    #[test]
    fn corrupt_live_db_is_quarantined_and_recovered() {
        let dir = temp_dir("broken-live");
        create_live_db(&dir, "备份内数据");
        let ctx = CoreContext::init(Some(dir.clone())).expect("init ctx");
        let info = backup::run_backup(&ctx).expect("run backup");
        let zip = PathBuf::from(&info.path);
        drop(ctx);

        let paths = AppPaths::resolve(Some(dir.clone())).expect("paths");
        std::fs::write(paths.db_file(), b"this is not a sqlite database").expect("corrupt live db");
        std::fs::write(pending_marker(&paths), zip.to_string_lossy().as_bytes())
            .expect("write marker");

        let outcome = startup_restore(Some(dir.clone())).expect("startup restore");
        assert!(outcome.applied, "损坏主库也必须能恢复：{:?}", outcome.error);
        assert_eq!(
            voucher_count(&paths.db_file()),
            1,
            "恢复后必须能读到备份里的数据"
        );
        assert!(!pending_marker(&paths).exists(), "成功后删除标记");
        let broken = std::fs::read_dir(&paths.base)
            .expect("read base")
            .filter_map(|e| e.ok())
            .filter(|e| {
                e.file_name()
                    .to_string_lossy()
                    .starts_with("voucher.db.broken-")
            })
            .count();
        assert_eq!(broken, 1, "原损坏主库应被隔离保留");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn valid_backup_is_applied_and_marker_removed() {
        let dir = temp_dir("success");
        create_live_db(&dir, "备份内数据");
        let ctx = CoreContext::init(Some(dir.clone())).expect("init ctx");
        let info = backup::run_backup(&ctx).expect("run backup");
        let zip = PathBuf::from(&info.path);
        drop(ctx);
        // 改动活库，证明恢复真的把数据换回来了
        let live_ctx = CoreContext::init(Some(dir.clone())).expect("reinit");
        live_ctx
            .db
            .with_conn(|c| {
                c.execute("DELETE FROM vouchers", [])?;
                Ok(())
            })
            .expect("delete live rows");
        drop(live_ctx);
        let paths = AppPaths::resolve(Some(dir.clone())).expect("paths");
        std::fs::write(pending_marker(&paths), zip.to_string_lossy().as_bytes())
            .expect("write marker");

        let outcome = startup_restore(Some(dir.clone())).expect("startup restore");
        assert!(outcome.applied, "有效备份应落位：{:?}", outcome.error);
        assert_eq!(voucher_count(&paths.db_file()), 1, "恢复后数据真的回来了");
        assert!(!pending_marker(&paths).exists(), "成功后删除标记");
        let _ = std::fs::remove_dir_all(&dir);
    }
}

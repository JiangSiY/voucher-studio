use std::path::{Path, PathBuf};
use std::process::Command;

use rusqlite::{params, Connection};
use serde_json::{json, Value};

use crate::models::{CoreError, Result};
use crate::now;
use crate::services::secrets;

pub fn create_backup(conn: &Connection, data_dir: &Path) -> Result<Value> {
    let stamp = chrono::Local::now().format("%Y%m%d-%H%M%S").to_string();
    let backup_dir = data_dir.join("backups").join(&stamp);
    std::fs::create_dir_all(&backup_dir)?;
    let db_path = backup_dir.join("voucher.db");
    let db_text = db_path.to_string_lossy().to_string();
    conn.execute("VACUUM INTO ?1", params![db_text])?;

    let attachments_from = data_dir.join("attachments");
    let attachments_to = backup_dir.join("attachments");
    let attachment_files = if attachments_from.is_dir() {
        copy_dir(&attachments_from, &attachments_to)?
    } else {
        0
    };
    let db_bytes = std::fs::metadata(&db_path).map(|m| m.len()).unwrap_or(0);
    let manifest = json!({
        "createdAt": now(),
        "dbBytes": db_bytes,
        "attachmentFiles": attachment_files,
        "schemaVersion": crate::SCHEMA_VERSION,
    });
    std::fs::write(
        backup_dir.join("manifest.json"),
        serde_json::to_vec_pretty(&manifest)?,
    )?;
    Ok(json!({
        "backup": stamp,
        "path": backup_dir.to_string_lossy(),
        "dbBytes": db_bytes,
        "attachmentFiles": attachment_files,
    }))
}

pub fn list_backups(data_dir: &Path) -> Result<Vec<Value>> {
    let root = data_dir.join("backups");
    if !root.is_dir() {
        return Ok(vec![]);
    }
    let mut out = Vec::new();
    for entry in std::fs::read_dir(root)? {
        let entry = entry?;
        if !entry.file_type()?.is_dir() {
            continue;
        }
        let name = entry.file_name().to_string_lossy().to_string();
        let db = entry.path().join("voucher.db");
        if !db.is_file() {
            continue;
        }
        let manifest = std::fs::read_to_string(entry.path().join("manifest.json"))
            .ok()
            .and_then(|text| serde_json::from_str::<Value>(&text).ok())
            .unwrap_or_else(|| json!({}));
        out.push(json!({
            "backup": name,
            "path": entry.path().to_string_lossy(),
            "dbBytes": std::fs::metadata(&db).map(|m| m.len()).unwrap_or(0),
            "manifest": manifest,
        }));
    }
    out.sort_by(|a, b| {
        b.get("backup")
            .and_then(Value::as_str)
            .cmp(&a.get("backup").and_then(Value::as_str))
    });
    Ok(out)
}

pub fn stage_restore(data_dir: &Path, backup: &str) -> Result<Value> {
    if backup.contains("..") || backup.contains('/') || backup.contains('\\') {
        return Err(CoreError::Validation("invalid backup name".into()));
    }
    let backup_dir = data_dir.join("backups").join(backup);
    let backup_db = backup_dir.join("voucher.db");
    if !backup_db.is_file() {
        return Err(CoreError::NotFound(format!("backup {backup}")));
    }
    let check = rusqlite::Connection::open(&backup_db)?;
    let integrity: String = check.query_row("PRAGMA integrity_check", [], |row| row.get(0))?;
    if integrity != "ok" {
        return Err(CoreError::Validation(format!(
            "backup integrity_check failed: {integrity}"
        )));
    }
    let version: i64 = check.query_row("PRAGMA user_version", [], |row| row.get(0))?;
    if version != crate::SCHEMA_VERSION {
        return Err(CoreError::Validation(format!(
            "backup schema {version} does not match {}",
            crate::SCHEMA_VERSION
        )));
    }
    drop(check);
    std::fs::write(
        data_dir.join("restore.pending"),
        backup_dir.to_string_lossy().as_bytes(),
    )?;
    Ok(json!({
        "staged": true,
        "backup": backup,
        "restartRequired": true,
    }))
}

/// Called before opening the DB. Copies a staged backup into place.
pub fn apply_pending_restore(data_dir: &Path) -> Result<bool> {
    let marker = data_dir.join("restore.pending");
    if !marker.is_file() {
        return Ok(false);
    }
    let source = std::fs::read_to_string(&marker)?.trim().to_string();
    let source = PathBuf::from(source);
    let backup_db = source.join("voucher.db");
    if !backup_db.is_file() {
        return Err(CoreError::Validation(
            "staged backup has no voucher.db".into(),
        ));
    }
    let target_db = data_dir.join("voucher.db");
    let pre_restore = data_dir.join("backups").join(format!(
        "pre-restore-{}",
        chrono::Local::now().format("%Y%m%d-%H%M%S")
    ));
    std::fs::create_dir_all(&pre_restore)?;
    if target_db.is_file() {
        std::fs::copy(&target_db, pre_restore.join("voucher.db"))?;
    }
    let staging = data_dir.join("voucher.db.restoring");
    std::fs::copy(&backup_db, &staging)?;
    for suffix in ["-wal", "-shm"] {
        let _ = std::fs::remove_file(format!("{}{suffix}", target_db.display()));
    }
    std::fs::rename(&staging, &target_db)?;
    let target_attachments = data_dir.join("attachments");
    if target_attachments.is_dir() {
        std::fs::remove_dir_all(&target_attachments)?;
    }
    if source.join("attachments").is_dir() {
        copy_dir(&source.join("attachments"), &target_attachments)?;
    }
    let _ = std::fs::remove_file(marker);
    log::info!("restored backup from {}", source.display());
    Ok(true)
}

fn copy_dir(from: &Path, to: &Path) -> Result<i64> {
    std::fs::create_dir_all(to)?;
    let mut count = 0i64;
    for entry in std::fs::read_dir(from)? {
        let entry = entry?;
        let source = entry.path();
        let target = to.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            count += copy_dir(&source, &target)?;
        } else {
            std::fs::copy(&source, &target)?;
            count += 1;
        }
    }
    Ok(count)
}

/// Run a complete backup: local snapshot, tar archive, external mirror, WebDAV.
pub fn run_backup(conn: &Connection, data_dir: &Path) -> Result<Value> {
    let base = create_backup(conn, data_dir)?;
    let webdav = webdav_config(conn);
    finalize_backup(data_dir, base, webdav)
}

/// Archive/mirror/upload a snapshot after the DB lock has been released.
pub fn finalize_backup(
    data_dir: &Path,
    base: Value,
    webdav: Option<WebdavConfig>,
) -> Result<Value> {
    let stamp = base["backup"]
        .as_str()
        .ok_or_else(|| CoreError::Validation("backup stamp missing".into()))?
        .to_string();
    let archive = archive_dir(data_dir, &stamp)?;
    let external = sync_external(data_dir, &archive);
    let webdav = sync_webdav(&archive, &stamp, webdav);
    let status = json!({
        "lastRunAt": now(),
        "backup": stamp,
        "stamp": stamp,
        "local": archive.to_string_lossy(),
        "external": external,
        "webdav": webdav,
        "dbBytes": base["dbBytes"],
        "attachmentFiles": base["attachmentFiles"],
    });
    std::fs::write(
        data_dir.join("backup-status.json"),
        serde_json::to_vec_pretty(&status)?,
    )?;
    prune_archives(data_dir);
    Ok(status)
}

pub fn status(data_dir: &Path) -> Value {
    std::fs::read_to_string(data_dir.join("backup-status.json"))
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_else(|| json!({"state": "never"}))
}

fn archive_dir(data_dir: &Path, stamp: &str) -> Result<PathBuf> {
    let source = data_dir.join("backups").join(stamp);
    let target = data_dir.join("backups").join(format!("{stamp}.tar.gz"));
    let status = Command::new("/usr/bin/tar")
        .args([
            "-czf",
            target.to_string_lossy().as_ref(),
            "-C",
            source.to_string_lossy().as_ref(),
            ".",
        ])
        .status()
        .map_err(CoreError::Io)?;
    if !status.success() || !target.is_file() {
        return Err(CoreError::Io(std::io::Error::other(format!(
            "tar failed for {stamp}"
        ))));
    }
    Ok(target)
}

#[derive(Clone, Debug)]
pub struct WebdavConfig {
    pub base: String,
    pub user: String,
    pub password: String,
}

fn config_get(conn: &Connection, key: &str) -> Option<String> {
    conn.query_row(
        "SELECT value FROM config WHERE key = ?1",
        params![key],
        |row| row.get::<_, String>(0),
    )
    .ok()
    .filter(|value| !value.trim().is_empty())
}

fn config_set(conn: &Connection, key: &str, value: &str) -> Result<()> {
    conn.execute(
        "INSERT INTO config(key, value, updated_at) VALUES (?1, ?2, ?3)
         ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at = excluded.updated_at",
        params![key, value, now()],
    )?;
    Ok(())
}

/// WebDAV settings for the settings page. Passwords are never echoed back.
pub fn webdav_settings(conn: &Connection) -> Value {
    let config_url = config_get(conn, "webdav_url");
    let config_user = config_get(conn, "webdav_user");
    let env_url = std::env::var("CENTER_WEBDAV_URL")
        .ok()
        .filter(|value| !value.trim().is_empty());
    let env_user = std::env::var("CENTER_WEBDAV_USER")
        .ok()
        .filter(|value| !value.trim().is_empty());
    let url = config_url.clone().or_else(|| env_url.clone());
    let user = config_user.clone().or_else(|| env_user.clone());
    let password_set = std::env::var("CENTER_WEBDAV_PASSWORD")
        .ok()
        .is_some_and(|value| !value.is_empty())
        || secrets::get("webdav_password").is_some();
    json!({
        "url": url.clone().unwrap_or_default(),
        "user": user.clone().unwrap_or_default(),
        "passwordSet": password_set,
        "urlSource": if config_url.is_some() { "config" } else if env_url.is_some() { "env" } else { "" },
        "userSource": if config_user.is_some() { "config" } else if env_user.is_some() { "env" } else { "" },
        "envPassword": std::env::var("CENTER_WEBDAV_PASSWORD").ok().is_some_and(|value| !value.is_empty()),
        "configured": url.is_some() && user.is_some() && password_set,
    })
}

/// Save WebDAV URL/user in config and password in the secret backend.
pub fn save_webdav_settings(
    conn: &Connection,
    url: Option<&str>,
    user: Option<&str>,
    password: Option<&str>,
) -> Result<Value> {
    if let Some(url) = url {
        let trimmed = url.trim().trim_end_matches('/');
        if trimmed.is_empty() {
            conn.execute("DELETE FROM config WHERE key = 'webdav_url'", [])?;
        } else if !(trimmed.starts_with("http://") || trimmed.starts_with("https://")) {
            return Err(CoreError::Validation(
                "WebDAV URL must start with http:// or https://".into(),
            ));
        } else {
            config_set(conn, "webdav_url", trimmed)?;
        }
    }
    if let Some(user) = user {
        let trimmed = user.trim();
        if trimmed.is_empty() {
            conn.execute("DELETE FROM config WHERE key = 'webdav_user'", [])?;
        } else {
            config_set(conn, "webdav_user", trimmed)?;
        }
    }
    if let Some(password) = password {
        if password.is_empty() {
            secrets::delete("webdav_password")?;
        } else {
            secrets::set("webdav_password", password)?;
        }
    }
    Ok(webdav_settings(conn))
}

pub fn webdav_config(conn: &Connection) -> Option<WebdavConfig> {
    let settings = webdav_settings(conn);
    let base = settings.get("url").and_then(Value::as_str)?.to_string();
    let user = settings.get("user").and_then(Value::as_str)?.to_string();
    let password = std::env::var("CENTER_WEBDAV_PASSWORD")
        .ok()
        .filter(|value| !value.is_empty())
        .or_else(|| secrets::get("webdav_password"))?;
    Some(WebdavConfig {
        base,
        user,
        password,
    })
}

/// Connection probe used by the settings page (PROPFIND on the WebDAV root).
pub fn test_webdav(conn: &Connection) -> Value {
    test_webdav_config(webdav_config(conn))
}

/// Blocking probe; run this off the async runtime (reqwest::blocking).
pub fn test_webdav_config(config: Option<WebdavConfig>) -> Value {
    let Some(config) = config else {
        return json!({"ok": false, "message": "WebDAV URL / 用户 / 密码未配置完整"});
    };
    let client = match reqwest::blocking::Client::builder()
        .timeout(std::time::Duration::from_secs(15))
        .build()
    {
        Ok(client) => client,
        Err(error) => return json!({"ok": false, "message": error.to_string()}),
    };
    let base = config.base.trim_end_matches('/');
    let url = format!("{base}/");
    match client
        .request(reqwest::Method::from_bytes(b"PROPFIND").unwrap(), &url)
        .header("Depth", "0")
        .basic_auth(&config.user, Some(&config.password))
        .send()
    {
        Ok(response) => json!({
            "ok": response.status().is_success() || response.status() == reqwest::StatusCode::MULTI_STATUS,
            "status": response.status().as_u16(),
            "message": response.status().canonical_reason().unwrap_or(""),
        }),
        Err(error) => json!({"ok": false, "message": error.to_string()}),
    }
}

fn sync_external(_data_dir: &Path, archive: &Path) -> Value {
    let Some(root) = std::env::var("CENTER_BACKUP_EXTERNAL_DIR")
        .ok()
        .filter(|value| !value.trim().is_empty())
    else {
        return json!({"state": "not_configured"});
    };
    let root = PathBuf::from(root);
    if !root.is_dir() {
        return json!({"state": "missing", "path": root.to_string_lossy()});
    }
    let target_dir = root.join("V5");
    if let Err(error) = std::fs::create_dir_all(&target_dir) {
        return json!({"state": "error", "message": error.to_string()});
    }
    let target = target_dir.join(archive.file_name().unwrap_or_default());
    match std::fs::copy(archive, &target) {
        Ok(bytes) => json!({
            "state": "ok",
            "path": target.to_string_lossy(),
            "bytes": bytes,
        }),
        Err(error) => json!({"state": "error", "message": error.to_string()}),
    }
}

fn sync_webdav(archive: &Path, stamp: &str, config: Option<WebdavConfig>) -> Value {
    let Some(config) = config else {
        return json!({"state": "not_configured"});
    };
    let year = &stamp[..4];
    let month = &stamp[4..6];
    let remote = format!(
        "V5/{year}/{month}/{}",
        archive
            .file_name()
            .map(|name| name.to_string_lossy())
            .unwrap_or_default()
    );
    let client = match reqwest::blocking::Client::builder()
        .timeout(std::time::Duration::from_secs(120))
        .build()
    {
        Ok(client) => client,
        Err(error) => return json!({"state": "error", "message": error.to_string()}),
    };
    let base = config.base.trim_end_matches('/');
    for path in [
        "V5/".to_string(),
        format!("V5/{year}/"),
        format!("V5/{year}/{month}/"),
    ] {
        let response = client
            .request(
                reqwest::Method::from_bytes(b"MKCOL").unwrap(),
                format!("{base}/{path}"),
            )
            .basic_auth(&config.user, Some(&config.password))
            .send();
        if let Ok(response) = response {
            if !response.status().is_success()
                && response.status() != reqwest::StatusCode::METHOD_NOT_ALLOWED
                && response.status() != reqwest::StatusCode::CONFLICT
            {
                return json!({"state": "error", "message": format!("MKCOL {}: {}", path, response.status())});
            }
        }
    }
    let bytes = match std::fs::read(archive) {
        Ok(bytes) => bytes,
        Err(error) => return json!({"state": "error", "message": error.to_string()}),
    };
    for attempt in 0..3 {
        match client
            .put(format!("{base}/{remote}"))
            .basic_auth(&config.user, Some(&config.password))
            .body(bytes.clone())
            .send()
        {
            Ok(response) if response.status().is_success() => {
                return json!({"state": "ok", "path": remote, "bytes": bytes.len(), "attempt": attempt + 1});
            }
            Ok(response) if attempt == 2 => {
                return json!({"state": "error", "message": format!("PUT: {}", response.status())});
            }
            Err(error) if attempt == 2 => {
                return json!({"state": "error", "message": error.to_string()});
            }
            _ => {}
        }
        std::thread::sleep(std::time::Duration::from_secs(1 << attempt));
    }
    json!({"state": "error", "message": "upload exhausted"})
}

pub fn list_archives(data_dir: &Path) -> Result<Vec<Value>> {
    let root = data_dir.join("backups");
    if !root.is_dir() {
        return Ok(vec![]);
    }
    let mut out = Vec::new();
    for entry in std::fs::read_dir(root)? {
        let entry = entry?;
        let name = entry.file_name().to_string_lossy().to_string();
        if !name.ends_with(".tar.gz") {
            continue;
        }
        let metadata = entry.metadata()?;
        out.push(json!({
            "archive": name.trim_end_matches(".tar.gz"),
            "file": name,
            "bytes": metadata.len(),
            "modifiedAt": metadata.modified().ok().map(|value| {
                let duration = value.duration_since(std::time::UNIX_EPOCH).unwrap_or_default();
                chrono::DateTime::from_timestamp(duration.as_secs() as i64, 0)
                    .map(|time| time.with_timezone(&chrono::Local).format("%Y-%m-%d %H:%M:%S").to_string())
                    .unwrap_or_default()
            }).unwrap_or_default(),
        }));
    }
    out.sort_by(|a, b| {
        b.get("archive")
            .and_then(Value::as_str)
            .cmp(&a.get("archive").and_then(Value::as_str))
    });
    Ok(out)
}

/// Extract a `.tar.gz` archive and stage it for the next restart.
pub fn stage_restore_archive(data_dir: &Path, archive: &str) -> Result<Value> {
    if archive.contains("..") || archive.contains('/') || archive.contains('\\') {
        return Err(CoreError::Validation("invalid archive name".into()));
    }
    let file = data_dir.join("backups").join(format!("{archive}.tar.gz"));
    if !file.is_file() {
        return Err(CoreError::NotFound(format!("archive {archive}")));
    }
    let listing = Command::new("/usr/bin/tar")
        .args(["-tzf", file.to_string_lossy().as_ref()])
        .output()
        .map_err(CoreError::Io)?;
    if !listing.status.success() {
        return Err(CoreError::Validation(
            "archive is not a valid tar.gz".into(),
        ));
    }
    let listing = String::from_utf8_lossy(&listing.stdout);
    for entry in listing.lines() {
        if entry.starts_with('/')
            || entry.split('/').any(|part| part == "..")
            || entry.contains('\\')
        {
            return Err(CoreError::Validation(format!(
                "unsafe archive entry: {entry}"
            )));
        }
    }
    let target = data_dir.join("backups").join(format!("archive-{archive}"));
    if target.exists() {
        std::fs::remove_dir_all(&target)?;
    }
    std::fs::create_dir_all(&target)?;
    let status = Command::new("/usr/bin/tar")
        .args([
            "-xzf",
            file.to_string_lossy().as_ref(),
            "-C",
            target.to_string_lossy().as_ref(),
        ])
        .status()
        .map_err(CoreError::Io)?;
    if !status.success() {
        let _ = std::fs::remove_dir_all(&target);
        return Err(CoreError::Validation("archive extraction failed".into()));
    }
    let staged = stage_restore(data_dir, &format!("archive-{archive}"));
    if staged.is_err() {
        let _ = std::fs::remove_dir_all(&target);
    }
    staged
}

fn prune_archives(data_dir: &Path) {
    let keep_days: u64 = std::env::var("CENTER_BACKUP_KEEP_DAYS")
        .ok()
        .and_then(|value| value.parse().ok())
        .unwrap_or(3650);
    let keep_dirs: u64 = std::env::var("CENTER_BACKUP_DIR_KEEP_DAYS")
        .ok()
        .and_then(|value| value.parse().ok())
        .unwrap_or(7);
    let now = std::time::SystemTime::now();
    let cutoff = now - std::time::Duration::from_secs(keep_days * 24 * 3600);
    let dir_cutoff = now - std::time::Duration::from_secs(keep_dirs * 24 * 3600);
    let Ok(entries) = std::fs::read_dir(data_dir.join("backups")) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(metadata) = entry.metadata() else {
            continue;
        };
        let Ok(modified) = metadata.modified() else {
            continue;
        };
        if path.extension().and_then(|value| value.to_str()) == Some("gz") {
            if keep_days > 0 && modified < cutoff {
                let _ = std::fs::remove_file(path);
            }
            continue;
        }
        if metadata.is_dir() {
            let name = path
                .file_name()
                .and_then(|value| value.to_str())
                .unwrap_or("");
            if name.starts_with("pre-restore-") {
                continue;
            }
            if keep_dirs > 0 && modified < dir_cutoff {
                let _ = std::fs::remove_dir_all(path);
            }
        }
    }
}

pub fn due(data_dir: &Path, interval_hours: u64) -> bool {
    if interval_hours == 0 {
        return false;
    }
    let status = status(data_dir);
    let Some(last) = status.get("lastRunAt").and_then(Value::as_str) else {
        return true;
    };
    let Ok(last) = chrono::NaiveDateTime::parse_from_str(last, "%Y-%m-%d %H:%M:%S") else {
        return true;
    };
    let elapsed = chrono::Local::now().naive_local() - last;
    elapsed.num_seconds() >= (interval_hours * 3600) as i64
}

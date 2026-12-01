use std::fs;
use std::path::PathBuf;
use std::process::Command;

use crate::models::{CoreError, Result};

const SERVICE: &str = "com.voucherstudio.v5";
const SECURITY: &str = "/usr/bin/security";

fn file_path() -> Option<PathBuf> {
    std::env::var("CENTER_SECRETS_FILE")
        .ok()
        .map(PathBuf::from)
        .filter(|path| !path.as_os_str().is_empty())
}

fn read_file(path: &PathBuf) -> std::collections::BTreeMap<String, String> {
    fs::read_to_string(path)
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default()
}

fn write_file(path: &PathBuf, map: &std::collections::BTreeMap<String, String>) -> Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let text = serde_json::to_vec_pretty(map)
        .map_err(|error| CoreError::Validation(format!("secrets: {error}")))?;
    #[cfg(unix)]
    {
        use std::io::Write;
        use std::os::unix::fs::OpenOptionsExt;
        let mut file = fs::OpenOptions::new()
            .create(true)
            .truncate(true)
            .write(true)
            .mode(0o600)
            .open(path)?;
        file.write_all(&text)?;
        let mut permissions = fs::metadata(path)?.permissions();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            permissions.set_mode(0o600);
        }
        fs::set_permissions(path, permissions)?;
    }
    #[cfg(not(unix))]
    {
        fs::write(path, text)?;
    }
    Ok(())
}

pub fn get(name: &str) -> Option<String> {
    if let Some(path) = file_path() {
        return read_file(&path)
            .remove(name)
            .filter(|value| !value.is_empty());
    }
    if cfg!(target_os = "macos") {
        let output = Command::new(SECURITY)
            .args(["find-generic-password", "-s", SERVICE, "-a", name, "-w"])
            .output()
            .ok()?;
        if output.status.success() {
            let value = String::from_utf8_lossy(&output.stdout).trim().to_string();
            return (!value.is_empty()).then_some(value);
        }
    }
    None
}

pub fn set(name: &str, value: &str) -> Result<()> {
    if value.trim().is_empty() {
        return Err(CoreError::Validation("secret value is empty".into()));
    }
    if let Some(path) = file_path() {
        let mut map = read_file(&path);
        map.insert(name.to_string(), value.to_string());
        return write_file(&path, &map);
    }
    if cfg!(target_os = "macos") {
        let output = Command::new(SECURITY)
            .args([
                "add-generic-password",
                "-U",
                "-s",
                SERVICE,
                "-a",
                name,
                "-w",
                value,
            ])
            .output()
            .map_err(CoreError::Io)?;
        if output.status.success() {
            return Ok(());
        }
        return Err(CoreError::Validation(format!(
            "keychain write failed: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        )));
    }
    Err(CoreError::Validation(
        "no secret backend; set CENTER_SECRETS_FILE".into(),
    ))
}

pub fn delete(name: &str) -> Result<()> {
    if let Some(path) = file_path() {
        let mut map = read_file(&path);
        map.remove(name);
        return write_file(&path, &map);
    }
    if cfg!(target_os = "macos") {
        let _ = Command::new(SECURITY)
            .args(["delete-generic-password", "-s", SERVICE, "-a", name])
            .output();
    }
    Ok(())
}

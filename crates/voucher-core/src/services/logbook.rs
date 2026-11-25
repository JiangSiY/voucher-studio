//! 运行日志簿（logbook）：把定时备份、恢复落位、WPS 扫描等**无人盯着**的后台动作
//! 追加成一行一条的 JSONL，落在 `<data>/logs/logbook.jsonl`。
//!
//! 为什么不用数据库：这些记录要在数据库可能损坏/正在恢复时也能写下去；JSONL 追加
//! 天然是 append-only，恢复失败时不会因为写日志而再动一次业务库。
//! 为什么不直接用 `log`：`log` 输出到 stderr，常驻服务被 launchd 接管后不保证留存；
//! logbook 是给用户/事后排查看的「后台动作流水」，两者职责不同，备份调度会两边都写。

use std::io::Write;

use serde::Serialize;

use crate::utils::paths::AppPaths;
use crate::Result;

/// 日志簿文件名（相对 `paths.logs`）
pub const LOGBOOK_FILE: &str = "logbook.jsonl";

#[derive(Debug, Serialize)]
struct Entry<'a> {
    at: String,
    kind: &'a str,
    level: &'a str,
    message: &'a str,
}

/// 追加一条日志簿记录。任何 IO/序列化错误都返回给调用方（调用方决定只记 stderr 还是上报）。
pub fn record(paths: &AppPaths, kind: &str, level: &str, message: &str) -> Result<()> {
    std::fs::create_dir_all(&paths.logs)?;
    let path = paths.logs.join(LOGBOOK_FILE);
    let entry = Entry {
        at: chrono::Local::now().to_rfc3339(),
        kind,
        level,
        message,
    };
    let mut line = serde_json::to_string(&entry)?;
    line.push('\n');
    let mut file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)?;
    file.write_all(line.as_bytes())?;
    file.flush()?;
    Ok(())
}

/// 读回最近 `limit` 条（给排查/测试用；文件不存在返回空）。
pub fn tail(paths: &AppPaths, limit: usize) -> Result<Vec<serde_json::Value>> {
    let path = paths.logs.join(LOGBOOK_FILE);
    let text = match std::fs::read_to_string(path) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(e.into()),
    };
    let mut out: Vec<serde_json::Value> = text
        .lines()
        .filter(|l| !l.trim().is_empty())
        .filter_map(|l| serde_json::from_str(l).ok())
        .collect();
    if out.len() > limit {
        out = out.split_off(out.len() - limit);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_paths(tag: &str) -> AppPaths {
        let base = std::env::temp_dir().join(format!(
            "voucher-logbook-{tag}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        let paths = AppPaths::resolve(Some(base)).expect("resolve temp paths");
        paths.ensure_all().expect("ensure temp dirs");
        paths
    }

    #[test]
    fn appends_jsonl_and_reads_tail() {
        let paths = temp_paths("append");
        record(&paths, "backup", "info", "第一行").expect("record 1");
        record(&paths, "restore", "error", "第二行\n带换行").expect("record 2");
        let rows = tail(&paths, 10).expect("tail");
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0]["kind"], "backup");
        assert_eq!(rows[1]["level"], "error");
        assert_eq!(rows[1]["message"], "第二行\n带换行");
        assert_eq!(tail(&paths, 1).expect("tail 1").len(), 1);
        let _ = std::fs::remove_dir_all(&paths.base);
    }
}

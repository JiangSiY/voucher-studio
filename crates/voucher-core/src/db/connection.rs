//! 连接管理（对应 v4.3 的 `db/connection.py`）

use std::path::Path;
use std::time::Duration;

use rusqlite::{Connection, OpenFlags};

use crate::Result;

/// 打开数据库并应用推荐 PRAGMA：
/// - WAL：读写并发更好，崩溃恢复能力强
/// - foreign_keys：附件/明细随主表级联删除
/// - busy_timeout：避开偶发锁冲突
pub fn open(path: &Path) -> Result<Connection> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let conn = Connection::open(path)?;
    conn.busy_timeout(Duration::from_secs(5))?;
    conn.execute_batch(
        "PRAGMA journal_mode = WAL;
         PRAGMA foreign_keys = ON;
         PRAGMA synchronous = NORMAL;",
    )?;
    Ok(conn)
}

/// 只读打开 SQLite 主库：`SQLITE_OPEN_READONLY`，不建目录、不切 journal 模式、
/// 不执行任何 PRAGMA，也不写任何文件。
///
/// 这里只负责「把连接打开」这一件事。journal 模式是否可只读、文件头是否是
/// SQLite、边车文件是否干净，都由相邻的业务入口
/// [`crate::services::wps::WpsReadOnlyStore::open`] 在调用前把关——那层才知道
/// 只读预检需要的是「一份静止的副本」。
pub fn open_read_only(path: &Path) -> Result<Connection> {
    let conn = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    Ok(conn)
}

use std::path::Path;

use rusqlite::{Connection, OptionalExtension};

use crate::models::{CoreError, Result};

pub const SCHEMA_VERSION: i64 = 5;
const SCHEMA_SQL: &str = include_str!("../schema.sql");

/// Ordered schema migrations. Each entry is `(target_version, SQL)`.
///
/// Keep this empty until a real schema change is shipped. A v4 database
/// (`user_version < SCHEMA_VERSION`) with no covering migration is rejected
/// rather than wiped.
pub const MIGRATIONS: &[(i64, &str)] = &[];

#[derive(Debug)]
pub struct Db {
    conn: Connection,
}

impl Db {
    pub fn open(path: impl AsRef<Path>) -> Result<Self> {
        let path = path.as_ref();
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let conn = Connection::open(path)?;
        let db = Self { conn };
        db.init()?;
        Ok(db)
    }

    pub fn open_memory() -> Result<Self> {
        let conn = Connection::open_in_memory()?;
        let db = Self { conn };
        db.init()?;
        Ok(db)
    }

    pub fn conn(&self) -> &Connection {
        &self.conn
    }

    pub fn init(&self) -> Result<()> {
        self.conn.pragma_update(None, "foreign_keys", "ON")?;
        self.conn.pragma_update(None, "journal_mode", "WAL")?;
        self.conn.pragma_update(None, "busy_timeout", 5000)?;

        let version: i64 = self
            .conn
            .query_row("PRAGMA user_version", [], |row| row.get(0))?;

        if version > SCHEMA_VERSION {
            return Err(CoreError::FutureSchema(version));
        }
        if version > 0 && version < SCHEMA_VERSION {
            apply_migrations(&self.conn, version, SCHEMA_VERSION, MIGRATIONS)?;
        }

        self.conn.execute_batch(SCHEMA_SQL)?;
        self.ensure_columns()?;
        // Older P1 demos inserted placeholder attachments with no stored file; drop them.
        self.conn
            .execute("DELETE FROM attachments WHERE storage_path = ''", [])?;
        self.conn.execute(
            "UPDATE documents SET page_count =
                (SELECT COUNT(*) FROM attachments a WHERE a.document_no = documents.doc_no)
             WHERE page_count > 0
               AND NOT EXISTS (SELECT 1 FROM attachments a WHERE a.document_no = documents.doc_no)",
            [],
        )?;
        // If a document has real files but no real primary (e.g. placeholder was removed), promote one.
        self.conn.execute(
            "UPDATE attachments SET is_primary = 1
             WHERE attachment_no IN (
                SELECT MIN(a.attachment_no) FROM attachments a
                WHERE a.storage_path != ''
                  AND NOT EXISTS (
                    SELECT 1 FROM attachments b
                    WHERE b.document_no = a.document_no
                      AND b.is_primary = 1 AND b.storage_path != ''
                  )
                GROUP BY a.document_no
             )",
            [],
        )?;
        self.conn
            .pragma_update(None, "user_version", SCHEMA_VERSION)?;
        self.conn.execute(
            "INSERT OR IGNORE INTO schema_migrations(version, name, applied_at, checksum)
             VALUES (?1, ?2, ?3, ?4)",
            rusqlite::params![SCHEMA_VERSION, "v5 baseline", crate::now(), "schema-v5-p1",],
        )?;

        let bad: Option<String> = self
            .conn
            .query_row("PRAGMA foreign_key_check", [], |row| row.get(0))
            .optional()?;
        if bad.is_some() {
            return Err(CoreError::Validation(
                "foreign_key_check failed after schema init".into(),
            ));
        }
        Ok(())
    }

    fn ensure_columns(&self) -> Result<()> {
        let mut stmt = self.conn.prepare("PRAGMA table_info(attachments)")?;
        let mut columns = stmt
            .query_map([], |row| row.get::<_, String>(1))?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        let additions = [
            ("ocr_text", "TEXT NOT NULL DEFAULT ''"),
            ("ocr_fields_json", "TEXT NOT NULL DEFAULT '{}'"),
            ("ocr_started_at", "TEXT"),
            ("ocr_finished_at", "TEXT"),
            ("ocr_duration_ms", "INTEGER"),
            ("ocr_model", "TEXT NOT NULL DEFAULT ''"),
            ("ocr_engine", "TEXT NOT NULL DEFAULT ''"),
            ("ocr_error", "TEXT NOT NULL DEFAULT ''"),
        ];
        for (name, ddl) in additions {
            if !columns.iter().any(|column| column == name) {
                self.conn.execute(
                    &format!("ALTER TABLE attachments ADD COLUMN {name} {ddl}"),
                    [],
                )?;
                columns.push(name.to_string());
            }
        }
        Ok(())
    }

    pub fn table_count(&self) -> Result<i64> {
        Ok(self.conn.query_row(
            "SELECT COUNT(*) FROM sqlite_master WHERE type='table' AND name NOT LIKE 'sqlite_%'",
            [],
            |row| row.get(0),
        )?)
    }

    pub fn view_count(&self) -> Result<i64> {
        Ok(self.conn.query_row(
            "SELECT COUNT(*) FROM sqlite_master WHERE type='view'",
            [],
            |row| row.get(0),
        )?)
    }
}

/// Apply ordered migrations in a single transaction.
///
/// `MIGRATIONS` is the production list; tests pass their own list to prove
/// ordering, rollback, and version bumps without changing `SCHEMA_VERSION`.
pub fn apply_migrations(
    conn: &Connection,
    from: i64,
    to: i64,
    migrations: &[(i64, &str)],
) -> Result<()> {
    if from == to {
        return Ok(());
    }
    if from > to {
        return Err(CoreError::FutureSchema(from));
    }
    let tx = conn.unchecked_transaction()?;
    let mut current = from;
    for (version, sql) in migrations {
        if *version <= from {
            continue;
        }
        if *version > to {
            break;
        }
        if *version != current + 1 {
            return Err(CoreError::Validation(format!(
                "missing migration for version {}",
                current + 1
            )));
        }
        tx.execute_batch(sql)?;
        tx.pragma_update(None, "user_version", *version)?;
        tx.execute(
            "INSERT OR REPLACE INTO schema_migrations(version, name, applied_at, checksum)
             VALUES (?1, ?2, ?3, '')",
            rusqlite::params![*version, format!("migration-{version}"), crate::now()],
        )?;
        current = *version;
    }
    if current != to {
        return Err(CoreError::OldSchema(from));
    }
    tx.commit()?;
    Ok(())
}

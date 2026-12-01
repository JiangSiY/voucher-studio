use rusqlite::{params, Connection};

use crate::models::{
    CoreError, DocumentInput, ImportMasterInput, ImportResult, OpeningBalanceInput, Result,
};
use crate::services::{accounting, documents, master};
use crate::{now, today};

pub fn import_master(conn: &Connection, input: &ImportMasterInput) -> Result<ImportResult> {
    let batch_no = next_batch_no(conn, "IMP", "master")?;
    let stamp = now();
    conn.execute(
        "INSERT INTO import_batches(batch_no, kind, file_name, status, created_at)
         VALUES (?1,'master','', 'running', ?2)",
        params![batch_no, stamp],
    )?;
    let mut result = ImportResult {
        batch_no: batch_no.clone(),
        ..Default::default()
    };
    let mut row_no = 0i64;
    if let Some(parties) = &input.parties {
        for party in parties {
            row_no += 1;
            match master::create_party(conn, party) {
                Ok(_) => {
                    result.parties += 1;
                    record_row(conn, &batch_no, row_no, "ok", "")?;
                }
                Err(error) => {
                    let message =
                        format!("party {}: {error}", party.code.clone().unwrap_or_default());
                    result.errors.push(message.clone());
                    record_row(conn, &batch_no, row_no, "error", &message)?;
                }
            }
        }
    }
    if let Some(projects) = &input.projects {
        for project in projects {
            row_no += 1;
            match master::create_project(conn, project) {
                Ok(_) => {
                    result.projects += 1;
                    record_row(conn, &batch_no, row_no, "ok", "")?;
                }
                Err(error) => {
                    let message = format!(
                        "project {}: {error}",
                        project.code.clone().unwrap_or_default()
                    );
                    result.errors.push(message.clone());
                    record_row(conn, &batch_no, row_no, "error", &message)?;
                }
            }
        }
    }
    if let Some(meters) = &input.meters {
        for meter in meters {
            row_no += 1;
            match master::create_meter(conn, meter) {
                Ok(_) => {
                    result.meters += 1;
                    record_row(conn, &batch_no, row_no, "ok", "")?;
                }
                Err(error) => {
                    let message = format!("meter: {error}");
                    result.errors.push(message.clone());
                    record_row(conn, &batch_no, row_no, "error", &message)?;
                }
            }
        }
    }
    finish_batch(conn, &batch_no, row_no, result.errors.len() as i64)?;
    Ok(result)
}

pub fn import_documents(conn: &Connection, rows: &[DocumentInput]) -> Result<ImportResult> {
    let batch_no = next_batch_no(conn, "IMP", "documents")?;
    conn.execute(
        "INSERT INTO import_batches(batch_no, kind, file_name, status, created_at)
         VALUES (?1,'documents','', 'running', ?2)",
        params![batch_no, now()],
    )?;
    let mut result = ImportResult {
        batch_no: batch_no.clone(),
        ..Default::default()
    };
    for (index, row) in rows.iter().enumerate() {
        match documents::create(conn, row) {
            Ok(_) => record_row(conn, &batch_no, index as i64 + 1, "ok", "")?,
            Err(error) => {
                let message = format!("row {}: {error}", index + 1);
                result.errors.push(message.clone());
                record_row(conn, &batch_no, index as i64 + 1, "error", &message)?;
            }
        }
    }
    finish_batch(
        conn,
        &batch_no,
        rows.len() as i64,
        result.errors.len() as i64,
    )?;
    Ok(result)
}

pub fn import_opening(conn: &Connection, rows: &[OpeningBalanceInput]) -> Result<ImportResult> {
    let batch_no = next_batch_no(conn, "IMP", "opening")?;
    conn.execute(
        "INSERT INTO import_batches(batch_no, kind, file_name, status, created_at)
         VALUES (?1,'opening','', 'running', ?2)",
        params![batch_no, now()],
    )?;
    let count = accounting::import_opening_balances(conn, rows)?;
    finish_batch(conn, &batch_no, count as i64, 0)?;
    Ok(ImportResult {
        batch_no,
        parties: 0,
        projects: 0,
        meters: 0,
        errors: vec![],
    })
}

pub fn batch(conn: &Connection, batch_no: &str) -> Result<serde_json::Value> {
    let (kind, status, total, ok, errors, created): (String, String, i64, i64, i64, String) = conn
        .query_row(
            "SELECT kind, status, total_rows, ok_rows, error_rows, created_at
             FROM import_batches WHERE batch_no = ?1",
            params![batch_no],
            |row| {
                Ok((
                    row.get(0)?,
                    row.get(1)?,
                    row.get(2)?,
                    row.get(3)?,
                    row.get(4)?,
                    row.get(5)?,
                ))
            },
        )
        .map_err(|_| CoreError::NotFound(format!("import batch {batch_no}")))?;
    let mut stmt = conn.prepare(
        "SELECT row_no, status, message FROM import_rows WHERE batch_no = ?1 ORDER BY row_no",
    )?;
    let rows = stmt
        .query_map(params![batch_no], |row| {
            Ok(serde_json::json!({
                "rowNo": row.get::<_, i64>(0)?,
                "status": row.get::<_, String>(1)?,
                "message": row.get::<_, String>(2)?,
            }))
        })?
        .collect::<std::result::Result<Vec<_>, _>>()?;
    Ok(serde_json::json!({
        "batchNo": batch_no,
        "kind": kind,
        "status": status,
        "totalRows": total,
        "okRows": ok,
        "errorRows": errors,
        "createdAt": created,
        "rows": rows,
    }))
}

pub fn batches(conn: &Connection) -> Result<Vec<serde_json::Value>> {
    let mut stmt = conn.prepare(
        "SELECT batch_no, kind, status, total_rows, ok_rows, error_rows, created_at, finished_at
         FROM import_batches ORDER BY created_at DESC LIMIT 100",
    )?;
    let rows = stmt
        .query_map([], |row| {
            Ok(serde_json::json!({
                "batchNo": row.get::<_, String>(0)?,
                "kind": row.get::<_, String>(1)?,
                "status": row.get::<_, String>(2)?,
                "totalRows": row.get::<_, i64>(3)?,
                "okRows": row.get::<_, i64>(4)?,
                "errorRows": row.get::<_, i64>(5)?,
                "createdAt": row.get::<_, String>(6)?,
                "finishedAt": row.get::<_, Option<String>>(7)?,
            }))
        })?
        .collect::<std::result::Result<Vec<_>, _>>()?;
    Ok(rows)
}

fn record_row(
    conn: &Connection,
    batch_no: &str,
    row_no: i64,
    status: &str,
    message: &str,
) -> Result<()> {
    conn.execute(
        "INSERT INTO import_rows(batch_no, row_no, status, message, raw_json)
         VALUES (?1,?2,?3,?4,'{}')",
        params![batch_no, row_no, status, message],
    )?;
    Ok(())
}

fn finish_batch(conn: &Connection, batch_no: &str, total: i64, errors: i64) -> Result<()> {
    conn.execute(
        "UPDATE import_batches SET status = ?1, total_rows = ?2, ok_rows = ?3, error_rows = ?4,
            finished_at = ?5 WHERE batch_no = ?6",
        params![
            if errors == 0 {
                "done"
            } else {
                "done_with_errors"
            },
            total,
            total - errors,
            errors,
            now(),
            batch_no
        ],
    )?;
    Ok(())
}

fn next_batch_no(conn: &Connection, prefix: &str, kind: &str) -> Result<String> {
    let stamp = today().replace('-', "");
    let seq_name = format!("{kind}-{stamp}");
    let max: i64 = conn.query_row(
        "SELECT COALESCE(MAX(CAST(substr(batch_no, ?1) AS INTEGER)), 0)
         FROM import_batches WHERE batch_no LIKE ?2",
        params![
            (prefix.len() + stamp.len() + 2) as i64,
            format!("{prefix}-{stamp}-%")
        ],
        |row| row.get(0),
    )?;
    let value = max + 1;
    conn.execute(
        "INSERT INTO number_sequences(seq_name, prefix, next_value, updated_at)
         VALUES (?1,?2,?3,?4)
         ON CONFLICT(seq_name) DO UPDATE SET next_value = excluded.next_value",
        params![seq_name, format!("{prefix}-{stamp}-"), value, now()],
    )?;
    Ok(format!("{prefix}-{stamp}-{value:04}"))
}

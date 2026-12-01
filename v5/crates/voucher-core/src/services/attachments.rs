use std::path::{Path, PathBuf};

use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use crate::models::{CoreError, Result};
use crate::now;

pub fn list(conn: &Connection, document_no: &str) -> Result<Vec<Value>> {
    let mut stmt = conn.prepare(
        "SELECT attachment_no, document_no, file_name, mime_type, size_bytes, sha256,
                storage_path, page_no, is_primary, ocr_status, ocr_confidence,
                ocr_text, ocr_fields_json, created_at, ocr_started_at, ocr_finished_at,
                ocr_duration_ms, ocr_model, ocr_engine, ocr_error
         FROM attachments WHERE document_no = ?1 ORDER BY page_no, attachment_no",
    )?;
    let mut rows = stmt
        .query_map(params![document_no], |row| {
            Ok(json!({
                "attachmentNo": row.get::<_, String>(0)?,
                "documentNo": row.get::<_, String>(1)?,
                "fileName": row.get::<_, String>(2)?,
                "mimeType": row.get::<_, String>(3)?,
                "sizeBytes": row.get::<_, i64>(4)?,
                "sha256": row.get::<_, String>(5)?,
                "storagePath": row.get::<_, String>(6)?,
                "pageNo": row.get::<_, i64>(7)?,
                "isPrimary": row.get::<_, i64>(8)? == 1,
                "ocrStatus": row.get::<_, String>(9)?,
                "ocrConfidence": row.get::<_, Option<f64>>(10)?,
                "ocrText": row.get::<_, String>(11)?,
                "ocrFields": serde_json::from_str::<Value>(&row.get::<_, String>(12)?).unwrap_or_else(|_| json!({})),
                "createdAt": row.get::<_, String>(13)?,
                "ocrStartedAt": row.get::<_, Option<String>>(14)?,
                "ocrFinishedAt": row.get::<_, Option<String>>(15)?,
                "ocrDurationMs": row.get::<_, Option<i64>>(16)?,
                "ocrModel": row.get::<_, String>(17)?,
                "ocrEngine": row.get::<_, String>(18)?,
                "ocrError": row.get::<_, String>(19)?,
            }))
        })?
        .collect::<std::result::Result<Vec<_>, _>>()?;

    let doc: Option<(String, i64, i64, String)> = conn
        .query_row(
            "SELECT d.status, d.amount_cents, d.adj_cents, COALESCE(p.name, '')
             FROM documents d LEFT JOIN parties p ON p.party_no = d.party_no
             WHERE d.doc_no = ?1",
            params![document_no],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
        )
        .optional()?;
    if let Some((status, amount_cents, adj_cents, party_name)) = doc {
        let net = amount_cents - adj_cents;
        for row in rows.iter_mut() {
            let checks = checks_for(row, &status, net, &party_name);
            row["checks"] = checks;
        }
    }
    Ok(rows)
}

fn checks_for(row: &Value, doc_status: &str, doc_net: i64, doc_party: &str) -> Value {
    let fields = &row["ocrFields"];
    let mut warnings: Vec<String> = fields
        .get("warnings")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();

    let amount_text = fields
        .get("signedAmount")
        .and_then(Value::as_str)
        .filter(|v| !v.trim().is_empty())
        .or_else(|| fields.get("amount").and_then(Value::as_str))
        .unwrap_or("");
    let ocr_cents = parse_money(amount_text).map(i64::abs);
    let amount_mismatch = match ocr_cents {
        Some(value) if value > 0 && doc_net > 0 => (value - doc_net).abs() > 1,
        _ => false,
    };
    if amount_mismatch {
        warnings.push("附件金额与单据金额不一致".into());
    }

    let names = ["partyName", "fromParty", "toParty"]
        .iter()
        .filter_map(|key| fields.get(*key).and_then(Value::as_str))
        .filter(|value| !value.trim().is_empty())
        .collect::<Vec<_>>();
    let party_mismatch = if names.is_empty() || doc_party.trim().is_empty() {
        false
    } else {
        let doc = normalize_name(doc_party);
        !names.iter().any(|name| {
            let value = normalize_name(name);
            !value.is_empty() && (doc.contains(&value) || value.contains(&doc))
        })
    };
    if party_mismatch {
        warnings.push("附件往来与单据往来不一致".into());
    }
    if names.is_empty() && row["ocrStatus"] == "done" {
        warnings.push("往来主体未识别，需人工确认".into());
    }

    if doc_status == "voided" {
        warnings.push("单据已作废，附件只读".into());
    }
    if row["ocrStatus"] == "done"
        && fields
            .get("documentType")
            .and_then(Value::as_str)
            .unwrap_or("")
            .is_empty()
    {
        warnings.push("票据类型未识别，需人工确认".into());
    }

    json!({
        "amountMismatch": amount_mismatch,
        "partyMismatch": party_mismatch,
        "documentVoided": doc_status == "voided",
        "warnings": warnings,
    })
}

fn parse_money(value: &str) -> Option<i64> {
    let cleaned: String = value
        .chars()
        .filter(|c| c.is_ascii_digit() || *c == '.' || *c == '-')
        .collect();
    cleaned
        .parse::<f64>()
        .ok()
        .map(|value| (value * 100.0).round() as i64)
}

fn normalize_name(value: &str) -> String {
    value
        .chars()
        .filter(|c| !c.is_whitespace() && !matches!(c, '（' | '）' | '(' | ')' | '·' | '-' | '_'))
        .collect()
}

pub fn create(
    conn: &Connection,
    data_dir: &Path,
    document_no: &str,
    file_name: &str,
    mime_type: &str,
    bytes: &[u8],
) -> Result<Value> {
    let exists: Option<i64> = conn
        .query_row(
            "SELECT 1 FROM documents WHERE doc_no = ?1",
            params![document_no],
            |row| row.get(0),
        )
        .optional()?;
    if exists.is_none() {
        return Err(CoreError::NotFound(format!("document {document_no}")));
    }
    let prefix = format!("ATT-{document_no}-");
    let max_seq: i64 = conn.query_row(
        "SELECT COALESCE(MAX(CAST(substr(attachment_no, ?1) AS INTEGER)), 0)
         FROM attachments WHERE document_no = ?2",
        params![(prefix.len() + 1) as i64, document_no],
        |row| row.get(0),
    )?;
    let seq = max_seq + 1;
    let attachment_no = format!("{prefix}{seq}");
    let max_page: i64 = conn.query_row(
        "SELECT COALESCE(MAX(page_no), 0) FROM attachments WHERE document_no = ?1",
        params![document_no],
        |row| row.get(0),
    )?;
    let page_no = max_page + 1;
    let safe_name = sanitize(file_name);
    let relative = format!("attachments/{document_no}/{attachment_no}-{safe_name}");
    let absolute = data_dir.join(&relative);
    if let Some(parent) = absolute.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(&absolute, bytes)?;
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    let sha = hasher
        .finalize()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect::<String>();
    let real_primary: i64 = conn.query_row(
        "SELECT COUNT(*) FROM attachments
         WHERE document_no = ?1 AND is_primary = 1 AND storage_path != ''",
        params![document_no],
        |row| row.get(0),
    )?;
    let is_primary = if real_primary == 0 { 1 } else { 0 };
    if is_primary == 1 {
        conn.execute(
            "UPDATE attachments SET is_primary = 0 WHERE document_no = ?1",
            params![document_no],
        )?;
    }
    conn.execute(
        "INSERT INTO attachments(attachment_no, document_no, file_name, mime_type, size_bytes,
            sha256, storage_path, page_no, is_primary, ocr_status, created_at)
         VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,'pending',?10)",
        params![
            attachment_no,
            document_no,
            safe_name,
            mime_type,
            bytes.len() as i64,
            sha,
            relative,
            page_no,
            is_primary,
            now()
        ],
    )?;
    conn.execute(
        "UPDATE documents SET page_count =
            (SELECT COUNT(*) FROM attachments a WHERE a.document_no = ?1),
            updated_at = ?2 WHERE doc_no = ?1",
        params![document_no, now()],
    )?;
    crate::services::documents::audit(conn, "attachment", &attachment_no, "create")?;
    get(conn, &attachment_no)
}

pub fn get(conn: &Connection, attachment_no: &str) -> Result<Value> {
    let mut stmt = conn.prepare(
        "SELECT attachment_no, document_no, file_name, mime_type, size_bytes, sha256,
                storage_path, page_no, is_primary, ocr_status, ocr_confidence,
                ocr_text, ocr_fields_json, created_at, ocr_started_at, ocr_finished_at,
                ocr_duration_ms, ocr_model, ocr_engine, ocr_error
         FROM attachments WHERE attachment_no = ?1",
    )?;
    stmt.query_row(params![attachment_no], |row| {
        Ok(json!({
            "attachmentNo": row.get::<_, String>(0)?,
            "documentNo": row.get::<_, String>(1)?,
            "fileName": row.get::<_, String>(2)?,
            "mimeType": row.get::<_, String>(3)?,
            "sizeBytes": row.get::<_, i64>(4)?,
            "sha256": row.get::<_, String>(5)?,
            "storagePath": row.get::<_, String>(6)?,
            "pageNo": row.get::<_, i64>(7)?,
            "isPrimary": row.get::<_, i64>(8)? == 1,
            "ocrStatus": row.get::<_, String>(9)?,
            "ocrConfidence": row.get::<_, Option<f64>>(10)?,
            "ocrText": row.get::<_, String>(11)?,
            "ocrFields": serde_json::from_str::<Value>(&row.get::<_, String>(12)?).unwrap_or_else(|_| json!({})),
            "createdAt": row.get::<_, String>(13)?,
            "ocrStartedAt": row.get::<_, Option<String>>(14)?,
            "ocrFinishedAt": row.get::<_, Option<String>>(15)?,
            "ocrDurationMs": row.get::<_, Option<i64>>(16)?,
            "ocrModel": row.get::<_, String>(17)?,
            "ocrEngine": row.get::<_, String>(18)?,
            "ocrError": row.get::<_, String>(19)?,
        }))
    })
    .map_err(|error| match error {
        rusqlite::Error::QueryReturnedNoRows => {
            CoreError::NotFound(format!("attachment {attachment_no}"))
        }
        other => CoreError::Sql(other),
    })
}

pub fn file(conn: &Connection, data_dir: &Path, attachment_no: &str) -> Result<(PathBuf, String)> {
    let (relative, file_name): (String, String) = conn
        .query_row(
            "SELECT storage_path, file_name FROM attachments WHERE attachment_no = ?1",
            params![attachment_no],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .map_err(|error| match error {
            rusqlite::Error::QueryReturnedNoRows => {
                CoreError::NotFound(format!("attachment {attachment_no}"))
            }
            other => CoreError::Sql(other),
        })?;
    let path = data_dir.join(relative);
    if !path.is_file() {
        return Err(CoreError::NotFound(format!(
            "attachment file {attachment_no}"
        )));
    }
    Ok((path, file_name))
}

pub fn delete(conn: &Connection, data_dir: &Path, attachment_no: &str) -> Result<()> {
    let (relative, document_no, was_primary): (String, String, i64) = conn
        .query_row(
            "SELECT storage_path, document_no, is_primary FROM attachments WHERE attachment_no = ?1",
            params![attachment_no],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .map_err(|_| CoreError::NotFound(format!("attachment {attachment_no}")))?;
    conn.execute(
        "DELETE FROM attachments WHERE attachment_no = ?1",
        params![attachment_no],
    )?;
    let path = data_dir.join(relative);
    if path.is_file() {
        let _ = std::fs::remove_file(path);
    }
    if was_primary == 1 {
        conn.execute(
            "UPDATE attachments SET is_primary = 1
             WHERE attachment_no = (
                SELECT attachment_no FROM attachments
                WHERE document_no = ?1 AND storage_path != ''
                ORDER BY page_no, attachment_no LIMIT 1
             )",
            params![document_no],
        )?;
    }
    conn.execute(
        "UPDATE documents SET page_count =
            (SELECT COUNT(*) FROM attachments a WHERE a.document_no = ?1),
            updated_at = ?2 WHERE doc_no = ?1",
        params![document_no, now()],
    )?;
    crate::services::documents::audit(conn, "attachment", attachment_no, "delete")?;
    Ok(())
}

pub fn set_primary(conn: &Connection, attachment_no: &str) -> Result<()> {
    let document_no: String = conn
        .query_row(
            "SELECT document_no FROM attachments WHERE attachment_no = ?1",
            params![attachment_no],
            |row| row.get(0),
        )
        .map_err(|_| CoreError::NotFound(format!("attachment {attachment_no}")))?;
    conn.execute(
        "UPDATE attachments SET is_primary = 0 WHERE document_no = ?1",
        params![document_no],
    )?;
    conn.execute(
        "UPDATE attachments SET is_primary = 1 WHERE attachment_no = ?1",
        params![attachment_no],
    )?;
    Ok(())
}

pub fn mark_ocr(
    conn: &Connection,
    attachment_no: &str,
    status: &str,
    confidence: Option<f64>,
) -> Result<Value> {
    mark_ocr_result(conn, attachment_no, status, confidence, "", "{}")
}

#[allow(clippy::too_many_arguments)]
pub fn mark_ocr_failure(
    conn: &Connection,
    attachment_no: &str,
    error: &str,
    started_at: Option<&str>,
    finished_at: Option<&str>,
    duration_ms: Option<i64>,
    model: &str,
    engine: &str,
) -> Result<()> {
    conn.execute(
        "UPDATE attachments SET ocr_status = 'failed', ocr_error = ?1,
            ocr_started_at = COALESCE(?2, ocr_started_at),
            ocr_finished_at = COALESCE(?3, ocr_finished_at),
            ocr_duration_ms = COALESCE(?4, ocr_duration_ms),
            ocr_model = CASE WHEN ?5 = '' THEN ocr_model ELSE ?5 END,
            ocr_engine = CASE WHEN ?6 = '' THEN ocr_engine ELSE ?6 END
         WHERE attachment_no = ?7",
        params![
            error,
            started_at,
            finished_at,
            duration_ms,
            model,
            engine,
            attachment_no
        ],
    )?;
    crate::services::documents::audit(conn, "attachment", attachment_no, "ocr_failed")?;
    Ok(())
}

pub fn mark_ocr_result(
    conn: &Connection,
    attachment_no: &str,
    status: &str,
    confidence: Option<f64>,
    text: &str,
    fields_json: &str,
) -> Result<Value> {
    mark_ocr_result_meta(
        conn,
        attachment_no,
        status,
        confidence,
        text,
        fields_json,
        None,
        None,
        None,
        "",
        "",
    )
}

#[allow(clippy::too_many_arguments)]
pub fn mark_ocr_result_meta(
    conn: &Connection,
    attachment_no: &str,
    status: &str,
    confidence: Option<f64>,
    text: &str,
    fields_json: &str,
    started_at: Option<&str>,
    finished_at: Option<&str>,
    duration_ms: Option<i64>,
    model: &str,
    engine: &str,
) -> Result<Value> {
    if !matches!(status, "pending" | "running" | "done" | "failed") {
        return Err(CoreError::Validation("invalid OCR status".into()));
    }
    conn.execute(
        "UPDATE attachments SET ocr_status = ?1, ocr_confidence = ?2,
            ocr_text = ?3, ocr_fields_json = ?4,
            ocr_started_at = COALESCE(?5, ocr_started_at),
            ocr_finished_at = COALESCE(?6, ocr_finished_at),
            ocr_duration_ms = COALESCE(?7, ocr_duration_ms),
            ocr_model = CASE WHEN ?8 = '' THEN ocr_model ELSE ?8 END,
            ocr_engine = CASE WHEN ?9 = '' THEN ocr_engine ELSE ?9 END,
            ocr_error = ''
         WHERE attachment_no = ?10",
        params![
            status,
            confidence,
            text,
            fields_json,
            started_at,
            finished_at,
            duration_ms,
            model,
            engine,
            attachment_no
        ],
    )?;
    crate::services::documents::audit(conn, "attachment", attachment_no, "ocr")?;
    get(conn, attachment_no)
}

fn sanitize(name: &str) -> String {
    let base = name.rsplit('/').next().unwrap_or("file");
    let cleaned: String = base
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || matches!(c, '.' | '-' | '_' | ' ' | '(' | ')' | '（' | '）')
            {
                c
            } else {
                '_'
            }
        })
        .collect();
    let trimmed = cleaned.trim().trim_matches('.').trim();
    if trimmed.is_empty() {
        "file".into()
    } else {
        trimmed.chars().take(120).collect()
    }
}

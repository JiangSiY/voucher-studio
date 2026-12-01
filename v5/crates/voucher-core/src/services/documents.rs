use rusqlite::types::Value;
use rusqlite::{params, params_from_iter, Connection, Row};

use crate::models::{CoreError, DocumentFilter, DocumentInput, DocumentRow, Page, Result};
use crate::services::meta;
use crate::{now, period_of, today, validate_date, MAX_AMOUNT_CENTS};

const DOC_COLUMNS: &str = "
    id, doc_no, doc_date, period, doc_kind, direction, biz_type, dest,
    party_no, party_name, project_no, project_name,
    amount_cents, adj_cents, adj_reason, net_cents, settled_cents, unsettled_cents,
    settlement_status, summary, material_name, quantity, unit,
    ticket_type, invoice_no, invoice_date, doc_status, biz_domain,
    archive_name, named_at, page_count, source, import_batch_no, note,
    created_at, updated_at, attachment_count, ocr_status, gl_status, journal_no";

fn row_to_document(row: &Row<'_>) -> rusqlite::Result<DocumentRow> {
    Ok(DocumentRow {
        id: row.get(0)?,
        doc_no: row.get(1)?,
        doc_date: row.get(2)?,
        period: row.get(3)?,
        doc_kind: row.get(4)?,
        direction: row.get(5)?,
        biz_type: row.get(6)?,
        dest: row.get::<_, Option<String>>(7)?.unwrap_or_default(),
        party_no: row.get::<_, Option<String>>(8)?.unwrap_or_default(),
        party_name: row.get(9)?,
        project_no: row.get::<_, Option<String>>(10)?.unwrap_or_default(),
        project_name: row.get(11)?,
        amount_cents: row.get(12)?,
        adj_cents: row.get(13)?,
        adj_reason: row.get(14)?,
        net_cents: row.get(15)?,
        settled_cents: row.get(16)?,
        unsettled_cents: row.get(17)?,
        settlement_status: row.get(18)?,
        summary: row.get(19)?,
        material_name: row.get(20)?,
        quantity: row.get::<_, Option<f64>>(21)?.unwrap_or(0.0),
        unit: row.get(22)?,
        ticket_type: row.get(23)?,
        invoice_no: row.get(24)?,
        invoice_date: row.get::<_, Option<String>>(25)?.unwrap_or_default(),
        status: row.get(26)?,
        biz_domain: row.get(27)?,
        archive_name: row.get(28)?,
        named_at: row.get::<_, Option<String>>(29)?.unwrap_or_default(),
        page_count: row.get(30)?,
        source: row.get(31)?,
        import_batch_no: row.get(32)?,
        note: row.get(33)?,
        created_at: row.get(34)?,
        updated_at: row.get(35)?,
        attachment_count: row.get(36)?,
        ocr_status: row.get(37)?,
        gl_status: row.get(38)?,
        journal_no: row.get(39)?,
    })
}

pub fn list(conn: &Connection, filter: &DocumentFilter) -> Result<Page<DocumentRow>> {
    let mut where_sql = String::from(" WHERE 1=1");
    let mut args: Vec<Value> = Vec::new();

    if let Some(q) = filter.q.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        where_sql.push_str(
            " AND (doc_no LIKE ? OR summary LIKE ? OR party_name LIKE ? OR project_name LIKE ? OR invoice_no LIKE ?)",
        );
        let like = format!("%{q}%");
        for _ in 0..5 {
            args.push(Value::Text(like.clone()));
        }
    }
    if let Some(status) = filter.status.as_deref().filter(|s| !s.is_empty()) {
        where_sql.push_str(" AND doc_status = ?");
        args.push(Value::Text(status.to_string()));
    }
    if let Some(period) = filter.period.as_deref().filter(|s| !s.is_empty()) {
        where_sql.push_str(" AND period = ?");
        args.push(Value::Text(period.to_string()));
    }
    if let Some(value) = filter.doc_kind.as_deref().filter(|s| !s.is_empty()) {
        where_sql.push_str(" AND doc_kind = ?");
        args.push(Value::Text(value.to_string()));
    }
    if let Some(value) = filter.direction.as_deref().filter(|s| !s.is_empty()) {
        where_sql.push_str(" AND direction = ?");
        args.push(Value::Text(value.to_string()));
    }
    if let Some(value) = filter.biz_type.as_deref().filter(|s| !s.is_empty()) {
        where_sql.push_str(" AND biz_type = ?");
        args.push(Value::Text(value.to_string()));
    }
    if let Some(value) = filter.dest.as_deref().filter(|s| !s.is_empty()) {
        where_sql.push_str(" AND dest = ?");
        args.push(Value::Text(value.to_string()));
    }
    if let Some(value) = filter.party_no.as_deref().filter(|s| !s.is_empty()) {
        where_sql.push_str(" AND party_no = ?");
        args.push(Value::Text(value.to_string()));
    }
    if let Some(value) = filter.project_no.as_deref().filter(|s| !s.is_empty()) {
        where_sql.push_str(" AND project_no = ?");
        args.push(Value::Text(value.to_string()));
    }

    let total: i64 = conn.query_row(
        &format!("SELECT COUNT(*) FROM v_document_status{where_sql}"),
        params_from_iter(args.iter()),
        |row| row.get(0),
    )?;

    let page = filter.page.unwrap_or(1).max(1);
    let page_size = filter.page_size.unwrap_or(50).clamp(1, 200);
    let offset = (page - 1) * page_size;

    let sql = format!(
        "SELECT {DOC_COLUMNS} FROM v_document_status{where_sql}
         ORDER BY doc_date DESC, doc_no DESC LIMIT ? OFFSET ?"
    );
    let mut page_args = args;
    page_args.push(Value::Integer(page_size));
    page_args.push(Value::Integer(offset));
    let mut stmt = conn.prepare(&sql)?;
    let items = stmt
        .query_map(params_from_iter(page_args.iter()), row_to_document)?
        .collect::<std::result::Result<Vec<_>, _>>()?;

    Ok(Page {
        items,
        total,
        page,
        page_size,
    })
}

pub fn get(conn: &Connection, doc_no: &str) -> Result<DocumentRow> {
    conn.query_row(
        &format!("SELECT {DOC_COLUMNS} FROM v_document_status WHERE doc_no = ?1"),
        params![doc_no],
        row_to_document,
    )
    .map_err(|e| match e {
        rusqlite::Error::QueryReturnedNoRows => CoreError::NotFound(format!("document {doc_no}")),
        other => CoreError::Sql(other),
    })
}

pub fn create(conn: &Connection, input: &DocumentInput) -> Result<DocumentRow> {
    let doc_date = input.doc_date.clone().unwrap_or_else(today);
    meta::require(validate_date(&doc_date), "invalid doc_date (YYYY-MM-DD)")?;
    let doc_kind = input.doc_kind.clone().unwrap_or_else(|| "invoice".into());
    let direction = input.direction.clone().unwrap_or_else(|| "none".into());
    let biz_type = input.biz_type.clone().unwrap_or_else(|| "其他".into());
    let dest = input.dest.clone().unwrap_or_default();
    meta::require(meta::validate_doc_kind(&doc_kind), "invalid doc_kind")?;
    meta::require(meta::validate_direction(&direction), "invalid direction")?;
    meta::require(meta::validate_biz_type(&biz_type), "invalid biz_type")?;
    meta::require(meta::validate_dest(&dest), "invalid dest")?;
    let amount = input.amount_cents.unwrap_or(0);
    meta::require(amount >= 0, "amount_cents must be >= 0")?;
    meta::require(
        amount <= MAX_AMOUNT_CENTS,
        "amount_cents exceeds the supported maximum",
    )?;
    meta::require(
        input
            .adj_cents
            .unwrap_or(0)
            .checked_abs()
            .is_some_and(|value| value <= MAX_AMOUNT_CENTS),
        "adj_cents exceeds the supported maximum",
    )?;

    ensure_period_open(conn, &period_of(&doc_date))?;

    let doc_no = next_doc_no(conn, &doc_date)?;
    let period = period_of(&doc_date);
    let stamp = now();
    let amount = input.amount_cents.unwrap_or(0);
    let adj = input.adj_cents.unwrap_or(0);
    let archive_name = input.archive_name.clone().unwrap_or_default();

    conn.execute(
        "INSERT INTO documents(
            doc_no, doc_date, period, doc_kind, direction, biz_type, dest,
            party_no, project_no, amount_cents, adj_cents, adj_reason,
            summary, material_name, quantity, unit, ticket_type, invoice_no, invoice_date,
            status, archive_name, page_count, source, note, created_at, updated_at
         ) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18,?19,
                   'draft',?20,?21,'manual',?22,?23,?23)",
        params![
            doc_no,
            doc_date,
            period,
            doc_kind,
            direction,
            biz_type,
            null_if_empty(&dest),
            null_if_empty(input.party_no.as_deref().unwrap_or("")),
            null_if_empty(input.project_no.as_deref().unwrap_or("")),
            amount,
            adj,
            input.adj_reason.clone().unwrap_or_default(),
            input.summary.clone().unwrap_or_default(),
            input.material_name.clone().unwrap_or_default(),
            input.quantity,
            input.unit.clone().unwrap_or_default(),
            input.ticket_type.clone().unwrap_or_default(),
            input.invoice_no.clone().unwrap_or_default(),
            null_if_empty(input.invoice_date.as_deref().unwrap_or("")),
            archive_name,
            input.page_count.unwrap_or(0),
            input.note.clone().unwrap_or_default(),
            stamp,
        ],
    )?;
    audit(conn, "document", &doc_no, "create")?;
    get(conn, &doc_no)
}

pub fn update(conn: &Connection, doc_no: &str, input: &DocumentInput) -> Result<DocumentRow> {
    let current = get(conn, doc_no)?;
    if matches!(current.status.as_str(), "archived" | "voided") {
        return Err(CoreError::Conflict(format!(
            "document {doc_no} is {} and cannot be edited",
            current.status
        )));
    }
    ensure_period_open(conn, &current.period)?;

    if let Some(date) = &input.doc_date {
        meta::require(validate_date(date), "invalid doc_date (YYYY-MM-DD)")?;
        ensure_period_open(conn, &period_of(date))?;
    }
    if let Some(amount) = input.amount_cents {
        meta::require(amount >= 0, "amount_cents must be >= 0")?;
        meta::require(
            amount <= MAX_AMOUNT_CENTS,
            "amount_cents exceeds the supported maximum",
        )?;
    }
    if let Some(adj) = input.adj_cents {
        meta::require(
            adj.checked_abs()
                .is_some_and(|value| value <= MAX_AMOUNT_CENTS),
            "adj_cents exceeds the supported maximum",
        )?;
    }

    if current.gl_status == "已记账" {
        let financial_change = input
            .doc_date
            .as_deref()
            .is_some_and(|date| date != current.doc_date)
            || input
                .amount_cents
                .is_some_and(|amount| amount != current.amount_cents)
            || input.adj_cents.is_some_and(|adj| adj != current.adj_cents)
            || input
                .direction
                .as_deref()
                .is_some_and(|direction| direction != current.direction);
        if financial_change {
            return Err(CoreError::Conflict(
                "document is journal-linked; unlink the journal before changing amount/date/direction"
                    .into(),
            ));
        }
    }

    let new_direction = input.direction.as_deref().unwrap_or(&current.direction);
    if new_direction != current.direction && current.settled_cents > 0 {
        return Err(CoreError::Conflict(
            "document has settlements; reverse them before changing direction".into(),
        ));
    }

    let new_amount = input.amount_cents.unwrap_or(current.amount_cents);
    let new_adj = input.adj_cents.unwrap_or(current.adj_cents);
    let new_net = new_amount
        .checked_sub(new_adj)
        .ok_or_else(|| CoreError::Validation("amount_cents - adj_cents overflow".into()))?;
    if new_net < current.settled_cents {
        return Err(CoreError::Conflict(format!(
            "amount - adjustment ({new_net}) is below already settled ({})",
            current.settled_cents
        )));
    }

    if let Some(kind) = &input.doc_kind {
        meta::require(meta::validate_doc_kind(kind), "invalid doc_kind")?;
    }
    if let Some(direction) = &input.direction {
        meta::require(meta::validate_direction(direction), "invalid direction")?;
    }
    if let Some(biz_type) = &input.biz_type {
        meta::require(meta::validate_biz_type(biz_type), "invalid biz_type")?;
    }
    if let Some(dest) = &input.dest {
        meta::require(meta::validate_dest(dest), "invalid dest")?;
    }

    let mut sets: Vec<&str> = Vec::new();
    let mut args: Vec<Value> = Vec::new();
    macro_rules! set_text {
        ($field:expr, $value:expr) => {
            if let Some(value) = &$value {
                sets.push(concat!($field, " = ?"));
                args.push(Value::Text(value.clone()));
            }
        };
    }
    macro_rules! set_i64 {
        ($field:expr, $value:expr) => {
            if let Some(value) = $value {
                sets.push(concat!($field, " = ?"));
                args.push(Value::Integer(value));
            }
        };
    }
    if let Some(date) = &input.doc_date {
        sets.push("doc_date = ?");
        args.push(Value::Text(date.clone()));
        sets.push("period = ?");
        args.push(Value::Text(period_of(date)));
    }
    set_text!("doc_kind", input.doc_kind);
    set_text!("direction", input.direction);
    set_text!("biz_type", input.biz_type);
    if let Some(dest) = &input.dest {
        sets.push("dest = ?");
        args.push(if dest.trim().is_empty() {
            Value::Null
        } else {
            Value::Text(dest.clone())
        });
    }
    if let Some(party) = &input.party_no {
        sets.push("party_no = ?");
        args.push(if party.trim().is_empty() {
            Value::Null
        } else {
            Value::Text(party.clone())
        });
    }
    if let Some(project) = &input.project_no {
        sets.push("project_no = ?");
        args.push(if project.trim().is_empty() {
            Value::Null
        } else {
            Value::Text(project.clone())
        });
    }
    set_i64!("amount_cents", input.amount_cents);
    set_i64!("adj_cents", input.adj_cents);
    set_text!("adj_reason", input.adj_reason);
    set_text!("summary", input.summary);
    set_text!("material_name", input.material_name);
    if let Some(value) = input.quantity {
        sets.push("quantity = ?");
        args.push(Value::Real(value));
    }
    set_text!("unit", input.unit);
    set_text!("ticket_type", input.ticket_type);
    set_text!("invoice_no", input.invoice_no);
    set_text!("invoice_date", input.invoice_date);
    set_text!("archive_name", input.archive_name);
    set_i64!("page_count", input.page_count);
    set_text!("note", input.note);

    if sets.is_empty() {
        return Ok(current);
    }
    sets.push("updated_at = ?");
    args.push(Value::Text(now()));
    args.push(Value::Text(doc_no.to_string()));

    let sql = format!("UPDATE documents SET {} WHERE doc_no = ?", sets.join(", "));
    conn.execute(&sql, params_from_iter(args.iter()))?;
    audit(conn, "document", doc_no, "update")?;
    get(conn, doc_no)
}

pub fn review(conn: &Connection, doc_no: &str) -> Result<DocumentRow> {
    let doc = get(conn, doc_no)?;
    if doc.status != "draft" {
        return Err(CoreError::Conflict(format!(
            "only draft documents can be reviewed (current: {})",
            doc.status
        )));
    }
    ensure_period_open(conn, &doc.period)?;
    conn.execute(
        "UPDATE documents SET status = 'reviewed', updated_at = ? WHERE doc_no = ?",
        params![now(), doc_no],
    )?;
    audit(conn, "document", doc_no, "review")?;
    get(conn, doc_no)
}

pub fn archive(conn: &Connection, doc_no: &str) -> Result<DocumentRow> {
    let doc = get(conn, doc_no)?;
    if doc.status != "reviewed" {
        return Err(CoreError::Conflict(format!(
            "only reviewed documents can be archived (current: {})",
            doc.status
        )));
    }
    if doc.attachment_count == 0 {
        return Err(CoreError::Conflict(
            "archive requires at least one attachment".into(),
        ));
    }
    ensure_period_open(conn, &doc.period)?;
    let archive_name = if doc.archive_name.is_empty() {
        format!("{}-{}", doc.doc_no, doc.party_name)
    } else {
        doc.archive_name.clone()
    };
    conn.execute(
        "UPDATE documents SET status = 'archived', archive_name = ?1, named_at = ?2, updated_at = ?2
         WHERE doc_no = ?3",
        params![archive_name, now(), doc_no],
    )?;
    audit(conn, "document", doc_no, "archive")?;
    get(conn, doc_no)
}

pub fn void(conn: &Connection, doc_no: &str) -> Result<DocumentRow> {
    let doc = get(conn, doc_no)?;
    if doc.status == "voided" {
        return Ok(doc);
    }
    if doc.settled_cents > 0 {
        return Err(CoreError::Conflict(
            "document has settlements; reverse them first".into(),
        ));
    }
    if doc.gl_status == "已记账" {
        return Err(CoreError::Conflict(
            "document is journal-linked; unlink it first".into(),
        ));
    }
    ensure_period_open(conn, &doc.period)?;
    conn.execute(
        "UPDATE documents SET status = 'voided', updated_at = ? WHERE doc_no = ?",
        params![now(), doc_no],
    )?;
    audit(conn, "document", doc_no, "void")?;
    get(conn, doc_no)
}

pub fn ensure_period_open(conn: &Connection, period: &str) -> Result<()> {
    let status: Option<String> = conn
        .query_row(
            "SELECT status FROM gl_periods WHERE period = ?1",
            params![period],
            |row| row.get(0),
        )
        .ok();
    if status.as_deref() == Some("closed") {
        return Err(CoreError::Conflict(format!("period_locked: {period}")));
    }
    Ok(())
}

fn next_doc_no(conn: &Connection, doc_date: &str) -> Result<String> {
    let year = doc_date.get(0..4).unwrap_or("2026");
    let seq_name = format!("doc-{year}");
    let prefix = format!("DOC-{year}-");
    let max_seq: i64 = conn.query_row(
        "SELECT COALESCE(MAX(CAST(substr(doc_no, ?1) AS INTEGER)), 0)
         FROM documents WHERE doc_no LIKE ?2",
        params![(prefix.len() + 1) as i64, format!("{prefix}%")],
        |row| row.get(0),
    )?;
    conn.execute(
        "INSERT INTO number_sequences(seq_name, prefix, next_value, updated_at)
         VALUES (?1, ?2, ?3, ?4)
         ON CONFLICT(seq_name) DO UPDATE SET next_value = MAX(next_value + 1, excluded.next_value), updated_at = excluded.updated_at",
        params![seq_name, prefix, max_seq + 1, now()],
    )?;
    let value: i64 = conn.query_row(
        "SELECT next_value FROM number_sequences WHERE seq_name = ?1",
        params![seq_name],
        |row| row.get(0),
    )?;
    Ok(format!("DOC-{year}-{value:04}"))
}

pub fn audit(conn: &Connection, entity_type: &str, entity_no: &str, action: &str) -> Result<()> {
    conn.execute(
        "INSERT INTO audit_events(entity_type, entity_no, action, actor, payload_json, created_at)
         VALUES (?1, ?2, ?3, 'owner', '{}', ?4)",
        params![entity_type, entity_no, action, now()],
    )?;
    Ok(())
}

fn null_if_empty(value: &str) -> Option<String> {
    if value.trim().is_empty() {
        None
    } else {
        Some(value.to_string())
    }
}

use std::collections::HashMap;

use rusqlite::types::Value;
use rusqlite::{params, Connection};

use crate::models::{CoreError, PaymentInput, PaymentRow, Result, SettlementInput, SettlementRow};
use crate::services::documents::ensure_period_open;
use crate::{now, period_of, validate_date, MAX_AMOUNT_CENTS};

pub fn list_payments(conn: &Connection) -> Result<Vec<PaymentRow>> {
    let mut stmt = conn.prepare(
        "SELECT p.payment_no, p.direction, p.pay_date, p.period, p.account, p.amount_cents,
                COALESCE((SELECT SUM(s.amount_cents) FROM settlements s
                          WHERE s.payment_no = p.payment_no AND s.voided_at IS NULL), 0) AS allocated,
                p.party_no, COALESCE(pt.name, ''), p.project_no, COALESCE(pr.name, ''), p.note
         FROM payments p
         LEFT JOIN parties pt ON pt.party_no = p.party_no
         LEFT JOIN projects pr ON pr.project_no = p.project_no
         WHERE p.voided_at IS NULL
         ORDER BY p.pay_date DESC, p.payment_no DESC",
    )?;
    let rows = stmt
        .query_map([], |row| {
            let amount: i64 = row.get(5)?;
            let allocated: i64 = row.get(6)?;
            let unallocated = amount - allocated;
            let status = if unallocated == 0 {
                "已核销"
            } else if allocated > 0 {
                "部分核销"
            } else {
                "未核销"
            };
            Ok(PaymentRow {
                id: 0,
                payment_no: row.get(0)?,
                direction: row.get(1)?,
                pay_date: row.get(2)?,
                period: row.get(3)?,
                account: row.get(4)?,
                amount_cents: amount,
                allocated_cents: allocated,
                unallocated_cents: unallocated,
                allocation_status: status.to_string(),
                party_no: row.get::<_, Option<String>>(7)?.unwrap_or_default(),
                party_name: row.get(8)?,
                project_no: row.get::<_, Option<String>>(9)?.unwrap_or_default(),
                project_name: row.get(10)?,
                archive_status: "未归档".into(),
                note: row.get(11)?,
            })
        })?
        .collect::<std::result::Result<Vec<_>, _>>()?;
    Ok(rows)
}

pub fn create_payment(conn: &Connection, input: &PaymentInput) -> Result<PaymentRow> {
    if !matches!(input.direction.as_str(), "in" | "out") {
        return Err(CoreError::Validation("invalid payment direction".into()));
    }
    if !validate_date(&input.pay_date) {
        return Err(CoreError::Validation(
            "invalid pay_date (YYYY-MM-DD)".into(),
        ));
    }
    if input.amount_cents <= 0 || input.amount_cents > MAX_AMOUNT_CENTS {
        return Err(CoreError::Validation(
            "amount_cents must be > 0 and within the supported maximum".into(),
        ));
    }
    let period = period_of(&input.pay_date);
    ensure_period_open(conn, &period)?;
    let payment_no = next_payment_no(conn, &input.pay_date)?;
    let stamp = now();
    conn.execute(
        "INSERT INTO payments(payment_no, direction, pay_date, period, account, amount_cents,
            party_no, project_no, note, source, created_at, updated_at)
         VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,'manual',?10,?10)",
        params![
            payment_no,
            input.direction,
            input.pay_date,
            period,
            input.account.clone().unwrap_or_default(),
            input.amount_cents,
            null_if_empty(input.party_no.as_deref().unwrap_or("")),
            null_if_empty(input.project_no.as_deref().unwrap_or("")),
            input.note.clone().unwrap_or_default(),
            stamp,
        ],
    )?;
    crate::services::documents::audit(conn, "payment", &payment_no, "create")?;
    list_payments(conn)?
        .into_iter()
        .find(|p| p.payment_no == payment_no)
        .ok_or_else(|| CoreError::NotFound(payment_no))
}

pub fn list_settlements(conn: &Connection) -> Result<Vec<SettlementRow>> {
    let mut stmt = conn.prepare(
        "SELECT s.settlement_no, s.settlement_seq, s.document_no, s.payment_no,
                s.amount_cents, p.period, COALESCE(s.voided_at, '')
         FROM settlements s
         JOIN payments p ON p.payment_no = s.payment_no
         ORDER BY s.settlement_no, s.settlement_seq",
    )?;
    let rows = stmt
        .query_map([], |row| {
            Ok(SettlementRow {
                settlement_no: row.get(0)?,
                seq: row.get(1)?,
                document_no: row.get(2)?,
                payment_no: row.get(3)?,
                amount_cents: row.get(4)?,
                period: row.get(5)?,
                voided_at: row.get(6)?,
            })
        })?
        .collect::<std::result::Result<Vec<_>, _>>()?;
    Ok(rows)
}

pub fn create_settlements(
    conn: &Connection,
    input: &SettlementInput,
) -> Result<Vec<SettlementRow>> {
    if input.allocations.is_empty() {
        return Err(CoreError::Validation(
            "at least one allocation is required".into(),
        ));
    }
    let payment: (i64, i64, String) = conn
        .query_row(
            "SELECT amount_cents,
                    COALESCE((SELECT SUM(amount_cents) FROM settlements
                              WHERE payment_no = ?1 AND voided_at IS NULL), 0),
                    period
             FROM payments WHERE payment_no = ?1 AND voided_at IS NULL",
            params![input.payment_no],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .map_err(|_| CoreError::NotFound(format!("payment {}", input.payment_no)))?;
    let (amount, allocated, period) = payment;
    let unallocated = amount - allocated;
    let mut total: i64 = 0;
    let mut per_document: HashMap<&str, i64> = HashMap::new();
    for allocation in &input.allocations {
        if allocation.amount_cents <= 0 {
            return Err(CoreError::Validation(
                "allocation amount must be > 0".into(),
            ));
        }
        total = total
            .checked_add(allocation.amount_cents)
            .ok_or_else(|| CoreError::Validation("settlement total overflow".into()))?;
        let entry = per_document
            .entry(allocation.document_no.as_str())
            .or_insert(0);
        *entry = entry
            .checked_add(allocation.amount_cents)
            .ok_or_else(|| CoreError::Validation("allocation total overflow".into()))?;
    }
    if total <= 0 {
        return Err(CoreError::Validation("settlement total must be > 0".into()));
    }
    if total > unallocated {
        return Err(CoreError::Conflict(format!(
            "over_allocated: payment has {unallocated} cents unallocated"
        )));
    }
    ensure_period_open(conn, &period)?;

    for (document_no, requested) in &per_document {
        let doc: (String, String, i64, i64) = conn
            .query_row(
                "SELECT doc_date, period, amount_cents - adj_cents,
                        COALESCE((SELECT SUM(amount_cents) FROM settlements
                                  WHERE document_no = ?1 AND voided_at IS NULL), 0)
                 FROM documents WHERE doc_no = ?1 AND status != 'voided'",
                params![document_no],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
            )
            .map_err(|_| CoreError::NotFound(format!("document {document_no}")))?;
        let unsettled = doc.2 - doc.3;
        if *requested > unsettled {
            return Err(CoreError::Conflict(format!(
                "over_allocated: {document_no} has {unsettled} cents unsettled"
            )));
        }
        ensure_period_open(conn, &doc.1)?;
    }

    let settlement_no = next_settlement_no(conn, &period)?;
    let stamp = now();
    let tx = conn.unchecked_transaction()?;
    for (index, allocation) in input.allocations.iter().enumerate() {
        tx.execute(
            "INSERT INTO settlements(settlement_no, settlement_seq, document_no, payment_no,
                amount_cents, settled_at, note, created_at)
             VALUES (?1,?2,?3,?4,?5,?6,?7,?6)",
            params![
                settlement_no,
                (index + 1) as i64,
                allocation.document_no,
                input.payment_no,
                allocation.amount_cents,
                stamp,
                input.note.clone().unwrap_or_default(),
            ],
        )?;
    }
    tx.execute(
        "INSERT INTO audit_events(entity_type, entity_no, action, actor, payload_json, created_at)
         VALUES ('settlement', ?1, 'create', 'owner', ?2, ?3)",
        params![settlement_no, format!("{{\"total\":{total}}}"), stamp],
    )?;
    tx.commit()?;

    Ok(list_settlements(conn)?
        .into_iter()
        .filter(|s| s.settlement_no == settlement_no)
        .collect())
}

pub fn void_settlement(conn: &Connection, settlement_no: &str, seq: i64) -> Result<()> {
    let (payment_period, document_period): (String, String) = conn
        .query_row(
            "SELECT p.period, d.period
             FROM settlements s
             JOIN payments p ON p.payment_no = s.payment_no
             JOIN documents d ON d.doc_no = s.document_no
             WHERE s.settlement_no = ?1 AND s.settlement_seq = ?2 AND s.voided_at IS NULL",
            params![settlement_no, seq],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .map_err(|_| CoreError::NotFound(format!("settlement {settlement_no}/{seq}")))?;
    ensure_period_open(conn, &payment_period)?;
    ensure_period_open(conn, &document_period)?;
    conn.execute(
        "UPDATE settlements SET voided_at = ?1 WHERE settlement_no = ?2 AND settlement_seq = ?3",
        params![now(), settlement_no, seq],
    )?;
    crate::services::documents::audit(conn, "settlement", settlement_no, "void")?;
    Ok(())
}

fn next_payment_no(conn: &Connection, pay_date: &str) -> Result<String> {
    let year = pay_date.get(0..4).unwrap_or("2026");
    let prefix = format!("PAY-{year}-");
    let max_seq: i64 = conn.query_row(
        "SELECT COALESCE(MAX(CAST(substr(payment_no, ?1) AS INTEGER)), 0)
         FROM payments WHERE payment_no LIKE ?2",
        params![(prefix.len() + 1) as i64, format!("{prefix}%")],
        |row| row.get(0),
    )?;
    next_number(
        conn,
        &format!("payment-{year}"),
        "PAY",
        pay_date,
        max_seq + 1,
    )
}

fn next_settlement_no(conn: &Connection, period: &str) -> Result<String> {
    let year = period.get(0..4).unwrap_or("2026");
    let prefix = format!("SET-{year}-");
    let max_seq: i64 = conn.query_row(
        "SELECT COALESCE(MAX(CAST(substr(settlement_no, ?1) AS INTEGER)), 0)
         FROM settlements WHERE settlement_no LIKE ?2",
        params![(prefix.len() + 1) as i64, format!("{prefix}%")],
        |row| row.get(0),
    )?;
    next_number(
        conn,
        &format!("settlement-{year}"),
        "SET",
        period,
        max_seq + 1,
    )
}

fn next_number(
    conn: &Connection,
    seq_name: &str,
    prefix: &str,
    date: &str,
    initial: i64,
) -> Result<String> {
    let stamp = now();
    conn.execute(
        "INSERT INTO number_sequences(seq_name, prefix, next_value, updated_at)
         VALUES (?1, ?2, ?3, ?4)
         ON CONFLICT(seq_name) DO UPDATE SET next_value = MAX(next_value + 1, excluded.next_value), updated_at = excluded.updated_at",
        params![seq_name, prefix, initial, stamp],
    )?;
    let value: i64 = conn.query_row(
        "SELECT next_value FROM number_sequences WHERE seq_name = ?1",
        params![seq_name],
        |row| row.get(0),
    )?;
    let year = date.get(0..4).unwrap_or("2026");
    Ok(format!("{prefix}-{year}-{value:04}"))
}

fn null_if_empty(value: &str) -> Option<String> {
    if value.trim().is_empty() {
        None
    } else {
        Some(value.to_string())
    }
}

/// Unused placeholder to keep the `Value` import for future allocation previews.
#[allow(dead_code)]
fn _value_type(_v: Value) {}

pub fn get_payment(conn: &Connection, payment_no: &str) -> Result<PaymentRow> {
    list_payments(conn)?
        .into_iter()
        .find(|payment| payment.payment_no == payment_no)
        .ok_or_else(|| CoreError::NotFound(format!("payment {payment_no}")))
}

pub fn void_payment(conn: &Connection, payment_no: &str) -> Result<PaymentRow> {
    let payment = get_payment(conn, payment_no)?;
    let active: i64 = conn.query_row(
        "SELECT COUNT(*) FROM settlements WHERE payment_no = ?1 AND voided_at IS NULL",
        params![payment_no],
        |row| row.get(0),
    )?;
    if active > 0 {
        return Err(CoreError::Conflict(format!(
            "payment has {active} active settlements; reverse them first"
        )));
    }
    ensure_period_open(conn, &payment.period)?;
    conn.execute(
        "UPDATE payments SET voided_at = ?1, updated_at = ?1 WHERE payment_no = ?2",
        params![now(), payment_no],
    )?;
    crate::services::documents::audit(conn, "payment", payment_no, "void")?;
    get_payment(conn, payment_no)
}

pub fn allocations(conn: &Connection, payment_no: &str) -> Result<Vec<serde_json::Value>> {
    let mut stmt = conn.prepare(
        "SELECT s.settlement_no, s.settlement_seq, s.document_no, s.amount_cents,
                COALESCE(s.voided_at,''), d.doc_date, d.summary
         FROM settlements s JOIN documents d ON d.doc_no = s.document_no
         WHERE s.payment_no = ?1 ORDER BY s.settlement_no, s.settlement_seq",
    )?;
    let rows = stmt
        .query_map(params![payment_no], |row| {
            Ok(serde_json::json!({
                "settlementNo": row.get::<_, String>(0)?,
                "seq": row.get::<_, i64>(1)?,
                "documentNo": row.get::<_, String>(2)?,
                "amountCents": row.get::<_, i64>(3)?,
                "voidedAt": row.get::<_, String>(4)?,
                "docDate": row.get::<_, String>(5)?,
                "summary": row.get::<_, String>(6)?,
            }))
        })?
        .collect::<std::result::Result<Vec<_>, _>>()?;
    Ok(rows)
}

pub fn candidates(conn: &Connection, payment_no: &str) -> Result<Vec<serde_json::Value>> {
    let payment = get_payment(conn, payment_no)?;
    let target = if payment.direction == "in" {
        "receivable"
    } else {
        "payable"
    };
    let mut stmt = conn.prepare(
        "SELECT doc_no, doc_date, party_no, party_name, project_no, project_name,
                net_cents, unsettled_cents, settlement_status
         FROM v_document_status
         WHERE direction = ?1 AND doc_status != 'voided' AND unsettled_cents > 0
         ORDER BY (party_no = ?2) DESC, (project_no = ?3) DESC, doc_date ASC, unsettled_cents DESC
         LIMIT 100",
    )?;
    let rows = stmt
        .query_map(
            params![target, payment.party_no, payment.project_no],
            |row| {
                Ok(serde_json::json!({
                    "docNo": row.get::<_, String>(0)?,
                    "docDate": row.get::<_, String>(1)?,
                    "partyNo": row.get::<_, Option<String>>(2)?.unwrap_or_default(),
                    "partyName": row.get::<_, String>(3)?,
                    "projectNo": row.get::<_, Option<String>>(4)?.unwrap_or_default(),
                    "projectName": row.get::<_, String>(5)?,
                    "netCents": row.get::<_, i64>(6)?,
                    "unsettledCents": row.get::<_, i64>(7)?,
                    "settlementStatus": row.get::<_, String>(8)?,
                }))
            },
        )?
        .collect::<std::result::Result<Vec<_>, _>>()?;
    Ok(rows)
}

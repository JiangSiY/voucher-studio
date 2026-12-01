use rusqlite::{params, Connection, OptionalExtension};

use crate::models::{CoreError, JournalLine, JournalLink, JournalRow, PeriodRow, Result, TrialRow};

pub fn trial_balance(conn: &Connection, period: &str) -> Result<Vec<TrialRow>> {
    let mut stmt = conn.prepare(
        "SELECT account_code, account_name, opening_debit_cents, opening_credit_cents,
                debit_cents, credit_cents, closing_debit_cents, closing_credit_cents
         FROM v_trial_balance
         WHERE period = ?1
           AND (opening_debit_cents != 0 OR opening_credit_cents != 0
                OR debit_cents != 0 OR credit_cents != 0)
         ORDER BY account_code",
    )?;
    let rows = stmt
        .query_map(params![period], |row| {
            Ok(TrialRow {
                account_code: row.get(0)?,
                account_name: row.get(1)?,
                opening_debit_cents: row.get(2)?,
                opening_credit_cents: row.get(3)?,
                debit_cents: row.get(4)?,
                credit_cents: row.get(5)?,
                closing_debit_cents: row.get(6)?,
                closing_credit_cents: row.get(7)?,
            })
        })?
        .collect::<std::result::Result<Vec<_>, _>>()?;
    Ok(rows)
}

pub fn journals(conn: &Connection, period: &str) -> Result<Vec<JournalRow>> {
    let mut stmt = conn.prepare(
        "SELECT journal_no, voucher_date, period, summary, status
         FROM accounting_vouchers WHERE period = ?1
         ORDER BY voucher_date, journal_no",
    )?;
    let headers = stmt
        .query_map(params![period], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, String>(3)?,
                row.get::<_, String>(4)?,
            ))
        })?
        .collect::<std::result::Result<Vec<_>, _>>()?;

    let mut out = Vec::with_capacity(headers.len());
    for (journal_no, voucher_date, period, summary, status) in headers {
        let mut line_stmt = conn.prepare(
            "SELECT e.account_code, COALESCE(a.name, ''), e.debit_cents, e.credit_cents, e.summary
             FROM gl_entries e LEFT JOIN accounts a ON a.account_code = e.account_code
             WHERE e.journal_no = ?1 ORDER BY e.line_no",
        )?;
        let lines = line_stmt
            .query_map(params![journal_no], |row| {
                Ok(JournalLine {
                    account_code: row.get(0)?,
                    account_name: row.get(1)?,
                    debit_cents: row.get(2)?,
                    credit_cents: row.get(3)?,
                    summary: row.get(4)?,
                })
            })?
            .collect::<std::result::Result<Vec<_>, _>>()?;

        let mut link_stmt =
            conn.prepare("SELECT entity_type, entity_no FROM journal_links WHERE journal_no = ?1")?;
        let links = link_stmt
            .query_map(params![journal_no], |row| {
                Ok(JournalLink {
                    r#type: row.get(0)?,
                    no: row.get(1)?,
                })
            })?
            .collect::<std::result::Result<Vec<_>, _>>()?;

        out.push(JournalRow {
            journal_no,
            voucher_date,
            period,
            summary,
            status,
            lines,
            links,
        });
    }
    Ok(out)
}

pub fn periods(conn: &Connection) -> Result<Vec<PeriodRow>> {
    let mut stmt = conn.prepare(
        "SELECT p.period, p.start_date, p.end_date, p.status,
                COALESCE((SELECT COUNT(*) FROM accounting_vouchers v WHERE v.period = p.period), 0),
                COALESCE((SELECT SUM(e.debit_cents) FROM gl_entries e
                          JOIN accounting_vouchers v ON v.journal_no = e.journal_no
                          WHERE v.period = p.period AND v.status = 'posted'), 0),
                COALESCE((SELECT SUM(e.credit_cents) FROM gl_entries e
                          JOIN accounting_vouchers v ON v.journal_no = e.journal_no
                          WHERE v.period = p.period AND v.status = 'posted'), 0)
         FROM gl_periods p ORDER BY p.period",
    )?;
    let rows = stmt
        .query_map([], |row| {
            let debit: i64 = row.get(5)?;
            let credit: i64 = row.get(6)?;
            Ok(PeriodRow {
                period: row.get(0)?,
                start: row.get(1)?,
                end: row.get(2)?,
                status: row.get(3)?,
                journal_count: row.get(4)?,
                debit_cents: debit,
                credit_cents: credit,
                balanced: debit == credit,
            })
        })?
        .collect::<std::result::Result<Vec<_>, _>>()?;
    Ok(rows)
}

pub fn require_balanced(lines: &[JournalLine]) -> Result<()> {
    let debit: i64 = lines.iter().map(|l| l.debit_cents).sum();
    let credit: i64 = lines.iter().map(|l| l.credit_cents).sum();
    if debit != credit {
        return Err(CoreError::Conflict(format!(
            "unbalanced: debit {debit} != credit {credit}"
        )));
    }
    Ok(())
}

use serde_json::{json, Value};

use crate::models::{JournalInput, OpeningBalanceInput};
use crate::services::documents::{audit, ensure_period_open};
use crate::{now, period_of, validate_date, MAX_AMOUNT_CENTS};

pub fn accounts(conn: &Connection) -> Result<Vec<Value>> {
    let mut stmt = conn.prepare(
        "SELECT account_code, name, account_type, level, COALESCE(parent_code,''), aux_types, is_active
         FROM accounts ORDER BY account_code",
    )?;
    let rows = stmt
        .query_map([], |row| {
            Ok(json!({
                "accountCode": row.get::<_, String>(0)?,
                "name": row.get::<_, String>(1)?,
                "accountType": row.get::<_, String>(2)?,
                "level": row.get::<_, i64>(3)?,
                "parentCode": row.get::<_, String>(4)?,
                "auxTypes": row.get::<_, String>(5)?,
                "isActive": row.get::<_, i64>(6)? == 1,
            }))
        })?
        .collect::<std::result::Result<Vec<_>, _>>()?;
    Ok(rows)
}

pub fn create_account(
    conn: &Connection,
    code: &str,
    name: &str,
    account_type: &str,
    parent_code: Option<&str>,
    aux_types: Option<&str>,
) -> Result<Value> {
    if code.trim().is_empty() || name.trim().is_empty() {
        return Err(crate::models::CoreError::Validation(
            "account code and name are required".into(),
        ));
    }
    conn.execute(
        "INSERT INTO accounts(account_code, name, account_type, level, parent_code, aux_types,
            is_active, created_at)
         VALUES (?1,?2,?3,?4,?5,?6,1,?7)
         ON CONFLICT(account_code) DO UPDATE SET name=excluded.name,
            account_type=excluded.account_type, parent_code=excluded.parent_code,
            aux_types=excluded.aux_types",
        params![
            code,
            name,
            account_type,
            if code.len() >= 4 { 2 } else { 1 },
            parent_code,
            aux_types.unwrap_or(""),
            now()
        ],
    )?;
    audit(conn, "account", code, "upsert")?;
    accounts(conn)?
        .into_iter()
        .find(|row| row.get("accountCode").and_then(Value::as_str) == Some(code))
        .ok_or_else(|| crate::models::CoreError::NotFound(code.to_string()))
}

pub fn journal(conn: &Connection, journal_no: &str) -> Result<Value> {
    let (voucher_date, period, summary, status): (String, String, String, String) = conn
        .query_row(
            "SELECT voucher_date, period, summary, status FROM accounting_vouchers WHERE journal_no = ?1",
            params![journal_no],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
        )
        .map_err(|_| crate::models::CoreError::NotFound(format!("journal {journal_no}")))?;
    let mut line_stmt = conn.prepare(
        "SELECT e.account_code, COALESCE(a.name,''), e.debit_cents, e.credit_cents, e.summary,
                e.aux_type, e.aux_no
         FROM gl_entries e LEFT JOIN accounts a ON a.account_code = e.account_code
         WHERE e.journal_no = ?1 ORDER BY e.line_no",
    )?;
    let lines = line_stmt
        .query_map(params![journal_no], |row| {
            Ok(json!({
                "accountCode": row.get::<_, String>(0)?,
                "accountName": row.get::<_, String>(1)?,
                "debitCents": row.get::<_, i64>(2)?,
                "creditCents": row.get::<_, i64>(3)?,
                "summary": row.get::<_, String>(4)?,
                "auxType": row.get::<_, String>(5)?,
                "auxNo": row.get::<_, String>(6)?,
            }))
        })?
        .collect::<std::result::Result<Vec<_>, _>>()?;
    let mut link_stmt =
        conn.prepare("SELECT entity_type, entity_no FROM journal_links WHERE journal_no = ?1")?;
    let links = link_stmt
        .query_map(params![journal_no], |row| {
            Ok(json!({"type": row.get::<_, String>(0)?, "no": row.get::<_, String>(1)?}))
        })?
        .collect::<std::result::Result<Vec<_>, _>>()?;
    Ok(json!({
        "journalNo": journal_no,
        "voucherDate": voucher_date,
        "period": period,
        "summary": summary,
        "status": status,
        "lines": lines,
        "links": links,
    }))
}

fn validate_link(conn: &Connection, link: &JournalLink) -> Result<()> {
    match link.r#type.as_str() {
        "document" => {
            let status: String = conn
                .query_row(
                    "SELECT status FROM documents WHERE doc_no = ?1",
                    params![link.no],
                    |row| row.get(0),
                )
                .map_err(|_| crate::models::CoreError::NotFound(format!("document {}", link.no)))?;
            if status == "voided" {
                return Err(crate::models::CoreError::Conflict(format!(
                    "document {} is voided and cannot be linked",
                    link.no
                )));
            }
        }
        "payment" => {
            let voided: Option<String> = conn
                .query_row(
                    "SELECT voided_at FROM payments WHERE payment_no = ?1",
                    params![link.no],
                    |row| row.get(0),
                )
                .map_err(|_| crate::models::CoreError::NotFound(format!("payment {}", link.no)))?;
            if voided.is_some() {
                return Err(crate::models::CoreError::Conflict(format!(
                    "payment {} is voided and cannot be linked",
                    link.no
                )));
            }
        }
        other => {
            return Err(crate::models::CoreError::Validation(format!(
                "unsupported journal link type: {other}"
            )))
        }
    }
    Ok(())
}

pub fn create_journal(conn: &Connection, input: &JournalInput) -> Result<Value> {
    if !validate_date(&input.voucher_date) {
        return Err(crate::models::CoreError::Validation(
            "invalid voucher_date (YYYY-MM-DD)".into(),
        ));
    }
    let period = input
        .period
        .clone()
        .unwrap_or_else(|| period_of(&input.voucher_date));
    ensure_period_exists(conn, &period)?;
    ensure_period_open(conn, &period)?;
    if input.lines.is_empty() {
        return Err(crate::models::CoreError::Validation(
            "journal needs at least one line".into(),
        ));
    }
    let mut debit_total = 0i64;
    let mut credit_total = 0i64;
    for line in &input.lines {
        if line.debit_cents < 0
            || line.credit_cents < 0
            || line.debit_cents > MAX_AMOUNT_CENTS
            || line.credit_cents > MAX_AMOUNT_CENTS
        {
            return Err(crate::models::CoreError::Validation(
                "debit/credit must be >= 0 and within the supported maximum".into(),
            ));
        }
        if line.debit_cents > 0 && line.credit_cents > 0 {
            return Err(crate::models::CoreError::Validation(
                "a line cannot have both debit and credit".into(),
            ));
        }
        debit_total += line.debit_cents;
        credit_total += line.credit_cents;
        let active: Option<i64> = conn
            .query_row(
                "SELECT 1 FROM accounts WHERE account_code = ?1 AND is_active = 1",
                params![line.account_code],
                |row| row.get(0),
            )
            .ok();
        if active.is_none() {
            return Err(crate::models::CoreError::Validation(format!(
                "account {} does not exist or is inactive",
                line.account_code
            )));
        }
    }
    if debit_total != credit_total {
        return Err(crate::models::CoreError::Conflict(format!(
            "unbalanced: debit {debit_total} != credit {credit_total}"
        )));
    }
    if let Some(links) = &input.links {
        for link in links {
            validate_link(conn, link)?;
        }
    }
    let journal_no = next_journal_no(conn, &period)?;
    let stamp = now();
    let tx = conn.unchecked_transaction()?;
    tx.execute(
        "INSERT INTO accounting_vouchers(journal_no, voucher_date, period, summary, status, source, created_at, updated_at)
         VALUES (?1,?2,?3,?4,'draft','manual',?5,?5)",
        params![
            journal_no,
            input.voucher_date,
            period,
            input.summary.clone().unwrap_or_default(),
            stamp
        ],
    )?;
    for (index, line) in input.lines.iter().enumerate() {
        tx.execute(
            "INSERT INTO gl_entries(journal_no, line_no, account_code, aux_type, aux_no,
                debit_cents, credit_cents, summary)
             VALUES (?1,?2,?3,?4,?5,?6,?7,?8)",
            params![
                journal_no,
                (index + 1) as i64,
                line.account_code,
                line.aux_type.clone().unwrap_or_default(),
                line.aux_no.clone().unwrap_or_default(),
                line.debit_cents,
                line.credit_cents,
                line.summary.clone().unwrap_or_default()
            ],
        )?;
    }
    if let Some(links) = &input.links {
        for link in links {
            tx.execute(
                "INSERT OR IGNORE INTO journal_links(journal_no, entity_type, entity_no, created_at)
                 VALUES (?1,?2,?3,?4)",
                params![journal_no, link.r#type, link.no, stamp],
            )?;
        }
    }
    tx.execute(
        "INSERT INTO audit_events(entity_type, entity_no, action, actor, payload_json, created_at)
         VALUES ('journal', ?1, 'create', 'owner', '{}', ?2)",
        params![journal_no, stamp],
    )?;
    tx.commit()?;
    journal(conn, &journal_no)
}

pub fn post_journal(conn: &Connection, journal_no: &str) -> Result<Value> {
    let period: String = conn
        .query_row(
            "SELECT period FROM accounting_vouchers WHERE journal_no = ?1 AND status = 'draft'",
            params![journal_no],
            |row| row.get(0),
        )
        .map_err(|_| crate::models::CoreError::Conflict("journal is not draft".into()))?;
    ensure_period_open(conn, &period)?;
    let value = journal(conn, journal_no)?;
    let lines = value
        .get("lines")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let debit: i64 = lines
        .iter()
        .map(|line| line.get("debitCents").and_then(Value::as_i64).unwrap_or(0))
        .sum();
    let credit: i64 = lines
        .iter()
        .map(|line| line.get("creditCents").and_then(Value::as_i64).unwrap_or(0))
        .sum();
    if debit != credit {
        return Err(crate::models::CoreError::Conflict(
            "journal is unbalanced".into(),
        ));
    }
    conn.execute(
        "UPDATE accounting_vouchers SET status = 'posted', updated_at = ?1 WHERE journal_no = ?2",
        params![now(), journal_no],
    )?;
    audit(conn, "journal", journal_no, "post")?;
    journal(conn, journal_no)
}

pub fn void_journal(conn: &Connection, journal_no: &str) -> Result<Value> {
    let period: String = conn
        .query_row(
            "SELECT period FROM accounting_vouchers WHERE journal_no = ?1",
            params![journal_no],
            |row| row.get(0),
        )
        .map_err(|_| crate::models::CoreError::NotFound(format!("journal {journal_no}")))?;
    ensure_period_open(conn, &period)?;
    conn.execute(
        "UPDATE accounting_vouchers SET status = 'voided', updated_at = ?1 WHERE journal_no = ?2",
        params![now(), journal_no],
    )?;
    audit(conn, "journal", journal_no, "void")?;
    journal(conn, journal_no)
}

pub fn import_opening_balances(conn: &Connection, rows: &[OpeningBalanceInput]) -> Result<usize> {
    if rows.is_empty() {
        return Ok(0);
    }
    let period = rows[0].period.clone();
    ensure_period_open(conn, &period)?;
    let tx = conn.unchecked_transaction()?;
    for row in rows {
        if row.account_code.trim().is_empty() {
            continue;
        }
        let exists: Option<i64> = tx
            .query_row(
                "SELECT 1 FROM accounts WHERE account_code = ?1",
                params![row.account_code],
                |r| r.get(0),
            )
            .ok();
        if exists.is_none() {
            return Err(crate::models::CoreError::Validation(format!(
                "account {} does not exist",
                row.account_code
            )));
        }
        tx.execute(
            "INSERT INTO gl_opening_balances(period, account_code, aux_type, aux_no, debit_cents, credit_cents)
             VALUES (?1,?2,?3,?4,?5,?6)
             ON CONFLICT(period, account_code, aux_type, aux_no) DO UPDATE SET
                debit_cents=excluded.debit_cents, credit_cents=excluded.credit_cents",
            params![
                row.period,
                row.account_code,
                row.aux_type.clone().unwrap_or_default(),
                row.aux_no.clone().unwrap_or_default(),
                row.debit_cents,
                row.credit_cents
            ],
        )?;
    }
    tx.execute(
        "INSERT INTO audit_events(entity_type, entity_no, action, actor, payload_json, created_at)
         VALUES ('opening_balance', ?1, 'import', 'owner', ?2, ?3)",
        params![period, format!("{{\"rows\":{}}}", rows.len()), now()],
    )?;
    tx.commit()?;
    Ok(rows.len())
}

pub fn close_period(conn: &Connection, period: &str) -> Result<Value> {
    let status: String = conn
        .query_row(
            "SELECT status FROM gl_periods WHERE period = ?1",
            params![period],
            |row| row.get(0),
        )
        .map_err(|_| crate::models::CoreError::NotFound(format!("period {period}")))?;
    if status == "closed" {
        return Ok(json!({"period": period, "status": "closed", "alreadyClosed": true}));
    }
    let rows = trial_balance(conn, period)?;
    let debit: i64 = rows.iter().map(|row| row.closing_debit_cents).sum();
    let credit: i64 = rows.iter().map(|row| row.closing_credit_cents).sum();
    if debit != credit {
        return Err(crate::models::CoreError::Conflict(format!(
            "unbalanced: closing debit {debit} != credit {credit}"
        )));
    }
    let draft_journals: i64 = conn.query_row(
        "SELECT COUNT(*) FROM accounting_vouchers WHERE period = ?1 AND status = 'draft'",
        params![period],
        |row| row.get(0),
    )?;
    if draft_journals > 0 {
        return Err(crate::models::CoreError::Conflict(format!(
            "{draft_journals} draft journals in {period}"
        )));
    }
    let unallocated: i64 = conn.query_row(
        "SELECT COUNT(*) FROM payments p WHERE p.period = ?1 AND p.voided_at IS NULL
         AND p.amount_cents > COALESCE((SELECT SUM(s.amount_cents) FROM settlements s
             WHERE s.payment_no = p.payment_no AND s.voided_at IS NULL), 0)",
        params![period],
        |row| row.get(0),
    )?;
    if unallocated > 0 {
        return Err(crate::models::CoreError::Conflict(format!(
            "{unallocated} unallocated payments in {period}"
        )));
    }
    let draft_docs: i64 = conn.query_row(
        "SELECT COUNT(*) FROM documents WHERE period = ?1 AND status IN ('draft','reviewed')",
        params![period],
        |row| row.get(0),
    )?;
    if draft_docs > 0 {
        return Err(crate::models::CoreError::Conflict(format!(
            "{draft_docs} draft/reviewed documents in {period}"
        )));
    }
    conn.execute(
        "UPDATE gl_periods SET status = 'closed', closed_at = ?1 WHERE period = ?2",
        params![now(), period],
    )?;
    audit(conn, "period", period, "close")?;
    Ok(json!({"period": period, "status": "closed", "alreadyClosed": false}))
}

pub fn reopen_period(conn: &Connection, period: &str) -> Result<Value> {
    let later_closed: Option<String> = conn
        .query_row(
            "SELECT period FROM gl_periods
             WHERE period > ?1 AND status = 'closed'
             ORDER BY period LIMIT 1",
            params![period],
            |row| row.get(0),
        )
        .optional()?;
    if let Some(later) = later_closed {
        return Err(crate::models::CoreError::Conflict(format!(
            "period {later} is closed; reopen it first"
        )));
    }
    let updated = conn.execute(
        "UPDATE gl_periods SET status = 'open', closed_at = NULL WHERE period = ?1",
        params![period],
    )?;
    if updated == 0 {
        return Err(crate::models::CoreError::NotFound(format!(
            "period {period}"
        )));
    }
    audit(conn, "period", period, "reopen")?;
    Ok(json!({"period": period, "status": "open"}))
}

fn ensure_period_exists(conn: &Connection, period: &str) -> Result<()> {
    let exists: Option<i64> = conn
        .query_row(
            "SELECT 1 FROM gl_periods WHERE period = ?1",
            params![period],
            |row| row.get(0),
        )
        .ok();
    if exists.is_none() {
        conn.execute(
            "INSERT INTO gl_periods(period, start_date, end_date, status, created_at)
             VALUES (?1, ?2, ?3, 'open', ?4)",
            params![
                period,
                format!("{period}-01"),
                format!("{period}-31"),
                now()
            ],
        )?;
    }
    Ok(())
}

fn next_journal_no(conn: &Connection, period: &str) -> Result<String> {
    let prefix = format!("JV-{period}-");
    let max_seq: i64 = conn.query_row(
        "SELECT COALESCE(MAX(CAST(substr(journal_no, ?1) AS INTEGER)), 0)
         FROM accounting_vouchers WHERE journal_no LIKE ?2",
        params![(prefix.len() + 1) as i64, format!("{prefix}%")],
        |row| row.get(0),
    )?;
    Ok(format!("{prefix}{:03}", max_seq + 1))
}

pub fn update_journal(conn: &Connection, journal_no: &str, input: &JournalInput) -> Result<Value> {
    if !validate_date(&input.voucher_date) {
        return Err(crate::models::CoreError::Validation(
            "invalid voucher_date (YYYY-MM-DD)".into(),
        ));
    }
    let (current_period, status): (String, String) = conn
        .query_row(
            "SELECT period, status FROM accounting_vouchers WHERE journal_no = ?1",
            params![journal_no],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .map_err(|_| crate::models::CoreError::NotFound(format!("journal {journal_no}")))?;
    if status != "draft" {
        return Err(crate::models::CoreError::Conflict(
            "only draft journals can be edited".into(),
        ));
    }
    ensure_period_open(conn, &current_period)?;
    let period = input
        .period
        .clone()
        .unwrap_or_else(|| period_of(&input.voucher_date));
    ensure_period_exists(conn, &period)?;
    ensure_period_open(conn, &period)?;
    if input.lines.is_empty() {
        return Err(crate::models::CoreError::Validation(
            "journal needs at least one line".into(),
        ));
    }
    let mut debit_total = 0i64;
    let mut credit_total = 0i64;
    for line in &input.lines {
        if line.debit_cents < 0
            || line.credit_cents < 0
            || line.debit_cents > MAX_AMOUNT_CENTS
            || line.credit_cents > MAX_AMOUNT_CENTS
        {
            return Err(crate::models::CoreError::Validation(
                "debit/credit must be >= 0 and within the supported maximum".into(),
            ));
        }
        if line.debit_cents > 0 && line.credit_cents > 0 {
            return Err(crate::models::CoreError::Validation(
                "a line cannot have both debit and credit".into(),
            ));
        }
        debit_total += line.debit_cents;
        credit_total += line.credit_cents;
        let active: Option<i64> = conn
            .query_row(
                "SELECT 1 FROM accounts WHERE account_code = ?1 AND is_active = 1",
                params![line.account_code],
                |row| row.get(0),
            )
            .ok();
        if active.is_none() {
            return Err(crate::models::CoreError::Validation(format!(
                "account {} does not exist or is inactive",
                line.account_code
            )));
        }
    }
    if debit_total != credit_total {
        return Err(crate::models::CoreError::Conflict(format!(
            "unbalanced: debit {debit_total} != credit {credit_total}"
        )));
    }
    if let Some(links) = &input.links {
        for link in links {
            validate_link(conn, link)?;
        }
    }
    let stamp = now();
    let tx = conn.unchecked_transaction()?;
    tx.execute(
        "UPDATE accounting_vouchers SET voucher_date = ?1, period = ?2, summary = ?3,
            updated_at = ?4 WHERE journal_no = ?5",
        params![
            input.voucher_date,
            period,
            input.summary.clone().unwrap_or_default(),
            stamp,
            journal_no
        ],
    )?;
    tx.execute(
        "DELETE FROM gl_entries WHERE journal_no = ?1",
        params![journal_no],
    )?;
    for (index, line) in input.lines.iter().enumerate() {
        tx.execute(
            "INSERT INTO gl_entries(journal_no, line_no, account_code, aux_type, aux_no,
                debit_cents, credit_cents, summary)
             VALUES (?1,?2,?3,?4,?5,?6,?7,?8)",
            params![
                journal_no,
                (index + 1) as i64,
                line.account_code,
                line.aux_type.clone().unwrap_or_default(),
                line.aux_no.clone().unwrap_or_default(),
                line.debit_cents,
                line.credit_cents,
                line.summary.clone().unwrap_or_default()
            ],
        )?;
    }
    if let Some(links) = &input.links {
        tx.execute(
            "DELETE FROM journal_links WHERE journal_no = ?1",
            params![journal_no],
        )?;
        for link in links {
            tx.execute(
                "INSERT OR IGNORE INTO journal_links(journal_no, entity_type, entity_no, created_at)
                 VALUES (?1,?2,?3,?4)",
                params![journal_no, link.r#type, link.no, stamp],
            )?;
        }
    }
    tx.execute(
        "INSERT INTO audit_events(entity_type, entity_no, action, actor, payload_json, created_at)
         VALUES ('journal', ?1, 'update', 'owner', '{}', ?2)",
        params![journal_no, stamp],
    )?;
    tx.commit()?;
    journal(conn, journal_no)
}

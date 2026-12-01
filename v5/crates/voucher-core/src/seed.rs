use std::path::Path;

use rusqlite::{params, Connection};
use serde_json::Value;

use crate::models::{CoreError, Result};
use crate::{now, period_of};

/// Seed the P1 demo fixtures. Idempotent: does nothing when documents already exist.
pub fn seed_demo(conn: &Connection, fixtures: &Path, include_master: bool) -> Result<bool> {
    let count: i64 = conn.query_row("SELECT COUNT(*) FROM documents", [], |row| row.get(0))?;
    if count > 0 {
        return Ok(false);
    }
    if !fixtures.is_file() {
        log::warn!("fixtures not found: {}", fixtures.display());
        return Ok(false);
    }
    let text = std::fs::read_to_string(fixtures)?;
    let data: Value = serde_json::from_str(&text)?;
    let stamp = now();

    let tx = conn.unchecked_transaction()?;

    // Parties from the fixture, unless real master data is loaded separately.
    if include_master {
        if let Some(parties) = data.get("parties").and_then(Value::as_array) {
            for p in parties {
                insert_party(&tx, p, &stamp)?;
            }
        }
    }
    if let Some(docs) = data.get("documents").and_then(Value::as_array) {
        for d in docs {
            ensure_party(&tx, &s(d, "partyNo"), &s(d, "partyName"), &stamp)?;
            ensure_project(&tx, &s(d, "projectNo"), &s(d, "projectName"), &stamp)?;
        }
    }
    if let Some(payments) = data.get("payments").and_then(Value::as_array) {
        for p in payments {
            ensure_party(&tx, &s(p, "partyNo"), &s(p, "partyName"), &stamp)?;
            ensure_project(&tx, &s(p, "projectNo"), &s(p, "projectName"), &stamp)?;
        }
    }

    // Projects and meters.
    if include_master {
        if let Some(projects) = data.get("projects").and_then(Value::as_array) {
            for p in projects {
                insert_project(&tx, p, &stamp)?;
            }
        }
    }
    if let Some(meters) = data.get("meters").and_then(Value::as_array) {
        for m in meters {
            insert_meter(&tx, m, &stamp)?;
        }
    }

    // Documents and placeholder attachments.
    if let Some(docs) = data.get("documents").and_then(Value::as_array) {
        for d in docs {
            insert_document(&tx, d, &stamp)?;
        }
    }

    // Payments and settlements.
    if let Some(payments) = data.get("payments").and_then(Value::as_array) {
        for p in payments {
            insert_payment(&tx, p, &stamp)?;
        }
    }
    if let Some(settlements) = data.get("settlements").and_then(Value::as_array) {
        for s in settlements {
            insert_settlement(&tx, s, &stamp)?;
        }
    }

    // Accounting: accounts, periods, vouchers, entries, links, opening balances.
    if let Some(trial) = data.get("trialBalance").and_then(Value::as_array) {
        for row in trial {
            insert_account(&tx, &s(row, "accountCode"), &s(row, "accountName"), &stamp)?;
        }
    }
    if let Some(journals) = data.get("journals").and_then(Value::as_array) {
        for j in journals {
            if let Some(lines) = j.get("lines").and_then(Value::as_array) {
                for line in lines {
                    insert_account(
                        &tx,
                        &s(line, "accountCode"),
                        &s(line, "accountName"),
                        &stamp,
                    )?;
                }
            }
        }
    }
    if let Some(periods) = data.get("periods").and_then(Value::as_array) {
        for p in periods {
            tx.execute(
                "INSERT OR IGNORE INTO gl_periods(period, start_date, end_date, status, created_at)
                 VALUES (?1, ?2, ?3, ?4, ?5)",
                params![
                    s(p, "period"),
                    s(p, "start"),
                    s(p, "end"),
                    s(p, "status"),
                    stamp
                ],
            )?;
        }
    }
    if let Some(journals) = data.get("journals").and_then(Value::as_array) {
        for j in journals {
            let journal_no = s(j, "journalNo");
            let period = s(j, "period");
            tx.execute(
                "INSERT OR IGNORE INTO gl_periods(period, start_date, end_date, status, created_at)
                 VALUES (?1, ?2, ?3, 'open', ?4)",
                params![
                    period,
                    format!("{period}-01"),
                    format!("{period}-31"),
                    stamp
                ],
            )?;
            tx.execute(
                "INSERT INTO accounting_vouchers(journal_no, voucher_date, period, summary, status, source, created_at, updated_at)
                 VALUES (?1,?2,?3,?4,?5,'manual',?6,?6)",
                params![
                    journal_no,
                    s(j, "voucherDate"),
                    period,
                    s(j, "summary"),
                    s(j, "status"),
                    stamp
                ],
            )?;
            if let Some(lines) = j.get("lines").and_then(Value::as_array) {
                for (index, line) in lines.iter().enumerate() {
                    tx.execute(
                        "INSERT INTO gl_entries(journal_no, line_no, account_code, debit_cents, credit_cents, summary)
                         VALUES (?1,?2,?3,?4,?5,?6)",
                        params![
                            journal_no,
                            (index + 1) as i64,
                            s(line, "accountCode"),
                            i(line, "debitCents"),
                            i(line, "creditCents"),
                            s(line, "summary")
                        ],
                    )?;
                }
            }
            if let Some(links) = j.get("links").and_then(Value::as_array) {
                for link in links {
                    tx.execute(
                        "INSERT OR IGNORE INTO journal_links(journal_no, entity_type, entity_no, created_at)
                         VALUES (?1,?2,?3,?4)",
                        params![journal_no, s(link, "type"), s(link, "no"), stamp],
                    )?;
                }
            }
        }
    }
    if let Some(trial) = data.get("trialBalance").and_then(Value::as_array) {
        let period = trial
            .first()
            .map(|_| "2026-10".to_string())
            .unwrap_or_else(|| period_of(&crate::today()));
        tx.execute(
            "INSERT OR IGNORE INTO gl_periods(period, start_date, end_date, status, created_at)
             VALUES (?1, ?2, ?3, 'open', ?4)",
            params![
                period,
                format!("{period}-01"),
                format!("{period}-31"),
                stamp
            ],
        )?;
        for row in trial {
            tx.execute(
                "INSERT OR REPLACE INTO gl_opening_balances(period, account_code, aux_type, aux_no, debit_cents, credit_cents)
                 VALUES (?1,?2,'','',?3,?4)",
                params![
                    period,
                    s(row, "accountCode"),
                    i(row, "openingDebitCents"),
                    i(row, "openingCreditCents")
                ],
            )?;
        }
    }

    tx.commit()?;
    Ok(true)
}

fn insert_party(conn: &Connection, p: &Value, stamp: &str) -> Result<()> {
    let party_no = s(p, "partyNo");
    if party_no.is_empty() {
        return Ok(());
    }
    conn.execute(
        "INSERT OR IGNORE INTO parties(party_no, code, name, category_code, tax_no, contact, phone,
            status, created_at, updated_at)
         VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?9)",
        params![
            party_no,
            s(p, "code"),
            s(p, "name"),
            s(p, "category"),
            s(p, "taxNo"),
            s(p, "contact"),
            s(p, "phone"),
            if s(p, "status").is_empty() {
                "active".into()
            } else {
                s(p, "status")
            },
            stamp
        ],
    )?;
    if let Some(roles) = p.get("roles").and_then(Value::as_array) {
        for role in roles {
            if let Some(role) = role.as_str() {
                conn.execute(
                    "INSERT OR IGNORE INTO party_roles(party_no, role, created_at) VALUES (?1,?2,?3)",
                    params![party_no, role, stamp],
                )?;
            }
        }
    }
    Ok(())
}

fn ensure_party(conn: &Connection, party_no: &str, name: &str, stamp: &str) -> Result<()> {
    if party_no.is_empty() {
        return Ok(());
    }
    conn.execute(
        "INSERT OR IGNORE INTO parties(party_no, code, name, category_code, status, created_at, updated_at)
         VALUES (?1, ?1, ?2, '其他', 'active', ?3, ?3)",
        params![party_no, name, stamp],
    )?;
    Ok(())
}

fn insert_project(conn: &Connection, p: &Value, stamp: &str) -> Result<()> {
    let project_no = s(p, "projectNo");
    if project_no.is_empty() {
        return Ok(());
    }
    conn.execute(
        "INSERT INTO projects(project_no, code, name, type, year, contract_amount_cents,
            status, created_at, updated_at)
         VALUES (?1,?2,?3,?4,2026,?5,?6,?7,?7)
         ON CONFLICT(project_no) DO UPDATE SET
            code = excluded.code, name = excluded.name, type = excluded.type,
            contract_amount_cents = excluded.contract_amount_cents,
            status = excluded.status, updated_at = excluded.updated_at",
        params![
            project_no,
            s(p, "code"),
            s(p, "name"),
            s(p, "type"),
            i(p, "contractAmountCents"),
            if s(p, "status").is_empty() {
                "active".into()
            } else {
                s(p, "status")
            },
            stamp
        ],
    )?;
    let customer = s(p, "customer");
    if !customer.is_empty() {
        let party_no: Option<String> = conn
            .query_row(
                "SELECT party_no FROM parties WHERE name = ?1 LIMIT 1",
                params![customer],
                |row| row.get(0),
            )
            .ok();
        if let Some(party_no) = party_no {
            conn.execute(
                "INSERT OR IGNORE INTO project_parties(project_no, party_no, role, created_at)
                 VALUES (?1,?2,'客户',?3)",
                params![project_no, party_no, stamp],
            )?;
        }
    }
    Ok(())
}

fn ensure_project(conn: &Connection, project_no: &str, name: &str, stamp: &str) -> Result<()> {
    if project_no.is_empty() {
        return Ok(());
    }
    conn.execute(
        "INSERT OR IGNORE INTO projects(project_no, code, name, type, year, status, created_at, updated_at)
         VALUES (?1, ?1, ?2, '其他', 2026, 'active', ?3, ?3)",
        params![project_no, name, stamp],
    )?;
    Ok(())
}

fn insert_meter(conn: &Connection, m: &Value, stamp: &str) -> Result<()> {
    let meter_no = s(m, "meterNo");
    if meter_no.is_empty() {
        return Ok(());
    }
    let project_no: Option<String> = conn
        .query_row(
            "SELECT project_no FROM projects WHERE name = ?1 LIMIT 1",
            params![s(m, "projectName")],
            |row| row.get(0),
        )
        .ok();
    conn.execute(
        "INSERT OR IGNORE INTO meters(meter_no, meter_name, project_no, price, ratio, status, created_at, updated_at)
         VALUES (?1,?1,?2,?3,?4,?5,?6,?6)",
        params![
            meter_no,
            project_no,
            f(m, "price"),
            f(m, "ratio"),
            if s(m, "status").is_empty() { "active".into() } else { s(m, "status") },
            stamp
        ],
    )?;
    // P1 demo: one reading per meter, using the prototype's summary values.
    let period = s(m, "lastPeriod");
    if !period.is_empty() {
        conn.execute(
            "INSERT OR IGNORE INTO meter_readings(reading_no, meter_no, period, reading_date,
                prev_reading, curr_reading, price_snapshot, ratio_snapshot, share_ratio, created_at, updated_at)
             VALUES (?1,?2,?3,?4,0,?5,?6,?7,?8,?9,?9)",
            params![
                format!("RD-{period}-{meter_no}"),
                meter_no,
                period,
                format!("{period}-28"),
                f(m, "energyKwh"),
                f(m, "price"),
                f(m, "ratio"),
                f(m, "shareRatio") / 100.0,
                stamp
            ],
        )?;
    }
    Ok(())
}

fn insert_document(conn: &Connection, d: &Value, stamp: &str) -> Result<()> {
    let doc_no = s(d, "docNo");
    if doc_no.is_empty() {
        return Ok(());
    }
    let dest = s(d, "dest");
    conn.execute(
        "INSERT OR IGNORE INTO documents(doc_no, doc_date, period, doc_kind, direction, biz_type, dest,
            party_no, project_no, amount_cents, adj_cents, adj_reason, summary, material_name,
            quantity, unit, ticket_type, invoice_no, invoice_date, status, archive_name, named_at,
            page_count, source, import_batch_no, note, created_at, updated_at)
         VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18,?19,?20,?21,?22,?23,?24,?25,?26,?27,?27)",
        params![
            doc_no,
            s(d, "docDate"),
            s(d, "period"),
            s(d, "docKind"),
            s(d, "direction"),
            s(d, "bizType"),
            if dest.is_empty() { None } else { Some(dest) },
            opt(d, "partyNo"),
            opt(d, "projectNo"),
            i(d, "amountCents"),
            i(d, "adjCents"),
            s(d, "adjReason"),
            s(d, "summary"),
            s(d, "materialName"),
            f(d, "quantity"),
            s(d, "unit"),
            s(d, "ticketType"),
            s(d, "invoiceNo"),
            opt(d, "invoiceDate"),
            s(d, "status"),
            s(d, "archiveName"),
            opt(d, "namedAt"),
            i(d, "pageCount"),
            if s(d, "source").is_empty() { "manual".into() } else { s(d, "source") },
            s(d, "importBatchNo"),
            s(d, "note"),
            stamp
        ],
    )?;
    Ok(())
}

fn insert_payment(conn: &Connection, p: &Value, stamp: &str) -> Result<()> {
    let payment_no = s(p, "paymentNo");
    if payment_no.is_empty() {
        return Ok(());
    }
    conn.execute(
        "INSERT OR IGNORE INTO payments(payment_no, direction, pay_date, period, account, amount_cents,
            party_no, project_no, note, source, created_at, updated_at)
         VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,'manual',?10,?10)",
        params![
            payment_no,
            s(p, "direction"),
            s(p, "payDate"),
            s(p, "period"),
            s(p, "account"),
            i(p, "amountCents"),
            opt(p, "partyNo"),
            opt(p, "projectNo"),
            s(p, "note"),
            stamp
        ],
    )?;
    Ok(())
}

fn insert_settlement(conn: &Connection, row: &Value, _stamp: &str) -> Result<()> {
    let settlement_no = s(row, "settlementNo");
    let document_no = s(row, "documentNo");
    let payment_no = s(row, "paymentNo");
    if settlement_no.is_empty() || document_no.is_empty() || payment_no.is_empty() {
        return Ok(());
    }
    conn.execute(
        "INSERT OR IGNORE INTO settlements(settlement_no, settlement_seq, document_no, payment_no,
            amount_cents, settled_at, note, voided_at, created_at)
         VALUES (?1,?2,?3,?4,?5,?6,'',?7,?6)",
        params![
            settlement_no,
            i(row, "seq"),
            document_no,
            payment_no,
            i(row, "amountCents"),
            format!("{}-15 10:00:00", s(row, "period")),
            opt(row, "voidedAt")
        ],
    )?;
    Ok(())
}

fn insert_account(conn: &Connection, code: &str, name: &str, stamp: &str) -> Result<()> {
    if code.is_empty() {
        return Ok(());
    }
    let account_type = match code.chars().next() {
        Some('1') => "资产",
        Some('2') => "负债",
        Some('3') => "共同",
        Some('4') => "权益",
        Some('5') => "成本",
        Some('6') => "损益",
        _ => "其他",
    };
    conn.execute(
        "INSERT OR IGNORE INTO accounts(account_code, name, account_type, level, is_active, created_at)
         VALUES (?1, ?2, ?3, ?4, 1, ?5)",
        params![code, name, account_type, (code.len() / 2).max(1) as i64, stamp],
    )?;
    Ok(())
}

fn s(value: &Value, key: &str) -> String {
    value
        .get(key)
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string()
}

fn opt(value: &Value, key: &str) -> Option<String> {
    let text = s(value, key);
    if text.trim().is_empty() {
        None
    } else {
        Some(text)
    }
}

fn i(value: &Value, key: &str) -> i64 {
    value
        .get(key)
        .and_then(Value::as_i64)
        .or_else(|| value.get(key).and_then(Value::as_f64).map(|f| f as i64))
        .unwrap_or(0)
}

fn f(value: &Value, key: &str) -> f64 {
    value
        .get(key)
        .and_then(Value::as_f64)
        .or_else(|| value.get(key).and_then(Value::as_i64).map(|v| v as f64))
        .unwrap_or(0.0)
}

/// Ensure a `CoreError` is returned for an empty fixture path.
pub fn fixture_path(base: &Path) -> std::path::PathBuf {
    let candidates = [
        base.join("fixtures/bootstrap.json"),
        base.join("../fixtures/bootstrap.json"),
        base.join("../../fixtures/bootstrap.json"),
    ];
    for candidate in candidates {
        if candidate.is_file() {
            return candidate;
        }
    }
    base.join("fixtures/bootstrap.json")
}

#[allow(dead_code)]
fn _unused(_e: CoreError) {}

/// Seed the 74-party / 63-project master data generated from the v4 archive.
/// Idempotent: existing party/project numbers are kept.
pub fn seed_master(conn: &Connection, fixtures: &Path) -> Result<bool> {
    if !fixtures.is_file() {
        log::warn!("master fixtures not found: {}", fixtures.display());
        return Ok(false);
    }
    let text = std::fs::read_to_string(fixtures)?;
    let data: Value = serde_json::from_str(&text)?;
    let stamp = now();
    let tx = conn.unchecked_transaction()?;

    let mut parties = 0i64;
    if let Some(rows) = data.get("parties").and_then(Value::as_array) {
        for row in rows {
            let code = s(row, "code");
            if code.is_empty() {
                continue;
            }
            let party_no = if s(row, "partyNo").is_empty() {
                format!("PTY-{code}")
            } else {
                s(row, "partyNo")
            };
            let changed = tx.execute(
                "INSERT OR IGNORE INTO parties(party_no, code, name, category_code, short_name,
                    tax_no, address, contact, phone, status, remark, created_at, updated_at)
                 VALUES (?1,?2,?3,?4,?5,?6,?7,?8,'',?9,?10,?11,?11)",
                params![
                    party_no,
                    code,
                    s(row, "name"),
                    s(row, "category"),
                    s(row, "shortName"),
                    s(row, "taxNo"),
                    s(row, "address"),
                    s(row, "contact"),
                    if s(row, "status").is_empty() {
                        "active".into()
                    } else {
                        s(row, "status")
                    },
                    s(row, "remark"),
                    stamp
                ],
            )?;
            if changed > 0 {
                parties += 1;
            }
            if let Some(roles) = row.get("roles").and_then(Value::as_array) {
                for role in roles {
                    if let Some(role) = role.as_str() {
                        tx.execute(
                            "INSERT OR IGNORE INTO party_roles(party_no, role, created_at)
                             VALUES (?1,?2,?3)",
                            params![party_no, role, stamp],
                        )?;
                    }
                }
            }
        }
    }

    let mut projects = 0i64;
    if let Some(rows) = data.get("projects").and_then(Value::as_array) {
        for row in rows {
            let code = s(row, "code");
            if code.is_empty() {
                continue;
            }
            let project_no = if s(row, "projectNo").is_empty() {
                format!("PRJ-{code}")
            } else {
                s(row, "projectNo")
            };
            let changed = tx.execute(
                "INSERT OR IGNORE INTO projects(project_no, code, name, type, year, parent_no,
                    biz_type, sign_date, complete_date, grid_date, contract_no, contract_amount_cents,
                    invest_ratio_bp, pay_terms, address, contact, contact_phone, has_storage, status,
                    remark, created_at, updated_at)
                 VALUES (?1,?2,?3,?4,?5,NULL,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18,?19,?20,?20)",
                params![
                    project_no,
                    code,
                    s(row, "name"),
                    s(row, "type"),
                    i(row, "year"),
                    s(row, "bizType"),
                    opt(row, "signDate"),
                    opt(row, "completeDate"),
                    opt(row, "gridDate"),
                    s(row, "contractNo"),
                    i(row, "contractAmountCents"),
                    i(row, "investRatioBp"),
                    s(row, "payTerms"),
                    s(row, "address"),
                    s(row, "contact"),
                    s(row, "contactPhone"),
                    i(row, "hasStorage"),
                    if s(row, "status").is_empty() { "active".into() } else { s(row, "status") },
                    s(row, "remark"),
                    stamp
                ],
            )?;
            if changed > 0 {
                projects += 1;
            }
        }
        // Parent links after all rows exist.
        for row in rows {
            let parent = s(row, "parentNo");
            if parent.is_empty() {
                continue;
            }
            let project_no = if s(row, "projectNo").is_empty() {
                format!("PRJ-{}", s(row, "code"))
            } else {
                s(row, "projectNo")
            };
            tx.execute(
                "UPDATE projects SET parent_no = ?1 WHERE project_no = ?2",
                params![parent, project_no],
            )?;
        }
    }

    if let Some(rows) = data.get("projectSpecs").and_then(Value::as_array) {
        for row in rows {
            let project_no = s(row, "projectNo");
            if project_no.is_empty() {
                continue;
            }
            tx.execute(
                "INSERT OR IGNORE INTO project_specs(spec_no, project_no, detail, module_spec,
                    module_watt, quantity, note, sort_no, created_at)
                 VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9)",
                params![
                    if s(row, "specNo").is_empty() {
                        format!("PSP-{project_no}-1")
                    } else {
                        s(row, "specNo")
                    },
                    project_no,
                    s(row, "detail"),
                    s(row, "moduleSpec"),
                    i(row, "moduleWatt"),
                    f(row, "quantity"),
                    s(row, "note"),
                    i(row, "sortNo"),
                    stamp
                ],
            )?;
        }
    }

    tx.commit()?;
    log::info!("master seed: {parties} parties, {projects} projects");
    Ok(parties + projects > 0)
}

pub fn master_fixture_path(base: &Path) -> std::path::PathBuf {
    for candidate in [
        base.join("fixtures/master.json"),
        base.join("../fixtures/master.json"),
        base.join("../../fixtures/master.json"),
    ] {
        if candidate.is_file() {
            return candidate;
        }
    }
    base.join("fixtures/master.json")
}

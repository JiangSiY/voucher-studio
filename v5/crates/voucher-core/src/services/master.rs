use rusqlite::{params, Connection, OptionalExtension};

use crate::models::{CoreError, MeterRow, PartyRow, ProjectRow, Result};

pub fn list_parties(conn: &Connection) -> Result<Vec<PartyRow>> {
    let mut stmt = conn.prepare(
        "SELECT p.party_no, p.code, p.name, p.category_code,
                COALESCE((SELECT group_concat(r.role, ',') FROM party_roles r WHERE r.party_no = p.party_no), ''),
                p.tax_no, p.contact, p.phone,
                COALESCE(a.receivable_cents, 0), COALESCE(a.received_cents, 0),
                COALESCE(a.payable_cents, 0), COALESCE(a.paid_cents, 0),
                COALESCE(a.balance_cents, 0), p.status,
                COALESCE((SELECT COUNT(DISTINCT pp.project_no) FROM project_parties pp WHERE pp.party_no = p.party_no), 0)
         FROM parties p
         LEFT JOIN v_unit_arap a ON a.party_no = p.party_no
         ORDER BY p.code",
    )?;
    let rows = stmt
        .query_map([], |row| {
            let roles: String = row.get(4)?;
            Ok(PartyRow {
                party_no: row.get(0)?,
                code: row.get(1)?,
                name: row.get(2)?,
                category: row.get(3)?,
                roles: roles
                    .split(',')
                    .filter(|s| !s.is_empty())
                    .map(str::to_string)
                    .collect(),
                tax_no: row.get(5)?,
                contact: row.get(6)?,
                phone: row.get(7)?,
                receivable_cents: row.get(8)?,
                received_cents: row.get(9)?,
                payable_cents: row.get(10)?,
                paid_cents: row.get(11)?,
                net_cents: row.get(12)?,
                status: row.get(13)?,
                projects: row.get(14)?,
            })
        })?
        .collect::<std::result::Result<Vec<_>, _>>()?;
    Ok(rows)
}

pub fn get_party(conn: &Connection, party_no: &str) -> Result<PartyRow> {
    list_parties(conn)?
        .into_iter()
        .find(|p| p.party_no == party_no)
        .ok_or_else(|| CoreError::NotFound(format!("party {party_no}")))
}

pub fn list_projects(conn: &Connection) -> Result<Vec<ProjectRow>> {
    let mut stmt = conn.prepare(
        "SELECT pr.project_no, pr.code, pr.name, pr.type, pr.year,
                COALESCE((SELECT p.name FROM project_parties pp
                          JOIN parties p ON p.party_no = pp.party_no
                          WHERE pp.project_no = pr.project_no AND pp.role = '客户' LIMIT 1), ''),
                COALESCE((SELECT SUM(ps.module_watt * ps.quantity / 1000.0) FROM project_specs ps
                          WHERE ps.project_no = pr.project_no), 0),
                pr.contract_amount_cents,
                COALESCE(pl.revenue_cents, 0), COALESCE(pl.cost_cents, 0), COALESCE(pl.gross_profit_cents, 0),
                COALESCE(inv.investment_cents, 0),
                CASE WHEN COALESCE(inv.investment_cents, 0) = 0 THEN 0
                     ELSE COALESCE(inv.cash_in_cents, 0) * 1.0 / inv.investment_cents END,
                pr.status
         FROM projects pr
         LEFT JOIN v_project_pl pl ON pl.project_no = pr.project_no
         LEFT JOIN v_project_investment inv ON inv.project_no = pr.project_no
         ORDER BY pr.code",
    )?;
    let rows = stmt
        .query_map([], |row| {
            Ok(ProjectRow {
                project_no: row.get(0)?,
                code: row.get(1)?,
                name: row.get(2)?,
                r#type: row.get(3)?,
                year: row.get(4)?,
                customer: row.get(5)?,
                capacity_kw: row.get(6)?,
                contract_amount_cents: row.get(7)?,
                revenue_cents: row.get(8)?,
                cost_cents: row.get(9)?,
                gross_cents: row.get(10)?,
                investment_cents: row.get(11)?,
                recovery_rate: row.get(12)?,
                status: row.get(13)?,
            })
        })?
        .collect::<std::result::Result<Vec<_>, _>>()?;
    Ok(rows)
}

pub fn get_project(conn: &Connection, project_no: &str) -> Result<ProjectRow> {
    list_projects(conn)?
        .into_iter()
        .find(|p| p.project_no == project_no)
        .ok_or_else(|| CoreError::NotFound(format!("project {project_no}")))
}

pub fn list_meters(conn: &Connection) -> Result<Vec<MeterRow>> {
    let mut stmt = conn.prepare(
        "SELECT m.meter_no, m.meter_name, COALESCE(m.project_no, ''),
                COALESCE((SELECT name FROM projects WHERE project_no = m.project_no), ''),
                m.price, m.ratio,
                COALESCE((SELECT period FROM meter_readings r WHERE r.meter_no = m.meter_no ORDER BY period DESC LIMIT 1), ''),
                COALESCE((SELECT quantity FROM v_meter_billing b WHERE b.meter_no = m.meter_no ORDER BY period DESC LIMIT 1), 0),
                COALESCE((SELECT amount_cents FROM v_meter_billing b WHERE b.meter_no = m.meter_no ORDER BY period DESC LIMIT 1), 0),
                COALESCE((SELECT share_ratio FROM meter_readings r WHERE r.meter_no = m.meter_no ORDER BY period DESC LIMIT 1), 0),
                COALESCE((SELECT difference_cents FROM v_meter_billing b WHERE b.meter_no = m.meter_no ORDER BY period DESC LIMIT 1), 0),
                m.status
         FROM meters m ORDER BY m.meter_no",
    )?;
    let rows = stmt
        .query_map([], |row| {
            Ok(MeterRow {
                meter_no: row.get(0)?,
                meter_name: row.get(1)?,
                project_no: row.get(2)?,
                project_name: row.get(3)?,
                price: row.get(4)?,
                ratio: row.get(5)?,
                last_period: row.get(6)?,
                energy_kwh: row.get(7)?,
                fee_cents: row.get(8)?,
                share_ratio: row.get(9)?,
                variance_cents: row.get(10)?,
                status: row.get(11)?,
            })
        })?
        .collect::<std::result::Result<Vec<_>, _>>()?;
    Ok(rows)
}

pub fn get_meter(conn: &Connection, meter_no: &str) -> Result<MeterRow> {
    list_meters(conn)?
        .into_iter()
        .find(|m| m.meter_no == meter_no)
        .ok_or_else(|| CoreError::NotFound(format!("meter {meter_no}")))
}

pub fn party_exists(conn: &Connection, party_no: &str) -> Result<bool> {
    let found: Option<i64> = conn
        .query_row(
            "SELECT 1 FROM parties WHERE party_no = ?1",
            params![party_no],
            |row| row.get(0),
        )
        .optional()?;
    Ok(found.is_some())
}

use crate::models::{MeterInput, PartyInput, ProjectInput, ReadingInput};
use crate::now;

fn text(value: &Option<String>) -> String {
    value.clone().unwrap_or_default()
}

fn opt_text(value: &Option<String>) -> Option<String> {
    value.as_ref().filter(|s| !s.trim().is_empty()).cloned()
}

pub fn create_party(conn: &Connection, input: &PartyInput) -> Result<PartyRow> {
    let name = text(&input.name);
    let code = text(&input.code);
    if name.trim().is_empty() {
        return Err(CoreError::Validation("party name is required".into()));
    }
    if code.trim().is_empty() {
        return Err(CoreError::Validation("party code is required".into()));
    }
    let party_no = format!("PTY-{code}");
    let stamp = now();
    conn.execute(
        "INSERT INTO parties(party_no, code, name, category_code, short_name, tax_no, address,
            contact, phone, status, remark, created_at, updated_at)
         VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?12)",
        params![
            party_no,
            code,
            name,
            text(&input.category),
            text(&input.short_name),
            text(&input.tax_no),
            text(&input.address),
            text(&input.contact),
            text(&input.phone),
            input.status.clone().unwrap_or_else(|| "active".into()),
            text(&input.remark),
            stamp
        ],
    )?;
    replace_party_roles(conn, &party_no, input.roles.as_deref().unwrap_or(&[]))?;
    crate::services::documents::audit(conn, "party", &party_no, "create")?;
    get_party(conn, &party_no)
}

pub fn update_party(conn: &Connection, party_no: &str, input: &PartyInput) -> Result<PartyRow> {
    let exists: Option<i64> = conn
        .query_row(
            "SELECT 1 FROM parties WHERE party_no = ?1",
            params![party_no],
            |row| row.get(0),
        )
        .optional()?;
    if exists.is_none() {
        return Err(CoreError::NotFound(format!("party {party_no}")));
    }
    let mut sets: Vec<&str> = Vec::new();
    let mut args: Vec<rusqlite::types::Value> = Vec::new();
    macro_rules! set {
        ($field:expr, $value:expr) => {
            if let Some(value) = &$value {
                sets.push(concat!($field, " = ?"));
                args.push(rusqlite::types::Value::Text(value.clone()));
            }
        };
    }
    set!("name", input.name);
    set!("category_code", input.category);
    set!("short_name", input.short_name);
    set!("tax_no", input.tax_no);
    set!("address", input.address);
    set!("contact", input.contact);
    set!("phone", input.phone);
    set!("status", input.status);
    set!("remark", input.remark);
    if !sets.is_empty() {
        sets.push("updated_at = ?");
        args.push(rusqlite::types::Value::Text(now()));
        args.push(rusqlite::types::Value::Text(party_no.to_string()));
        let sql = format!("UPDATE parties SET {} WHERE party_no = ?", sets.join(", "));
        conn.execute(&sql, rusqlite::params_from_iter(args.iter()))?;
    }
    if let Some(roles) = &input.roles {
        replace_party_roles(conn, party_no, roles)?;
    }
    crate::services::documents::audit(conn, "party", party_no, "update")?;
    get_party(conn, party_no)
}

fn replace_party_roles(conn: &Connection, party_no: &str, roles: &[String]) -> Result<()> {
    conn.execute(
        "DELETE FROM party_roles WHERE party_no = ?1",
        params![party_no],
    )?;
    for role in roles {
        let role = role.trim();
        if role.is_empty() {
            continue;
        }
        conn.execute(
            "INSERT OR IGNORE INTO party_roles(party_no, role, created_at) VALUES (?1,?2,?3)",
            params![party_no, role, now()],
        )?;
    }
    Ok(())
}

pub fn create_project(conn: &Connection, input: &ProjectInput) -> Result<ProjectRow> {
    let name = text(&input.name);
    let code = text(&input.code);
    if name.trim().is_empty() {
        return Err(CoreError::Validation("project name is required".into()));
    }
    if code.trim().is_empty() {
        return Err(CoreError::Validation("project code is required".into()));
    }
    let project_no = format!("PRJ-{code}");
    let parent = opt_text(&input.parent_no);
    let stamp = now();
    conn.execute(
        "INSERT INTO projects(project_no, code, name, type, year, parent_no, biz_type, sign_date,
            complete_date, grid_date, contract_no, contract_amount_cents, invest_ratio_bp,
            pay_terms, address, contact, contact_phone, has_storage, status, remark, created_at, updated_at)
         VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18,?19,?20,?21,?21)",
        params![
            project_no,
            code,
            name,
            text(&input.r#type),
            input.year.unwrap_or(2026),
            parent,
            text(&input.biz_type),
            opt_text(&input.sign_date),
            opt_text(&input.complete_date),
            opt_text(&input.grid_date),
            text(&input.contract_no),
            input.contract_amount_cents.unwrap_or(0),
            input.invest_ratio_bp.unwrap_or(10_000),
            text(&input.pay_terms),
            text(&input.address),
            text(&input.contact),
            text(&input.contact_phone),
            input.has_storage.unwrap_or(0),
            input.status.clone().unwrap_or_else(|| "active".into()),
            text(&input.remark),
            stamp
        ],
    )?;
    if let Some(customer) = opt_text(&input.customer_no) {
        conn.execute(
            "INSERT OR IGNORE INTO project_parties(project_no, party_no, role, created_at)
             VALUES (?1,?2,'客户',?3)",
            params![project_no, customer, stamp],
        )?;
    }
    crate::services::documents::audit(conn, "project", &project_no, "create")?;
    get_project(conn, &project_no)
}

pub fn update_project(
    conn: &Connection,
    project_no: &str,
    input: &ProjectInput,
) -> Result<ProjectRow> {
    let exists: Option<i64> = conn
        .query_row(
            "SELECT 1 FROM projects WHERE project_no = ?1",
            params![project_no],
            |row| row.get(0),
        )
        .optional()?;
    if exists.is_none() {
        return Err(CoreError::NotFound(format!("project {project_no}")));
    }
    let mut sets: Vec<&str> = Vec::new();
    let mut args: Vec<rusqlite::types::Value> = Vec::new();
    macro_rules! set_text {
        ($field:expr, $value:expr) => {
            if let Some(value) = &$value {
                sets.push(concat!($field, " = ?"));
                args.push(rusqlite::types::Value::Text(value.clone()));
            }
        };
    }
    set_text!("name", input.name);
    set_text!("type", input.r#type);
    set_text!("biz_type", input.biz_type);
    set_text!("sign_date", input.sign_date);
    set_text!("complete_date", input.complete_date);
    set_text!("grid_date", input.grid_date);
    set_text!("contract_no", input.contract_no);
    set_text!("pay_terms", input.pay_terms);
    set_text!("address", input.address);
    set_text!("contact", input.contact);
    set_text!("contact_phone", input.contact_phone);
    set_text!("status", input.status);
    set_text!("remark", input.remark);
    if let Some(value) = input.year {
        sets.push("year = ?");
        args.push(rusqlite::types::Value::Integer(value));
    }
    if let Some(value) = input.contract_amount_cents {
        sets.push("contract_amount_cents = ?");
        args.push(rusqlite::types::Value::Integer(value));
    }
    if let Some(value) = input.invest_ratio_bp {
        sets.push("invest_ratio_bp = ?");
        args.push(rusqlite::types::Value::Integer(value));
    }
    if let Some(value) = input.has_storage {
        sets.push("has_storage = ?");
        args.push(rusqlite::types::Value::Integer(value));
    }
    if let Some(parent) = &input.parent_no {
        sets.push("parent_no = ?");
        args.push(if parent.trim().is_empty() {
            rusqlite::types::Value::Null
        } else {
            rusqlite::types::Value::Text(parent.clone())
        });
    }
    if !sets.is_empty() {
        sets.push("updated_at = ?");
        args.push(rusqlite::types::Value::Text(now()));
        args.push(rusqlite::types::Value::Text(project_no.to_string()));
        let sql = format!(
            "UPDATE projects SET {} WHERE project_no = ?",
            sets.join(", ")
        );
        conn.execute(&sql, rusqlite::params_from_iter(args.iter()))?;
    }
    if let Some(customer) = opt_text(&input.customer_no) {
        conn.execute(
            "INSERT OR IGNORE INTO project_parties(project_no, party_no, role, created_at)
             VALUES (?1,?2,'客户',?3)",
            params![project_no, customer, now()],
        )?;
    }
    crate::services::documents::audit(conn, "project", project_no, "update")?;
    get_project(conn, project_no)
}

pub fn create_meter(conn: &Connection, input: &MeterInput) -> Result<MeterRow> {
    let name = text(&input.meter_name);
    if name.trim().is_empty() {
        return Err(CoreError::Validation("meter name is required".into()));
    }
    let next: i64 = conn.query_row(
        "SELECT COALESCE(MAX(CAST(substr(meter_no, 5) AS INTEGER)), 0) + 1 FROM meters",
        [],
        |row| row.get(0),
    )?;
    let meter_no = format!("MTR-{next:03}");
    let stamp = now();
    conn.execute(
        "INSERT INTO meters(meter_no, meter_name, project_no, price, ratio, read_cycle,
            install_date, status, note, created_at, updated_at)
         VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?10)",
        params![
            meter_no,
            name,
            opt_text(&input.project_no),
            input.price.unwrap_or(0.0),
            input.ratio.unwrap_or(1.0),
            input.read_cycle.clone().unwrap_or_else(|| "monthly".into()),
            opt_text(&input.install_date),
            input.status.clone().unwrap_or_else(|| "active".into()),
            text(&input.note),
            stamp
        ],
    )?;
    crate::services::documents::audit(conn, "meter", &meter_no, "create")?;
    get_meter(conn, &meter_no)
}

pub fn update_meter(conn: &Connection, meter_no: &str, input: &MeterInput) -> Result<MeterRow> {
    let exists: Option<i64> = conn
        .query_row(
            "SELECT 1 FROM meters WHERE meter_no = ?1",
            params![meter_no],
            |row| row.get(0),
        )
        .optional()?;
    if exists.is_none() {
        return Err(CoreError::NotFound(format!("meter {meter_no}")));
    }
    let mut sets: Vec<&str> = Vec::new();
    let mut args: Vec<rusqlite::types::Value> = Vec::new();
    macro_rules! set_text {
        ($field:expr, $value:expr) => {
            if let Some(value) = &$value {
                sets.push(concat!($field, " = ?"));
                args.push(rusqlite::types::Value::Text(value.clone()));
            }
        };
    }
    set_text!("meter_name", input.meter_name);
    set_text!("read_cycle", input.read_cycle);
    set_text!("install_date", input.install_date);
    set_text!("status", input.status);
    set_text!("note", input.note);
    if let Some(value) = input.price {
        sets.push("price = ?");
        args.push(rusqlite::types::Value::Real(value));
    }
    if let Some(value) = input.ratio {
        sets.push("ratio = ?");
        args.push(rusqlite::types::Value::Real(value));
    }
    if let Some(project) = &input.project_no {
        sets.push("project_no = ?");
        args.push(if project.trim().is_empty() {
            rusqlite::types::Value::Null
        } else {
            rusqlite::types::Value::Text(project.clone())
        });
    }
    if !sets.is_empty() {
        sets.push("updated_at = ?");
        args.push(rusqlite::types::Value::Text(now()));
        args.push(rusqlite::types::Value::Text(meter_no.to_string()));
        let sql = format!("UPDATE meters SET {} WHERE meter_no = ?", sets.join(", "));
        conn.execute(&sql, rusqlite::params_from_iter(args.iter()))?;
    }
    crate::services::documents::audit(conn, "meter", meter_no, "update")?;
    get_meter(conn, meter_no)
}

pub fn list_readings(conn: &Connection, meter_no: &str) -> Result<Vec<serde_json::Value>> {
    let mut stmt = conn.prepare(
        "SELECT reading_no, period, reading_date, prev_reading, curr_reading,
                price_snapshot, ratio_snapshot, share_ratio, document_no, note,
                quantity, amount_cents, share_cents, difference_cents, verification_status
         FROM v_meter_billing WHERE meter_no = ?1 ORDER BY period DESC",
    )?;
    let rows = stmt
        .query_map(params![meter_no], |row| {
            Ok(serde_json::json!({
                "readingNo": row.get::<_, String>(0)?,
                "period": row.get::<_, String>(1)?,
                "readingDate": row.get::<_, String>(2)?,
                "prevReading": row.get::<_, f64>(3)?,
                "currReading": row.get::<_, f64>(4)?,
                "priceSnapshot": row.get::<_, f64>(5)?,
                "ratioSnapshot": row.get::<_, f64>(6)?,
                "shareRatio": row.get::<_, f64>(7)?,
                "documentNo": row.get::<_, Option<String>>(8)?.unwrap_or_default(),
                "note": row.get::<_, String>(9)?,
                "quantity": row.get::<_, f64>(10)?,
                "amountCents": row.get::<_, i64>(11)?,
                "shareCents": row.get::<_, i64>(12)?,
                "differenceCents": row.get::<_, i64>(13)?,
                "verificationStatus": row.get::<_, String>(14)?,
            }))
        })?
        .collect::<std::result::Result<Vec<_>, _>>()?;
    Ok(rows)
}

pub fn create_reading(
    conn: &Connection,
    meter_no: &str,
    input: &ReadingInput,
) -> Result<serde_json::Value> {
    let period = text(&input.period);
    if period.is_empty() {
        return Err(CoreError::Validation("period is required".into()));
    }
    let (price, ratio) = conn
        .query_row(
            "SELECT price, ratio FROM meters WHERE meter_no = ?1 AND status = 'active'",
            params![meter_no],
            |row| Ok((row.get::<_, f64>(0)?, row.get::<_, f64>(1)?)),
        )
        .map_err(|_| CoreError::NotFound(format!("meter {meter_no}")))?;
    let reading_no = format!("RD-{period}-{meter_no}");
    conn.execute(
        "INSERT INTO meter_readings(reading_no, meter_no, period, reading_date, prev_reading,
            curr_reading, price_snapshot, ratio_snapshot, share_ratio, document_no, note, created_at, updated_at)
         VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?12)
         ON CONFLICT(meter_no, period) DO UPDATE SET
            reading_date=excluded.reading_date, prev_reading=excluded.prev_reading,
            curr_reading=excluded.curr_reading, price_snapshot=excluded.price_snapshot,
            ratio_snapshot=excluded.ratio_snapshot, share_ratio=excluded.share_ratio,
            document_no=excluded.document_no, note=excluded.note, updated_at=excluded.updated_at",
        params![
            reading_no,
            meter_no,
            period,
            input.reading_date.clone().unwrap_or_else(|| format!("{period}-28")),
            input.prev_reading.unwrap_or(0.0),
            input.curr_reading.unwrap_or(0.0),
            input.price_snapshot.unwrap_or(price),
            input.ratio_snapshot.unwrap_or(ratio),
            input.share_ratio.unwrap_or(0.0),
            opt_text(&input.document_no),
            text(&input.note),
            now()
        ],
    )?;
    crate::services::documents::audit(conn, "meter_reading", &reading_no, "upsert")?;
    list_readings(conn, meter_no)?
        .into_iter()
        .find(|row| row.get("readingNo").and_then(|v| v.as_str()) == Some(reading_no.as_str()))
        .ok_or_else(|| CoreError::NotFound(reading_no))
}

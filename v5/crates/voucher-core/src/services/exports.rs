use std::fmt::Write as _;

use rusqlite::Connection;

use crate::models::{CoreError, Result};

pub fn export_csv(conn: &Connection, kind: &str) -> Result<(String, String)> {
    let (file, header, rows) = match kind {
        "documents" => (
            "documents.csv".to_string(),
            vec![
                "单据号",
                "日期",
                "期间",
                "页面类型",
                "方向",
                "业务类型",
                "去向",
                "往来",
                "项目",
                "摘要",
                "金额分",
                "调整分",
                "净额分",
                "已核销分",
                "未结分",
                "结算状态",
                "单据状态",
                "发票号",
                "归档名",
            ],
            document_rows(conn)?,
        ),
        "payments" => (
            "payments.csv".to_string(),
            vec![
                "流水号",
                "日期",
                "期间",
                "方向",
                "账户",
                "往来",
                "项目",
                "金额分",
                "已核销分",
                "未核销分",
                "核销状态",
            ],
            payment_rows(conn)?,
        ),
        "trial-balance" => (
            "trial-balance.csv".to_string(),
            vec![
                "期间",
                "科目编码",
                "科目名称",
                "期初借分",
                "期初贷分",
                "本期借分",
                "本期贷分",
                "期末借分",
                "期末贷分",
            ],
            trial_rows(conn)?,
        ),
        "parties" => (
            "parties.csv".to_string(),
            vec![
                "编号",
                "编码",
                "名称",
                "类别",
                "角色",
                "应收分",
                "已收分",
                "应付分",
                "已付分",
                "净额分",
                "状态",
            ],
            party_rows(conn)?,
        ),
        "projects" => (
            "projects.csv".to_string(),
            vec![
                "项目号",
                "编码",
                "名称",
                "类型",
                "合同额分",
                "收入分",
                "成本分",
                "毛利分",
                "状态",
            ],
            project_rows(conn)?,
        ),
        _ => {
            return Err(CoreError::Validation(format!(
                "unsupported export kind {kind}"
            )))
        }
    };
    let mut out = String::from("\u{feff}");
    writeln!(
        out,
        "{}",
        header.iter().map(|v| csv(v)).collect::<Vec<_>>().join(",")
    )
    .ok();
    for row in rows {
        writeln!(
            out,
            "{}",
            row.iter().map(|v| csv(v)).collect::<Vec<_>>().join(",")
        )
        .ok();
    }
    Ok((file, out))
}

fn document_rows(conn: &Connection) -> Result<Vec<Vec<String>>> {
    let mut stmt = conn.prepare(
        "SELECT doc_no, doc_date, period, doc_kind, direction, biz_type, dest, party_name,
                project_name, summary, amount_cents, adj_cents, net_cents, settled_cents,
                unsettled_cents, settlement_status, doc_status, invoice_no, archive_name
         FROM v_document_status ORDER BY doc_date, doc_no",
    )?;
    let rows = stmt
        .query_map([], |row| {
            Ok(vec![
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, String>(3)?,
                row.get::<_, String>(4)?,
                row.get::<_, String>(5)?,
                row.get::<_, Option<String>>(6)?.unwrap_or_default(),
                row.get::<_, String>(7)?,
                row.get::<_, String>(8)?,
                row.get::<_, String>(9)?,
                row.get::<_, i64>(10)?.to_string(),
                row.get::<_, i64>(11)?.to_string(),
                row.get::<_, i64>(12)?.to_string(),
                row.get::<_, i64>(13)?.to_string(),
                row.get::<_, i64>(14)?.to_string(),
                row.get::<_, String>(15)?,
                row.get::<_, String>(16)?,
                row.get::<_, String>(17)?,
                row.get::<_, String>(18)?,
            ])
        })?
        .collect::<std::result::Result<Vec<_>, _>>()?;
    Ok(rows)
}

fn payment_rows(conn: &Connection) -> Result<Vec<Vec<String>>> {
    let mut stmt = conn.prepare(
        "SELECT p.payment_no, p.pay_date, p.period, p.direction, p.account,
                COALESCE(pt.name,''), COALESCE(pr.name,''), p.amount_cents,
                COALESCE((SELECT SUM(s.amount_cents) FROM settlements s
                          WHERE s.payment_no = p.payment_no AND s.voided_at IS NULL), 0)
         FROM payments p
         LEFT JOIN parties pt ON pt.party_no = p.party_no
         LEFT JOIN projects pr ON pr.project_no = p.project_no
         WHERE p.voided_at IS NULL ORDER BY p.pay_date, p.payment_no",
    )?;
    let rows = stmt
        .query_map([], |row| {
            let amount: i64 = row.get(7)?;
            let allocated: i64 = row.get(8)?;
            let unallocated = amount - allocated;
            let status = if unallocated == 0 {
                "已核销"
            } else if allocated > 0 {
                "部分核销"
            } else {
                "未核销"
            };
            Ok(vec![
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, String>(3)?,
                row.get::<_, String>(4)?,
                row.get::<_, String>(5)?,
                row.get::<_, String>(6)?,
                amount.to_string(),
                allocated.to_string(),
                unallocated.to_string(),
                status.to_string(),
            ])
        })?
        .collect::<std::result::Result<Vec<_>, _>>()?;
    Ok(rows)
}

fn trial_rows(conn: &Connection) -> Result<Vec<Vec<String>>> {
    let mut stmt = conn.prepare(
        "SELECT period, account_code, account_name, opening_debit_cents, opening_credit_cents,
                debit_cents, credit_cents, closing_debit_cents, closing_credit_cents
         FROM v_trial_balance
         WHERE opening_debit_cents != 0 OR opening_credit_cents != 0
            OR debit_cents != 0 OR credit_cents != 0
         ORDER BY period, account_code",
    )?;
    let rows = stmt
        .query_map([], |row| {
            Ok(vec![
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, i64>(3)?.to_string(),
                row.get::<_, i64>(4)?.to_string(),
                row.get::<_, i64>(5)?.to_string(),
                row.get::<_, i64>(6)?.to_string(),
                row.get::<_, i64>(7)?.to_string(),
                row.get::<_, i64>(8)?.to_string(),
            ])
        })?
        .collect::<std::result::Result<Vec<_>, _>>()?;
    Ok(rows)
}

fn party_rows(conn: &Connection) -> Result<Vec<Vec<String>>> {
    let mut stmt = conn.prepare(
        "SELECT p.party_no, p.code, p.name, p.category_code,
                COALESCE((SELECT group_concat(role, ',') FROM party_roles r WHERE r.party_no=p.party_no),''),
                COALESCE(a.receivable_cents,0), COALESCE(a.received_cents,0),
                COALESCE(a.payable_cents,0), COALESCE(a.paid_cents,0), p.status
         FROM parties p LEFT JOIN v_unit_arap a ON a.party_no=p.party_no
         ORDER BY p.code",
    )?;
    let rows = stmt
        .query_map([], |row| {
            let recv: i64 = row.get(5)?;
            let pay: i64 = row.get(7)?;
            Ok(vec![
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, String>(3)?,
                row.get::<_, String>(4)?,
                recv.to_string(),
                row.get::<_, i64>(6)?.to_string(),
                pay.to_string(),
                row.get::<_, i64>(8)?.to_string(),
                (recv - pay).to_string(),
                row.get::<_, String>(9)?,
            ])
        })?
        .collect::<std::result::Result<Vec<_>, _>>()?;
    Ok(rows)
}

fn project_rows(conn: &Connection) -> Result<Vec<Vec<String>>> {
    let mut stmt = conn.prepare(
        "SELECT pr.project_no, pr.code, pr.name, pr.type, pr.contract_amount_cents,
                COALESCE(pl.revenue_cents,0), COALESCE(pl.cost_cents,0),
                COALESCE(pl.gross_profit_cents,0), pr.status
         FROM projects pr LEFT JOIN v_project_pl pl ON pl.project_no=pr.project_no
         ORDER BY pr.code",
    )?;
    let rows = stmt
        .query_map([], |row| {
            Ok(vec![
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, String>(3)?,
                row.get::<_, i64>(4)?.to_string(),
                row.get::<_, i64>(5)?.to_string(),
                row.get::<_, i64>(6)?.to_string(),
                row.get::<_, i64>(7)?.to_string(),
                row.get::<_, String>(8)?,
            ])
        })?
        .collect::<std::result::Result<Vec<_>, _>>()?;
    Ok(rows)
}

fn csv(value: &str) -> String {
    if value.contains(',') || value.contains('"') || value.contains('\n') {
        format!("\"{}\"", value.replace('"', "\"\""))
    } else {
        value.to_string()
    }
}

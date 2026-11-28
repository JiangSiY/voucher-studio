//! 收付款（`payments`）：收款（`in`）/ 付款（`out`）录入与核销前置校验。
//!
//! P1 口径：
//! - 金额恒正（整数分）；方向白名单 `in` / `out`；
//! - 未核销余额**派生不落列**：`amount_cents - SUM(settlements.amount_cents)`；
//! - 「核销前必须有单据」：核销台打开前先看有没有可核销单据，一张都没有就拦下来
//!   引导先建单据（要求 5），不要让人对着空列表猜；
//! - 收付款与单据的分配关系全部交给 [`super::settlements`] 落库，本模块不重复算核销。

use chrono::{NaiveDate, SecondsFormat, Utc};
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};

use crate::db::schema::PAYMENT_DIRECTIONS;
use crate::{CoreError, Result};

use super::{documents, new_id, settlements};

/// `payments` 全列。
///
/// `original_no` 放**末尾**：P5-a 才加的列，追加在最后能让既有下标（`id`..`updated_at`）
/// 与升级前的查询保持一一对应，新列只需多取一位。
/// `ledger_seq` 同理（P6），排在 `original_no` 之后。
const PAY_COLS: &str = "id, direction, pay_date, account, amount_cents, party_code, \
                        project_code, voucher_id, note, created_at, updated_at, original_no, \
                        ledger_seq";

/// 一笔收付款。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Payment {
    pub id: String,
    /// `in` 收款 / `out` 付款
    pub direction: String,
    pub pay_date: String,
    pub account: String,
    pub amount_cents: i64,
    pub party_code: String,
    pub project_code: String,
    pub voucher_id: Option<i64>,
    pub note: String,
    pub created_at: String,
    pub updated_at: String,
    /// 台账「4 资金流水」第 1 列「原单号」（P5-a；没填就是 `None`，不存空串）。
    pub original_no: Option<String>,
    /// 台账「4 资金流水」的流水序号（P6；WPS AutoNumber，回填前为 `None`）。
    pub ledger_seq: Option<String>,
}

/// 收付款录入入参。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct PaymentInput {
    pub direction: String,
    pub pay_date: String,
    pub account: String,
    pub amount_cents: i64,
    pub party_code: String,
    pub project_code: String,
    pub voucher_id: Option<i64>,
    pub note: String,
    /// 原单号：`None` = 未填（新建时落 NULL）。改单见 [`update_original_no`]。
    pub original_no: Option<String>,
    /// 台账流水序号：`None` = 不改（新建时落 NULL）；`Some("")` = 清空。见 [`update_ledger_seq`]。
    pub ledger_seq: Option<String>,
}

/// 一笔核销分配（录入收付款时一并核销用）。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct AllocationInput {
    pub document_id: String,
    pub amount_cents: i64,
    pub note: String,
}

/// 收付款 + 已核销/未核销（派生）。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PaymentView {
    pub payment: Payment,
    pub allocated_cents: i64,
    pub available_cents: i64,
}

/// 列表筛选（`direction` / 对方 / 项目 / 条数）。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct PaymentFilter {
    pub direction: Option<String>,
    pub party_code: Option<String>,
    pub project_code: Option<String>,
    /// 按关联凭证过滤（#102；None 表示不过滤）
    pub voucher_id: Option<i64>,
    pub limit: Option<usize>,
}

/// 「录一笔收付款并同时核销」的结果。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PaymentWithSettlements {
    pub payment: Payment,
    pub settlements: Vec<settlements::Settlement>,
}

fn now() -> String {
    Utc::now().to_rfc3339_opts(SecondsFormat::Millis, true)
}

fn row_payment(r: &rusqlite::Row<'_>) -> rusqlite::Result<Payment> {
    Ok(Payment {
        id: r.get(0)?,
        direction: r.get(1)?,
        pay_date: r.get(2)?,
        account: r.get(3)?,
        amount_cents: r.get(4)?,
        party_code: r.get(5)?,
        project_code: r.get(6)?,
        voucher_id: r.get(7)?,
        note: r.get(8)?,
        created_at: r.get(9)?,
        updated_at: r.get(10)?,
        original_no: r.get(11)?,
        ledger_seq: r.get(12)?,
    })
}

fn validate_direction(direction: &str) -> Result<String> {
    let text = direction.trim();
    if PAYMENT_DIRECTIONS.contains(&text) {
        Ok(text.to_string())
    } else {
        Err(CoreError::Invalid(format!(
            "未知的收付款方向「{text}」（可用：in 收款 / out 付款）"
        )))
    }
}

/// 收付款方向 → 可核销的单据方向（收款核应收、付款核应付）。
///
/// 库存单（`stock`）不走收付款核销，这里也不给它映射。
pub fn document_direction(payment_direction: &str) -> Result<&'static str> {
    match validate_direction(payment_direction)?.as_str() {
        "in" => Ok("receivable"),
        _ => Ok("payable"),
    }
}

fn validate_date(value: &str) -> Result<String> {
    let text = value.trim();
    if text.is_empty() {
        return Err(CoreError::RequiredMissing(vec!["收付款日期".to_string()]));
    }
    if NaiveDate::parse_from_str(text, "%Y-%m-%d").is_err() {
        return Err(CoreError::Invalid(format!(
            "收付款日期「{text}」格式应为 YYYY-MM-DD"
        )));
    }
    Ok(text.to_string())
}

/// 「原单号」归一：去首尾空白，空串记 `None`。
///
/// 台账里没填就是空单元格，不是空字符串；统一记 NULL 才能让「没填」只有一种表示。
fn normalize_original_no(value: Option<&str>) -> Option<String> {
    value
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .map(str::to_string)
}

fn validate(input: &PaymentInput) -> Result<Payment> {
    let direction = validate_direction(&input.direction)?;
    let pay_date = validate_date(&input.pay_date)?;
    if input.amount_cents <= 0 {
        return Err(CoreError::Invalid(format!(
            "收付款金额必须为正整数分（收到 {} 分）",
            input.amount_cents
        )));
    }
    let at = now();
    Ok(Payment {
        id: String::new(),
        direction,
        pay_date,
        account: input.account.trim().to_string(),
        amount_cents: input.amount_cents,
        party_code: input.party_code.trim().to_string(),
        project_code: input.project_code.trim().to_string(),
        voucher_id: input.voucher_id,
        note: input.note.trim().to_string(),
        created_at: at.clone(),
        updated_at: at,
        original_no: normalize_original_no(input.original_no.as_deref()),
        ledger_seq: normalize_original_no(input.ledger_seq.as_deref()),
    })
}

/// 唯一索引兜底：一张凭证最多挂一笔收付款（`idx_payments_voucher`）。
fn readable_voucher_conflict(e: rusqlite::Error, voucher_id: Option<i64>) -> CoreError {
    if let rusqlite::Error::SqliteFailure(err, _) = &e {
        if err.code == rusqlite::ErrorCode::ConstraintViolation {
            if let Some(vid) = voucher_id {
                // 787 = SQLITE_CONSTRAINT_FOREIGNKEY：凭证不存在，不能挂在收付款上。
                if err.extended_code == 787 {
                    return CoreError::Invalid(format!(
                        "凭证 {vid} 不存在（收付款的关联凭证必须已存在），请先在凭证页建该凭证"
                    ));
                }
                return CoreError::Invalid(format!(
                    "凭证 {vid} 已挂过一笔收付款（一张凭证最多挂一笔），请先解绑"
                ));
            }
        }
    }
    CoreError::Db(e)
}

pub fn find(conn: &Connection, id: &str) -> Result<Option<Payment>> {
    Ok(conn
        .query_row(
            &format!("SELECT {PAY_COLS} FROM payments WHERE id = ?1"),
            params![id],
            row_payment,
        )
        .optional()?)
}

pub fn get(conn: &Connection, id: &str) -> Result<Payment> {
    find(conn, id)?.ok_or_else(|| CoreError::NotFound(format!("收付款 {id} 不存在")))
}

fn insert(conn: &Connection, input: &PaymentInput) -> Result<Payment> {
    let mut pay = validate(input)?;
    pay.id = new_id("pay");
    conn.execute(
        "INSERT INTO payments
         (id, direction, pay_date, account, amount_cents, party_code, project_code, voucher_id,
          note, created_at, updated_at, original_no, ledger_seq)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?10, ?11, ?12)",
        params![
            pay.id,
            pay.direction,
            pay.pay_date,
            pay.account,
            pay.amount_cents,
            pay.party_code,
            pay.project_code,
            pay.voucher_id,
            pay.note,
            pay.updated_at,
            pay.original_no,
            pay.ledger_seq,
        ],
    )
    .map_err(|e| {
        let error = readable_voucher_conflict(e, pay.voucher_id);
        match error {
            CoreError::Invalid(_) => error,
            CoreError::Db(e) => readable_ledger_seq_conflict(conn, e, pay.ledger_seq.as_deref()),
            other => other,
        }
    })?;
    get(conn, &pay.id)
}

/// 录入一笔收付款（不核销；核销走 [`settlements::settle`] 或 [`create_with_settlements`]）。
pub fn create(conn: &Connection, input: &PaymentInput) -> Result<Payment> {
    insert(conn, input)
}

/// 只改「原单号」（P5-a：存量收付款台账回填）。
///
/// - `None` = 不改（沿用旧值）；`Some("")`/纯空白 = 清空为 NULL；
/// - 金额 / 方向 / 凭证关联**不**走这条路：那是重录，已核销的还得先反核销，
///   放它们从改单入口漏过去等于绕开核销口径。
pub fn update_original_no(
    conn: &Connection,
    id: &str,
    original_no: Option<&str>,
) -> Result<Payment> {
    let old = get(conn, id)?;
    let Some(value) = original_no else {
        return Ok(old);
    };
    conn.execute(
        "UPDATE payments SET original_no = ?1, updated_at = ?2 WHERE id = ?3",
        params![normalize_original_no(Some(value)), now(), id],
    )?;
    get(conn, id)
}

/// 只改「台账流水序号」（P6 对账回填）。
///
/// - `None` = 不改；`Some("")` / 纯空白 = 清空为 NULL；
/// - 撞车（同一台账行被两笔认领）翻成人话，不抛 sqlite 原文。
pub fn update_ledger_seq(conn: &Connection, id: &str, ledger_seq: Option<&str>) -> Result<Payment> {
    let old = get(conn, id)?;
    let Some(value) = ledger_seq else {
        return Ok(old);
    };
    let normalized = normalize_original_no(Some(value));
    conn.execute(
        "UPDATE payments SET ledger_seq = ?1, updated_at = ?2 WHERE id = ?3",
        params![normalized, now(), id],
    )
    .map_err(|e| readable_ledger_seq_conflict(conn, e, normalized.as_deref()))?;
    get(conn, id)
}

/// 台账流水序号撞车兜底：把 `UNIQUE constraint failed: payments.ledger_seq` 翻成人话。
fn readable_ledger_seq_conflict(
    conn: &Connection,
    e: rusqlite::Error,
    requested: Option<&str>,
) -> CoreError {
    let Some(seq) = requested else {
        return CoreError::Db(e);
    };
    if let rusqlite::Error::SqliteFailure(err, Some(message)) = &e {
        if err.code == rusqlite::ErrorCode::ConstraintViolation
            && err.extended_code == 2067
            && message.contains("payments.ledger_seq")
        {
            let holder: Option<String> = conn
                .query_row(
                    "SELECT id FROM payments WHERE ledger_seq = ?1",
                    params![seq],
                    |r| r.get(0),
                )
                .optional()
                .unwrap_or(None);
            let holder = holder.unwrap_or_else(|| "未知".to_string());
            return CoreError::Invalid(format!(
                "台账流水序号 {seq} 已被另一笔收付款认领（收付款 {holder}）；一个台账行只能对一笔"
            ));
        }
    }
    CoreError::Db(e)
}

/// 录入一笔收付款并同时核销（核销台的「保存」路径）。
///
/// 三条拒绝条件都有可直接给用户看的文案：
/// 1. 核销前必须有单据——分配里任何一张单据不存在都直接拒绝，不做半截落库；
/// 2. 本次核销合计不得超过收付款金额（钱没收进来，不能先分配出去）；
/// 3. 单张单据的超额/重复核销由 [`settlements::settle`] 逐条把关。
///
/// 若调用方已在事务里（`conn` 不是 autocommit），本函数不另开事务，随外层一起提交。
pub fn create_with_settlements(
    conn: &Connection,
    input: &PaymentInput,
    allocations: &[AllocationInput],
) -> Result<PaymentWithSettlements> {
    // 入参先校验：金额/方向/日期有任何问题，连事务都不必开。
    let checked = validate(input)?;
    let total: i64 = allocations.iter().map(|a| a.amount_cents).sum();
    if total > checked.amount_cents {
        return Err(CoreError::Invalid(format!(
            "本次核销合计 {total} 分超过收付款金额 {} 分",
            checked.amount_cents
        )));
    }

    let tx = if conn.is_autocommit() {
        Some(conn.unchecked_transaction()?)
    } else {
        None
    };
    let work = |c: &Connection| -> Result<PaymentWithSettlements> {
        let payment = insert(c, input)?;
        let mut list = Vec::with_capacity(allocations.len());
        for allocation in allocations {
            list.push(settlements::settle(
                c,
                &allocation.document_id,
                &payment.id,
                allocation.amount_cents,
                &allocation.note,
            )?);
        }
        Ok(PaymentWithSettlements {
            payment,
            settlements: list,
        })
    };
    let out = match &tx {
        Some(t) => work(t)?,
        None => work(conn)?,
    };
    if let Some(t) = tx {
        t.commit()?;
    }
    Ok(out)
}

/// 一笔收付款已分配出去的核销额合计。
pub fn allocated_cents(conn: &Connection, payment_id: &str) -> Result<i64> {
    let sum: i64 = conn.query_row(
        "SELECT COALESCE(SUM(amount_cents), 0) FROM settlements WHERE payment_id = ?1",
        params![payment_id],
        |r| r.get(0),
    )?;
    Ok(sum)
}

/// 列表（已核销/未核销派生）。
pub fn list(conn: &Connection, filter: &PaymentFilter) -> Result<Vec<PaymentView>> {
    let direction = match filter.direction.as_deref().map(str::trim) {
        None | Some("") => None,
        Some(value) => Some(validate_direction(value)?),
    };
    let party = filter
        .party_code
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let project = filter
        .project_code
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());

    let sql = format!(
        "SELECT {PAY_COLS}, COALESCE(s.allocated_cents, 0)
           FROM payments p
           LEFT JOIN (
                SELECT payment_id, SUM(amount_cents) AS allocated_cents
                  FROM settlements
                 GROUP BY payment_id
           ) s ON s.payment_id = p.id
          WHERE (?1 IS NULL OR p.direction = ?1)
            AND (?2 IS NULL OR p.party_code = ?2)
            AND (?3 IS NULL OR p.project_code = ?3)
            AND (?4 IS NULL OR p.voucher_id = ?4)
          ORDER BY p.pay_date DESC, p.created_at DESC, p.id DESC"
    );
    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt.query_map(params![direction, party, project, filter.voucher_id], |r| {
        let payment = row_payment(r)?;
        // `PAY_COLS` 现在 13 列（P6 末尾加了 `ledger_seq`），派生的 allocated 排在其后。
        let allocated: i64 = r.get(13)?;
        Ok(PaymentView {
            available_cents: payment.amount_cents - allocated,
            payment,
            allocated_cents: allocated,
        })
    })?;
    let mut out = Vec::new();
    for row in rows {
        out.push(row?);
        if filter.limit.is_some_and(|limit| out.len() >= limit) {
            break;
        }
    }
    Ok(out)
}

/// 核销台候选：同方向的未结清单据（未结清 + 待抹零；已结清与多收的都不再推荐）。
///
/// `party_code` / `project_code` 为 `None` 时不按该维度过滤。
pub fn settlement_candidates(
    conn: &Connection,
    payment_direction: &str,
    party_code: Option<&str>,
    project_code: Option<&str>,
) -> Result<Vec<documents::DocumentView>> {
    let doc_direction = document_direction(payment_direction)?;
    documents::list(
        conn,
        &documents::DocumentFilter {
            direction: Some(doc_direction.to_string()),
            party_code: party_code.map(str::to_string),
            project_code: project_code.map(str::to_string),
            status_code: None,
            only_open: true,
            voucher_id: None,
            limit: None,
        },
    )
}

/// 硬校验「核销前必须有单据」：该方向一张可核销单据都没有时给出人话错误。
///
/// 返回候选单据，调用方可以直接渲染核销台，不必再查一次。
pub fn require_documents_before_settle(
    conn: &Connection,
    payment_direction: &str,
) -> Result<Vec<documents::DocumentView>> {
    let doc_direction = document_direction(payment_direction)?;
    let label = if doc_direction == "receivable" {
        "应收"
    } else {
        "应付"
    };
    let candidates = documents::list(
        conn,
        &documents::DocumentFilter {
            direction: Some(doc_direction.to_string()),
            only_open: true,
            ..Default::default()
        },
    )?;
    if candidates.is_empty() {
        return Err(CoreError::Invalid(format!(
            "核销前必须有单据：当前没有可核销的{label}单据，请先建一张{label}单再回来核销"
        )));
    }
    Ok(candidates)
}

//! 单据（`documents`）：应收 / 应付 / 库存三个方向的建、改、查与状态派生。
//!
//! P1 口径（2026-11-26 已拍板，本层是**唯一计算入口**）：
//! - 金额一律整数分；`amount_cents` 恒正，`adj_cents` 可正可负；
//! - 未结余额**派生不落列**：`unsettled = amount_cents - adj_cents - SUM(settlements.amount_cents)`；
//! - 状态按固定顺序判定：`|未结| ≤ 1 分` → 已结清；`未结 < 0` → 多收待处理；
//!   `0 < 未结 ≤ 200 分` → 待抹零；否则 → 未结清（2 元抹零容差 = 200 分）；
//! - `direction` / `biz_type` 白名单与库存 5 子类型在**本层**强制；表上的 CHECK 只是兜底，
//!   业务口径不写进 SQL，也不写进 API 层。
//!
//! 状态判定顺序是刻意的：先看绝对值再看向号，`-1 分`属于「已结清」而不是「多收待处理」；
//! 「待抹零」是**正**余额 ≤ 2 元，负余额一律走「多收待处理」。
//!
//! 调整额（`adj_cents`）是放开核销上限的唯一手段：非 0 时**必须写明原因**（本层强制），
//! 且每次实际改动调整额都往 `logbook.jsonl` 记一条审计（谁/哪张单/旧→新/原因/旧上限→新上限）。

use chrono::{NaiveDate, SecondsFormat, Utc};
use rusqlite::{params, params_from_iter, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

use crate::db::schema::{BIZ_TYPES, DOC_DIRECTIONS, STOCK_SUB_TYPES};
use crate::utils::paths::AppPaths;
use crate::{CoreError, Result};

use super::logbook;
use super::new_id;

/// `documents` 全列（与 [`crate::db::schema::SCHEMA_SETTLE`] 的建表顺序一致）。
///
/// `ledger_no` 放**末尾**：P6 才加的列，追加在最后能让既有下标（`id`..`updated_at`）
/// 与升级前的查询保持一一对应，新列只需多取一位。
const DOC_COLS: &str = "id, direction, biz_type, sub_type, doc_date, due_date, party_code, \
                        project_code, amount_cents, adj_cents, adj_reason, invoice_no, \
                        invoice_date, ticket_type, quantity, unit, material_name, gl_voucher_no, \
                        archive_status, archive_date, archive_location, voucher_id, \
                        source_doc_ref, note, created_at, updated_at, ledger_no";

/// 抹零容差：正余额 ≤ 200 分（2 元）视为待抹零，不必再走收款。
pub const ROUNDING_TOLERANCE_CENTS: i64 = 200;

/// 结清容差：未结余额绝对值 ≤ 1 分即视为已结清（分位以下的浮点/舍入残差）。
pub const SETTLED_TOLERANCE_CENTS: i64 = 1;

/// 批量取单据状态时一次最多接受的凭证数（#110）。
///
/// 超过就**明确报错**、让调用方分批——绝不静默截断：静默截断正是 #110 的成因
/// （数据页第 11 页起的凭证全被当成「无单据」，已结清被标成「—」）。
pub const STATUS_BULK_MAX_VOUCHERS: usize = 1000;

/// 单据状态（`status_code` 是稳定标识，`label` 是给人看的中文）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    /// 已结清（|未结| ≤ 1 分）
    Settled,
    /// 多收待处理（未结 < 0，且绝对值 > 1 分）
    Overpaid,
    /// 待抹零（0 < 未结 ≤ 200 分）
    Rounding,
    /// 未结清（其它）
    Open,
}

impl Status {
    pub fn code(self) -> &'static str {
        match self {
            Status::Settled => "settled",
            Status::Overpaid => "overpaid",
            Status::Rounding => "rounding",
            Status::Open => "open",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Status::Settled => "已结清",
            Status::Overpaid => "多收待处理",
            Status::Rounding => "待抹零",
            Status::Open => "未结清",
        }
    }

    /// 解析 `status_code`（筛选参数用；未知值报错，避免静默返回空列表）。
    pub fn from_code(code: &str) -> Result<Self> {
        match code.trim() {
            "settled" => Ok(Status::Settled),
            "overpaid" => Ok(Status::Overpaid),
            "rounding" => Ok(Status::Rounding),
            "open" => Ok(Status::Open),
            other => Err(CoreError::Invalid(format!(
                "未知的单据状态「{other}」（可用：settled / overpaid / rounding / open）"
            ))),
        }
    }
}

/// 未结余额（派生，不落列）。
pub fn unsettled_cents(amount_cents: i64, adj_cents: i64, settled_cents: i64) -> i64 {
    amount_cents - adj_cents - settled_cents
}

/// 状态判定（唯一口径，见模块注释）。
pub fn classify(amount_cents: i64, adj_cents: i64, settled_cents: i64) -> Status {
    let unsettled = unsettled_cents(amount_cents, adj_cents, settled_cents);
    if unsettled.abs() <= SETTLED_TOLERANCE_CENTS {
        Status::Settled
    } else if unsettled < 0 {
        Status::Overpaid
    } else if unsettled <= ROUNDING_TOLERANCE_CENTS {
        Status::Rounding
    } else {
        Status::Open
    }
}

/// 一张单据（`documents` 行）。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Document {
    pub id: String,
    /// 方向：`receivable` / `payable` / `stock`
    pub direction: String,
    /// 业务类型（8 值白名单）
    pub biz_type: String,
    /// 库存子类型（仅 `direction='stock'`，5 值白名单）
    pub sub_type: Option<String>,
    pub doc_date: String,
    pub due_date: Option<String>,
    pub party_code: String,
    pub project_code: String,
    pub amount_cents: i64,
    pub adj_cents: i64,
    pub adj_reason: String,
    pub invoice_no: String,
    pub invoice_date: Option<String>,
    pub ticket_type: String,
    pub quantity: Option<f64>,
    pub unit: String,
    pub material_name: String,
    pub gl_voucher_no: String,
    pub archive_status: String,
    pub archive_date: Option<String>,
    pub archive_location: String,
    pub voucher_id: Option<i64>,
    pub source_doc_ref: String,
    pub note: String,
    pub created_at: String,
    pub updated_at: String,
    /// 台账「3 单据」单据号（P6 甲案；没回填就是 `None`，不存空串）。
    pub ledger_no: Option<String>,
}

/// 建单 / 改单入参（改单是**整体替换**：未填的字段按空值落库，不做「空 = 不改」）。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct DocumentInput {
    pub direction: String,
    pub biz_type: String,
    pub sub_type: Option<String>,
    pub doc_date: String,
    pub due_date: Option<String>,
    pub party_code: String,
    pub project_code: String,
    pub amount_cents: i64,
    pub adj_cents: i64,
    pub adj_reason: String,
    pub invoice_no: String,
    pub invoice_date: Option<String>,
    pub ticket_type: String,
    pub quantity: Option<f64>,
    pub unit: String,
    pub material_name: String,
    pub gl_voucher_no: String,
    pub archive_status: String,
    pub archive_date: Option<String>,
    pub archive_location: String,
    pub voucher_id: Option<i64>,
    pub source_doc_ref: String,
    pub note: String,
    /// 台账单据号：`None` = 不改（改单时沿用旧值、新建时落 NULL）；
    /// `Some("")` = 清空；其余按去空白后的值写入。走 [`update_ledger_no`] 只改这一列。
    pub ledger_no: Option<String>,
}

/// 单据 + 派生状态（`settled/unsettled/status` 全部现算，不读视图的 CASE）。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DocumentView {
    pub document: Document,
    pub settled_cents: i64,
    pub unsettled_cents: i64,
    /// 中文状态（已结清 / 多收待处理 / 待抹零 / 未结清）
    pub status: String,
    /// 稳定标识（settled / overpaid / rounding / open）
    pub status_code: String,
}

/// 状态摘要（核销、反核销之后返回给调用方直接刷界面）。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DocumentStatus {
    pub document_id: String,
    pub amount_cents: i64,
    pub adj_cents: i64,
    pub settled_cents: i64,
    pub unsettled_cents: i64,
    pub status: String,
    pub status_code: String,
}

/// 列表筛选（业务口径的 `status` 过滤在 Rust 侧做，不进 SQL）。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct DocumentFilter {
    pub direction: Option<String>,
    pub party_code: Option<String>,
    pub project_code: Option<String>,
    /// 稳定状态标识（settled / overpaid / rounding / open）
    pub status_code: Option<String>,
    /// 只看未结清（open + rounding）
    pub only_open: bool,
    /// 按关联凭证过滤（#102：数据页单据状态列按当前页凭证取；None 表示不过滤）
    pub voucher_id: Option<i64>,
    /// 截断条数（在状态过滤之后）
    pub limit: Option<usize>,
}

fn now() -> String {
    Utc::now().to_rfc3339_opts(SecondsFormat::Millis, true)
}

fn yuan(cents: i64) -> String {
    format!("{}.{:02}", cents / 100, (cents % 100).abs())
}

fn row_document(r: &rusqlite::Row<'_>) -> rusqlite::Result<Document> {
    Ok(Document {
        id: r.get(0)?,
        direction: r.get(1)?,
        biz_type: r.get(2)?,
        sub_type: r.get(3)?,
        doc_date: r.get(4)?,
        due_date: r.get(5)?,
        party_code: r.get(6)?,
        project_code: r.get(7)?,
        amount_cents: r.get(8)?,
        adj_cents: r.get(9)?,
        adj_reason: r.get(10)?,
        invoice_no: r.get(11)?,
        invoice_date: r.get(12)?,
        ticket_type: r.get(13)?,
        quantity: r.get(14)?,
        unit: r.get(15)?,
        material_name: r.get(16)?,
        gl_voucher_no: r.get(17)?,
        archive_status: r.get(18)?,
        archive_date: r.get(19)?,
        archive_location: r.get(20)?,
        voucher_id: r.get(21)?,
        source_doc_ref: r.get(22)?,
        note: r.get(23)?,
        created_at: r.get(24)?,
        updated_at: r.get(25)?,
        ledger_no: r.get(26)?,
    })
}

/// 日期校验：必须是 `YYYY-MM-DD`（可解释给用户，不用 SQLite 的宽松日期函数）。
fn validate_date(label: &str, value: &str) -> Result<String> {
    let text = value.trim();
    if text.is_empty() {
        return Err(CoreError::RequiredMissing(vec![label.to_string()]));
    }
    if NaiveDate::parse_from_str(text, "%Y-%m-%d").is_err() {
        return Err(CoreError::Invalid(format!(
            "{label}「{text}」格式应为 YYYY-MM-DD"
        )));
    }
    Ok(text.to_string())
}

/// 选填日期：空串 → `None`；非空必须是 `YYYY-MM-DD`。
fn validate_optional_date(label: &str, value: Option<&str>) -> Result<Option<String>> {
    match value.map(str::trim) {
        None | Some("") => Ok(None),
        Some(text) => Ok(Some(validate_date(label, text)?)),
    }
}

fn validate_direction(direction: &str) -> Result<String> {
    let text = direction.trim();
    if DOC_DIRECTIONS.contains(&text) {
        Ok(text.to_string())
    } else {
        Err(CoreError::Invalid(format!(
            "未知的单据方向「{text}」（可用：receivable / payable / stock）"
        )))
    }
}

fn validate_biz_type(biz_type: &str) -> Result<String> {
    let text = biz_type.trim();
    if BIZ_TYPES.contains(&text) {
        Ok(text.to_string())
    } else {
        Err(CoreError::Invalid(format!(
            "未知的业务类型「{text}」（可用：{}）",
            BIZ_TYPES.join(" / ")
        )))
    }
}

/// 库存子类型：`stock` 必填且 ∈ 5 值白名单；其余方向必须为空。
fn validate_sub_type(direction: &str, sub_type: Option<&str>) -> Result<Option<String>> {
    let text = sub_type.map(str::trim).filter(|s| !s.is_empty());
    match (direction, text) {
        ("stock", None) => Err(CoreError::RequiredMissing(vec![
            "库存子类型（领用出库/采购入库/退货入库/盘亏/盘盈）".to_string(),
        ])),
        ("stock", Some(value)) => {
            if STOCK_SUB_TYPES.contains(&value) {
                Ok(Some(value.to_string()))
            } else {
                Err(CoreError::Invalid(format!(
                    "未知的库存子类型「{value}」（可用：{}）",
                    STOCK_SUB_TYPES.join(" / ")
                )))
            }
        }
        (_, Some(value)) => Err(CoreError::Invalid(format!(
            "只有库存单（direction=stock）才能填子类型，收到「{value}」"
        ))),
        (_, None) => Ok(None),
    }
}

/// 校验并归一化入参（建单与改单共用同一套口径）。
fn validate(input: &DocumentInput) -> Result<Document> {
    let direction = validate_direction(&input.direction)?;
    let biz_type = validate_biz_type(&input.biz_type)?;
    let sub_type = validate_sub_type(&direction, input.sub_type.as_deref())?;
    let doc_date = validate_date("单据日期", &input.doc_date)?;
    let due_date = validate_optional_date("到期日", input.due_date.as_deref())?;
    let invoice_date = validate_optional_date("开票日期", input.invoice_date.as_deref())?;
    let archive_date = validate_optional_date("归档日期", input.archive_date.as_deref())?;

    if input.amount_cents <= 0 {
        return Err(CoreError::Invalid(format!(
            "单据金额必须为正整数分（收到 {} 分）",
            input.amount_cents
        )));
    }
    if input.quantity.is_some_and(|q| q < 0.0) {
        return Err(CoreError::Invalid("数量不能为负".into()));
    }
    if input.adj_cents != 0 && input.adj_reason.trim().is_empty() {
        return Err(CoreError::Invalid(format!(
            "调整额非 0 时必须写明原因（如：实收 1200 多于应收 1000，差额 {} 元）；当前调整额 {} 分（{} 元）",
            yuan(-input.adj_cents),
            input.adj_cents,
            yuan(input.adj_cents)
        )));
    }

    let at = now();
    Ok(Document {
        id: String::new(), // 建单时再取号
        direction,
        biz_type,
        sub_type,
        doc_date,
        due_date,
        party_code: input.party_code.trim().to_string(),
        project_code: input.project_code.trim().to_string(),
        amount_cents: input.amount_cents,
        adj_cents: input.adj_cents,
        adj_reason: input.adj_reason.trim().to_string(),
        invoice_no: input.invoice_no.trim().to_string(),
        invoice_date,
        ticket_type: input.ticket_type.trim().to_string(),
        quantity: input.quantity,
        unit: input.unit.trim().to_string(),
        material_name: input.material_name.trim().to_string(),
        gl_voucher_no: input.gl_voucher_no.trim().to_string(),
        archive_status: input.archive_status.trim().to_string(),
        archive_date,
        archive_location: input.archive_location.trim().to_string(),
        voucher_id: input.voucher_id,
        source_doc_ref: input.source_doc_ref.trim().to_string(),
        note: input.note.trim().to_string(),
        created_at: at.clone(),
        updated_at: at,
        ledger_no: normalize_ledger_no(input.ledger_no.as_deref()),
    })
}

/// 台账单据号归一：只去首尾空白，**保留**「空串 = 显式清空」这一意图。
///
/// - `None`（没传 / 传 null）= 这次改单没碰台账号，[`update`] 会沿用旧值；
/// - `Some("")` / 纯空白 = 调用方要清空，写入时落 NULL（见 [`stored_ledger_no`]）；
/// - 其余 = 去空白后的新号。
///
/// 「空串」与「不传」必须能分辨：都归一成 `None` 的话，界面传 `ledgerNo: ""` 清不掉
/// 已认领的号（误认领之后只能直连库改）。
fn normalize_ledger_no(value: Option<&str>) -> Option<String> {
    value.map(|text| text.trim().to_string())
}

/// 写入数据库的形态：空白（含空串）记 NULL，其余保留。
///
/// 台账里没回填就是空单元格，不是空字符串；统一记 NULL，让「没回填」只有一种表示，
/// 部分唯一索引也才能放过多条未回填的行。
fn stored_ledger_no(value: Option<&str>) -> Option<String> {
    value
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .map(str::to_string)
}

/// 一张单据已核销的金额合计（`settlements` 之和）。
pub fn settled_cents(conn: &Connection, document_id: &str) -> Result<i64> {
    let sum: i64 = conn.query_row(
        "SELECT COALESCE(SUM(amount_cents), 0) FROM settlements WHERE document_id = ?1",
        params![document_id],
        |r| r.get(0),
    )?;
    Ok(sum)
}

pub fn find(conn: &Connection, id: &str) -> Result<Option<Document>> {
    Ok(conn
        .query_row(
            &format!("SELECT {DOC_COLS} FROM documents WHERE id = ?1"),
            params![id],
            row_document,
        )
        .optional()?)
}

pub fn get(conn: &Connection, id: &str) -> Result<Document> {
    find(conn, id)?.ok_or_else(|| CoreError::NotFound(format!("单据 {id} 不存在")))
}

/// 建单。`id` 由服务层取号（`doc-<nanos>-<seq>`），不接受外部传入。
pub fn create(conn: &Connection, input: &DocumentInput) -> Result<Document> {
    let mut doc = validate(input)?;
    doc.id = new_id("doc");
    // 建单时「空串」没有「清空」的含义，按台账口径落 NULL。
    doc.ledger_no = stored_ledger_no(doc.ledger_no.as_deref());
    conn.execute(
        "INSERT INTO documents
         (id, direction, biz_type, sub_type, doc_date, due_date, party_code, project_code,
          amount_cents, adj_cents, adj_reason, invoice_no, invoice_date, ticket_type, quantity,
          unit, material_name, gl_voucher_no, archive_status, archive_date, archive_location,
          voucher_id, source_doc_ref, note, created_at, updated_at, ledger_no)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17,
                 ?18, ?19, ?20, ?21, ?22, ?23, ?24, ?25, ?26, ?27)",
        params![
            doc.id,
            doc.direction,
            doc.biz_type,
            doc.sub_type,
            doc.doc_date,
            doc.due_date,
            doc.party_code,
            doc.project_code,
            doc.amount_cents,
            doc.adj_cents,
            doc.adj_reason,
            doc.invoice_no,
            doc.invoice_date,
            doc.ticket_type,
            doc.quantity,
            doc.unit,
            doc.material_name,
            doc.gl_voucher_no,
            doc.archive_status,
            doc.archive_date,
            doc.archive_location,
            doc.voucher_id,
            doc.source_doc_ref,
            doc.note,
            doc.created_at,
            doc.updated_at,
            doc.ledger_no,
        ],
    )
    .map_err(|e| {
        let error = readable_voucher_conflict(e, doc.voucher_id);
        match error {
            // 凭证冲突已翻成人话，就别再回头看台账编号。
            CoreError::Invalid(_) => error,
            CoreError::Db(e) => readable_ledger_no_conflict(conn, e, doc.ledger_no.as_deref()),
            other => other,
        }
    })?;
    get(conn, &doc.id)
}

/// 唯一索引兜底：一张凭证最多挂一张单据（`idx_documents_voucher`）。
fn readable_voucher_conflict(e: rusqlite::Error, voucher_id: Option<i64>) -> CoreError {
    if let rusqlite::Error::SqliteFailure(err, _) = &e {
        if err.code == rusqlite::ErrorCode::ConstraintViolation {
            if let Some(vid) = voucher_id {
                // 787 = SQLITE_CONSTRAINT_FOREIGNKEY：凭证不存在，不能挂在单据上。
                if err.extended_code == 787 {
                    return CoreError::Invalid(format!(
                        "凭证 {vid} 不存在（单据的关联凭证必须已存在），请先在凭证页建该凭证"
                    ));
                }
                return CoreError::Invalid(format!(
                    "凭证 {vid} 已挂过一张单据（一张凭证最多挂一张单据），请先解绑"
                ));
            }
        }
    }
    CoreError::Db(e)
}

/// 台账单据号撞车兜底（P6）：`documents.ledger_no` 的部分唯一索引报错时翻成人话。
///
/// `UNIQUE constraint failed: documents.ledger_no` 对着用户没有任何意义，
/// 得说清「这个号码已经被谁认领了」——否则只能一条条去翻。
fn readable_ledger_no_conflict(
    conn: &Connection,
    e: rusqlite::Error,
    requested: Option<&str>,
) -> CoreError {
    let Some(no) = requested else {
        return CoreError::Db(e);
    };
    if let rusqlite::Error::SqliteFailure(err, Some(message)) = &e {
        // 2067 = SQLITE_CONSTRAINT_UNIQUE：部分唯一索引报错时消息里带索引列名。
        if err.code == rusqlite::ErrorCode::ConstraintViolation
            && err.extended_code == 2067
            && message.contains("documents.ledger_no")
        {
            let holder: Option<String> = conn
                .query_row(
                    "SELECT id FROM documents WHERE ledger_no = ?1",
                    params![no],
                    |r| r.get(0),
                )
                .optional()
                .unwrap_or(None);
            let holder = holder.unwrap_or_else(|| "未知".to_string());
            return CoreError::Invalid(format!(
                "台账单据号 {no} 已被另一张单据认领（单据 {holder}）；一个台账行只能对一张单据"
            ));
        }
    }
    CoreError::Db(e)
}

/// 改单（整体替换）。两条完整性约束：
/// - 已有核销记录时不允许改方向（核销的收/付语义会错位）；
/// - 改后的「金额 − 调整」（核销上限）不得低于已核销金额（否则存量核销变成超额）。
///
/// 调整额（`adj_cents`）或其原因实际发生变化时，往 `logbook.jsonl` 记一条审计；
/// 其他字段的改动不留痕（单条审计只回答「额度为什么被放开/收回」）。
/// 审计写失败**不回滚已改的单据**（两处存储无法原子合并），只把实情写进运行日志。
pub fn update(
    conn: &Connection,
    paths: &AppPaths,
    id: &str,
    input: &DocumentInput,
) -> Result<Document> {
    let old = get(conn, id)?;
    let mut doc = validate(input)?;
    let settled = settled_cents(conn, id)?;
    if settled > 0 && doc.direction != old.direction {
        return Err(CoreError::Invalid(format!(
            "单据 {id} 已有 {settled} 分核销记录，不能改方向（{} → {}）；请先反核销",
            old.direction, doc.direction
        )));
    }
    if settled > doc.amount_cents - doc.adj_cents {
        return Err(CoreError::Invalid(format!(
            "改后上限（金额 {} 分 − 调整 {} 分）低于已核销 {} 分，请先反核销",
            doc.amount_cents, doc.adj_cents, settled
        )));
    }
    doc.id = old.id.clone();
    doc.created_at = old.created_at.clone();
    // `None` = 这次改单没碰台账编号 → 沿用旧值（整体替换语义下，不能因为调用方没传就清空）；
    // `Some("")` = 调用方显式清空 → 落 NULL。两者必须能分辨，否则界面清不掉误认领的号。
    doc.ledger_no = match doc.ledger_no {
        None => old.ledger_no.clone(),
        Some(text) if text.trim().is_empty() => None,
        Some(text) => Some(text),
    };
    conn.execute(
        "UPDATE documents SET
            direction = ?2, biz_type = ?3, sub_type = ?4, doc_date = ?5, due_date = ?6,
            party_code = ?7, project_code = ?8, amount_cents = ?9, adj_cents = ?10,
            adj_reason = ?11, invoice_no = ?12, invoice_date = ?13, ticket_type = ?14,
            quantity = ?15, unit = ?16, material_name = ?17, gl_voucher_no = ?18,
            archive_status = ?19, archive_date = ?20, archive_location = ?21, voucher_id = ?22,
            source_doc_ref = ?23, note = ?24, updated_at = ?25, ledger_no = ?26
          WHERE id = ?1",
        params![
            doc.id,
            doc.direction,
            doc.biz_type,
            doc.sub_type,
            doc.doc_date,
            doc.due_date,
            doc.party_code,
            doc.project_code,
            doc.amount_cents,
            doc.adj_cents,
            doc.adj_reason,
            doc.invoice_no,
            doc.invoice_date,
            doc.ticket_type,
            doc.quantity,
            doc.unit,
            doc.material_name,
            doc.gl_voucher_no,
            doc.archive_status,
            doc.archive_date,
            doc.archive_location,
            doc.voucher_id,
            doc.source_doc_ref,
            doc.note,
            doc.updated_at,
            doc.ledger_no,
        ],
    )
    .map_err(|e| {
        let error = readable_voucher_conflict(e, doc.voucher_id);
        match error {
            CoreError::Invalid(_) => error,
            CoreError::Db(e) => readable_ledger_no_conflict(conn, e, doc.ledger_no.as_deref()),
            other => other,
        }
    })?;
    let updated = get(conn, id)?;
    audit_adj_change(paths, &old, &updated);
    Ok(updated)
}

/// 调整额与其原因变化时写一条 `logbook` 审计（`kind="document"`）。
///
/// 只在真的变了才写：其他字段的改动不留痕，审计只回答「核销上限为什么被放开/收回」。
/// 写失败**不回滚**（两处存储无法原子合并），只把实情写进运行日志。
fn audit_adj_change(paths: &AppPaths, old: &Document, updated: &Document) {
    if updated.adj_cents == old.adj_cents && updated.adj_reason == old.adj_reason {
        return;
    }
    let message = format!(
        "调整额变更 {}（{}）：调整 {} 分（{} 元，原因「{}」）→ {} 分（{} 元，原因「{}」）；\
         核销上限 {} 分（{} 元）→ {} 分（{} 元）",
        updated.id,
        updated.direction,
        old.adj_cents,
        yuan(old.adj_cents),
        old.adj_reason,
        updated.adj_cents,
        yuan(updated.adj_cents),
        updated.adj_reason,
        old.amount_cents - old.adj_cents,
        yuan(old.amount_cents - old.adj_cents),
        updated.amount_cents - updated.adj_cents,
        yuan(updated.amount_cents - updated.adj_cents)
    );
    if let Err(e) = logbook::record(paths, "document", "info", &message) {
        log::error!("调整额审计写入失败：{message}；{e}");
    }
}

/// 只改调整额与其原因（挂账 #105 的窄入口）。
///
/// 存在的理由：前端核销台原来靠「整份 `DocumentInput` 回传 `document_update`」保存调整额，
/// 一旦 `documents` 加列而前端忘同步，保存调整额就会把新列写空。这里**只认两个字段**，
/// 其余列一个都不读、不写——加列不再影响这条路径。
///
/// 校验与 [`update`] 同源：`adj_cents != 0` 必须写原因；调整后的核销上限
/// （`amount_cents - adj_cents`）不得低于已核销金额，否则存量核销会变成「超额」。
pub fn update_ledger_no(conn: &Connection, id: &str, ledger_no: Option<&str>) -> Result<Document> {
    let old = get(conn, id)?;
    // `None` = 不改（沿用旧值）；`Some("")` / 纯空白 = 清空为 NULL。
    let Some(value) = ledger_no else {
        return Ok(old);
    };
    let normalized = stored_ledger_no(Some(value));
    conn.execute(
        "UPDATE documents SET ledger_no = ?1, updated_at = ?2 WHERE id = ?3",
        params![normalized, now(), id],
    )
    .map_err(|e| readable_ledger_no_conflict(conn, e, normalized.as_deref()))?;
    get(conn, id)
}

pub fn update_adj(
    conn: &Connection,
    paths: &AppPaths,
    id: &str,
    adj_cents: i64,
    adj_reason: &str,
) -> Result<Document> {
    let old = get(conn, id)?;
    let reason = adj_reason.trim();
    if adj_cents != 0 && reason.is_empty() {
        return Err(CoreError::Invalid(format!(
            "调整额非 0 时必须写明原因（如：实收 1200 多于应收 1000，差额 {} 元）；当前调整额 {} 分（{} 元）",
            yuan(-adj_cents),
            adj_cents,
            yuan(adj_cents)
        )));
    }
    let settled = settled_cents(conn, id)?;
    if settled > old.amount_cents - adj_cents {
        return Err(CoreError::Invalid(format!(
            "调整后上限（金额 {} 分 − 调整 {} 分 = {} 分）低于已核销 {} 分，请先反核销",
            old.amount_cents,
            adj_cents,
            old.amount_cents - adj_cents,
            settled
        )));
    }
    conn.execute(
        "UPDATE documents SET adj_cents = ?2, adj_reason = ?3, updated_at = ?4 WHERE id = ?1",
        params![id, adj_cents, reason, now()],
    )?;
    let updated = get(conn, id)?;
    audit_adj_change(paths, &old, &updated);
    Ok(updated)
}

/// 列表：SQL 只做方向/对方/项目过滤，状态口径在 Rust 侧算完再筛。
///
/// **只为「浏览单据」而用**：结果是整表分页（`limit`），不是按凭证取状态——
/// 按凭证查状态请用 [`status_by_vouchers`]（批量，一次 `IN` 查询，无 500 条截断问题）；
/// 命令层同名入口是 `document_status_bulk`。拿 `list(limit=500)` 再在内存里按
/// `voucher_id` 建索引，凭证超过 500 张时尾页会静默错标（挂账 #110 的成因）。
pub fn list(conn: &Connection, filter: &DocumentFilter) -> Result<Vec<DocumentView>> {
    let direction = match filter.direction.as_deref().map(str::trim) {
        None | Some("") => None,
        Some(value) => Some(validate_direction(value)?),
    };
    let status = match filter.status_code.as_deref().map(str::trim) {
        None | Some("") => None,
        Some(value) => Some(Status::from_code(value)?),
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
        "SELECT {DOC_COLS}, COALESCE(s.settled_cents, 0)
           FROM documents d
           LEFT JOIN (
                SELECT document_id, SUM(amount_cents) AS settled_cents
                  FROM settlements
                 GROUP BY document_id
           ) s ON s.document_id = d.id
          WHERE (?1 IS NULL OR d.direction = ?1)
            AND (?2 IS NULL OR d.party_code = ?2)
            AND (?3 IS NULL OR d.project_code = ?3)
            AND (?4 IS NULL OR d.voucher_id = ?4)
          ORDER BY d.doc_date DESC, d.created_at DESC, d.id DESC"
    );
    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt.query_map(params![direction, party, project, filter.voucher_id], |r| {
        let doc = row_document(r)?;
        // `DOC_COLS` 现在 27 列（P6 末尾加了 `ledger_no`），派生的 settled 排在其后。
        let settled: i64 = r.get(27)?;
        Ok((doc, settled))
    })?;

    let mut out = Vec::new();
    for row in rows {
        let (doc, settled) = row?;
        let view = view_of(doc, settled);
        if let Some(want) = status {
            if view.status_code != want.code() {
                continue;
            }
        }
        if filter.only_open && !matches!(view.status_code.as_str(), "open" | "rounding") {
            continue;
        }
        out.push(view);
        if filter.limit.is_some_and(|limit| out.len() >= limit) {
            break;
        }
    }
    Ok(out)
}

fn view_of(doc: Document, settled: i64) -> DocumentView {
    let status = classify(doc.amount_cents, doc.adj_cents, settled);
    DocumentView {
        unsettled_cents: unsettled_cents(doc.amount_cents, doc.adj_cents, settled),
        document: doc,
        settled_cents: settled,
        status: status.label().to_string(),
        status_code: status.code().to_string(),
    }
}

/// 单张单据的派生状态。
pub fn status(conn: &Connection, id: &str) -> Result<DocumentStatus> {
    let doc = get(conn, id)?;
    let settled = settled_cents(conn, id)?;
    let kind = classify(doc.amount_cents, doc.adj_cents, settled);
    Ok(DocumentStatus {
        document_id: doc.id,
        amount_cents: doc.amount_cents,
        adj_cents: doc.adj_cents,
        settled_cents: settled,
        unsettled_cents: unsettled_cents(doc.amount_cents, doc.adj_cents, settled),
        status: kind.label().to_string(),
        status_code: kind.code().to_string(),
    })
}

/// 按凭证 id **批量**取单据状态：一次查询，按 `voucher_id` 建映射（#110）。
///
/// 数据页只显示当前页的凭证，逐张调 [`status`] 是 N+1；而「拉全表前 500 行再在内存里筛」
/// 会在提示单超过 500 张后静默错标（#110）。这条入口一次 `IN (…)` 查完，缺的凭证由调用方
/// 从返回 map 里查不到得知（= 该凭证没有挂单据），**不是**「未查到」。
///
/// - 空入参返回空 map，**不发 SQL**；
/// - 入参超过 [`STATUS_BULK_MAX_VOUCHERS`] 直接报错（不静默截断），请分批；
/// - 重复的凭证 id 只查一次，映射里仍是唯一键。
pub fn status_by_vouchers(
    conn: &Connection,
    voucher_ids: &[i64],
) -> Result<HashMap<i64, DocumentStatus>> {
    let mut unique: Vec<i64> = Vec::with_capacity(voucher_ids.len());
    for &id in voucher_ids {
        if !unique.contains(&id) {
            unique.push(id);
        }
    }
    if unique.is_empty() {
        return Ok(HashMap::new());
    }
    if unique.len() > STATUS_BULK_MAX_VOUCHERS {
        return Err(CoreError::Invalid(format!(
            "一次最多查询 {STATUS_BULK_MAX_VOUCHERS} 张凭证的单据状态，本次传入 {} 张；\
             请分批调用（静默截断会把后面的凭证误标成「无单据」）",
            unique.len()
        )));
    }

    let placeholders = (1..=unique.len())
        .map(|i| format!("?{i}"))
        .collect::<Vec<_>>()
        .join(", ");
    let sql = format!(
        "SELECT d.voucher_id, d.id, d.amount_cents, d.adj_cents, \
                COALESCE((SELECT SUM(s.amount_cents) FROM settlements s \
                          WHERE s.document_id = d.id), 0) \
         FROM documents d WHERE d.voucher_id IN ({placeholders})"
    );
    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt.query_map(params_from_iter(unique.iter()), |r| {
        Ok((
            r.get::<_, i64>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, i64>(2)?,
            r.get::<_, i64>(3)?,
            r.get::<_, i64>(4)?,
        ))
    })?;

    let mut out: HashMap<i64, DocumentStatus> = HashMap::with_capacity(unique.len());
    for row in rows {
        let (voucher_id, document_id, amount_cents, adj_cents, settled) = row?;
        let kind = classify(amount_cents, adj_cents, settled);
        out.insert(
            voucher_id,
            DocumentStatus {
                document_id,
                amount_cents,
                adj_cents,
                settled_cents: settled,
                unsettled_cents: unsettled_cents(amount_cents, adj_cents, settled),
                status: kind.label().to_string(),
                status_code: kind.code().to_string(),
            },
        );
    }
    Ok(out)
}

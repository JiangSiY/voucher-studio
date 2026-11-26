//! 核销（`settlements`）：单据 × 收付款的多对多分配、反核销与超额校验。
//!
//! P1 口径（2026-11-26 已拍板）：
//! - 核销金额恒正（整数分）；`UNIQUE(document_id, payment_id)` 防重复分配；
//! - 超额校验：`SUM(本期之前已核销) + 本次 ≤ amount_cents - adj_cents`，
//!   拒绝时必须**报出可核销余额**（＝上限 − 已核销，下限 0），让人知道还差多少；
//! - 款项侧限额：同一笔收付款的核销合计不得超过它自己的金额（`payments.amount_cents`），
//!   超出报「该笔收款/付款剩余可核销 X 分（Y 元）」；两道校验顺序**固定「先单据侧、后款项侧」**；
//! - 反核销 = **硬删** `settlements` 行 + `logbook` 记一条审计（谁/哪张单据/哪笔收付款/多少分/原因），
//!   删完返回单据的最新派生状态（部分撤销后应回到「未结清」）；
//! - 状态与未结余额一律由 [`super::documents`] 现算，本模块不另建口径。
//!
//! 注：`adj_cents` 可正可负，正负由业务决定（不与收/付方向绑定）；未结 =
//! `金额 − 调整 − 已核销`，核销上限必须与同一口径同向，取 `金额 − 调整`，
//! 剩余可核销 = max(0, 上限 − 已核销合计)。若上限改取 `金额 + 调整`，
//! `adj_cents != 0` 时两者符号相反，会放过超额核销、把单据推成「多收待处理」。

use chrono::{SecondsFormat, Utc};
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};

use crate::utils::paths::AppPaths;
use crate::{CoreError, Result};

use super::documents::{self, DocumentStatus};
use super::{logbook, new_id, payments};

/// `settlements` 全列。
const SETTLE_COLS: &str = "id, document_id, payment_id, amount_cents, settled_at, note";

/// 一条核销分配。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Settlement {
    pub id: String,
    pub document_id: String,
    pub payment_id: String,
    pub amount_cents: i64,
    pub settled_at: String,
    pub note: String,
}

fn now() -> String {
    Utc::now().to_rfc3339_opts(SecondsFormat::Millis, true)
}

fn yuan(cents: i64) -> String {
    format!("{}.{:02}", cents / 100, (cents % 100).abs())
}

fn row_settlement(r: &rusqlite::Row<'_>) -> rusqlite::Result<Settlement> {
    Ok(Settlement {
        id: r.get(0)?,
        document_id: r.get(1)?,
        payment_id: r.get(2)?,
        amount_cents: r.get(3)?,
        settled_at: r.get(4)?,
        note: r.get(5)?,
    })
}

/// 一张单据当前还能核销多少（整数分，下限 0）。
///
/// 上限取 `amount_cents - adj_cents`（与未结余额同向，见模块注释）。
pub fn settleable_cents(conn: &Connection, document_id: &str) -> Result<i64> {
    let doc = documents::get(conn, document_id)?;
    let settled = documents::settled_cents(conn, document_id)?;
    Ok((doc.amount_cents - doc.adj_cents - settled).max(0))
}

/// 一笔收付款当前还能再分配多少（整数分，下限 0）。
///
/// 款项侧上限＝该笔收付款的 `amount_cents`（收/付对称，不按方向分支）：
/// 同一笔收款 600 元分给 A 600 后，给 B 只剩 0，不能再分——否则核销台逐笔调用
/// 就能把一笔款「超分配」（挂账 #100）。撤销核销是硬删，额度随之自动恢复。
pub fn payment_settleable_cents(conn: &Connection, payment_id: &str) -> Result<i64> {
    let payment = payments::get(conn, payment_id)?;
    let allocated = payments::allocated_cents(conn, payment_id)?;
    Ok((payment.amount_cents - allocated).max(0))
}

pub fn find(conn: &Connection, id: &str) -> Result<Option<Settlement>> {
    Ok(conn
        .query_row(
            &format!("SELECT {SETTLE_COLS} FROM settlements WHERE id = ?1"),
            params![id],
            row_settlement,
        )
        .optional()?)
}

pub fn get(conn: &Connection, id: &str) -> Result<Settlement> {
    find(conn, id)?.ok_or_else(|| CoreError::NotFound(format!("核销记录 {id} 不存在")))
}

/// 核销：把一笔收付款的一部分（或全部）分配到一张单据上。
///
/// 拒绝条件（都带人话文案）：
/// 1. 金额非正；
/// 2. 单据不存在 → 「核销前必须有单据」；
/// 3. 同一对单据 + 收付款重复核销（`UNIQUE` 的唯一解释）；
/// 4. 超过可核销余额 → 报出余额（分 + 元）。
///
/// 上限两道、顺序固定**先单据侧、后款项侧**：单据侧看「这张单还差多少」，
/// 款项侧看「这笔款还剩多少没分配」。两边都超时先报单据侧，报错不随 SQL 顺序变化。
pub fn settle(
    conn: &Connection,
    document_id: &str,
    payment_id: &str,
    amount_cents: i64,
    note: &str,
) -> Result<Settlement> {
    if amount_cents <= 0 {
        return Err(CoreError::Invalid(format!(
            "核销金额必须为正整数分（收到 {amount_cents} 分）"
        )));
    }
    let doc = documents::find(conn, document_id)?.ok_or_else(|| {
        CoreError::Invalid(format!(
            "核销前必须有单据：单据 {document_id} 不存在，请先建应收/应付单"
        ))
    })?;
    let payment = payments::get(conn, payment_id)?;

    // 重复核销：先查再插，报错里带上已有核销单，便于用户直接反核销。
    if let Some(existing) = conn
        .query_row(
            &format!(
                "SELECT {SETTLE_COLS} FROM settlements WHERE document_id = ?1 AND payment_id = ?2"
            ),
            params![document_id, payment_id],
            row_settlement,
        )
        .optional()?
    {
        return Err(CoreError::Invalid(format!(
            "单据 {document_id} 与收付款 {payment_id} 已核销过（核销单 {}，{} 分）；\
             同一对单据+收付款只能核销一次，如需调整请先反核销",
            existing.id, existing.amount_cents
        )));
    }

    let settled = documents::settled_cents(conn, document_id)?;
    let ceiling = doc.amount_cents - doc.adj_cents;
    let balance = (ceiling - settled).max(0);
    if settled + amount_cents > ceiling {
        return Err(CoreError::Invalid(format!(
            "超额核销：单据 {document_id} 可核销余额 {balance} 分（{} 元），本次 {amount_cents} 分",
            yuan(balance)
        )));
    }

    // 款项侧：同一笔收付款的核销合计不得超过它自己的金额。
    let allocated = payments::allocated_cents(conn, &payment.id)?;
    let payment_balance = (payment.amount_cents - allocated).max(0);
    if allocated + amount_cents > payment.amount_cents {
        let label = if payment.direction == "in" {
            "收款"
        } else {
            "付款"
        };
        return Err(CoreError::Invalid(format!(
            "该笔{label}剩余可核销 {payment_balance} 分（{} 元），本次 {amount_cents} 分；\
             请先反核销或改选其它{label}",
            yuan(payment_balance)
        )));
    }

    let settlement = Settlement {
        id: new_id("stl"),
        document_id: document_id.to_string(),
        payment_id: payment.id,
        amount_cents,
        settled_at: now(),
        note: note.trim().to_string(),
    };
    conn.execute(
        "INSERT INTO settlements (id, document_id, payment_id, amount_cents, settled_at, note)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        params![
            settlement.id,
            settlement.document_id,
            settlement.payment_id,
            settlement.amount_cents,
            settlement.settled_at,
            settlement.note,
        ],
    )
    .map_err(|e| {
        // 并发下「先查再插」仍可能撞 UNIQUE：翻成人话，别把 SQL 错误丢给用户。
        if let rusqlite::Error::SqliteFailure(err, _) = &e {
            if err.code == rusqlite::ErrorCode::ConstraintViolation {
                return CoreError::Invalid(format!(
                    "单据 {document_id} 与收付款 {payment_id} 已核销过，不能重复核销；\
                     如需调整请先反核销"
                ));
            }
        }
        CoreError::Db(e)
    })?;
    Ok(settlement)
}

/// 反核销：硬删核销行，并往 `logbook.jsonl` 记一条审计。
///
/// 审计写失败时**不回滚已删除的核销**（两处存储无法原子合并），而是把实情报给调用方：
/// 「核销已撤销，但审计日志写入失败」。返回单据的最新派生状态。
pub fn unsettle(
    conn: &Connection,
    paths: &AppPaths,
    settlement_id: &str,
    reason: &str,
) -> Result<DocumentStatus> {
    let record = get(conn, settlement_id)?;
    conn.execute(
        "DELETE FROM settlements WHERE id = ?1",
        params![settlement_id],
    )?;

    let reason = reason.trim();
    let reason = if reason.is_empty() {
        "未填写"
    } else {
        reason
    };
    let message = format!(
        "反核销 {}：单据 {} × 收付款 {}，金额 {} 分（{} 元）；原因：{reason}",
        record.id,
        record.document_id,
        record.payment_id,
        record.amount_cents,
        yuan(record.amount_cents)
    );
    if let Err(e) = logbook::record(paths, "settlement", "info", &message) {
        log::error!("反核销审计写入失败：{message}；{e}");
        return Err(CoreError::Invalid(format!(
            "核销 {} 已撤销，但审计日志写入失败：{e}（请检查数据目录 logs/ 权限）",
            record.id
        )));
    }
    documents::status(conn, &record.document_id)
}

/// 一张单据的全部核销记录（按时间正序）。
pub fn by_document(conn: &Connection, document_id: &str) -> Result<Vec<Settlement>> {
    let mut stmt = conn.prepare(&format!(
        "SELECT {SETTLE_COLS} FROM settlements WHERE document_id = ?1 ORDER BY settled_at, id"
    ))?;
    let rows = stmt.query_map(params![document_id], row_settlement)?;
    Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
}

/// 一笔收付款的全部核销记录（按时间正序）。
pub fn by_payment(conn: &Connection, payment_id: &str) -> Result<Vec<Settlement>> {
    let mut stmt = conn.prepare(&format!(
        "SELECT {SETTLE_COLS} FROM settlements WHERE payment_id = ?1 ORDER BY settled_at, id"
    ))?;
    let rows = stmt.query_map(params![payment_id], row_settlement)?;
    Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
}

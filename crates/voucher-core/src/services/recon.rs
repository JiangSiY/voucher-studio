//! P6 单据/流水层四色对账（CSV 路，**只读**）。
//!
//! 分工：**凭证层**用 [`crate::services::ledger_check`]（比 `vouchers.ledger_ref`）；
//! **单据/流水层**用本模块（`documents.ledger_no` / `payments.ledger_seq`）。两边并存，
//! 不要混用：拿本模块比凭证、或拿 `ledger_check` 比单据，结果都会假红。
//!
//! 输入是台账导出的 CSV（离线路，丙案第一段）；WPS 直连交叉核查另开一单，不在这里。
//! 判定顺序严格按用户 2026-11-28 的口径：
//!
//! 1. **灰**：台账行没有编号、软件行没有编号、同一编号在台账内重复——都不参与红黄计数；
//! 2. **红**：有编号且只在一侧（「台账有、软件无」/「软件有、台账无」）；
//! 3. **黄**：编号对上但金额差 > 容差、或日期不等、或对方不等（日期/对方要有列才比）；
//! 4. **绿**：编号对上且金额差 ≤ 容差（有日期/对方列时也要相等）；
//! 5. **未结**只作 `unsettled_gap_cents` 单独返回，**不参与颜色判定**。
//!
//! 全函数只读：不写任何表、不新增/修改单据。金额一律整数分。

use std::collections::{HashMap, HashSet};
use std::path::Path;

use chrono::{SecondsFormat, Utc};
use rusqlite::{Connection, OptionalExtension};
use serde::{Deserialize, Serialize};

use crate::services::ingestion::{
    decode_csv_text, parse_amount_cents, parse_csv_line, parse_ledger_date,
};
use crate::services::{documents, parties, payments};
use crate::{CoreContext, CoreError, Result};

/// 台账「未结」与软件未结的差超过这个值（分）才在 message 里提示。
///
/// 台账的「未结」是公式列，浮点回算常见 1 分尾差，按用户口径不参与颜色判定。
pub const UNSETTLED_GAP_HINT_CENTS: i64 = 100;

/// 编号列候选（台账 `3 单据` 是「单据号」、`4 资金流水` 是「流水序号」；旧导出是「流水号」）。
const REF_COLUMNS: &[&str] = &["单据号", "流水序号", "流水号", "编号"];
const DATE_COLUMNS: &[&str] = &["日期", "单据日期", "记账日期"];
const AMOUNT_COLUMNS: &[&str] = &["单据金额", "金额", "发生额"];
const PARTY_COLUMNS: &[&str] = &["对方", "对方名称", "客户", "供应商"];
const UNSETTLED_COLUMNS: &[&str] = &["未结", "未结金额"];

/// 允许剥一层的标签前缀（与 OCR 校验同一套词表；只剥一次，不做模糊匹配）。
const PREFIX_LABELS: &[&str] = &["收款方", "付款方", "对方", "户名"];

/// 对账域：显式声明比哪张表，不给默认值。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Scope {
    /// 比 `documents`，键 = `ledger_no`（台账「3 单据」单据号）。
    Document,
    /// 比 `payments`，键 = `ledger_seq`（台账「4 资金流水」流水序号）。
    Payment,
}

impl Scope {
    pub fn label(self) -> &'static str {
        match self {
            Scope::Document => "单据",
            Scope::Payment => "流水",
        }
    }

    pub fn key_label(self) -> &'static str {
        match self {
            Scope::Document => "单据号",
            Scope::Payment => "流水序号",
        }
    }
}

/// 一份 CSV 的比对结果。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReconReport {
    pub scope: Scope,
    /// CSV 绝对/相对路径原样回显，便于前端展示「这份结果来自哪个文件」。
    pub csv_path: String,
    /// 检查时间（UTC，`YYYY-MM-DDTHH:MM:SSZ`）。
    pub checked_at: String,
    /// CSV 数据行数（不含表头、空行）。
    pub rows: usize,
    /// 编号对上（绿 + 黄）的行数。
    pub matched: usize,
    pub green: usize,
    pub yellow: usize,
    pub red: usize,
    pub gray: usize,
    pub tolerance_cents: i64,
    /// 判定范围说明，**前端必须展示**：CSV 只覆盖一段时，软件侧多出来的行可能不在本次范围。
    pub scope_note: String,
    pub items: Vec<ReconItem>,
}

/// 单行结果；`color` 取 `green` / `yellow` / `red` / `gray`。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReconItem {
    pub color: String,
    /// 机器可读原因：`matched` / `amount_gap` / `date_gap` / `party_gap` / `ledger_only` /
    /// `software_only` / `missing_ledger_ref` / `ledger_duplicate` / `software_missing_key` /
    /// `software_duplicate` / `no_ref_column`。
    pub reason: String,
    pub ledger_ref: Option<String>,
    pub ledger_date: Option<String>,
    pub ledger_amount_cents: Option<i64>,
    pub ledger_party: Option<String>,
    pub doc_id: Option<String>,
    /// 软件侧存的台账编号（单据号 / 流水序号）。
    pub doc_no: Option<String>,
    pub voucher_no: Option<String>,
    pub doc_amount_cents: Option<i64>,
    /// 软件侧未结（单据 = 金额 − 调整 − 已核销；流水 = 金额 − 已分配）。
    pub unsettled_cents: Option<i64>,
    /// `|台账未结 − 软件未结|`；只回显，不参与颜色判定。
    pub unsettled_gap_cents: Option<i64>,
    pub message: String,
}

impl Default for ReconItem {
    fn default() -> Self {
        Self {
            color: "gray".into(),
            reason: String::new(),
            ledger_ref: None,
            ledger_date: None,
            ledger_amount_cents: None,
            ledger_party: None,
            doc_id: None,
            doc_no: None,
            voucher_no: None,
            doc_amount_cents: None,
            unsettled_cents: None,
            unsettled_gap_cents: None,
            message: String::new(),
        }
    }
}

/// CSV 里哪几类列真实存在；缺列就跳过对应判定，不报错。
#[derive(Debug, Clone, Copy)]
struct Layout {
    has_date: bool,
    has_amount: bool,
    has_party: bool,
    has_unsettled: bool,
}

/// CSV 数据行（已解析成可比对的形态）。
#[derive(Debug, Clone)]
struct LedgerRow {
    #[allow(dead_code)]
    line: usize,
    ledger_ref: String,
    date: Option<String>,
    amount_cents: Option<i64>,
    amount_unparsed: bool,
    party: Option<String>,
    unsettled_cents: Option<i64>,
}

/// 软件侧一行。
#[derive(Debug, Clone)]
struct SoftwareRow {
    id: String,
    key: Option<String>,
    date: String,
    amount_cents: i64,
    party_names: Vec<String>,
    party_display: Option<String>,
    voucher_no: Option<String>,
    unsettled_cents: Option<i64>,
}

/// 比对台账 CSV 与软件单据/流水，输出四色结果。**只读**。
pub fn compare_csv(
    ctx: &CoreContext,
    scope: Scope,
    csv_path: &Path,
    tolerance_cents: i64,
) -> Result<ReconReport> {
    if tolerance_cents < 0 {
        return Err(CoreError::Invalid(format!(
            "容差不能为负（单位：分）：{tolerance_cents}"
        )));
    }
    if !csv_path.exists() {
        return Err(CoreError::NotFound(format!(
            "CSV 不存在：{}",
            csv_path.display()
        )));
    }

    let bytes = std::fs::read(csv_path)?;
    let text = decode_csv_text(&bytes);
    let mut lines: Vec<&str> = text.split('\n').collect();
    if lines.is_empty() {
        return Err(CoreError::Invalid("CSV 为空".into()));
    }
    let header = parse_csv_line(lines.remove(0).trim_end_matches('\r'));
    let idx = |names: &[&str]| -> Option<usize> {
        header
            .iter()
            .position(|h| names.iter().any(|n| h.trim() == *n))
    };
    let ref_col = idx(REF_COLUMNS);
    let date_col = idx(DATE_COLUMNS);
    let amount_col = idx(AMOUNT_COLUMNS);
    let party_col = idx(PARTY_COLUMNS);
    let unsettled_col = idx(UNSETTLED_COLUMNS);
    let layout = Layout {
        has_date: date_col.is_some(),
        has_amount: amount_col.is_some(),
        has_party: party_col.is_some(),
        has_unsettled: unsettled_col.is_some(),
    };

    let mut rows: Vec<LedgerRow> = Vec::new();
    for (offset, raw) in lines.iter().enumerate() {
        let trimmed = raw.trim_end_matches('\r').trim();
        if trimmed.is_empty() {
            continue;
        }
        let cells = parse_csv_line(trimmed);
        let cell = |i: Option<usize>| -> String {
            i.and_then(|i| cells.get(i))
                .map(|v| v.trim().to_string())
                .unwrap_or_default()
        };
        let date = {
            let v = cell(date_col);
            if v.is_empty() {
                None
            } else {
                Some(parse_ledger_date(&v).map(|(d, _)| d).unwrap_or(v))
            }
        };
        let (amount_cents, amount_unparsed) = match amount_col {
            None => (None, false),
            Some(_) => {
                let v = cell(amount_col);
                if v.is_empty() {
                    (None, false)
                } else {
                    match parse_amount_cents(&v) {
                        Ok(c) => (Some(c), false),
                        Err(_) => (None, true),
                    }
                }
            }
        };
        let party = {
            let v = cell(party_col);
            if v.is_empty() {
                None
            } else {
                Some(v)
            }
        };
        let unsettled_cents = match unsettled_col {
            None => None,
            Some(_) => {
                let v = cell(unsettled_col);
                if v.is_empty() {
                    None
                } else {
                    parse_amount_cents(&v).ok()
                }
            }
        };
        rows.push(LedgerRow {
            line: offset + 2,
            ledger_ref: cell(ref_col),
            date,
            amount_cents,
            amount_unparsed,
            party,
            unsettled_cents,
        });
    }

    let scope_note = format!(
        "本次只比{}层（按台账{}配对）。CSV 只覆盖一段时，软件侧多出来的行可能只是「不在本次范围」，\
         所以『红』只代表本次差集，不等于台账漏记。要对凭证，请把上面的域切到『凭证』。",
        scope.label(),
        scope.key_label()
    );

    // 缺编号列：整批灰，不猜、不模糊匹配。
    let Some(_ref_col) = ref_col else {
        let items = rows
            .iter()
            .map(|row| {
                let mut item = base_item(row, layout);
                item.color = "gray".into();
                item.reason = "no_ref_column".into();
                item.message = format!(
                    "这份 CSV 没有编号列（表头：{}），没法配对；请按模板重新导出（带上编号列）后再对，\
                     本批全部记为无法比对。",
                    header.join(",")
                );
                item
            })
            .collect::<Vec<_>>();
        return Ok(finish_report(
            scope,
            csv_path,
            tolerance_cents,
            rows.len(),
            scope_note,
            items,
        ));
    };

    // 台账内同号重复：该号的每一行都记灰（无法判定哪行对哪笔）。
    let mut ref_counts: HashMap<&str, usize> = HashMap::new();
    for row in &rows {
        if !row.ledger_ref.is_empty() {
            *ref_counts.entry(row.ledger_ref.as_str()).or_insert(0) += 1;
        }
    }
    let duplicated: HashSet<String> = ref_counts
        .iter()
        .filter(|(_, n)| **n > 1)
        .map(|(k, _)| (*k).to_string())
        .collect();

    let (unkeyed, keyed) = ctx.db.with_conn(|conn| match scope {
        Scope::Document => load_documents(conn),
        Scope::Payment => load_payments(conn),
    })?;

    let mut items: Vec<ReconItem> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();

    for row in &rows {
        if row.ledger_ref.is_empty() {
            let mut item = base_item(row, layout);
            item.reason = "missing_ledger_ref".into();
            item.message = "台账这一行没有编号，无法比对（先补号再对）。".into();
            items.push(item);
            continue;
        }
        if duplicated.contains(&row.ledger_ref) {
            let mut item = base_item(row, layout);
            item.reason = "ledger_duplicate".into();
            item.message = format!(
                "台账内「{}」重复出现（{} 行），无法判定哪一行对软件哪一笔；整组记为无法比对。",
                row.ledger_ref,
                ref_counts
                    .get(row.ledger_ref.as_str())
                    .copied()
                    .unwrap_or_default()
            );
            if let Some(sw) = keyed.get(&row.ledger_ref) {
                fill_software(&mut item, sw);
            }
            items.push(item);
            seen.insert(row.ledger_ref.clone());
            continue;
        }
        match keyed.get(&row.ledger_ref) {
            Some(sw) => {
                let mut item = compare_row(row, sw, layout, tolerance_cents);
                item.ledger_ref = Some(row.ledger_ref.clone());
                items.push(item);
                seen.insert(row.ledger_ref.clone());
            }
            None => {
                let mut item = base_item(row, layout);
                item.color = "red".into();
                item.reason = "ledger_only".into();
                item.message = format!(
                    "台账有、软件无：{}「{}」在软件里找不到对应的{}。",
                    scope.key_label(),
                    row.ledger_ref,
                    scope.label()
                );
                items.push(item);
            }
        }
    }

    // 软件侧有键但 CSV 没有的行 → 红；无键的软件行 → 灰（不是红）。
    let mut leftovers: Vec<(&String, &SoftwareRow)> =
        keyed.iter().filter(|(k, _)| !seen.contains(*k)).collect();
    leftovers.sort_by(|a, b| a.0.cmp(b.0));
    for (key, sw) in leftovers {
        let mut item = ReconItem {
            color: "red".into(),
            reason: "software_only".into(),
            ledger_ref: Some(key.clone()),
            ..Default::default()
        };
        fill_software(&mut item, sw);
        item.message = format!(
            "软件有、台账无：软件{}「{}」不在本次 CSV 里；若 CSV 只导了一段，可能只是不在本次范围。",
            scope.label(),
            key
        );
        items.push(item);
    }
    for sw in &unkeyed {
        let mut item = ReconItem {
            reason: "software_missing_key".into(),
            ..Default::default()
        };
        fill_software(&mut item, sw);
        item.message = format!(
            "软件里的这张{}还没登记台账{}（内部编号 {}），没法配对；\
             先在上面点『先预演』补号，再去台账核对。",
            scope.label(),
            scope.key_label(),
            sw.id
        );
        items.push(item);
    }

    Ok(finish_report(
        scope,
        csv_path,
        tolerance_cents,
        rows.len(),
        scope_note,
        items,
    ))
}

fn finish_report(
    scope: Scope,
    csv_path: &Path,
    tolerance_cents: i64,
    rows: usize,
    scope_note: String,
    items: Vec<ReconItem>,
) -> ReconReport {
    let count = |color: &str| items.iter().filter(|i| i.color == color).count();
    let green = count("green");
    let yellow = count("yellow");
    ReconReport {
        scope,
        csv_path: csv_path.display().to_string(),
        checked_at: Utc::now().to_rfc3339_opts(SecondsFormat::Secs, true),
        rows,
        matched: green + yellow,
        green,
        yellow,
        red: count("red"),
        gray: count("gray"),
        tolerance_cents,
        scope_note,
        items,
    }
}

fn base_item(row: &LedgerRow, layout: Layout) -> ReconItem {
    let mut item = ReconItem {
        color: "gray".into(),
        ledger_ref: if row.ledger_ref.is_empty() {
            None
        } else {
            Some(row.ledger_ref.clone())
        },
        ledger_date: row.date.clone(),
        ledger_amount_cents: row.amount_cents,
        ledger_party: row.party.clone(),
        ..Default::default()
    };
    if layout.has_amount && row.amount_unparsed {
        item.message = "台账金额列无法解析为数字，未比金额。".into();
    }
    item
}

fn fill_software(item: &mut ReconItem, sw: &SoftwareRow) {
    item.doc_id = Some(sw.id.clone());
    item.doc_no = sw.key.clone();
    item.voucher_no = sw.voucher_no.clone();
    item.doc_amount_cents = Some(sw.amount_cents);
    item.unsettled_cents = sw.unsettled_cents;
}

fn compare_row(row: &LedgerRow, sw: &SoftwareRow, layout: Layout, tolerance: i64) -> ReconItem {
    let mut item = base_item(row, layout);
    fill_software(&mut item, sw);
    let mut reasons: Vec<&'static str> = Vec::new();
    let mut notes: Vec<String> = Vec::new();

    if layout.has_amount {
        match row.amount_cents {
            Some(l_amt) => {
                let diff = (l_amt - sw.amount_cents).abs();
                if diff > tolerance {
                    reasons.push("amount_gap");
                    notes.push(format!(
                        "金额差 {} 元（台账 {} 元 / 软件 {} 元，容差 {} 元）",
                        yuan(diff),
                        yuan(l_amt),
                        yuan(sw.amount_cents),
                        yuan(tolerance)
                    ));
                }
            }
            None if row.amount_unparsed => {
                notes.push("台账金额列无法解析为数字，未比金额".into());
            }
            None => notes.push("台账金额为空，未比金额".into()),
        }
    } else {
        notes.push("CSV 没有金额列，未比金额".into());
    }

    if layout.has_date {
        match (&row.date, sw.date.trim()) {
            (Some(l), r) if !r.is_empty() => {
                if l != r {
                    reasons.push("date_gap");
                    notes.push(format!("日期差（台账 {l} / 软件 {r}）"));
                }
            }
            (Some(_), _) => notes.push("软件侧没有日期，未比日期".into()),
            _ => notes.push("台账没有日期，未比日期".into()),
        }
    }

    if layout.has_party {
        match row.party.as_deref().filter(|p| !p.trim().is_empty()) {
            Some(l) => {
                if sw.party_names.is_empty() {
                    notes.push(format!(
                        "软件侧找不到这个往来对象（编码 {}），未比对方",
                        sw.party_display.as_deref().unwrap_or("")
                    ));
                } else if !party_matches(l, &sw.party_names) {
                    reasons.push("party_gap");
                    notes.push(format!(
                        "对方不一致（台账「{}」/ 软件「{}」）",
                        l.trim(),
                        sw.party_names.first().map(String::as_str).unwrap_or("")
                    ));
                }
            }
            None => notes.push("台账没有对方，未比对方".into()),
        }
    }

    if layout.has_unsettled {
        if let (Some(l), Some(s)) = (row.unsettled_cents, sw.unsettled_cents) {
            let gap = (l - s).abs();
            item.unsettled_gap_cents = Some(gap);
            if gap > UNSETTLED_GAP_HINT_CENTS {
                notes.push(format!("未结差 {} 元（台账公式列可能有尾差）", yuan(gap)));
            }
        }
    }

    item.color = if reasons.is_empty() {
        "green".into()
    } else {
        "yellow".into()
    };
    item.reason = if reasons.is_empty() {
        "matched".into()
    } else {
        reasons.join("+")
    };
    item.message = if notes.is_empty() {
        format!(
            "{}「{}」对上，金额/日期/对方都在容差内。",
            "编号", row.ledger_ref
        )
    } else {
        notes.join("；")
    };
    item
}

fn load_documents(conn: &Connection) -> Result<(Vec<SoftwareRow>, HashMap<String, SoftwareRow>)> {
    let mut stmt = conn.prepare(
        "SELECT d.id, d.ledger_no, d.doc_date, d.amount_cents, d.party_code,
                (SELECT v.voucher_no FROM vouchers v WHERE v.id = d.voucher_id)
           FROM documents d",
    )?;
    let rows = stmt.query_map([], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, Option<String>>(1)?,
            r.get::<_, String>(2)?,
            r.get::<_, i64>(3)?,
            r.get::<_, String>(4)?,
            r.get::<_, Option<String>>(5)?,
        ))
    })?;
    let mut unkeyed = Vec::new();
    let mut keyed: HashMap<String, SoftwareRow> = HashMap::new();
    for row in rows {
        let (id, ledger_no, date, amount_cents, party_code, voucher_no) = row?;
        let key = normalize_key(ledger_no.as_deref());
        let (party_names, party_display) = party_names(conn, &party_code)?;
        let status = documents::status(conn, &id)?;
        let sw = SoftwareRow {
            id,
            key: key.clone(),
            date,
            amount_cents,
            party_names,
            party_display,
            voucher_no,
            unsettled_cents: Some(status.unsettled_cents),
        };
        match key {
            Some(k) => {
                if keyed.insert(k.clone(), sw).is_some() {
                    return Err(CoreError::Invalid(format!(
                        "软件单据侧台账单据号重复：{k}（数据异常，正常不会发生；请联系维护人员）"
                    )));
                }
            }
            None => unkeyed.push(sw),
        }
    }
    Ok((unkeyed, keyed))
}

fn load_payments(conn: &Connection) -> Result<(Vec<SoftwareRow>, HashMap<String, SoftwareRow>)> {
    let mut stmt = conn.prepare(
        "SELECT p.id, p.ledger_seq, p.pay_date, p.amount_cents, p.party_code,
                (SELECT v.voucher_no FROM vouchers v WHERE v.id = p.voucher_id)
           FROM payments p",
    )?;
    let rows = stmt.query_map([], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, Option<String>>(1)?,
            r.get::<_, String>(2)?,
            r.get::<_, i64>(3)?,
            r.get::<_, String>(4)?,
            r.get::<_, Option<String>>(5)?,
        ))
    })?;
    let mut unkeyed = Vec::new();
    let mut keyed: HashMap<String, SoftwareRow> = HashMap::new();
    for row in rows {
        let (id, ledger_seq, date, amount_cents, party_code, voucher_no) = row?;
        let key = normalize_key(ledger_seq.as_deref());
        let (party_names, party_display) = party_names(conn, &party_code)?;
        let allocated = payments::allocated_cents(conn, &id)?;
        let sw = SoftwareRow {
            id,
            key: key.clone(),
            date,
            amount_cents,
            party_names,
            party_display,
            voucher_no,
            unsettled_cents: Some(amount_cents - allocated),
        };
        match key {
            Some(k) => {
                if keyed.insert(k.clone(), sw).is_some() {
                    return Err(CoreError::Invalid(format!(
                        "软件流水侧流水序号重复：{k}（数据异常，正常不会发生；请联系维护人员）"
                    )));
                }
            }
            None => unkeyed.push(sw),
        }
    }
    Ok((unkeyed, keyed))
}

fn normalize_key(raw: Option<&str>) -> Option<String> {
    raw.map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

fn party_names(conn: &Connection, party_code: &str) -> Result<(Vec<String>, Option<String>)> {
    let code = party_code.trim();
    if code.is_empty() {
        return Ok((Vec::new(), None));
    }
    match parties::get_party(conn, code) {
        Ok(p) => {
            let names = [p.name, p.short_name]
                .into_iter()
                .filter(|s| !s.trim().is_empty())
                .collect::<Vec<_>>();
            Ok((names, Some(code.to_string())))
        }
        Err(CoreError::NotFound(_)) => Ok((Vec::new(), Some(code.to_string()))),
        Err(e) => Err(e),
    }
}

/// 精确匹配：trim 后与 `name`/`short_name` 任一相等；允许剥一层已知标签前缀，只剥一次。
fn party_matches(ledger: &str, names: &[String]) -> bool {
    let raw = ledger.trim();
    if names.iter().any(|n| n.trim() == raw) {
        return true;
    }
    match strip_one_prefix(raw) {
        Some(stripped) => names.iter().any(|n| n.trim() == stripped),
        None => false,
    }
}

fn strip_one_prefix(raw: &str) -> Option<String> {
    let (label, rest) = raw.split_once('：').or_else(|| raw.split_once(':'))?;
    if !PREFIX_LABELS.contains(&label.trim()) {
        return None;
    }
    let rest = rest.trim();
    if rest.is_empty() {
        return None;
    }
    Some(rest.to_string())
}

fn yuan(cents: i64) -> String {
    format!("{}.{:02}", cents / 100, (cents % 100).abs())
}

// ---------------------------------------------------------------------------
// P6 自动认领：从 WPS 索引把台账编号回填到单据/流水
// ---------------------------------------------------------------------------

/// 台账「3 单据」在 WPS 侧的 sheet_id（`business_key` = 单据号）。
pub const SHEET_DOCUMENTS: i64 = 3;
/// 台账「4 资金流水」在 WPS 侧的 sheet_id（`business_key` = 流水序号）。
pub const SHEET_PAYMENTS: i64 = 4;

/// 一条没能自动回填的冲突（不覆盖既有值，留给人确认）。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ClaimConflict {
    /// 单据 / 收付款 id。
    pub id: String,
    /// 行上已有的台账编号（`None` = 还没回填）。
    pub current: Option<String>,
    /// WPS 侧给出的目标编号。
    pub target: String,
    /// 如果目标号已被另一行占用，这里是占用者 id。
    pub holder: Option<String>,
    /// 给人看的一句话原因。
    pub reason: String,
}

/// 自动认领的结果计数（写库的只有 `ledger_no` / `ledger_seq` 与 `updated_at`）。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ClaimOutcome {
    /// 本次成功回填的行数。
    pub claimed: usize,
    /// 已有号且与 WPS 一致（幂等跳过）。
    pub skipped_existing: usize,
    /// 已有号与 WPS 不一致、或目标号被别行占用——不覆盖，列明细。
    pub conflicts: Vec<ClaimConflict>,
    /// 走过 WPS 拉取但没有可用索引（没有 `wps_links` / `wps_record_index` / 键为空）。
    pub no_index: usize,
}

/// 从 `wps_record_index.business_key` 把台账编号回填到单据/流水（单事务）。
///
/// 链路：`documents.voucher_id` / `payments.voucher_id` → `wps_links.voucher_id`
/// → (`sheet_id`, `record_id`) → `wps_record_index.business_key`。
/// 只认本域对应的 sheet（单据 3 / 流水 4）；键值只能来自台账回读，软件不自造。
///
/// 语义：
/// - 没有号 → 写入（`claimed`）；
/// - 已有且相同 → 跳过（`skipped_existing`，幂等）；
/// - 已有且不同 / 目标被别行占用 → 记冲突，**不覆盖**；
/// - 取不到索引或键为空 → `no_index`。
pub fn claim_ledger_keys_from_wps_index(conn: &Connection, scope: Scope) -> Result<ClaimOutcome> {
    let (table, key_column, sheet_id) = match scope {
        Scope::Document => ("documents", "ledger_no", SHEET_DOCUMENTS),
        Scope::Payment => ("payments", "ledger_seq", SHEET_PAYMENTS),
    };
    let key_label = scope.key_label();

    // 事务：调用方可能已在事务里（测试/上层编排），那就跟着走，不嵌套。
    let own_tx = conn.is_autocommit();
    if own_tx {
        conn.execute_batch("BEGIN IMMEDIATE")?;
    }

    let result = (|| -> Result<ClaimOutcome> {
        let sql = format!(
            "SELECT t.id, t.{key_column}, i.business_key
               FROM {table} t
               LEFT JOIN wps_links l
                      ON l.voucher_id = t.voucher_id AND l.sheet_id = ?1
               LEFT JOIN wps_record_index i
                      ON i.sheet_id = l.sheet_id AND i.record_id = l.record_id
              WHERE t.voucher_id IS NOT NULL
              ORDER BY t.id"
        );
        let rows = {
            let mut stmt = conn.prepare(&sql)?;
            let mapped = stmt.query_map([sheet_id], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, Option<String>>(1)?,
                    r.get::<_, Option<String>>(2)?,
                ))
            })?;
            mapped.collect::<rusqlite::Result<Vec<_>>>()?
        };

        let mut outcome = ClaimOutcome::default();
        for (id, current, target) in rows {
            let current = current
                .map(|v| v.trim().to_string())
                .filter(|v| !v.is_empty());
            let target = target
                .map(|v| v.trim().to_string())
                .filter(|v| !v.is_empty());
            let Some(target) = target else {
                outcome.no_index += 1;
                continue;
            };

            match current {
                Some(ref existing) if existing == &target => {
                    outcome.skipped_existing += 1;
                }
                Some(existing) => {
                    outcome.conflicts.push(ClaimConflict {
                        id,
                        current: Some(existing.clone()),
                        target: target.clone(),
                        holder: None,
                        reason: format!(
                            "已有台账{key_label} {existing}，这次 WPS 给出的编号是 {target}；\
                             保留原号、未覆盖，请人工确认该用哪一个。"
                        ),
                    });
                }
                None => {
                    // 目标号是否已被另一行占用（部分唯一索引只放行 NULL，这里先查给出人话原因）。
                    let holder: Option<String> = conn
                        .query_row(
                            &format!(
                                "SELECT id FROM {table} WHERE {key_column} = ?1 AND id <> ?2 LIMIT 1"
                            ),
                            rusqlite::params![target, id],
                            |r| r.get(0),
                        )
                        .optional()?;
                    if let Some(holder) = holder {
                        outcome.conflicts.push(ClaimConflict {
                            id,
                            current: None,
                            target: target.clone(),
                            holder: Some(holder.clone()),
                            reason: format!(
                                "台账{key_label} {target} 已被另一行（内部编号 {holder}）占用，未覆盖。"
                            ),
                        });
                    } else {
                        conn.execute(
                            &format!(
                                "UPDATE {table} SET {key_column} = ?1, updated_at = ?2 WHERE id = ?3"
                            ),
                            rusqlite::params![target, now_iso(), id],
                        )?;
                        outcome.claimed += 1;
                    }
                }
            }
        }
        Ok(outcome)
    })();

    if own_tx {
        match &result {
            Ok(_) => conn.execute_batch("COMMIT")?,
            Err(_) => {
                let _ = conn.execute_batch("ROLLBACK");
            }
        }
    }
    result
}

fn now_iso() -> String {
    Utc::now().to_rfc3339_opts(SecondsFormat::Millis, true)
}

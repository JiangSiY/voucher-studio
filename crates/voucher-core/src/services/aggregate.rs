//! 聚合视图服务（P2）：唯一计算入口
//!
//! 铁律（见 `docs/方案-P2-聚合视图-一页计划.md` §4.3）：
//! 1. 本模块是**唯一**允许 `SELECT … FROM v_counterparty_arap / v_project_pl / v_station_cash`
//!    的地方；余额口径一律来自视图，视图余额来自 `v_document_status`，这里不再重写
//!    `amount_cents - adj_cents - settled_cents`。
//! 2. 金额一律**整数分**（`i64`），比率用整数万分比（`*_bp`，`NULL` = 不适用），不用浮点做金额。
//! 3. 只读：本模块不写任何表；`meter_period` 也照此铁律，金额只 `SELECT v_meter_period`，
//!    电量/电费/分成三公式一个字都不在这里重算（P3 起表已建，见 `services/meters.rs`）。
//! 4. 期间窗口只影响「本期发生额」四列（`period_*_cents`），**不参与**余额勾稽——
//!    跨期核销的期间切分 P2 不做（计划 §2.5 / §8 Q6）。

use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};

use crate::services::{parties, projects};
use crate::{CoreError, Result};

/// 往来/项目/电站列表的缺省条数
const DEFAULT_LIMIT: usize = 500;
/// 列表条数上限
const MAX_LIMIT: usize = 2000;

/// 字典项：`code` 是落库与筛选用的码，`label` 是给人看的名字。
///
/// 前端下拉一律从这里取，**不许自己抄一份**——B2 的成因就是视图早就有
/// `category_label`，却没人取，前端只好硬编码，结果 11 项里 8 项标签错。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DictOption {
    pub code: String,
    pub label: String,
}

fn dict_from(table: &[(&'static str, &'static str)]) -> Vec<DictOption> {
    table
        .iter()
        .map(|(code, label)| DictOption {
            code: (*code).to_string(),
            label: (*label).to_string(),
        })
        .collect()
}

/// 往来类别字典（11 项），标签直接取自 `parties::CATEGORIES`——全仓仅此一份定义。
pub fn party_categories() -> Vec<DictOption> {
    dict_from(parties::CATEGORIES)
}

/// 项目类型字典（7 项），标签直接取自 `projects::TYPES`——全仓仅此一份定义。
pub fn project_types() -> Vec<DictOption> {
    dict_from(projects::TYPES)
}

/// 期间窗口（闭开区间 `[from, to)`；ISO 日期 `YYYY-MM-DD` 或 `YYYY-MM`，`None` = 不限）
///
/// `YYYY-MM` 会被展开：`from` → 当月 1 日，`to` → **次月** 1 日，保证「整月」语义。
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Period {
    pub from: Option<String>,
    pub to: Option<String>,
}

impl Period {
    /// 是否为空窗口（两侧都没给）
    pub fn is_empty(&self) -> bool {
        self.from
            .as_deref()
            .map(str::trim)
            .is_none_or(str::is_empty)
            && self.to.as_deref().map(str::trim).is_none_or(str::is_empty)
    }

    /// 归一化后的 `(from, to)`：`YYYY-MM` 展开成日期；空串视为 None。
    fn bounds(&self) -> Result<(Option<String>, Option<String>)> {
        let from = match self
            .from
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            None => None,
            Some(v) => Some(expand_start(v)?),
        };
        let to = match self.to.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            None => None,
            Some(v) => Some(expand_end(v)?),
        };
        if let (Some(f), Some(t)) = (&from, &to) {
            if f >= t {
                return Err(CoreError::Invalid(format!(
                    "期间窗口非法：起始 {f} 不早于结束 {t}（区间为左闭右开）"
                )));
            }
        }
        Ok((from, to))
    }

    /// 账期窗口（左闭右开，按 `YYYY-MM` 整月比较）。
    ///
    /// `from` 所在月起（含）；`to` 若落在某月 1 日（`YYYY-MM` 展开的次月首日）则该月整体不含，
    /// 否则该月整月仍属窗口——日期精度只到月，宁可多含一个月，也不静默丢整月。
    fn month_bounds(&self) -> Result<(Option<String>, Option<String>)> {
        let (from, to) = self.bounds()?;
        let lower = from.as_deref().map(month_of);
        let upper = match to.as_deref() {
            None => None,
            Some(t) => {
                let month = month_of(t);
                let first_of_month = t.get(8..10) == Some("01");
                Some(if first_of_month {
                    month
                } else {
                    next_month(&month)?
                })
            }
        };
        Ok((lower, upper))
    }
}

fn expand_start(value: &str) -> Result<String> {
    if value.len() == 7 {
        let (y, m) = split_month(value)?;
        let _ = (y, m);
        Ok(format!("{value}-01"))
    } else if value.len() == 10 {
        Ok(value.to_string())
    } else {
        Err(CoreError::Invalid(format!(
            "期间起点格式应为 YYYY-MM 或 YYYY-MM-DD：{value}"
        )))
    }
}

fn expand_end(value: &str) -> Result<String> {
    if value.len() == 7 {
        let (y, m) = split_month(value)?;
        // 次月 1 日：月份 12 → 次年 1 月
        let (ny, nm) = if m == 12 { (y + 1, 1) } else { (y, m + 1) };
        Ok(format!("{ny:04}-{nm:02}-01"))
    } else if value.len() == 10 {
        Ok(value.to_string())
    } else {
        Err(CoreError::Invalid(format!(
            "期间终点格式应为 YYYY-MM 或 YYYY-MM-DD：{value}"
        )))
    }
}

fn split_month(value: &str) -> Result<(i64, i64)> {
    let (ys, ms) = value
        .split_once('-')
        .ok_or_else(|| CoreError::Invalid(format!("期间格式应为 YYYY-MM：{value}")))?;
    let y: i64 = ys
        .parse()
        .map_err(|_| CoreError::Invalid(format!("期间年份非法：{value}")))?;
    let m: i64 = ms
        .parse()
        .map_err(|_| CoreError::Invalid(format!("期间月份非法：{value}")))?;
    if !(1..=12).contains(&m) {
        return Err(CoreError::Invalid(format!("期间月份应为 1–12：{value}")));
    }
    Ok((y, m))
}

fn effective_limit(limit: Option<usize>) -> usize {
    limit.unwrap_or(DEFAULT_LIMIT).clamp(1, MAX_LIMIT)
}

// ---------------------------------------------------------------------------
// 往来对象应收应付
// ---------------------------------------------------------------------------

/// 往来对象应收应付过滤条件
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct ArapFilter {
    pub period: Period,
    pub party_code: Option<String>,
    /// 主数据 11 类（`parties.category`）
    pub category: Option<String>,
    /// 只看净未结 != 0 的对象
    pub only_unsettled: bool,
    pub limit: Option<usize>,
}

/// 往来对象应收应付一行（金额整数分；`period_*` 仅在选择期间时非 0）
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ArapRow {
    pub party_code: String,
    pub party_name: String,
    pub category: String,
    /// 类别名（与 `category` 码同源，取自视图 `v_counterparty_arap.category_label`）
    pub category_label: String,
    pub receivable_cents: i64,
    pub receivable_adj_cents: i64,
    pub received_cents: i64,
    pub receivable_unsettled_cents: i64,
    pub receivable_docs: i64,
    pub receivable_open_docs: i64,
    pub payable_cents: i64,
    pub payable_adj_cents: i64,
    pub paid_cents: i64,
    pub payable_unsettled_cents: i64,
    pub payable_docs: i64,
    pub payable_open_docs: i64,
    pub net_unsettled_cents: i64,
    /// 本期发生额：应收增加（按 `doc_date`）
    pub period_receivable_cents: i64,
    /// 本期发生额：已收（按 `settlements.settled_at`）
    pub period_received_cents: i64,
    /// 本期发生额：应付增加（按 `doc_date`）
    pub period_payable_cents: i64,
    /// 本期发生额：已付（按 `settlements.settled_at`）
    pub period_paid_cents: i64,
}

/// 往来对象应收应付（余额来自 `v_counterparty_arap`；期间列为本期发生额）
pub fn counterparty_arap(conn: &Connection, filter: &ArapFilter) -> Result<Vec<ArapRow>> {
    let (from, to) = filter.period.bounds()?;
    let party = filter
        .party_code
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let category = filter
        .category
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());

    let sql = "SELECT party_code, party_name, category, category_label,
                      receivable_cents, receivable_adj_cents, received_cents,
                      receivable_unsettled_cents, receivable_docs, receivable_open_docs,
                      payable_cents, payable_adj_cents, paid_cents,
                      payable_unsettled_cents, payable_docs, payable_open_docs,
                      net_unsettled_cents
                 FROM v_counterparty_arap
                WHERE (?1 IS NULL OR party_code = ?1)
                  AND (?2 IS NULL OR category = ?2)
                ORDER BY net_unsettled_cents DESC, party_code ASC";
    let mut stmt = conn.prepare(sql)?;
    let rows = stmt.query_map(params![party, category], |r| {
        Ok(ArapRow {
            party_code: r.get(0)?,
            party_name: r.get(1)?,
            category: r.get(2)?,
            category_label: r.get(3)?,
            receivable_cents: r.get(4)?,
            receivable_adj_cents: r.get(5)?,
            received_cents: r.get(6)?,
            receivable_unsettled_cents: r.get(7)?,
            receivable_docs: r.get(8)?,
            receivable_open_docs: r.get(9)?,
            payable_cents: r.get(10)?,
            payable_adj_cents: r.get(11)?,
            paid_cents: r.get(12)?,
            payable_unsettled_cents: r.get(13)?,
            payable_docs: r.get(14)?,
            payable_open_docs: r.get(15)?,
            net_unsettled_cents: r.get(16)?,
            period_receivable_cents: 0,
            period_received_cents: 0,
            period_payable_cents: 0,
            period_paid_cents: 0,
        })
    })?;

    let mut out = Vec::new();
    for row in rows {
        out.push(row?);
    }

    if !filter.period.is_empty() {
        let occurrences = period_occurrences(conn, from.as_deref(), to.as_deref())?;
        for row in out.iter_mut() {
            if let Some(o) = occurrences.iter().find(|o| o.party_code == row.party_code) {
                row.period_receivable_cents = o.receivable_cents;
                row.period_received_cents = o.received_cents;
                row.period_payable_cents = o.payable_cents;
                row.period_paid_cents = o.paid_cents;
            }
        }
    }

    if filter.only_unsettled {
        out.retain(|r| r.net_unsettled_cents != 0);
    }
    out.truncate(effective_limit(filter.limit));
    Ok(out)
}

/// 本期发生额（按往来对象）：单据按 `doc_date`、核销按 `settlements.settled_at`。
struct Occurrence {
    party_code: String,
    receivable_cents: i64,
    received_cents: i64,
    payable_cents: i64,
    paid_cents: i64,
}

/// `YYYY-MM-DD` / `YYYY-MM` 取前 7 位（`YYYY-MM`）。
fn month_of(value: &str) -> String {
    value.chars().take(7).collect()
}

/// 下一个自然月（`YYYY-MM` → `YYYY-MM`）。
fn next_month(month: &str) -> Result<String> {
    if month.len() != 7 || month.as_bytes()[4] != b'-' {
        return Err(CoreError::Invalid(format!(
            "期间「{month}」应为 YYYY-MM，无法换算月份"
        )));
    }
    let year: i32 = month[..4]
        .parse()
        .map_err(|_| CoreError::Invalid(format!("期间「{month}」的年份应为四位数字")))?;
    let m: u32 = month[5..]
        .parse()
        .map_err(|_| CoreError::Invalid(format!("期间「{month}」的月份应为两位数字")))?;
    if !(1..=12).contains(&m) {
        return Err(CoreError::Invalid(format!(
            "期间「{month}」的月份应在 01–12"
        )));
    }
    let (year, m) = if m == 12 {
        (year + 1, 1)
    } else {
        (year, m + 1)
    };
    Ok(format!("{year:04}-{m:02}"))
}

fn period_occurrences(
    conn: &Connection,
    from: Option<&str>,
    to: Option<&str>,
) -> Result<Vec<Occurrence>> {
    // 本期应收/应付：金额按 amount - adj（净额），来自 v_document_status（不重算 settled）。
    let mut docs: std::collections::BTreeMap<String, (i64, i64)> = Default::default();
    {
        let sql = "SELECT party_code, direction, SUM(amount_cents - adj_cents)
                     FROM v_document_status
                    WHERE party_code <> ''
                      AND (?1 IS NULL OR doc_date >= ?1)
                      AND (?2 IS NULL OR doc_date < ?2)
                    GROUP BY party_code, direction";
        let mut stmt = conn.prepare(sql)?;
        let rows = stmt.query_map(params![from, to], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, i64>(2)?,
            ))
        })?;
        for row in rows {
            let (party, direction, cents) = row?;
            let e = docs.entry(party).or_insert((0, 0));
            match direction.as_str() {
                "receivable" => e.0 += cents,
                "payable" => e.1 += cents,
                _ => {}
            }
        }
    }
    // 本期已收/已付：按核销时间切，join 单据拿往来对象（发生额口径，不参与余额勾稽）。
    let mut settled: std::collections::BTreeMap<String, (i64, i64)> = Default::default();
    {
        let sql = "SELECT d.party_code, d.direction, SUM(s.amount_cents)
                     FROM settlements s
                     JOIN documents d ON d.id = s.document_id
                    WHERE d.party_code <> ''
                      AND (?1 IS NULL OR s.settled_at >= ?1)
                      AND (?2 IS NULL OR s.settled_at < ?2)
                    GROUP BY d.party_code, d.direction";
        let mut stmt = conn.prepare(sql)?;
        let rows = stmt.query_map(params![from, to], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, i64>(2)?,
            ))
        })?;
        for row in rows {
            let (party, direction, cents) = row?;
            let e = settled.entry(party).or_insert((0, 0));
            match direction.as_str() {
                "receivable" => e.0 += cents,
                "payable" => e.1 += cents,
                _ => {}
            }
        }
    }

    let mut map: std::collections::BTreeMap<String, Occurrence> = Default::default();
    for (party, (recv, pay)) in docs {
        let e = map.entry(party.clone()).or_insert_with(|| Occurrence {
            party_code: party.clone(),
            receivable_cents: 0,
            received_cents: 0,
            payable_cents: 0,
            paid_cents: 0,
        });
        e.receivable_cents = recv;
        e.payable_cents = pay;
    }
    for (party, (recv, pay)) in settled {
        let e = map.entry(party.clone()).or_insert_with(|| Occurrence {
            party_code: party.clone(),
            receivable_cents: 0,
            received_cents: 0,
            payable_cents: 0,
            paid_cents: 0,
        });
        e.received_cents = recv;
        e.paid_cents = pay;
    }
    Ok(map.into_values().collect())
}

// ---------------------------------------------------------------------------
// 项目毛利
// ---------------------------------------------------------------------------

/// 项目毛利过滤条件
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct PlFilter {
    /// 项目 7 类之一（GY/ZC/CQ/DQ/DL/HZ/XM）
    pub type_code: Option<String>,
    pub year: Option<i64>,
    /// 只看收入或成本非 0 的项目
    pub only_with_activity: bool,
    pub limit: Option<usize>,
}

/// 项目毛利一行（金额整数分；`margin_bp` 为整数万分比，收入为 0 时 `None`）
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PlRow {
    pub project_code: String,
    pub project_name: String,
    #[serde(rename = "type")]
    pub type_code: String,
    pub type_label: String,
    pub year: i64,
    pub revenue_cents: i64,
    pub revenue_adj_cents: i64,
    pub cost_cents: i64,
    pub cost_adj_cents: i64,
    pub gross_profit_cents: i64,
    pub margin_bp: Option<i64>,
    pub revenue_docs: i64,
    pub cost_docs: i64,
    pub contract_amount_cents: Option<i64>,
}

/// 项目收入/成本/毛利（全部来自 `v_project_pl`）
pub fn project_pl(conn: &Connection, filter: &PlFilter) -> Result<Vec<PlRow>> {
    let type_code = filter
        .type_code
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let sql = "SELECT project_code, project_name, type, type_label, year,
                      revenue_cents, revenue_adj_cents, cost_cents, cost_adj_cents,
                      gross_profit_cents, margin_bp, revenue_docs, cost_docs,
                      contract_amount_cents
                 FROM v_project_pl
                WHERE (?1 IS NULL OR type = ?1)
                  AND (?2 IS NULL OR year = ?2)
                ORDER BY gross_profit_cents DESC, project_code ASC";
    let mut stmt = conn.prepare(sql)?;
    let rows = stmt.query_map(params![type_code, filter.year], |r| {
        Ok(PlRow {
            project_code: r.get(0)?,
            project_name: r.get(1)?,
            type_code: r.get(2)?,
            type_label: r.get(3)?,
            year: r.get(4)?,
            revenue_cents: r.get(5)?,
            revenue_adj_cents: r.get(6)?,
            cost_cents: r.get(7)?,
            cost_adj_cents: r.get(8)?,
            gross_profit_cents: r.get(9)?,
            margin_bp: r.get(10)?,
            revenue_docs: r.get(11)?,
            cost_docs: r.get(12)?,
            contract_amount_cents: r.get(13)?,
        })
    })?;
    let mut out = Vec::new();
    for row in rows {
        out.push(row?);
    }
    if filter.only_with_activity {
        out.retain(|r| {
            r.revenue_cents - r.revenue_adj_cents != 0 || r.cost_cents - r.cost_adj_cents != 0
        });
    }
    out.truncate(effective_limit(filter.limit));
    Ok(out)
}

// ---------------------------------------------------------------------------
// 电站电费与现金流
// ---------------------------------------------------------------------------

/// 电站电费/现金流过滤条件
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct StationFilter {
    pub type_code: Option<String>,
    pub only_with_activity: bool,
    pub limit: Option<usize>,
}

/// 电站电费与现金流一行（`payback_bp` P2 恒为 `None`，见计划 §8 Q4）
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StationRow {
    pub project_code: String,
    pub project_name: String,
    #[serde(rename = "type")]
    pub type_code: String,
    pub type_label: String,
    pub capacity_kw: Option<f64>,
    pub electricity_receivable_cents: i64,
    pub electricity_received_cents: i64,
    pub electricity_unsettled_cents: i64,
    pub electricity_docs: i64,
    pub cash_in_cents: i64,
    pub cash_out_cents: i64,
    pub project_cost_cents: i64,
    /// P2 恒为 None（`payments` 无分类列、`projects` 无投资比例）
    pub payback_bp: Option<i64>,
}

/// 电站：电费应收/已收/未收 + 现金流（来自 `v_station_cash`）
pub fn station_cash(conn: &Connection, filter: &StationFilter) -> Result<Vec<StationRow>> {
    let type_code = filter
        .type_code
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let sql = "SELECT project_code, project_name, type, type_label, capacity_kw,
                      electricity_receivable_cents, electricity_received_cents,
                      electricity_unsettled_cents, electricity_docs,
                      cash_in_cents, cash_out_cents, project_cost_cents
                 FROM v_station_cash
                WHERE (?1 IS NULL OR type = ?1)
                ORDER BY electricity_unsettled_cents DESC, cash_in_cents DESC, project_code ASC";
    let mut stmt = conn.prepare(sql)?;
    let rows = stmt.query_map(params![type_code], |r| {
        Ok(StationRow {
            project_code: r.get(0)?,
            project_name: r.get(1)?,
            type_code: r.get(2)?,
            type_label: r.get(3)?,
            capacity_kw: r.get(4)?,
            electricity_receivable_cents: r.get(5)?,
            electricity_received_cents: r.get(6)?,
            electricity_unsettled_cents: r.get(7)?,
            electricity_docs: r.get(8)?,
            cash_in_cents: r.get(9)?,
            cash_out_cents: r.get(10)?,
            project_cost_cents: r.get(11)?,
            payback_bp: None,
        })
    })?;
    let mut out = Vec::new();
    for row in rows {
        out.push(row?);
    }
    if filter.only_with_activity {
        out.retain(|r| {
            r.electricity_receivable_cents != 0
                || r.electricity_received_cents != 0
                || r.cash_in_cents != 0
                || r.cash_out_cents != 0
                || r.project_cost_cents != 0
        });
    }
    out.truncate(effective_limit(filter.limit));
    Ok(out)
}

// ---------------------------------------------------------------------------
// 电表期间（P3）
// ---------------------------------------------------------------------------

/// 电表期间过滤条件
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct MeterPeriodFilter {
    pub meter_no: Option<String>,
    pub project_code: Option<String>,
    /// 账期区间（左闭右开，按 `YYYY-MM` 整月比较；解析与别的期间窗口同一套 `Period`）
    pub period: Period,
    pub limit: Option<usize>,
}

/// 电表期间一行（三公式全部来自视图，本结构体只搬运）
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MeterPeriodRow {
    pub meter_no: String,
    pub project_code: String,
    pub period: String,
    pub prev_reading: f64,
    pub curr_reading: f64,
    pub ratio: f64,
    pub price: f64,
    pub quantity: f64,
    pub amount_cents: i64,
    pub share_ratio: Option<f64>,
    pub share_cents: i64,
}

/// 电表期间：电量/电费/分成一律 `SELECT v_meter_period`（视图才是唯一计算入口）
pub fn meter_period(conn: &Connection, filter: &MeterPeriodFilter) -> Result<Vec<MeterPeriodRow>> {
    let meter_no = filter
        .meter_no
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let project_code = filter
        .project_code
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let (from, to) = filter.period.month_bounds()?;
    let sql = "SELECT meter_no, project_code, period, prev_reading, curr_reading, ratio, price,
                      quantity, amount_cents, share_ratio, share_cents
                 FROM v_meter_period
                WHERE (?1 IS NULL OR meter_no = ?1)
                  AND (?2 IS NULL OR project_code = ?2)
                  AND (?3 IS NULL OR period >= ?3)
                  AND (?4 IS NULL OR period <  ?4)
                ORDER BY period DESC, meter_no ASC";
    let mut stmt = conn.prepare(sql)?;
    let rows = stmt.query_map(params![meter_no, project_code, from, to], |r| {
        Ok(MeterPeriodRow {
            meter_no: r.get(0)?,
            project_code: r.get(1)?,
            period: r.get(2)?,
            prev_reading: r.get(3)?,
            curr_reading: r.get(4)?,
            ratio: r.get(5)?,
            price: r.get(6)?,
            quantity: r.get(7)?,
            amount_cents: r.get(8)?,
            share_ratio: r.get(9)?,
            share_cents: r.get(10)?,
        })
    })?;
    let mut out = Vec::new();
    for row in rows {
        out.push(row?);
    }
    out.truncate(effective_limit(filter.limit));
    Ok(out)
}

// ---------------------------------------------------------------------------
// 口径自检
// ---------------------------------------------------------------------------

/// 合计（页面底部「合计」与验收 A7/A8 用）
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Totals {
    pub receivable_unsettled_cents: i64,
    pub payable_unsettled_cents: i64,
    pub net_unsettled_cents: i64,
    /// 未挂往来对象的应收单据张数（`party_code = ''`）
    pub unassigned_receivable_docs: i64,
    /// 未挂往来对象的应付单据张数
    pub unassigned_payable_docs: i64,
    /// 未挂项目的单据张数（`project_code = ''`，含各方向）
    pub unassigned_project_docs: i64,
}

/// 合计与未挂对象计数：余额从视图取，未挂对象直接数单据
pub fn totals(conn: &Connection) -> Result<Totals> {
    let (receivable, payable): (i64, i64) = conn.query_row(
        "SELECT COALESCE(SUM(receivable_unsettled_cents), 0),
                COALESCE(SUM(payable_unsettled_cents), 0)
           FROM v_counterparty_arap",
        [],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    let (unassigned_recv, unassigned_pay, unassigned_project): (i64, i64, i64) = conn.query_row(
        "SELECT COALESCE(SUM(direction = 'receivable' AND party_code = ''), 0),
                COALESCE(SUM(direction = 'payable'    AND party_code = ''), 0),
                COALESCE(SUM(project_code = ''), 0)
           FROM documents",
        [],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
    )?;
    Ok(Totals {
        receivable_unsettled_cents: receivable,
        payable_unsettled_cents: payable,
        net_unsettled_cents: receivable - payable,
        unassigned_receivable_docs: unassigned_recv,
        unassigned_payable_docs: unassigned_pay,
        unassigned_project_docs: unassigned_project,
    })
}

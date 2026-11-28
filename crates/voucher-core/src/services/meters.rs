//! 电表与电费读数（P3）：`meters` / `meter_readings` 的增改查，以及「录读数自动开电费应收单」。
//!
//! 口径（2026-11-26 用户拍板，本层是唯一写入口）：
//! - **快照**：电价 `price_snapshot`、倍率 `ratio_snapshot` 在录读数时从 `meters` 抄一份，
//!   分成比例 `share_ratio` 从 `projects.share_ratio` 抄一份；之后改电表电价不影响历史读数；
//! - **三公式只在视图里算**（`v_meter_period`：电量 = (本月 − 上月) × 倍率，电费 = 电量 × 电价，
//!   分成 = 电费 × 分成比例）。本层**一个字都不重算**：写完读数回读视图拿 `amount_cents`，
//!   改读数也回读视图——与 P2 `aggregate.rs` 同一铁律；
//! - **录读数自动开一张电费应收单**（`direction='receivable'`、`biz_type='电费'`、
//!   `project_code` = 电表所属电站、`amount_cents` = 视图算出的电费），往来对象
//!   `party_code` **必须由调用方手选传入**，本层不给默认值；单据走
//!   [`documents::create`]，不绕过它的校验与调整额守卫；
//! - **分成只算金额不开单**：`share_cents` 由视图算，不建任何单据；
//! - 删读数：单据已核销（`settled_cents > 0`）拒删；未核销则读数与它开的单**同一事务一起删**，
//!   不留孤儿单。改读数：已核销只能改 `note`（prev/curr 属金额相关字段），未核销可改并重算单据金额。
//!
//! 金额一律整数分；`amount_cents` 为 0 的读数按「单据金额必须为正」拒绝（不静默开 0 元单）。

use chrono::{Datelike, NaiveDate, SecondsFormat, Utc};
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};

use crate::utils::paths::AppPaths;
use crate::{CoreError, Result};

use super::documents::{self, Document, DocumentInput};
use super::new_id;

/// 电表全列（与 `SCHEMA_METER` 建表顺序一致）。
const METER_COLS: &str =
    "id, meter_no, project_code, price, ratio, read_cycle, status, remark, created_at, updated_at";

/// 读数全列。
const READING_COLS: &str = "id, meter_id, period, prev_reading, curr_reading, price_snapshot, \
                            ratio_snapshot, share_ratio, document_id, voucher_id, note, \
                            created_at, updated_at";

/// 电表。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Meter {
    pub id: String,
    pub meter_no: String,
    pub project_code: String,
    /// 电价（元/度）；`None` = 未定价，此时录读数会被拒
    pub price: Option<f64>,
    /// 倍率（互感器倍率）；必须 > 0
    pub ratio: f64,
    pub read_cycle: String,
    pub status: String,
    pub remark: String,
    pub created_at: String,
    pub updated_at: String,
}

/// 建 / 改电表入参（改电表是整体替换；`ratio` 缺省 1）。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct MeterInput {
    pub meter_no: String,
    pub project_code: String,
    pub price: Option<f64>,
    pub ratio: Option<f64>,
    pub read_cycle: String,
    pub status: String,
    pub remark: String,
}

/// 一条读数（含录入时快照）。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Reading {
    pub id: String,
    pub meter_id: String,
    pub period: String,
    pub prev_reading: f64,
    pub curr_reading: f64,
    pub price_snapshot: f64,
    pub ratio_snapshot: f64,
    pub share_ratio: f64,
    /// 读数自动生成的电费应收单；正常流程下必非空
    pub document_id: Option<String>,
    pub voucher_id: Option<i64>,
    pub note: String,
    pub created_at: String,
    pub updated_at: String,
}

/// 读数 + 视图派生的三个金额（服务层不重算，原样透传 `v_meter_period`）。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReadingView {
    pub reading: Reading,
    pub quantity: f64,
    pub amount_cents: i64,
    pub share_cents: i64,
}

/// 录读数入参。
///
/// `party_code` 是**手选的往来对象**，缺了直接拒——电费单必须挂在具体客户/单位上，
/// 服务层不替用户挑默认往来对象。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct ReadingInput {
    pub meter_id: String,
    /// 账期 `YYYY-MM`
    pub period: String,
    pub prev_reading: f64,
    pub curr_reading: f64,
    pub party_code: String,
    pub note: String,
}

/// 改读数入参（只允许改上月/本月读数与备注；电价与分成是快照，改不了）。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct ReadingUpdate {
    pub prev_reading: Option<f64>,
    pub curr_reading: Option<f64>,
    /// `Some("")` = 清空备注；`None` = 不改
    pub note: Option<String>,
}

/// 读数列表筛选。
///
/// 所有条件都在 SQL 里下推（`#111` 的教训：先全查再内存过滤，遇到默认上限就会
/// 静默少算）。电站走子查询 `meter_readings.meter_id IN (SELECT id FROM meters …)`，
/// 期间走 `period >= from AND period < to`（左闭右开、按 `YYYY-MM` 整月比较，
/// 与 `aggregate::Period` 同语义）。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct ReadingFilter {
    pub meter_id: Option<String>,
    /// 账期 `YYYY-MM`（精确）
    pub period: Option<String>,
    /// 电站编码（经电表所属电站过滤）
    pub project_code: Option<String>,
    /// 账期区间起点（含该月），`YYYY-MM`
    pub period_from: Option<String>,
    /// 账期区间终点（**含该月**，内部换算成次月的右开边界，与 `aggregate::Period.to` 同语义），
    /// `YYYY-MM`
    pub period_to: Option<String>,
    pub limit: Option<usize>,
}

/// 读数列表一次最多返回多少行；超过**报错**，不静默截断（同 `#110` 的处置口径）。
pub const METER_READING_MAX_ROWS: usize = 2000;

/// 电表 + 读数统计（列表页显示「已录 N 期、最近 YYYY-MM」用）。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MeterListItem {
    #[serde(flatten)]
    pub meter: Meter,
    /// 该表已有几期读数
    pub reading_count: i64,
    /// 最近一期账期（`MAX(period)`）；没有读数时为 `None`
    pub last_period: Option<String>,
}

fn now() -> String {
    Utc::now().to_rfc3339_opts(SecondsFormat::Millis, true)
}

/// 账期必须是 `YYYY-MM`，且月份在 1..=12（不借 SQLite 的宽松日期函数）。
fn validate_period(value: &str) -> Result<String> {
    let text = value.trim();
    let bytes = text.as_bytes();
    let shape_ok = bytes.len() == 7
        && bytes[4] == b'-'
        && bytes[..4].iter().all(u8::is_ascii_digit)
        && bytes[5..].iter().all(u8::is_ascii_digit);
    if !shape_ok {
        return Err(CoreError::Invalid(format!(
            "账期「{text}」格式应为 YYYY-MM（例如 2026-11）"
        )));
    }
    let month: u32 = text[5..]
        .parse()
        .map_err(|_| CoreError::Invalid(format!("账期「{text}」的月份应为 01–12")))?;
    if !(1..=12).contains(&month) {
        return Err(CoreError::Invalid(format!(
            "账期「{text}」的月份应为 01–12"
        )));
    }
    Ok(text.to_string())
}

/// 账期所在月最后一天（电费单的单据日期用月末，与「这个月的电费用」对得上）。
fn period_end(period: &str) -> Result<String> {
    let first = format!("{period}-01");
    let day = NaiveDate::parse_from_str(&first, "%Y-%m-%d")
        .map_err(|_| CoreError::Invalid(format!("账期「{period}」不是有效日期")))?;
    let (next_year, next_month) = if day.month() == 12 {
        (day.year() + 1, 1)
    } else {
        (day.year(), day.month() + 1)
    };
    let next_first = NaiveDate::from_ymd_opt(next_year, next_month, 1)
        .ok_or_else(|| CoreError::Invalid(format!("账期「{period}」不是有效日期")))?;
    let last = next_first.pred_opt().unwrap_or(next_first);
    Ok(last.format("%Y-%m-%d").to_string())
}

/// 下一个自然月（`YYYY-MM` → `YYYY-MM`），用于把「终点（不含）」转成 SQL 比较值。
fn next_month(month: &str) -> Result<String> {
    let year: i32 = month[..4]
        .parse()
        .map_err(|_| CoreError::Invalid(format!("账期「{month}」的年份应为四位数字")))?;
    let m: u32 = month[5..]
        .parse()
        .map_err(|_| CoreError::Invalid(format!("账期「{month}」的月份应为两位数字")))?;
    let (year, m) = if m == 12 {
        (year + 1, 1)
    } else {
        (year, m + 1)
    };
    Ok(format!("{year:04}-{m:02}"))
}

/// 账期区间：`from` 含该月、`to` 含该月（换算成 `次月` 作右开边界），
/// 与 `aggregate::Period` 的 `from`/`to` 同语义，避免同一套参数在两处口径不一。
fn period_window(filter: &ReadingFilter) -> Result<(Option<String>, Option<String>)> {
    let from = match filter
        .period_from
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        None => None,
        Some(value) => Some(validate_period(value)?),
    };
    let to_exclusive = match filter
        .period_to
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        None => None,
        Some(value) => Some(next_month(&validate_period(value)?)?),
    };
    if let (Some(f), Some(t)) = (&from, &to_exclusive) {
        if f >= t {
            return Err(CoreError::Invalid(format!(
                "账期区间非法：起点 {f} 不早于终点 {t}（区间为左闭右开，终点那一期不含）"
            )));
        }
    }
    Ok((from, to_exclusive))
}

fn row_meter(r: &rusqlite::Row<'_>) -> rusqlite::Result<Meter> {
    Ok(Meter {
        id: r.get(0)?,
        meter_no: r.get(1)?,
        project_code: r.get(2)?,
        price: r.get(3)?,
        ratio: r.get(4)?,
        read_cycle: r.get(5)?,
        status: r.get(6)?,
        remark: r.get(7)?,
        created_at: r.get(8)?,
        updated_at: r.get(9)?,
    })
}

fn row_reading(r: &rusqlite::Row<'_>) -> rusqlite::Result<Reading> {
    Ok(Reading {
        id: r.get(0)?,
        meter_id: r.get(1)?,
        period: r.get(2)?,
        prev_reading: r.get(3)?,
        curr_reading: r.get(4)?,
        price_snapshot: r.get(5)?,
        ratio_snapshot: r.get(6)?,
        share_ratio: r.get(7)?,
        document_id: r.get(8)?,
        voucher_id: r.get(9)?,
        note: r.get(10)?,
        created_at: r.get(11)?,
        updated_at: r.get(12)?,
    })
}

/// 建电表。
pub fn create_meter(conn: &Connection, input: &MeterInput) -> Result<Meter> {
    let meter_no = input.meter_no.trim();
    if meter_no.is_empty() {
        return Err(CoreError::RequiredMissing(vec!["电表表号".to_string()]));
    }
    let ratio = input.ratio.unwrap_or(1.0);
    if ratio <= 0.0 {
        return Err(CoreError::Invalid(format!(
            "电表 {meter_no} 的倍率必须大于 0（收到 {ratio}）"
        )));
    }
    if let Some(price) = input.price {
        if price < 0.0 {
            return Err(CoreError::Invalid(format!(
                "电表 {meter_no} 的电价不能为负（收到 {price}）"
            )));
        }
    }
    let at = now();
    let id = new_id("meter");
    conn.execute(
        "INSERT INTO meters (id, meter_no, project_code, price, ratio, read_cycle, status, remark, created_at, updated_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
        params![
            id,
            meter_no,
            input.project_code.trim(),
            input.price,
            ratio,
            if input.read_cycle.trim().is_empty() {
                "month"
            } else {
                input.read_cycle.trim()
            },
            if input.status.trim().is_empty() {
                "active"
            } else {
                input.status.trim()
            },
            input.remark.trim(),
            at,
            at
        ],
    )
    .map_err(|e| readable_meter_conflict(e, meter_no))?;
    get_meter(conn, &id)
}

/// 改电表（整体替换）。已有读数时改电价只影响**之后**的读数（历史靠快照）。
pub fn update_meter(conn: &Connection, id: &str, input: &MeterInput) -> Result<Meter> {
    let old = get_meter(conn, id)?;
    let meter_no = input.meter_no.trim();
    if meter_no.is_empty() {
        return Err(CoreError::RequiredMissing(vec!["电表表号".to_string()]));
    }
    let ratio = input.ratio.unwrap_or(old.ratio);
    if ratio <= 0.0 {
        return Err(CoreError::Invalid(format!(
            "电表 {meter_no} 的倍率必须大于 0（收到 {ratio}）"
        )));
    }
    if let Some(price) = input.price {
        if price < 0.0 {
            return Err(CoreError::Invalid(format!(
                "电表 {meter_no} 的电价不能为负（收到 {price}）"
            )));
        }
    }
    conn.execute(
        "UPDATE meters SET meter_no = ?1, project_code = ?2, price = ?3, ratio = ?4,
                read_cycle = ?5, status = ?6, remark = ?7, updated_at = ?8
          WHERE id = ?9",
        params![
            meter_no,
            input.project_code.trim(),
            input.price,
            ratio,
            if input.read_cycle.trim().is_empty() {
                old.read_cycle.as_str()
            } else {
                input.read_cycle.trim()
            },
            if input.status.trim().is_empty() {
                old.status.as_str()
            } else {
                input.status.trim()
            },
            input.remark.trim(),
            now(),
            id
        ],
    )
    .map_err(|e| readable_meter_conflict(e, meter_no))?;
    get_meter(conn, id)
}

pub fn find_meter(conn: &Connection, id: &str) -> Result<Option<Meter>> {
    Ok(conn
        .query_row(
            &format!("SELECT {METER_COLS} FROM meters WHERE id = ?1"),
            params![id],
            row_meter,
        )
        .optional()?)
}

pub fn get_meter(conn: &Connection, id: &str) -> Result<Meter> {
    find_meter(conn, id)?.ok_or_else(|| CoreError::NotFound(format!("电表 {id} 不存在")))
}

/// 按表号取电表（读数入参允许直接给表号）。
pub fn find_meter_by_no(conn: &Connection, meter_no: &str) -> Result<Option<Meter>> {
    Ok(conn
        .query_row(
            &format!("SELECT {METER_COLS} FROM meters WHERE meter_no = ?1"),
            params![meter_no.trim()],
            row_meter,
        )
        .optional()?)
}

/// 电表列表（可按电站过滤）。
pub fn list_meters(conn: &Connection, project_code: Option<&str>) -> Result<Vec<Meter>> {
    let project = project_code.map(str::trim).filter(|s| !s.is_empty());
    let mut stmt = conn.prepare(&format!(
        "SELECT {METER_COLS} FROM meters
          WHERE (?1 IS NULL OR project_code = ?1)
          ORDER BY meter_no"
    ))?;
    let rows = stmt.query_map(params![project], row_meter)?;
    let mut out = Vec::new();
    for row in rows {
        out.push(row?);
    }
    Ok(out)
}

/// 电表列表 + 读数统计：一条 `LEFT JOIN` 聚合出「几期、最近一期」，不做 N+1。
pub fn list_meters_with_stats(
    conn: &Connection,
    project_code: Option<&str>,
) -> Result<Vec<MeterListItem>> {
    let project = project_code.map(str::trim).filter(|s| !s.is_empty());
    let mut stmt = conn.prepare(
        "SELECT m.id, m.meter_no, m.project_code, m.price, m.ratio, m.read_cycle, m.status,
                m.remark, m.created_at, m.updated_at,
                COUNT(r.id) AS reading_count, MAX(r.period) AS last_period
           FROM meters m
           LEFT JOIN meter_readings r ON r.meter_id = m.id
          WHERE (?1 IS NULL OR m.project_code = ?1)
          GROUP BY m.id
          ORDER BY m.meter_no",
    )?;
    let rows = stmt.query_map(params![project], |r| {
        Ok(MeterListItem {
            meter: row_meter(r)?,
            reading_count: r.get(10)?,
            last_period: r.get(11)?,
        })
    })?;
    let mut out = Vec::new();
    for row in rows {
        out.push(row?);
    }
    Ok(out)
}

/// `meter_no` / `(meter_id, period)` 唯一约束翻人话。
fn readable_meter_conflict(e: rusqlite::Error, meter_no: &str) -> CoreError {
    if let rusqlite::Error::SqliteFailure(err, _) = &e {
        if err.code == rusqlite::ErrorCode::ConstraintViolation {
            return CoreError::Invalid(format!("电表表号「{meter_no}」已存在，请换一个表号"));
        }
    }
    CoreError::Db(e)
}

/// 读一条视图行拿三公式结果（服务层唯一取数口，绝不自己乘）。
fn view_row(conn: &Connection, meter_no: &str, period: &str) -> Result<(f64, i64, i64)> {
    conn.query_row(
        "SELECT quantity, amount_cents, share_cents FROM v_meter_period
          WHERE meter_no = ?1 AND period = ?2",
        params![meter_no, period],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
    )
    .optional()?
    .ok_or_else(|| CoreError::NotFound(format!("读数 {meter_no} {period} 的视图行不存在")))
}

/// 电站分成比例（`projects.share_ratio`；电站没登记或没配则为 0 = 不分成）。
fn share_ratio_of(conn: &Connection, project_code: &str) -> Result<f64> {
    let code = project_code.trim();
    if code.is_empty() {
        return Ok(0.0);
    }
    let ratio: Option<f64> = conn
        .query_row(
            "SELECT share_ratio FROM projects WHERE code = ?1",
            params![code],
            |r| r.get(0),
        )
        .optional()?;
    let ratio = ratio.unwrap_or(0.0);
    if !(0.0..=1.0).contains(&ratio) {
        return Err(CoreError::Invalid(format!(
            "电站 {code} 的分成比例必须在 0–1 之间（收到 {ratio}），请先在主数据里改对"
        )));
    }
    Ok(ratio)
}

pub fn find_reading(conn: &Connection, id: &str) -> Result<Option<Reading>> {
    Ok(conn
        .query_row(
            &format!("SELECT {READING_COLS} FROM meter_readings WHERE id = ?1"),
            params![id],
            row_reading,
        )
        .optional()?)
}

pub fn get_reading(conn: &Connection, id: &str) -> Result<Reading> {
    find_reading(conn, id)?.ok_or_else(|| CoreError::NotFound(format!("读数 {id} 不存在")))
}

/// 读数列表（电表 / 电站 / 精确账期 / 账期区间全部在 SQL 下推）。
///
/// 超过 [`METER_READING_MAX_ROWS`] 行直接报错——静默截断会让「区间少算几期」
/// 看起来像「那几期没录」，这是 #110/#111 同一类错。
pub fn list_readings(conn: &Connection, filter: &ReadingFilter) -> Result<Vec<Reading>> {
    let meter = filter
        .meter_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let period = match filter
        .period
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        None => None,
        Some(value) => Some(validate_period(value)?),
    };
    let project = filter
        .project_code
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let (from, to_exclusive) = period_window(filter)?;

    const FROM_WHERE: &str = " FROM meter_readings
          WHERE (?1 IS NULL OR meter_id = ?1)
            AND (?2 IS NULL OR period = ?2)
            AND (?3 IS NULL OR meter_id IN (SELECT id FROM meters WHERE project_code = ?3))
            AND (?4 IS NULL OR period >= ?4)
            AND (?5 IS NULL OR period <  ?5)";

    let total: i64 = conn.query_row(
        &format!("SELECT COUNT(*){FROM_WHERE}"),
        params![meter, period, project, from, to_exclusive],
        |r| r.get(0),
    )?;
    if total as usize > METER_READING_MAX_ROWS {
        return Err(CoreError::Invalid(format!(
            "读数行数 {total} 超过单次上限 {METER_READING_MAX_ROWS}；请用 from/to（账期区间）             或电表表号缩小范围再查（静默截断会让区间少算几期，看起来像没录）"
        )));
    }

    // 不给 limit 时按上限取满：默认 500 会让 520 条读数悄悄少 20 条（#111 同类）。
    let limit = filter
        .limit
        .unwrap_or(METER_READING_MAX_ROWS)
        .clamp(1, METER_READING_MAX_ROWS);
    let sql =
        format!("SELECT {READING_COLS}{FROM_WHERE} ORDER BY period DESC, created_at DESC LIMIT ?6");
    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt.query_map(
        params![meter, period, project, from, to_exclusive, limit as i64],
        row_reading,
    )?;
    let mut out = Vec::new();
    for row in rows {
        out.push(row?);
    }
    Ok(out)
}

/// 录读数 → 自动开电费应收单 → 回填 `document_id`（同一事务）。
///
/// 校验全部在**写库之前**做完，任何一条不过都零写入（单据表与读数表都不动）。
pub fn create_reading(conn: &Connection, input: &ReadingInput) -> Result<ReadingView> {
    let meter = {
        let by_id = input.meter_id.trim();
        if by_id.is_empty() {
            return Err(CoreError::RequiredMissing(vec!["电表".to_string()]));
        }
        find_meter(conn, by_id)?.ok_or_else(|| {
            CoreError::NotFound(format!("电表 {by_id} 不存在（读数必须挂在已登记的电表上）"))
        })?
    };
    let period = validate_period(&input.period)?;
    let price = meter.price.ok_or_else(|| {
        CoreError::Invalid(format!(
            "电表 {} 还没定价，不能录读数；请先在电表资料里填电价（元/度）",
            meter.meter_no
        ))
    })?;
    if price <= 0.0 {
        return Err(CoreError::Invalid(format!(
            "电表 {} 的电价为 {price}，必须大于 0 才能开电费单",
            meter.meter_no
        )));
    }
    if meter.ratio <= 0.0 {
        return Err(CoreError::Invalid(format!(
            "电表 {} 的倍率为 {}，必须大于 0 才能开电费单",
            meter.meter_no, meter.ratio
        )));
    }
    if input.curr_reading < input.prev_reading {
        return Err(CoreError::Invalid(format!(
            "电表 {} 的 {period} 本期读数 {} 小于上期 {}（表倒走），请核对后重录",
            meter.meter_no, input.curr_reading, input.prev_reading
        )));
    }
    let party_code = input.party_code.trim();
    if party_code.is_empty() {
        return Err(CoreError::RequiredMissing(vec![
            "往来对象（party_code，电费单要挂在具体客户/单位上，不能留空）".to_string(),
        ]));
    }
    let share_ratio = share_ratio_of(conn, &meter.project_code)?;

    let tx = if conn.is_autocommit() {
        Some(conn.unchecked_transaction()?)
    } else {
        None
    };
    let work = |c: &Connection| -> Result<ReadingView> {
        let at = now();
        let reading_id = new_id("rdg");
        c.execute(
            "INSERT INTO meter_readings
             (id, meter_id, period, prev_reading, curr_reading, price_snapshot, ratio_snapshot,
              share_ratio, document_id, voucher_id, note, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, NULL, NULL, ?9, ?10, ?10)",
            params![
                reading_id,
                meter.id,
                period,
                input.prev_reading,
                input.curr_reading,
                price,
                meter.ratio,
                share_ratio,
                input.note.trim(),
                at
            ],
        )
        .map_err(|e| readable_reading_conflict(e, &meter.meter_no, &period))?;

        // 电费金额只从视图取，服务层不乘一遍（口径唯一）。
        let (_, amount_cents, _) = view_row(c, &meter.meter_no, &period)?;
        if amount_cents <= 0 {
            return Err(CoreError::Invalid(format!(
                "电表 {} 的 {period} 读数算出的电费为 {amount_cents} 分（{:.2} 元），\
                 不能开 0 元单据；请检查读数差、倍率与电价",
                meter.meter_no,
                amount_cents as f64 / 100.0
            )));
        }
        let doc = documents::create(
            c,
            &DocumentInput {
                direction: "receivable".to_string(),
                biz_type: "电费".to_string(),
                doc_date: period_end(&period)?,
                party_code: party_code.to_string(),
                project_code: meter.project_code.clone(),
                amount_cents,
                source_doc_ref: format!("meter_reading:{reading_id}"),
                note: input.note.trim().to_string(),
                ..Default::default()
            },
        )?;
        c.execute(
            "UPDATE meter_readings SET document_id = ?1 WHERE id = ?2",
            params![doc.id, reading_id],
        )?;
        let reading = get_reading(c, &reading_id)?;
        let (quantity, amount_cents, share_cents) = view_row(c, &meter.meter_no, &period)?;
        Ok(ReadingView {
            reading,
            quantity,
            amount_cents,
            share_cents,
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

/// 同表同月的唯一约束翻人话。
fn readable_reading_conflict(e: rusqlite::Error, meter_no: &str, period: &str) -> CoreError {
    if let rusqlite::Error::SqliteFailure(err, _) = &e {
        if err.code == rusqlite::ErrorCode::ConstraintViolation {
            return CoreError::Invalid(format!(
                "电表 {meter_no} 的 {period} 读数已录过（同表同月只能一条），请改那一条或换月份"
            ));
        }
    }
    CoreError::Db(e)
}

/// 改读数：已核销只能改 `note`；未核销可改读数并重算电费单金额（电费仍从视图取）。
pub fn update_reading(
    conn: &Connection,
    paths: &AppPaths,
    id: &str,
    update: &ReadingUpdate,
) -> Result<ReadingView> {
    let old = get_reading(conn, id)?;
    let meter = get_meter(conn, &old.meter_id)?;
    let settled = match old.document_id.as_deref() {
        Some(doc_id) => documents::settled_cents(conn, doc_id)?,
        None => 0,
    };
    let wants_amount_change = update.prev_reading.is_some() || update.curr_reading.is_some();
    if settled > 0 && wants_amount_change {
        return Err(CoreError::Invalid(format!(
            "电表 {} 的 {} 读数已开的电费单已核销 {settled} 分（{:.2} 元），不能改上月/本月读数；\
             只能改备注，金额要变请先反核销",
            meter.meter_no,
            old.period,
            settled as f64 / 100.0
        )));
    }
    let prev = update.prev_reading.unwrap_or(old.prev_reading);
    let curr = update.curr_reading.unwrap_or(old.curr_reading);
    if curr < prev {
        return Err(CoreError::Invalid(format!(
            "电表 {} 的 {} 本期读数 {curr} 小于上期 {prev}（表倒走），请核对",
            meter.meter_no, old.period
        )));
    }
    let note = match &update.note {
        Some(value) => value.trim().to_string(),
        None => old.note.clone(),
    };

    let tx = if conn.is_autocommit() {
        Some(conn.unchecked_transaction()?)
    } else {
        None
    };
    let work = |c: &Connection| -> Result<ReadingView> {
        c.execute(
            "UPDATE meter_readings
                SET prev_reading = ?1, curr_reading = ?2, note = ?3, updated_at = ?4
              WHERE id = ?5",
            params![prev, curr, note, now(), id],
        )?;
        let (_, amount_cents, _) = view_row(c, &meter.meter_no, &old.period)?;
        if let Some(doc_id) = old.document_id.as_deref() {
            let doc = documents::get(c, doc_id)?;
            if doc.amount_cents != amount_cents {
                if amount_cents <= 0 {
                    return Err(CoreError::Invalid(format!(
                        "电表 {} 的 {} 读数改后电费为 {amount_cents} 分，不能开非正金额单据；\
                         请删掉这条读数重录",
                        meter.meter_no, old.period
                    )));
                }
                documents::update(c, paths, doc_id, &doc_input_with_amount(&doc, amount_cents))?;
            }
        }
        let reading = get_reading(c, id)?;
        let (quantity, amount_cents, share_cents) = view_row(c, &meter.meter_no, &old.period)?;
        Ok(ReadingView {
            reading,
            quantity,
            amount_cents,
            share_cents,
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

/// 把单据原样搬回建单入参，只换金额（改单是整体替换，必须给全字段）。
fn doc_input_with_amount(doc: &Document, amount_cents: i64) -> DocumentInput {
    DocumentInput {
        direction: doc.direction.clone(),
        biz_type: doc.biz_type.clone(),
        sub_type: doc.sub_type.clone(),
        doc_date: doc.doc_date.clone(),
        due_date: doc.due_date.clone(),
        party_code: doc.party_code.clone(),
        project_code: doc.project_code.clone(),
        amount_cents,
        adj_cents: doc.adj_cents,
        adj_reason: doc.adj_reason.clone(),
        invoice_no: doc.invoice_no.clone(),
        invoice_date: doc.invoice_date.clone(),
        ticket_type: doc.ticket_type.clone(),
        quantity: doc.quantity,
        unit: doc.unit.clone(),
        material_name: doc.material_name.clone(),
        gl_voucher_no: doc.gl_voucher_no.clone(),
        archive_status: doc.archive_status.clone(),
        archive_date: doc.archive_date.clone(),
        archive_location: doc.archive_location.clone(),
        voucher_id: doc.voucher_id,
        source_doc_ref: doc.source_doc_ref.clone(),
        note: doc.note.clone(),
        // P6：台账编号随单搬（改单整体替换时不带会丢），与 doc.ledger_no 保持同值。
        ledger_no: doc.ledger_no.clone(),
    }
}

/// 删读数：已核销拒删；未核销连它开的电费单一起删（同一事务，不留孤儿单）。
pub fn delete_reading(conn: &Connection, id: &str) -> Result<()> {
    let old = get_reading(conn, id)?;
    let meter = get_meter(conn, &old.meter_id)?;
    if let Some(doc_id) = old.document_id.as_deref() {
        let settled = documents::settled_cents(conn, doc_id)?;
        if settled > 0 {
            return Err(CoreError::Invalid(format!(
                "电表 {} 的 {} 读数已开的电费单已核销 {settled} 分（{:.2} 元），不能删读数；\
                 请先反核销，再删读数",
                meter.meter_no,
                old.period,
                settled as f64 / 100.0
            )));
        }
    }

    let tx = if conn.is_autocommit() {
        Some(conn.unchecked_transaction()?)
    } else {
        None
    };
    let work = |c: &Connection| -> Result<()> {
        // 单据服务没有删除入口（单据只走核销/反核销）；这里是「读数撤销」的收尾，
        // 删除范围严格限定在本读数自己开的那一张、且已确认未核销。
        if let Some(doc_id) = old.document_id.as_deref() {
            c.execute("DELETE FROM documents WHERE id = ?1", params![doc_id])?;
        }
        c.execute("DELETE FROM meter_readings WHERE id = ?1", params![id])?;
        Ok(())
    };
    match &tx {
        Some(t) => work(t)?,
        None => work(conn)?,
    }
    if let Some(t) = tx {
        t.commit()?;
    }
    Ok(())
}

/// 取一条读数连同视图金额（给界面/核销参考）。
pub fn reading_view(conn: &Connection, id: &str) -> Result<ReadingView> {
    let reading = get_reading(conn, id)?;
    let meter = get_meter(conn, &reading.meter_id)?;
    let (quantity, amount_cents, share_cents) = view_row(conn, &meter.meter_no, &reading.period)?;
    Ok(ReadingView {
        reading,
        quantity,
        amount_cents,
        share_cents,
    })
}

#[cfg(test)]
mod tests {
    use super::{period_end, validate_period};

    #[test]
    fn period_requires_yyyy_mm_with_real_month() {
        assert_eq!(validate_period(" 2026-11 ").unwrap(), "2026-11");
        assert_eq!(validate_period("2026-01").unwrap(), "2026-01");
        for bad in [
            "2026-13",
            "2026-00",
            "2026-1",
            "26-11",
            "2026/11",
            "2026-11-01",
            "",
        ] {
            let err = validate_period(bad).expect_err(bad);
            assert!(
                err.to_string().contains("账期") || err.to_string().contains("YYYY-MM"),
                "{bad} → {err}"
            );
        }
    }

    #[test]
    fn period_end_is_month_end() {
        assert_eq!(period_end("2026-02").unwrap(), "2026-02-28");
        assert_eq!(period_end("2024-02").unwrap(), "2024-02-29");
        assert_eq!(period_end("2026-04").unwrap(), "2026-04-30");
        assert_eq!(period_end("2026-12").unwrap(), "2026-12-31");
    }
}

//! P3 电表与读数命令层：电表增改查停用、读数录改删、电表期间查视图。
//!
//! 边界（与 P2 `aggregate.rs` 同一条铁律）：本层只做三件事——
//! ① 解包参数；② 把 api 侧入参形状转成服务层入参（`from`/`to` → `Period`）；
//! ③ 错误码映射。业务一律调 `voucher_core::services::{meters, aggregate}`。
//! **电量 / 电费 / 分成三个公式只在 `v_meter_period` 里算**，本层不复算、不拼金额 SQL；
//! `amountCents` / `shareCents` 一律是视图原值（整数分），服务层返回什么就透传什么。
//!
//! 错误码：契约要求电表命令的参数类错误统一报 `invalid_args`（服务层 `Invalid` /
//! `RequiredMissing`；后者把缺的字段名放 `fields`），`NotFound` 报 `not_found`，
//! 其余沿用 `ApiError::from_core` 的全局映射——不新造错误码、不改全局映射表
//! （全局映射保持 P1/P2 命令的既有口径，前端既有分支不受影响）。
//!
//! 两处「服务层没提供、本层也不许越界」的取舍，均写在这里备查：
//! - `meter_list` 的 `readingCount` / `lastPeriod`：服务层 `list_meters` 不返回读数统计，
//!   本层不拼 SQL 补，故省掉这两个字段（契约允许）；
//! - 读数的电价 / 倍率 / 分成是**快照**，服务层只从 `meters` 与 `projects` 取，
//!   不接受逐条覆盖；`meter_reading_upsert` 收到 `price` / `ratio` / `shareRatio`
//!   非空时直接报 `invalid_args` 并指路，不静默丢参数。

use std::collections::HashSet;

use serde::Deserialize;
use serde_json::{json, Value};

use voucher_core::services::aggregate as agg;
use voucher_core::services::meters as svc;
use voucher_core::CoreError;

use crate::{to_value, ApiError, ApiResult, CoreContext};

/// 服务层错误 → 命令层错误码（契约口径：参数类 → `invalid_args`，其余沿用全局映射）。
fn map_core(e: CoreError) -> ApiError {
    match &e {
        CoreError::Invalid(_) | CoreError::RequiredMissing(_) => {
            let mut err = ApiError::from_core(e);
            err.code = "invalid_args";
            err
        }
        _ => ApiError::from_core(e),
    }
}

/// 空串与纯空白一律当没传（前端下拉未选时习惯送 `""`）。
fn trimmed(value: Option<String>) -> Option<String> {
    value
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

// ---------------------------------------------------------------------------
// 电表
// ---------------------------------------------------------------------------

/// `meter_list` 入参：`projectCode` / `status` / `limit` 都可选。
#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct MeterQuery {
    pub project_code: Option<String>,
    pub status: Option<String>,
    pub limit: Option<usize>,
}

/// `meter_create` 入参。
#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct MeterCreate {
    pub meter_no: String,
    pub project_code: String,
    pub price: Option<f64>,
    pub ratio: Option<f64>,
    pub read_cycle: Option<String>,
    pub remark: Option<String>,
}

/// `meter_update` 入参：只给要改的字段，缺省字段保持原值。
///
/// 注意 `price` 只能改成另一个数，**不能清空**（`null` 视作「不改」）；
/// 清电价属于口径决定，P3 不做。
#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct MeterUpdate {
    pub id: String,
    pub meter_no: Option<String>,
    pub project_code: Option<String>,
    pub price: Option<f64>,
    pub ratio: Option<f64>,
    pub read_cycle: Option<String>,
    pub status: Option<String>,
    pub remark: Option<String>,
}

/// 电表列表（可按电站 / 状态过滤；服务层只管电站，状态与条数在本层收口）。
pub fn list(ctx: &CoreContext, query: MeterQuery) -> ApiResult<Value> {
    let project = trimmed(query.project_code);
    let status = trimmed(query.status);
    let mut meters = ctx
        .db
        .with_conn(|conn| svc::list_meters(conn, project.as_deref()))
        .map_err(map_core)?;
    if let Some(want) = &status {
        meters.retain(|m| &m.status == want);
    }
    if let Some(limit) = query.limit {
        meters.truncate(limit.clamp(1, 2000));
    }
    Ok(json!({ "meters": meters }))
}

/// 建电表。`ratio` 缺省 1、`status` 缺省 `active`、`read_cycle` 缺省 `month`，均由服务层定。
pub fn create(ctx: &CoreContext, req: MeterCreate) -> ApiResult<Value> {
    let input = svc::MeterInput {
        meter_no: req.meter_no,
        project_code: req.project_code,
        price: req.price,
        ratio: req.ratio,
        read_cycle: req.read_cycle.unwrap_or_default(),
        status: String::new(),
        remark: req.remark.unwrap_or_default(),
    };
    let meter = ctx
        .db
        .with_conn(|conn| svc::create_meter(conn, &input))
        .map_err(map_core)?;
    to_value(meter)
}

/// 改电表：整体替换语义由服务层负责，本层先把缺省字段填成旧值，
/// 避免「只改倍率」把电价、状态、备注一起清空。
pub fn update(ctx: &CoreContext, req: MeterUpdate) -> ApiResult<Value> {
    let meter = ctx
        .db
        .with_conn(|conn| {
            let old = svc::get_meter(conn, req.id.trim())?;
            let input = svc::MeterInput {
                meter_no: trimmed(req.meter_no).unwrap_or_else(|| old.meter_no.clone()),
                project_code: trimmed(req.project_code).unwrap_or_else(|| old.project_code.clone()),
                price: req.price.or(old.price),
                ratio: req.ratio.or(Some(old.ratio)),
                read_cycle: trimmed(req.read_cycle).unwrap_or_else(|| old.read_cycle.clone()),
                status: trimmed(req.status).unwrap_or_else(|| old.status.clone()),
                remark: trim_allow_empty(req.remark, &old.remark),
            };
            svc::update_meter(conn, &old.id, &input)
        })
        .map_err(map_core)?;
    to_value(meter)
}

/// 停用电表：写 `status='inactive'`，**不物理删**——历史读数与它开的电费单都还挂着。
pub fn deactivate(ctx: &CoreContext, id: String) -> ApiResult<Value> {
    let meter = ctx
        .db
        .with_conn(|conn| {
            let old = svc::get_meter(conn, id.trim())?;
            let input = svc::MeterInput {
                meter_no: old.meter_no.clone(),
                project_code: old.project_code.clone(),
                price: old.price,
                ratio: Some(old.ratio),
                read_cycle: old.read_cycle.clone(),
                status: "inactive".to_string(),
                remark: old.remark.clone(),
            };
            svc::update_meter(conn, &old.id, &input)
        })
        .map_err(map_core)?;
    to_value(meter)
}

/// 备注是唯一允许被清空的文本字段：传了（含空串）就照传，没传才保留旧值。
fn trim_allow_empty(value: Option<String>, fallback: &str) -> String {
    match value {
        Some(text) => text.trim().to_string(),
        None => fallback.to_string(),
    }
}

// ---------------------------------------------------------------------------
// 读数
// ---------------------------------------------------------------------------

/// `meter_reading_list` 入参。
///
/// 契约键是 `meterNo` / `projectCode` / `from` / `to` / `limit`；`meterId` 与
/// 单个 `period` 同时接受（前端 P2 起就用 `period: "YYYY-MM"`，不破坏既有调用）。
#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct ReadingQuery {
    pub meter_id: Option<String>,
    pub meter_no: Option<String>,
    pub project_code: Option<String>,
    /// 账期区间左端（`YYYY-MM`，含）
    pub from: Option<String>,
    /// 账期区间右端（`YYYY-MM`，不含）
    pub to: Option<String>,
    /// 单个账期（`YYYY-MM`，精确）
    pub period: Option<String>,
    pub limit: Option<usize>,
}

/// `meter_reading_upsert` 入参：同一电表同一账期已存在则改、不存在则录。
#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct ReadingUpsert {
    pub meter_id: String,
    /// 账期 `YYYY-MM`
    pub period: String,
    pub prev_reading: f64,
    pub curr_reading: f64,
    /// **必传**：电费单要挂在具体客户/单位上，本层不给默认值
    pub party_code: String,
    pub share_ratio: Option<f64>,
    pub note: Option<String>,
    pub price: Option<f64>,
    pub ratio: Option<f64>,
}

/// 读数列表。
///
/// 服务层 `list_readings` 只支持「电表 id + 单个账期」两个条件，电站与区间过滤
/// 在拿到行之后于内存里做（不拼 SQL、不碰金额）。因为服务层先把上限截到 500 条，
/// 电站/区间条件很窄时可能少显示——P3 的电表规模（几十只表）碰不到这个边界。
pub fn reading_list(ctx: &CoreContext, query: ReadingQuery) -> ApiResult<Value> {
    let rows = ctx
        .db
        .with_conn(|conn| {
            let meter_id = match trimmed(query.meter_no.clone()) {
                // 表号不存在按「没有读数」处理：列表语义不报 not_found
                Some(no) => match svc::find_meter_by_no(conn, &no)? {
                    Some(meter) => Some(meter.id),
                    None => return Ok(Vec::new()),
                },
                None => trimmed(query.meter_id.clone()),
            };
            let project_ids: Option<HashSet<String>> = match trimmed(query.project_code.clone()) {
                Some(code) => Some(
                    svc::list_meters(conn, Some(&code))?
                        .into_iter()
                        .map(|m| m.id)
                        .collect(),
                ),
                None => None,
            };
            let readings = svc::list_readings(
                conn,
                &svc::ReadingFilter {
                    meter_id,
                    period: None,
                    ..Default::default()
                },
            )?;
            let from = trimmed(query.from.clone());
            let to = trimmed(query.to.clone());
            let single = trimmed(query.period.clone());
            let mut out: Vec<svc::Reading> = readings
                .into_iter()
                .filter(|r| {
                    if let Some(p) = &single {
                        if &r.period != p {
                            return false;
                        }
                    }
                    if let Some(f) = &from {
                        if r.period.as_str() < f.as_str() {
                            return false;
                        }
                    }
                    if let Some(t) = &to {
                        if r.period.as_str() >= t.as_str() {
                            return false;
                        }
                    }
                    match &project_ids {
                        Some(ids) => ids.contains(&r.meter_id),
                        None => true,
                    }
                })
                .collect();
            if let Some(limit) = query.limit {
                out.truncate(limit.clamp(1, 2000));
            }
            Ok(out)
        })
        .map_err(map_core)?;
    Ok(json!({ "readings": rows }))
}

/// 录 / 改读数（同一电表同一账期唯一）。
///
/// 新建走服务层 `create_reading`（同一事务里开电费应收单并回填 `document_id`）；
/// 已有则走 `update_reading`（未核销可改读数并重算单据金额，已核销只能改备注）。
pub fn reading_upsert(ctx: &CoreContext, req: ReadingUpsert) -> ApiResult<Value> {
    let party_code = req.party_code.trim().to_string();
    if party_code.is_empty() {
        return Err(ApiError::plain(
            "invalid_args",
            "往来对象（partyCode）必填：电费单要挂在具体客户/单位上，不能留空",
        ));
    }
    if req.price.is_some() || req.ratio.is_some() || req.share_ratio.is_some() {
        return Err(ApiError::plain(
            "invalid_args",
            "读数的电价 / 倍率 / 分成是录入时的快照，只能取电表与项目的当前值，不能逐条覆盖；\
             要改电价请先 `meter_update` 改电表，要改分成请改项目资料",
        ));
    }
    let view = ctx
        .db
        .with_conn(|conn| {
            let existing = svc::list_readings(
                conn,
                &svc::ReadingFilter {
                    meter_id: Some(req.meter_id.trim().to_string()),
                    period: Some(req.period.clone()),
                    limit: Some(1),
                    ..Default::default()
                },
            )?
            .into_iter()
            .next();
            match existing {
                Some(reading) => {
                    svc::update_reading(
                        conn,
                        &ctx.paths,
                        &reading.id,
                        &svc::ReadingUpdate {
                            prev_reading: Some(req.prev_reading),
                            curr_reading: Some(req.curr_reading),
                            note: req.note.clone(),
                        },
                    )?;
                    svc::reading_view(conn, &reading.id)
                }
                None => svc::create_reading(
                    conn,
                    &svc::ReadingInput {
                        meter_id: req.meter_id.clone(),
                        period: req.period.clone(),
                        prev_reading: req.prev_reading,
                        curr_reading: req.curr_reading,
                        party_code,
                        note: req.note.unwrap_or_default(),
                    },
                ),
            }
        })
        .map_err(map_core)?;
    to_value(view)
}

/// 删读数：已核销会被服务层拒（`invalid_args`），本层只透传错误码。
pub fn reading_delete(ctx: &CoreContext, id: String) -> ApiResult<Value> {
    let id = id.trim().to_string();
    ctx.db
        .with_conn(|conn| svc::delete_reading(conn, &id))
        .map_err(map_core)?;
    Ok(json!({ "deleted": true, "id": id }))
}

// ---------------------------------------------------------------------------
// 电表期间（查 v_meter_period）
// ---------------------------------------------------------------------------

/// `meter_period_list` 入参：`{meterNo?, projectCode?, from?, to?, limit?}`。
///
/// 同时接受 `period` 的两种旧形状，避免破坏 P2 起的调用：
/// `"YYYY-MM"`（单月）与 `{from, to}`（区间，左闭右开由服务层 `Period` 决定）。
#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct PeriodQuery {
    pub meter_no: Option<String>,
    pub project_code: Option<String>,
    pub from: Option<String>,
    pub to: Option<String>,
    pub period: Option<Value>,
    pub limit: Option<usize>,
}

impl PeriodQuery {
    /// 把三种入参形状归一成 `Period` 需要的一对边界。
    fn range(&self) -> ApiResult<(Option<String>, Option<String>)> {
        let mut from = trimmed(self.from.clone());
        let mut to = trimmed(self.to.clone());
        match &self.period {
            None | Some(Value::Null) => {}
            Some(Value::String(text)) => {
                let text = text.trim();
                if !text.is_empty() {
                    // `Period` 把 `YYYY-MM` 的 `to` 展开成次月 1 日，故单月 = from/to 同值
                    from = Some(text.to_string());
                    to = Some(text.to_string());
                }
            }
            Some(Value::Object(map)) => {
                let take = |key: &str| {
                    map.get(key)
                        .and_then(Value::as_str)
                        .map(|v| v.trim().to_string())
                        .filter(|v| !v.is_empty())
                };
                from = from.or_else(|| take("from"));
                to = to.or_else(|| take("to"));
            }
            Some(_) => {
                return Err(ApiError::plain(
                    "invalid_args",
                    "参数 period 只接受 \"YYYY-MM\" 或 {from,to} 两种形状",
                ))
            }
        }
        Ok((from, to))
    }
}

/// 电表期间：电量 / 电费 / 分成三值都是 `v_meter_period` 的原值，本层只搬运。
pub fn period_list(ctx: &CoreContext, query: PeriodQuery) -> ApiResult<Value> {
    let (from, to) = query.range()?;
    let filter = agg::MeterPeriodFilter {
        meter_no: trimmed(query.meter_no),
        project_code: trimmed(query.project_code),
        period: agg::Period { from, to },
        limit: query.limit,
    };
    let rows = ctx
        .db
        .with_conn(|conn| agg::meter_period(conn, &filter))
        .map_err(map_core)?;
    to_value(rows)
}

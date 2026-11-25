//! W2 预检链路（v0.28）：只读守卫、整批判定。
//!
//! 本模块只在 `transport=Mock` 下运行：复用 W1 的分页拉取、索引、单号守卫和 09
//! 守卫，把「拉取 → 整批预检」串成可测试的链路；批二起逐条写入已退役。
//! 不包含真实 HTTP、生产写入、自动调度、删除/墓碑/三方合并。

use chrono::{DateTime, FixedOffset, NaiveDate, Utc};
use rusqlite::params;
use serde_json::Value;
use std::collections::HashSet;

use crate::services::wps::{WpsClient, WpsStore, WpsTransport};
use crate::services::wps_09::Wps09CreateGuard;
use crate::services::wps_doc_guard::{doc_spec_for_sheet, WpsDocNoCreateGuard};
use crate::services::wps_index::business_key_for;
use crate::services::wps_pull::{pull_sheet, PullReport};
use crate::Result;

/// 2026-11-01（含）进入新流程；之前为历史只读/查重/引用。
pub const SYNC_CUTOFF_DATE: &str = "2026-11-01";

/// 只做原记录引用的基础资料表（不代建、不写回）。
pub const SHEET_REFERENCE_ONLY: [i64; 3] = [1, 8, 10];
/// 首批只做全表查重、不生成业务行的表。
pub const SHEET_DEDUPE_ONLY: [i64; 2] = [5, 7];

/// 首批拉取的一张表；`record_type` 用于索引与错误提示。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct W2Sheet {
    pub sheet_id: i64,
    pub record_type: &'static str,
}

/// 首批全部 11 张业务表；00 说明表不纳入。
pub const W2_SHEETS: [W2Sheet; 11] = [
    W2Sheet {
        sheet_id: 1,
        record_type: "01",
    },
    W2Sheet {
        sheet_id: 2,
        record_type: "02",
    },
    W2Sheet {
        sheet_id: 3,
        record_type: "03",
    },
    W2Sheet {
        sheet_id: 4,
        record_type: "04",
    },
    W2Sheet {
        sheet_id: 5,
        record_type: "05",
    },
    W2Sheet {
        sheet_id: 6,
        record_type: "06",
    },
    W2Sheet {
        sheet_id: 7,
        record_type: "07",
    },
    W2Sheet {
        sheet_id: 8,
        record_type: "08",
    },
    W2Sheet {
        sheet_id: 9,
        record_type: "09",
    },
    W2Sheet {
        sheet_id: 10,
        record_type: "10",
    },
    W2Sheet {
        sheet_id: 11,
        record_type: "11",
    },
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum W2Mode {
    /// 默认：WPS 唯一录入，软件只拉取与展示。
    #[default]
    PullOnly,
    /// 仅测试（Mock）显式启用软件写入。
    MockWrite,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum EntryOwner {
    #[default]
    Wps,
    Software,
}

/// 首批运行配置。默认 `PullOnly`；软件写入必须显式 `MockWrite + Software + 互斥已确认`。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct W2Config {
    pub mode: W2Mode,
    pub entry_owner: EntryOwner,
    pub entry_exclusive: bool,
}

impl Default for W2Config {
    fn default() -> Self {
        Self {
            mode: W2Mode::PullOnly,
            entry_owner: EntryOwner::Wps,
            entry_exclusive: false,
        }
    }
}

impl W2Config {
    /// 测试/受控 Mock 写配置：必须由调用方明确使用，不来自生产默认。
    pub fn mock_write() -> Self {
        Self {
            mode: W2Mode::MockWrite,
            entry_owner: EntryOwner::Software,
            entry_exclusive: true,
        }
    }

    fn validate_write(&self) -> std::result::Result<(), W2Reject> {
        if self.mode != W2Mode::MockWrite {
            return Err(W2Reject::new(
                "WPS_E_ENTRY_PERMISSION",
                "首批默认 WPS 唯一录入，软件只拉取；未显式启用 Mock 写",
                None,
            ));
        }
        if self.entry_owner != EntryOwner::Software || !self.entry_exclusive {
            return Err(W2Reject::new(
                "WPS_E_ENTRY_PERMISSION",
                "软件写入要求录入权已交接且互斥已确认",
                None,
            ));
        }
        Ok(())
    }
}

/// 业务日期分类；`NeedsReview` 保留原因，调用方不得用录入日兜底。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DateClass {
    New(NaiveDate),
    Legacy(NaiveDate),
    NeedsReview(String),
}

/// 按自然日切分；支持 `YYYY-MM-DD`、`YYYY/MM/DD` 和 RFC3339（按 Asia/Shanghai）。
pub fn classify_date(raw: &str) -> DateClass {
    let text = raw.trim();
    if text.is_empty() {
        return DateClass::NeedsReview("日期为空".into());
    }
    if let Ok(dt) = DateTime::parse_from_rfc3339(text) {
        if let Some(offset) = FixedOffset::east_opt(8 * 3600) {
            return classify_naive(dt.with_timezone(&offset).date_naive());
        }
        return DateClass::NeedsReview("无法确定东八区时区偏移".into());
    }
    let head = text
        .split_once('T')
        .map(|(date, _)| date)
        .or_else(|| text.split_once(' ').map(|(date, _)| date))
        .unwrap_or(text);
    for format in ["%Y-%m-%d", "%Y/%m/%d"] {
        if let Ok(date) = NaiveDate::parse_from_str(head, format) {
            return classify_naive(date);
        }
    }
    DateClass::NeedsReview(format!("无法解析日期: {text}"))
}

fn classify_naive(date: NaiveDate) -> DateClass {
    let day = date.format("%Y-%m-%d").to_string();
    if day.as_str() < SYNC_CUTOFF_DATE {
        DateClass::Legacy(date)
    } else {
        DateClass::New(date)
    }
}

/// 09 期间分类；只接受 `YYYY-MM`，`2026-11` 起为新流程。
pub fn classify_period(raw: &str) -> DateClass {
    let text = raw.trim();
    let Some((year, month)) = text.split_once('-') else {
        return DateClass::NeedsReview(format!("无法解析期间: {text}"));
    };
    let (Ok(year), Ok(month)) = (year.parse::<i32>(), month.parse::<u32>()) else {
        return DateClass::NeedsReview(format!("无法解析期间: {text}"));
    };
    if !(1..=12).contains(&month) {
        return DateClass::NeedsReview(format!("期间月份无效: {text}"));
    }
    let Some(date) = NaiveDate::from_ymd_opt(year, month, 1) else {
        return DateClass::NeedsReview(format!("期间无效: {text}"));
    };
    classify_naive(date)
}

/// 待创建记录；`fields` 即 WPS `fields` 对象。
#[derive(Debug, Clone)]
pub struct W2CreateRequest {
    pub sheet_id: i64,
    pub record_type: String,
    pub fields: Value,
    /// 02/03/04/06/11 的业务日期；09 用 `period`。
    pub business_date: Option<String>,
    /// 09 期间（YYYY-MM）；其他表可为空。
    pub period: Option<String>,
    /// 必填引用：(sheet_id, 业务键)；用于确认基础资料记录存在。
    pub required_refs: Vec<(i64, String)>,
    /// 必填引用原记录 ID：(sheet_id, record_id)；#63 B 方案要求引用 WPS 维护的 01/08/10 原 ID。
    pub required_ref_ids: Vec<(i64, String)>,
    /// 本地目标凭证；为空时链接保持 `unclaimed`。
    pub target_voucher_id: Option<i64>,
    pub idempotency_key: String,
}

impl W2CreateRequest {
    pub fn new(
        sheet_id: i64,
        record_type: impl Into<String>,
        fields: Value,
        idempotency_key: impl Into<String>,
    ) -> Self {
        Self {
            sheet_id,
            record_type: record_type.into(),
            fields,
            business_date: None,
            period: None,
            required_refs: Vec::new(),
            required_ref_ids: Vec::new(),
            target_voucher_id: None,
            idempotency_key: idempotency_key.into(),
        }
    }

    fn business_identity(&self) -> (String, &'static str) {
        business_key_for(self.sheet_id, &self.fields)
    }

    fn date_text(&self) -> Option<&str> {
        if self.sheet_id == 9 {
            self.period
                .as_deref()
                .or_else(|| self.fields.get("期间").and_then(Value::as_str))
        } else {
            self.business_date.as_deref()
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct W2Reject {
    pub code: &'static str,
    pub message: String,
    pub index: Option<usize>,
}

impl W2Reject {
    fn new(code: &'static str, message: impl Into<String>, index: Option<usize>) -> Self {
        Self {
            code,
            message: message.into(),
            index,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct W2Preflight {
    pub business_keys: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct W2PullSheetReport {
    pub sheet_id: i64,
    pub report: PullReport,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct W2PullReport {
    pub sheets: Vec<W2PullSheetReport>,
    pub complete: bool,
    /// WPS 无快照 token；当前实现恒为 false，严格写入路径必须拒绝。
    pub snapshot_verified: bool,
    /// 任一张表不完整/有坏页时阻断依赖本轮索引的写入。
    pub writes_blocked: bool,
    pub blocked_reason: Option<String>,
}

/// 429 后的本地冷却时长（S0-08）。
pub const RATE_LIMIT_COOLDOWN_SECS: i64 = 30 * 60;
const RATE_LIMIT_COOLDOWN_KEY: &str = "wps.rate_limit_until";

/// 可注入时钟；生产用系统时间，测试用固定时间验证 30 分钟冷却。
pub trait W2Clock: Send + Sync {
    fn now(&self) -> DateTime<Utc>;
}

pub struct SystemW2Clock;

impl W2Clock for SystemW2Clock {
    fn now(&self) -> DateTime<Utc> {
        Utc::now()
    }
}

/// W2 业务链路；只在 Mock 下使用。
pub struct W2Sync<'a, T: WpsTransport> {
    client: &'a WpsClient<T>,
    store: &'a WpsStore<'a>,
    clock: Box<dyn W2Clock>,
}

impl<'a, T: WpsTransport> W2Sync<'a, T> {
    pub fn new(client: &'a WpsClient<T>, store: &'a WpsStore<'a>) -> Self {
        Self {
            client,
            store,
            clock: Box::new(SystemW2Clock),
        }
    }

    /// 测试/受控场景注入时钟；不改变生产默认。
    pub fn with_clock(mut self, clock: Box<dyn W2Clock>) -> Self {
        self.clock = clock;
        self
    }

    fn cooldown_until(&self) -> Result<Option<DateTime<Utc>>> {
        let Some(raw) = self.store.get_state(RATE_LIMIT_COOLDOWN_KEY)? else {
            return Ok(None);
        };
        Ok(DateTime::parse_from_rfc3339(&raw)
            .ok()
            .map(|value| value.with_timezone(&Utc)))
    }

    /// 当前是否仍在限流冷却期；返回生效中的截止时间（只读，不写状态）。
    ///
    /// 供开发态入口在拉取前短路，使「冷却期内再次点击」的 transport 请求数为 0。
    /// 首批 11 张表各跑一条全历史分页链；不传 view_id、不按日期切分。
    pub fn pull_all_history(&self) -> Result<W2PullReport> {
        let mut sheets = Vec::with_capacity(W2_SHEETS.len());
        let mut complete = true;
        for sheet in W2_SHEETS {
            let report = pull_sheet(
                self.client,
                self.store,
                sheet.sheet_id,
                sheet.record_type,
                None,
                500,
            )?;
            if !report.complete || report.skipped > 0 {
                complete = false;
            }
            sheets.push(W2PullSheetReport {
                sheet_id: sheet.sheet_id,
                report,
            });
        }
        Ok(W2PullReport {
            sheets,
            complete,
            snapshot_verified: false,
            writes_blocked: !complete,
            blocked_reason: (!complete).then(|| "WPS_E_PULL_BLOCKED: 全历史拉取不完整".into()),
        })
    }

    /// 严格写入前置：无快照证据时同样阻断；真实服务必须走这里，开发 Mock 走
    /// `pull_all_history` 仅用于本地走查。
    pub fn pull_all_history_strict(&self) -> Result<W2PullReport> {
        let mut report = self.pull_all_history()?;
        if !report.snapshot_verified {
            report.writes_blocked = true;
            report.blocked_reason = Some(
                "WPS_E_PULL_SNAPSHOT_UNVERIFIED: WPS list_records 无快照 token，字段级并发变更不可证明；本轮不得作为写入依据"
                    .into(),
            );
        }
        Ok(report)
    }

    /// 整批预检；任何一项不通过即整批拒绝，调用方不得进入写入。
    pub fn preflight(
        &self,
        config: &W2Config,
        requests: &[W2CreateRequest],
    ) -> std::result::Result<W2Preflight, W2Reject> {
        config.validate_write()?;
        if requests.is_empty() {
            return Err(W2Reject::new("WPS_E_BATCH_EMPTY", "创建批次为空", None));
        }
        let cooldown = match self.cooldown_until() {
            Ok(value) => value,
            Err(err) => {
                return Err(W2Reject::new(
                    "WPS_E_LOCAL",
                    format!("读取限流冷却状态失败: {err}"),
                    None,
                ));
            }
        };
        if let Some(until) = cooldown {
            if self.clock.now() < until {
                return Err(W2Reject::new(
                    "WPS_E_RATE_COOLDOWN",
                    format!("WPS 限流冷却中，至 {}", until.to_rfc3339()),
                    None,
                ));
            }
        }
        let mut batch_keys: HashSet<(i64, String)> = HashSet::new();
        let mut business_keys = Vec::with_capacity(requests.len());
        for (index, request) in requests.iter().enumerate() {
            if request.idempotency_key.trim().is_empty() {
                return Err(W2Reject::new(
                    "WPS_E_IDEMPOTENCY_MISSING",
                    "幂等键为空",
                    Some(index),
                ));
            }
            if SHEET_REFERENCE_ONLY.contains(&request.sheet_id) {
                return Err(W2Reject::new(
                    "WPS_E_REFERENCE_ONLY",
                    format!("表 {} 仅引用 WPS 原记录，不代建", request.sheet_id),
                    Some(index),
                ));
            }
            if SHEET_DEDUPE_ONLY.contains(&request.sheet_id) {
                return Err(W2Reject::new(
                    "WPS_E_DEDUPE_ONLY",
                    format!("表 {} 首批仅全表查重，不生成业务行", request.sheet_id),
                    Some(index),
                ));
            }
            if !matches!(request.sheet_id, 2 | 3 | 4 | 6 | 9 | 11) {
                return Err(W2Reject::new(
                    "WPS_E_SHEET_UNSUPPORTED",
                    format!("表 {} 不在首批写入范围", request.sheet_id),
                    Some(index),
                ));
            }
            let Some(date_text) = request.date_text() else {
                return Err(W2Reject::new(
                    "WPS_E_DATE_MISSING",
                    "缺少业务日期/期间，不能自动分类",
                    Some(index),
                ));
            };
            match if request.sheet_id == 9 {
                classify_period(date_text)
            } else {
                classify_date(date_text)
            } {
                DateClass::New(_) => {}
                DateClass::Legacy(_) => {
                    return Err(W2Reject::new(
                        "WPS_E_LEGACY_READONLY",
                        "2026-11-01 之前的记录仅历史查重/引用，不写入",
                        Some(index),
                    ));
                }
                DateClass::NeedsReview(reason) => {
                    return Err(W2Reject::new("WPS_E_DATE_INVALID", reason, Some(index)));
                }
            }

            let (business_key, kind) = request.business_identity();
            if business_key.is_empty() || kind == "none" {
                return Err(W2Reject::new(
                    "WPS_E_BUSINESS_KEY_MISSING",
                    "业务键为空，不能预检重复",
                    Some(index),
                ));
            }
            if !batch_keys.insert((request.sheet_id, business_key.clone())) {
                return Err(W2Reject::new(
                    "WPS_E_BATCH_DUPLICATE",
                    format!("批内业务键重复: {business_key}"),
                    Some(index),
                ));
            }
            if request.sheet_id == 9 {
                Wps09CreateGuard::ensure_index_unique(self.store, &business_key).map_err(
                    |err| {
                        let code = if err.code() == "WPS_E_09_DUPLICATE" {
                            "WPS_E_HISTORY_DUPLICATE"
                        } else {
                            err.code()
                        };
                        W2Reject::new(code, err.to_string(), Some(index))
                    },
                )?;
            } else if let Some(spec) = doc_spec_for_sheet(request.sheet_id) {
                WpsDocNoCreateGuard::ensure_index_unique(self.store, &spec, &business_key)
                    .map_err(|err| {
                        let code = if err.code() == "WPS_E_DOC_DUPLICATE" {
                            "WPS_E_HISTORY_DUPLICATE"
                        } else {
                            err.code()
                        };
                        W2Reject::new(code, err.to_string(), Some(index))
                    })?;
            } else {
                return Err(W2Reject::new(
                    "WPS_E_SHEET_UNSUPPORTED",
                    format!("表 {} 不在首批写入范围", request.sheet_id),
                    Some(index),
                ));
            }
            if self
                .store
                .idempotency_key(request.idempotency_key.trim())
                .map_err(|err| {
                    W2Reject::new(
                        "WPS_E_IDEMPOTENCY_STATE",
                        format!("读取幂等键失败: {err}"),
                        Some(index),
                    )
                })?
                .is_some()
            {
                return Err(W2Reject::new(
                    "WPS_E_IDEMPOTENCY_STATE",
                    "幂等键已存在，拒绝自动重试",
                    Some(index),
                ));
            }
            for (sheet_id, record_id) in &request.required_ref_ids {
                if !SHEET_REFERENCE_ONLY.contains(sheet_id) {
                    return Err(W2Reject::new(
                        "WPS_E_REF_INVALID",
                        format!("表 {sheet_id} 不是 01/08/10 基础资料引用表"),
                        Some(index),
                    ));
                }
                if record_id.trim().is_empty() {
                    return Err(W2Reject::new(
                        "WPS_E_REF_MISSING",
                        "必填引用原记录 ID 为空",
                        Some(index),
                    ));
                }
                let found = self
                    .store
                    .find_index_by_record_id(*sheet_id, record_id)
                    .map_err(|err| {
                        W2Reject::new(
                            "WPS_E_INDEX_READ",
                            format!("读取索引失败: {err}"),
                            Some(index),
                        )
                    })?;
                if found.is_none() {
                    return Err(W2Reject::new(
                        "WPS_E_REF_STALE",
                        format!("引用原记录不存在或已失效: 表 {sheet_id} / {record_id}"),
                        Some(index),
                    ));
                }
            }
            for (sheet_id, key) in &request.required_refs {
                if key.trim().is_empty() {
                    return Err(W2Reject::new(
                        "WPS_E_REF_MISSING",
                        "必填引用为空",
                        Some(index),
                    ));
                }
                let found = self
                    .store
                    .find_index_by_business_key(*sheet_id, key)
                    .map_err(|err| {
                        W2Reject::new(
                            "WPS_E_INDEX_READ",
                            format!("读取索引失败: {err}"),
                            Some(index),
                        )
                    })?;
                if found.is_empty() {
                    return Err(W2Reject::new(
                        "WPS_E_REF_MISSING",
                        format!("引用不存在: 表 {sheet_id} / {key}"),
                        Some(index),
                    ));
                }
            }
            if let Some(voucher_id) = request.target_voucher_id {
                let exists: bool = self
                    .store
                    .database()
                    .with_conn(|conn| {
                        let n: i64 = conn.query_row(
                            "SELECT COUNT(*) FROM vouchers WHERE id = ?1",
                            params![voucher_id],
                            |row| row.get(0),
                        )?;
                        Ok(n > 0)
                    })
                    .map_err(|err| {
                        W2Reject::new(
                            "WPS_E_TARGET_MISSING",
                            format!("读取目标凭证失败: {err}"),
                            Some(index),
                        )
                    })?;
                if !exists {
                    return Err(W2Reject::new(
                        "WPS_E_TARGET_MISSING",
                        format!("目标凭证 #{voucher_id} 不存在"),
                        Some(index),
                    ));
                }
            }
            business_keys.push(business_key);
        }
        Ok(W2Preflight { business_keys })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::{schema, Database};
    use crate::services::wps::MockTransport;
    use crate::services::wps_index::WpsIndexRow;
    use rusqlite::Connection;
    use serde_json::json;

    fn db_with_schema() -> Database {
        let conn = Connection::open_in_memory().expect("open memory db");
        schema::init(&conn).expect("init schema");
        Database::new(conn)
    }

    /// 预检必须零写入的四张本地同步表。
    fn sync_table_counts(store: &WpsStore<'_>) -> [i64; 4] {
        const TABLES: [&str; 4] = [
            "wps_write_intents",
            "wps_links",
            "wps_idempotency_keys",
            "wps_sync_runs",
        ];
        let mut counts = [0_i64; 4];
        store
            .database()
            .with_conn(|conn| {
                for (index, table) in TABLES.iter().enumerate() {
                    counts[index] =
                        conn.query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |row| {
                            row.get(0)
                        })?;
                }
                Ok(())
            })
            .expect("count sync tables");
        counts
    }

    fn request(key: &str, date: &str) -> W2CreateRequest {
        let mut request =
            W2CreateRequest::new(3, "03", json!({"应收单号": key}), format!("idem-{key}"));
        request.business_date = Some(date.to_string());
        request
    }

    #[test]
    fn classify_date_covers_cutoff_invalid_and_timezone() {
        assert!(matches!(classify_date("2026-10-31"), DateClass::Legacy(_)));
        assert!(matches!(classify_date("2026-11-01"), DateClass::New(_)));
        assert!(matches!(classify_date("2026/11/01"), DateClass::New(_)));
        assert!(matches!(
            classify_date("2026-10-31T16:30:00Z"),
            DateClass::New(_)
        ));
        assert!(matches!(
            classify_date("2026-13-01"),
            DateClass::NeedsReview(_)
        ));
        assert!(matches!(classify_date(""), DateClass::NeedsReview(_)));
    }

    #[test]
    fn classify_period_uses_month_boundary() {
        assert!(matches!(classify_period("2026-10"), DateClass::Legacy(_)));
        assert!(matches!(classify_period("2026-11"), DateClass::New(_)));
        assert!(matches!(
            classify_period("2026-13"),
            DateClass::NeedsReview(_)
        ));
    }

    #[test]
    fn preflight_requires_explicit_mock_write_permission() {
        let db = db_with_schema();
        let store = WpsStore::from_db(&db);
        let client = WpsClient::new(MockTransport::new("s", vec![]), "file-1");
        let sync = W2Sync::new(&client, &store);
        let err = sync
            .preflight(&W2Config::default(), &[request("AR-1", "2026-11-01")])
            .expect_err("default pull-only");
        assert_eq!(err.code, "WPS_E_ENTRY_PERMISSION");
    }

    #[test]
    fn preflight_requires_exclusive_software_entry_owner() {
        let db = db_with_schema();
        let store = WpsStore::from_db(&db);
        let client = WpsClient::new(MockTransport::new("s", vec![]), "file-1");
        let sync = W2Sync::new(&client, &store);
        let mut wps_owned = W2Config::mock_write();
        wps_owned.entry_owner = EntryOwner::Wps;
        let err = sync
            .preflight(&wps_owned, &[request("AR-1", "2026-11-01")])
            .expect_err("WPS-owned entry must not be written by software");
        assert_eq!(err.code, "WPS_E_ENTRY_PERMISSION");

        let mut not_exclusive = W2Config::mock_write();
        not_exclusive.entry_exclusive = false;
        let err = sync
            .preflight(&not_exclusive, &[request("AR-1", "2026-11-01")])
            .expect_err("non-exclusive entry must be rejected");
        assert_eq!(err.code, "WPS_E_ENTRY_PERMISSION");
    }

    #[test]
    fn preflight_rejects_batch_duplicate_before_any_request() {
        let db = db_with_schema();
        let store = WpsStore::from_db(&db);
        let client = WpsClient::new(MockTransport::new("s", vec![]), "file-1");
        let sync = W2Sync::new(&client, &store);
        let mut second = request("AR-1", "2026-11-01");
        second.idempotency_key = "idem-2".into();
        let err = sync
            .preflight(
                &W2Config::mock_write(),
                &[request("AR-1", "2026-11-01"), second],
            )
            .expect_err("duplicate");
        assert_eq!(err.code, "WPS_E_BATCH_DUPLICATE");
    }

    #[test]
    fn preflight_rejects_legacy_invalid_and_missing_ref() {
        let db = db_with_schema();
        let store = WpsStore::from_db(&db);
        let client = WpsClient::new(MockTransport::new("s", vec![]), "file-1");
        let sync = W2Sync::new(&client, &store);

        let legacy = sync
            .preflight(&W2Config::mock_write(), &[request("AR-1", "2026-10-31")])
            .expect_err("legacy");
        assert_eq!(legacy.code, "WPS_E_LEGACY_READONLY");

        let invalid = sync
            .preflight(&W2Config::mock_write(), &[request("AR-2", "2026-13-01")])
            .expect_err("invalid");
        assert_eq!(invalid.code, "WPS_E_DATE_INVALID");

        let mut with_ref = request("AR-3", "2026-11-01");
        with_ref.required_refs = vec![(1, "客户-1".into())];
        let missing = sync
            .preflight(&W2Config::mock_write(), &[with_ref])
            .expect_err("missing ref");
        assert_eq!(missing.code, "WPS_E_REF_MISSING");
    }

    #[test]
    fn preflight_b_policy_requires_existing_original_reference_id() {
        let db = db_with_schema();
        let store = WpsStore::from_db(&db);
        store
            .upsert_index_rows(&[WpsIndexRow::new(
                1,
                "dev-01-A",
                "01",
                "客户A",
                "doc_no",
                None,
                "{}",
                "2026-11-20T00:00:00Z",
            )])
            .expect("seed ref");
        let client = WpsClient::new(MockTransport::new("s", vec![]), "file-1");
        let sync = W2Sync::new(&client, &store);

        let mut stale = request("AR-REF", "2026-11-01");
        stale.required_ref_ids = vec![(1, "dev-01-MISSING".into())];
        let err = sync
            .preflight(&W2Config::mock_write(), &[stale])
            .expect_err("stale ref");
        assert_eq!(err.code, "WPS_E_REF_STALE");

        let mut valid = request("AR-REF", "2026-11-01");
        valid.required_ref_ids = vec![(1, "dev-01-A".into())];
        assert!(sync.preflight(&W2Config::mock_write(), &[valid]).is_ok());
    }

    #[test]
    fn preflight_rejects_history_duplicate() {
        let db = db_with_schema();
        let store = WpsStore::from_db(&db);
        store
            .upsert_index_rows(&[WpsIndexRow::new(
                3,
                "R-OLD",
                "03",
                "AR-1",
                "doc_no",
                None,
                "{}",
                "2026-11-20T00:00:00Z",
            )])
            .expect("seed index");
        let client = WpsClient::new(MockTransport::new("s", vec![]), "file-1");
        let sync = W2Sync::new(&client, &store);
        let err = sync
            .preflight(&W2Config::mock_write(), &[request("AR-1", "2026-11-01")])
            .expect_err("history");
        assert_eq!(err.code, "WPS_E_HISTORY_DUPLICATE");
    }

    #[test]
    fn preflight_blocks_reference_and_dedupe_tables() {
        let db = db_with_schema();
        let store = WpsStore::from_db(&db);
        let client = WpsClient::new(MockTransport::new("s", vec![]), "file-1");
        let sync = W2Sync::new(&client, &store);
        let before = sync_table_counts(&store);
        for (sheet, record_type) in [(1, "01"), (5, "05"), (7, "07"), (8, "08"), (10, "10")] {
            let mut request = W2CreateRequest::new(
                sheet,
                record_type,
                json!({"客户": "客户-1"}),
                format!("idem-{record_type}"),
            );
            request.business_date = Some("2026-11-01".into());
            let err = sync
                .preflight(&W2Config::mock_write(), &[request])
                .expect_err("table must not create");
            assert!(
                err.code == "WPS_E_REFERENCE_ONLY" || err.code == "WPS_E_DEDUPE_ONLY",
                "unexpected code for {record_type}: {}",
                err.code
            );
            assert!(client.transport().calls().is_empty());
            assert_eq!(
                sync_table_counts(&store),
                before,
                "预检拒绝不得写本地同步表（表 {record_type}）"
            );
        }
    }

    #[test]
    fn strict_pull_blocks_when_snapshot_cannot_be_verified() {
        let db = db_with_schema();
        let store = WpsStore::from_db(&db);
        let responses = (0..W2_SHEETS.len())
            .map(|_| Ok(json!({"records": [], "total": 0, "has_more": false})))
            .collect();
        let client = WpsClient::new(MockTransport::new("session-1", responses), "file-1");
        let sync = W2Sync::new(&client, &store);
        let report = sync.pull_all_history_strict().expect("strict pull");
        assert!(report.complete);
        assert!(!report.snapshot_verified);
        assert!(report.writes_blocked);
        assert!(report
            .blocked_reason
            .as_deref()
            .unwrap_or("")
            .contains("WPS_E_PULL_SNAPSHOT_UNVERIFIED"));
    }
}

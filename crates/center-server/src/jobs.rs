//! 常驻后台调度：定时备份、退出前备份、WPS 只读扫描、主数据周巡检。
//!
//! 历史：桌面壳曾在 `platform` 每 300s 查 `backup_due`，并在 `RunEvent::ExitRequested`
//! 做关前备份；桌面壳已于批一退役。网页版没有「窗口关闭」事件，改成：常驻调度 +
//! 收到 SIGTERM/SIGINT 时先补一次本地备份再退出。
//!
//! 可测试性：所有「判定 + 执行一次」都抽成同步函数（[`backup_tick`]、[`scan_tick`]），
//! 测试直接调，不睡 5 分钟；异步循环只负责定时与 `spawn_blocking`，单次失败绝不退出循环。

use std::sync::Arc;
use std::time::Duration;

use chrono::{DateTime, Datelike, Local, NaiveDate, TimeZone};
use serde_json::json;
use tokio::sync::broadcast;
use voucher_core::services::backup::{self, BackupInfo};
use voucher_core::services::wps_p2::LongTermGrant;
use voucher_core::services::{logbook, master_data, scheduler};
use voucher_core::{CoreContext, Result as CoreResult};

use crate::events::{self, ServerEvent};

/// 备份检查周期：5 分钟（方案 §7.2 链路 1）。
pub const BACKUP_CHECK_SECS: u64 = 300;
/// WPS 扫描时刻：授权书「每日 1 轮 22:00」。
pub const SCAN_DAILY_HOUR: u32 = 22;
pub const SCAN_DAILY_MINUTE: u32 = 0;
/// 主数据巡检周期：7 天（方案 §3.5「每周巡检报警」）。
pub const MASTER_PATROL_INTERVAL_HOURS: u64 = 7 * 24;
/// 每轮扫描查询上限（方案「每轮查询上限」；`CENTER_P2_ENABLE` 未开时只记 0 次）。
pub const SCAN_MAX_QUERIES_PER_ROUND: u32 = voucher_api::wps_p2_web::SCAN_MAX_QUERIES_PER_ROUND;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BackupTick {
    /// 未到备份时间（或自动备份关闭）
    NotDue,
    /// 执行成功，值为备份文件名
    Done(String),
    /// 执行失败；已写 logbook 并广播 `backup:failed`，调度器继续跑
    Failed(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ScanTick {
    /// P2Gate Closed / 传输未接线：只记一行日志，零请求
    Skipped(String),
    /// 预算用尽，停止本轮
    BudgetExceeded { queries: u32 },
    /// 正常跑完
    Done {
        queries: u32,
        records: u64,
        budget_exhausted: bool,
    },
    /// 失败/429：当日不再重试
    Failed(String),
}

/// 一轮扫描的原始统计（真实执行器或测试注入返回）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScanRound {
    pub queries: u32,
    pub records: u64,
    pub budget_exhausted: bool,
}

/// 当日 22:00 是否已到，且今天还没有跑过。
///
/// 「到点即开、当天补跑不限时刻」：22:00 之后任意时刻（当天内）没跑过就跑这一轮；
/// 机器睡过去醒来仍会补跑，但一天最多一轮。
pub fn scan_due_at(now: DateTime<Local>, last: Option<NaiveDate>) -> bool {
    let today = now.date_naive();
    if last == Some(today) {
        return false;
    }
    Local
        .with_ymd_and_hms(
            today.year(),
            today.month(),
            today.day(),
            SCAN_DAILY_HOUR,
            SCAN_DAILY_MINUTE,
            0,
        )
        .single()
        .map(|target| now >= target)
        .unwrap_or(false)
}

/// 距离下一次 22:00 的时长；已过 22:00 则指向明天 22:00。
pub fn next_scan_delay(now: DateTime<Local>) -> Duration {
    let today = now.date_naive();
    let target = Local
        .with_ymd_and_hms(
            today.year(),
            today.month(),
            today.day(),
            SCAN_DAILY_HOUR,
            SCAN_DAILY_MINUTE,
            0,
        )
        .single()
        .unwrap_or(now);
    let next = if now < target {
        target
    } else {
        target + chrono::Duration::days(1)
    };
    (next - now).to_std().unwrap_or(Duration::from_secs(60))
}

fn scan_log(ctx: &CoreContext, level: &str, message: &str) {
    match level {
        "error" => log::error!("{message}"),
        "warn" => log::warn!("{message}"),
        _ => log::info!("{message}"),
    }
    record(ctx, "wps_scan", level, message);
}

/// 执行一轮扫描；`run=None` 表示传输未接线（gate 可以 Open，但零发网）。
pub fn scan_tick_with<F>(
    ctx: &CoreContext,
    load: &voucher_api::wps_p2_web::GateLoad,
    budget: &mut QueryBudget,
    run: Option<F>,
) -> ScanTick
where
    F: FnOnce(&LongTermGrant, u32) -> Result<ScanRound, String>,
{
    let reason = match load {
        voucher_api::wps_p2_web::GateLoad::Open(grant) => format!("gate=Open（{}）", grant.source),
        voucher_api::wps_p2_web::GateLoad::Closed(reason) => reason.clone(),
    };
    if matches!(load, voucher_api::wps_p2_web::GateLoad::Closed(_)) {
        let msg = format!(
            "WPS 扫描跳过：P2Gate=Closed（{reason}），本轮查询数 0/{}，记录数 0，预算未达上限",
            budget.limit
        );
        scan_log(ctx, "info", &msg);
        return ScanTick::Skipped(reason);
    }
    let Some(run) = run else {
        let msg = format!(
            "WPS 扫描跳过：gate=Open 但 Web 传输未接线（需 CENTER_P2_TOKEN_FILE / CENTER_P2_STATE_DB），本轮查询数 0/{}，记录数 0，预算未达上限",
            budget.limit
        );
        scan_log(ctx, "warn", &msg);
        return ScanTick::Skipped("传输未接线".into());
    };
    let grant = match load {
        voucher_api::wps_p2_web::GateLoad::Open(grant) => grant,
        voucher_api::wps_p2_web::GateLoad::Closed(_) => unreachable!(),
    };
    match run(grant, budget.limit) {
        Ok(round) => {
            budget.used = budget.used.saturating_add(round.queries);
            let exhausted = round.budget_exhausted || budget.exhausted();
            let msg = format!(
                "WPS 扫描{}：本轮查询数 {}/{}，记录数 {}，预算上限={}",
                if exhausted {
                    "到达预算上限"
                } else {
                    "完成"
                },
                budget.used,
                budget.limit,
                round.records,
                exhausted
            );
            scan_log(ctx, if exhausted { "warn" } else { "info" }, &msg);
            if exhausted {
                ScanTick::BudgetExceeded {
                    queries: budget.used,
                }
            } else {
                ScanTick::Done {
                    queries: budget.used,
                    records: round.records,
                    budget_exhausted: false,
                }
            }
        }
        Err(reason) => {
            let msg = format!(
                "WPS 扫描失败（当日停止）：{reason}；本轮查询数 {}/{}，记录数 0",
                budget.used, budget.limit
            );
            scan_log(ctx, "error", &msg);
            ScanTick::Failed(reason)
        }
    }
}

/// 生产执行器：gate + token + 隔离状态库齐全时真正跑一轮；否则零发网。
pub fn scan_tick(
    ctx: &CoreContext,
    load: &voucher_api::wps_p2_web::GateLoad,
    budget: &mut QueryBudget,
) -> ScanTick {
    if !voucher_api::wps_p2_web::enabled() {
        let msg = format!(
            "WPS 扫描跳过：CENTER_P2_ENABLE=0 显式关闭，本轮查询数 0/{}，记录数 0，预算未达上限",
            budget.limit
        );
        scan_log(ctx, "info", &msg);
        return ScanTick::Skipped("CENTER_P2_ENABLE=0".into());
    }
    let run = voucher_api::wps_p2_web::scan_paths().and_then(|(token, state)| {
        if !token.is_file() {
            return None;
        }
        Some(move |grant: &LongTermGrant, limit: u32| {
            voucher_core::services::wps_p2::run_long_term_round(grant, &token, &state, limit)
                .map(|report| ScanRound {
                    queries: report.queries,
                    records: report.records,
                    budget_exhausted: report.budget_exhausted,
                })
                .map_err(|e| format!("{}：{e}", e.code()))
        })
    });
    scan_tick_with(ctx, load, budget, run)
}

/// 从 logbook 读取最近一次扫描的本地日期；进程重启后不会在同一天再跑一轮。
fn last_scan_date(ctx: &CoreContext) -> Option<NaiveDate> {
    let rows = voucher_core::services::logbook::tail(&ctx.paths, 100).ok()?;
    rows.iter().rev().find_map(|row| {
        if row["kind"] != "wps_scan" {
            return None;
        }
        let at = row["at"].as_str()?;
        NaiveDate::parse_from_str(at.get(..10)?, "%Y-%m-%d").ok()
    })
}

/// 每日 22:00 一轮；失败/429 也标记当天已跑，绝不当日重试。
pub async fn scan_loop(ctx: Arc<CoreContext>) {
    let mut last = last_scan_date(&ctx);
    loop {
        let now = Local::now();
        if !scan_due_at(now, last) {
            let delay = next_scan_delay(now);
            log::info!(
                "WPS 扫描调度：下一次 {}:{:02}（{} 秒后）",
                SCAN_DAILY_HOUR,
                SCAN_DAILY_MINUTE,
                delay.as_secs()
            );
            tokio::time::sleep(delay).await;
            continue;
        }
        let ctx2 = ctx.clone();
        let load = voucher_api::wps_p2_web::load_gate();
        let today = now.date_naive();
        let result = tokio::task::spawn_blocking(move || {
            let mut budget = QueryBudget::new(SCAN_MAX_QUERIES_PER_ROUND);
            let tick = scan_tick(&ctx2, &load, &mut budget);
            (tick, budget.used)
        })
        .await;
        last = Some(today);
        match result {
            Ok((
                ScanTick::Done {
                    queries, records, ..
                },
                _,
            )) => {
                log::info!("WPS 扫描本轮完成：{queries} 次查询，{records} 条记录")
            }
            Ok((ScanTick::BudgetExceeded { queries }, _)) => {
                log::warn!("WPS 扫描到达预算上限，已停止：{queries} 次查询")
            }
            Ok((ScanTick::Failed(reason), _)) => {
                log::warn!("WPS 扫描失败，当日不再重试：{reason}")
            }
            Ok((ScanTick::Skipped(reason), _)) => log::info!("WPS 扫描本轮跳过：{reason}"),
            Err(e) => log::error!("WPS 扫描任务异常退出（明日继续）：{e}"),
        }
    }
}

/// 每轮查询预算。`take()` 是唯一的扣减入口，测试直接验证「到上限即停」。
#[derive(Debug, Clone)]
pub struct QueryBudget {
    pub limit: u32,
    pub used: u32,
}

impl QueryBudget {
    pub fn new(limit: u32) -> Self {
        Self { limit, used: 0 }
    }

    #[allow(dead_code)] // 生产路径 gate Closed 时不消耗预算；测试与未来接线使用
    pub fn take(&mut self) -> bool {
        if self.used >= self.limit {
            return false;
        }
        self.used += 1;
        true
    }

    #[allow(dead_code)]
    pub fn exhausted(&self) -> bool {
        self.used >= self.limit
    }
}

fn record(ctx: &CoreContext, kind: &str, level: &str, message: &str) {
    if let Err(e) = logbook::record(&ctx.paths, kind, level, message) {
        log::warn!("写 logbook 失败（{kind}/{level}）：{e}；原消息：{message}");
    }
}

fn backup_failed(
    ctx: &CoreContext,
    tx: &broadcast::Sender<ServerEvent>,
    message: String,
) -> BackupTick {
    log::warn!("定时备份失败：{message}");
    record(ctx, "backup", "error", &message);
    events::publish(tx, "backup:failed", json!({ "message": message }));
    BackupTick::Failed(message)
}

/// 执行一次「到期则备份」；任何失败都收敛成 [`BackupTick::Failed`]，不向上抛。
pub fn backup_tick(ctx: &CoreContext, tx: &broadcast::Sender<ServerEvent>) -> BackupTick {
    backup_tick_with(ctx, tx, backup::run_backup)
}

fn backup_tick_with<F>(ctx: &CoreContext, tx: &broadcast::Sender<ServerEvent>, run: F) -> BackupTick
where
    F: FnOnce(&CoreContext) -> CoreResult<BackupInfo>,
{
    let due = match scheduler::backup_due(ctx) {
        Ok(due) => due,
        Err(e) => return backup_failed(ctx, tx, format!("检查备份到期失败：{e}")),
    };
    if !due {
        return BackupTick::NotDue;
    }
    match run(ctx) {
        Ok(info) => {
            let msg = format!("定时备份完成：{}（{} 字节）", info.file_name, info.size);
            log::info!("{msg}");
            record(ctx, "backup", "info", &msg);
            events::publish(
                tx,
                "backup:done",
                serde_json::to_value(&info).unwrap_or_else(|_| json!({ "file": info.file_name })),
            );
            BackupTick::Done(info.file_name)
        }
        Err(e) => backup_failed(ctx, tx, format!("定时备份失败：{e}")),
    }
}

/// 收到 SIGTERM/SIGINT 后的「退出前补一次本地备份」。
///
/// 顺序由 `main` 保证：**先**完成这次备份，再 abort HTTP 任务并返回。
/// 与桌面壳不同，这里没有「用户点关闭」的语义，所以不弹窗、不阻塞等锁：
/// `run_local_backup_nonblocking` 拿不到锁就跳过（下次启动/定时会补）。
pub fn graceful_backup(ctx: &CoreContext, tx: &broadcast::Sender<ServerEvent>) -> BackupTick {
    match backup::run_local_backup_nonblocking(ctx) {
        Ok(Some(info)) => {
            let msg = format!("退出前备份完成：{}", info.file_name);
            log::info!("{msg}");
            record(ctx, "backup", "info", &msg);
            events::publish(
                tx,
                "backup:done",
                serde_json::to_value(&info).unwrap_or_else(|_| json!({ "file": info.file_name })),
            );
            BackupTick::Done(info.file_name)
        }
        Ok(None) => {
            log::info!("退出前备份跳过（60 分钟内已备份或备份锁被占用）");
            BackupTick::NotDue
        }
        Err(e) => {
            let msg = format!("退出前备份失败（不阻塞退出）：{e}");
            log::warn!("{msg}");
            record(ctx, "backup", "error", &msg);
            events::publish(tx, "backup:failed", json!({ "message": msg }));
            BackupTick::Failed(msg)
        }
    }
}

/// 每 5 分钟检查一次。`spawn_blocking` 内跑同步备份，单次 panic/失败只记日志。
pub async fn backup_loop(ctx: Arc<CoreContext>, tx: broadcast::Sender<ServerEvent>) {
    let mut ticker = tokio::time::interval(Duration::from_secs(BACKUP_CHECK_SECS));
    ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        ticker.tick().await;
        let ctx2 = ctx.clone();
        let tx2 = tx.clone();
        match tokio::task::spawn_blocking(move || backup_tick(&ctx2, &tx2)).await {
            Ok(BackupTick::Done(file)) => log::info!("定时备份任务完成：{file}"),
            Ok(BackupTick::Failed(e)) => log::warn!("定时备份任务失败（下轮继续）：{e}"),
            Ok(BackupTick::NotDue) => {}
            Err(e) => log::error!("定时备份任务异常退出（调度器继续）：{e}"),
        }
    }
}

/// 主数据巡检结果。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MasterPatrolTick {
    /// 没有重名项目
    Clean,
    /// 发现重名，已逐组写 logbook 并广播 `master_data:patrol`
    Warned { groups: usize },
    /// 巡检本身失败（例如数据库读失败）；只记日志，不阻塞调度器
    Failed(String),
}

/// 执行一轮项目重名巡检。
///
/// 方案 §3.5：项目重名**不阻止创建**，由每周巡检报警；这里按名称分组，
/// 每个重名组写一条 `logbook`（kind=`master_data`, level=`warn`），并通过
/// 与备份失败相同的 SSE 广播通道发 `master_data:patrol`。
pub fn master_patrol_tick(
    ctx: &CoreContext,
    tx: &broadcast::Sender<ServerEvent>,
) -> MasterPatrolTick {
    let duplicates = match master_data::duplicate_project_names(ctx) {
        Ok(v) => v,
        Err(e) => {
            let msg = format!("主数据巡检失败：{e}");
            log::warn!("{msg}");
            record(ctx, "master_data", "error", &msg);
            return MasterPatrolTick::Failed(msg);
        }
    };

    if duplicates.is_empty() {
        return MasterPatrolTick::Clean;
    }

    let mut payload = Vec::with_capacity(duplicates.len());
    for (name, count) in &duplicates {
        let msg = format!("项目重名：{name}（{count} 条同名项目；已允许创建，请人工核对）");
        log::warn!("{msg}");
        record(ctx, "master_data", "warn", &msg);
        payload.push(json!({ "name": name, "count": count }));
    }
    events::publish(
        tx,
        "master_data:patrol",
        json!({ "groups": payload, "count": duplicates.len() }),
    );
    MasterPatrolTick::Warned {
        groups: duplicates.len(),
    }
}

/// 每周一轮。第一轮在启动时立即跑（服务重启不会把巡检拖到下周）。
pub async fn master_patrol_loop(ctx: Arc<CoreContext>, tx: broadcast::Sender<ServerEvent>) {
    let mut ticker =
        tokio::time::interval(Duration::from_secs(MASTER_PATROL_INTERVAL_HOURS * 3600));
    ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        ticker.tick().await;
        let ctx2 = ctx.clone();
        let tx2 = tx.clone();
        match tokio::task::spawn_blocking(move || master_patrol_tick(&ctx2, &tx2)).await {
            Ok(MasterPatrolTick::Clean) => log::info!("主数据巡检完成：无重名项目"),
            Ok(MasterPatrolTick::Warned { groups }) => {
                log::warn!("主数据巡检完成：{groups} 组项目重名，已写 logbook 并广播")
            }
            Ok(MasterPatrolTick::Failed(e)) => {
                log::warn!("主数据巡检失败（下周继续）：{e}")
            }
            Err(e) => log::error!("主数据巡检任务异常退出（调度器继续）：{e}"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;
    use voucher_core::models::NewVoucher;
    use voucher_core::services::voucher_mgr;
    use voucher_core::CoreError;

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "center-jobs-{tag}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        std::fs::create_dir_all(&dir).expect("create temp dir");
        dir
    }

    /// 强制文件凭据后端：无图形会话时 macOS Keychain 读取会永久阻塞。
    ///
    /// 进程级只设一次，所有测试共用同一个文件；测试只读凭据，不写，故无并发写冲突。
    fn force_file_secrets() {
        use std::sync::OnceLock;
        static INIT: OnceLock<()> = OnceLock::new();
        INIT.get_or_init(|| {
            let path = std::env::temp_dir().join(format!(
                "voucher-center-test-secrets-{}.json",
                std::process::id()
            ));
            std::env::set_var("CENTER_SECRETS_FILE", path);
        });
    }

    fn temp_ctx(tag: &str) -> (PathBuf, CoreContext) {
        force_file_secrets();
        let dir = temp_dir(tag);
        let ctx = CoreContext::init(Some(dir.clone())).expect("init temp ctx");
        (dir, ctx)
    }

    #[test]
    fn master_patrol_warns_duplicate_projects_and_broadcasts() {
        let (dir, ctx) = temp_ctx("master-patrol");
        let name = format!(
            "重名项目-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        );
        for _ in 0..2 {
            voucher_api::dispatch(&ctx, "project_create", json!({ "name": name }))
                .expect("create duplicate project");
        }

        let tx = events::new_channel();
        let mut rx = tx.subscribe();
        let tick = master_patrol_tick(&ctx, &tx);
        assert!(
            matches!(tick, MasterPatrolTick::Warned { groups } if groups >= 1),
            "应发现重名：{tick:?}"
        );

        let rows = voucher_core::services::logbook::tail(&ctx.paths, 20).expect("logbook");
        assert!(
            rows.iter().any(|r| r["kind"] == "master_data"
                && r["level"] == "warn"
                && r["message"].as_str().unwrap_or("").contains(&name)),
            "logbook 必须有重名警告：{rows:?}"
        );

        let ev = rx.try_recv().expect("patrol event");
        assert_eq!(ev.event, "master_data:patrol");
        assert!(
            ev.data["groups"]
                .as_array()
                .map(|groups| groups.iter().any(|g| g["name"] == name))
                .unwrap_or(false),
            "事件必须携带重名组：{}",
            ev.data
        );

        drop(ctx);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn budget_stops_at_limit() {
        let mut budget = QueryBudget::new(3);
        assert!(budget.take());
        assert!(budget.take());
        assert!(budget.take());
        assert!(!budget.take(), "第 4 次必须被预算挡住");
        assert_eq!(budget.used, 3);
        assert!(budget.exhausted());
    }

    #[test]
    fn scan_tick_closed_is_zero_queries_and_logged() {
        let (dir, ctx) = temp_ctx("scan-closed");
        let mut budget = QueryBudget::new(SCAN_MAX_QUERIES_PER_ROUND);
        let load = voucher_api::wps_p2_web::GateLoad::Closed("测试：未签署".into());
        let tick = scan_tick(&ctx, &load, &mut budget);
        assert!(matches!(tick, ScanTick::Skipped(_)));
        assert_eq!(budget.used, 0, "Closed 时不得消耗查询预算");
        let rows = voucher_core::services::logbook::tail(&ctx.paths, 10).expect("logbook");
        assert!(
            rows.iter()
                .any(|r| r["kind"] == "wps_scan"
                    && r["message"].as_str().unwrap_or("").contains("0/")),
            "日志必须可见本轮查询数 0：{rows:?}"
        );
        drop(ctx);
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn signed_grant_dir(tag: &str) -> (PathBuf, PathBuf) {
        let dir = temp_dir(tag);
        let path = dir.join("grant.json");
        let body = json!({
            "file_id": voucher_core::services::wps_p2::P2_LONG_TERM_FILE_ID,
            "sheets": [
                {"sheet_id": 3, "fields": ["*"]},
                {"sheet_id": 4, "fields": ["*"]}
            ],
            "daily_rounds": 1,
            "daily_time": "22:00",
            "signed_by": "用户本人",
            "signed_at": "2026-11-25T22:27:00Z"
        });
        std::fs::write(&path, body.to_string()).expect("write grant");
        (dir, path)
    }

    #[test]
    fn scan_due_is_daily_2200_and_at_most_once() {
        let day1 = Local
            .with_ymd_and_hms(2026, 11, 25, 21, 59, 0)
            .single()
            .unwrap();
        assert!(!scan_due_at(day1, None), "21:59 未到点");
        let at = Local
            .with_ymd_and_hms(2026, 11, 25, 22, 0, 0)
            .single()
            .unwrap();
        assert!(scan_due_at(at, None), "22:00 到点");
        assert!(!scan_due_at(at, Some(at.date_naive())), "当天已跑过不再跑");
        let late = Local
            .with_ymd_and_hms(2026, 11, 25, 22, 30, 0)
            .single()
            .unwrap();
        assert!(scan_due_at(late, None), "22:30 未跑过则当日补跑一次");
        let before_midnight = Local
            .with_ymd_and_hms(2026, 11, 25, 23, 59, 0)
            .single()
            .unwrap();
        assert!(scan_due_at(before_midnight, None), "23:59 仍算当日这一轮");
        assert!(
            !scan_due_at(before_midnight, Some(at.date_naive())),
            "当天已跑过，23:59 也不再跑"
        );
        let next_day_early = Local
            .with_ymd_and_hms(2026, 11, 26, 0, 10, 0)
            .single()
            .unwrap();
        assert!(!scan_due_at(next_day_early, None), "次日 00:10 未到 22:00");
        let tomorrow = at + chrono::Duration::days(1);
        assert!(
            scan_due_at(tomorrow, Some(at.date_naive())),
            "次日 22:00 再跑"
        );
        assert!(
            next_scan_delay(day1).as_secs() <= 60,
            "21:59 距 22:00 一分钟"
        );
    }

    #[test]
    fn last_scan_date_survives_process_restart() {
        let (dir, ctx) = temp_ctx("scan-last-date");
        assert_eq!(last_scan_date(&ctx), None);
        record(&ctx, "wps_scan", "info", "WPS 扫描完成：本轮查询数 1/3");
        assert_eq!(last_scan_date(&ctx), Some(Local::now().date_naive()));
        drop(ctx);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn scan_tick_open_but_not_wired_is_zero_queries_and_logged() {
        let (dir, path) = signed_grant_dir("scan-open-nowire");
        let (ctx_dir, ctx) = temp_ctx("scan-open-nowire-ctx");
        let load = voucher_api::wps_p2_web::load_gate_from(&path);
        assert!(load.is_open());
        let mut budget = QueryBudget::new(SCAN_MAX_QUERIES_PER_ROUND);
        let tick = scan_tick_with::<fn(&LongTermGrant, u32) -> Result<ScanRound, String>>(
            &ctx,
            &load,
            &mut budget,
            None,
        );
        assert!(matches!(tick, ScanTick::Skipped(_)));
        assert_eq!(budget.used, 0);
        let rows = voucher_core::services::logbook::tail(&ctx.paths, 10).expect("logbook");
        assert!(rows.iter().any(|r| {
            r["kind"] == "wps_scan"
                && r["message"].as_str().unwrap_or("").contains("0/3")
                && r["message"].as_str().unwrap_or("").contains("记录数 0")
        }));
        drop(ctx);
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_dir_all(&ctx_dir);
    }

    fn budget_exhausted_round(_grant: &LongTermGrant, limit: u32) -> Result<ScanRound, String> {
        Ok(ScanRound {
            queries: limit,
            records: 7,
            budget_exhausted: true,
        })
    }

    fn rate_limited_round(_grant: &LongTermGrant, _limit: u32) -> Result<ScanRound, String> {
        Err("429001：限流".to_string())
    }

    #[test]
    fn scan_tick_budget_exceeded_stops_and_logs_counts() {
        let (dir, path) = signed_grant_dir("scan-budget");
        let (ctx_dir, ctx) = temp_ctx("scan-budget-ctx");
        let load = voucher_api::wps_p2_web::load_gate_from(&path);
        let mut budget = QueryBudget::new(SCAN_MAX_QUERIES_PER_ROUND);
        let tick = scan_tick_with(
            &ctx,
            &load,
            &mut budget,
            Some(budget_exhausted_round as fn(&LongTermGrant, u32) -> Result<ScanRound, String>),
        );
        assert_eq!(tick, ScanTick::BudgetExceeded { queries: 3 });
        assert_eq!(budget.used, 3);
        let rows = voucher_core::services::logbook::tail(&ctx.paths, 10).expect("logbook");
        let msg = rows
            .iter()
            .filter(|r| r["kind"] == "wps_scan")
            .filter_map(|r| r["message"].as_str())
            .find(|m| m.contains("3/3"))
            .unwrap_or_else(|| panic!("logbook 缺预算记录：{rows:?}"));
        assert!(msg.contains("记录数 7"), "{msg}");
        assert!(msg.contains("预算上限=true"), "{msg}");
        drop(ctx);
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_dir_all(&ctx_dir);
    }

    #[test]
    fn scan_tick_failure_marks_day_stopped() {
        let (dir, path) = signed_grant_dir("scan-fail");
        let (ctx_dir, ctx) = temp_ctx("scan-fail-ctx");
        let load = voucher_api::wps_p2_web::load_gate_from(&path);
        let mut budget = QueryBudget::new(SCAN_MAX_QUERIES_PER_ROUND);
        let tick = scan_tick_with(
            &ctx,
            &load,
            &mut budget,
            Some(rate_limited_round as fn(&LongTermGrant, u32) -> Result<ScanRound, String>),
        );
        assert!(matches!(tick, ScanTick::Failed(ref m) if m.contains("429001")));
        let rows = voucher_core::services::logbook::tail(&ctx.paths, 10).expect("logbook");
        assert!(rows.iter().any(|r| {
            r["kind"] == "wps_scan"
                && r["level"] == "error"
                && r["message"].as_str().unwrap_or("").contains("当日停止")
        }));
        drop(ctx);
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_dir_all(&ctx_dir);
    }

    #[test]
    fn backup_tick_respects_auto_disabled() {
        let (dir, ctx) = temp_ctx("backup-disabled");
        let mut cfg = ctx.config();
        cfg.backup.auto_enabled = false;
        ctx.set_config(cfg).expect("set config");
        let tx = events::new_channel();
        let mut rx = tx.subscribe();
        assert_eq!(backup_tick(&ctx, &tx), BackupTick::NotDue);
        assert!(rx.try_recv().is_err(), "未到期不应广播事件");
        drop(ctx);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn backup_tick_runs_when_due_and_writes_logbook_and_event() {
        let (dir, ctx) = temp_ctx("backup-due");
        voucher_mgr::create_voucher(
            &ctx,
            NewVoucher {
                description: "定时备份测试".into(),
                ..Default::default()
            },
        )
        .expect("create voucher");
        let tx = events::new_channel();
        let mut rx = tx.subscribe();
        match backup_tick(&ctx, &tx) {
            BackupTick::Done(file) => assert!(file.ends_with(".zip"), "备份文件名：{file}"),
            other => panic!("到期应执行备份，实际 {other:?}"),
        }
        assert!(
            !backup::list_backups(&ctx).expect("list backups").is_empty(),
            "备份目录里应出现新备份"
        );
        let rows = voucher_core::services::logbook::tail(&ctx.paths, 10).expect("logbook");
        assert!(rows
            .iter()
            .any(|r| r["kind"] == "backup" && r["level"] == "info"));
        let ev = rx.try_recv().expect("backup event");
        assert_eq!(ev.event, "backup:done");
        assert!(ev.data["fileName"].as_str().unwrap_or("").ends_with(".zip"));
        drop(ctx);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn backup_failure_notifies_and_does_not_panic() {
        let (dir, ctx) = temp_ctx("backup-fail");
        let tx = events::new_channel();
        let mut rx = tx.subscribe();
        let tick = backup_tick_with(&ctx, &tx, |_| {
            Err(CoreError::Invalid("模拟磁盘写满".into()))
        });
        assert!(matches!(tick, BackupTick::Failed(ref m) if m.contains("模拟磁盘写满")));
        let rows = voucher_core::services::logbook::tail(&ctx.paths, 10).expect("logbook");
        assert!(rows
            .iter()
            .any(|r| r["kind"] == "backup" && r["level"] == "error"));
        let ev = rx.try_recv().expect("failed event");
        assert_eq!(ev.event, "backup:failed");
        drop(ctx);
        let _ = std::fs::remove_dir_all(&dir);
    }
}

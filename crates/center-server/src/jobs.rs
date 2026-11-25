//! 常驻后台调度：定时备份、退出前备份、WPS 只读扫描。
//!
//! 历史：桌面壳曾在 `platform` 每 300s 查 `backup_due`，并在 `RunEvent::ExitRequested`
//! 做关前备份；桌面壳已于批一退役。网页版没有「窗口关闭」事件，改成：常驻调度 +
//! 收到 SIGTERM/SIGINT 时先补一次本地备份再退出。
//!
//! 可测试性：所有「判定 + 执行一次」都抽成同步函数（[`backup_tick`]、[`scan_tick`]），
//! 测试直接调，不睡 5 分钟；异步循环只负责定时与 `spawn_blocking`，单次失败绝不退出循环。

use std::sync::Arc;
use std::time::Duration;

use serde_json::json;
use tokio::sync::broadcast;
use voucher_core::services::backup::{self, BackupInfo};
use voucher_core::services::wps_p2::P2Gate;
use voucher_core::services::{logbook, scheduler};
use voucher_core::{CoreContext, Result as CoreResult};

use crate::events::{self, ServerEvent};

/// 备份检查周期：5 分钟（方案 §7.2 链路 1）。
pub const BACKUP_CHECK_SECS: u64 = 300;
/// WPS 扫描周期：每日 1 轮（方案 §9 批一⑨）。
pub const SCAN_INTERVAL_HOURS: u64 = 24;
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
// `Done`/`BudgetExceeded` 是 gate Open 后的状态机；当前 Web 侧未接线，保留给后续启用。
#[allow(dead_code)]
pub enum ScanTick {
    /// P2Gate Closed（或未接线）：只记一行日志，零请求
    Skipped(String),
    /// 预算用尽，停止本轮
    BudgetExceeded { queries: u32 },
    /// 正常跑完（未来 gate Open 后使用）
    Done { queries: u32 },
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

/// 执行一轮 WPS 只读扫描。
///
/// **P2Gate 未获 C4-1 书面确认前必须保持 Closed**：此函数在 Closed 时只写一行
/// `WPS 扫描跳过…本轮查询数 0/N` 日志与 logbook，然后立刻返回，绝不构造传输层、
/// 绝不读凭据、绝不发网。
pub fn scan_tick(ctx: &CoreContext, gate: &P2Gate, budget: &mut QueryBudget) -> ScanTick {
    if gate.grant().is_err() {
        let msg = format!(
            "WPS 扫描跳过：P2Gate=Closed（C4-1 未书面确认），本轮查询数 0/{}",
            budget.limit
        );
        log::info!("{msg}");
        record(ctx, "wps_scan", "info", &msg);
        return ScanTick::Skipped(msg);
    }

    // gate Open 才可能走到这里。Web 侧尚未接入签批授权单与隔离状态库，
    // 因此仍不发明文请求；预算按 0 记，日志把「未接线」说清楚。
    let msg = format!(
        "WPS 扫描未接线：gate=Open，但 Web 侧缺少签批授权单/隔离状态库，本轮查询数 0/{}",
        budget.limit
    );
    log::warn!("{msg}");
    record(ctx, "wps_scan", "warn", &msg);
    ScanTick::Skipped(msg)
}

/// 每日一轮。第一轮在启动时立即跑（gate Closed 时就是一行 skipped 日志）。
pub async fn scan_loop(ctx: Arc<CoreContext>, gate: P2Gate) {
    let mut ticker = tokio::time::interval(Duration::from_secs(SCAN_INTERVAL_HOURS * 3600));
    ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        ticker.tick().await;
        let ctx2 = ctx.clone();
        let gate2 = gate.clone();
        let round = tokio::task::spawn_blocking(move || {
            let mut budget = QueryBudget::new(SCAN_MAX_QUERIES_PER_ROUND);
            let result = scan_tick(&ctx2, &gate2, &mut budget);
            (result, budget.used)
        })
        .await;
        match round {
            Ok((ScanTick::Skipped(reason), used)) => {
                log::info!("WPS 扫描本轮结束（{used} 次查询）：{reason}")
            }
            Ok((ScanTick::Done { queries }, _)) => {
                log::info!("WPS 扫描本轮完成：{queries} 次查询")
            }
            Ok((ScanTick::BudgetExceeded { queries }, _)) => {
                log::warn!("WPS 扫描超出预算，已停止：{queries} 次查询")
            }
            Err(e) => log::error!("WPS 扫描任务异常退出（调度器继续）：{e}"),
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
        let tick = scan_tick(&ctx, &P2Gate::Closed, &mut budget);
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

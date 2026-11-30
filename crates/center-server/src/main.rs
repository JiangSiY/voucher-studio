//! Center 服务端入口。
//!
//! 部署形态（2026-11 确定）：Mac 常驻 + Tailscale 内网，前端是浏览器 / PWA。
//! 启动方式：
//! ```bash
//! CENTER_PASSWORD='至少8位' target/release/center-server
//! tailscale serve --bg --https=443 http://127.0.0.1:8787
//! ```
//! 环境变量：
//! - `CENTER_ADDR`           监听地址，默认 `127.0.0.1:8787`
//! - `CENTER_DATA_DIR`       数据目录，默认 `~/Library/Application Support/VoucherStudio`
//! - `CENTER_WEB_DIR`        前端产物目录，默认取可执行文件旁的 `web/`，再退回 `dist/`
//! - `CENTER_PASSWORD`       首次启动时创建访问密码（库内已有用户则忽略）
//! - `CENTER_COOKIE_SECURE`  设为 1 时给会话 Cookie 加 Secure（走 https 时必须开）
//! - `CENTER_LOG`            日志级别，默认 `info`

mod auth;
mod events;
mod files;
mod http;
mod jobs;
mod rpc;
mod sse;
mod state;
mod upload;

use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;

use voucher_core::utils::file_lock::FileLockGuard;
use voucher_core::CoreContext;

use state::AppState;

struct StderrLogger;

impl log::Log for StderrLogger {
    fn enabled(&self, metadata: &log::Metadata) -> bool {
        metadata.level() <= log::max_level()
    }

    fn log(&self, record: &log::Record) {
        if !self.enabled(record.metadata()) {
            return;
        }
        let ts = chrono::Local::now().format("%Y-%m-%d %H:%M:%S");
        eprintln!("[{ts}] {:<5} {}", record.level(), record.args());
    }

    fn flush(&self) {}
}

fn init_logging() {
    let level = std::env::var("CENTER_LOG").unwrap_or_else(|_| "info".into());
    let level = match level.to_ascii_lowercase().as_str() {
        "error" => log::LevelFilter::Error,
        "warn" => log::LevelFilter::Warn,
        "debug" => log::LevelFilter::Debug,
        "trace" => log::LevelFilter::Trace,
        _ => log::LevelFilter::Info,
    };
    let logger = Box::leak(Box::new(StderrLogger));
    // 初始化失败（例如测试里重复初始化）不应让服务起不来
    let _ = log::set_logger(logger).map(|()| log::set_max_level(level));
}

fn resolve_web_dir() -> PathBuf {
    if let Ok(dir) = std::env::var("CENTER_WEB_DIR") {
        let p = PathBuf::from(dir);
        if p.join("index.html").is_file() {
            return p;
        }
        log::warn!("CENTER_WEB_DIR={} 下没有 index.html", p.display());
    }
    let exe_dir = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.to_path_buf()))
        .unwrap_or_else(|| PathBuf::from("."));
    let candidates = [
        exe_dir.join("web"),
        exe_dir.join("../web"),
        PathBuf::from("dist"),
        PathBuf::from("../dist"),
        PathBuf::from("../../dist"),
    ];
    for c in candidates {
        if c.join("index.html").is_file() {
            return c;
        }
    }
    PathBuf::from("dist")
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    init_logging();

    let data_dir = std::env::var("CENTER_DATA_DIR").ok().map(PathBuf::from);
    // 服务端是无 GUI 的常驻进程：绝不能走 Keychain（读一次就卡死，见 crypto.rs 注释）。
    // 在 init 之前把凭据后端指到数据目录里的 0600 文件。
    let paths = voucher_core::utils::paths::AppPaths::resolve(data_dir.clone())?;
    paths.ensure_all()?;
    // 单实例锁：桌面壳退役后没有 Tauri 单实例插件了，服务端/CLI 共用数据目录时
    // 必须在这里拦住第二个写者。锁在 main 返回时释放；崩溃残留的 .lock 会被 flock 接管。
    let _instance_lock = FileLockGuard::try_acquire(&paths.lock_file()).map_err(|e| {
        log::error!(
            "数据目录已被另一个实例占用：{}（{e}）",
            paths.base.display()
        );
        e
    })?;
    if std::env::var("CENTER_SECRETS_FILE").is_err() {
        std::env::set_var("CENTER_SECRETS_FILE", paths.config_dir.join("secrets.json"));
    }
    // B5：恢复落位必须在**开始监听之前**完成。桌面壳由 Tauri 启动时调
    // `platform::apply_pending_restore`；网页版没有壳，这里自己消费 `restore.pending`。
    // 失败不阻塞服务启动（否则一个坏备份会把服务永久锁死），但会保留标记并写 logbook。
    match voucher_core::services::restore::startup_restore(data_dir.clone()) {
        Ok(outcome) if outcome.pending => {
            if outcome.applied {
                let batch = outcome
                    .summary
                    .as_ref()
                    .map(|s| s.batch.as_str())
                    .unwrap_or("(unknown)");
                log::info!("启动恢复已落位：{batch}");
            } else {
                log::error!(
                    "启动恢复失败（保留 restore.pending 供重试）：{}",
                    outcome.error.unwrap_or_else(|| "未知原因".into())
                );
            }
        }
        Ok(_) => {}
        Err(e) => log::error!("启动恢复检查失败：{e}"),
    }

    let ctx = CoreContext::init(data_dir)?;
    log::info!("数据目录：{}", ctx.paths.base.display());
    // H3：把“凭据到底在哪个后端”写进启动日志，避免 UI 打标与真实存储不一致时无声失败。
    log::info!("凭据后端：{}", ctx.secrets.backend_label());
    for (alias, label) in [
        (
            voucher_core::utils::config::SECRET_WEBDAV_PASSWORD,
            "WebDAV 密码",
        ),
        (
            voucher_core::utils::config::SECRET_BACKUP_PASSWORD,
            "备份加密密码",
        ),
    ] {
        let present = ctx
            .secrets
            .get(alias)
            .ok()
            .flatten()
            .is_some_and(|p| !p.trim().is_empty());
        log::info!("{label}：{}", if present { "已设置" } else { "未设置" });
    }
    if !ctx.config().backup.encrypted {
        log::warn!("备份未加密（backup.encrypted=false）：备份包为明文，建议在设置中启用加密");
    }

    if let Ok(pw) = std::env::var("CENTER_PASSWORD") {
        auth::bootstrap_password(&ctx, &pw)?;
    }

    let web_dir = resolve_web_dir();
    let cookie_secure = matches!(
        std::env::var("CENTER_COOKIE_SECURE").as_deref(),
        Ok("1") | Ok("true") | Ok("yes")
    );
    let events = events::new_channel();
    let state = Arc::new(AppState {
        ctx: Arc::new(ctx),
        web_dir,
        cookie_secure,
        events: events.clone(),
    });
    log::info!("前端目录：{}", state.web_dir.display());
    if !state.web_dir.join("index.html").is_file() {
        log::warn!("前端未构建：先执行 npm run build，或设置 CENTER_WEB_DIR");
    }

    let addr: SocketAddr = std::env::var("CENTER_ADDR")
        .unwrap_or_else(|_| "127.0.0.1:8787".into())
        .parse()?;

    // 业务进度（OCR / 图像增强）→ SSE 总线。没有 SSE 客户端时 broadcast 发送失败被忽略。
    let progress_tx = events.clone();
    voucher_api::progress::set_sink(Arc::new(move |event| {
        if let Ok(data) = serde_json::to_value(&event) {
            events::publish(&progress_tx, "progress", data);
        }
    }));

    tokio::spawn(jobs::backup_loop(state.ctx.clone(), events.clone()));
    tokio::spawn(jobs::master_patrol_loop(state.ctx.clone(), events.clone()));
    match voucher_api::wps_p2_web::load_gate() {
        voucher_api::wps_p2_web::GateLoad::Open(grant) => {
            log::info!(
                "P2Gate 已按签署授权 Open：signed_by={} signed_at={} tables={:?} daily={:02}:{:02}",
                grant.signed_by,
                grant.signed_at.to_rfc3339(),
                grant.grant.sheets.keys().collect::<Vec<_>>(),
                grant.daily_hour,
                grant.daily_minute
            );
        }
        voucher_api::wps_p2_web::GateLoad::Closed(reason) => {
            log::warn!("P2Gate 保持 Closed：{reason}");
        }
    }
    tokio::spawn(jobs::scan_loop(state.ctx.clone()));

    let mut server = tokio::spawn(http::serve(state.clone(), addr));
    tokio::select! {
        r = &mut server => {
            if let Err(e) = r {
                log::error!("服务线程异常：{e}");
            }
            return Ok(());
        }
        _ = wait_shutdown() => {
            log::info!("收到退出信号：先补一次本地备份，再停止 HTTP");
        }
    }

    // 顺序（方案 §7.2 链路 2）：①停止接收新退出信号；②同步跑一次本地备份
    // （拿不到锁/60 分钟内已备份则跳过）；③abort HTTP 任务；④进程返回。
    let ctx = state.ctx.clone();
    let tx = events.clone();
    match tokio::task::spawn_blocking(move || jobs::graceful_backup(&ctx, &tx)).await {
        Ok(jobs::BackupTick::Done(file)) => log::info!("退出前备份完成：{file}"),
        Ok(jobs::BackupTick::Failed(e)) => log::warn!("退出前备份失败（不阻塞退出）：{e}"),
        Ok(jobs::BackupTick::NotDue) => log::info!("退出前备份跳过"),
        Err(e) => log::error!("退出前备份任务异常：{e}"),
    }
    server.abort();
    log::info!("Center 服务端已退出");
    Ok(())
}

/// 等待 Ctrl-C 或 SIGTERM。launchd 停止服务发 SIGTERM，不处理会直接丢进程。
async fn wait_shutdown() {
    #[cfg(unix)]
    {
        let mut term =
            match tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) {
                Ok(sig) => sig,
                Err(e) => {
                    log::warn!("无法监听 SIGTERM（{e}），只等 Ctrl-C");
                    let _ = tokio::signal::ctrl_c().await;
                    return;
                }
            };
        tokio::select! {
            _ = tokio::signal::ctrl_c() => {}
            _ = term.recv() => {}
        }
    }
    #[cfg(not(unix))]
    {
        let _ = tokio::signal::ctrl_c().await;
    }
}

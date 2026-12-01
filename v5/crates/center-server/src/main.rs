mod http;
mod state;

use std::fs::OpenOptions;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use fs2::FileExt;
use voucher_core::{seed, Db};

use state::AppState;

fn spawn_backup_scheduler(state: Arc<AppState>) {
    let interval_hours: u64 = std::env::var("CENTER_BACKUP_INTERVAL_HOURS")
        .ok()
        .and_then(|value| value.parse().ok())
        .unwrap_or(24);
    if interval_hours == 0 {
        return;
    }
    std::thread::spawn(move || loop {
        if voucher_core::services::backup::due(&state.data_dir, interval_hours) {
            let result = match state.db.lock() {
                Ok(db) => {
                    match voucher_core::services::backup::create_backup(db.conn(), &state.data_dir)
                    {
                        Ok(base) => {
                            let webdav = voucher_core::services::backup::webdav_config(db.conn());
                            drop(db);
                            voucher_core::services::backup::finalize_backup(
                                &state.data_dir,
                                base,
                                webdav,
                            )
                        }
                        Err(error) => Err(error),
                    }
                }
                Err(_) => Err(voucher_core::models::CoreError::Validation(
                    "db lock poisoned".into(),
                )),
            };
            match result {
                Ok(value) => log::info!("scheduled backup ok: {}", value),
                Err(error) => log::error!("scheduled backup failed: {error}"),
            }
        }
        std::thread::sleep(std::time::Duration::from_secs(3600));
    });
}

struct StderrLogger;

impl log::Log for StderrLogger {
    fn enabled(&self, metadata: &log::Metadata) -> bool {
        metadata.level() <= log::max_level()
    }
    fn log(&self, record: &log::Record) {
        if self.enabled(record.metadata()) {
            let ts = chrono::Local::now().format("%Y-%m-%d %H:%M:%S");
            eprintln!("[{ts}] {:<5} {}", record.level(), record.args());
        }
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
    let _ = log::set_logger(logger).map(|()| log::set_max_level(level));
}

fn data_dir() -> PathBuf {
    std::env::var("CENTER_DATA_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from("v5-data"))
}

fn web_dir() -> PathBuf {
    std::env::var("CENTER_WEB_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from("dist"))
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    init_logging();
    let data = data_dir();
    std::fs::create_dir_all(&data)?;
    if let Err(error) = voucher_core::services::backup::apply_pending_restore(&data) {
        log::error!("pending restore failed: {error}");
    }
    let lock_path = data.join(".instance.lock");
    let instance_lock = OpenOptions::new()
        .create(true)
        .read(true)
        .write(true)
        .truncate(false)
        .open(&lock_path)?;
    if let Err(error) = instance_lock.try_lock_exclusive() {
        return Err(format!("another center-server is using {}: {error}", data.display()).into());
    }

    let db_path = data.join("voucher.db");
    let db = Db::open(&db_path)?;
    log::info!("V5 database: {}", db_path.display());
    log::info!("tables={} views={}", db.table_count()?, db.view_count()?);

    let master_loaded = if std::env::var("CENTER_SEED_MASTER").as_deref() != Ok("0") {
        let master = std::env::var("CENTER_MASTER_FIXTURES")
            .map(PathBuf::from)
            .unwrap_or_else(|_| seed::master_fixture_path(std::path::Path::new(".")));
        match seed::seed_master(db.conn(), &master) {
            Ok(loaded) => {
                if loaded {
                    log::info!("seeded master fixtures from {}", master.display());
                } else {
                    log::info!("master fixtures skipped");
                }
                loaded
            }
            Err(e) => {
                log::error!("master seed failed: {e}");
                false
            }
        }
    } else {
        false
    };
    let seed_demo = matches!(
        std::env::var("CENTER_SEED_DEMO").as_deref(),
        Ok("1") | Ok("on") | Ok("true") | Ok("yes")
    );
    if seed_demo {
        let fixtures = std::env::var("CENTER_FIXTURES")
            .map(PathBuf::from)
            .unwrap_or_else(|_| seed::fixture_path(std::path::Path::new(".")));
        match seed::seed_demo(db.conn(), &fixtures, !master_loaded) {
            Ok(true) => log::info!("seeded P1 demo fixtures from {}", fixtures.display()),
            Ok(false) => log::info!("fixtures skipped (documents already present or missing)"),
            Err(e) => log::error!("seed failed: {e}"),
        }
    }

    let auth_required = matches!(
        std::env::var("CENTER_AUTH").as_deref(),
        Ok("1") | Ok("on") | Ok("true") | Ok("yes")
    );
    let addr: SocketAddr = std::env::var("CENTER_ADDR")
        .unwrap_or_else(|_| "127.0.0.1:8788".into())
        .parse()?;
    if !auth_required && !addr.ip().is_loopback() {
        let allow_insecure = matches!(
            std::env::var("CENTER_ALLOW_INSECURE").as_deref(),
            Ok("1") | Ok("on") | Ok("true") | Ok("yes")
        );
        if !allow_insecure {
            return Err(format!(
                "refusing to listen on {addr} with authentication disabled; set CENTER_AUTH=on or CENTER_ALLOW_INSECURE=1"
            )
            .into());
        }
    }
    let state = Arc::new(AppState {
        db: Mutex::new(db),
        _instance_lock: instance_lock,
        data_dir: data.clone(),
        web_dir: web_dir(),
        auth_required,
        cookie_secure: matches!(
            std::env::var("CENTER_COOKIE_SECURE").as_deref(),
            Ok("1") | Ok("on") | Ok("true") | Ok("yes")
        ),
    });
    log::info!(
        "listening on http://{addr} (auth_required={auth_required}, web={})",
        state.web_dir.display()
    );
    spawn_backup_scheduler(state.clone());
    http::serve(state, addr).await?;
    Ok(())
}

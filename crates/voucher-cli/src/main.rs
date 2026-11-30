//! voucher-cli：给脚本/自动化用的最小命令行入口。
//!
//! 命令：
//! - `import-ledger`：把台账导出的三张清单 CSV 导进 voucher（新建/命中已有凭证）
//! - `list-pending`：列出「台账已导、缺附件」的凭证，供打印待归档清单
//! - `wps-p2-read`：P2 只读入口的最小 CLI（离线默认；回环 TLS 用于离线验收；
//!   `https` 真实端点模式须显式三重开关，见 `wps_p2_read` 的文档注释）
//! - `w2-create-dry-run`：离线干跑一批新单（只调本地预检，不发网、不写业务表）
//!
//! 设计约定：
//! - 不开新依赖（本仓库运行环境无法下载 crate），参数手写解析；
//! - 与 GUI 共用同一个数据库（默认 `~/Library/Application Support/VoucherStudio`），
//!   同一时刻只允许一个写者（数据库文件锁会拦住并发）。
//! - 退出码：0 成功；1 业务错误；2 参数错误。

use std::collections::{BTreeMap, BTreeSet};
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;

use chrono::{DateTime, Utc};
use voucher_core::services::wps_p2::{
    load_long_term_grant, run_long_term_round_with_evidence, HttpsP2Transport, P2Action,
    P2Credential, P2Endpoint, P2Error, P2Gate, P2Grant, P2ReadOnlyEntry, P2ReadOutcome,
    P2ReadRequest, P2ScanOutcome, P2ScanRun, P2ScanSpec, P2SheetScan, P2Transport, SqliteP2State,
    UnavailableP2Transport,
};
use voucher_core::services::{ingestion, query};
use voucher_core::utils::file_lock::FileLockGuard;
use voucher_core::utils::paths::AppPaths;
use voucher_core::CoreContext;

/// CLI 只允许这三种本机主机名：任何其他主机在发网前直接拒绝。
const P2_CLI_LOOPBACK_HOSTS: [&str; 3] = ["p2-local.test", "localhost", "127.0.0.1"];
/// 合成凭据：离线与回环模式专用，绝不读取钥匙串。
const P2_CLI_SYNTHETIC_TOKEN: &str = "synthetic-p2-token";

fn usage() -> &'static str {
    "voucher-cli 0.1
用法：
  voucher-cli import-ledger --csv <清单.csv> --kind <shoukuan|fukuan|jiti> [--dry-run] [--data-dir <目录>]
  voucher-cli list-pending [--json] [--data-dir <目录>]
  voucher-cli restore --zip <备份.zip> --target <目录> [--allow-overwrite]
  voucher-cli wps-p2-read --grant <授权.json> [--state <状态.db>] [--check] [--eval-dir <目录>]
                          [--transport offline|loopback-tls --trust-root <ca.der>]
                          [--transport https --allow-real-endpoint --token-file <t>]
  voucher-cli wps-p2-longterm --grant <长期单.json> [--check] [--eval-dir <目录>]
                              --token-file <p2_token> --state <状态.db> [--limit N]
  voucher-cli w2-create-dry-run --db <sqlite 路径> --input <输入.json> [--allow-existing-db]

说明：
  import-ledger  台账导出的收款/付款/计提清单 → voucher 凭证（幂等键=流水号/单据号）
  list-pending   列出已导入但还没配图的凭证
  restore        把全量备份还原到一个目录（冷备接管用：i3 PC 上跑完指向该目录即可）；
                目标已有非空 voucher.db 时默认 exit 2，确认不是生产库后加 --allow-overwrite，
                覆盖前会先在同目录留一份 voucher-pre-restore-<UTC>.db；目录里已有该副本时同样要求该标志
  wps-p2-scan    扫描运行（两遍全表只读；无 --cursor/--page；必须 --state）
  wps-p2-longterm
                长期只读单（2026-11-25 已签）手动跑一轮：每表只读首页、单轮最多 3 次
                 list_records，--limit 不超过 3；无 --cursor/--page；--check 只解析并
                 打印结构（零发网、不建状态库）；形状不符时把打码后的原始响应落盘到
                 --eval-dir（缺省 <系统临时目录>/voucher-p2-longterm-raw），错误带出路径
  wps-p2-read    P2 只读入口：--check 只校验授权单；执行时默认 offline（零发网），
                 loopback-tls 仅允许 p2-local.test/localhost/127.0.0.1 且须显式提供测试 CA；
                https 真实端点模式另需 --allow-real-endpoint 与 --token-file（默认关闭，
                 缺任一项即拒绝）；offline/loopback-tls 用合成 token，不读钥匙串；
                 形状不符或非 2xx 时把打码后的原始响应落盘到 --eval-dir（缺省
                 <数据目录>/evidence/p2-raw），错误文案带出文件名
  w2-create-dry-run
                离线干跑：--db 只接受「不存在或 0 字节」的路径（新建库并建表）；
                既有非空库默认直接 exit 2，确需试跑须显式 --allow-existing-db，
                此时只读自检（不建表、缺表即 exit 1；库必须是已关闭的
                DELETE 日志模式副本，WAL 库会被拒绝），再调 W2 预检判断这批新单
                「会被接受还是被哪道守卫拒绝」；不发任何远端请求、
                不写 wps_links/幂等表/同步表（C5 写入阻断不变）
                每条记录可选 required_refs（sheet_id + business_key）、required_ref_ids
                （sheet_id + record_id）、target_voucher_id（整数或 null）
  库路径守卫     list-pending / import-ledger 只处理既有库：数据目录里没有
                voucher.db 时直接 exit 1（不建目录、不建库、不迁移）；初始化请用 restore --target <空目录>，
                或先由 center-server 首次启动建库；import-ledger 的 JSON 带 database
  --data-dir     指定数据目录（默认 ~/Library/Application Support/VoucherStudio）
"
}

fn arg_value(args: &[String], key: &str) -> Option<String> {
    args.iter()
        .position(|a| a == key)
        .and_then(|i| args.get(i + 1))
        .cloned()
}

fn fail(code: u8, msg: impl std::fmt::Display) -> ExitCode {
    eprintln!("错误：{msg}");
    ExitCode::from(code)
}

/// CLI 专用库路径守卫：先纯解析库文件绝对路径（不建目录、不建库），再判定存在性。
///
/// `CoreContext::init` 会 `ensure_all()` 建目录、open 建库、跑迁移——只读命令点一下
/// 也会在生产目录留下库，所以「碰库之前」必须先把不存在的情况挡掉。只供本文件使用，
/// 不改变 `CoreContext::init` 对桌面端与其它 crate 的既有语义。
fn existing_db_path(
    command: &str,
    data_dir: &Option<PathBuf>,
    read_only: bool,
) -> std::result::Result<PathBuf, ExitCode> {
    let paths = match voucher_core::AppPaths::resolve(data_dir.clone()) {
        Ok(paths) => paths,
        Err(err) => return Err(fail(1, format!("{command}：无法解析数据目录：{err}"))),
    };
    let db = paths.db_file();
    if !db.is_file() {
        let what = if read_only {
            "只读命令不会新建库"
        } else {
            "写命令不会隐式建库"
        };
        return Err(fail(
            1,
            format!(
                "{command}：{what}：{} 不存在；如确需初始化请用 restore --target <空目录>，或先由 center-server 首次启动建库",
                db.display()
            ),
        ));
    }
    Ok(db)
}

/// 写命令的单实例锁：与 `center-server` 使用同一个 `.lock`。
/// 只读命令（`list-pending`）不加锁，避免挡住正在运行的服务端。
fn lock_data_dir(data_dir: &Option<PathBuf>) -> std::result::Result<FileLockGuard, ExitCode> {
    let paths = AppPaths::resolve(data_dir.clone())
        .map_err(|err| fail(1, format!("无法解析数据目录：{err}")))?;
    paths
        .ensure_all()
        .map_err(|err| fail(1, format!("无法准备数据目录：{err}")))?;
    FileLockGuard::try_acquire(&paths.lock_file()).map_err(|err| {
        fail(
            1,
            format!(
                "数据目录已被另一个实例占用（{}）：{err}；请先停止 center-server / 另一个 CLI",
                paths.base.display()
            ),
        )
    })
}

/// restore 的覆盖守卫：动手之前判，判不过一个字都不写。
///
/// 三个要点：
/// 1. 判定只用 `std::fs::metadata`，**排在 `restore_into` 的 `create_dir_all` / `CoreContext::init` 之前**——
///    init 会在目标目录建库并跑迁移，先 init 再判等于生产库已经被改写过一遍。
/// 2. `voucher.db-wal` 与库同权：残留 WAL 若留在原地，覆盖 db 后 SQLite 会把旧 WAL 回放到新库上（数据错乱），
///    所以放行分支把 `voucher.db` / `-wal` / `-shm` 一起**移入**备份目录。
/// 3. 备份落 `target/backups/pre-restore-<UTC 时间戳>/`，与既有 `backups/` 里 `pre-wps-*`、`pre-s0-*` 的先例一致。
fn restore_overwrite_guard(
    target: &std::path::Path,
    allow_overwrite: bool,
) -> Result<Option<PathBuf>, ExitCode> {
    let db = target.join("voucher.db");
    let wal = target.join("voucher.db-wal");
    let shm = target.join("voucher.db-shm");
    let db_size = file_len(&db);
    // 非空库或任何残留 WAL 都算「目标已有数据」：只覆盖 db 会踩 WAL 回放。
    let wal_size = file_len(&wal).max(file_len(&shm));
    let previous = pre_restore_backups(target);

    if db_size == 0 && wal_size == 0 && previous.is_empty() {
        // 空目录 / 不存在：与旧行为完全一致，不建任何东西、不加任何提示。
        return Ok(None);
    }

    if !allow_overwrite {
        if db_size > 0 {
            return Err(fail(
                2,
                format!(
                    "restore 的目标库已存在：{}（{} 字节）；恢复会覆盖该库；确认目标不是生产库后加 --allow-overwrite",
                    db.display(),
                    db_size
                ),
            ));
        }
        if wal_size > 0 {
            return Err(fail(
                2,
                format!(
                    "restore 的目标目录有残留 WAL：{}（{} 字节）；直接恢复会把旧 WAL 回放到新库上；确认后加 --allow-overwrite（会先把 WAL 一并移入备份）",
                    wal.display(),
                    wal_size
                ),
            ));
        }
        if let Some(path) = previous.first() {
            return Err(fail(
                2,
                format!(
                    "restore 的目标已有覆盖前副本：{}；恢复会覆盖该备份产物；确认后可加 --allow-overwrite",
                    path.display()
                ),
            ));
        }
    }

    if db_size == 0 && wal_size == 0 {
        // 只剩「已有覆盖前副本」这一条：给了标志就放行，没有新东西要备份。
        return Ok(None);
    }

    let stamp = chrono::Utc::now().format("%Y%m%dT%H%M%SZ");
    let mut dir = target.join("backups").join(format!("pre-restore-{stamp}"));
    let mut seq = 1;
    while dir.exists() {
        // 同一秒内重复恢复也不能互相覆盖：序号递增直到空位。
        dir = target
            .join("backups")
            .join(format!("pre-restore-{stamp}-{seq}"));
        seq += 1;
    }
    std::fs::create_dir_all(&dir).map_err(|err| fail(1, format!("建覆盖前备份目录失败：{err}")))?;
    // 移动而不是复制：覆盖后原地不得再留旧 WAL，否则 SQLite 会把它回放到新库上。
    for (path, name) in [
        (&db, "voucher.db"),
        (&wal, "voucher.db-wal"),
        (&shm, "voucher.db-shm"),
    ] {
        if path.is_file() {
            std::fs::rename(path, dir.join(name))
                .map_err(|err| fail(1, format!("移走 {} 失败：{err}", path.display())))?;
        }
    }
    println!(
        "覆盖前副本：{}（voucher.db {} 字节，WAL/SHM {} 字节）",
        dir.display(),
        db_size,
        wal_size
    );
    Ok(Some(dir))
}

/// 文件字节数；不存在或不是普通文件记 0（守卫只用纯路径判定）。
fn file_len(path: &std::path::Path) -> u64 {
    std::fs::metadata(path)
        .ok()
        .filter(|meta| meta.is_file())
        .map(|meta| meta.len())
        .unwrap_or(0)
}

/// 目标里已有的覆盖前备份：`target/backups/pre-restore-*` 目录，以及早期根目录下的
/// `voucher-pre-restore-*.db` 文件（两种都要拦，别让旧命名绕过守卫）。
fn pre_restore_backups(target: &std::path::Path) -> Vec<PathBuf> {
    let mut paths = Vec::new();
    if let Ok(entries) = std::fs::read_dir(target.join("backups")) {
        paths.extend(
            entries
                .filter_map(|entry| entry.ok())
                .map(|entry| entry.path())
                .filter(|path| {
                    path.file_name()
                        .and_then(|name| name.to_str())
                        .is_some_and(|name| name.starts_with("pre-restore-"))
                }),
        );
    }
    if let Ok(entries) = std::fs::read_dir(target) {
        paths.extend(
            entries
                .filter_map(|entry| entry.ok())
                .map(|entry| entry.path())
                .filter(|path| {
                    path.is_file()
                        && path
                            .file_name()
                            .and_then(|name| name.to_str())
                            .is_some_and(|name| {
                                name.starts_with("voucher-pre-restore-") && name.ends_with(".db")
                            })
                }),
        );
    }
    paths.sort();
    paths
}

/// 把全量备份还原到目标目录（冷备接管）。
///
/// 为什么要单独一个命令：网页版没有「重启应用」按钮，恢复走的是
/// 「写 restore.pending → 重启落位」；冷备接管时没有旧进程可重启，
/// 直接把备份摊到空目录、再让 center-server 指向它最省事。
fn restore_into(zip: &std::path::Path, target: &std::path::Path) -> voucher_core::Result<()> {
    use voucher_core::services::backup;
    std::fs::create_dir_all(target)?;
    // 先建一个干净的 ctx（只为了拿到临时目录），恢复结果落在 target/temp 里
    let ctx = CoreContext::init(Some(target.to_path_buf()))?;
    let staging = ctx.paths.temp.join("restore-staging");
    let _ = std::fs::remove_dir_all(&staging);
    let summary = backup::restore_backup(&ctx, zip, &staging)?;

    // 关掉刚建的空库，再落位（否则拷过去的 db 会被占用中的连接写回）
    drop(ctx);

    let staged_db = staging.join("data").join("voucher.db");
    if staged_db.exists() {
        let tmp = target.join("voucher.db.restore-tmp");
        std::fs::copy(&staged_db, &tmp)?;
        voucher_core::utils::jsonio::commit_file(&tmp, &target.join("voucher.db"))?;
    }
    let staged_att = staging.join("attachments");
    if staged_att.is_dir() {
        let dest = target.join("attachments");
        let _ = std::fs::remove_dir_all(&dest);
        std::fs::rename(&staged_att, &dest)?;
    }
    let staged_cfg = staging.join("config").join("app.json");
    if staged_cfg.exists() {
        let cfg_dir = target.join("config");
        std::fs::create_dir_all(&cfg_dir)?;
        let tmp = cfg_dir.join("app.json.restore-tmp");
        std::fs::copy(&staged_cfg, &tmp)?;
        voucher_core::utils::jsonio::commit_file(&tmp, &cfg_dir.join("app.json"))?;
    }
    println!(
        "已还原：{}（附件 {} 个，校验={}）",
        target.display(),
        summary.attachment_count,
        summary.checksums_verified
    );
    Ok(())
}

/// P2 CLI 的最小凭据：固定合成 token；主体来自授权单或 `--subject`。
struct SyntheticCredential {
    subject: Option<String>,
}

impl P2Credential for SyntheticCredential {
    fn access_token(&self) -> std::result::Result<String, P2Error> {
        Ok(P2_CLI_SYNTHETIC_TOKEN.to_string())
    }

    fn subject(&self) -> Option<String> {
        self.subject.clone()
    }
}

/// 真实端点模式专用的文件凭据。
///
/// 只从显式 `--token-file` 读取一次：不读钥匙串、不读环境变量、不接受 argv 明文；
/// token 值不进入任何输出与错误信息，读取失败一律在发网前结束。
struct FileTokenCredential {
    token: String,
    subject: Option<String>,
}

impl P2Credential for FileTokenCredential {
    fn access_token(&self) -> std::result::Result<String, P2Error> {
        Ok(self.token.clone())
    }

    fn subject(&self) -> Option<String> {
        self.subject.clone()
    }
}

/// 读取凭据文件并做最小校验；失败信息只描述文件，不回显内容。
fn read_token_file(path: &str) -> std::result::Result<String, String> {
    let raw =
        std::fs::read_to_string(path).map_err(|e| format!("凭据文件不可读（{path}）：{e}"))?;
    if raw.trim().is_empty() {
        return Err(format!("凭据文件为空（{path}）"));
    }
    let mut lines = raw.lines().filter(|line| !line.trim().is_empty());
    let Some(token) = lines.next() else {
        return Err(format!("凭据文件为空（{path}）"));
    };
    if lines.next().is_some() {
        return Err("凭据文件只能包含一行 token".to_string());
    }
    Ok(token.trim().to_string())
}

fn p2_field<'a>(value: &'a serde_json::Value, key: &str) -> Option<&'a serde_json::Value> {
    value.get(key).filter(|v| !v.is_null())
}

fn p2_string(value: &serde_json::Value, key: &str) -> Option<String> {
    p2_field(value, key)
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|v| !v.is_empty())
        .map(str::to_string)
}

fn p2_time(value: &serde_json::Value, key: &str) -> Option<DateTime<Utc>> {
    p2_string(value, key).and_then(|raw| {
        DateTime::parse_from_rfc3339(&raw)
            .ok()
            .map(|v| v.with_timezone(&Utc))
    })
}

fn p2_number_u32(value: &serde_json::Value, key: &str) -> Option<u32> {
    p2_field(value, key)
        .and_then(|v| v.as_u64())
        .and_then(|v| u32::try_from(v).ok())
}

fn p2_number_i64(value: &serde_json::Value, key: &str) -> Option<i64> {
    p2_field(value, key).and_then(|v| v.as_i64())
}

/// 从授权单 JSON 还原 `P2Grant`；缺项一律报参数错误，不做默认填充。
fn p2_grant_from_value(
    value: &serde_json::Value,
    allow_real_endpoint: bool,
) -> std::result::Result<P2Grant, String> {
    let grant_id = p2_string(value, "grant_id").ok_or("授权单缺少 grant_id")?;
    let endpoint_raw = p2_string(value, "endpoint").ok_or("授权单缺少 endpoint")?;
    let endpoint = P2Endpoint::parse(&endpoint_raw).map_err(|e| e.to_string())?;
    if !P2_CLI_LOOPBACK_HOSTS.contains(&endpoint.host()) && !allow_real_endpoint {
        return Err(format!(
            "CLI 默认只允许本机回环端点（{}），拒绝 {}；真实端点须显式加 --allow-real-endpoint",
            P2_CLI_LOOPBACK_HOSTS.join("/"),
            endpoint.host()
        ));
    }
    let file_id = p2_string(value, "file_id").ok_or("授权单缺少 file_id")?;
    let approved_file_id = p2_string(value, "approved_file_id").unwrap_or_else(|| file_id.clone());
    let sheet_id = p2_number_i64(value, "sheet_id").ok_or("授权单缺少 sheet_id")?;
    let fields: Vec<String> = value
        .get("fields")
        .and_then(|v| v.as_array())
        .map(|items| {
            items
                .iter()
                .filter_map(|v| v.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default();
    if fields.is_empty() {
        return Err("授权单 fields 不能为空（必须逐列批准）".into());
    }
    let window_start = p2_time(value, "window_start").ok_or("授权单缺少合法 window_start")?;
    let window_end = p2_time(value, "window_end").ok_or("授权单缺少合法 window_end")?;
    let page_size = p2_number_u32(value, "page_size").ok_or("授权单缺少 page_size")?;
    let max_total_requests =
        p2_number_u32(value, "max_total_requests").ok_or("授权单缺少 max_total_requests")?;
    let terminate_allowed = p2_field(value, "terminate_allowed")
        .and_then(|v| v.as_bool())
        .unwrap_or(true);
    let mut sheets = BTreeMap::new();
    sheets.insert(sheet_id, fields.into_iter().collect::<BTreeSet<_>>());
    Ok(P2Grant {
        grant_id,
        approved_by: p2_string(value, "approved_by"),
        approved_endpoint: endpoint.clone(),
        endpoint,
        approved_file_id,
        file_id,
        sheets,
        window_start,
        window_end,
        approved_subject: p2_string(value, "approved_subject"),
        page_size,
        max_total_requests,
        terminate_allowed,
        long_term: false,
    })
}

fn p2_json_error(code: &str, message: &str) -> serde_json::Value {
    serde_json::json!({ "ok": false, "error": { "code": code, "message": message } })
}

fn p2_execute<T: P2Transport>(
    transport: T,
    credential: Arc<dyn P2Credential>,
    gate: &P2Gate,
    state: Arc<SqliteP2State>,
    request: &P2ReadRequest,
    evidence_dir: Option<PathBuf>,
) -> std::result::Result<P2ReadOutcome, P2Error> {
    let mut entry = P2ReadOnlyEntry::new(transport, Some(credential)).with_state(state);
    if let Some(dir) = evidence_dir {
        entry = entry.with_evidence_dir(dir);
    }
    entry.read(gate, request)
}

/// 取证目录：`--eval-dir` 优先；缺省落到数据目录 `evidence/p2-raw`（失败也留现场）。
fn p2_evidence_dir(args: &[String]) -> Option<PathBuf> {
    if let Some(path) = arg_value(args, "--eval-dir") {
        return Some(PathBuf::from(path));
    }
    let data_dir = arg_value(args, "--data-dir").map(PathBuf::from);
    voucher_core::AppPaths::resolve(data_dir)
        .ok()
        .map(|paths| paths.base.join("evidence").join("p2-raw"))
}

/// `wps-p2-read`：P2 只读入口的最小 CLI。
///
/// 设计约束（与 A2 授权单一致）：
/// - 端点只接受本机回环主机名，CLI 自身无法指向真实 WPS；
/// - 默认 `offline` 传输（零发网），`loopback-tls` 需显式测试 CA；
/// - 凭据固定合成 token，不读钥匙串、不接受外部 token；
/// - `--check` 只做发网前预检，不写状态库、不发网。
fn wps_p2_read(args: &[String]) -> ExitCode {
    let Some(grant_path) = arg_value(args, "--grant") else {
        return fail(2, "wps-p2-read 需要 --grant <授权.json>");
    };
    let check_only = args.iter().any(|a| a == "--check");
    let want_stats = args.iter().any(|a| a == "--stats");
    let transport_kind = arg_value(args, "--transport").unwrap_or_else(|| "offline".into());
    if !matches!(
        transport_kind.as_str(),
        "offline" | "loopback-tls" | "https"
    ) {
        return fail(2, format!("未知 --transport：{transport_kind}"));
    }
    let allow_real_endpoint = args.iter().any(|a| a == "--allow-real-endpoint");
    if transport_kind == "https" && !allow_real_endpoint {
        return fail(
            2,
            "https 真实端点模式默认关闭：须显式加 --allow-real-endpoint 才放行",
        );
    }
    if !check_only && transport_kind == "loopback-tls" && arg_value(args, "--trust-root").is_none()
    {
        return fail(2, "loopback-tls 需要 --trust-root <测试 CA DER>");
    }
    if !check_only && arg_value(args, "--state").is_none() {
        return fail(2, "执行模式需要 --state <状态.db>（单次授权跨重启防重）");
    }
    // 真实端点模式必须在发网前读到凭据；读不到就地结束，且不在任何输出里回显内容。
    let real_token = if transport_kind == "https" {
        let Some(path) = arg_value(args, "--token-file") else {
            return fail(2, "https 真实端点模式需要 --token-file <凭据文件>");
        };
        match read_token_file(&path) {
            Ok(token) => Some(token),
            Err(message) => return fail(2, message),
        }
    } else {
        None
    };

    let raw = match std::fs::read_to_string(&grant_path) {
        Ok(raw) => raw,
        Err(e) => return fail(1, format!("授权单不可读：{e}")),
    };
    let value: serde_json::Value = match serde_json::from_str(&raw) {
        Ok(value) => value,
        Err(e) => return fail(2, format!("授权单不是合法 JSON：{e}")),
    };
    let grant = match p2_grant_from_value(&value, allow_real_endpoint) {
        Ok(grant) => grant,
        Err(message) => {
            println!("{}", p2_json_error("P2_E_GRANT", &message));
            return ExitCode::from(2);
        }
    };
    // 预期传输：签批单写了 `transport` 就必须与 `--transport` 逐字一致。
    let declared_transport = match p2_declared_transport(&value) {
        Ok(value) => value,
        Err(message) => return fail(2, format!("{message}（本次未发任何请求，也未消费授权）")),
    };
    if let Some(declared) = &declared_transport {
        if *declared != transport_kind {
            return fail(
                2,
                format!(
                    "授权单声明 transport={declared}，而本次 --transport={transport_kind}；二者必须一致（本次未发任何请求，也未消费授权）"
                ),
            );
        }
    }
    // 端点与传输必须自洽：真实端点却用默认 offline 桩，会在零请求下烧掉一次性授权
    // （2026-11-24 事故）。此检查在登记消费之前，失败不留消费记录。
    if transport_kind == "offline" && !P2_CLI_LOOPBACK_HOSTS.contains(&grant.endpoint.host()) {
        return fail(
            2,
            "授权单端点为真实端点，须显式 --transport https（本次未发任何请求，也未消费授权）",
        );
    }
    let subject = arg_value(args, "--subject").or_else(|| grant.approved_subject.clone());
    let cursor = arg_value(args, "--cursor");
    let request = P2ReadRequest {
        sheet_id: p2_number_i64(&value, "sheet_id").unwrap_or_default(),
        cursor,
        page_size: grant.page_size as usize,
    };

    if check_only {
        return match grant.preflight(
            Utc::now(),
            P2Action::ListRecords,
            subject.as_deref(),
            request.sheet_id,
        ) {
            Ok(()) => {
                println!(
                    "{}",
                    serde_json::json!({
                        "ok": true,
                        "check": "preflight",
                        "transport": transport_kind,
                        "real_endpoint": transport_kind == "https",
                        "credential_file": real_token.is_some(),
                        "grant_id": grant.grant_id,
                        "host": grant.endpoint.host(),
                        "sheet_id": request.sheet_id,
                        "page_size": grant.page_size,
                        "fields": grant.sheets.values().next().map(|set| set.len()),
                        "terminate_allowed": grant.terminate_allowed,
                    })
                );
                ExitCode::SUCCESS
            }
            Err(err) => {
                println!("{}", p2_json_error(err.code(), &err.to_string()));
                ExitCode::from(1)
            }
        };
    }

    let state_path = PathBuf::from(arg_value(args, "--state").unwrap_or_default());
    let state = match SqliteP2State::open(&state_path) {
        Ok(state) => Arc::new(state),
        Err(err) => {
            println!("{}", p2_json_error(err.code(), &err.to_string()));
            return ExitCode::from(1);
        }
    };
    let gate = P2Gate::open(grant.clone());
    let evidence_dir = p2_evidence_dir(args);
    let outcome = match transport_kind.as_str() {
        "offline" => p2_execute(
            UnavailableP2Transport,
            Arc::new(SyntheticCredential {
                subject: subject.clone(),
            }) as Arc<dyn P2Credential>,
            &gate,
            state,
            &request,
            evidence_dir.clone(),
        ),
        "loopback-tls" => {
            let trust = match std::fs::read(arg_value(args, "--trust-root").unwrap_or_default()) {
                Ok(bytes) => bytes,
                Err(e) => return fail(2, format!("测试 CA 不可读：{e}")),
            };
            let address = SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), grant.endpoint.port());
            let transport = match HttpsP2Transport::builder(grant.endpoint.clone())
                .resolve(grant.endpoint.host(), address)
                .trust_root_der(trust)
                .build()
            {
                Ok(transport) => transport,
                Err(err) => {
                    println!("{}", p2_json_error(err.code(), &err.to_string()));
                    return ExitCode::from(1);
                }
            };
            p2_execute(
                transport,
                Arc::new(SyntheticCredential {
                    subject: subject.clone(),
                }) as Arc<dyn P2Credential>,
                &gate,
                state,
                &request,
                evidence_dir.clone(),
            )
        }
        _ => {
            let Some(token) = real_token else {
                return fail(2, "https 模式缺少凭据（内部状态异常）");
            };
            let mut builder = HttpsP2Transport::builder(grant.endpoint.clone());
            if let Some(path) = arg_value(args, "--trust-root") {
                match std::fs::read(&path) {
                    Ok(bytes) => builder = builder.trust_root_der(bytes),
                    Err(e) => return fail(2, format!("信任根不可读：{e}")),
                }
            }
            let transport = match builder.build() {
                Ok(transport) => transport,
                Err(err) => {
                    println!("{}", p2_json_error(err.code(), &err.to_string()));
                    return ExitCode::from(1);
                }
            };
            p2_execute(
                transport,
                Arc::new(FileTokenCredential {
                    token,
                    subject: subject.clone(),
                }) as Arc<dyn P2Credential>,
                &gate,
                state,
                &request,
                evidence_dir.clone(),
            )
        }
    };

    let granted_fields: Vec<String> = grant
        .sheets
        .get(&(p2_number_i64(&value, "sheet_id").unwrap_or_default() as i64))
        .map(|set| set.iter().cloned().collect())
        .unwrap_or_default();
    match outcome {
        Ok(outcome) => {
            println!(
                "{}",
                serde_json::json!({
                    "ok": true,
                    "transport": transport_kind,
                    "real_endpoint": transport_kind == "https",
                    "grant_id": grant.grant_id,
                    "sheet_id": outcome.sheet_id,
                    "record_count": outcome.records.len(),
                    "cursor": outcome.cursor,
                    "total": outcome.total,
                    "attempts_used": outcome.attempts_used,
                    "actions": {
                        "initialize": outcome.actions.initialize,
                        "read": outcome.actions.read,
                        "notify": outcome.actions.notify,
                        "terminate": outcome.actions.terminate,
                        "total": outcome.actions.total,
                    },
                    "termination": outcome.termination.message(),
                    "stats": if want_stats {
                        Some(field_stats(&outcome.records, &granted_fields))
                    } else {
                        None
                    },
                })
            );
            ExitCode::SUCCESS
        }
        Err(err) => {
            println!("{}", p2_json_error(err.code(), &err.to_string()));
            ExitCode::from(1)
        }
    }
}

/// 从扫描授权单 JSON 还原 `P2ScanSpec`；缺项一律报参数错误，不默认放行。
/// 授权单「预期传输」字段：签批人写明这一单只能怎么发网，
/// CLI 的 `--transport` 必须与之逐字一致，否则在登记消费之前拒绝。
///
/// 缺失该字段时返回 `None`（向后兼容旧授权单），由端点一致性闸门兜底。
fn p2_declared_transport(value: &serde_json::Value) -> std::result::Result<Option<String>, String> {
    match value.get("transport") {
        None => Ok(None),
        Some(serde_json::Value::String(text)) => {
            let text = text.trim();
            if !matches!(text, "offline" | "loopback-tls" | "https") {
                return Err(format!(
                    "授权单 transport 只能是 offline/loopback-tls/https，收到 {text}"
                ));
            }
            Ok(Some(text.to_string()))
        }
        Some(_) => Err("授权单 transport 必须是字符串".to_string()),
    }
}

fn p2_scan_spec_from_value(
    value: &serde_json::Value,
    allow_real_endpoint: bool,
) -> std::result::Result<P2ScanSpec, String> {
    let grant_id = p2_string(value, "grant_id").ok_or("授权单缺少 grant_id")?;
    let approved_by = p2_string(value, "approved_by").ok_or("授权单缺少 approved_by（签批人）")?;
    let endpoint_raw = p2_string(value, "endpoint").ok_or("授权单缺少 endpoint")?;
    let endpoint = P2Endpoint::parse(&endpoint_raw).map_err(|e| e.to_string())?;
    if !P2_CLI_LOOPBACK_HOSTS.contains(&endpoint.host()) && !allow_real_endpoint {
        return Err(format!(
            "CLI 默认只允许本机回环端点（{}），拒绝 {}；真实端点须显式加 --allow-real-endpoint",
            P2_CLI_LOOPBACK_HOSTS.join("/"),
            endpoint.host()
        ));
    }
    let file_id = p2_string(value, "file_id").ok_or("授权单缺少 file_id")?;
    // Q2 约束①：签批目标必须单独写明，不能用请求侧的 file_id 自证。
    let approved_file_id = p2_string(value, "approved_file_id")
        .ok_or("授权单缺少 approved_file_id（签批目标；不得只写 file_id 自证）")?;
    // Q2 约束⑤：签批主体。缺失不报错（由 `check_subject` 在执行前拒绝），
    // 但 `--check` 会明确标出 `subject_state=missing`。
    let approved_subject = p2_string(value, "approved_subject");
    let entries = value
        .get("sheets")
        .and_then(|v| v.as_array())
        .ok_or("授权单缺少 sheets 数组（每项 sheet_id + fields）")?;
    let mut sheets = BTreeMap::new();
    let mut pages = BTreeMap::new();
    for entry in entries {
        let sheet_id = p2_number_i64(entry, "sheet_id").ok_or("sheets 项缺少 sheet_id")?;
        let fields: BTreeSet<String> = entry
            .get("fields")
            .and_then(|v| v.as_array())
            .map(|items| {
                items
                    .iter()
                    .filter_map(|v| v.as_str().map(str::to_string))
                    .collect()
            })
            .unwrap_or_default();
        if fields.is_empty() {
            return Err(format!("表 {sheet_id} 缺少 fields（必须逐列批准）"));
        }
        let page_count = p2_number_u32(entry, "pages")
            .or_else(|| {
                value
                    .get("pages")
                    .and_then(|p| p.get(sheet_id.to_string()))
                    .and_then(|v| v.as_u64())
                    .and_then(|v| u32::try_from(v).ok())
            })
            .ok_or_else(|| format!("表 {sheet_id} 缺少 pages（锁死页数）"))?;
        sheets.insert(sheet_id, fields);
        pages.insert(sheet_id, page_count);
    }
    let page_size = p2_number_u32(value, "page_size").ok_or("授权单缺少 page_size")?;
    let window_start = p2_time(value, "window_start").ok_or("授权单缺少合法 window_start")?;
    let window_end = p2_time(value, "window_end").ok_or("授权单缺少合法 window_end")?;
    let required: u32 = pages.values().map(|p| p * 2).sum();
    let max_reads = p2_number_u32(value, "max_reads").unwrap_or(required);
    let max_total = p2_number_u32(value, "max_total_requests").unwrap_or(max_reads + 6);
    let terminate_allowed = p2_field(value, "terminate_allowed")
        .and_then(|v| v.as_bool())
        .unwrap_or(true);
    Ok(P2ScanSpec {
        endpoint,
        file_id,
        approved_file_id,
        grant_id,
        approved_by,
        approved_subject,
        sheets,
        pages,
        page_size,
        window_start,
        window_end,
        max_reads,
        max_total,
        terminate_allowed,
    })
}

fn scan_outcome_json(
    outcome: &P2ScanOutcome,
    spec: &P2ScanSpec,
    transport: &str,
    subject_state: &str,
) -> serde_json::Value {
    let sheets = |list: &[P2SheetScan]| {
        list.iter()
            .map(|s| {
                serde_json::json!({
                    "sheet_id": s.sheet_id,
                    "pages_read": s.pages_read,
                    "records": s.records,
                    "digest": s.digest,
                })
            })
            .collect::<Vec<_>>()
    };
    serde_json::json!({
        "ok": true,
        "transport": transport,
        "real_endpoint": transport == "https",
        "grant_id": spec.grant_id,
        "file_id_masked": voucher_core::services::wps_p2::mask_id(&spec.file_id),
        "target_binding": spec.file_id == spec.approved_file_id,
        "subject_state": subject_state,
        "stable": outcome.stable,
        "reads": outcome.reads,
        "pass1": sheets(&outcome.pass1),
        "pass2": sheets(&outcome.pass2),
        "actions": {
            "initialize": outcome.actions.initialize,
            "read": outcome.actions.read,
            "notify": outcome.actions.notify,
            "terminate": outcome.actions.terminate,
            "total": outcome.actions.total,
        },
        "termination": outcome.termination.message(),
    })
}

/// `wps-p2-scan`：扫描运行（两遍全表只读）。
///
/// 与 `wps-p2-read` 相同端点/凭据边界；额外约束：
/// - 不提供 `--cursor`/`--page`：游标只在运行内使用，外部注入一律拒绝；
/// - 必须 `--state`（运行级只登记一次）；
/// - `--check` 只校验授权单与规格，不建状态库、不发网。
fn wps_p2_scan(args: &[String]) -> ExitCode {
    if args.iter().any(|a| a == "--cursor" || a == "--page") {
        return fail(
            2,
            "扫描运行不允许 --cursor/--page：游标只在运行内使用，外部注入一律拒绝",
        );
    }
    let Some(grant_path) = arg_value(args, "--grant") else {
        return fail(2, "wps-p2-scan 需要 --grant <授权.json>");
    };
    let check_only = args.iter().any(|a| a == "--check");
    let transport_kind = arg_value(args, "--transport").unwrap_or_else(|| "offline".into());
    if !matches!(
        transport_kind.as_str(),
        "offline" | "loopback-tls" | "https"
    ) {
        return fail(2, format!("未知 --transport：{transport_kind}"));
    }
    let allow_real_endpoint = args.iter().any(|a| a == "--allow-real-endpoint");
    if transport_kind == "https" && !allow_real_endpoint {
        return fail(
            2,
            "https 真实端点模式默认关闭：须显式加 --allow-real-endpoint 才放行",
        );
    }
    if !check_only && transport_kind == "loopback-tls" && arg_value(args, "--trust-root").is_none()
    {
        return fail(2, "loopback-tls 需要 --trust-root <测试 CA DER>");
    }
    if !check_only && arg_value(args, "--state").is_none() {
        return fail(2, "执行模式需要 --state <状态.db>（运行级只登记一次）");
    }
    let real_token = if transport_kind == "https" {
        let Some(path) = arg_value(args, "--token-file") else {
            return fail(2, "https 真实端点模式需要 --token-file <凭据文件>");
        };
        match read_token_file(&path) {
            Ok(token) => Some(token),
            Err(message) => return fail(2, message),
        }
    } else {
        None
    };

    let raw = match std::fs::read_to_string(&grant_path) {
        Ok(raw) => raw,
        Err(e) => return fail(1, format!("授权单不可读：{e}")),
    };
    let value: serde_json::Value = match serde_json::from_str(&raw) {
        Ok(value) => value,
        Err(e) => return fail(2, format!("授权单不是合法 JSON：{e}")),
    };
    let spec = match p2_scan_spec_from_value(&value, allow_real_endpoint) {
        Ok(spec) => spec,
        Err(message) => {
            println!("{}", p2_json_error("P2_E_GRANT", &message));
            return ExitCode::from(2);
        }
    };
    // 预期传输：签批单写了 `transport` 就必须与 `--transport` 逐字一致。
    let declared_transport = match p2_declared_transport(&value) {
        Ok(value) => value,
        Err(message) => return fail(2, format!("{message}（本次未发任何请求，也未消费授权）")),
    };
    if let Some(declared) = &declared_transport {
        if *declared != transport_kind {
            return fail(
                2,
                format!(
                    "授权单声明 transport={declared}，而本次 --transport={transport_kind}；二者必须一致（本次未发任何请求，也未消费授权）"
                ),
            );
        }
    }
    // 端点与传输必须自洽：授权单写的是真实端点、却用默认 offline 桩，
    // 会让一次性授权在「零请求」下被烧掉（2026-11-24 事故）。
    // 该检查在登记消费之前，故失败不产生消费记录、不发任何请求。
    if transport_kind == "offline" && !P2_CLI_LOOPBACK_HOSTS.contains(&spec.endpoint.host()) {
        return fail(
            2,
            "授权单端点为真实端点，须显式 --transport https（本次未发任何请求，也未消费授权）",
        );
    }
    // Q2 约束⑤：主体可由签批单 `approved_subject` 给出，或由本机 `--subject` 显式声明。
    // `--subject` 属操作者自述，**不构成服务端核对**；凭据文件不含账号标识，故此格只能标注自述。
    let subject_arg = arg_value(args, "--subject");
    let subject = subject_arg
        .clone()
        .or_else(|| spec.approved_subject.clone());
    let subject_state = match subject_arg.as_deref() {
        Some(_) => "declared-cli",
        None if subject.is_some() => "declared-grant",
        None => "missing",
    };
    if check_only {
        if let Err(err) = spec.validate() {
            println!("{}", p2_json_error(err.code(), &err.to_string()));
            return ExitCode::from(1);
        }
        if let Err(err) = spec.check_subject(subject.as_deref()) {
            println!("{}", p2_json_error(err.code(), &err.to_string()));
            return ExitCode::from(1);
        }
        println!(
            "{}",
            serde_json::json!({
                "ok": true,
                "check": "scan-preflight",
                "transport": transport_kind,
                "real_endpoint": transport_kind == "https",
                "grant_id": spec.grant_id,
                "host": spec.endpoint.host(),
                "file_id_masked": voucher_core::services::wps_p2::mask_id(&spec.file_id),
                "target_binding": spec.file_id == spec.approved_file_id,
                "declared_transport": declared_transport,
                "transport_matched": declared_transport.as_deref().map(|d| d == transport_kind),
                "subject_state": subject_state,
                "subject_note": "主体为签批单/本机声明值，非服务端核对",
                "sheets": spec.sheets.keys().collect::<Vec<_>>(),
                "pages": spec.pages,
                "required_reads": spec.required_reads(),
                "max_reads": spec.max_reads,
                "max_total_requests": spec.max_total,
            })
        );
        return ExitCode::SUCCESS;
    }

    let state = match SqliteP2State::open(std::path::Path::new(
        &arg_value(args, "--state").unwrap_or_default(),
    )) {
        Ok(state) => Arc::new(state),
        Err(err) => {
            println!("{}", p2_json_error(err.code(), &err.to_string()));
            return ExitCode::from(1);
        }
    };
    let endpoint = spec.endpoint.clone();
    let host = endpoint.host().to_string();
    let port = endpoint.port();
    let trust_root = arg_value(args, "--trust-root");
    let credential: Arc<dyn P2Credential> = match transport_kind.as_str() {
        "https" => {
            let Some(token) = real_token else {
                return fail(2, "https 模式缺少凭据（内部状态异常）");
            };
            Arc::new(FileTokenCredential {
                token,
                // 不再用签批人姓名冒充账号主体：主体只能来自签批单或 `--subject`。
                subject: subject.clone(),
            })
        }
        _ => Arc::new(FileTokenCredential {
            token: P2_CLI_SYNTHETIC_TOKEN.to_string(),
            subject: subject.clone(),
        }),
    };

    let evidence_dir = p2_evidence_dir(args);
    let outcome = match transport_kind.as_str() {
        "offline" => {
            let mut run =
                P2ScanRun::new(UnavailableP2Transport, Some(credential)).with_state(state);
            if let Some(dir) = evidence_dir {
                run = run.with_evidence_dir(dir);
            }
            run.run(&spec)
        }
        _ => {
            let mut builder = HttpsP2Transport::builder(endpoint.clone());
            if let Some(path) = &trust_root {
                match std::fs::read(path) {
                    Ok(bytes) => builder = builder.trust_root_der(bytes),
                    Err(e) => return fail(2, format!("信任根不可读：{e}")),
                }
            }
            if transport_kind == "loopback-tls" {
                let addr = format!("127.0.0.1:{port}");
                let Ok(sock) = addr.parse() else {
                    return fail(2, "回环地址解析失败");
                };
                builder = builder.resolve(&host, sock);
            }
            let transport = match builder.build() {
                Ok(transport) => transport,
                Err(err) => {
                    println!("{}", p2_json_error(err.code(), &err.to_string()));
                    return ExitCode::from(1);
                }
            };
            let mut run = P2ScanRun::new(transport, Some(credential)).with_state(state);
            if let Some(dir) = evidence_dir {
                run = run.with_evidence_dir(dir);
            }
            run.run(&spec)
        }
    };

    match outcome {
        Ok(outcome) => {
            println!(
                "{}",
                scan_outcome_json(&outcome, &spec, &transport_kind, subject_state)
            );
            ExitCode::SUCCESS
        }
        Err(err) => {
            println!("{}", p2_json_error(err.code(), &err.to_string()));
            ExitCode::from(1)
        }
    }
}

/// `wps-p2-longterm`：手动跑一轮**已签长期只读单**（2026-11-25 v0.1，仅表 3/4）。
///
/// 设计约束：
/// - 零写入：只走 `run_long_term_round_with_evidence`，内部唯一动作是 `dbsheet.list_records`；
/// - 每表只读首页，游标由运行内部决定，故 `--cursor`/`--page` 一律拒绝；
/// - `--state` 必填（单轮只登记一次）；本命令不给生产数据目录任何默认值；
/// - `--check` 只解析授权单并打印结构：不建状态库、不读 token、不发网；
/// - 失败也留现场：形状不符/非 2xx 时把打码后的原始响应落盘，错误文案带出文件路径。
fn wps_p2_longterm(args: &[String]) -> ExitCode {
    if args.iter().any(|a| a == "--cursor" || a == "--page") {
        return fail(
            2,
            "长期轮次不接受 --cursor/--page：每表只读首页，游标只在运行内使用",
        );
    }
    let Some(grant_path) = arg_value(args, "--grant") else {
        return fail(2, "wps-p2-longterm 需要 --grant <长期授权.json>");
    };
    let check_only = args.iter().any(|a| a == "--check");
    let grant = match load_long_term_grant(std::path::Path::new(&grant_path)) {
        Ok(grant) => grant,
        Err(message) => {
            println!("{}", p2_json_error("P2_E_GRANT", &message));
            return ExitCode::from(2);
        }
    };
    if check_only {
        println!(
            "{}",
            serde_json::json!({
                "ok": true,
                "check": "longterm-preflight",
                "network": "none",
                "state_db": "not-created",
                "grant_id": grant.grant.grant_id,
                "signed_by": grant.signed_by,
                "signed_at": grant.signed_at.to_rfc3339(),
                "file_id_masked": voucher_core::services::wps_p2::mask_id(&grant.grant.file_id),
                "target_binding": grant.grant.file_id == grant.grant.approved_file_id,
                "endpoint_host": grant.grant.endpoint.host(),
                "sheets": grant.grant.sheets.keys().collect::<Vec<_>>(),
                "fields_per_sheet": grant.grant.sheets.iter().map(|(id, fields)| (*id, fields.len())).collect::<BTreeMap<_, _>>(),
                "approved_subject": grant.grant.approved_subject,
                "daily_rounds": 1,
                "daily_time": format!("{:02}:{:02}", grant.daily_hour, grant.daily_minute),
                "window_start": grant.grant.window_start.to_rfc3339(),
                "window_end": grant.grant.window_end.to_rfc3339(),
                "window_note": "窗口=当日 22:00（本机时区）起 15 分钟；窗口外执行会在 preflight 阶段被拒绝，不发任何请求",
                "page_size": grant.grant.page_size,
                "max_total_requests": grant.grant.max_total_requests,
                "max_reads_per_round": voucher_core::services::wps_p2::P2_LONG_TERM_MAX_READS_PER_ROUND,
            })
        );
        return ExitCode::SUCCESS;
    }

    let Some(token_path) = arg_value(args, "--token-file") else {
        return fail(
            2,
            "执行模式需要 --token-file <p2_token>（长期单要用真实凭据；只看结构请加 --check）",
        );
    };
    let Some(state_path) = arg_value(args, "--state") else {
        return fail(2, "执行模式需要 --state <状态.db>（单轮只登记一次）");
    };
    let limit = match arg_value(args, "--limit") {
        Some(raw) => match raw.parse::<u32>() {
            Ok(value) if value >= 1 => value,
            _ => return fail(2, format!("--limit 必须是正整数：{raw}")),
        },
        None => voucher_core::services::wps_p2::P2_LONG_TERM_MAX_READS_PER_ROUND,
    };
    // 取证目录：显式 --eval-dir 优先；缺省落系统临时目录，绝不默认写生产数据目录。
    let evidence_dir = arg_value(args, "--eval-dir")
        .map(PathBuf::from)
        .unwrap_or_else(|| std::env::temp_dir().join("voucher-p2-longterm-raw"));

    let outcome = run_long_term_round_with_evidence(
        &grant,
        std::path::Path::new(&token_path),
        std::path::Path::new(&state_path),
        limit,
        Some(&evidence_dir),
    );
    match outcome {
        Ok(report) => {
            println!(
                "{}",
                serde_json::json!({
                    "ok": true,
                    "check": "longterm-round",
                    "grant_id": grant.grant.grant_id,
                    "limit": limit,
                    "queries": report.queries,
                    "records": report.records,
                    "budget_exhausted": report.budget_exhausted,
                    "sheets": report.sheets.iter().map(|sheet| serde_json::json!({
                        "sheet_id": sheet.sheet_id,
                        "records": sheet.records,
                        "has_more": sheet.has_more,
                    })).collect::<Vec<_>>(),
                    "evidence_dir": evidence_dir,
                })
            );
            ExitCode::SUCCESS
        }
        Err(err) => {
            println!(
                "{}",
                p2_json_error(
                    err.code(),
                    &format!("{}；取证目录 {}", err, evidence_dir.display())
                )
            );
            ExitCode::from(1)
        }
    }
}

/// 字段级脱敏统计：只回「非空计数 + JSON 类型分布 + 类日期计数」，不回任何具体值。
///
/// 目的：回答「金额是数值还是字符串」「日期是什么形状」「自增列是否可读」这类
/// 写入映射问题，同时不把业务数据落到输出、日志或审计里。
fn field_stats(records: &[serde_json::Value], granted: &[String]) -> serde_json::Value {
    let mut fields: Vec<serde_json::Value> = Vec::new();
    for name in granted {
        let mut non_null = 0usize;
        let mut date_like = 0usize;
        let mut types = std::collections::BTreeMap::<&'static str, usize>::new();
        for record in records {
            let scope = record.get("fields").unwrap_or(record);
            match scope.get(name) {
                None | Some(serde_json::Value::Null) => {}
                Some(value) => {
                    non_null += 1;
                    let kind = match value {
                        serde_json::Value::Number(_) => "number",
                        serde_json::Value::String(_) => "string",
                        serde_json::Value::Bool(_) => "boolean",
                        serde_json::Value::Array(_) => "array",
                        serde_json::Value::Object(_) => "object",
                        serde_json::Value::Null => "null",
                    };
                    *types.entry(kind).or_default() += 1;
                    if is_date_like(value) {
                        date_like += 1;
                    }
                }
            }
        }
        fields.push(serde_json::json!({
            "field": name,
            "non_null": non_null,
            "date_like": date_like,
            "types": types,
        }));
    }
    serde_json::json!({
        "sampled": records.len(),
        "fields": fields,
        "note": "只统计非空计数与 JSON 类型，不输出任何字段值",
    })
}

/// 形态判断（不看语义）：`2026-11-01`、`2026/11/01`、`2026-11-01T08:00:00Z` 都算类日期字符串。
fn is_date_like(value: &serde_json::Value) -> bool {
    let Some(text) = value.as_str() else {
        return false;
    };
    let trimmed = text.trim();
    if trimmed.len() < 8 {
        return false;
    }
    let separators = trimmed.matches(['-', '/']).count();
    let digits = trimmed.chars().filter(|c| c.is_ascii_digit()).count();
    separators >= 2 && digits >= 6
}

/// 离线干跑传输：任何初始化或调用都直接报错。
///
/// 干跑只走本地预检，本来不会碰传输层；这个实现是「即便将来有人把预检改成发网，
/// 也发不出去」的硬边界——没有 URL、没有凭据、没有 HTTP 客户端。
struct OfflineDryRunTransport;

impl voucher_core::services::wps::WpsTransport for OfflineDryRunTransport {
    fn initialize(
        &self,
        _auth: Option<&str>,
    ) -> std::result::Result<String, voucher_core::services::wps::WpsError> {
        Err(voucher_core::services::wps::WpsError::Protocol(
            "离线干跑：拒绝建立远端会话".into(),
        ))
    }

    fn call(
        &self,
        _session_id: &str,
        action: &str,
        _args: &serde_json::Value,
        _auth: Option<&str>,
    ) -> std::result::Result<serde_json::Value, voucher_core::services::wps::WpsError> {
        Err(voucher_core::services::wps::WpsError::Protocol(format!(
            "离线干跑：拒绝远端调用 {action}"
        )))
    }
}

/// 把输入 JSON 解析成干跑请求；任何形状问题都返回人话错误（调用方按 exit 2 处理）。
/// 每条记录可选的引用/目标字段，形状以核心 `W2CreateRequest` 为准：
/// `required_refs: [{"sheet_id": int, "business_key": "..."}]`（核心按业务键查索引）、
/// `required_ref_ids: [{"sheet_id": int, "record_id": "..."}]`（核心按原记录 ID 查索引）、
/// `target_voucher_id: int | null`。
fn parse_dry_run_requests(
    raw: &serde_json::Value,
) -> std::result::Result<(i64, Vec<voucher_core::services::wps_w2::W2CreateRequest>), String> {
    use voucher_core::services::wps_doc_guard::doc_spec_for_sheet;
    use voucher_core::services::wps_w2::W2CreateRequest;

    let sheet_id = raw
        .get("sheet_id")
        .and_then(serde_json::Value::as_i64)
        .ok_or_else(|| "输入缺少整数 sheet_id".to_string())?;
    let records = raw
        .get("records")
        .and_then(serde_json::Value::as_array)
        .filter(|records| !records.is_empty())
        .ok_or_else(|| "输入 records 缺失或为空".to_string())?;
    // 只有 doc guard 覆盖的单号表才有固定 record_type；其余表按两位数字兜底，
    // 保证 05/07 这类「只查重」表也能把表号带进拒绝文案。
    let record_type = doc_spec_for_sheet(sheet_id)
        .map(|spec| spec.record_type.to_string())
        .unwrap_or_else(|| format!("{sheet_id:02}"));

    let mut requests = Vec::with_capacity(records.len());
    for (index, record) in records.iter().enumerate() {
        let fields = record
            .get("fields")
            .filter(|fields| fields.is_object())
            .ok_or_else(|| format!("第 {} 条记录缺少对象字段 fields", index + 1))?;
        let idempotency_key = record
            .get("idempotency_key")
            .and_then(serde_json::Value::as_str)
            .map(str::trim)
            .filter(|key| !key.is_empty())
            .ok_or_else(|| format!("第 {} 条记录缺少非空 idempotency_key", index + 1))?;

        let mut request =
            W2CreateRequest::new(sheet_id, &record_type, fields.clone(), idempotency_key);
        if sheet_id == 9 {
            request.period = record
                .get("period")
                .and_then(serde_json::Value::as_str)
                .map(str::to_string);
        } else {
            // 业务日期必须显式给出：预检拒绝「拿录入日兜底」，CLI 也不猜。
            request.business_date = record
                .get("business_date")
                .and_then(serde_json::Value::as_str)
                .map(str::to_string);
        }
        request.required_refs = parse_ref_pairs(
            record.get("required_refs"),
            index,
            "required_refs",
            "business_key",
        )?;
        request.required_ref_ids = parse_ref_pairs(
            record.get("required_ref_ids"),
            index,
            "required_ref_ids",
            "record_id",
        )?;
        request.target_voucher_id = match record.get("target_voucher_id") {
            None | Some(serde_json::Value::Null) => None,
            Some(value) => Some(value.as_i64().ok_or_else(|| {
                format!(
                    "第 {} 条记录 target_voucher_id 必须是整数或 null",
                    index + 1
                )
            })?),
        };
        requests.push(request);
    }
    Ok((sheet_id, requests))
}

/// 解析「(sheet_id, 字符串键)」数组；缺省与空数组等价，形状错误精确到第几条第几项。
fn parse_ref_pairs(
    raw: Option<&serde_json::Value>,
    index: usize,
    field: &str,
    key: &str,
) -> std::result::Result<Vec<(i64, String)>, String> {
    let Some(value) = raw else {
        return Ok(Vec::new());
    };
    let items = value.as_array().ok_or_else(|| {
        format!(
            "第 {} 条记录 {field} 必须是数组（每项 {{\"sheet_id\": 整数, \"{key}\": 字符串}}）",
            index + 1
        )
    })?;
    let mut pairs = Vec::with_capacity(items.len());
    for (position, item) in items.iter().enumerate() {
        let sheet_id = item
            .get("sheet_id")
            .and_then(serde_json::Value::as_i64)
            .ok_or_else(|| {
                format!(
                    "第 {} 条记录 {field}[{position}] 缺少整数 sheet_id",
                    index + 1
                )
            })?;
        let text = item
            .get(key)
            .and_then(serde_json::Value::as_str)
            .map(str::trim)
            .filter(|text| !text.is_empty())
            .ok_or_else(|| format!("第 {} 条记录 {field}[{position}] 缺少非空 {key}", index + 1))?;
        pairs.push((sheet_id, text.to_string()));
    }
    Ok(pairs)
}

/// 拒绝码 → 人读的守卫名；只做展示映射，不新增也不改写任何判定规则。
fn dry_run_gate(code: Option<&str>) -> Option<&'static str> {
    match code {
        Some(code) if code.starts_with("WPS_E_REF_") => Some("reference"),
        Some("WPS_E_TARGET_MISSING") => Some("target_voucher"),
        _ => None,
    }
}

/// `w2-create-dry-run`：离线干跑一批新单，只回答「会被接受还是被哪道守卫拒绝」。
///
/// 只打开 `--db` 指向的本地 SQLite（不存在则新建并跑既有迁移），
/// 然后调 [`voucher_core::services::wps_create::WpsCreateFlow::dry_run`]——
/// 它在内部只走 `W2Sync::preflight`，不发网、不写业务表。C5 写入阻断不变。
fn w2_create_dry_run(args: &[String]) -> ExitCode {
    use voucher_core::services::wps::WpsStore;

    let (Some(db), Some(input)) = (arg_value(args, "--db"), arg_value(args, "--input")) else {
        return fail(2, "w2-create-dry-run 需要 --db 与 --input");
    };
    let input_path = std::path::PathBuf::from(&input);
    let raw = match std::fs::read_to_string(&input_path) {
        Ok(text) => text,
        Err(err) => return fail(2, format!("读取输入文件失败：{err}")),
    };
    let raw: serde_json::Value = match serde_json::from_str(&raw) {
        Ok(value) => value,
        Err(err) => return fail(2, format!("输入不是合法 JSON：{err}")),
    };
    let (sheet_id, requests) = match parse_dry_run_requests(&raw) {
        Ok(parsed) => parsed,
        Err(err) => return fail(2, err),
    };

    let db_path = std::path::PathBuf::from(&db);
    let allow_existing_db = args.iter().any(|arg| arg == "--allow-existing-db");
    // 路径守卫必须在 open 之前：open 本身就会改写 journal 模式，碰一下就是副作用。
    // 默认只接受「不存在或 0 字节」的路径；既有非空库一律拒绝，除非显式放行。
    let existing_non_empty = match std::fs::metadata(&db_path) {
        Ok(meta) => meta.is_file() && meta.len() > 0,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => false,
        Err(err) => return fail(2, format!("检查数据库路径失败：{err}")),
    };
    if existing_non_empty && !allow_existing_db {
        return fail(
            2,
            format!(
                "干跑只接受新建库：{} 已存在且非空；确需对既有库试跑请显式加 --allow-existing-db",
                db_path.display()
            ),
        );
    }
    if existing_non_empty {
        // 挂账 #77：既有库一律只读打开——不建目录、不切 WAL、不在目标库旁留 -wal/-shm。
        // 只读入口在 core（命令层不许碰连接池），缺表只报错，绝不自动补建。
        let readonly = match voucher_core::services::wps::WpsReadOnlyStore::open(&db_path) {
            Ok(store) => store,
            Err(err) => return fail(1, format!("只读打开既有库失败：{err}")),
        };
        if let Err(err) = readonly.ensure_schema() {
            return fail(1, format!("既有库缺少 WPS 同步表：{err}；干跑不会自动建表"));
        }
        return run_dry_run(&readonly.store(), sheet_id, &requests);
    }

    // 新建库分支保持原样：建目录 + 建库 + 迁移。
    let conn = match voucher_core::db::connection::open(&db_path) {
        Ok(conn) => conn,
        Err(err) => return fail(1, format!("打开数据库失败：{err}")),
    };
    let database = voucher_core::Database::new(conn);
    if let Err(err) = database.with_conn(voucher_core::db::schema::init) {
        return fail(1, format!("初始化数据库结构失败：{err}"));
    }
    run_dry_run(&WpsStore::from_db(&database), sheet_id, &requests)
}

/// 用给定的 store 跑一次干跑，打印单行 JSON。
///
/// store 可能来自新建库（读写连接）或既有库（只读连接）；函数本身不发网络、
/// 不写业务表，预检结论与拒绝码都由 `WpsCreateFlow::dry_run` 决定。
fn run_dry_run(
    store: &voucher_core::services::wps::WpsStore<'_>,
    sheet_id: i64,
    requests: &[voucher_core::services::wps_w2::W2CreateRequest],
) -> ExitCode {
    use voucher_core::services::wps::WpsClient;
    use voucher_core::services::wps_create::WpsCreateFlow;
    use voucher_core::services::wps_w2::W2Config;

    let client = WpsClient::new(OfflineDryRunTransport, "offline-dry-run");
    let flow = WpsCreateFlow::new(&client, store);

    let dry_run = match flow.dry_run(&W2Config::mock_write(), requests) {
        Ok(dry_run) => dry_run,
        Err(err) => return fail(1, format!("干跑预检失败：{err}")),
    };
    let outcomes = dry_run
        .outcomes
        .iter()
        .map(|outcome| {
            let status = match outcome.status {
                voucher_core::services::wps_create::WpsCreateStatus::WouldCreate => "would_create",
                voucher_core::services::wps_create::WpsCreateStatus::Rejected => "rejected",
            };
            serde_json::json!({
                "idempotency_key": outcome.idempotency_key,
                "status": status,
                "code": outcome.code,
                "message": outcome.message,
                "gate": dry_run_gate(outcome.code),
            })
        })
        .collect::<Vec<_>>();
    let payload = serde_json::json!({
        "ok": true,
        "command": "w2-create-dry-run",
        "transport": "offline",
        "accepted": dry_run.accepted,
        "sheet_id": sheet_id,
        "outcomes": outcomes,
    });
    // 单行 JSON：脚本直接 `| jq` 即可；拒绝是业务结果，仍 exit 0。
    println!("{}", serde_json::to_string(&payload).unwrap_or_default());
    ExitCode::SUCCESS
}

/// 干跑命令的静态判据：构造路径里没有真实网络符号。
///
/// 这是「命令层不可能发网」的第一道静态闸门，和第二道运行期闸门
/// （`OfflineDryRunTransport` 永远返回错误）互补。
#[cfg(test)]
mod w2_dry_run_source_tests {
    fn command_region() -> &'static str {
        let source = include_str!("main.rs");
        let start = source
            .find("/// 离线干跑传输")
            .expect("干跑命令的注释块存在");
        // 扫描到静态判据自己的注释为止：判据里的黑名单字面量不属于命令路径。
        let end = source[start..]
            .find("\n/// 干跑命令的静态判据")
            .map(|offset| start + offset)
            .expect("静态判据在命令之后");
        &source[start..end]
    }

    #[test]
    fn dry_run_command_path_has_no_real_network_symbols() {
        let region = command_region();
        for banned in [
            "reqwest",
            "HttpsP2Transport",
            "P2Transport",
            "https://",
            "http://",
            "ureq",
        ] {
            assert!(
                !region.contains(banned),
                "干跑命令构造路径不得出现真实网络符号：{banned}"
            );
        }
        assert!(region.contains("struct OfflineDryRunTransport"));
        assert!(region.contains(".dry_run(&W2Config::mock_write()"));
    }
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let Some(cmd) = args.first() else {
        print!("{}", usage());
        return ExitCode::from(2);
    };

    let data_dir = arg_value(&args, "--data-dir").map(PathBuf::from);

    match cmd.as_str() {
        "-h" | "--help" | "help" => {
            print!("{}", usage());
            ExitCode::SUCCESS
        }
        "import-ledger" => {
            let (Some(csv), Some(kind_raw)) =
                (arg_value(&args, "--csv"), arg_value(&args, "--kind"))
            else {
                return fail(2, "import-ledger 需要 --csv 与 --kind");
            };
            let kind = match kind_raw.as_str() {
                "shoukuan" | "收款" => ingestion::LedgerKind::Shoukuan,
                "fukuan" | "付款" => ingestion::LedgerKind::Fukuan,
                "jiti" | "计提" => ingestion::LedgerKind::Jiti,
                other => return fail(2, format!("未知 kind：{other}")),
            };
            let csv = PathBuf::from(csv);
            if !csv.exists() {
                return fail(1, format!("CSV 不存在：{}", csv.display()));
            }
            let dry_run = args.iter().any(|a| a == "--dry-run");
            let db_path = match existing_db_path("import-ledger", &data_dir, false) {
                Ok(path) => path,
                Err(code) => return code,
            };
            let _lock = match lock_data_dir(&data_dir) {
                Ok(guard) => guard,
                Err(code) => return code,
            };
            let ctx = match CoreContext::init(data_dir.clone()) {
                Ok(c) => c,
                Err(e) => return fail(1, e),
            };
            match ingestion::import_ledger_csv(&ctx, &csv, kind, dry_run) {
                Ok(sum) => {
                    // `database` 让每份导入日志都能看出这次碰的是哪个库。
                    let mut value = serde_json::to_value(&sum)
                        .unwrap_or_else(|_| serde_json::json!({ "summary": null }));
                    if let Some(object) = value.as_object_mut() {
                        object.insert(
                            "database".into(),
                            serde_json::json!(db_path.display().to_string()),
                        );
                    }
                    println!(
                        "{}",
                        serde_json::to_string_pretty(&value).unwrap_or_default()
                    );
                    ExitCode::SUCCESS
                }
                Err(e) => fail(1, e),
            }
        }
        "restore" => {
            let (Some(zip), Some(target)) =
                (arg_value(&args, "--zip"), arg_value(&args, "--target"))
            else {
                return fail(2, "restore 需要 --zip 与 --target");
            };
            let zip = PathBuf::from(zip);
            if !zip.exists() {
                return fail(1, format!("备份不存在：{}", zip.display()));
            }
            let target = PathBuf::from(target);
            let allow_overwrite = args.iter().any(|arg| arg == "--allow-overwrite");
            // 不加 --allow-overwrite 时先做纯判定：拒绝分支不能创建 .lock/目录，
            // 否则会改动“本应保持原样”的目标目录（restore_guard 测试锁定此语义）。
            if !allow_overwrite {
                if let Err(code) = restore_overwrite_guard(&target, false) {
                    return code;
                }
            }
            // 允许覆盖时先拿单实例锁，再执行可能移动旧库的守卫；目标若是正在运行的生产库，
            // 守卫绝不能在没有锁的情况下先把 voucher.db 移走。
            let _lock = match lock_data_dir(&Some(target.clone())) {
                Ok(guard) => guard,
                Err(code) => return code,
            };
            if allow_overwrite {
                if let Err(code) = restore_overwrite_guard(&target, true) {
                    return code;
                }
            }
            match restore_into(&zip, &target) {
                Ok(summary) => {
                    println!(
                        "{}",
                        serde_json::to_string_pretty(&summary).unwrap_or_default()
                    );
                    ExitCode::SUCCESS
                }
                Err(e) => fail(1, e),
            }
        }
        "list-pending" => {
            if let Err(code) = existing_db_path("list-pending", &data_dir, true) {
                return code;
            }
            let ctx = match CoreContext::init(data_dir.clone()) {
                Ok(c) => c,
                Err(e) => return fail(1, e),
            };
            match query::list_pending_ledger(&ctx) {
                Ok(items) => {
                    if args.iter().any(|a| a == "--json") {
                        println!(
                            "{}",
                            serde_json::to_string_pretty(&items).unwrap_or_default()
                        );
                    } else if items.is_empty() {
                        println!("没有待归档凭证。");
                    } else {
                        println!("待归档 {} 张：", items.len());
                        for it in items {
                            let yuan = it
                                .amount_cents
                                .map(|c| format!("{:.2}", c as f64 / 100.0))
                                .unwrap_or_else(|| "-".into());
                            println!(
                                "  {}  {}  {}  ¥{}  {}",
                                it.voucher_date,
                                it.voucher_no,
                                it.ledger_ref,
                                yuan,
                                it.counterparty
                            );
                        }
                    }
                    ExitCode::SUCCESS
                }
                Err(e) => fail(1, e),
            }
        }
        "wps-p2-read" => wps_p2_read(&args),
        "wps-p2-scan" => wps_p2_scan(&args),
        "wps-p2-longterm" => wps_p2_longterm(&args),
        "w2-create-dry-run" => w2_create_dry_run(&args),
        other => fail(2, format!("未知命令：{other}\n\n{}", usage())),
    }
}

#[cfg(test)]
mod stats_tests {
    use super::{field_stats, is_date_like};
    use serde_json::json;

    fn records() -> Vec<serde_json::Value> {
        vec![
            json!({"id":"r1","fields":{"金额":1234.56,"日期":"2026-08-19","单据号":"20260819-001"}}),
            json!({"id":"r2","fields":{"金额":"88","日期":"2026/08/20","单据号":null}}),
            json!({"id":"r3","fields":{"金额":null,"日期":"2026-08-21T10:00:00Z"}}),
        ]
    }

    #[test]
    fn stats_report_types_and_never_values() {
        let granted = vec!["金额".to_string(), "日期".to_string(), "单据号".to_string()];
        let stats = field_stats(&records(), &granted);
        let text = stats.to_string();
        assert!(!text.contains("1234.56"), "不得回显字段值");
        assert!(!text.contains("20260819-001"), "不得回显字段值");
        assert_eq!(stats["sampled"], 3);
        let fields = stats["fields"].as_array().unwrap();
        assert_eq!(fields[0]["field"], "金额");
        assert_eq!(fields[0]["non_null"], 2);
        assert_eq!(fields[0]["types"]["number"], 1);
        assert_eq!(fields[0]["types"]["string"], 1);
        assert_eq!(fields[1]["date_like"], 3);
        assert_eq!(fields[2]["non_null"], 1);
    }

    #[test]
    fn stats_ignore_fields_outside_the_grant() {
        let stats = field_stats(&records(), &["金额".to_string()]);
        assert_eq!(stats["fields"].as_array().unwrap().len(), 1);
    }

    #[test]
    fn date_like_detection_is_shape_only() {
        assert!(is_date_like(&json!("2026-08-19")));
        assert!(is_date_like(&json!("2026/08/19")));
        assert!(is_date_like(&json!("2026-08-19T10:00:00Z")));
        assert!(!is_date_like(&json!("20260819-001")));
        assert!(!is_date_like(&json!(1234.56)));
    }
}

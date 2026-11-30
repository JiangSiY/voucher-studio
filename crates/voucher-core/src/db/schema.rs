//! Schema（自由设计，v4.3 的 7 张表仅作功能参考）
//!
//! 版本管理用 `PRAGMA user_version`。旧数据不保留：不存在任何迁移逻辑，
//! 版本号只服务于新版自身的未来升级。
//!
//! v2 变化（一图一凭证）：
//! - vouchers 新增 counterparty（对方账户）
//! - attachments 对 voucher_id 建唯一索引：一张凭证最多一张图片（DB 层强约束）
//!
//! v3 变化（v0.6 文档扫描矫正）：
//! - attachments 新增 enhanced_path：5 步增强后的彩色 JPEG 路径（NULL = 未增强）
//! - attachments 新增 enhanced_source：来源分类（screenshot / scan / unknown）
//!
//! v4 变化（v0.6.5 增强缓存管理）：
//! - 新表 enhance_hits：记录「增强版被实际使用」（OCR / 导出 / 查看器），用于设置页命中率统计

use std::fs;
use std::path::{Path, PathBuf};

use rusqlite::{params, Connection, OptionalExtension};

use crate::Result;

pub const SCHEMA_VERSION: i64 = 4;

/// v4：v2 全部表 + 新表 enhance_hits（增强版被实际使用的次数）
pub const SCHEMA_V4: &str = r#"
CREATE TABLE IF NOT EXISTS vouchers (
    id            INTEGER PRIMARY KEY AUTOINCREMENT,
    voucher_no    TEXT    NOT NULL UNIQUE,
    voucher_date  TEXT    NOT NULL,
    description   TEXT    NOT NULL DEFAULT '',
    counterparty  TEXT    NOT NULL DEFAULT '',
    amount_cents  INTEGER,
    status        TEXT    NOT NULL DEFAULT 'draft'
                  CHECK (status IN ('draft','reviewed','exported','archived')),
    tags          TEXT    NOT NULL DEFAULT '[]',
    note          TEXT    NOT NULL DEFAULT '',
    created_at    TEXT    NOT NULL,
    updated_at    TEXT    NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_vouchers_date   ON vouchers(voucher_date);
CREATE INDEX IF NOT EXISTS idx_vouchers_status ON vouchers(status);

CREATE TABLE IF NOT EXISTS attachments (
    id              INTEGER PRIMARY KEY AUTOINCREMENT,
    voucher_id      INTEGER NOT NULL REFERENCES vouchers(id) ON DELETE CASCADE,
    file_name       TEXT    NOT NULL,
    file_path       TEXT    NOT NULL,
    file_hash       TEXT    NOT NULL,
    file_size       INTEGER NOT NULL DEFAULT 0,
    mime_type       TEXT    NOT NULL DEFAULT 'application/octet-stream',
    ocr_status      TEXT    NOT NULL DEFAULT 'pending'
                    CHECK (ocr_status IN ('pending','running','done','failed')),
    ocr_text        TEXT,
    -- v3：v0.6 文档扫描矫正；NULL = 未增强（原图回退）
    enhanced_path   TEXT,
    enhanced_source TEXT    NOT NULL DEFAULT 'unknown'
                    CHECK (enhanced_source IN ('screenshot','scan','unknown')),
    created_at      TEXT    NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_attachments_hash ON attachments(file_hash);
CREATE UNIQUE INDEX IF NOT EXISTS idx_attachments_voucher ON attachments(voucher_id);

-- v4：增强版被实际使用的次数（OCR 读取 / 导出 / 查看器打开都算 hit）
CREATE TABLE IF NOT EXISTS enhance_hits (
    id            INTEGER PRIMARY KEY AUTOINCREMENT,
    attachment_id INTEGER NOT NULL REFERENCES attachments(id) ON DELETE CASCADE,
    source        TEXT    NOT NULL
                  CHECK (source IN ('ocr','export','viewer')),
    hit_at        TEXT    NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_enhance_hits_attachment ON enhance_hits(attachment_id);
CREATE INDEX IF NOT EXISTS idx_enhance_hits_hit_at     ON enhance_hits(hit_at);

CREATE TABLE IF NOT EXISTS export_batches (
    id            INTEGER PRIMARY KEY AUTOINCREMENT,
    batch_no      TEXT    NOT NULL UNIQUE,
    voucher_count INTEGER NOT NULL DEFAULT 0,
    pdf_path      TEXT    NOT NULL,
    status        TEXT    NOT NULL DEFAULT 'done'
                  CHECK (status IN ('done','failed')),
    created_at    TEXT    NOT NULL
);

CREATE TABLE IF NOT EXISTS export_items (
    id          INTEGER PRIMARY KEY AUTOINCREMENT,
    batch_id    INTEGER NOT NULL REFERENCES export_batches(id) ON DELETE CASCADE,
    voucher_id  INTEGER NOT NULL REFERENCES vouchers(id) ON DELETE CASCADE,
    sort_order  INTEGER NOT NULL DEFAULT 0
);
CREATE INDEX IF NOT EXISTS idx_export_items_batch ON export_items(batch_id);

CREATE TABLE IF NOT EXISTS snapshots (
    id          INTEGER PRIMARY KEY AUTOINCREMENT,
    voucher_id  INTEGER NOT NULL REFERENCES vouchers(id) ON DELETE CASCADE,
    payload     TEXT    NOT NULL,
    reason      TEXT    NOT NULL DEFAULT '',
    created_at  TEXT    NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_snapshots_voucher ON snapshots(voucher_id);

CREATE TABLE IF NOT EXISTS ocr_cache (
    cache_key  TEXT PRIMARY KEY,
    engine     TEXT NOT NULL,
    text       TEXT NOT NULL,
    created_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS config (
    key        TEXT PRIMARY KEY,
    value      TEXT NOT NULL,
    updated_at TEXT NOT NULL
);
"#;

/// v3 库的所有表（升级到 v4 时先整体清除；决策：旧数据不保留，清库重来）
const DROP_ALL_V3: &str = r#"
DROP TABLE IF EXISTS enhance_hits;
DROP TABLE IF EXISTS export_items;
DROP TABLE IF EXISTS export_batches;
DROP TABLE IF EXISTS snapshots;
DROP TABLE IF EXISTS attachments;
DROP TABLE IF EXISTS ocr_cache;
DROP TABLE IF EXISTS config;
DROP TABLE IF EXISTS vouchers;
"#;

/// v5 附加表：OCR 版面数据（每行文本 + 置信度 + 坐标框，JSON 存储）。
/// 与 v4 主体 schema 解耦：`CREATE TABLE IF NOT EXISTS` 幂等执行，
/// 对已存在的 v4 库无损新增（不清库、不动 attachments）。
pub const SCHEMA_LAYOUT: &str = r#"
CREATE TABLE IF NOT EXISTS ocr_layouts (
    attachment_id INTEGER PRIMARY KEY REFERENCES attachments(id) ON DELETE CASCADE,
    lines         TEXT    NOT NULL,
    updated_at    TEXT    NOT NULL
);
"#;

/// v6 附加结构（v0.10/v0.11）：疑似重复检测索引 + 会计期间锁。
/// 幂等执行；`export_batches.format` 列与 `period_locks` 表见 `init` 中的 Rust 侧补齐。
pub const SCHEMA_V6: &str = r#"
-- 疑似重复检测（同日期 + 同金额分组扫描）
CREATE INDEX IF NOT EXISTS idx_vouchers_dup ON vouchers(voucher_date, amount_cents);
-- 会计期间锁（v0.11：按月封账；period = YYYY-MM）
CREATE TABLE IF NOT EXISTS period_locks (
    period    TEXT PRIMARY KEY,
    locked_at TEXT NOT NULL
);
"#;

/// v7 附加表（v0.16）：疑似重复的**处置记录**。
///
/// 背景：语义层"疑似重复"（同日期 + 同金额）自 v0.10 起只检测不处理——结果每次重算、
/// 无任何持久化，于是面板/提示永远重现，用户无处处置（2026-09-23 用户报"很鸡肋"）。
/// 本表记录**逐对判定**：同一对只存一行（`a_id < b_id` 归一化 + 唯一索引）。
///
/// **刻意不加外键**：这是审计日志。若加 `ON DELETE CASCADE`，删掉被删凭证会把留痕一起
/// 冲掉——而"确认重复后删掉多余那一份"恰恰是本表要留痕的动作（`removed_payload` 存
/// 被删凭证的完整 JSON + 附件清单）。删除是本项目不可恢复的操作（快照随凭证级联删除），
/// 所以留痕必须独立于凭证生命周期。
pub const SCHEMA_V7: &str = r#"
CREATE TABLE IF NOT EXISTS dup_decisions (
    id              INTEGER PRIMARY KEY,
    a_id            INTEGER NOT NULL,
    b_id            INTEGER NOT NULL,
    decision        TEXT    NOT NULL CHECK (decision IN ('not_duplicate','duplicate_removed')),
    keep_id         INTEGER,
    removed_id      INTEGER,
    removed_payload TEXT,
    note            TEXT    NOT NULL DEFAULT '',
    created_at      TEXT    NOT NULL
);
CREATE UNIQUE INDEX IF NOT EXISTS idx_dup_decisions_pair ON dup_decisions(a_id, b_id);
CREATE INDEX IF NOT EXISTS idx_dup_decisions_created ON dup_decisions(created_at DESC);
"#;

/// v8 附加索引（v0.18 仪表盘批）：只增索引、不改表结构。
///
/// 三条都对应"新指标卡片"的查询路径，此前的列上都**没有**可用索引：
/// - `attachments(ocr_status)`：待识别计数（`ocr_status IN ('pending','failed')`）
/// - `vouchers(status, updated_at)`：陈旧草稿（`status='draft' AND updated_at < ?`）
/// - `export_items(voucher_id)`：导出覆盖度反连接（"从未导出"、每张最近导出时间）
///
/// 幂等 `CREATE INDEX IF NOT EXISTS`，对既有库无损（与 v5/v6 同一模式，不清库）。
/// **不加** `vouchers(amount_cents)` 独占索引：千级数据量下金额区间筛选的全表扫可接受，
/// 先观察真实数据量的代价再决定（挂账）。
pub const SCHEMA_V8: &str = r#"
CREATE INDEX IF NOT EXISTS idx_attachments_ocr_status ON attachments(ocr_status);
CREATE INDEX IF NOT EXISTS idx_vouchers_status_updated ON vouchers(status, updated_at);
CREATE INDEX IF NOT EXISTS idx_export_items_voucher ON export_items(voucher_id);
"#;

/// v9 附加表（v0.22 关联批）：凭证之间的关系、事项组、关联审计。
///
/// 三条纪律（见 `docs/方案-v2-打印日报与凭证关联（定稿）.md`）：
/// - **幂等只增**：`CREATE TABLE IF NOT EXISTS` / `CREATE INDEX IF NOT EXISTS`，
///   对既有库无损；**不动 `SCHEMA_VERSION`**（bump 会触发 v<4 的清库分支，把用户数据清空）；
/// - `voucher_links` / `voucher_group_items` 都带 `ON DELETE CASCADE`——关联随凭证消亡，
///   删凭证不留孤儿（与 `attachments` / `export_items` 同一套语义）；
/// - `voucher_link_events` **刻意不加外键**：它是审计日志，"关联过"这件事必须独立于凭证生命周期
///   存活（与 `dup_decisions` 同理，也是《会计档案管理办法》第八条(三)"建立检索关系"的要求）。
pub const SCHEMA_V9: &str = r#"
CREATE TABLE IF NOT EXISTS voucher_links (
    id         INTEGER PRIMARY KEY AUTOINCREMENT,
    a_id       INTEGER NOT NULL REFERENCES vouchers(id) ON DELETE CASCADE,
    b_id       INTEGER NOT NULL REFERENCES vouchers(id) ON DELETE CASCADE,
    kind       TEXT    NOT NULL CHECK (kind IN ('explains','detail')),
    note       TEXT    NOT NULL DEFAULT '',
    created_at TEXT    NOT NULL,
    CHECK (a_id <> b_id)
);
CREATE UNIQUE INDEX IF NOT EXISTS idx_voucher_links_pair ON voucher_links(a_id, b_id, kind);
CREATE INDEX IF NOT EXISTS idx_voucher_links_a ON voucher_links(a_id);
CREATE INDEX IF NOT EXISTS idx_voucher_links_b ON voucher_links(b_id);

CREATE TABLE IF NOT EXISTS voucher_groups (
    id         INTEGER PRIMARY KEY AUTOINCREMENT,
    title      TEXT    NOT NULL,
    note       TEXT    NOT NULL DEFAULT '',
    created_at TEXT    NOT NULL
);

CREATE TABLE IF NOT EXISTS voucher_group_items (
    id         INTEGER PRIMARY KEY AUTOINCREMENT,
    group_id   INTEGER NOT NULL REFERENCES voucher_groups(id) ON DELETE CASCADE,
    voucher_id INTEGER NOT NULL REFERENCES vouchers(id) ON DELETE CASCADE,
    sort_order INTEGER NOT NULL DEFAULT 0
);
CREATE UNIQUE INDEX IF NOT EXISTS idx_voucher_group_items_uniq
    ON voucher_group_items(group_id, voucher_id);
CREATE INDEX IF NOT EXISTS idx_voucher_group_items_voucher
    ON voucher_group_items(voucher_id);

CREATE TABLE IF NOT EXISTS voucher_link_events (
    id      INTEGER PRIMARY KEY AUTOINCREMENT,
    link_id INTEGER NOT NULL,
    a_id    INTEGER NOT NULL,
    b_id    INTEGER NOT NULL,
    kind    TEXT    NOT NULL,
    action  TEXT    NOT NULL CHECK (action IN ('linked','unlinked')),
    note    TEXT    NOT NULL DEFAULT '',
    at      TEXT    NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_voucher_link_events_link ON voucher_link_events(link_id);
CREATE INDEX IF NOT EXISTS idx_voucher_link_events_at ON voucher_link_events(at DESC);
"#;

/// v10 附加表（v0.22.5 组审计）：事项组的建组 / 加成员 / 移出成员 / 删组留痕。
///
/// 为什么单独一张表而不是复用 `voucher_link_events`：那张表的 `link_id / a_id / b_id`
/// 是"两两关系"的形状，事项组是"一个容器 + 成员行"，塞进去三列都会失去意义。
///
/// 它是**审计日志**，所以同样**刻意不加外键**：删组、删凭证都不该把"曾经这样关联过"
/// 抹掉（与 `voucher_link_events` / `dup_decisions` 同一套语义）。
/// 幂等只增，**不动 `SCHEMA_VERSION`**（bump 会触发清库分支）。
pub const SCHEMA_V10: &str = r#"
CREATE TABLE IF NOT EXISTS voucher_group_events (
    id         INTEGER PRIMARY KEY AUTOINCREMENT,
    group_id   INTEGER NOT NULL,
    action     TEXT    NOT NULL
               CHECK (action IN ('created','member_added','member_removed','deleted')),
    voucher_id INTEGER,
    note       TEXT    NOT NULL DEFAULT '',
    at         TEXT    NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_voucher_group_events_group
    ON voucher_group_events(group_id);
CREATE INDEX IF NOT EXISTS idx_voucher_group_events_at
    ON voucher_group_events(at DESC);
"#;

/// v11 附加结构（v0.23 OCR 换代）：**云端结构化要素缓存**。
///
/// 为什么单独建表而不塞进 `ocr_cache`：`ocr_cache` 的键只有图片内容哈希，
/// 存的是「文本」；云端一次返回的是**结构化要素**（日期/金额/对方/商家 + 置信度），
/// 与文本是两种产物、失效条件也不同（换模型/换引擎要各自失效）。
/// 幂等只增，不动 `SCHEMA_VERSION`（bump 会触发清库分支）。
pub const SCHEMA_V11: &str = r#"
CREATE TABLE IF NOT EXISTS ocr_field_cache (
    cache_key   TEXT PRIMARY KEY,
    engine      TEXT NOT NULL,
    model       TEXT NOT NULL,
    fields_json TEXT NOT NULL,
    created_at  TEXT NOT NULL
);
"#;

/// v13 附加结构（台账导入批次）：**每次导入落一条批次**，撤销按批进行。
///
/// 为什么单独建表而不只靠 `vouchers.import_batch_id`：批次要能留住"这次导的是哪个文件、
/// 新建多少张、命中多少张、坏行多少行"——这些是凭证数据本身没有的信息，撤销与回看都靠它。
/// 撤销**不物理删批次行**（只写 `undone_at`），因为"这批曾经存在、后来被撤"本身是审计事实
/// （与 `voucher_link_events` / `dup_decisions` 同一套语义）。
/// 幂等只增，不动 `SCHEMA_VERSION`（bump 会触发清库分支）。
pub const SCHEMA_V13: &str = r#"
CREATE TABLE IF NOT EXISTS import_batches (
    id          INTEGER PRIMARY KEY AUTOINCREMENT,
    created_at  TEXT    NOT NULL,
    kind        TEXT    NOT NULL CHECK (kind IN ('shoukuan','fukuan','jiti')),
    file_name   TEXT    NOT NULL DEFAULT '',
    file_path   TEXT    NOT NULL DEFAULT '',
    rows_total  INTEGER NOT NULL DEFAULT 0,
    created     INTEGER NOT NULL DEFAULT 0,
    matched     INTEGER NOT NULL DEFAULT 0,
    skipped     INTEGER NOT NULL DEFAULT 0,
    error_rows  INTEGER NOT NULL DEFAULT 0,
    undone_at   TEXT
);
CREATE INDEX IF NOT EXISTS idx_import_batches_created
    ON import_batches(created_at DESC);
"#;

/// v14 附加表（Center 字段对齐，v0.26）：把「原始凭证档案」扩成能与 WPS「项目管理台账 V5」
/// 对上的业务对象——单据类型/分类/业务域/收支方向/票据信息/项目与对方主数据键/归档名/金蝶回写位。
///
/// 为什么是 1:1 扩展表而不是给 `vouchers` 加 20 列：`vouchers` 的行映射（`voucher_repo::COLS`
/// 与 `row_to_voucher`）被列表/搜索/重复核查/报表十几处共用，加列要同步改全部构造点与用例；
/// 扩展表把「台账对齐字段」集中一处，老库零风险，读取时按需 LEFT JOIN。
/// 删凭证/删附件由 `ON DELETE CASCADE` 带走扩展行，不留孤儿。
/// 纪律照旧：**幂等只增、不动 `SCHEMA_VERSION`**（bump 会触发 v<4 的清库分支）。
pub const SCHEMA_V14: &str = r#"
CREATE TABLE IF NOT EXISTS voucher_ext (
    voucher_id       INTEGER PRIMARY KEY REFERENCES vouchers(id) ON DELETE CASCADE,
    doc_type         TEXT    NOT NULL DEFAULT '',
    category         TEXT    NOT NULL DEFAULT '',
    biz_domain       TEXT    NOT NULL DEFAULT '',
    flow_dir         TEXT    NOT NULL DEFAULT '',
    ticket_type      TEXT    NOT NULL DEFAULT '',
    invoice_no       TEXT    NOT NULL DEFAULT '',
    invoice_date     TEXT,
    project_key      TEXT    NOT NULL DEFAULT '',
    project_name     TEXT    NOT NULL DEFAULT '',
    counterparty_key TEXT    NOT NULL DEFAULT '',
    material_name    TEXT    NOT NULL DEFAULT '',
    material_qty     REAL,
    material_unit    TEXT    NOT NULL DEFAULT '',
    archive_name     TEXT    NOT NULL DEFAULT '',
    source_doc_ref   TEXT    NOT NULL DEFAULT '',
    gl_voucher_no    TEXT    NOT NULL DEFAULT '',
    gl_batch         TEXT    NOT NULL DEFAULT '',
    gl_voucher_date  TEXT,
    gl_booked_at     TEXT,
    deleted_at       TEXT,
    updated_at       TEXT    NOT NULL DEFAULT ''
);
CREATE INDEX IF NOT EXISTS idx_voucher_ext_doc_type ON voucher_ext(doc_type);
CREATE INDEX IF NOT EXISTS idx_voucher_ext_category ON voucher_ext(category);
CREATE INDEX IF NOT EXISTS idx_voucher_ext_project ON voucher_ext(project_key);
CREATE INDEX IF NOT EXISTS idx_voucher_ext_counterparty ON voucher_ext(counterparty_key);
CREATE INDEX IF NOT EXISTS idx_voucher_ext_source ON voucher_ext(source_doc_ref);
CREATE UNIQUE INDEX IF NOT EXISTS idx_voucher_ext_archive
    ON voucher_ext(archive_name) WHERE archive_name <> '';

CREATE TABLE IF NOT EXISTS attachment_ext (
    attachment_id      INTEGER PRIMARY KEY REFERENCES attachments(id) ON DELETE CASCADE,
    original_file_name TEXT    NOT NULL DEFAULT '',
    archive_name       TEXT    NOT NULL DEFAULT '',
    role               TEXT    NOT NULL DEFAULT 'primary'
                       CHECK (role IN ('primary','contract','invoice','receipt')),
    sha256             TEXT    NOT NULL DEFAULT '',
    deleted_at         TEXT
);
CREATE INDEX IF NOT EXISTS idx_attachment_ext_role ON attachment_ext(role);
"#;

/// v15 附加表（Center 会计投影 + 服务端认证，v0.26）：
/// 科目映射、账户映射、会计期间、分录、V5 回写记录、单用户认证、后台任务。
///
/// 为什么放同一段：它们同属「服务端接手桌面版之后」的新域——分录是台账与金蝶之间的桥，
/// 认证与任务队列是 Web 服务能跑起来的前提。幂等只增，不动 `SCHEMA_VERSION`。
pub const SCHEMA_V15: &str = r#"
CREATE TABLE IF NOT EXISTS acct_category_maps (
    id           INTEGER PRIMARY KEY AUTOINCREMENT,
    category     TEXT    NOT NULL UNIQUE,
    account_code TEXT    NOT NULL,
    account_name TEXT    NOT NULL,
    direction    TEXT    NOT NULL CHECK (direction IN ('借','贷')),
    biz_domain   TEXT    NOT NULL DEFAULT '',
    note         TEXT    NOT NULL DEFAULT '',
    updated_at   TEXT    NOT NULL
);

CREATE TABLE IF NOT EXISTS acct_account_maps (
    id           INTEGER PRIMARY KEY AUTOINCREMENT,
    account_key  TEXT    NOT NULL UNIQUE,
    account_code TEXT    NOT NULL,
    account_name TEXT    NOT NULL,
    note         TEXT    NOT NULL DEFAULT '',
    updated_at   TEXT    NOT NULL
);

CREATE TABLE IF NOT EXISTS gl_periods (
    period     TEXT    PRIMARY KEY,
    start_date TEXT    NOT NULL,
    end_date   TEXT    NOT NULL,
    status     TEXT    NOT NULL DEFAULT 'open' CHECK (status IN ('open','closed')),
    note       TEXT    NOT NULL DEFAULT '',
    updated_at TEXT    NOT NULL
);

CREATE TABLE IF NOT EXISTS gl_entries (
    id           INTEGER PRIMARY KEY AUTOINCREMENT,
    period       TEXT    NOT NULL,
    entry_date   TEXT    NOT NULL,
    voucher_no   TEXT    NOT NULL DEFAULT '',
    summary      TEXT    NOT NULL DEFAULT '',
    account_code TEXT    NOT NULL,
    account_name TEXT    NOT NULL DEFAULT '',
    debit_cents  INTEGER NOT NULL DEFAULT 0,
    credit_cents INTEGER NOT NULL DEFAULT 0,
    project_key  TEXT    NOT NULL DEFAULT '',
    source_type  TEXT    NOT NULL DEFAULT '',
    source_ref   TEXT    NOT NULL DEFAULT '',
    status       TEXT    NOT NULL DEFAULT 'draft'
                 CHECK (status IN ('draft','exported','booked')),
    note         TEXT    NOT NULL DEFAULT '',
    created_at   TEXT    NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_gl_entries_period ON gl_entries(period);
CREATE INDEX IF NOT EXISTS idx_gl_entries_source ON gl_entries(source_type, source_ref);

CREATE TABLE IF NOT EXISTS v5_pushes (
    id           INTEGER PRIMARY KEY AUTOINCREMENT,
    kind         TEXT    NOT NULL,
    target       TEXT    NOT NULL DEFAULT '',
    payload_json TEXT    NOT NULL DEFAULT '{}',
    status       TEXT    NOT NULL DEFAULT 'pending'
                 CHECK (status IN ('pending','done','failed')),
    error        TEXT    NOT NULL DEFAULT '',
    created_at   TEXT    NOT NULL,
    pushed_at    TEXT
);
CREATE INDEX IF NOT EXISTS idx_v5_pushes_kind ON v5_pushes(kind, created_at DESC);

CREATE TABLE IF NOT EXISTS auth_users (
    id            INTEGER PRIMARY KEY AUTOINCREMENT,
    username      TEXT    NOT NULL UNIQUE,
    password_hash TEXT    NOT NULL,
    created_at    TEXT    NOT NULL,
    updated_at    TEXT    NOT NULL
);

CREATE TABLE IF NOT EXISTS auth_sessions (
    id          INTEGER PRIMARY KEY AUTOINCREMENT,
    token_hash  TEXT    NOT NULL UNIQUE,
    user_id     INTEGER NOT NULL REFERENCES auth_users(id) ON DELETE CASCADE,
    created_at  TEXT    NOT NULL,
    expires_at  TEXT    NOT NULL,
    last_seen_at TEXT   NOT NULL,
    user_agent  TEXT    NOT NULL DEFAULT ''
);
CREATE INDEX IF NOT EXISTS idx_auth_sessions_expires ON auth_sessions(expires_at);

CREATE TABLE IF NOT EXISTS jobs (
    id          INTEGER PRIMARY KEY AUTOINCREMENT,
    kind        TEXT    NOT NULL,
    status      TEXT    NOT NULL DEFAULT 'queued'
                CHECK (status IN ('queued','running','done','failed')),
    progress    INTEGER NOT NULL DEFAULT 0,
    message     TEXT    NOT NULL DEFAULT '',
    result_json TEXT    NOT NULL DEFAULT '{}',
    created_at  TEXT    NOT NULL,
    updated_at  TEXT    NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_jobs_status ON jobs(status, id DESC);
"#;

/// WPS 台账双向同步（v0.28）：独立表，幂等只增，**不 bump `SCHEMA_VERSION`**。
///
/// 背景：本仓库的版本策略是「v4 之后只做幂等 DDL」；`init()` 对
/// `version < SCHEMA_VERSION` 走清库重建，bump 到 5 会清空用户库。
/// 因此这批表用 `CREATE TABLE IF NOT EXISTS` 追加，`user_version` 保持 4。
/// 迁移前快照见 `snapshot_before_wps`。
pub const SCHEMA_WPS: &str = r#"
CREATE TABLE IF NOT EXISTS wps_links (
    id                 INTEGER PRIMARY KEY AUTOINCREMENT,
    voucher_id         INTEGER REFERENCES vouchers(id) ON DELETE CASCADE,
    sheet_id           INTEGER NOT NULL,
    record_id          TEXT    NOT NULL,
    doc_type           TEXT    NOT NULL,
    origin             TEXT    NOT NULL DEFAULT 'wps',
    fields_json        TEXT    NOT NULL DEFAULT '{}',
    base_json          TEXT    NOT NULL DEFAULT '{}',
    remote_json        TEXT    NOT NULL DEFAULT '{}',
    targets_json       TEXT    NOT NULL DEFAULT '{}',
    idempotency_key    TEXT    NOT NULL,
    state              TEXT    NOT NULL DEFAULT 'unclaimed',
    dirty              INTEGER NOT NULL DEFAULT 0,
    attempts           INTEGER NOT NULL DEFAULT 0,
    next_retry_at      TEXT,
    last_error         TEXT,
    remote_modified_at TEXT,
    synced_at          TEXT,
    created_at         TEXT    NOT NULL,
    updated_at         TEXT    NOT NULL,
    UNIQUE(sheet_id, record_id)
);
CREATE INDEX IF NOT EXISTS idx_wps_links_key
    ON wps_links(sheet_id, idempotency_key);
CREATE UNIQUE INDEX IF NOT EXISTS idx_wps_links_voucher
    ON wps_links(voucher_id) WHERE voucher_id IS NOT NULL;

CREATE TABLE IF NOT EXISTS wps_tombstones (
    sheet_id    INTEGER NOT NULL,
    record_id   TEXT    NOT NULL,
    voucher_no  TEXT    NOT NULL DEFAULT '',
    reason      TEXT    NOT NULL CHECK (reason IN ('ignored','local_deleted')),
    created_at  TEXT    NOT NULL,
    expires_at  TEXT,
    restored_at TEXT,
    PRIMARY KEY(sheet_id, record_id)
);

CREATE TABLE IF NOT EXISTS wps_scans (
    id          INTEGER PRIMARY KEY AUTOINCREMENT,
    sheet_id    INTEGER NOT NULL,
    view_id     TEXT,
    started_at  TEXT    NOT NULL,
    finished_at TEXT,
    pages       INTEGER NOT NULL DEFAULT 0,
    complete    INTEGER NOT NULL DEFAULT 0,
    error       TEXT
);
CREATE INDEX IF NOT EXISTS idx_wps_scans_sheet
    ON wps_scans(sheet_id, id DESC);

CREATE TABLE IF NOT EXISTS wps_conflicts (
    id          INTEGER PRIMARY KEY AUTOINCREMENT,
    link_id     INTEGER NOT NULL REFERENCES wps_links(id) ON DELETE CASCADE,
    field_id    TEXT    NOT NULL,
    field_name  TEXT    NOT NULL DEFAULT '',
    base_value  TEXT,
    local_value TEXT,
    remote_value TEXT,
    created_at  TEXT    NOT NULL,
    resolved_at TEXT,
    resolution  TEXT,
    UNIQUE(link_id, field_id)
);

CREATE TABLE IF NOT EXISTS wps_schema (
    sheet_id   INTEGER PRIMARY KEY,
    name       TEXT    NOT NULL DEFAULT '',
    fields_json TEXT   NOT NULL DEFAULT '[]',
    views_json TEXT    NOT NULL DEFAULT '[]',
    fetched_at TEXT    NOT NULL
);

CREATE TABLE IF NOT EXISTS wps_master (
    sheet_id     INTEGER NOT NULL,
    record_id    TEXT    NOT NULL,
    name         TEXT    NOT NULL DEFAULT '',
    business_key TEXT    NOT NULL DEFAULT '',
    fields_json  TEXT    NOT NULL DEFAULT '{}',
    updated_at   TEXT    NOT NULL,
    PRIMARY KEY(sheet_id, record_id)
);
CREATE INDEX IF NOT EXISTS idx_wps_master_key
    ON wps_master(sheet_id, business_key);

CREATE TABLE IF NOT EXISTS wps_sync_runs (
    id          INTEGER PRIMARY KEY AUTOINCREMENT,
    started_at  TEXT    NOT NULL,
    finished_at TEXT,
    mode        TEXT    NOT NULL DEFAULT 'manual',
    role        TEXT    NOT NULL DEFAULT 'desktop',
    status      TEXT    NOT NULL DEFAULT 'running',
    scanned     INTEGER NOT NULL DEFAULT 0,
    created     INTEGER NOT NULL DEFAULT 0,
    updated     INTEGER NOT NULL DEFAULT 0,
    skipped     INTEGER NOT NULL DEFAULT 0,
    conflicts   INTEGER NOT NULL DEFAULT 0,
    errors      INTEGER NOT NULL DEFAULT 0,
    duration_ms INTEGER NOT NULL DEFAULT 0,
    error       TEXT
);
CREATE INDEX IF NOT EXISTS idx_wps_sync_runs_started
    ON wps_sync_runs(started_at DESC);

CREATE TABLE IF NOT EXISTS wps_run_changes (
    id          INTEGER PRIMARY KEY AUTOINCREMENT,
    run_id      INTEGER NOT NULL,
    link_id     INTEGER NOT NULL,
    field_id    TEXT    NOT NULL,
    before_json TEXT    NOT NULL,
    created_at  TEXT    NOT NULL,
    reverted_at TEXT,
    UNIQUE(run_id, link_id, field_id)
);
CREATE INDEX IF NOT EXISTS idx_wps_run_changes_run
    ON wps_run_changes(run_id, id);

CREATE TABLE IF NOT EXISTS wps_run_created (
    run_id     INTEGER NOT NULL,
    link_id    INTEGER NOT NULL,
    record_id  TEXT    NOT NULL,
    created_at TEXT    NOT NULL,
    PRIMARY KEY(run_id, link_id)
);

CREATE TABLE IF NOT EXISTS wps_idempotency_keys (
    idempotency_key  TEXT PRIMARY KEY,
    run_id           INTEGER NOT NULL,
    record_type      TEXT    NOT NULL,
    local_status     TEXT    NOT NULL CHECK (local_status IN ('pending','succeeded','unknown')),
    remote_record_id TEXT,
    created_at       TEXT    NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_wps_idempotency_run
    ON wps_idempotency_keys(run_id);

CREATE TABLE IF NOT EXISTS wps_record_index (
    id                 INTEGER PRIMARY KEY AUTOINCREMENT,
    sheet_id           INTEGER NOT NULL,
    record_id          TEXT    NOT NULL,
    record_type        TEXT    NOT NULL,
    business_key       TEXT    NOT NULL,
    business_key_kind  TEXT    NOT NULL,
    remote_modified_at TEXT,
    fields_json        TEXT    NOT NULL,
    pulled_at          TEXT    NOT NULL,
    UNIQUE(sheet_id, record_id)
);
CREATE INDEX IF NOT EXISTS idx_wps_index_key
    ON wps_record_index(sheet_id, business_key);
CREATE INDEX IF NOT EXISTS idx_wps_index_type
    ON wps_record_index(sheet_id, record_type);

CREATE TABLE IF NOT EXISTS wps_write_intents (
    id                INTEGER PRIMARY KEY AUTOINCREMENT,
    run_id            INTEGER NOT NULL,
    batch_id          TEXT    NOT NULL,
    sequence          INTEGER NOT NULL,
    sheet_id          INTEGER NOT NULL,
    record_type       TEXT    NOT NULL,
    business_key      TEXT    NOT NULL,
    target_voucher_id INTEGER,
    idempotency_key   TEXT    NOT NULL UNIQUE,
    payload_hash      TEXT    NOT NULL,
    state             TEXT    NOT NULL DEFAULT 'intent'
                      CHECK (state IN ('intent','remote_succeeded','remote_rejected',
                                       'unknown','linked','pending_backfill','backfill_failed')),
    remote_record_id  TEXT,
    error             TEXT,
    created_at        TEXT    NOT NULL,
    updated_at        TEXT    NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_wps_intents_run
    ON wps_write_intents(run_id, sequence);

CREATE TABLE IF NOT EXISTS wps_state (
    key   TEXT PRIMARY KEY,
    value TEXT NOT NULL
);
"#;

/// 主数据（方案 §3.5）：往来对象与项目。
///
/// 客户/供应商共用 `counterparties`（`kind` 区分），所以「物理表两张、主数据三类」；
/// 这是方案原文的口径，不拆成 customers/suppliers 两张物理表。
/// - 同名**允许**（同名时 `remark` 必填，服务层校验），故 name 不建唯一索引；
/// - 项目名重复不阻止创建，只由每周巡检报警，故 name 也不建唯一索引；
/// - 停用写 `status='inactive'`，不物理删除；历史引用仍可解析。
pub const SCHEMA_MASTER_DATA: &str = r#"
CREATE TABLE IF NOT EXISTS counterparties (
    id          TEXT PRIMARY KEY,
    kind        TEXT NOT NULL CHECK (kind IN ('customer','supplier')),
    name        TEXT NOT NULL,
    short_name  TEXT NOT NULL DEFAULT '',
    tax_no      TEXT NOT NULL DEFAULT '',
    contact     TEXT NOT NULL DEFAULT '',
    remark      TEXT NOT NULL DEFAULT '',
    status      TEXT NOT NULL DEFAULT 'active' CHECK (status IN ('active','inactive')),
    created_at  TEXT NOT NULL,
    updated_at  TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_counterparties_kind_name
    ON counterparties(kind, name);
CREATE INDEX IF NOT EXISTS idx_counterparties_status
    ON counterparties(kind, status, name);

CREATE TABLE IF NOT EXISTS projects (
    id           TEXT PRIMARY KEY,
    customer_key TEXT NOT NULL DEFAULT '',
    name         TEXT NOT NULL,
    biz_type     TEXT NOT NULL DEFAULT '',
    capacity_kw  REAL,
    module_spec  TEXT NOT NULL DEFAULT '',
    sign_date    TEXT,
    remark       TEXT NOT NULL DEFAULT '',
    status       TEXT NOT NULL DEFAULT 'active' CHECK (status IN ('active','inactive')),
    created_at   TEXT NOT NULL,
    updated_at   TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_projects_name
    ON projects(name);
CREATE INDEX IF NOT EXISTS idx_projects_status
    ON projects(status, name);
"#;

/// 往来对象主数据（`parties`，方案 §3「主数据」；P1 新增）。
///
/// 与 `counterparties` 并存、互不替代：`counterparties` 是旧主数据页的「客户/供应商」两类，
/// `parties` 是核算口径的 11 类往来（含职员、电网、银行、资方），并按「类别-序号」取码。
/// - `code` 是业务主键（`01-001`），`id` 与 `code` 同值；新实体取同类别 `MAX+1`，不复用空号；
/// - `roles` 存 JSON 数组（customer/supplier/contractor/business/employee/lender/investor/grid/epc），
///   一个往来可同时是供应商与借款债权人；
/// - `legacy_kis_code` 保留旧台账编码（`1-001` / `ZQJG-001` / `10-001`），便于对上一期数据；
/// - 停用写 `status='inactive'`，不物理删除（历史单据仍要能解析出名字）。
pub const SCHEMA_PARTIES: &str = r#"
CREATE TABLE IF NOT EXISTS parties (
    id              TEXT PRIMARY KEY,
    code            TEXT NOT NULL UNIQUE,
    name            TEXT NOT NULL,
    category        TEXT NOT NULL,
    roles           TEXT NOT NULL DEFAULT '[]',
    legacy_kis_code TEXT,
    short_name      TEXT NOT NULL DEFAULT '',
    tax_no          TEXT NOT NULL DEFAULT '',
    contact         TEXT NOT NULL DEFAULT '',
    address         TEXT NOT NULL DEFAULT '',
    remark          TEXT NOT NULL DEFAULT '',
    status          TEXT NOT NULL DEFAULT 'active' CHECK (status IN ('active','inactive')),
    created_at      TEXT NOT NULL,
    updated_at      TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_parties_category_name
    ON parties(category, status, name);
CREATE INDEX IF NOT EXISTS idx_parties_name
    ON parties(name);
CREATE INDEX IF NOT EXISTS idx_parties_legacy
    ON parties(legacy_kis_code);
"#;

/// P1 核销三表 + 派生视图（单据 / 收付款 / 核销）。
///
/// 口径（2026-11-26 拍板，写死在这里，服务层不得另立一套）：
/// - `amount_cents` 恒为正，方向只由 `direction` 表达（documents: receivable/payable/stock；
///   payments: in/out）；
/// - `adj_cents` 可正可负，语义固定 `unsettled = amount_cents - adj_cents - settled_cents`；
/// - 未核销余额**一律派生**（`amount_cents - SUM(settlements.amount_cents)`），不落列，
///   否则撤销核销/改单据时会出现双份真值；
/// - 状态判定顺序（先判容差再判方向，顺序不可换）：
///   `ABS(unsettled) <= 1 分` → 已结清；`unsettled < 0` → 多收待处理；
///   `0 < unsettled <= 200 分` → 待抹零（2 元内不追）；否则未结清；
/// - `voucher_id` 对 `vouchers` 只做 `ON DELETE SET NULL`：硬删/改历史凭证不能因为
///   新表缺行而失败（P1 验收第 8 条）；
/// - `biz_type` 与库存 `sub_type` 的白名单在 DB 层强约束（P1 即强制，空串也不放行）；
/// - `settlements` 的 `UNIQUE(document_id, payment_id)` 保证「一张收付款对一张单据只核销一次」，
///   撤销核销 = 硬删该行（审计写 logbook，由服务层负责）。
pub const SCHEMA_SETTLE: &str = r#"
CREATE TABLE IF NOT EXISTS documents (
    id                TEXT PRIMARY KEY,
    direction         TEXT NOT NULL CHECK (direction IN ('receivable','payable','stock')),
    biz_type          TEXT NOT NULL CHECK (biz_type IN
                          ('工商业安装款','并网款','运维服务',
                           '材料','施工外包','上料','业务费','运费','合作方分成',
                           '自持电站建设',
                           '并网费用','电站运维成本','电站租金','职工薪酬','业务招待',
                           '车辆费用','施工意外险','其他报销',
                           '电费','往来款','未分类')),
    sub_type          TEXT CHECK (sub_type IS NULL OR sub_type IN
                          ('领用出库','采购入库','退货入库','盘亏','盘盈')),
    doc_date          TEXT NOT NULL,
    due_date          TEXT,
    party_code        TEXT NOT NULL DEFAULT '',
    project_code      TEXT NOT NULL DEFAULT '',
    amount_cents      INTEGER NOT NULL,
    adj_cents         INTEGER NOT NULL DEFAULT 0,
    adj_reason        TEXT NOT NULL DEFAULT '',
    invoice_no        TEXT NOT NULL DEFAULT '',
    invoice_date      TEXT,
    ticket_type       TEXT NOT NULL DEFAULT '',
    quantity          REAL,
    unit              TEXT NOT NULL DEFAULT '',
    material_name     TEXT NOT NULL DEFAULT '',
    gl_voucher_no     TEXT NOT NULL DEFAULT '',
    archive_status    TEXT NOT NULL DEFAULT '',
    archive_date      TEXT,
    archive_location  TEXT NOT NULL DEFAULT '',
    voucher_id        INTEGER REFERENCES vouchers(id) ON DELETE SET NULL,
    source_doc_ref    TEXT NOT NULL DEFAULT '',
    note              TEXT NOT NULL DEFAULT '',
    created_at        TEXT NOT NULL,
    updated_at        TEXT NOT NULL,
    -- P6（2026-11-28 用户拍板「甲案」）：台账「3 单据」的单据号（WPS AutoNumber）。
    -- 粘贴进台账后由人工回填一次，此后「软件单据 ↔ 台账行」可精确对上，不再靠金额+日期猜。
    -- 允许 NULL：没回填就是没回填；唯一性用部分索引表达（多 NULL 不冲突）。
    ledger_no         TEXT
);
CREATE INDEX IF NOT EXISTS idx_documents_date
    ON documents(direction, doc_date);
CREATE INDEX IF NOT EXISTS idx_documents_party
    ON documents(party_code);
CREATE INDEX IF NOT EXISTS idx_documents_project
    ON documents(project_code);
CREATE INDEX IF NOT EXISTS idx_documents_biz_type
    ON documents(biz_type, doc_date);
-- 一张凭证最多挂一张单据（1 : 0..1）；NULL 不参与唯一性
CREATE UNIQUE INDEX IF NOT EXISTS idx_documents_voucher
    ON documents(voucher_id) WHERE voucher_id IS NOT NULL;
-- 台账单据号的唯一索引不写在这里：老库要先补列（见 `apply_ledger_keys`），
-- 放在这个批次里会报 no such column: ledger_no。

CREATE TABLE IF NOT EXISTS payments (
    id           TEXT PRIMARY KEY,
    direction    TEXT NOT NULL CHECK (direction IN ('in','out')),
    pay_date     TEXT NOT NULL,
    account      TEXT NOT NULL DEFAULT '',
    amount_cents INTEGER NOT NULL CHECK (amount_cents >= 0),
    party_code   TEXT NOT NULL DEFAULT '',
    project_code TEXT NOT NULL DEFAULT '',
    voucher_id   INTEGER REFERENCES vouchers(id) ON DELETE SET NULL,
    note         TEXT NOT NULL DEFAULT '',
    created_at   TEXT NOT NULL,
    updated_at   TEXT NOT NULL,
    -- P6：台账「4 资金流水」的流水序号（WPS AutoNumber），回填后用于双向对账
    ledger_seq   TEXT
);
CREATE INDEX IF NOT EXISTS idx_payments_date
    ON payments(direction, pay_date);
CREATE INDEX IF NOT EXISTS idx_payments_party
    ON payments(party_code);
CREATE INDEX IF NOT EXISTS idx_payments_project
    ON payments(project_code);
CREATE UNIQUE INDEX IF NOT EXISTS idx_payments_voucher
    ON payments(voucher_id) WHERE voucher_id IS NOT NULL;
-- 流水序号唯一索引同理由 `apply_ledger_keys` 建（老库先补列）。

CREATE TABLE IF NOT EXISTS settlements (
    id          TEXT PRIMARY KEY,
    document_id TEXT NOT NULL REFERENCES documents(id),
    payment_id  TEXT NOT NULL REFERENCES payments(id),
    amount_cents INTEGER NOT NULL CHECK (amount_cents > 0),
    settled_at  TEXT NOT NULL,
    note        TEXT NOT NULL DEFAULT '',
    UNIQUE (document_id, payment_id)
);
CREATE INDEX IF NOT EXISTS idx_settlements_document
    ON settlements(document_id);
CREATE INDEX IF NOT EXISTS idx_settlements_payment
    ON settlements(payment_id);

CREATE VIEW IF NOT EXISTS v_document_status AS
SELECT
    d.id                                              AS document_id,
    d.direction                                       AS direction,
    d.biz_type                                        AS biz_type,
    d.sub_type                                        AS sub_type,
    d.doc_date                                        AS doc_date,
    d.due_date                                        AS due_date,
    d.party_code                                      AS party_code,
    d.project_code                                    AS project_code,
    d.amount_cents                                    AS amount_cents,
    d.adj_cents                                       AS adj_cents,
    COALESCE(s.settled_cents, 0)                      AS settled_cents,
    d.amount_cents - d.adj_cents - COALESCE(s.settled_cents, 0) AS unsettled_cents,
    CASE
        WHEN ABS(d.amount_cents - d.adj_cents - COALESCE(s.settled_cents, 0)) <= 1
            THEN '已结清'
        WHEN d.amount_cents - d.adj_cents - COALESCE(s.settled_cents, 0) < 0
            THEN '多收待处理'
        WHEN d.amount_cents - d.adj_cents - COALESCE(s.settled_cents, 0) <= 200
            THEN '待抹零'
        ELSE '未结清'
    END                                               AS status,
    CASE
        WHEN ABS(d.amount_cents - d.adj_cents - COALESCE(s.settled_cents, 0)) <= 1
            THEN 'settled'
        WHEN d.amount_cents - d.adj_cents - COALESCE(s.settled_cents, 0) < 0
            THEN 'overpaid'
        WHEN d.amount_cents - d.adj_cents - COALESCE(s.settled_cents, 0) <= 200
            THEN 'rounding'
        ELSE 'open'
    END                                               AS status_code
FROM documents d
LEFT JOIN (
    SELECT document_id, SUM(amount_cents) AS settled_cents
    FROM settlements
    GROUP BY document_id
) s ON s.document_id = d.id;
"#;

/// `documents.biz_type` 白名单（**21 值**，2026-11-27 用户拍板把软件「业务类型」扩成
/// 台账「分类」的 21 个值；与 [`SCHEMA_SETTLE`] 的 CHECK、[`v_biz_type_role`] 的三处必须同源）。
///
/// 顺序按角色分组，方便人读，也方便 [`BIZ_TYPE_ROLES`] 一一对照：
/// 收入 3 / 项目成本 6 / 投资 1 / 期间费用 8 / 电费 1 / 不进损益 1 / 未分类 1。
///
/// 与台账命名有两处**有意不同**（粘贴模板负责映射回旧名）：
/// 软件 `并网费用` ↔ 台账 `并网费`；软件 `未分类` ↔ 台账 `其他`。
pub const BIZ_TYPES: &[&str] = &[
    // 收入（revenue）
    "工商业安装款",
    "并网款",
    "运维服务",
    // 项目成本（cost）
    "材料",
    "施工外包",
    "上料",
    "业务费",
    "运费",
    "合作方分成",
    // 投资（investment）：计入成本口径之外，只用于回本率/现金回流
    "自持电站建设",
    // 期间费用（expense）
    "并网费用",
    "电站运维成本",
    "电站租金",
    "职工薪酬",
    "业务招待",
    "车辆费用",
    "施工意外险",
    "其他报销",
    // 电费（electricity）
    "电费",
    // 不进损益（transfer）
    "往来款",
    // 未分类（unclassified）
    "未分类",
];

/// 21 个业务类型 → 七个角色（与 [`SCHEMA_AGGREGATE`] 的 `v_biz_type_role` 同源）。
///
/// 角色含义：
/// - `revenue`：项目收入（进 `v_project_pl` 收入）；
/// - `cost`：项目成本（进 `v_project_pl` 成本，参与毛利）；
/// - `investment`：自持电站建设等资本性支出——**进项目投资额，不进成本、不进毛利**，
///   只用于 `v_station_cash` 的回本率；
/// - `expense`：期间费用（公司层面支出，不摊到单个项目毛利）；
/// - `electricity`：电费（只在 `v_station_cash` 单列，绝不进项目收入）；
/// - `transfer`：往来款（不进损益）；
/// - `unclassified`：未分类（用户还没归类，先不参与任何统计口径）。
pub const BIZ_TYPE_ROLES: &[(&str, &str)] = &[
    ("工商业安装款", "revenue"),
    ("并网款", "revenue"),
    ("运维服务", "revenue"),
    ("材料", "cost"),
    ("施工外包", "cost"),
    ("上料", "cost"),
    ("业务费", "cost"),
    ("运费", "cost"),
    ("合作方分成", "cost"),
    ("自持电站建设", "investment"),
    ("并网费用", "expense"),
    ("电站运维成本", "expense"),
    ("电站租金", "expense"),
    ("职工薪酬", "expense"),
    ("业务招待", "expense"),
    ("车辆费用", "expense"),
    ("施工意外险", "expense"),
    ("其他报销", "expense"),
    ("电费", "electricity"),
    ("往来款", "transfer"),
    ("未分类", "unclassified"),
];

/// 旧 8 值 → 新值：**表重建迁移时逐个映射**，其余 4 个（材料/上料/并网款/电费）同名不动。
///
/// SQLite 改不了 CHECK，只能重建表；改名若漏一个，历史行会留在旧值上，
/// 之后 `v_biz_type_role` 的 JOIN 就静默丢行——所以映射写在常量里、用例逐条断言。
pub const BIZ_TYPE_RENAMES: &[(&str, &str)] = &[
    ("工程款", "工商业安装款"),
    ("施工", "施工外包"),
    ("业务", "业务费"),
    ("运输", "运费"),
];

/// `documents.sub_type` 白名单（5 值，仅 `direction='stock'` 使用）。
pub const STOCK_SUB_TYPES: &[&str] = &["领用出库", "采购入库", "退货入库", "盘亏", "盘盈"];

/// `documents.direction` 白名单。
pub const DOC_DIRECTIONS: &[&str] = &["receivable", "payable", "stock"];

/// `payments.direction` 白名单。
pub const PAYMENT_DIRECTIONS: &[&str] = &["in", "out"];

/// P2 聚合视图（只读，`CREATE VIEW IF NOT EXISTS`，**不动 `SCHEMA_VERSION`**）。
///
/// 口径来源：`docs/方案-P2-聚合视图-一页计划.md` §2.1/§2.2/§2.3/§2.5 与 §12 用户拍板
/// （2026-11-26，提交 `d60c7a3`）。三条硬约束写死在本块，服务/命令/界面四层不得另立一套：
///
/// - **余额唯一真源 `v_document_status`**：除 `v_station_cash` 的现金流（`payments` 原表，
///   本身没有派生公式）外，一律 `FROM v_document_status` 取 `settled_cents`/`unsettled_cents`，
///   **禁止**在这里再写一遍 `amount_cents - adj_cents - settled_cents`；
/// - **电费不进项目毛利**（Q2）：`v_biz_type_role` 把 21 值映射成七个角色
///   （`revenue` 3 / `cost` 6 / `investment` 1 / `expense` 8 / `electricity` 1 /
///   `transfer` 1 / `unclassified` 1，与 [`BIZ_TYPE_ROLES`] 同源）；
///   `v_project_pl` 的收入只取 `role='revenue'`、成本只取 `role='cost'`，
///   电费的应收/已收/缺口只在 `v_station_cash` 单列一次（电费是独资/合资的投资现金回流、
///   持续性收入，与项目毛利两张口径各管一段）；
/// - **投资单独成列、不进毛利**：`role='investment'`（自持电站建设）在 `v_project_pl`
///   只作为 `investment_cents` 展示，毛利公式里没有它——「投了多少钱」与「赚了多少钱」
///   混在一起算，会让自持电站永远显示巨亏；
/// - **金额一律整数分**；收入/成本一律**净额** `amount_cents - adj_cents`（Q3）；
///   比率列一律整数万分比 `*_bp`（Q7，`4000` = 40.00%），`NULL` = 不适用。
///
/// `payback_bp` = 现金回流 ÷ 投资额（2026-11-27 用户拍板从「恒 NULL」放开）：
/// 分子是 `payments` 的实际进账、分母是 `role='investment'` 的应付合计，
/// 投资额 0/NULL 时仍给 NULL（不除零、也不给 0）。
/// `v_counterparty_arap` 不含 `party_code=''` 的单据（未挂往来对象），单独由
/// `aggregate::unassigned_documents()` 计数，否则「未收合计」会被无名金额污染。
///
/// `v_meter_period` **本批不建**：`meters`/`meter_readings` 表 P3 才建，SQLite 的
/// `CREATE VIEW` 会在建视图时解析被引用表，表不存在直接 `no such table`。规格先钉在这里，
/// P3 建表当批原样执行（Q5：电表只存读数与快照，电量/金额派生，不落列）：
/// ```sql
/// CREATE VIEW IF NOT EXISTS v_meter_period AS
/// SELECT m.meter_no AS meter_no, m.project_code AS project_code, r.period AS period,
///        r.prev_reading AS prev_reading, r.curr_reading AS curr_reading,
///        m.ratio AS ratio, m.price AS price,
///        (r.curr_reading - r.prev_reading) * m.ratio AS quantity,
///        CAST(ROUND((r.curr_reading - r.prev_reading) * m.ratio * m.price * 100) AS INTEGER) AS amount_cents,
///        r.share_ratio AS share_ratio,
///        CAST(ROUND((r.curr_reading - r.prev_reading) * m.ratio * m.price * 100
///                   * COALESCE(r.share_ratio, 1)) AS INTEGER) AS share_cents
/// FROM meter_readings r JOIN meters m ON m.id = r.meter_id;
/// ```
pub const SCHEMA_AGGREGATE: &str = r#"
-- 1) 21 值 → 七个角色：唯一一处定义「什么算项目收入、什么算成本、什么只是投资」。
--    与 [`BIZ_TYPES`] / [`BIZ_TYPE_ROLES`] 同源（用例逐条比对，缺值/多值即红）。
--    investment 单列一级：自持电站建设不计入成本、不进毛利，只用于回本率；
--    expense 是期间费用，不摊到单个项目；transfer/unclassified 不参与任何统计；
--    electricity 只进 v_station_cash，绝不进项目收入。
CREATE VIEW IF NOT EXISTS v_biz_type_role AS
SELECT '工商业安装款' AS biz_type, 'revenue' AS role
UNION ALL SELECT '并网款', 'revenue'
UNION ALL SELECT '运维服务', 'revenue'
UNION ALL SELECT '材料', 'cost'
UNION ALL SELECT '施工外包', 'cost'
UNION ALL SELECT '上料', 'cost'
UNION ALL SELECT '业务费', 'cost'
UNION ALL SELECT '运费', 'cost'
UNION ALL SELECT '合作方分成', 'cost'
UNION ALL SELECT '自持电站建设', 'investment'
UNION ALL SELECT '并网费用', 'expense'
UNION ALL SELECT '电站运维成本', 'expense'
UNION ALL SELECT '电站租金', 'expense'
UNION ALL SELECT '职工薪酬', 'expense'
UNION ALL SELECT '业务招待', 'expense'
UNION ALL SELECT '车辆费用', 'expense'
UNION ALL SELECT '施工意外险', 'expense'
UNION ALL SELECT '其他报销', 'expense'
UNION ALL SELECT '电费', 'electricity'
UNION ALL SELECT '往来款', 'transfer'
UNION ALL SELECT '未分类', 'unclassified';

-- 2) 往来对象应收应付（17 列）。四组金额与两张单据数全部来自 v_document_status；
--    net_unsettled = 应收未收 - 应付未付（正数=净应收）。
CREATE VIEW IF NOT EXISTS v_counterparty_arap AS
SELECT
    p.code                                          AS party_code,
    p.name                                          AS party_name,
    p.category                                      AS category,
    CASE p.category
        WHEN '01' THEN '工商业客户-企业'
        WHEN '02' THEN '工商业客户-个人'
        WHEN '03' THEN '施工'
        WHEN '04' THEN '业务'
        WHEN '05' THEN '供应商'
        WHEN '06' THEN '资方/品牌方'
        WHEN '07' THEN '电网公司'
        WHEN '08' THEN '职员'
        WHEN '09' THEN '户用EPC分包'
        WHEN '10' THEN '其他'
        WHEN '11' THEN '银行/金融机构'
        ELSE ''
    END                                             AS category_label,
    COALESCE(r.amount_cents, 0)                     AS receivable_cents,
    COALESCE(r.adj_cents, 0)                        AS receivable_adj_cents,
    COALESCE(r.settled_cents, 0)                    AS received_cents,
    COALESCE(r.unsettled_cents, 0)                  AS receivable_unsettled_cents,
    COALESCE(r.docs, 0)                             AS receivable_docs,
    COALESCE(r.open_docs, 0)                        AS receivable_open_docs,
    COALESCE(y.amount_cents, 0)                     AS payable_cents,
    COALESCE(y.adj_cents, 0)                        AS payable_adj_cents,
    COALESCE(y.settled_cents, 0)                    AS paid_cents,
    COALESCE(y.unsettled_cents, 0)                  AS payable_unsettled_cents,
    COALESCE(y.docs, 0)                             AS payable_docs,
    COALESCE(y.open_docs, 0)                        AS payable_open_docs,
    COALESCE(r.unsettled_cents, 0) - COALESCE(y.unsettled_cents, 0)
                                                    AS net_unsettled_cents
FROM parties p
LEFT JOIN (
    SELECT party_code,
           SUM(amount_cents)                                     AS amount_cents,
           SUM(adj_cents)                                        AS adj_cents,
           SUM(settled_cents)                                    AS settled_cents,
           SUM(unsettled_cents)                                  AS unsettled_cents,
           COUNT(*)                                              AS docs,
           SUM(status_code IN ('open','rounding'))               AS open_docs
    FROM v_document_status
    WHERE direction = 'receivable' AND party_code <> ''
    GROUP BY party_code
) r ON r.party_code = p.code
LEFT JOIN (
    SELECT party_code,
           SUM(amount_cents)                                     AS amount_cents,
           SUM(adj_cents)                                        AS adj_cents,
           SUM(settled_cents)                                    AS settled_cents,
           SUM(unsettled_cents)                                  AS unsettled_cents,
           COUNT(*)                                              AS docs,
           SUM(status_code IN ('open','rounding'))               AS open_docs
    FROM v_document_status
    WHERE direction = 'payable' AND party_code <> ''
    GROUP BY party_code
) y ON y.party_code = p.code
WHERE p.code IS NOT NULL;

-- 3) 项目收入/成本/投资/毛利（15 列）。收入 = role='revenue'（净额），成本 = role='cost'
--    （净额），investment_cents = role='investment'（自持电站建设等，净额）。
--    **investment 不进成本、不进毛利**：它是资本性支出，只看回本率（v_station_cash），
--    与「项目赚没赚钱」是两张口径；电费/期间费用/往来款/未分类同理都不进毛利。
--    project_code='' 的单据不进本视图（未挂项目）。
CREATE VIEW IF NOT EXISTS v_project_pl AS
SELECT
    pr.code                                         AS project_code,
    pr.name                                         AS project_name,
    pr.type                                         AS type,
    CASE pr.type
        WHEN 'GY' THEN '工商业安装'
        WHEN 'ZC' THEN '自持项目'
        WHEN 'CQ' THEN '电站长期经营权'
        WHEN 'DQ' THEN '电站短期经营权'
        WHEN 'DL' THEN '户用代理'
        WHEN 'HZ' THEN '合资项目'
        WHEN 'XM' THEN '项目公司'
        ELSE ''
    END                                             AS type_label,
    pr.year                                         AS year,
    COALESCE(inv.amount_cents, 0)                   AS revenue_cents,
    COALESCE(inv.adj_cents, 0)                      AS revenue_adj_cents,
    COALESCE(cst.amount_cents, 0)                   AS cost_cents,
    COALESCE(cst.adj_cents, 0)                      AS cost_adj_cents,
    COALESCE(invst.amount_cents, 0) - COALESCE(invst.adj_cents, 0)
                                                    AS investment_cents,
    (COALESCE(inv.amount_cents, 0) - COALESCE(inv.adj_cents, 0))
        - (COALESCE(cst.amount_cents, 0) - COALESCE(cst.adj_cents, 0))
                                                    AS gross_profit_cents,
    COALESCE(inv.docs, 0)                           AS revenue_docs,
    COALESCE(cst.docs, 0)                           AS cost_docs,
    pr.contract_amount_cents                        AS contract_amount_cents,
    CASE
        WHEN COALESCE(inv.amount_cents, 0) - COALESCE(inv.adj_cents, 0) > 0
        THEN CAST(ROUND(((COALESCE(inv.amount_cents, 0) - COALESCE(inv.adj_cents, 0))
                        - (COALESCE(cst.amount_cents, 0) - COALESCE(cst.adj_cents, 0))) * 10000.0
                        / (COALESCE(inv.amount_cents, 0) - COALESCE(inv.adj_cents, 0))) AS INTEGER)
        ELSE NULL
    END                                             AS margin_bp
FROM projects pr
LEFT JOIN (
    SELECT d.project_code,
           SUM(d.amount_cents) AS amount_cents,
           SUM(d.adj_cents)    AS adj_cents,
           COUNT(*)            AS docs
    FROM v_document_status d
    JOIN v_biz_type_role b ON b.biz_type = d.biz_type
    WHERE d.direction = 'receivable' AND b.role = 'revenue' AND d.project_code <> ''
    GROUP BY d.project_code
) inv ON inv.project_code = pr.code
LEFT JOIN (
    SELECT d.project_code,
           SUM(d.amount_cents) AS amount_cents,
           SUM(d.adj_cents)    AS adj_cents,
           COUNT(*)            AS docs
    FROM v_document_status d
    JOIN v_biz_type_role b ON b.biz_type = d.biz_type
    WHERE d.direction = 'payable' AND b.role = 'cost' AND d.project_code <> ''
    GROUP BY d.project_code
) cst ON cst.project_code = pr.code
LEFT JOIN (
    SELECT d.project_code,
           SUM(d.amount_cents) AS amount_cents,
           SUM(d.adj_cents)    AS adj_cents,
           COUNT(*)            AS docs
    FROM v_document_status d
    JOIN v_biz_type_role b ON b.biz_type = d.biz_type
    WHERE d.direction = 'payable' AND b.role = 'investment' AND d.project_code <> ''
    GROUP BY d.project_code
) invst ON invst.project_code = pr.code
WHERE pr.code IS NOT NULL;

-- 4) 电站现金（13 列）：电费应收/已收/缺口 + 现金流 + 项目成本 + 回本率。
--    电费组只出现在本视图；现金流直读 payments（无派生公式）。
--    payback_bp = 现金回流 ÷ 投资额，单位万分比（Q7：`600` = 6.00%）：
--    · 分子 = 本项目**实际进账** `cash_in_cents`（payments.direction='in'，电费收款也在里面，
--      不再叠加电费已收，否则同一笔钱算两次）；
--    · 分母 = `v_project_pl.investment_cents`（role='investment' 的应付单据净额）；
--    · 投资额 0 / NULL 时给 NULL，**不除零、也不给 0**——「还没投钱」与「回本 0%」是两回事。
CREATE VIEW IF NOT EXISTS v_station_cash AS
SELECT
    pr.code                                         AS project_code,
    pr.name                                         AS project_name,
    pr.type                                         AS type,
    CASE pr.type
        WHEN 'GY' THEN '工商业安装'
        WHEN 'ZC' THEN '自持项目'
        WHEN 'CQ' THEN '电站长期经营权'
        WHEN 'DQ' THEN '电站短期经营权'
        WHEN 'DL' THEN '户用代理'
        WHEN 'HZ' THEN '合资项目'
        WHEN 'XM' THEN '项目公司'
        ELSE ''
    END                                             AS type_label,
    pr.capacity_kw                                  AS capacity_kw,
    COALESCE(e.ar_cents, 0)                         AS electricity_receivable_cents,
    COALESCE(e.recv_cents, 0)                       AS electricity_received_cents,
    COALESCE(e.open_cents, 0)                       AS electricity_unsettled_cents,
    COALESCE(e.docs, 0)                             AS electricity_docs,
    COALESCE(c.in_cents, 0)                         AS cash_in_cents,
    COALESCE(c.out_cents, 0)                        AS cash_out_cents,
    COALESCE(pl.cost_cents - pl.cost_adj_cents, 0)  AS project_cost_cents,
    CASE
        WHEN COALESCE(pl.investment_cents, 0) > 0
        THEN CAST(ROUND(COALESCE(c.in_cents, 0) * 10000.0
                        / pl.investment_cents) AS INTEGER)
        ELSE NULL
    END                                             AS payback_bp
FROM projects pr
LEFT JOIN v_project_pl pl ON pl.project_code = pr.code
LEFT JOIN (
    SELECT project_code,
           SUM(amount_cents - adj_cents) AS ar_cents,
           SUM(settled_cents)            AS recv_cents,
           SUM(unsettled_cents)          AS open_cents,
           COUNT(*)                      AS docs
    FROM v_document_status
    WHERE direction = 'receivable' AND biz_type = '电费' AND project_code <> ''
    GROUP BY project_code
) e ON e.project_code = pr.code
LEFT JOIN (
    SELECT project_code,
           SUM(CASE direction WHEN 'in'  THEN amount_cents ELSE 0 END) AS in_cents,
           SUM(CASE direction WHEN 'out' THEN amount_cents ELSE 0 END) AS out_cents
    FROM payments
    WHERE project_code <> ''
    GROUP BY project_code
) c ON c.project_code = pr.code
WHERE pr.code IS NOT NULL;
"#;

/// P3 电表与电费（幂等只增；同不动 SCHEMA_VERSION）。
///
/// 口径（2026-11-26 用户拍板）：
/// - 电价与倍率**录入时快照**（`price_snapshot` / `ratio_snapshot`），后改电价不影响历史；
/// - 分成比例**一个电站一个比例**（`projects.share_ratio`），读数再快照一份（`meter_readings.share_ratio`），0=不分成；
/// - **派生不落列**：电量/电费/分成金额都不建列，一律由 `v_meter_period` 现算（同 P2 的未收余额口径）；
/// - `document_id` 指读数自动生成的应收单；该单据核销后删读数由服务层拦（本层只保证外键与唯一性）。
pub const SCHEMA_METER: &str = r#"
CREATE TABLE IF NOT EXISTS meters (
    id            TEXT PRIMARY KEY,
    meter_no      TEXT NOT NULL UNIQUE,
    project_code  TEXT NOT NULL DEFAULT '',
    price         REAL,
    ratio         REAL NOT NULL DEFAULT 1,
    read_cycle    TEXT NOT NULL DEFAULT 'month',
    status        TEXT NOT NULL DEFAULT 'active',
    remark        TEXT NOT NULL DEFAULT '',
    created_at    TEXT NOT NULL,
    updated_at    TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS meter_readings (
    id              TEXT PRIMARY KEY,
    meter_id        TEXT NOT NULL REFERENCES meters(id),
    period          TEXT NOT NULL,
    prev_reading    REAL NOT NULL,
    curr_reading    REAL NOT NULL,
    price_snapshot  REAL NOT NULL,
    ratio_snapshot  REAL NOT NULL,
    share_ratio     REAL NOT NULL DEFAULT 0,
    document_id     TEXT,
    voucher_id      INTEGER REFERENCES vouchers(id) ON DELETE SET NULL,
    note            TEXT NOT NULL DEFAULT '',
    created_at      TEXT NOT NULL,
    updated_at      TEXT NOT NULL,
    UNIQUE(meter_id, period)
);
CREATE INDEX IF NOT EXISTS idx_meters_project ON meters(project_code);
CREATE INDEX IF NOT EXISTS idx_meter_readings_document ON meter_readings(document_id);
CREATE INDEX IF NOT EXISTS idx_meter_readings_period ON meter_readings(period);

CREATE VIEW IF NOT EXISTS v_meter_period AS
SELECT m.meter_no                                            AS meter_no,
       m.project_code                                        AS project_code,
       r.period                                              AS period,
       r.prev_reading                                        AS prev_reading,
       r.curr_reading                                        AS curr_reading,
       r.ratio_snapshot                                      AS ratio,
       r.price_snapshot                                      AS price,
       (r.curr_reading - r.prev_reading) * r.ratio_snapshot  AS quantity,
       CAST(ROUND((r.curr_reading - r.prev_reading) * r.ratio_snapshot
                  * r.price_snapshot * 100) AS INTEGER)      AS amount_cents,
       r.share_ratio                                         AS share_ratio,
       CAST(ROUND((r.curr_reading - r.prev_reading) * r.ratio_snapshot
                  * r.price_snapshot * 100 * r.share_ratio) AS INTEGER) AS share_cents
FROM meter_readings r
JOIN meters m ON m.id = r.meter_id;
"#;

/// 初始化/升级 schema。
///
/// v1（多图凭证）→ v2（一图一凭证）：不做数据迁移，v1 表整体删除重建
/// （唯一索引无法在多图存量上建立；清库重来为既定决策）。
/// v2/v3 → v4：同样清库重建（v4 新增 enhance_hits 表；增强版 JPEG 物理文件保留，下次导入同 hash 自动复用）。
pub fn init(conn: &Connection) -> Result<()> {
    let version: i64 = conn.query_row("PRAGMA user_version", [], |r| r.get(0))?;
    if version < SCHEMA_VERSION {
        if version >= 1 {
            log::info!("检测到 v{version} 旧库，按「清库重来」策略重建为 v{SCHEMA_VERSION}");
        }
        conn.execute_batch(DROP_ALL_V3)?;
        conn.execute_batch(SCHEMA_V4)?;
        conn.pragma_update(None, "user_version", SCHEMA_VERSION)?;
    }
    // v5：OCR 版面表（幂等，新旧库统一补齐；旧附件无 layout，识别时回退纯文本抽取）
    conn.execute_batch(SCHEMA_LAYOUT)?;
    // v6：疑似重复索引 + 期间锁表（幂等）；v0.9 已发布、用户已有数据，只增不改
    conn.execute_batch(SCHEMA_V6)?;
    // v7：疑似重复处置记录表（幂等，v0.16 新增；同上，只增不改）
    conn.execute_batch(SCHEMA_V7)?;
    // v8：仪表盘新指标所需的三条索引（幂等，v0.18 新增；只增索引、不改表结构）
    conn.execute_batch(SCHEMA_V8)?;
    // v9：凭证关联 / 事项组 / 关联审计（幂等只增，v0.22 关联批；不动 SCHEMA_VERSION）
    conn.execute_batch(SCHEMA_V9)?;
    // v10：事项组审计（幂等只增，v0.22.5；同上不动 SCHEMA_VERSION）
    conn.execute_batch(SCHEMA_V10)?;
    // v11：云端结构化要素缓存（幂等只增，v0.23 OCR 换代；同上不动 SCHEMA_VERSION）
    conn.execute_batch(SCHEMA_V11)?;
    // v11：ocr_layouts 补 engine 列——版面由哪个引擎产出必须可辨，否则
    // 「云端识别成功、库里却留着上一次本地版面」时几何配对会吃掉云端结果（要素来源混淆）。
    if !has_column(conn, "ocr_layouts", "engine")? {
        conn.execute_batch(
            "ALTER TABLE ocr_layouts ADD COLUMN engine TEXT NOT NULL DEFAULT 'local'",
        )?;
    }
    // v6：export_batches 补 format 列（ALTER 不幂等，先查列存在）
    if !has_column(conn, "export_batches", "format")? {
        conn.execute_batch(
            "ALTER TABLE export_batches ADD COLUMN format TEXT NOT NULL DEFAULT 'pdf'",
        )?;
    }
    // v12（财务工作流集成）：vouchers 加 ledger_ref 列 + 唯一索引。
    // ledger_ref = 台账流水号/单据号，是台账导入的幂等键（同一笔台账只对应一张凭证）。
    // 幂等只增，不动 `SCHEMA_VERSION`；SQLite 的 `ALTER TABLE ... ADD COLUMN` 不幂等，
    // 故一律先 `has_column` 探测再加。
    if !has_column(conn, "vouchers", "ledger_ref")? {
        conn.execute_batch("ALTER TABLE vouchers ADD COLUMN ledger_ref TEXT")?;
        conn.execute_batch(
            "CREATE UNIQUE INDEX IF NOT EXISTS idx_vouchers_ledger_ref ON vouchers(ledger_ref) WHERE ledger_ref IS NOT NULL",
        )?;
    }
    // v12：attachments 加 is_pdf、page_count 列
    if !has_column(conn, "attachments", "is_pdf")? {
        conn.execute_batch("ALTER TABLE attachments ADD COLUMN is_pdf BOOLEAN NOT NULL DEFAULT 0")?;
    }
    if !has_column(conn, "attachments", "page_count")? {
        conn.execute_batch("ALTER TABLE attachments ADD COLUMN page_count INTEGER")?;
    }
    // v13（台账批次）：批次表 + 凭证上的批次指针与「已入账」标记。
    // 批次是撤销的单位（只撤未补附件、未导出的凭证），「已入账」是人工勾的标记——
    // 金蝶凭证号暂不入库（挂账，见 docs/开发日志.md 第七十五笔），故先用时间戳表达"人已确认入账"。
    conn.execute_batch(SCHEMA_V13)?;
    if !has_column(conn, "vouchers", "import_batch_id")? {
        conn.execute_batch("ALTER TABLE vouchers ADD COLUMN import_batch_id INTEGER")?;
        conn.execute_batch(
            "CREATE INDEX IF NOT EXISTS idx_vouchers_import_batch ON vouchers(import_batch_id)",
        )?;
    }
    if !has_column(conn, "vouchers", "ledger_booked_at")? {
        conn.execute_batch("ALTER TABLE vouchers ADD COLUMN ledger_booked_at TEXT")?;
    }
    // v0.27 工作台重构：条目是否必须有凭证图片。
    // 新条目一律 1（建条目/导入都要求凭证）；迁移把**已有无图条目**回填 0，
    // 保留说明 / 备忘 / 分割单，不因「凭证必填」一刀切被全面阻断。
    if !has_column(conn, "vouchers", "attachment_required")? {
        conn.execute_batch(
            "ALTER TABLE vouchers ADD COLUMN attachment_required INTEGER NOT NULL DEFAULT 0",
        )?;
        conn.execute_batch(
            "UPDATE vouchers SET attachment_required = CASE
                WHEN EXISTS (SELECT 1 FROM attachments a WHERE a.voucher_id = vouchers.id) THEN 1
                ELSE 0 END",
        )?;
    }
    // v14（Center 字段对齐）：台账对齐字段的 1:1 扩展表 + 附件扩展（原名/归档名/角色/校验和）。
    conn.execute_batch(SCHEMA_V14)?;
    // v14 后续补的列：账户（结算方式）。V5 改版后「账户」装的是 银行转账/微信/支付宝/…，
    // 会计投影按「日期+账户」分组要用到它，所以不再是标签而是实列。
    if !has_column(conn, "voucher_ext", "account")? {
        conn.execute_batch("ALTER TABLE voucher_ext ADD COLUMN account TEXT NOT NULL DEFAULT ''")?;
    }
    // v14 后续补的列：电表编号 / 电费月度。V5「6 电费」的附件名是
    // `{日期yyMMdd}-{电表}-抄{电费月度yyMM}-{金额}`，两者都是公式输入，故单独成列。
    if !has_column(conn, "voucher_ext", "meter_no")? {
        conn.execute_batch("ALTER TABLE voucher_ext ADD COLUMN meter_no TEXT NOT NULL DEFAULT ''")?;
    }
    if !has_column(conn, "voucher_ext", "meter_month")? {
        conn.execute_batch(
            "ALTER TABLE voucher_ext ADD COLUMN meter_month TEXT NOT NULL DEFAULT ''",
        )?;
    }
    // v15（Center 会计投影 + 服务端认证）
    conn.execute_batch(SCHEMA_V15)?;
    // 批二主数据（幂等只增；不动 SCHEMA_VERSION，避免触发清库）
    conn.execute_batch(SCHEMA_MASTER_DATA)?;
    // P1 主数据 A 案：往来新建表 + 既有 projects 扩列（加列不幂等，走 has_column 探测）
    conn.execute_batch(SCHEMA_PARTIES)?;
    apply_projects_v2(conn)?;
    // P1 核销三表 + v_document_status（幂等只增；同不动 SCHEMA_VERSION）
    // 重建必须在建表/建视图之前：老库的 documents 带着旧的 8 值 CHECK，
    // 而 `CREATE TABLE IF NOT EXISTS` 不会改它；重建过程中会摘掉引用 documents 的视图，
    // 由下面的 SCHEMA_SETTLE / SCHEMA_AGGREGATE 按新定义建回来。
    rebuild_documents_table(conn)?;
    conn.execute_batch(SCHEMA_SETTLE)?;
    // P6 地基（2026-11-28 用户拍板「甲案」）：`documents.ledger_no` = 台账「3 单据」单据号、
    // `payments.ledger_seq` = 「4 资金流水」流水序号 + 两条部分唯一索引。
    // 放在建表之后：新库两列已随 DDL 建好（这里只补索引），老库在这里补列再建索引。
    apply_ledger_keys(conn)?;
    // P5-c（2026-11-27 用户拍板）：业务类型 8 值 → 台账 21 分类。
    // SQLite 改不了 CHECK，旧库只能重建 documents（幂等：已经是 21 值就跳过，不丢行）；
    // 视图定义也变了，`CREATE VIEW IF NOT EXISTS` 不会替换旧定义，故先探再 DROP。
    if aggregate_views_need_rebuild(conn)? {
        conn.execute_batch(
            "DROP VIEW IF EXISTS v_station_cash;
             DROP VIEW IF EXISTS v_project_pl;
             DROP VIEW IF EXISTS v_biz_type_role;",
        )?;
    }
    // P2 聚合视图（只读；v_biz_type_role → v_counterparty_arap → v_project_pl → v_station_cash，
    // 后者 JOIN 前者，故顺序不可换；同样不 bump SCHEMA_VERSION）
    conn.execute_batch(SCHEMA_AGGREGATE)?;
    // P3 电表与电费：meters / meter_readings + v_meter_period（只增，不 bump SCHEMA_VERSION）
    conn.execute_batch(SCHEMA_METER)?;
    // P5-a（2026-11-27 用户拍板）：软件侧补台账「4 资金流水」第 1 列「原单号」，
    // 台账侧本轮不动、后期重建台账时一次性对齐；同样幂等只增、不 bump `SCHEMA_VERSION`。
    apply_payments_v5(conn)?;
    // v0.28 WPS 台账同步：独立表，幂等只增，不 bump SCHEMA_VERSION。
    apply_wps_schema(conn)?;
    Ok(())
}

/// `projects` 扩列（P1 主数据 A 案，方案 §3「项目」）。
///
/// 不新建第二张项目表：旧主数据页、台账同步、`master_data` 服务都还指着 `projects`，
/// 另起一张等于让「项目」有两份真值。这里只加列：
/// - `code` 允许存量行为 NULL（旧数据没有核算码），新行由服务层取号后必填；
///   `UNIQUE` 用**部分索引**表达（`WHERE code IS NOT NULL`），否则多条 NULL 会互相冲突；
/// - `type`/`year` 是取号与筛选的维度；`parent_code` 只给 DL 子项目用（山西忻州五寨 → 创维户用）；
/// - `legacy_kis_code` 保留旧编码（`GY-001`、`CQ-001`、`DL-1-01`…）便于对上旧台账。
///
/// `ALTER TABLE ... ADD COLUMN` 不幂等，故逐列 `has_column` 探测；可重复执行。
fn apply_projects_v2(conn: &Connection) -> Result<()> {
    // (列名, 加列 DDL)；顺序即迁移顺序，追加新列只能往末尾加
    const COLUMNS: &[(&str, &str)] = &[
        ("code", "ALTER TABLE projects ADD COLUMN code TEXT"),
        ("type", "ALTER TABLE projects ADD COLUMN type TEXT"),
        ("year", "ALTER TABLE projects ADD COLUMN year INTEGER"),
        (
            "parent_code",
            "ALTER TABLE projects ADD COLUMN parent_code TEXT",
        ),
        (
            "legacy_kis_code",
            "ALTER TABLE projects ADD COLUMN legacy_kis_code TEXT",
        ),
        (
            "component_spec",
            "ALTER TABLE projects ADD COLUMN component_spec TEXT NOT NULL DEFAULT ''",
        ),
        (
            "has_storage",
            "ALTER TABLE projects ADD COLUMN has_storage INTEGER NOT NULL DEFAULT 0",
        ),
        (
            "complete_date",
            "ALTER TABLE projects ADD COLUMN complete_date TEXT",
        ),
        (
            "contract_amount_cents",
            "ALTER TABLE projects ADD COLUMN contract_amount_cents INTEGER",
        ),
        (
            "address",
            "ALTER TABLE projects ADD COLUMN address TEXT NOT NULL DEFAULT ''",
        ),
        (
            "contact",
            "ALTER TABLE projects ADD COLUMN contact TEXT NOT NULL DEFAULT ''",
        ),
        (
            "contact_phone",
            "ALTER TABLE projects ADD COLUMN contact_phone TEXT NOT NULL DEFAULT ''",
        ),
        (
            "biz_owner",
            "ALTER TABLE projects ADD COLUMN biz_owner TEXT NOT NULL DEFAULT ''",
        ),
        (
            "customer_code",
            "ALTER TABLE projects ADD COLUMN customer_code TEXT NOT NULL DEFAULT ''",
        ),
        // P3：电站级分成比例（一个电站一个比例；存量 63 行取默认 0=不分成）
        (
            "share_ratio",
            "ALTER TABLE projects ADD COLUMN share_ratio REAL NOT NULL DEFAULT 0",
        ),
        // P4：台账「2 项目」表对齐的九列（2026-11-26 拍板：投资比例=百分比 0–100、独资默认 100；
        // 付款条件=自由文本不解析；归档三件套=三个「是否已完成」标记，文件本体仍走附件体系）。
        // 文本列一律 `NOT NULL DEFAULT ''`（存量 63 行取空串），`grid_date` 允许 NULL（未并网）。
        (
            "contract_no",
            "ALTER TABLE projects ADD COLUMN contract_no TEXT NOT NULL DEFAULT ''",
        ),
        (
            "payment_terms",
            "ALTER TABLE projects ADD COLUMN payment_terms TEXT NOT NULL DEFAULT ''",
        ),
        (
            "invest_ratio",
            "ALTER TABLE projects ADD COLUMN invest_ratio REAL NOT NULL DEFAULT 100",
        ),
        (
            "grid_date",
            "ALTER TABLE projects ADD COLUMN grid_date TEXT",
        ),
        (
            "salesperson",
            "ALTER TABLE projects ADD COLUMN salesperson TEXT NOT NULL DEFAULT ''",
        ),
        (
            "build_team",
            "ALTER TABLE projects ADD COLUMN build_team TEXT NOT NULL DEFAULT ''",
        ),
        (
            "archive_contract",
            "ALTER TABLE projects ADD COLUMN archive_contract INTEGER NOT NULL DEFAULT 0",
        ),
        (
            "archive_acceptance",
            "ALTER TABLE projects ADD COLUMN archive_acceptance INTEGER NOT NULL DEFAULT 0",
        ),
        (
            "archive_invoice",
            "ALTER TABLE projects ADD COLUMN archive_invoice INTEGER NOT NULL DEFAULT 0",
        ),
    ];
    for (column, ddl) in COLUMNS {
        if !has_column(conn, "projects", column)? {
            conn.execute_batch(ddl)?;
        }
    }
    conn.execute_batch(
        "CREATE UNIQUE INDEX IF NOT EXISTS idx_projects_code
             ON projects(code) WHERE code IS NOT NULL;
         CREATE INDEX IF NOT EXISTS idx_projects_type_year
             ON projects(type, year);
         CREATE INDEX IF NOT EXISTS idx_projects_legacy
             ON projects(legacy_kis_code);
         CREATE INDEX IF NOT EXISTS idx_projects_parent
             ON projects(parent_code);",
    )?;
    Ok(())
}

/// `payments` 扩列（P5-a：台账「4 资金流水」第 1 列「原单号」）。
///
/// 用户 2026-11-27 拍板：**软件侧先补全、台账侧不动**，后期重建台账时一次性对齐。
/// 故这里只加列，不改台账导出、不动 `SCHEMA_VERSION`：
/// - 允许 NULL——存量收付款本来就没有原单号，新建时没填也是 NULL（不是空串）；
/// - `ALTER TABLE ... ADD COLUMN` 不幂等，故先 `has_column` 探测，可重复执行。
fn apply_payments_v5(conn: &Connection) -> Result<()> {
    if !has_column(conn, "payments", "original_no")? {
        conn.execute_batch("ALTER TABLE payments ADD COLUMN original_no TEXT")?;
    }
    Ok(())
}

/// P6 对账「钥匙」：两列台账编号 + 两条部分唯一索引（幂等）。
///
/// 为什么另起一列而不是复用 `payments.original_no`：`original_no` 是台账第 1 列
/// **原单号**（人在台账里手填的业务号），`ledger_seq` 是 WPS 自己发的**流水序号**
/// （AutoNumber，软件生成不了也预测不了）；两者在台账里是两列，混用会对错行。
///
/// 索引用**部分唯一**（`WHERE ... IS NOT NULL`）：没回填的行必须允许多条 NULL，
/// 否则第二张没回填的单据就插不进来。`ALTER TABLE ADD COLUMN` 不幂等，故先 `has_column`。
fn apply_ledger_keys(conn: &Connection) -> Result<()> {
    // 新库这两张表还没建（`SCHEMA_SETTLE` 稍后建，DDL 里自带两列）；
    // 老库表已在、列可能缺——只有「表存在且列缺」才需要 ALTER。
    if table_exists(conn, "documents")? && !has_column(conn, "documents", "ledger_no")? {
        conn.execute_batch("ALTER TABLE documents ADD COLUMN ledger_no TEXT")?;
    }
    if table_exists(conn, "payments")? && !has_column(conn, "payments", "ledger_seq")? {
        conn.execute_batch("ALTER TABLE payments ADD COLUMN ledger_seq TEXT")?;
    }
    conn.execute_batch(
        "CREATE UNIQUE INDEX IF NOT EXISTS idx_documents_ledger_no
             ON documents(ledger_no) WHERE ledger_no IS NOT NULL;
         CREATE UNIQUE INDEX IF NOT EXISTS idx_payments_ledger_seq
             ON payments(ledger_seq) WHERE ledger_seq IS NOT NULL;",
    )?;
    Ok(())
}

/// `'工商业安装款','并网款',…` —— 21 值 CHECK 的 SQL 片段，从 [`BIZ_TYPES`] 生成。
///
/// 重建表时用它拼 DDL，保证「常量改一处、CHECK 跟着变」；`SCHEMA_SETTLE` 里那份
/// 字面量是给新库直接建表用的，两者一致性由用例 `documents_check_lists_every_biz_type` 兜底。
fn biz_type_check_sql() -> String {
    BIZ_TYPES
        .iter()
        .map(|v| format!("'{v}'"))
        .collect::<Vec<_>>()
        .join(",")
}

/// 旧库的 `documents` 是否还停在 8 值 CHECK。
fn documents_need_rebuild(conn: &Connection) -> Result<bool> {
    let sql: Option<String> = conn
        .query_row(
            "SELECT sql FROM sqlite_master WHERE type='table' AND name='documents'",
            [],
            |r| r.get(0),
        )
        .optional()?;
    Ok(match sql {
        // 表还没建：SCHEMA_SETTLE 会用新 CHECK 建，不需要搬。
        None => false,
        Some(sql) => {
            // ① 业务类型白名单不是 21 值（P5-c）；② 还带着旧的「金额必须 ≥ 0」约束
            // （#93，2026-11-30 用户拍板金额符号全部放开）。任一命中即重建一次。
            let missing_biz = BIZ_TYPES.iter().any(|v| !sql.contains(&format!("'{v}'")));
            let old_amount_check = sql.contains("amount_cents >= 0");
            missing_biz || old_amount_check
        }
    })
}

/// `documents` 表重建（幂等；P5-c 业务类型 21 值 + #93 金额符号放开）。
///
/// SQLite 不能 `ALTER TABLE … DROP CONSTRAINT`，改白名单/改 CHECK 只能走官方十二步里的
/// 「建新表 → 复制（改名）→ 删旧表 → 改名 → 重建索引」：
/// - **幂等**：先读 `sqlite_master`，21 个新值全在 DDL 里且无旧金额约束就原样返回 `false`，
///   二次 `init` 不重建、不丢行、不重复插；
/// - **改名**：`CASE` 按 [`BIZ_TYPE_RENAMES`] 逐个映射；漏一个历史行会留在旧值上，
///   之后 `v_biz_type_role` 的 JOIN 静默丢行（用例 `legacy_documents_are_renamed` 逐个断言）；
/// - **外键**：`settlements.document_id` 指着 `documents(id)`，而 `PRAGMA foreign_keys`
///   是连接级开关、事务里改不动，所以先关再进事务，收尾用 `pragma_foreign_key_check` 兜底；
/// - **索引**：`DROP TABLE` 会连带删掉 5 个索引（含 `idx_documents_voucher` 部分唯一索引），
///   改名后按原名重建（`IF NOT EXISTS`，重复执行无害）；
/// - **不动 `SCHEMA_VERSION`**：清库式升级会丢用户数据，这里只在 DDL 层搬一次。
fn rebuild_documents_table(conn: &Connection) -> Result<bool> {
    if !documents_need_rebuild(conn)? {
        return Ok(false);
    }
    let case = BIZ_TYPE_RENAMES
        .iter()
        .map(|(old, new)| format!("WHEN '{old}' THEN '{new}'"))
        .collect::<Vec<_>>()
        .join(" ");
    // `ledger_no` 是 P6 才加的列：老库重建时它还不存在，新库有它但 CHECK 已是 21 值、
    // 不会走到这里。带条件拼，避免「重建把已回填的台账编号丢掉」这类静默数据丢失。
    let has_ledger_no = has_column(conn, "documents", "ledger_no")?;
    let ledger_ddl = if has_ledger_no {
        ",\n    ledger_no         TEXT"
    } else {
        ""
    };
    let ledger_copy = if has_ledger_no { ", ledger_no" } else { "" };
    let ddl = format!(
        r#"
CREATE TABLE documents__biz_type_new (
    id                TEXT PRIMARY KEY,
    direction         TEXT NOT NULL CHECK (direction IN ('receivable','payable','stock')),
    biz_type          TEXT NOT NULL CHECK (biz_type IN ({check})),
    sub_type          TEXT CHECK (sub_type IS NULL OR sub_type IN
                          ('领用出库','采购入库','退货入库','盘亏','盘盈')),
    doc_date          TEXT NOT NULL,
    due_date          TEXT,
    party_code        TEXT NOT NULL DEFAULT '',
    project_code      TEXT NOT NULL DEFAULT '',
    amount_cents      INTEGER NOT NULL,
    adj_cents         INTEGER NOT NULL DEFAULT 0,
    adj_reason        TEXT NOT NULL DEFAULT '',
    invoice_no        TEXT NOT NULL DEFAULT '',
    invoice_date      TEXT,
    ticket_type       TEXT NOT NULL DEFAULT '',
    quantity          REAL,
    unit              TEXT NOT NULL DEFAULT '',
    material_name     TEXT NOT NULL DEFAULT '',
    gl_voucher_no     TEXT NOT NULL DEFAULT '',
    archive_status    TEXT NOT NULL DEFAULT '',
    archive_date      TEXT,
    archive_location  TEXT NOT NULL DEFAULT '',
    voucher_id        INTEGER REFERENCES vouchers(id) ON DELETE SET NULL,
    source_doc_ref    TEXT NOT NULL DEFAULT '',
    note              TEXT NOT NULL DEFAULT '',
    created_at        TEXT NOT NULL,
    updated_at        TEXT NOT NULL{ledger_ddl}
)"#,
        check = biz_type_check_sql(),
    );
    let copy = format!(
        "INSERT INTO documents__biz_type_new
         SELECT id, direction,
                CASE biz_type {case} ELSE biz_type END,
                sub_type, doc_date, due_date, party_code, project_code,
                amount_cents, adj_cents, adj_reason, invoice_no, invoice_date,
                ticket_type, quantity, unit, material_name, gl_voucher_no,
                archive_status, archive_date, archive_location, voucher_id,
                source_doc_ref, note, created_at, updated_at{ledger_copy}
         FROM documents"
    );

    // PRAGMA 不能在事务里改，所以先关外键，再开事务。
    conn.execute_batch("PRAGMA foreign_keys = OFF")?;
    let result = (|| -> Result<()> {
        conn.execute_batch("BEGIN IMMEDIATE")?;
        conn.execute_batch(&ddl)?;
        conn.execute_batch(&copy)?;
        // 先摘掉引用 documents 的视图：`DROP TABLE` + `RENAME` 会让 SQLite 重新解析整个
        // schema，此时 `v_document_status` 还指着已被删掉的表，会报
        // `error in view v_document_status: no such table: main.documents`。
        // 视图随后由 `SCHEMA_SETTLE` / `SCHEMA_AGGREGATE` 按新定义重建（`IF NOT EXISTS`）。
        conn.execute_batch(
            "DROP VIEW IF EXISTS v_station_cash;
             DROP VIEW IF EXISTS v_project_pl;
             DROP VIEW IF EXISTS v_counterparty_arap;
             DROP VIEW IF EXISTS v_document_status;",
        )?;
        conn.execute_batch("DROP TABLE documents")?;
        conn.execute_batch("ALTER TABLE documents__biz_type_new RENAME TO documents")?;
        conn.execute_batch(DOCUMENTS_INDEXES)?;
        Ok(())
    })();
    match result {
        Ok(()) => {
            conn.execute_batch("COMMIT")?;
            let violations: i64 =
                conn.query_row("SELECT COUNT(*) FROM pragma_foreign_key_check", [], |r| {
                    r.get(0)
                })?;
            conn.execute_batch("PRAGMA foreign_keys = ON")?;
            if violations > 0 {
                return Err(crate::CoreError::Invalid(format!(
                    "documents 重建后外键校验失败：{violations} 处不满足（settlements 指向了不存在的单据）"
                )));
            }
            Ok(true)
        }
        Err(e) => {
            let _ = conn.execute_batch("ROLLBACK");
            let _ = conn.execute_batch("PRAGMA foreign_keys = ON");
            Err(e)
        }
    }
}

/// `documents` 的五个索引（与 [`SCHEMA_SETTLE`] 里那组同源；重建表后按原名补回）。
const DOCUMENTS_INDEXES: &str = r#"
CREATE INDEX IF NOT EXISTS idx_documents_date
    ON documents(direction, doc_date);
CREATE INDEX IF NOT EXISTS idx_documents_party
    ON documents(party_code);
CREATE INDEX IF NOT EXISTS idx_documents_project
    ON documents(project_code);
CREATE INDEX IF NOT EXISTS idx_documents_biz_type
    ON documents(biz_type, doc_date);
CREATE UNIQUE INDEX IF NOT EXISTS idx_documents_voucher
    ON documents(voucher_id) WHERE voucher_id IS NOT NULL;
"#;

/// 聚合视图是否还停在 8 值口径（`v_biz_type_role` 行数不对，或 `v_project_pl` 没有
/// `investment_cents`）。`CREATE VIEW IF NOT EXISTS` 不会替换已有定义，所以旧库要靠这个
/// 探测先 DROP 再建；新库视图还不存在时返回 `false`（直接建）。
fn aggregate_views_need_rebuild(conn: &Connection) -> Result<bool> {
    let exists: i64 = conn.query_row(
        "SELECT COUNT(*) FROM sqlite_master WHERE type='view' AND name='v_biz_type_role'",
        [],
        |r| r.get(0),
    )?;
    if exists == 0 {
        return Ok(false);
    }
    let rows: i64 = conn.query_row("SELECT COUNT(*) FROM v_biz_type_role", [], |r| r.get(0))?;
    if rows as usize != BIZ_TYPES.len() {
        return Ok(true);
    }
    let pl_sql: Option<String> = conn
        .query_row(
            "SELECT sql FROM sqlite_master WHERE type='view' AND name='v_project_pl'",
            [],
            |r| r.get(0),
        )
        .optional()?;
    Ok(match pl_sql {
        Some(sql) => !sql.contains("investment_cents"),
        None => true,
    })
}

/// 建 WPS 同步表（事务内；失败回滚，库仍保持 v4）。
fn apply_wps_schema(conn: &Connection) -> Result<()> {
    conn.execute_batch("BEGIN IMMEDIATE")?;
    let result = (|| -> Result<()> {
        conn.execute_batch(SCHEMA_WPS)?;
        conn.execute(
            "INSERT INTO wps_state(key, value) VALUES('schema_version', 'wps-1')
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            [],
        )?;
        Ok(())
    })();
    match result {
        Ok(()) => {
            conn.execute_batch("COMMIT")?;
            Ok(())
        }
        Err(e) => {
            let _ = conn.execute_batch("ROLLBACK");
            Err(e)
        }
    }
}

/// 表是否存在（迁移前快照判断用；`sqlite_master` 对临时表也可见，本函数只用于普通表）。
fn table_exists(conn: &Connection, table: &str) -> Result<bool> {
    let n: i64 = conn.query_row(
        "SELECT COUNT(*) FROM sqlite_master WHERE type='table' AND name=?1",
        [table],
        |r| r.get(0),
    )?;
    Ok(n > 0)
}

/// 是否需要在建 WPS 表前做一次库快照：已有库、有凭证、且还没有 `wps_links`。
pub fn needs_wps_snapshot(conn: &Connection) -> Result<bool> {
    if !table_exists(conn, "vouchers")? || table_exists(conn, "wps_links")? {
        return Ok(false);
    }
    let n: i64 = conn.query_row("SELECT COUNT(*) FROM vouchers", [], |r| r.get(0))?;
    Ok(n > 0)
}

/// 建 WPS 表前把当前库 `VACUUM INTO` 到 `backups/pre-wps-*.db`，保留最近 3 份。
/// 失败返回错误，调用方应中止启动，不允许无备份改库。
pub fn snapshot_before_wps(conn: &Connection, backups: &Path) -> Result<Option<PathBuf>> {
    if !needs_wps_snapshot(conn)? {
        return Ok(None);
    }
    fs::create_dir_all(backups)?;
    let stamp = chrono::Local::now().format("%Y%m%d-%H%M%S-%3f");
    let mut path = backups.join(format!("pre-wps-{stamp}.db"));
    let mut n = 0u32;
    while path.exists() {
        n += 1;
        path = backups.join(format!("pre-wps-{stamp}-{n}.db"));
    }
    conn.execute("VACUUM INTO ?1", params![path.to_string_lossy().as_ref()])?;
    prune_pre_wps_snapshots(backups, 3);
    Ok(Some(path))
}

/// 只保留最近 `keep` 份 `pre-wps-*.db`；删除失败不阻断启动。
fn prune_pre_wps_snapshots(backups: &Path, keep: usize) {
    let Ok(rd) = fs::read_dir(backups) else {
        return;
    };
    let mut files: Vec<PathBuf> = rd
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .filter(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.starts_with("pre-wps-") && n.ends_with(".db"))
        })
        .collect();
    files.sort();
    while files.len() > keep {
        let old = files.remove(0);
        let _ = fs::remove_file(old);
    }
}

/// 列是否存在（`ALTER TABLE ... ADD COLUMN` 不幂等，加列前先查 `PRAGMA table_info`）
fn has_column(conn: &Connection, table: &str, column: &str) -> Result<bool> {
    let mut stmt = conn.prepare(&format!("PRAGMA table_info({table})"))?;
    let mut rows = stmt.query([])?;
    while let Some(r) = rows.next()? {
        if r.get::<_, String>(1)? == column {
            return Ok(true);
        }
    }
    Ok(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn insert_voucher(conn: &Connection, no: &str) {
        conn.execute(
            "INSERT INTO vouchers (voucher_no, voucher_date, description, counterparty,
                amount_cents, status, tags, note, created_at, updated_at)
             VALUES (?1, '2026-11-19', 'WPS 迁移测试', '测试客户', 100, 'draft',
                '[]', '', '2026-11-19T00:00:00Z', '2026-11-19T00:00:00Z')",
            [no],
        )
        .unwrap();
    }

    #[test]
    fn wps_schema_is_idempotent_and_preserves_data() {
        let conn = Connection::open_in_memory().unwrap();
        init(&conn).unwrap();
        insert_voucher(&conn, "MIG-1");

        init(&conn).unwrap();

        let count: i64 = conn
            .query_row("SELECT COUNT(*) FROM vouchers", [], |r| r.get(0))
            .unwrap();
        assert_eq!(count, 1);
        let version: i64 = conn
            .query_row("PRAGMA user_version", [], |r| r.get(0))
            .unwrap();
        assert_eq!(version, 4, "不得 bump SCHEMA_VERSION");
        let schema_version: String = conn
            .query_row(
                "SELECT value FROM wps_state WHERE key='schema_version'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(schema_version, "wps-1");
        assert!(table_exists(&conn, "wps_links").unwrap());
        assert!(table_exists(&conn, "wps_run_changes").unwrap());
        assert!(table_exists(&conn, "counterparties").unwrap());
        assert!(table_exists(&conn, "projects").unwrap());
        conn.execute(
            "INSERT INTO counterparties
             (id, kind, name, short_name, tax_no, contact, remark, status, created_at, updated_at)
             VALUES ('cp-1','customer','凯诗蓝德','','','','','active','t','t')",
            [],
        )
        .unwrap();
        init(&conn).unwrap();
        let cps: i64 = conn
            .query_row("SELECT COUNT(*) FROM counterparties", [], |r| r.get(0))
            .unwrap();
        assert_eq!(cps, 1, "主数据迁移必须幂等，不得清空/重建");
        assert!(!needs_wps_snapshot(&conn).unwrap());
    }

    #[test]
    fn snapshot_created_for_existing_db_without_wps_tables() {
        let dir = tempfile::tempdir().unwrap();
        let db_path = dir.path().join("voucher.db");
        let backups = dir.path().join("backups");
        let conn = Connection::open(&db_path).unwrap();
        conn.execute_batch(SCHEMA_V4).unwrap();
        conn.pragma_update(None, "user_version", 4).unwrap();
        insert_voucher(&conn, "MIG-2");

        assert!(needs_wps_snapshot(&conn).unwrap());
        let snap = snapshot_before_wps(&conn, &backups).unwrap().unwrap();
        assert!(snap.exists());

        let restored = Connection::open(&snap).unwrap();
        let count: i64 = restored
            .query_row("SELECT COUNT(*) FROM vouchers", [], |r| r.get(0))
            .unwrap();
        assert_eq!(count, 1);
        assert!(!table_exists(&restored, "wps_links").unwrap());
    }

    #[test]
    fn snapshot_skipped_for_new_db() {
        let dir = tempfile::tempdir().unwrap();
        let db_path = dir.path().join("voucher.db");
        let backups = dir.path().join("backups");
        let conn = Connection::open(&db_path).unwrap();
        init(&conn).unwrap();
        assert!(snapshot_before_wps(&conn, &backups).unwrap().is_none());
    }
}

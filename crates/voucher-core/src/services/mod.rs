//! 服务层（对应 v4.3 的 `services/` + ocr/pdf/webdav_backup/scheduler 等顶层模块）

use std::sync::atomic::{AtomicU64, Ordering};

/// 服务层本地主键（`doc-…` / `pay-…` / `stl-…`）。
///
/// 单据、收付款、核销三表没有业务码（与 `parties.code` / `projects.code` 不同），
/// 主键只用于关联，不承载业务含义；「纳秒时间戳 + 进程内自增」保证同进程不撞、
/// 跨进程碰撞概率可忽略，且无需额外序列表。
pub(crate) fn new_id(prefix: &str) -> String {
    static ID_SEQ: AtomicU64 = AtomicU64::new(0);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let seq = ID_SEQ.fetch_add(1, Ordering::Relaxed);
    format!("{prefix}-{nanos:x}-{seq:x}")
}

pub mod accounting;
pub mod aggregate;
pub mod album;
pub mod archive_migration;
pub mod attachment_view;
pub mod backup;
pub mod biz;
pub mod crop;
pub mod dashboard;
pub mod dedup;
pub mod doc_kind;
pub mod documents;
pub mod dup_review;
pub mod export;
pub mod imaging;
pub mod ingestion;
pub mod ledger;
pub mod ledger_check;
pub mod links;
pub mod logbook;
pub mod master_data;
pub mod meters;
pub mod naming;
pub mod ocr;
pub mod ocr_check;
pub mod ocr_fields;
pub mod ocr_layout;
pub mod ocr_validate;
pub mod pack;
pub mod parties;
pub mod paste;
pub mod payments;
pub mod pdf;
pub mod period;
pub mod projects;
pub mod query;
pub mod recon;
pub mod reconcile;
pub mod recovery;
pub mod reports;
pub mod restore;
pub mod scheduler;
pub mod search;
pub mod settlements;
pub mod table;
pub mod voucher_mgr;
pub mod wps;
pub mod wps_09;
pub mod wps_create;
pub mod wps_credentials;
pub mod wps_doc_guard;
pub mod wps_index;
pub mod wps_p2;
pub mod wps_pull;
pub mod wps_w2;
// v0.6 文档扫描矫正与增强（5.5 方案，A 步：依赖接入 + 占位）

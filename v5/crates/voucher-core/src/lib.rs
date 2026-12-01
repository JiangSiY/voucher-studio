//! Voucher Studio V5 core: domain types, SQLite schema, derived views.

pub mod db;
pub mod models;
pub mod seed;
pub mod services;

pub use db::{Db, SCHEMA_VERSION};
pub use models::*;

/// Current UTC-ish local timestamp used by the single-user app.
pub fn now() -> String {
    chrono::Local::now().format("%Y-%m-%d %H:%M:%S").to_string()
}

/// Today as `YYYY-MM-DD`.
pub fn today() -> String {
    chrono::Local::now().format("%Y-%m-%d").to_string()
}

/// 业务金额上限：100 亿元（整数分）。防止误输入/导入溢出。
pub const MAX_AMOUNT_CENTS: i64 = 1_000_000_000_000;

/// `YYYY-MM-DD` strict validation.
pub fn validate_date(date: &str) -> bool {
    chrono::NaiveDate::parse_from_str(date, "%Y-%m-%d").is_ok()
}

/// `YYYY-MM` for a date, with a conservative fallback.
pub fn period_of(date: &str) -> String {
    if date.len() >= 7 {
        date[..7].to_string()
    } else {
        today()[..7].to_string()
    }
}

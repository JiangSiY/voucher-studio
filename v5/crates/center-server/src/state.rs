use std::path::PathBuf;
use std::sync::Mutex;

use voucher_core::Db;

pub struct AppState {
    pub db: Mutex<Db>,
    pub _instance_lock: std::fs::File,
    pub data_dir: PathBuf,
    pub web_dir: PathBuf,
    pub auth_required: bool,
    pub cookie_secure: bool,
}

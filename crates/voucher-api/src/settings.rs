//! 设置域命令（历史桌面壳同名命令已随批一退役）。
//!
//! 密钥仍走系统凭据库（macOS Keychain）：服务端在本机跑，钥匙串可用；
//! 这也是「网页版但密钥不出机器」的关键——浏览器永远拿不到 API Key。

use voucher_core::services::naming;
use voucher_core::services::query as qsvc;
use voucher_core::utils::config::{
    AppConfig, SECRET_BACKUP_PASSWORD, SECRET_OCR_API_KEY, SECRET_WEBDAV_PASSWORD,
};
use voucher_core::utils::crypto::SecretStatus;

use crate::{core, ApiError, ApiResult, CoreContext};

pub fn get_config(ctx: &CoreContext) -> AppConfig {
    reconcile_secret_flags(ctx, ctx.config())
}

pub fn save_config(ctx: &CoreContext, config: AppConfig) -> ApiResult<AppConfig> {
    // 先按当前凭据后端纠正 passwordSet，再落盘；避免把 UI 的旧打标写回去。
    let mut config = reconcile_secret_flags(ctx, config);
    let validated =
        naming::NamingEngine::validate(&config.naming.template).map_err(ApiError::from_core)?;
    config.naming.template = validated;
    core(ctx.set_config(config))?;
    Ok(get_config(ctx))
}

/// `webdav.passwordSet` 的唯一真源是当前 `SecretStore`（服务端=文件后端，
/// 桌面/测试=钥匙串/内存）。配置里的字段只作缓存，读取/保存时都重新对一遍。
fn reconcile_secret_flags(ctx: &CoreContext, mut config: AppConfig) -> AppConfig {
    config.backup.webdav.password_set = ctx
        .secrets
        .get(SECRET_WEBDAV_PASSWORD)
        .ok()
        .flatten()
        .is_some_and(|p| !p.trim().is_empty());
    config
}

pub fn validate_naming_template(template: String) -> ApiResult<String> {
    naming::NamingEngine::validate(&template).map_err(ApiError::from_core)
}

pub fn preview_voucher_no(ctx: &CoreContext, date: String) -> ApiResult<String> {
    core(qsvc::next_voucher_no(ctx, &date))
}

pub fn list_secrets(ctx: &CoreContext) -> Vec<SecretStatus> {
    ctx.secrets.inspect()
}

pub fn set_secret(ctx: &CoreContext, alias: String, value: String) -> ApiResult<()> {
    let known = [
        SECRET_OCR_API_KEY,
        SECRET_WEBDAV_PASSWORD,
        SECRET_BACKUP_PASSWORD,
    ];
    if !known.contains(&alias.as_str()) {
        return Err(ApiError::plain("invalid", format!("未知凭据别名: {alias}")));
    }
    core(ctx.secrets.set(&alias, &value))
}

pub fn delete_secret(ctx: &CoreContext, alias: String) -> ApiResult<bool> {
    core(ctx.secrets.delete(&alias))
}

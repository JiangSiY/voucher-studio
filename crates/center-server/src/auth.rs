//! 单用户认证：首次设置密码 → 登录 → 会话 Cookie。
//!
//! 为什么是「单用户 + 密码 + Cookie」而不是 OAuth/JWT：
//! 这是老板一个人的账务系统，部署在 Tailscale 内网，访问者只有他自己与几台设备。
//! 密码登录 + 服务端会话（可一键踢下线）比 JWT 更简单、更好审计；
//! 不引入第三方登录，财务数据不经过任何第三方身份服务。
//!
//! 会话只存 **token 的 sha256**，不存明文：数据库被拷走也换不出可用的 Cookie。
//! 口令哈希用 PBKDF2-HMAC-SHA256（60 万轮）——本机离线可编译的依赖里没有 argon2，
//! 存储格式自描述：`pbkdf2-sha256$600000$<salt>$<hash>`，旧 12 万轮哈希登录后透明升级。

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use hyper::HeaderMap;
use pbkdf2::pbkdf2_hmac;
use rand::RngCore;
use serde::Deserialize;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use voucher_core::{CoreContext, CoreError, Result as CoreResult};

use crate::state::{now_iso, ApiErr, AppState};

pub const COOKIE_NAME: &str = "center_session";
const SESSION_DAYS: i64 = 30;
const PBKDF2_ROUNDS: u32 = 600_000;

/// 同一「IP + 用户名」连续失败多少次后锁定（方案 §7.1#1 / C1-10）。
pub const LOGIN_MAX_FAILURES: u32 = 5;
/// 锁定时长（秒）。5 分钟：够挡住在线暴破，又不至于让本人等到放弃。
pub const LOGIN_LOCK_SECONDS: u64 = 300;
/// 限速 key 的分隔符；`login_key` 是唯一的拼接入口。
const LOGIN_KEY_SEP: char = '|';

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LoginGate {
    Allowed,
    Locked { remaining_secs: u64 },
}

#[derive(Debug, Default)]
struct LoginAttempt {
    failures: u32,
    locked_until: Option<Instant>,
}

/// 进程内失败计数（单用户单进程；重启清零是已知且可接受的限制）。
#[derive(Debug, Default)]
pub struct LoginGuard {
    attempts: HashMap<String, LoginAttempt>,
}

impl LoginGuard {
    pub fn login_key(ip: &str, username: &str) -> String {
        format!("{ip}{LOGIN_KEY_SEP}{username}")
    }

    pub fn check(&mut self, key: &str, now: Instant) -> LoginGate {
        if let Some(attempt) = self.attempts.get_mut(key) {
            if let Some(until) = attempt.locked_until {
                if now < until {
                    let remaining_secs = (until - now).as_secs().max(1);
                    return LoginGate::Locked { remaining_secs };
                }
                // 锁到期：清零，允许重新尝试
                attempt.locked_until = None;
                attempt.failures = 0;
            }
        }
        LoginGate::Allowed
    }

    /// 记一次失败；返回累计失败次数（达到阈值时同时上锁）。
    pub fn failure(&mut self, key: &str, now: Instant) -> u32 {
        let attempt = self.attempts.entry(key.to_string()).or_default();
        if attempt.locked_until.is_some() {
            return attempt.failures;
        }
        attempt.failures = attempt.failures.saturating_add(1);
        if attempt.failures >= LOGIN_MAX_FAILURES {
            attempt.locked_until = Some(now + Duration::from_secs(LOGIN_LOCK_SECONDS));
        }
        attempt.failures
    }

    /// 登录成功：清零该 key 的失败计数。
    pub fn success(&mut self, key: &str) {
        self.attempts.remove(key);
    }
}

static LOGIN_GUARD: OnceLock<Mutex<LoginGuard>> = OnceLock::new();

fn guard() -> &'static Mutex<LoginGuard> {
    LOGIN_GUARD.get_or_init(|| Mutex::new(LoginGuard::default()))
}

fn locked_error(remaining_secs: u64) -> ApiErr {
    let minutes = remaining_secs.div_ceil(60).max(1);
    ApiErr::new(
        429,
        "rate_limited",
        format!("登录尝试次数过多，已锁定，请在 {minutes} 分钟后重试"),
    )
}

#[derive(Debug)]
pub struct AuthReply {
    pub headers: Vec<(String, String)>,
    pub body: Value,
}

#[derive(Deserialize)]
pub struct PasswordBody {
    pub password: String,
}

fn sha256_hex(data: &[u8]) -> String {
    let mut h = Sha256::new();
    h.update(data);
    format!("{:x}", h.finalize())
}

fn new_token() -> String {
    let mut buf = [0u8; 32];
    rand::thread_rng().fill_bytes(&mut buf);
    buf.iter().map(|b| format!("{b:02x}")).collect()
}

fn hash_password(pw: &str) -> String {
    hash_password_with_rounds(pw, PBKDF2_ROUNDS)
}

/// 指定轮数哈希（测试旧格式 / 未来调参用；生产入口只走 `hash_password`）。
fn hash_password_with_rounds(pw: &str, rounds: u32) -> String {
    let mut salt = [0u8; 16];
    rand::thread_rng().fill_bytes(&mut salt);
    let mut out = [0u8; 32];
    pbkdf2_hmac::<Sha256>(pw.as_bytes(), &salt, rounds, &mut out);
    format!(
        "pbkdf2-sha256${rounds}${}${}",
        salt.iter().map(|b| format!("{b:02x}")).collect::<String>(),
        out.iter().map(|b| format!("{b:02x}")).collect::<String>()
    )
}

/// 旧哈希（120k 轮）在登录成功后需要透明升级到当前轮数。
fn needs_rehash(stored: &str) -> bool {
    stored
        .split('$')
        .nth(1)
        .and_then(|r| r.parse::<u32>().ok())
        .is_some_and(|r| r < PBKDF2_ROUNDS)
}

fn unhex(s: &str) -> Option<Vec<u8>> {
    if !s.len().is_multiple_of(2) {
        return None;
    }
    (0..s.len() / 2)
        .map(|i| u8::from_str_radix(&s[i * 2..i * 2 + 2], 16).ok())
        .collect()
}

fn verify_password(pw: &str, stored: &str) -> bool {
    let parts: Vec<&str> = stored.split('$').collect();
    if parts.len() != 4 || parts[0] != "pbkdf2-sha256" {
        return false;
    }
    let rounds: u32 = match parts[1].parse() {
        Ok(v) => v,
        Err(_) => return false,
    };
    let (salt, want) = match (unhex(parts[2]), unhex(parts[3])) {
        (Some(s), Some(w)) => (s, w),
        _ => return false,
    };
    let mut out = vec![0u8; want.len()];
    pbkdf2_hmac::<Sha256>(pw.as_bytes(), &salt, rounds, &mut out);
    // 定长比较，避免计时侧信道
    let mut diff = 0u8;
    for (a, b) in out.iter().zip(want.iter()) {
        diff |= a ^ b;
    }
    diff == 0
}

fn cookie_value(headers: &HeaderMap, name: &str) -> Option<String> {
    let raw = headers.get(hyper::header::COOKIE)?.to_str().ok()?;
    raw.split(';').find_map(|kv| {
        let (k, v) = kv.trim().split_once('=')?;
        (k == name).then(|| v.to_string())
    })
}

pub fn current_user(ctx: &CoreContext, headers: &HeaderMap) -> Option<i64> {
    let token = cookie_value(headers, COOKIE_NAME)?;
    session_user(ctx, &token)
}

fn has_user(ctx: &CoreContext) -> CoreResult<bool> {
    ctx.db.with_conn(|c| {
        let n: i64 = c.query_row("SELECT COUNT(*) FROM auth_users", [], |r| r.get(0))?;
        Ok(n > 0)
    })
}

fn create_user(ctx: &CoreContext, password: &str) -> CoreResult<i64> {
    let hash = hash_password(password);
    let now = now_iso();
    ctx.db.with_conn(|c| {
        c.execute(
            "INSERT INTO auth_users (username, password_hash, created_at, updated_at)
             VALUES ('owner', ?1, ?2, ?2)",
            rusqlite::params![hash, now],
        )?;
        Ok(c.last_insert_rowid())
    })
}

fn create_session(ctx: &CoreContext, user_id: i64, ua: &str) -> CoreResult<String> {
    let token = new_token();
    let hash = sha256_hex(token.as_bytes());
    let now = chrono::Local::now();
    let expires = now + chrono::Duration::days(SESSION_DAYS);
    let now_s = now.format("%Y-%m-%dT%H:%M:%S%:z").to_string();
    let exp_s = expires.format("%Y-%m-%dT%H:%M:%S%:z").to_string();
    ctx.db.with_conn(|c| {
        c.execute(
            "INSERT INTO auth_sessions (token_hash, user_id, created_at, expires_at, last_seen_at, user_agent)
             VALUES (?1, ?2, ?3, ?4, ?3, ?5)",
            rusqlite::params![hash, user_id, now_s, exp_s, ua],
        )?;
        Ok(())
    })?;
    Ok(token)
}

/// 过期会话清理最多每小时一次（M7：以前每个已认证请求都 DELETE + UPDATE）。
static LAST_CLEANUP: AtomicU64 = AtomicU64::new(0);

fn session_user(ctx: &CoreContext, token: &str) -> Option<i64> {
    let hash = sha256_hex(token.as_bytes());
    let now = now_iso();
    let now_epoch = chrono::Utc::now().timestamp().max(0) as u64;
    let touch_threshold = (chrono::Local::now() - chrono::Duration::minutes(5))
        .format("%Y-%m-%dT%H:%M:%S%:z")
        .to_string();
    ctx.db
        .with_conn(|c| {
            // 过期清理按小时节流；last_seen_at 只在 5 分钟窗口外更新一次。
            if now_epoch.saturating_sub(LAST_CLEANUP.load(Ordering::Relaxed)) >= 3600 {
                LAST_CLEANUP.store(now_epoch, Ordering::Relaxed);
                c.execute(
                    "DELETE FROM auth_sessions WHERE expires_at < ?1",
                    rusqlite::params![now],
                )?;
            }
            let uid: Option<i64> = c
                .query_row(
                    "SELECT user_id FROM auth_sessions WHERE token_hash = ?1 AND expires_at >= ?2",
                    rusqlite::params![hash, now],
                    |r| r.get(0),
                )
                .ok();
            if uid.is_some() {
                c.execute(
                    "UPDATE auth_sessions SET last_seen_at = ?1
                      WHERE token_hash = ?2 AND last_seen_at < ?3",
                    rusqlite::params![now, hash, touch_threshold],
                )?;
            }
            Ok(uid)
        })
        .ok()
        .flatten()
}

fn cookie_header(token: &str, secure: bool) -> String {
    let max_age = SESSION_DAYS * 24 * 3600;
    let mut s = format!("{COOKIE_NAME}={token}; Path=/; HttpOnly; SameSite=Lax; Max-Age={max_age}");
    if secure {
        s.push_str("; Secure");
    }
    s
}

fn user_agent(headers: &HeaderMap) -> String {
    headers
        .get(hyper::header::USER_AGENT)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .chars()
        .take(200)
        .collect()
}

/// 启动时若配置了 `CENTER_PASSWORD` 且库里还没有用户，就直接建号（无头部署用）
pub fn bootstrap_password(ctx: &CoreContext, password: &str) -> CoreResult<()> {
    if has_user(ctx)? {
        return Ok(());
    }
    if password.trim().len() < 8 {
        return Err(CoreError::Invalid("CENTER_PASSWORD 至少 8 位".into()));
    }
    create_user(ctx, password)?;
    log::info!("首次启动：已按 CENTER_PASSWORD 创建访问账号 owner");
    Ok(())
}

// ---------- 路由（同步实现，由 http 层 spawn_blocking 调用） ----------

pub fn status(ctx: &CoreContext, headers: &HeaderMap) -> Value {
    let needs_setup = has_user(ctx).map(|exists| !exists).unwrap_or(true);
    let logged_in = current_user(ctx, headers).is_some();
    json!({ "needsSetup": needs_setup, "loggedIn": logged_in })
}

pub fn setup(
    st: &Arc<AppState>,
    headers: &HeaderMap,
    body: &PasswordBody,
) -> Result<AuthReply, ApiErr> {
    if body.password.trim().len() < 8 {
        return Err(ApiErr::bad_request("invalid", "密码至少 8 位"));
    }
    if has_user(&st.ctx).map_err(|e| ApiErr::internal(e.to_string()))? {
        return Err(ApiErr::bad_request("invalid", "已经设置过密码，请直接登录"));
    }
    let uid = create_user(&st.ctx, &body.password)
        .map_err(|e| ApiErr::bad_request("setup_failed", e.to_string()))?;
    let token = create_session(&st.ctx, uid, &user_agent(headers))
        .map_err(|e| ApiErr::internal(e.to_string()))?;
    Ok(AuthReply {
        headers: vec![("set-cookie".into(), cookie_header(&token, st.cookie_secure))],
        body: json!({ "ok": true }),
    })
}

pub fn login(
    st: &Arc<AppState>,
    headers: &HeaderMap,
    body: &PasswordBody,
    ip: &str,
) -> Result<AuthReply, ApiErr> {
    let key = LoginGuard::login_key(ip, "owner");
    {
        let mut g = guard().lock().unwrap_or_else(|e| e.into_inner());
        if let LoginGate::Locked { remaining_secs } = g.check(&key, Instant::now()) {
            return Err(locked_error(remaining_secs));
        }
    }

    let row: Option<(i64, String)> = st
        .ctx
        .db
        .with_conn(|c| {
            Ok(c.query_row(
                "SELECT id, password_hash FROM auth_users WHERE username = 'owner'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .ok())
        })
        .map_err(|e| ApiErr::internal(e.to_string()))?;
    let Some((uid, hash)) = row else {
        return Err(ApiErr::unauthorized("还没有设置访问密码"));
    };
    if !verify_password(&body.password, &hash) {
        let failures = {
            let mut g = guard().lock().unwrap_or_else(|e| e.into_inner());
            g.failure(&key, Instant::now())
        };
        log::warn!(
            "登录失败：ip={ip} 连续失败={failures} 锁定={}",
            failures >= LOGIN_MAX_FAILURES
        );
        if failures >= LOGIN_MAX_FAILURES {
            return Err(ApiErr::unauthorized(format!(
                "密码不正确，登录尝试次数已达上限，已锁定 {} 分钟",
                LOGIN_LOCK_SECONDS / 60
            )));
        }
        return Err(ApiErr::unauthorized(format!(
            "密码不正确，还可尝试 {} 次",
            LOGIN_MAX_FAILURES - failures
        )));
    }
    {
        let mut g = guard().lock().unwrap_or_else(|e| e.into_inner());
        g.success(&key);
    }
    // M18：旧 120k 哈希验证通过后透明升级；失败只告警，不阻断本次登录。
    if needs_rehash(&hash) {
        let upgraded = hash_password(&body.password);
        if let Err(e) = st.ctx.db.with_conn(|c| {
            c.execute(
                "UPDATE auth_users SET password_hash = ?1, updated_at = datetime('now')
                  WHERE id = ?2",
                rusqlite::params![upgraded, uid],
            )?;
            Ok(())
        }) {
            log::warn!("旧密码哈希透明升级失败（本次登录不受影响）：{e}");
        }
    }
    let token = create_session(&st.ctx, uid, &user_agent(headers))
        .map_err(|e| ApiErr::internal(e.to_string()))?;
    Ok(AuthReply {
        headers: vec![("set-cookie".into(), cookie_header(&token, st.cookie_secure))],
        body: json!({ "ok": true }),
    })
}

pub fn logout(st: &Arc<AppState>, headers: &HeaderMap) -> AuthReply {
    if let Some(token) = cookie_value(headers, COOKIE_NAME) {
        let hash = sha256_hex(token.as_bytes());
        let _ = st.ctx.db.with_conn(|c| {
            c.execute(
                "DELETE FROM auth_sessions WHERE token_hash = ?1",
                rusqlite::params![hash],
            )?;
            Ok(())
        });
    }
    AuthReply {
        headers: vec![(
            "set-cookie".into(),
            format!("{COOKIE_NAME}=; Path=/; HttpOnly; SameSite=Lax; Max-Age=0"),
        )],
        body: json!({ "ok": true }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "center-auth-{tag}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        std::fs::create_dir_all(&dir).expect("create temp dir");
        dir
    }

    fn test_state(tag: &str, password: &str) -> (PathBuf, Arc<AppState>) {
        let dir = temp_dir(tag);
        let ctx = CoreContext::init(Some(dir.clone())).expect("init ctx");
        create_user(&ctx, password).expect("create user");
        let st = Arc::new(AppState {
            ctx: Arc::new(ctx),
            web_dir: dir.clone(),
            cookie_secure: false,
            events: crate::events::new_channel(),
        });
        (dir, st)
    }

    #[test]
    fn login_key_is_ip_and_username() {
        assert_eq!(LoginGuard::login_key("1.2.3.4", "owner"), "1.2.3.4|owner");
        assert_ne!(
            LoginGuard::login_key("1.2.3.4", "owner"),
            LoginGuard::login_key("1.2.3.5", "owner")
        );
    }

    #[test]
    fn guard_locks_after_five_failures() {
        let mut g = LoginGuard::default();
        let now = Instant::now();
        for expected in 1..=4 {
            assert_eq!(g.failure("k", now), expected);
            assert_eq!(g.check("k", now), LoginGate::Allowed);
        }
        assert_eq!(g.failure("k", now), LOGIN_MAX_FAILURES);
        match g.check("k", now) {
            LoginGate::Locked { remaining_secs } => {
                assert!(remaining_secs > 0 && remaining_secs <= LOGIN_LOCK_SECONDS);
            }
            LoginGate::Allowed => panic!("第 5 次失败后必须锁定"),
        }
    }

    #[test]
    fn success_clears_counter() {
        let mut g = LoginGuard::default();
        let now = Instant::now();
        for _ in 0..4 {
            g.failure("k", now);
        }
        g.success("k");
        assert_eq!(g.check("k", now), LoginGate::Allowed);
        assert_eq!(g.failure("k", now), 1, "成功后计数必须清零");
    }

    #[test]
    fn lock_expires_after_window() {
        let mut g = LoginGuard::default();
        let now = Instant::now();
        for _ in 0..LOGIN_MAX_FAILURES {
            g.failure("k", now);
        }
        assert!(matches!(g.check("k", now), LoginGate::Locked { .. }));
        let later = now + Duration::from_secs(LOGIN_LOCK_SECONDS + 1);
        assert_eq!(g.check("k", later), LoginGate::Allowed);
        assert_eq!(g.failure("k", later), 1, "锁过期后从 1 重新计");
    }

    #[test]
    fn different_keys_do_not_share_counter() {
        let mut g = LoginGuard::default();
        let now = Instant::now();
        for _ in 0..LOGIN_MAX_FAILURES {
            g.failure("a", now);
        }
        assert!(matches!(g.check("a", now), LoginGate::Locked { .. }));
        assert_eq!(g.check("b", now), LoginGate::Allowed);
    }

    #[test]
    fn full_login_rejects_correct_password_while_locked() {
        let (dir, st) = test_state("locked", "correct-password");
        let headers = HeaderMap::new();
        let ip = "203.0.113.10";
        for _ in 0..LOGIN_MAX_FAILURES {
            let err = login(
                &st,
                &headers,
                &PasswordBody {
                    password: "wrong-password".into(),
                },
                ip,
            )
            .expect_err("错误密码必须失败");
            assert_eq!(err.status, 401);
        }
        let err = login(
            &st,
            &headers,
            &PasswordBody {
                password: "correct-password".into(),
            },
            ip,
        )
        .expect_err("锁定期内即使密码正确也必须拒绝");
        assert_eq!(err.status, 429);
        assert_eq!(err.code, "rate_limited");
        assert!(err.message.contains("锁定"), "提示要明确：{}", err.message);
        drop(st);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn full_login_success_resets_failures() {
        let (dir, st) = test_state("reset", "correct-password");
        let headers = HeaderMap::new();
        let ip = "203.0.113.11";
        let wrong = |st: &Arc<AppState>, headers: &HeaderMap| {
            login(
                st,
                headers,
                &PasswordBody {
                    password: "wrong-password".into(),
                },
                ip,
            )
        };
        for _ in 0..4 {
            assert!(wrong(&st, &headers).is_err());
        }
        assert!(login(
            &st,
            &headers,
            &PasswordBody {
                password: "correct-password".into()
            },
            ip
        )
        .is_ok());
        for _ in 0..4 {
            assert!(wrong(&st, &headers).is_err());
        }
        assert!(
            login(
                &st,
                &headers,
                &PasswordBody {
                    password: "correct-password".into()
                },
                ip
            )
            .is_ok(),
            "成功登录必须清零失败计数"
        );
        drop(st);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// M7：同一会话短时间内重复请求不得每次写 `last_seen_at`；
    /// 超过 5 分钟阈值才更新一次。
    #[test]
    fn session_user_throttles_last_seen_updates() {
        let (dir, st) = test_state("session-touch", "correct-password");
        let uid: i64 = st
            .ctx
            .db
            .with_conn(|c| {
                Ok(c.query_row(
                    "SELECT id FROM auth_users WHERE username = 'owner'",
                    [],
                    |r| r.get(0),
                )?)
            })
            .unwrap();
        let token = create_session(&st.ctx, uid, "test-ua").expect("create session");
        assert_eq!(session_user(&st.ctx, &token), Some(uid));
        let first: String = st
            .ctx
            .db
            .with_conn(|c| {
                Ok(c.query_row(
                    "SELECT last_seen_at FROM auth_sessions WHERE token_hash = ?1",
                    rusqlite::params![sha256_hex(token.as_bytes())],
                    |r| r.get(0),
                )?)
            })
            .unwrap();
        std::thread::sleep(std::time::Duration::from_millis(1100));
        assert_eq!(session_user(&st.ctx, &token), Some(uid));
        let second: String = st
            .ctx
            .db
            .with_conn(|c| {
                Ok(c.query_row(
                    "SELECT last_seen_at FROM auth_sessions WHERE token_hash = ?1",
                    rusqlite::params![sha256_hex(token.as_bytes())],
                    |r| r.get(0),
                )?)
            })
            .unwrap();
        assert_eq!(first, second, "5 分钟内重复请求不应再写 last_seen_at");

        st.ctx
            .db
            .with_conn(|c| {
                c.execute(
                    "UPDATE auth_sessions SET last_seen_at = '2000-01-01T00:00:00+08:00'
                      WHERE token_hash = ?1",
                    rusqlite::params![sha256_hex(token.as_bytes())],
                )?;
                Ok(())
            })
            .unwrap();
        assert_eq!(session_user(&st.ctx, &token), Some(uid));
        let third: String = st
            .ctx
            .db
            .with_conn(|c| {
                Ok(c.query_row(
                    "SELECT last_seen_at FROM auth_sessions WHERE token_hash = ?1",
                    rusqlite::params![sha256_hex(token.as_bytes())],
                    |r| r.get(0),
                )?)
            })
            .unwrap();
        assert_ne!(third, "2000-01-01T00:00:00+08:00", "超过阈值应更新一次");

        drop(st);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// M18：旧 120k 哈希仍可验证；登录成功后必须透明升级到 600k。
    #[test]
    fn login_rehashes_old_120k_password_hash() {
        const OLD_ROUNDS: u32 = 120_000;
        const NEW_ROUNDS: u32 = 600_000;
        assert!(hash_password("x").starts_with(&format!("pbkdf2-sha256${NEW_ROUNDS}$")));
        let old = hash_password_with_rounds("correct-password", OLD_ROUNDS);
        assert!(verify_password("correct-password", &old));
        assert!(needs_rehash(&old));
        assert!(!needs_rehash(&hash_password("x")));

        let (dir, st) = test_state("rehash", "correct-password");
        st.ctx
            .db
            .with_conn(|c| {
                c.execute(
                    "UPDATE auth_users SET password_hash = ?1 WHERE username = 'owner'",
                    rusqlite::params![old],
                )?;
                Ok(())
            })
            .unwrap();
        let headers = HeaderMap::new();
        login(
            &st,
            &headers,
            &PasswordBody {
                password: "correct-password".into(),
            },
            "10.0.0.99",
        )
        .expect("旧哈希应能登录");
        let stored: String = st
            .ctx
            .db
            .with_conn(|c| {
                Ok(c.query_row(
                    "SELECT password_hash FROM auth_users WHERE username = 'owner'",
                    [],
                    |r| r.get(0),
                )?)
            })
            .unwrap();
        assert!(
            stored.starts_with(&format!("pbkdf2-sha256${NEW_ROUNDS}$")),
            "登录后应升级到 {NEW_ROUNDS} 轮，实际：{stored}"
        );
        drop(st);
        let _ = std::fs::remove_dir_all(&dir);
    }
}

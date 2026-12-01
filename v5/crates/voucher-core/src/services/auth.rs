use pbkdf2::pbkdf2_hmac;
use rand::RngCore;
use rusqlite::{params, Connection, OptionalExtension};
use sha2::Sha256;

use crate::models::{CoreError, Result};
use crate::now;

const ITERATIONS: u32 = 600_000;

#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AuthStatus {
    pub needs_setup: bool,
    pub authenticated: bool,
}

pub fn status(conn: &Connection, session_id: Option<&str>) -> Result<AuthStatus> {
    let users: i64 = conn.query_row("SELECT COUNT(*) FROM auth_users", [], |row| row.get(0))?;
    Ok(AuthStatus {
        needs_setup: users == 0,
        authenticated: session_id
            .map(|id| validate(conn, id).unwrap_or(false))
            .unwrap_or(false),
    })
}

pub fn setup(conn: &Connection, password: &str) -> Result<String> {
    if password.chars().count() < 8 {
        return Err(CoreError::Validation(
            "password must be at least 8 characters".into(),
        ));
    }
    let users: i64 = conn.query_row("SELECT COUNT(*) FROM auth_users", [], |row| row.get(0))?;
    if users > 0 {
        return Err(CoreError::Conflict("setup already completed".into()));
    }
    let hash = hash_password(password);
    conn.execute(
        "INSERT INTO auth_users(username, password_hash, created_at) VALUES ('owner', ?1, ?2)",
        params![hash, now()],
    )?;
    create_session(conn)
}

const MAX_FAILED: i64 = 5;
const LOCK_SECS: i64 = 300;

fn config_get(conn: &Connection, key: &str) -> Option<String> {
    conn.query_row(
        "SELECT value FROM config WHERE key = ?1",
        params![key],
        |row| row.get::<_, String>(0),
    )
    .ok()
}

fn config_set(conn: &Connection, key: &str, value: &str) -> Result<()> {
    conn.execute(
        "INSERT INTO config(key, value, updated_at) VALUES (?1, ?2, ?3)
         ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at = excluded.updated_at",
        params![key, value, now()],
    )?;
    Ok(())
}

fn clear_lockout(conn: &Connection) -> Result<()> {
    conn.execute(
        "DELETE FROM config WHERE key IN ('auth_failed_attempts', 'auth_locked_until')",
        [],
    )?;
    Ok(())
}

fn lock_remaining(conn: &Connection) -> Option<i64> {
    let until = config_get(conn, "auth_locked_until")?;
    let until = chrono::NaiveDateTime::parse_from_str(&until, "%Y-%m-%d %H:%M:%S").ok()?;
    let seconds = (until - chrono::Local::now().naive_local()).num_seconds();
    (seconds > 0).then_some(seconds)
}

fn record_failure(conn: &Connection) -> Result<()> {
    let attempts = config_get(conn, "auth_failed_attempts")
        .and_then(|value| value.parse::<i64>().ok())
        .unwrap_or(0)
        + 1;
    if attempts >= MAX_FAILED {
        let until = (chrono::Local::now() + chrono::Duration::seconds(LOCK_SECS))
            .format("%Y-%m-%d %H:%M:%S")
            .to_string();
        config_set(conn, "auth_locked_until", &until)?;
        conn.execute("DELETE FROM config WHERE key = 'auth_failed_attempts'", [])?;
    } else {
        config_set(conn, "auth_failed_attempts", &attempts.to_string())?;
    }
    Ok(())
}

pub fn login(conn: &Connection, password: &str) -> Result<String> {
    if let Some(seconds) = lock_remaining(conn) {
        let minutes = (seconds + 59) / 60;
        return Err(CoreError::Conflict(format!(
            "too many failed attempts; try again in {minutes} min"
        )));
    }
    if config_get(conn, "auth_locked_until").is_some() {
        clear_lockout(conn)?;
    }
    let hash: Option<String> = conn
        .query_row(
            "SELECT password_hash FROM auth_users WHERE username = 'owner'",
            [],
            |row| row.get(0),
        )
        .optional()?;
    let Some(hash) = hash else {
        return Err(CoreError::Conflict("setup is required".into()));
    };
    if !verify_password(password, &hash) {
        record_failure(conn)?;
        return Err(CoreError::Conflict("invalid password".into()));
    }
    clear_lockout(conn)?;
    if hash
        .split('$')
        .nth(1)
        .and_then(|value| value.parse::<u32>().ok())
        .is_some_and(|iterations| iterations < ITERATIONS)
    {
        let upgraded = hash_password(password);
        conn.execute(
            "UPDATE auth_users SET password_hash = ?1 WHERE username = 'owner'",
            params![upgraded],
        )?;
    }
    create_session(conn)
}

pub fn change_password(conn: &Connection, current: &str, next: &str) -> Result<()> {
    if next.chars().count() < 8 {
        return Err(CoreError::Validation(
            "password must be at least 8 characters".into(),
        ));
    }
    let hash: String = conn
        .query_row(
            "SELECT password_hash FROM auth_users WHERE username = 'owner'",
            [],
            |row| row.get(0),
        )
        .map_err(|_| CoreError::NotFound("owner".into()))?;
    if !verify_password(current, &hash) {
        return Err(CoreError::Conflict("invalid password".into()));
    }
    let upgraded = hash_password(next);
    conn.execute(
        "UPDATE auth_users SET password_hash = ?1 WHERE username = 'owner'",
        params![upgraded],
    )?;
    conn.execute("DELETE FROM auth_sessions", [])?;
    clear_lockout(conn)?;
    Ok(())
}

pub fn logout(conn: &Connection, session_id: &str) -> Result<()> {
    conn.execute(
        "DELETE FROM auth_sessions WHERE session_id = ?1",
        params![session_id],
    )?;
    Ok(())
}

pub fn validate(conn: &Connection, session_id: &str) -> Result<bool> {
    let found: Option<i64> = conn
        .query_row(
            "SELECT 1 FROM auth_sessions WHERE session_id = ?1 AND expires_at > ?2",
            params![session_id, now()],
            |row| row.get(0),
        )
        .optional()?;
    if found.is_some() {
        conn.execute(
            "UPDATE auth_sessions SET last_seen_at = ?1 WHERE session_id = ?2",
            params![now(), session_id],
        )?;
        Ok(true)
    } else {
        Ok(false)
    }
}

fn create_session(conn: &Connection) -> Result<String> {
    let user_id: i64 = conn.query_row(
        "SELECT user_id FROM auth_users WHERE username = 'owner'",
        [],
        |row| row.get(0),
    )?;
    let mut bytes = [0u8; 32];
    rand::thread_rng().fill_bytes(&mut bytes);
    let session_id = hex(&bytes);
    let created = now();
    let expires = (chrono::Local::now() + chrono::Duration::days(30))
        .format("%Y-%m-%d %H:%M:%S")
        .to_string();
    conn.execute(
        "INSERT INTO auth_sessions(session_id, user_id, created_at, expires_at, last_seen_at)
         VALUES (?1, ?2, ?3, ?4, ?3)",
        params![session_id, user_id, created, expires],
    )?;
    Ok(session_id)
}

pub fn hash_password(password: &str) -> String {
    let mut salt = [0u8; 16];
    rand::thread_rng().fill_bytes(&mut salt);
    let mut out = [0u8; 32];
    pbkdf2_hmac::<Sha256>(password.as_bytes(), &salt, ITERATIONS, &mut out);
    format!("pbkdf2${}${}${}", ITERATIONS, hex(&salt), hex(&out))
}

pub fn verify_password(password: &str, stored: &str) -> bool {
    let mut parts = stored.split('$');
    if parts.next() != Some("pbkdf2") {
        return false;
    }
    let iterations: u32 = match parts.next().and_then(|s| s.parse().ok()) {
        Some(v) => v,
        None => return false,
    };
    let salt = match parts.next().and_then(decode_hex) {
        Some(v) => v,
        None => return false,
    };
    let expected = match parts.next().and_then(decode_hex) {
        Some(v) => v,
        None => return false,
    };
    let mut out = vec![0u8; expected.len()];
    pbkdf2_hmac::<Sha256>(password.as_bytes(), &salt, iterations, &mut out);
    constant_time_eq(&out, &expected)
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn decode_hex(value: &str) -> Option<Vec<u8>> {
    if !value.len().is_multiple_of(2) {
        return None;
    }
    (0..value.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&value[i..i + 2], 16).ok())
        .collect()
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (x, y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

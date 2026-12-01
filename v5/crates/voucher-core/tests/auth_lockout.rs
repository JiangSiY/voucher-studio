use pbkdf2::pbkdf2_hmac;
use sha2::Sha256;
use voucher_core::services::auth;
use voucher_core::Db;

fn weak_hash(password: &str) -> String {
    let salt = [7u8; 16];
    let mut out = [0u8; 32];
    pbkdf2_hmac::<Sha256>(password.as_bytes(), &salt, 1, &mut out);
    let hex = |bytes: &[u8]| bytes.iter().map(|b| format!("{b:02x}")).collect::<String>();
    format!("pbkdf2$1${}${}", hex(&salt), hex(&out))
}

fn seed_user(db: &Db, password: &str) {
    db.conn()
        .execute(
            "INSERT INTO auth_users(username, password_hash, created_at) VALUES ('owner', ?1, '2026-01-01 00:00:00')",
            [weak_hash(password)],
        )
        .unwrap();
}

#[test]
fn login_locks_after_five_failures_and_unlocks_on_success() {
    let db = Db::open_memory().unwrap();
    seed_user(&db, "password123");
    for _ in 0..4 {
        assert!(auth::login(db.conn(), "wrong").is_err());
    }
    assert!(
        auth::login(db.conn(), "password123").is_ok(),
        "success resets counter"
    );

    for _ in 0..5 {
        assert!(auth::login(db.conn(), "wrong").is_err());
    }
    let error = auth::login(db.conn(), "password123").unwrap_err();
    assert!(
        error.to_string().contains("too many failed attempts"),
        "{error}"
    );

    db.conn()
        .execute(
            "UPDATE config SET value = '2000-01-01 00:00:00' WHERE key = 'auth_locked_until'",
            [],
        )
        .unwrap();
    let error = auth::login(db.conn(), "wrong").unwrap_err();
    assert!(error.to_string().contains("invalid password"), "{error}");
    let locked: i64 = db
        .conn()
        .query_row(
            "SELECT COUNT(*) FROM config WHERE key = 'auth_locked_until'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(locked, 0);
}

use voucher_core::db::apply_migrations;
use voucher_core::Db;

#[test]
fn migrations_apply_in_order_and_bump_user_version() {
    let db = Db::open_memory().unwrap();
    let migrations = [
        (6, "CREATE TABLE migration_probe_a(x INTEGER);"),
        (7, "CREATE TABLE migration_probe_b(y INTEGER);"),
    ];
    apply_migrations(db.conn(), 5, 7, &migrations).unwrap();

    let version: i64 = db
        .conn()
        .query_row("PRAGMA user_version", [], |row| row.get(0))
        .unwrap();
    assert_eq!(version, 7);
    let count: i64 = db
        .conn()
        .query_row(
            "SELECT COUNT(*) FROM sqlite_master WHERE type='table' AND name LIKE 'migration_probe_%'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(count, 2);
}

#[test]
fn missing_migration_is_rejected() {
    let db = Db::open_memory().unwrap();
    let error = apply_migrations(
        db.conn(),
        5,
        7,
        &[(6, "CREATE TABLE migration_probe_a(x INTEGER);")],
    )
    .unwrap_err();
    assert!(format!("{error}").contains("old schema"), "{error}");
}

#[test]
fn failed_migration_rolls_back_and_keeps_old_version() {
    let db = Db::open_memory().unwrap();
    let migrations = [(
        6,
        "CREATE TABLE migration_probe_a(x INTEGER); INSERT INTO no_such_table VALUES (1);",
    )];
    assert!(apply_migrations(db.conn(), 5, 6, &migrations).is_err());
    let version: i64 = db
        .conn()
        .query_row("PRAGMA user_version", [], |row| row.get(0))
        .unwrap();
    assert_eq!(version, 5);
    let exists: i64 = db
        .conn()
        .query_row(
            "SELECT COUNT(*) FROM sqlite_master WHERE type='table' AND name='migration_probe_a'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(exists, 0);
}

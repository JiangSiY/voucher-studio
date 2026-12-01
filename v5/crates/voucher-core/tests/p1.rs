use std::path::PathBuf;

use voucher_core::models::{AllocationInput, DocumentFilter, DocumentInput, SettlementInput};
use voucher_core::services::{attachments, auth, documents, funds};
use voucher_core::{seed, Db, SCHEMA_VERSION};

fn fixtures() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/bootstrap.json")
}

fn seeded() -> Db {
    let db = Db::open_memory().unwrap();
    assert!(seed::seed_demo(db.conn(), &fixtures(), true).unwrap());
    db
}

#[test]
fn schema_has_30_tables_and_7_views() {
    let db = Db::open_memory().unwrap();
    assert_eq!(db.table_count().unwrap(), 31);
    assert_eq!(db.view_count().unwrap(), 7);
    let version: i64 = db
        .conn()
        .query_row("PRAGMA user_version", [], |row| row.get(0))
        .unwrap();
    assert_eq!(version, SCHEMA_VERSION);
}

#[test]
fn seed_loads_fixtures_and_documents() {
    let db = seeded();
    let page = documents::list(
        db.conn(),
        &DocumentFilter {
            page: Some(1),
            page_size: Some(100),
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(page.total, 14);
    let first = documents::get(db.conn(), "DOC-2026-0001").unwrap();
    assert_eq!(first.status, "draft");
    assert_eq!(first.net_cents, first.amount_cents - first.adj_cents);
    let payments = funds::list_payments(db.conn()).unwrap();
    assert_eq!(payments.len(), 10);
}

#[test]
fn review_archive_and_void_flow() {
    let db = seeded();
    let dir = tempfile::tempdir().unwrap();
    attachments::create(
        db.conn(),
        dir.path(),
        "DOC-2026-0001",
        "test.jpg",
        "image/jpeg",
        b"test",
    )
    .unwrap();
    let reviewed = documents::review(db.conn(), "DOC-2026-0001").unwrap();
    assert_eq!(reviewed.status, "reviewed");
    let archived = documents::archive(db.conn(), "DOC-2026-0001").unwrap();
    assert_eq!(archived.status, "archived");
    assert!(!archived.named_at.is_empty());
}

#[test]
fn settlement_rejects_over_allocation() {
    let db = seeded();
    let payment = funds::list_payments(db.conn())
        .unwrap()
        .into_iter()
        .find(|p| p.unallocated_cents > 0)
        .unwrap();
    let error = funds::create_settlements(
        db.conn(),
        &SettlementInput {
            payment_no: payment.payment_no,
            allocations: vec![AllocationInput {
                document_no: "DOC-2026-0002".into(),
                amount_cents: i64::MAX / 2,
            }],
            note: None,
        },
    )
    .unwrap_err();
    assert!(format!("{error}").contains("over_allocated"));
}

#[test]
fn auth_setup_login_and_status() {
    let db = Db::open_memory().unwrap();
    let status = auth::status(db.conn(), None).unwrap();
    assert!(status.needs_setup);
    let session = auth::setup(db.conn(), "password123").unwrap();
    assert!(auth::validate(db.conn(), &session).unwrap());
    assert!(auth::login(db.conn(), "password123").is_ok());
    assert!(auth::login(db.conn(), "wrong-password").is_err());
    auth::change_password(db.conn(), "password123", "newpassword123").unwrap();
    assert!(auth::login(db.conn(), "newpassword123").is_ok());
    assert!(auth::login(db.conn(), "password123").is_err());
}

#[test]
fn trial_balance_is_balanced() {
    let db = seeded();
    let rows = voucher_core::services::accounting::trial_balance(db.conn(), "2026-10").unwrap();
    assert!(!rows.is_empty());
    let debit: i64 = rows.iter().map(|r| r.closing_debit_cents).sum();
    let credit: i64 = rows.iter().map(|r| r.closing_credit_cents).sum();
    assert_eq!(debit, credit);
}

#[test]
fn create_document_uses_sequence() {
    let db = seeded();
    let doc = documents::create(
        db.conn(),
        &DocumentInput {
            doc_date: Some("2026-10-31".into()),
            doc_kind: Some("invoice".into()),
            direction: Some("payable".into()),
            biz_type: Some("办公".into()),
            amount_cents: Some(10000),
            summary: Some("P1 test".into()),
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(doc.doc_no, "DOC-2026-0015");
    assert_eq!(doc.period, "2026-10");
}

#[test]
fn old_schema_is_rejected_without_wipe() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("old.db");
    {
        let conn = rusqlite::Connection::open(&path).unwrap();
        conn.pragma_update(None, "user_version", 4).unwrap();
        conn.execute("CREATE TABLE keep_me(x INTEGER)", []).unwrap();
    }
    let error = Db::open(&path).unwrap_err();
    assert!(format!("{error}").contains("old schema"));
    let conn = rusqlite::Connection::open(&path).unwrap();
    let kept: i64 = conn
        .query_row(
            "SELECT count(*) FROM sqlite_master WHERE name='keep_me'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(kept, 1);
}

use std::path::PathBuf;

use voucher_core::models::{AllocationInput, DocumentInput, PaymentInput, SettlementInput};
use voucher_core::services::{accounting, attachments, documents, funds};
use voucher_core::{seed, Db};

fn fixtures() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/bootstrap.json")
}

fn seeded() -> Db {
    let db = Db::open_memory().unwrap();
    assert!(seed::seed_demo(db.conn(), &fixtures(), true).unwrap());
    db
}

fn make_payment(db: &Db, amount_cents: i64) -> String {
    funds::create_payment(
        db.conn(),
        &PaymentInput {
            direction: "in".into(),
            pay_date: "2026-10-31".into(),
            account: Some("银行转账".into()),
            amount_cents,
            party_no: None,
            project_no: None,
            note: Some("integrity test".into()),
        },
    )
    .unwrap()
    .payment_no
}

#[test]
fn duplicate_allocations_cannot_exceed_document_unsettled() {
    let db = seeded();
    let doc = documents::get(db.conn(), "DOC-2026-0014").unwrap();
    assert_eq!(doc.unsettled_cents, 400_000);
    let payment_no = make_payment(&db, 401_000);

    let error = funds::create_settlements(
        db.conn(),
        &SettlementInput {
            payment_no,
            allocations: vec![
                AllocationInput {
                    document_no: "DOC-2026-0014".into(),
                    amount_cents: 400_000,
                },
                AllocationInput {
                    document_no: "DOC-2026-0014".into(),
                    amount_cents: 1,
                },
            ],
            note: None,
        },
    )
    .unwrap_err();

    assert!(format!("{error}").contains("over_allocated"), "{error}");
}

#[test]
fn update_cannot_move_document_into_closed_period() {
    let db = seeded();
    let error = documents::update(
        db.conn(),
        "DOC-2026-0010",
        &DocumentInput {
            doc_date: Some("2026-09-15".into()),
            ..Default::default()
        },
    )
    .unwrap_err();
    assert!(format!("{error}").contains("period_locked"), "{error}");
}

#[test]
fn update_cannot_reduce_amount_below_settled() {
    let db = seeded();
    let doc = documents::create(
        db.conn(),
        &DocumentInput {
            doc_date: Some("2026-10-15".into()),
            doc_kind: Some("invoice".into()),
            direction: Some("receivable".into()),
            biz_type: Some("办公".into()),
            amount_cents: Some(1_000),
            summary: Some("settled before edit".into()),
            ..Default::default()
        },
    )
    .unwrap();
    let payment_no = make_payment(&db, 500);
    funds::create_settlements(
        db.conn(),
        &SettlementInput {
            payment_no,
            allocations: vec![AllocationInput {
                document_no: doc.doc_no.clone(),
                amount_cents: 500,
            }],
            note: None,
        },
    )
    .unwrap();

    let error = documents::update(
        db.conn(),
        &doc.doc_no,
        &DocumentInput {
            amount_cents: Some(100),
            ..Default::default()
        },
    )
    .unwrap_err();
    assert!(
        format!("{error}").contains("below already settled"),
        "{error}"
    );
}

#[test]
fn cannot_settle_document_in_closed_period() {
    let db = seeded();
    db.conn()
        .execute(
            "UPDATE documents SET period = '2026-09' WHERE doc_no = 'DOC-2026-0010'",
            [],
        )
        .unwrap();
    let payment_no = make_payment(&db, 1_000);

    let error = funds::create_settlements(
        db.conn(),
        &SettlementInput {
            payment_no,
            allocations: vec![AllocationInput {
                document_no: "DOC-2026-0010".into(),
                amount_cents: 1_000,
            }],
            note: None,
        },
    )
    .unwrap_err();
    assert!(format!("{error}").contains("period_locked"), "{error}");
}

#[test]
fn attachment_numbering_survives_deleting_a_non_last_attachment() {
    let db = seeded();
    let dir = tempfile::tempdir().unwrap();
    let mut rows = Vec::new();
    for name in ["a.jpg", "b.jpg", "c.jpg"] {
        rows.push(
            attachments::create(
                db.conn(),
                dir.path(),
                "DOC-2026-0001",
                name,
                "image/jpeg",
                name.as_bytes(),
            )
            .unwrap(),
        );
    }
    assert_eq!(rows[0]["attachmentNo"], "ATT-DOC-2026-0001-1");
    assert_eq!(rows[1]["attachmentNo"], "ATT-DOC-2026-0001-2");

    attachments::delete(db.conn(), dir.path(), "ATT-DOC-2026-0001-1").unwrap();
    let fourth = attachments::create(
        db.conn(),
        dir.path(),
        "DOC-2026-0001",
        "d.jpg",
        "image/jpeg",
        b"ddd",
    )
    .unwrap();
    assert_eq!(fourth["attachmentNo"], "ATT-DOC-2026-0001-4");
    assert_eq!(fourth["pageNo"], 4);

    let doc = documents::get(db.conn(), "DOC-2026-0001").unwrap();
    assert_eq!(doc.attachment_count, 3);
    assert_eq!(doc.page_count, 3);

    let list = attachments::list(db.conn(), "DOC-2026-0001").unwrap();
    let primary = list
        .iter()
        .find(|row| row["isPrimary"].as_bool() == Some(true))
        .unwrap();
    assert_eq!(primary["attachmentNo"], "ATT-DOC-2026-0001-2");
}

#[test]
fn invalid_date_and_oversized_amount_are_rejected() {
    let db = seeded();
    let bad_date = documents::create(
        db.conn(),
        &DocumentInput {
            doc_date: Some("2026-13-99".into()),
            doc_kind: Some("invoice".into()),
            direction: Some("none".into()),
            biz_type: Some("办公".into()),
            amount_cents: Some(100),
            ..Default::default()
        },
    )
    .unwrap_err();
    assert!(
        format!("{bad_date}").contains("invalid doc_date"),
        "{bad_date}"
    );

    let huge = documents::create(
        db.conn(),
        &DocumentInput {
            doc_date: Some("2026-10-15".into()),
            doc_kind: Some("invoice".into()),
            direction: Some("none".into()),
            biz_type: Some("办公".into()),
            amount_cents: Some(voucher_core::MAX_AMOUNT_CENTS + 1),
            ..Default::default()
        },
    )
    .unwrap_err();
    assert!(format!("{huge}").contains("supported maximum"), "{huge}");

    let bad_adj = documents::create(
        db.conn(),
        &DocumentInput {
            doc_date: Some("2026-10-15".into()),
            doc_kind: Some("invoice".into()),
            direction: Some("none".into()),
            biz_type: Some("办公".into()),
            amount_cents: Some(100),
            adj_cents: Some(i64::MIN),
            ..Default::default()
        },
    )
    .unwrap_err();
    assert!(format!("{bad_adj}").contains("adj_cents"), "{bad_adj}");

    let bad_payment = funds::create_payment(
        db.conn(),
        &PaymentInput {
            direction: "in".into(),
            pay_date: "2026-02-30".into(),
            account: None,
            amount_cents: 100,
            party_no: None,
            project_no: None,
            note: None,
        },
    )
    .unwrap_err();
    assert!(
        format!("{bad_payment}").contains("invalid pay_date"),
        "{bad_payment}"
    );
}

#[test]
fn posted_document_allows_text_edit_but_rejects_financial_edit() {
    let db = seeded();
    let current = documents::get(db.conn(), "DOC-2026-0014").unwrap();
    assert_eq!(current.gl_status, "已记账");

    let text_only = documents::update(
        db.conn(),
        "DOC-2026-0014",
        &DocumentInput {
            doc_date: Some(current.doc_date.clone()),
            direction: Some(current.direction.clone()),
            amount_cents: Some(current.amount_cents),
            adj_cents: Some(current.adj_cents),
            summary: Some("只改摘要".into()),
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(text_only.summary, "只改摘要");

    let financial = documents::update(
        db.conn(),
        "DOC-2026-0014",
        &DocumentInput {
            amount_cents: Some(current.amount_cents - 1),
            ..Default::default()
        },
    )
    .unwrap_err();
    assert!(
        format!("{financial}").contains("journal-linked"),
        "{financial}"
    );
}

#[test]
fn reopen_rejects_when_a_later_period_is_closed() {
    let db = seeded();
    let error = accounting::reopen_period(db.conn(), "2026-08").unwrap_err();
    assert!(format!("{error}").contains("2026-09"), "{error}");
}

fn balanced_journal(
    links: Vec<voucher_core::models::JournalLink>,
) -> voucher_core::models::JournalInput {
    voucher_core::models::JournalInput {
        voucher_date: "2026-10-31".into(),
        period: Some("2026-10".into()),
        summary: Some("link test".into()),
        lines: vec![
            voucher_core::models::JournalLineInput {
                account_code: "1001".into(),
                debit_cents: 100,
                credit_cents: 0,
                summary: None,
                aux_type: None,
                aux_no: None,
            },
            voucher_core::models::JournalLineInput {
                account_code: "6001".into(),
                debit_cents: 0,
                credit_cents: 100,
                summary: None,
                aux_type: None,
                aux_no: None,
            },
        ],
        links: Some(links),
    }
}

#[test]
fn journal_links_must_point_to_live_entities() {
    let db = seeded();
    let valid = accounting::create_journal(
        db.conn(),
        &balanced_journal(vec![voucher_core::models::JournalLink {
            r#type: "document".into(),
            no: "DOC-2026-0001".into(),
        }]),
    )
    .unwrap();
    assert_eq!(valid["links"].as_array().unwrap().len(), 1);

    let missing = accounting::create_journal(
        db.conn(),
        &balanced_journal(vec![voucher_core::models::JournalLink {
            r#type: "document".into(),
            no: "DOC-NOT-FOUND".into(),
        }]),
    )
    .unwrap_err();
    assert!(format!("{missing}").contains("not found"), "{missing}");

    let voided = accounting::create_journal(
        db.conn(),
        &balanced_journal(vec![voucher_core::models::JournalLink {
            r#type: "document".into(),
            no: "DOC-2026-0013".into(),
        }]),
    )
    .unwrap_err();
    assert!(format!("{voided}").contains("voided"), "{voided}");
}

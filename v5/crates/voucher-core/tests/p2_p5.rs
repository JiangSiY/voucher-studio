use std::path::PathBuf;

use voucher_core::models::{
    AllocationInput, JournalInput, JournalLineInput, PartyInput, ProjectInput, SettlementInput,
};
use voucher_core::services::{accounting, attachments, backup, documents, funds, imports, master};
use voucher_core::{seed, Db};

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

#[test]
fn master_seed_loads_74_parties_and_63_projects() {
    let db = Db::open_memory().unwrap();
    let loaded = seed::seed_master(db.conn(), &root().join("fixtures/master.json")).unwrap();
    assert!(loaded);
    let parties = master::list_parties(db.conn()).unwrap();
    let projects = master::list_projects(db.conn()).unwrap();
    assert_eq!(parties.len(), 74);
    assert_eq!(projects.len(), 63);
    let bank = parties.iter().find(|p| p.code == "11-001").unwrap();
    assert!(bank.roles.contains(&"债权人".to_string()));
}

#[test]
fn master_create_and_update() {
    let db = Db::open_memory().unwrap();
    let party = master::create_party(
        db.conn(),
        &PartyInput {
            code: Some("99-100".into()),
            name: Some("测试往来".into()),
            category: Some("其他".into()),
            roles: Some(vec!["客户".into()]),
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(party.party_no, "PTY-99-100");
    let updated = master::update_party(
        db.conn(),
        &party.party_no,
        &PartyInput {
            name: Some("测试往来改".into()),
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(updated.name, "测试往来改");

    let project = master::create_project(
        db.conn(),
        &ProjectInput {
            code: Some("XM-2026-100".into()),
            name: Some("测试项目".into()),
            r#type: Some("项目公司".into()),
            year: Some(2026),
            contract_amount_cents: Some(123400),
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(project.project_no, "PRJ-XM-2026-100");
    assert_eq!(project.contract_amount_cents, 123400);
}

#[test]
fn attachments_are_stored_and_listed() {
    let db = Db::open_memory().unwrap();
    seed::seed_demo(db.conn(), &root().join("fixtures/bootstrap.json"), true).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let row = attachments::create(
        db.conn(),
        dir.path(),
        "DOC-2026-0001",
        "receipt.txt",
        "text/plain",
        b"hello v5",
    )
    .unwrap();
    assert_eq!(row["fileName"], "receipt.txt");
    let list = attachments::list(db.conn(), "DOC-2026-0001").unwrap();
    assert!(list.iter().any(|a| a["fileName"] == "receipt.txt"));
    let (path, _) =
        attachments::file(db.conn(), dir.path(), row["attachmentNo"].as_str().unwrap()).unwrap();
    assert!(path.is_file());
}

#[test]
fn journal_post_updates_trial_balance() {
    let db = Db::open_memory().unwrap();
    seed::seed_demo(db.conn(), &root().join("fixtures/bootstrap.json"), true).unwrap();
    let journal = accounting::create_journal(
        db.conn(),
        &JournalInput {
            voucher_date: "2026-10-31".into(),
            period: Some("2026-10".into()),
            summary: Some("P5 test".into()),
            lines: vec![
                JournalLineInput {
                    account_code: "1001".into(),
                    debit_cents: 1234,
                    credit_cents: 0,
                    summary: None,
                    aux_type: None,
                    aux_no: None,
                },
                JournalLineInput {
                    account_code: "6001".into(),
                    debit_cents: 0,
                    credit_cents: 1234,
                    summary: None,
                    aux_type: None,
                    aux_no: None,
                },
            ],
            links: None,
        },
    )
    .unwrap();
    let no = journal["journalNo"].as_str().unwrap().to_string();
    let posted = accounting::post_journal(db.conn(), &no).unwrap();
    assert_eq!(posted["status"], "posted");
    let rows = accounting::trial_balance(db.conn(), "2026-10").unwrap();
    let debit: i64 = rows.iter().map(|r| r.closing_debit_cents).sum();
    let credit: i64 = rows.iter().map(|r| r.closing_credit_cents).sum();
    assert_eq!(debit, credit);
}

#[test]
fn period_close_rejects_unallocated_payments() {
    let db = Db::open_memory().unwrap();
    seed::seed_demo(db.conn(), &root().join("fixtures/bootstrap.json"), true).unwrap();
    let error = accounting::close_period(db.conn(), "2026-10").unwrap_err();
    assert!(format!("{error}").contains("unallocated payments"));
}

#[test]
fn import_master_batch_and_backup() {
    let db = Db::open_memory().unwrap();
    let result = imports::import_master(
        db.conn(),
        &voucher_core::models::ImportMasterInput {
            parties: Some(vec![PartyInput {
                code: Some("98-001".into()),
                name: Some("导入往来".into()),
                category: Some("其他".into()),
                roles: Some(vec!["供应商".into()]),
                ..Default::default()
            }]),
            projects: None,
            meters: None,
        },
    )
    .unwrap();
    assert_eq!(result.parties, 1);
    assert!(result.errors.is_empty());
    let batch = imports::batch(db.conn(), &result.batch_no).unwrap();
    assert_eq!(batch["totalRows"], 1);

    let dir = tempfile::tempdir().unwrap();
    let backup = backup::create_backup(db.conn(), dir.path()).unwrap();
    assert!(backup["backup"].as_str().is_some());
    let list = backup::list_backups(dir.path()).unwrap();
    assert_eq!(list.len(), 1);
}

#[test]
fn settlement_accepts_partial_allocation() {
    let db = Db::open_memory().unwrap();
    seed::seed_demo(db.conn(), &root().join("fixtures/bootstrap.json"), true).unwrap();
    let payment = funds::list_payments(db.conn())
        .unwrap()
        .into_iter()
        .find(|p| p.unallocated_cents > 0)
        .unwrap();
    let row = funds::create_settlements(
        db.conn(),
        &SettlementInput {
            payment_no: payment.payment_no,
            allocations: vec![AllocationInput {
                document_no: "DOC-2026-0002".into(),
                amount_cents: 100,
            }],
            note: None,
        },
    )
    .unwrap();
    assert_eq!(row[0].amount_cents, 100);
    let doc = documents::get(db.conn(), "DOC-2026-0002").unwrap();
    assert!(doc.settled_cents >= 100);
}

#[test]
fn draft_journal_can_be_updated() {
    let db = Db::open_memory().unwrap();
    seed::seed_demo(db.conn(), &root().join("fixtures/bootstrap.json"), true).unwrap();
    let created = accounting::create_journal(
        db.conn(),
        &JournalInput {
            voucher_date: "2026-10-31".into(),
            period: Some("2026-10".into()),
            summary: Some("before".into()),
            lines: vec![
                JournalLineInput {
                    account_code: "1001".into(),
                    debit_cents: 100,
                    credit_cents: 0,
                    summary: None,
                    aux_type: None,
                    aux_no: None,
                },
                JournalLineInput {
                    account_code: "6001".into(),
                    debit_cents: 0,
                    credit_cents: 100,
                    summary: None,
                    aux_type: None,
                    aux_no: None,
                },
            ],
            links: None,
        },
    )
    .unwrap();
    let no = created["journalNo"].as_str().unwrap().to_string();
    let updated = accounting::update_journal(
        db.conn(),
        &no,
        &JournalInput {
            voucher_date: "2026-10-30".into(),
            period: Some("2026-10".into()),
            summary: Some("after".into()),
            lines: vec![
                JournalLineInput {
                    account_code: "1002".into(),
                    debit_cents: 200,
                    credit_cents: 0,
                    summary: None,
                    aux_type: None,
                    aux_no: None,
                },
                JournalLineInput {
                    account_code: "6001".into(),
                    debit_cents: 0,
                    credit_cents: 200,
                    summary: None,
                    aux_type: None,
                    aux_no: None,
                },
            ],
            links: None,
        },
    )
    .unwrap();
    assert_eq!(updated["summary"], "after");
    assert_eq!(updated["lines"][0]["accountCode"], "1002");
    assert_eq!(updated["lines"][0]["debitCents"], 200);
}

#[test]
fn ocr_failure_keeps_previous_successful_result() {
    let db = Db::open_memory().unwrap();
    seed::seed_demo(db.conn(), &root().join("fixtures/bootstrap.json"), true).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let row = attachments::create(
        db.conn(),
        dir.path(),
        "DOC-2026-0001",
        "receipt.jpg",
        "image/jpeg",
        b"jpeg-bytes",
    )
    .unwrap();
    let no = row["attachmentNo"].as_str().unwrap();
    attachments::mark_ocr_result_meta(
        db.conn(),
        no,
        "done",
        Some(0.9),
        "previous text",
        r#"{"amount":"100.00"}"#,
        Some("2026-12-01 10:00:00"),
        Some("2026-12-01 10:00:05"),
        Some(5000),
        "deepseek-flash",
        "deepseek",
    )
    .unwrap();

    attachments::mark_ocr_failure(
        db.conn(),
        no,
        "network timeout",
        Some("2026-12-01 11:00:00"),
        Some("2026-12-01 11:00:30"),
        Some(30000),
        "deepseek-flash",
        "deepseek",
    )
    .unwrap();

    let after = attachments::get(db.conn(), no).unwrap();
    assert_eq!(after["ocrStatus"], "failed");
    assert_eq!(after["ocrError"], "network timeout");
    assert_eq!(after["ocrText"], "previous text");
    assert_eq!(after["ocrFields"]["amount"], "100.00");
    assert_eq!(after["ocrConfidence"], 0.9);
    assert_eq!(after["ocrDurationMs"], 30000);
}

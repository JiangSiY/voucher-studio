use std::path::PathBuf;

use voucher_core::services::{prints, workbooks};
use voucher_core::{seed, Db};

fn fixtures() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/bootstrap.json")
}

fn seeded() -> Db {
    let db = Db::open_memory().unwrap();
    assert!(seed::seed_demo(db.conn(), &fixtures(), true).unwrap());
    db
}

#[test]
fn monthly_print_contains_documents_journals_and_totals() {
    let db = seeded();
    let html = prints::monthly_print_html(db.conn(), "2026-10").unwrap();
    assert!(html.contains("2026-10"));
    assert!(html.contains("DOC-2026-0014"));
    assert!(html.contains("单据合计"));
    assert!(html.contains("制表人"));
    assert!(html.contains("借贷相等"));
}

#[test]
fn single_document_and_journal_print_are_available() {
    let db = seeded();
    let doc = prints::document_print_html(db.conn(), "DOC-2026-0014").unwrap();
    assert!(doc.contains("DOC-2026-0014"));
    assert!(doc.contains("附件"));
    let journal = prints::journal_print_html(db.conn(), "JV-2026-10-001").unwrap();
    assert!(journal.contains("JV-2026-10-001"));
    assert!(journal.contains("借贷相等"));
}

#[test]
fn excel_exports_are_valid_zip_files() {
    let db = seeded();
    let monthly = workbooks::monthly_xlsx(db.conn(), "2026-10").unwrap();
    assert!(monthly.starts_with(b"PK"));
    assert!(monthly.len() > 1000);
    let documents = workbooks::documents_xlsx(db.conn(), Some("2026-10")).unwrap();
    assert!(documents.starts_with(b"PK"));
    let all = workbooks::documents_xlsx(db.conn(), None).unwrap();
    assert!(all.starts_with(b"PK"));
}

#[test]
fn html_to_pdf_works_when_chrome_is_available() {
    let html = "<html><body><h1>测试 PDF</h1><p>中文</p></body></html>";
    match prints::html_to_pdf(html) {
        Ok(bytes) => assert!(bytes.starts_with(b"%PDF")),
        Err(error) if format!("{error}").contains("renderer not found") => {
            // CI without Chrome: the endpoint returns a clear error; local Mac has Chrome.
        }
        Err(error) => panic!("pdf render failed: {error}"),
    }
}

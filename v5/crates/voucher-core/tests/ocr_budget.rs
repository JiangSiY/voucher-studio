use voucher_core::services::ocr;
use voucher_core::Db;

#[test]
fn ocr_budget_warns_and_never_blocks() {
    let db = Db::open_memory().unwrap();
    let initial = ocr::usage(db.conn()).unwrap();
    assert_eq!(initial["calls"], 0);
    assert_eq!(initial["limitCents"], 1000);
    assert_eq!(initial["state"], "normal");

    ocr::set_limit(db.conn(), 10, "test lower limit").unwrap();
    for _ in 0..8 {
        ocr::record_call(db.conn(), 1).unwrap();
    }
    let warning = ocr::usage(db.conn()).unwrap();
    assert_eq!(warning["calls"], 8);
    assert_eq!(warning["state"], "warning");

    for _ in 0..2 {
        ocr::record_call(db.conn(), 1).unwrap();
    }
    let over = ocr::usage(db.conn()).unwrap();
    assert_eq!(over["calls"], 10);
    assert_eq!(over["state"], "over");
}

#[test]
fn ocr_usage_can_be_reset_and_audited() {
    let db = Db::open_memory().unwrap();
    ocr::record_call(db.conn(), 1).unwrap();
    let reset = ocr::reset_usage(db.conn(), "manual reset").unwrap();
    assert_eq!(reset["calls"], 0);
    let audits: i64 = db
        .conn()
        .query_row(
            "SELECT COUNT(*) FROM audit_events WHERE entity_type = 'ocr_usage'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert!(audits >= 1);
}

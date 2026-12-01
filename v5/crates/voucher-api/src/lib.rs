//! V5 API command layer: DTO re-exports and aggregate reads.
//! Business calculation stays in `voucher-core`; this crate only assembles responses.

use rusqlite::Connection;

pub use voucher_core::models::*;

use voucher_core::services::{accounting, documents, funds, master, meta};

pub fn bootstrap(conn: &Connection, period: &str) -> voucher_core::Result<Bootstrap> {
    let documents = documents::list(
        conn,
        &DocumentFilter {
            page: Some(1),
            page_size: Some(200),
            ..Default::default()
        },
    )?;
    Ok(Bootstrap {
        meta: meta::meta(conn)?,
        documents: documents.items,
        document_total: documents.total,
        payments: funds::list_payments(conn)?,
        settlements: funds::list_settlements(conn)?,
        parties: master::list_parties(conn)?,
        projects: master::list_projects(conn)?,
        meters: master::list_meters(conn)?,
        journals: accounting::journals(conn, period)?,
        trial_balance: accounting::trial_balance(conn, period)?,
        periods: accounting::periods(conn)?,
    })
}

use rusqlite::Connection;
use rust_xlsxwriter::{Color, Format, FormatAlign, FormatBorder, Workbook};

use crate::models::{CoreError, DocumentFilter, DocumentRow, Result};
use crate::services::{accounting, prints};

const HEADER_BG: Color = Color::RGB(0xF0F2F5);

fn header_format() -> Format {
    Format::new()
        .set_bold()
        .set_background_color(HEADER_BG)
        .set_border(FormatBorder::Thin)
        .set_align(FormatAlign::Center)
}

fn text_format() -> Format {
    Format::new().set_border(FormatBorder::Thin)
}

fn money_format() -> Format {
    Format::new()
        .set_border(FormatBorder::Thin)
        .set_num_format("#,##0.00")
        .set_align(FormatAlign::Right)
}

fn all_documents(conn: &Connection, period: Option<&str>) -> Result<Vec<DocumentRow>> {
    let mut page = 1;
    let mut out = Vec::new();
    loop {
        let page_data = documents_page(conn, period, page)?;
        out.extend(page_data.0);
        if out.len() as i64 >= page_data.1 || page >= 200 {
            break;
        }
        page += 1;
    }
    Ok(out)
}

fn documents_page(
    conn: &Connection,
    period: Option<&str>,
    page: i64,
) -> Result<(Vec<DocumentRow>, i64)> {
    let data = crate::services::documents::list(
        conn,
        &DocumentFilter {
            period: period.map(str::to_string),
            page: Some(page),
            page_size: Some(200),
            ..Default::default()
        },
    )?;
    Ok((data.items, data.total))
}

pub fn documents_xlsx(conn: &Connection, period: Option<&str>) -> Result<Vec<u8>> {
    let docs = all_documents(conn, period)?;
    let mut workbook = Workbook::new();
    let sheet = workbook.add_worksheet();
    sheet
        .set_name("单据")
        .map_err(|error| CoreError::Validation(format!("xlsx: {error}")))?;
    let headers = [
        "单据号",
        "日期",
        "期间",
        "类型",
        "方向",
        "业务类型",
        "往来",
        "项目",
        "摘要",
        "金额",
        "调整",
        "净额",
        "已核销",
        "未结",
        "结算状态",
        "单据状态",
        "发票号",
    ];
    let widths = [
        16.0, 11.0, 9.0, 8.0, 7.0, 14.0, 20.0, 20.0, 24.0, 13.0, 11.0, 13.0, 13.0, 13.0, 11.0, 9.0,
        18.0,
    ];
    for (index, width) in widths.iter().enumerate() {
        sheet
            .set_column_width(index as u16, *width)
            .map_err(|error| CoreError::Validation(format!("xlsx: {error}")))?;
    }
    let header = header_format();
    for (col, title) in headers.iter().enumerate() {
        sheet
            .write_string_with_format(0, col as u16, *title, &header)
            .map_err(|error| CoreError::Validation(format!("xlsx: {error}")))?;
    }
    let text = text_format();
    let money = money_format();
    for (rownum, doc) in docs.iter().enumerate() {
        let row = rownum as u32 + 1;
        let values = [
            doc.doc_no.as_str(),
            doc.doc_date.as_str(),
            doc.period.as_str(),
            doc.doc_kind.as_str(),
            doc.direction.as_str(),
            doc.biz_type.as_str(),
            doc.party_name.as_str(),
            doc.project_name.as_str(),
            doc.summary.as_str(),
            doc.settlement_status.as_str(),
            doc.status.as_str(),
            doc.invoice_no.as_str(),
        ];
        for (col, value) in values.iter().enumerate() {
            sheet
                .write_string_with_format(row, col as u16, *value, &text)
                .map_err(|error| CoreError::Validation(format!("xlsx: {error}")))?;
        }
        for (col, cents) in [
            (9u16, doc.amount_cents),
            (10, doc.adj_cents),
            (11, doc.net_cents),
            (12, doc.settled_cents),
            (13, doc.unsettled_cents),
        ] {
            sheet
                .write_number_with_format(row, col, cents as f64 / 100.0, &money)
                .map_err(|error| CoreError::Validation(format!("xlsx: {error}")))?;
        }
        sheet
            .write_string_with_format(row, 14, &doc.settlement_status, &text)
            .map_err(|error| CoreError::Validation(format!("xlsx: {error}")))?;
        sheet
            .write_string_with_format(row, 15, &doc.status, &text)
            .map_err(|error| CoreError::Validation(format!("xlsx: {error}")))?;
        sheet
            .write_string_with_format(row, 16, &doc.invoice_no, &text)
            .map_err(|error| CoreError::Validation(format!("xlsx: {error}")))?;
    }
    sheet
        .autofilter(0, 0, docs.len() as u32, headers.len() as u16 - 1)
        .map_err(|error| CoreError::Validation(format!("xlsx: {error}")))?;
    sheet
        .set_freeze_panes(1, 0)
        .map_err(|error| CoreError::Validation(format!("xlsx: {error}")))?;
    workbook
        .save_to_buffer()
        .map_err(|error| CoreError::Validation(format!("xlsx: {error}")))
}

pub fn monthly_xlsx(conn: &Connection, period: &str) -> Result<Vec<u8>> {
    let docs = prints::documents_for_period(conn, period)?;
    let journals = accounting::journals(conn, period)?;
    let trial = accounting::trial_balance(conn, period)?;
    let mut workbook = Workbook::new();
    let header = header_format();
    let text = text_format();
    let money = money_format();

    let doc_sheet = workbook.add_worksheet();
    doc_sheet
        .set_name("单据")
        .map_err(|error| CoreError::Validation(format!("xlsx: {error}")))?;
    let doc_headers = [
        "单据号",
        "日期",
        "类型",
        "方向",
        "业务类型",
        "往来",
        "项目",
        "金额",
        "已核销",
        "未结",
        "结算状态",
        "状态",
    ];
    for (col, width) in [
        16.0, 11.0, 8.0, 7.0, 14.0, 20.0, 20.0, 13.0, 13.0, 13.0, 11.0, 9.0,
    ]
    .iter()
    .enumerate()
    {
        doc_sheet
            .set_column_width(col as u16, *width)
            .map_err(|error| CoreError::Validation(format!("xlsx: {error}")))?;
    }
    for (col, title) in doc_headers.iter().enumerate() {
        doc_sheet
            .write_string_with_format(0, col as u16, *title, &header)
            .map_err(|error| CoreError::Validation(format!("xlsx: {error}")))?;
    }
    for (index, doc) in docs.iter().enumerate() {
        let row = index as u32 + 1;
        for (col, value) in [
            doc.doc_no.as_str(),
            doc.doc_date.as_str(),
            doc.doc_kind.as_str(),
            doc.direction.as_str(),
            doc.biz_type.as_str(),
            doc.party_name.as_str(),
            doc.project_name.as_str(),
            doc.settlement_status.as_str(),
            doc.status.as_str(),
        ]
        .iter()
        .enumerate()
        {
            doc_sheet
                .write_string_with_format(row, col as u16, *value, &text)
                .map_err(|error| CoreError::Validation(format!("xlsx: {error}")))?;
        }
        for (col, cents) in [
            (7u16, doc.amount_cents),
            (8, doc.settled_cents),
            (9, doc.unsettled_cents),
        ] {
            doc_sheet
                .write_number_with_format(row, col, cents as f64 / 100.0, &money)
                .map_err(|error| CoreError::Validation(format!("xlsx: {error}")))?;
        }
        doc_sheet
            .write_string_with_format(row, 10, &doc.settlement_status, &text)
            .map_err(|error| CoreError::Validation(format!("xlsx: {error}")))?;
        doc_sheet
            .write_string_with_format(row, 11, &doc.status, &text)
            .map_err(|error| CoreError::Validation(format!("xlsx: {error}")))?;
    }
    let total_row = docs.len() as u32 + 1;
    doc_sheet
        .write_string_with_format(total_row, 0, "合计", &header)
        .map_err(|error| CoreError::Validation(format!("xlsx: {error}")))?;
    for (col, cents) in [
        (7u16, docs.iter().map(|d| d.amount_cents).sum::<i64>()),
        (8, docs.iter().map(|d| d.settled_cents).sum::<i64>()),
        (9, docs.iter().map(|d| d.unsettled_cents).sum::<i64>()),
    ] {
        doc_sheet
            .write_number_with_format(total_row, col, cents as f64 / 100.0, &money)
            .map_err(|error| CoreError::Validation(format!("xlsx: {error}")))?;
    }
    doc_sheet
        .autofilter(0, 0, docs.len() as u32, doc_headers.len() as u16 - 1)
        .map_err(|error| CoreError::Validation(format!("xlsx: {error}")))?;

    let journal_sheet = workbook.add_worksheet();
    journal_sheet
        .set_name("凭证")
        .map_err(|error| CoreError::Validation(format!("xlsx: {error}")))?;
    for (col, width) in [16.0, 11.0, 10.0, 30.0, 13.0, 13.0, 10.0]
        .iter()
        .enumerate()
    {
        journal_sheet
            .set_column_width(col as u16, *width)
            .map_err(|error| CoreError::Validation(format!("xlsx: {error}")))?;
    }
    for (col, title) in ["凭证号", "日期", "期间", "摘要", "借方", "贷方", "状态"]
        .iter()
        .enumerate()
    {
        journal_sheet
            .write_string_with_format(0, col as u16, *title, &header)
            .map_err(|error| CoreError::Validation(format!("xlsx: {error}")))?;
    }
    for (index, journal) in journals.iter().enumerate() {
        let row = index as u32 + 1;
        let debit: i64 = journal.lines.iter().map(|line| line.debit_cents).sum();
        let credit: i64 = journal.lines.iter().map(|line| line.credit_cents).sum();
        for (col, value) in [
            journal.journal_no.as_str(),
            journal.voucher_date.as_str(),
            journal.period.as_str(),
            journal.summary.as_str(),
            journal.status.as_str(),
        ]
        .iter()
        .enumerate()
        {
            journal_sheet
                .write_string_with_format(row, col as u16, *value, &text)
                .map_err(|error| CoreError::Validation(format!("xlsx: {error}")))?;
        }
        journal_sheet
            .write_number_with_format(row, 4, debit as f64 / 100.0, &money)
            .map_err(|error| CoreError::Validation(format!("xlsx: {error}")))?;
        journal_sheet
            .write_number_with_format(row, 5, credit as f64 / 100.0, &money)
            .map_err(|error| CoreError::Validation(format!("xlsx: {error}")))?;
        journal_sheet
            .write_string_with_format(row, 6, &journal.status, &text)
            .map_err(|error| CoreError::Validation(format!("xlsx: {error}")))?;
    }

    let trial_sheet = workbook.add_worksheet();
    trial_sheet
        .set_name("试算")
        .map_err(|error| CoreError::Validation(format!("xlsx: {error}")))?;
    for (col, width) in [12.0, 24.0, 13.0, 13.0, 13.0, 13.0, 13.0, 13.0]
        .iter()
        .enumerate()
    {
        trial_sheet
            .set_column_width(col as u16, *width)
            .map_err(|error| CoreError::Validation(format!("xlsx: {error}")))?;
    }
    for (col, title) in [
        "科目编码",
        "科目名称",
        "期初借",
        "期初贷",
        "本期借",
        "本期贷",
        "期末借",
        "期末贷",
    ]
    .iter()
    .enumerate()
    {
        trial_sheet
            .write_string_with_format(0, col as u16, *title, &header)
            .map_err(|error| CoreError::Validation(format!("xlsx: {error}")))?;
    }
    for (index, row_data) in trial.iter().enumerate() {
        let row = index as u32 + 1;
        trial_sheet
            .write_string_with_format(row, 0, &row_data.account_code, &text)
            .map_err(|error| CoreError::Validation(format!("xlsx: {error}")))?;
        trial_sheet
            .write_string_with_format(row, 1, &row_data.account_name, &text)
            .map_err(|error| CoreError::Validation(format!("xlsx: {error}")))?;
        for (col, cents) in [
            (2u16, row_data.opening_debit_cents),
            (3, row_data.opening_credit_cents),
            (4, row_data.debit_cents),
            (5, row_data.credit_cents),
            (6, row_data.closing_debit_cents),
            (7, row_data.closing_credit_cents),
        ] {
            trial_sheet
                .write_number_with_format(row, col, cents as f64 / 100.0, &money)
                .map_err(|error| CoreError::Validation(format!("xlsx: {error}")))?;
        }
    }

    workbook
        .save_to_buffer()
        .map_err(|error| CoreError::Validation(format!("xlsx: {error}")))
}

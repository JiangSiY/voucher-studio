use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::process::Command;

use rusqlite::{params, Connection};

use crate::models::{CoreError, DocumentFilter, DocumentRow, JournalRow, Result};
use crate::services::{accounting, attachments, documents};

const DOCS_PER_PAGE: usize = 18;
const JOURNALS_PER_PAGE: usize = 18;

pub fn documents_for_period(conn: &Connection, period: &str) -> Result<Vec<DocumentRow>> {
    let mut page = 1;
    let mut out = Vec::new();
    loop {
        let page_data = documents::list(
            conn,
            &DocumentFilter {
                period: Some(period.to_string()),
                page: Some(page),
                page_size: Some(200),
                ..Default::default()
            },
        )?;
        out.extend(page_data.items);
        if out.len() as i64 >= page_data.total || page >= 200 {
            break;
        }
        page += 1;
    }
    Ok(out)
}

pub fn monthly_print_html(conn: &Connection, period: &str) -> Result<String> {
    let docs = documents_for_period(conn, period)?;
    let journals = accounting::journals(conn, period)?;
    let trial = accounting::trial_balance(conn, period)?;
    let generated = crate::now();

    let doc_chunks: Vec<&[DocumentRow]> = if docs.is_empty() {
        vec![&[]]
    } else {
        docs.chunks(DOCS_PER_PAGE).collect()
    };
    let journal_chunks: Vec<&[JournalRow]> = if journals.is_empty() {
        vec![&[]]
    } else {
        journals.chunks(JOURNALS_PER_PAGE).collect()
    };

    let mut html = String::new();
    html.push_str("<!doctype html><html lang=\"zh-CN\"><head><meta charset=\"utf-8\">");
    html.push_str("<title>月度汇总</title><style>");
    html.push_str(
        "@page{size:A4 landscape;margin:10mm 10mm 12mm}*{box-sizing:border-box}\
         body{margin:0;font-family:\"Arial Unicode MS\",\"PingFang SC\",\"Noto Sans CJK SC\",sans-serif;color:#111;font-size:10px}\
         .sheet{page-break-after:always;padding:0 0 4mm}\
         .sheet:last-child{page-break-after:auto}\
         .head{display:flex;justify-content:space-between;align-items:flex-end;border-bottom:1.5px solid #111;padding-bottom:3px;margin-bottom:5px}\
         .head b{font-size:15px}.head span{font-size:10px;color:#444}\
         h2{font-size:12px;margin:6px 0 4px}\
         table{width:100%;border-collapse:collapse;table-layout:fixed}\
         th,td{border:0.5px solid #999;padding:1px 2px;vertical-align:top;overflow:hidden;font-size:9px;line-height:1.25}\
         th{background:#f0f2f5;font-weight:600;text-align:left}\
         td.num,th.num{text-align:right;font-variant-numeric:tabular-nums}\
         .muted{color:#666}.totals{margin-top:5px;font-weight:600}\
         .sign{margin-top:8mm;display:flex;justify-content:space-between;gap:8mm;font-size:11px}\
         .sign div{flex:1;border-top:0.5px solid #777;padding-top:3px}\
         .foot{margin-top:4mm;display:flex;justify-content:space-between;color:#666;font-size:9px}\
         .empty{padding:12px;color:#666;border:0.5px dashed #aaa}",
    );
    html.push_str("</style></head><body>");

    let doc_total = docs.len();
    for (index, chunk) in doc_chunks.iter().enumerate() {
        let page_no = index + 1;
        let page_count = doc_chunks.len();
        writeln!(
            html,
            "<div class=\"sheet\"><div class=\"head\"><b>凭证中心 · {}</b><span>月度汇总 · 单据</span></div>",
            escape(period)
        )
        .ok();
        writeln!(
            html,
            "<div class=\"foot\"><span>期间 {} · 共 {} 张单据</span><span>单据 第 {} / {} 页</span></div>",
            escape(period),
            doc_total,
            page_no,
            page_count
        )
        .ok();
        if page_no == page_count {
            let amount: i64 = docs.iter().map(|d| d.amount_cents).sum();
            let settled: i64 = docs.iter().map(|d| d.settled_cents).sum();
            let unsettled: i64 = docs.iter().map(|d| d.unsettled_cents).sum();
            writeln!(
                html,
                "<div class=\"totals\">单据合计：金额 {} · 已核销 {} · 未结 {}</div>",
                money(amount),
                money(settled),
                money(unsettled)
            )
            .ok();
        }
        if chunk.is_empty() {
            html.push_str("<div class=\"empty\">本月没有单据。</div>");
        } else {
            html.push_str(
                "<table><colgroup>\
                 <col style=\"width:4%\"><col style=\"width:10%\"><col style=\"width:7%\">\
                 <col style=\"width:6%\"><col style=\"width:6%\"><col style=\"width:9%\">\
                 <col style=\"width:10%\"><col style=\"width:9%\"><col style=\"width:9%\">\
                 <col style=\"width:7%\"><col style=\"width:7%\"><col style=\"width:7%\">\
                 <col style=\"width:6%\"><col style=\"width:5%\"></colgroup>\
                 <thead><tr><th>#</th><th>单据号</th><th>日期</th><th>类型</th><th>方向</th>\
                 <th>业务类型</th><th>往来</th><th>项目</th><th class=\"num\">金额</th>\
                 <th class=\"num\">已核销</th><th class=\"num\">未结</th><th>结算</th><th>状态</th><th>发票号</th></tr></thead><tbody>",
            );
            for (row_index, doc) in chunk.iter().enumerate() {
                writeln!(
                    html,
                    "<tr><td>{}</td><td>{}</td><td>{}</td><td>{}</td><td>{}</td><td>{}</td>\
                     <td>{}</td><td>{}</td><td class=\"num\">{}</td><td class=\"num\">{}</td>\
                     <td class=\"num\">{}</td><td>{}</td><td>{}</td><td>{}</td></tr>",
                    index * DOCS_PER_PAGE + row_index + 1,
                    escape(&doc.doc_no),
                    escape(&doc.doc_date),
                    escape(doc_kind_label(&doc.doc_kind)),
                    escape(direction_label(&doc.direction)),
                    escape(&doc.biz_type),
                    escape(&doc.party_name),
                    escape(&doc.project_name),
                    money(doc.amount_cents),
                    money(doc.settled_cents),
                    money(doc.unsettled_cents),
                    escape(&doc.settlement_status),
                    escape(status_label(&doc.status)),
                    escape(&doc.invoice_no),
                )
                .ok();
            }
            html.push_str("</tbody></table>");
        }
        html.push_str("</div>");
    }

    let journal_total = journals.len();
    for (index, chunk) in journal_chunks.iter().enumerate() {
        let page_no = index + 1;
        let page_count = journal_chunks.len();
        writeln!(
            html,
            "<div class=\"sheet\"><div class=\"head\"><b>凭证中心 · {}</b><span>月度汇总 · 记账凭证</span></div>",
            escape(period)
        )
        .ok();
        writeln!(
            html,
            "<div class=\"foot\"><span>共 {} 张凭证</span><span>凭证 第 {} / {} 页</span></div>",
            journal_total, page_no, page_count
        )
        .ok();
        if chunk.is_empty() {
            html.push_str("<div class=\"empty\">本月没有记账凭证。</div>");
        } else {
            html.push_str(
                "<table><colgroup><col style=\"width:14%\"><col style=\"width:10%\">\
                 <col style=\"width:30%\"><col style=\"width:12%\"><col style=\"width:12%\">\
                 <col style=\"width:10%\"><col style=\"width:12%\"></colgroup>\
                 <thead><tr><th>凭证号</th><th>日期</th><th>摘要</th><th class=\"num\">借方合计</th>\
                 <th class=\"num\">贷方合计</th><th>状态</th><th>关联</th></tr></thead><tbody>",
            );
            for journal in chunk.iter() {
                let debit: i64 = journal.lines.iter().map(|line| line.debit_cents).sum();
                let credit: i64 = journal.lines.iter().map(|line| line.credit_cents).sum();
                let links = journal
                    .links
                    .iter()
                    .map(|link| format!("{}:{}", link.r#type, link.no))
                    .collect::<Vec<_>>()
                    .join("；");
                writeln!(
                    html,
                    "<tr><td>{}</td><td>{}</td><td>{}</td><td class=\"num\">{}</td>\
                     <td class=\"num\">{}</td><td>{}</td><td>{}</td></tr>",
                    escape(&journal.journal_no),
                    escape(&journal.voucher_date),
                    escape(&journal.summary),
                    money(debit),
                    money(credit),
                    escape(journal_status_label(&journal.status)),
                    escape(&links),
                )
                .ok();
            }
            html.push_str("</tbody></table>");
        }
        html.push_str("</div>");
    }

    html.push_str("<div class=\"sheet\"><div class=\"head\"><b>凭证中心 · ");
    html.push_str(&escape(period));
    html.push_str("</b><span>月度汇总 · 合计与签章</span></div>");
    html.push_str("<h2>试算平衡</h2>");
    html.push_str(
        "<table><colgroup><col style=\"width:14%\"><col style=\"width:26%\">\
         <col style=\"width:10%\"><col style=\"width:10%\"><col style=\"width:10%\">\
         <col style=\"width:10%\"><col style=\"width:10%\"><col style=\"width:10%\"></colgroup>\
         <thead><tr><th>科目编码</th><th>科目名称</th><th class=\"num\">期初借</th>\
         <th class=\"num\">期初贷</th><th class=\"num\">本期借</th><th class=\"num\">本期贷</th>\
         <th class=\"num\">期末借</th><th class=\"num\">期末贷</th></tr></thead><tbody>",
    );
    for row in &trial {
        writeln!(
            html,
            "<tr><td>{}</td><td>{}</td><td class=\"num\">{}</td><td class=\"num\">{}</td>\
             <td class=\"num\">{}</td><td class=\"num\">{}</td><td class=\"num\">{}</td>\
             <td class=\"num\">{}</td></tr>",
            escape(&row.account_code),
            escape(&row.account_name),
            money(row.opening_debit_cents),
            money(row.opening_credit_cents),
            money(row.debit_cents),
            money(row.credit_cents),
            money(row.closing_debit_cents),
            money(row.closing_credit_cents),
        )
        .ok();
    }
    html.push_str("</tbody></table>");
    let debit: i64 = trial.iter().map(|row| row.closing_debit_cents).sum();
    let credit: i64 = trial.iter().map(|row| row.closing_credit_cents).sum();
    writeln!(
        html,
        "<div class=\"totals\">期末合计：借方 {} · 贷方 {} · {}</div>",
        money(debit),
        money(credit),
        if debit == credit {
            "借贷相等"
        } else {
            "借贷不平衡"
        }
    )
    .ok();
    html.push_str(
        "<div class=\"sign\"><div>制表人：__________</div><div>复核人：__________</div>\
         <div>财务负责人：__________</div><div>日期：____年__月__日</div></div>",
    );
    html.push_str("<div class=\"sign\"><div style=\"border-top:none\">公司盖章：</div>");
    html.push_str("<div style=\"border-top:none;min-height:18mm\"></div></div>");
    writeln!(
        html,
        "<div class=\"foot\"><span>生成时间：{}</span><span>签章页</span></div>",
        escape(&generated)
    )
    .ok();
    html.push_str("</div></body></html>");
    Ok(html)
}

pub fn document_print_html(conn: &Connection, doc_no: &str) -> Result<String> {
    let doc = documents::get(conn, doc_no)?;
    let files = attachments::list(conn, doc_no)?;
    let mut html = String::new();
    html.push_str("<!doctype html><html lang=\"zh-CN\"><head><meta charset=\"utf-8\"><title>单据</title><style>");
    html.push_str(
        "@page{size:A4 portrait;margin:14mm}body{margin:0;font-family:\"Arial Unicode MS\",\"PingFang SC\",\"Noto Sans CJK SC\",sans-serif;font-size:11px;color:#111}\
         .head{display:flex;justify-content:space-between;border-bottom:1.5px solid #111;padding-bottom:4px}\
         .head b{font-size:16px}h2{font-size:13px;margin:10px 0 5px}\
         table{width:100%;border-collapse:collapse;table-layout:fixed}\
         th,td{border:0.5px solid #999;padding:3px 4px;vertical-align:top}\
         th{background:#f0f2f5;text-align:left;width:18%}.num{text-align:right}\
         .muted{color:#666}.sign{margin-top:14mm;display:flex;gap:10mm}.sign div{flex:1;border-top:0.5px solid #777;padding-top:4px}",
    );
    html.push_str(
        "</style></head><body><div class=\"head\"><b>凭证中心</b><span>单据打印</span></div>",
    );
    writeln!(html, "<h2>{}</h2>", escape(&doc.doc_no)).ok();
    html.push_str("<table><tbody>");
    let fields = [
        ("单据号", doc.doc_no.clone()),
        ("日期", doc.doc_date.clone()),
        ("期间", doc.period.clone()),
        ("页面类型", doc_kind_label(&doc.doc_kind).to_string()),
        ("方向", direction_label(&doc.direction).to_string()),
        ("业务类型", doc.biz_type.clone()),
        ("去向", dest_label(doc.dest.as_str()).to_string()),
        ("往来", doc.party_name.clone()),
        ("项目", doc.project_name.clone()),
        ("摘要", doc.summary.clone()),
        ("材料", doc.material_name.clone()),
        ("数量", format!("{} {}", doc.quantity, doc.unit)),
        ("票据类型", doc.ticket_type.clone()),
        ("发票号", doc.invoice_no.clone()),
        ("金额", money(doc.amount_cents)),
        (
            "调整",
            format!("{}（{}）", money(doc.adj_cents), doc.adj_reason),
        ),
        ("净额", money(doc.net_cents)),
        ("已核销", money(doc.settled_cents)),
        ("未结", money(doc.unsettled_cents)),
        ("结算状态", doc.settlement_status.clone()),
        ("单据状态", status_label(&doc.status).to_string()),
        ("记账状态", doc.gl_status.clone()),
        ("凭证号", doc.journal_no.clone()),
        ("归档名", doc.archive_name.clone()),
        ("备注", doc.note.clone()),
    ];
    for (label, value) in fields {
        writeln!(
            html,
            "<tr><th>{}</th><td>{}</td></tr>",
            escape(label),
            escape(&value)
        )
        .ok();
    }
    html.push_str("</tbody></table>");
    writeln!(html, "<h2>附件（{}）</h2>", files.len()).ok();
    if files.is_empty() {
        html.push_str("<div class=\"muted\">无附件。</div>");
    } else {
        html.push_str("<table><thead><tr><th>文件</th><th>类型</th><th>大小</th><th>OCR</th></tr></thead><tbody>");
        for file in &files {
            writeln!(
                html,
                "<tr><td>{}</td><td>{}</td><td class=\"num\">{} B</td><td>{}</td></tr>",
                escape(file["fileName"].as_str().unwrap_or("")),
                escape(file["mimeType"].as_str().unwrap_or("")),
                file["sizeBytes"].as_i64().unwrap_or(0),
                escape(file["ocrStatus"].as_str().unwrap_or("")),
            )
            .ok();
        }
        html.push_str("</tbody></table>");
    }
    html.push_str(
        "<div class=\"sign\"><div>制表人：__________</div><div>复核人：__________</div>\
         <div>日期：____年__月__日</div></div></body></html>",
    );
    Ok(html)
}

pub fn journal_print_html(conn: &Connection, journal_no: &str) -> Result<String> {
    let period: String = conn
        .query_row(
            "SELECT period FROM accounting_vouchers WHERE journal_no = ?1",
            params![journal_no],
            |row| row.get(0),
        )
        .map_err(|_| CoreError::NotFound(format!("journal {journal_no}")))?;
    let journal = accounting::journals(conn, &period)?
        .into_iter()
        .find(|row| row.journal_no == journal_no)
        .ok_or_else(|| CoreError::NotFound(format!("journal {journal_no}")))?;
    let debit: i64 = journal.lines.iter().map(|line| line.debit_cents).sum();
    let credit: i64 = journal.lines.iter().map(|line| line.credit_cents).sum();
    let mut html = String::new();
    html.push_str("<!doctype html><html lang=\"zh-CN\"><head><meta charset=\"utf-8\"><title>记账凭证</title><style>");
    html.push_str(
        "@page{size:A4 portrait;margin:14mm}body{margin:0;font-family:\"Arial Unicode MS\",\"PingFang SC\",\"Noto Sans CJK SC\",sans-serif;font-size:11px;color:#111}\
         .head{display:flex;justify-content:space-between;border-bottom:1.5px solid #111;padding-bottom:4px}\
         .head b{font-size:16px}h2{font-size:13px;margin:10px 0 5px}\
         table{width:100%;border-collapse:collapse;table-layout:fixed}th,td{border:0.5px solid #999;padding:3px 4px}\
         th{background:#f0f2f5;text-align:left}.num{text-align:right}.muted{color:#666}\
         .sign{margin-top:14mm;display:flex;gap:10mm}.sign div{flex:1;border-top:0.5px solid #777;padding-top:4px}",
    );
    html.push_str(
        "</style></head><body><div class=\"head\"><b>凭证中心</b><span>记账凭证</span></div>",
    );
    writeln!(html, "<h2>{}</h2>", escape(&journal.journal_no)).ok();
    html.push_str("<table><tbody>");
    for (label, value) in [
        ("凭证号", journal.journal_no.clone()),
        ("日期", journal.voucher_date.clone()),
        ("期间", journal.period.clone()),
        ("摘要", journal.summary.clone()),
        ("状态", journal_status_label(&journal.status).to_string()),
    ] {
        writeln!(
            html,
            "<tr><th style=\"width:18%\">{}</th><td>{}</td></tr>",
            escape(label),
            escape(&value)
        )
        .ok();
    }
    html.push_str("</tbody></table><h2>分录</h2>");
    html.push_str("<table><thead><tr><th style=\"width:14%\">科目</th><th>名称</th><th style=\"width:28%\">摘要</th><th class=\"num\" style=\"width:14%\">借方</th><th class=\"num\" style=\"width:14%\">贷方</th></tr></thead><tbody>");
    for line in &journal.lines {
        writeln!(
            html,
            "<tr><td>{}</td><td>{}</td><td>{}</td><td class=\"num\">{}</td><td class=\"num\">{}</td></tr>",
            escape(&line.account_code),
            escape(&line.account_name),
            escape(&line.summary),
            money(line.debit_cents),
            money(line.credit_cents),
        )
        .ok();
    }
    html.push_str("</tbody></table>");
    writeln!(
        html,
        "<h2>合计：借方 {} · 贷方 {} · {}</h2>",
        money(debit),
        money(credit),
        if debit == credit {
            "借贷相等"
        } else {
            "借贷不平衡"
        }
    )
    .ok();
    if !journal.links.is_empty() {
        html.push_str("<h2>关联</h2><table><tbody>");
        for link in &journal.links {
            writeln!(
                html,
                "<tr><th style=\"width:18%\">{}</th><td>{}</td></tr>",
                escape(&link.r#type),
                escape(&link.no)
            )
            .ok();
        }
        html.push_str("</tbody></table>");
    }
    html.push_str(
        "<div class=\"sign\"><div>制表人：__________</div><div>复核人：__________</div>\
         <div>记账人：__________</div><div>日期：____年__月__日</div></div></body></html>",
    );
    Ok(html)
}

pub fn html_to_pdf(html: &str) -> Result<Vec<u8>> {
    let chrome = chrome_path().ok_or_else(|| {
        CoreError::Validation(
            "PDF renderer not found: install Google Chrome or set CENTER_CHROME".into(),
        )
    })?;
    let dir = tempfile::tempdir()?;
    let html_path = dir.path().join("print.html");
    let pdf_path = dir.path().join("print.pdf");
    let profile = dir.path().join("profile");
    std::fs::write(&html_path, html)?;
    let url = format!("file://{}", html_path.display());
    let output = Command::new(&chrome)
        .args([
            "--headless=new",
            "--disable-gpu",
            "--no-sandbox",
            "--disable-dev-shm-usage",
            "--no-pdf-header-footer",
            "--virtual-time-budget=5000",
            &format!("--user-data-dir={}", profile.display()),
            &format!("--print-to-pdf={}", pdf_path.display()),
            &url,
        ])
        .output()
        .map_err(CoreError::Io)?;
    if !pdf_path.is_file() {
        return Err(CoreError::Upstream(format!(
            "pdf render failed: {}",
            String::from_utf8_lossy(&output.stderr)
        )));
    }
    let bytes = std::fs::read(&pdf_path)?;
    if !bytes.starts_with(b"%PDF") {
        return Err(CoreError::Upstream(
            "pdf render returned a non-PDF file".into(),
        ));
    }
    Ok(bytes)
}

fn chrome_path() -> Option<PathBuf> {
    if let Ok(value) = std::env::var("CENTER_CHROME") {
        let path = PathBuf::from(value);
        if path.is_file() {
            return Some(path);
        }
    }
    let candidates = [
        "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome",
        "/Applications/Chromium.app/Contents/MacOS/Chromium",
        "/Applications/Microsoft Edge.app/Contents/MacOS/Microsoft Edge",
    ];
    for candidate in candidates {
        let path = Path::new(candidate);
        if path.is_file() {
            return Some(path.to_path_buf());
        }
    }
    for name in ["google-chrome", "chromium", "chrome"] {
        if Command::new(name).arg("--version").output().is_ok() {
            return Some(PathBuf::from(name));
        }
    }
    None
}

fn escape(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

fn money(cents: i64) -> String {
    let sign = if cents < 0 { "-" } else { "" };
    let value = cents.unsigned_abs() as f64 / 100.0;
    format!("{sign}¥{value:.2}")
}

fn doc_kind_label(value: &str) -> &str {
    match value {
        "invoice" => "发票",
        "contract" => "合同",
        "receipt" => "收据",
        "statement" => "对账单",
        "note" => "说明",
        "split" => "分割单",
        "other" => "其他",
        _ => value,
    }
}

fn direction_label(value: &str) -> &str {
    match value {
        "receivable" => "应收",
        "payable" => "应付",
        "stock" => "仓库",
        "none" => "无",
        _ => value,
    }
}

fn dest_label(value: &str) -> &str {
    match value {
        "out" => "出库",
        "in" => "入库",
        "company" => "公司费用",
        _ => "不适用",
    }
}

fn status_label(value: &str) -> &str {
    match value {
        "draft" => "草稿",
        "reviewed" => "已复核",
        "archived" => "已归档",
        "voided" => "已作废",
        _ => value,
    }
}

fn journal_status_label(value: &str) -> &str {
    match value {
        "draft" => "草稿",
        "posted" => "已记账",
        "voided" => "已作废",
        _ => value,
    }
}

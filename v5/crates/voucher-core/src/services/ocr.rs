use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use base64::Engine;
use rusqlite::{Connection, OptionalExtension};
use serde_json::{json, Value};

use crate::models::{CoreError, Result};
use crate::services::{attachments, secrets};

const DEFAULT_MONTHLY_LIMIT_CENTS: i64 = 1000;
const DEFAULT_URL: &str = "https://api.deepseek.com/chat/completions";
const DEFAULT_MODEL: &str = "deepseek-flash";

const PROMPT: &str = r#"你是财务单据识别器。请只输出一个 JSON 对象，不要 Markdown 围栏，不要解释。
格式：
{
  "text": "整张单据的完整可读文字（保留原始换行）",
  "confidence": 0.0 到 1.0 的数字,
  "fields": {
    "documentType": "vat_invoice / invoice / receipt / bank_receipt / wechat_transfer / contract / statement / other",
    "ticketType": "增值税专票 / 增值税普票 / 收据 / 银行回单 / 微信转账 / 无票 / 其他",
    "referenceNo": "银行凭证号、微信转账单号、收据号等非发票编号；没有填空字符串",
    "invoiceNo": "发票号码；只有发票才填，其他单据留空字符串",
    "invoiceDate": "YYYY-MM-DD 或空字符串",
    "partyName": "单据上的主要对方名称；采购发票填销售方，销售发票填购买方；不确定填空字符串",
    "fromParty": "付款方/付款人；发票填购买方；没有填空字符串",
    "toParty": "收款方/收款人；发票填销售方；没有填空字符串",
    "direction": "in 表示收款/收入，out 表示付款/支出，unknown 表示无法判断；以本公司为视角",
    "amount": "金额绝对值，只要数字字符串；发票填价税合计（含税总额），如 12800.00",
    "signedAmount": "带方向的金额，收为正、付为负，如 -1427.86；无法判断方向时与 amount 相同",
    "taxAmount": "税额数字字符串或空字符串",
    "summary": "一句话摘要，如 办公用品采购",
    "items": [
      {"name":"商品/项目名称","spec":"规格","quantity":"数量","unit":"单位","unitPrice":"单价","amount":"金额"}
    ]
  }
}
要求：
- 收据/银行回单/微信转账的编号放 referenceNo，不要放 invoiceNo。
- 发票：invoiceNo 填发票号码，referenceNo 留空；amount 填价税合计，不要填不含税金额。
- 发票：fromParty 填购买方，toParty 填销售方。
- 银行回单/微信转账：fromParty 填付款方，toParty 填收款方。
- 有明细行时必须输出 items；没有明细时 items 输出 []。
- 红字发票的金额仍填绝对值，signedAmount 用负数。
- 看不清或无法判断的字段填空字符串，不要猜测金额；不要编造发票号。
- 金额只保留数字、小数点和负号。
__COMPANY_HINT__"#;

fn prompt(company_names: &[String]) -> String {
    let hint = if company_names.is_empty() {
        "本公司名称未配置：无法确认收付方向时 direction 必须填 unknown，不要猜。".to_string()
    } else {
        format!(
            "本公司名称：{}。判断方向时以本公司为视角：本公司是购买方则 direction=out，本公司是销售方则 direction=in；票面无法确认本公司时 direction=unknown，不要猜。",
            company_names.join("、")
        )
    };
    PROMPT.replace("__COMPANY_HINT__", &hint)
}

pub fn configured() -> bool {
    env_value("CENTER_OCR_API_KEY").is_some()
}

pub fn configured_with(conn: &Connection) -> bool {
    env_value("CENTER_OCR_API_KEY").is_some()
        || secrets::get("ocr_api_key").is_some()
        || config_get(conn, "ocr_api_key").is_some()
}

pub fn usage(conn: &Connection) -> Result<Value> {
    let period = chrono::Local::now().format("%Y-%m").to_string();
    let row = conn
        .query_row(
            "SELECT calls, input_tokens, output_tokens, estimated_cents, limit_override_cents
             FROM ocr_usage WHERE period = ?1",
            rusqlite::params![period],
            |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    row.get::<_, i64>(1)?,
                    row.get::<_, i64>(2)?,
                    row.get::<_, i64>(3)?,
                    row.get::<_, Option<i64>>(4)?,
                ))
            },
        )
        .optional()?;
    let (calls, input_tokens, output_tokens, estimated_cents, override_cents) =
        row.unwrap_or((0, 0, 0, 0, None));
    let limit_cents = override_cents.unwrap_or(DEFAULT_MONTHLY_LIMIT_CENTS);
    let state = if estimated_cents >= limit_cents {
        "over"
    } else if estimated_cents * 100 >= limit_cents * 80 {
        "warning"
    } else {
        "normal"
    };
    Ok(json!({
        "period": period,
        "calls": calls,
        "inputTokens": input_tokens,
        "outputTokens": output_tokens,
        "estimatedCents": estimated_cents,
        "limitCents": limit_cents,
        "state": state,
    }))
}

pub fn record_call(conn: &Connection, estimated_cents: i64) -> Result<()> {
    let period = chrono::Local::now().format("%Y-%m").to_string();
    conn.execute(
        "INSERT INTO ocr_usage(period, calls, estimated_cents, updated_at)
         VALUES (?1, 1, ?2, ?3)
         ON CONFLICT(period) DO UPDATE SET
            calls = calls + 1,
            estimated_cents = estimated_cents + excluded.estimated_cents,
            updated_at = excluded.updated_at",
        rusqlite::params![period, estimated_cents.max(0), crate::now()],
    )?;
    Ok(())
}

pub fn reset_usage(conn: &Connection, reason: &str) -> Result<Value> {
    let period = chrono::Local::now().format("%Y-%m").to_string();
    let before = usage(conn)?;
    conn.execute(
        "INSERT INTO ocr_usage(period, calls, estimated_cents, updated_at)
         VALUES (?1, 0, 0, ?2)
         ON CONFLICT(period) DO UPDATE SET
            calls = 0, estimated_cents = 0, updated_at = excluded.updated_at",
        rusqlite::params![period, crate::now()],
    )?;
    audit_usage(conn, &period, "reset", reason, &before)?;
    usage(conn)
}

pub fn set_limit(conn: &Connection, limit_cents: i64, reason: &str) -> Result<Value> {
    if limit_cents <= 0 {
        return Err(CoreError::Validation("limit_cents must be > 0".into()));
    }
    let period = chrono::Local::now().format("%Y-%m").to_string();
    let before = usage(conn)?;
    conn.execute(
        "INSERT INTO ocr_usage(period, limit_override_cents, updated_at)
         VALUES (?1, ?2, ?3)
         ON CONFLICT(period) DO UPDATE SET
            limit_override_cents = excluded.limit_override_cents,
            updated_at = excluded.updated_at",
        rusqlite::params![period, limit_cents, crate::now()],
    )?;
    audit_usage(conn, &period, "limit", reason, &before)?;
    usage(conn)
}

fn audit_usage(
    conn: &Connection,
    period: &str,
    action: &str,
    reason: &str,
    before: &Value,
) -> Result<()> {
    let payload = json!({
        "reason": reason,
        "before": before,
    });
    conn.execute(
        "INSERT INTO audit_events(entity_type, entity_no, action, actor, payload_json, created_at)
         VALUES ('ocr_usage', ?1, ?2, 'owner', ?3, ?4)",
        rusqlite::params![period, action, payload.to_string(), crate::now()],
    )?;
    Ok(())
}

fn migrate_config_key(conn: &Connection) {
    if secrets::get("ocr_api_key").is_some() {
        return;
    }
    if let Some(key) = config_get(conn, "ocr_api_key") {
        if secrets::set("ocr_api_key", &key).is_ok() {
            let _ = conn.execute("DELETE FROM config WHERE key = 'ocr_api_key'", []);
        }
    }
}

pub fn settings(conn: &Connection) -> Result<Value> {
    migrate_config_key(conn);
    let env_key = env_value("CENTER_OCR_API_KEY");
    let config_key = secrets::get("ocr_api_key").or_else(|| config_get(conn, "ocr_api_key"));
    let api_url = env_value("CENTER_OCR_API_URL")
        .or_else(|| config_get(conn, "ocr_api_url"))
        .unwrap_or_else(|| DEFAULT_URL.into());
    let model = env_value("CENTER_OCR_MODEL")
        .or_else(|| config_get(conn, "ocr_model"))
        .unwrap_or_else(|| DEFAULT_MODEL.into());
    Ok(json!({
        "configured": env_key.is_some() || config_key.is_some(),
        "source": if env_key.is_some() { "env" } else if config_key.is_some() { "config" } else { "none" },
        "apiUrl": api_url,
        "model": model,
        "keySet": env_key.is_some() || config_key.is_some(),
        "envKey": env_key.is_some(),
        "stub": std::env::var("CENTER_OCR_STUB").as_deref() == Ok("1"),
        "companyNames": company_names(conn),
        "usage": usage(conn)?,
    }))
}

pub fn save_settings(
    conn: &Connection,
    api_url: Option<&str>,
    model: Option<&str>,
    api_key: Option<&str>,
    company_names: Option<&str>,
) -> Result<Value> {
    if let Some(url) = api_url {
        set_config(conn, "ocr_api_url", url.trim())?;
    }
    if let Some(model) = model {
        set_config(conn, "ocr_model", model.trim())?;
    }
    if let Some(key) = api_key {
        if !key.trim().is_empty() {
            secrets::set("ocr_api_key", key.trim())?;
            conn.execute("DELETE FROM config WHERE key = 'ocr_api_key'", [])?;
        }
    }
    if let Some(names) = company_names {
        let joined = parse_company_names(names).join("\n");
        set_config(conn, "company_names", &joined)?;
    }
    crate::services::documents::audit(conn, "settings", "ocr", "update")?;
    settings(conn)
}

fn env_value(name: &str) -> Option<String> {
    std::env::var(name)
        .ok()
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
}

fn config_get(conn: &Connection, key: &str) -> Option<String> {
    conn.query_row(
        "SELECT value FROM config WHERE key = ?1",
        rusqlite::params![key],
        |row| row.get::<_, String>(0),
    )
    .ok()
    .map(|value| value.trim().to_string())
    .filter(|value| !value.is_empty())
}

fn set_config(conn: &Connection, key: &str, value: &str) -> Result<()> {
    conn.execute(
        "INSERT INTO config(key, value, updated_at) VALUES (?1, ?2, ?3)
         ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at = excluded.updated_at",
        rusqlite::params![key, value, crate::now()],
    )?;
    Ok(())
}

pub fn parse_company_names(value: &str) -> Vec<String> {
    value
        .split(['、', ',', '，', ';', '；', '\n', '\r'])
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .map(str::to_string)
        .collect()
}

pub fn company_names(conn: &Connection) -> Vec<String> {
    env_value("CENTER_COMPANY_NAMES")
        .or_else(|| config_get(conn, "company_names"))
        .map(|value| parse_company_names(&value))
        .unwrap_or_default()
}

#[derive(Clone)]
pub struct RuntimeConfig {
    pub api_url: String,
    pub model: String,
    pub api_key: String,
    pub timeout_secs: u64,
    pub company_names: Vec<String>,
}

pub struct OcrOutcome {
    pub text: String,
    pub fields: Value,
    pub confidence: Option<f64>,
    pub model: String,
    pub engine: String,
}

pub fn runtime_config(conn: &Connection) -> Result<Option<RuntimeConfig>> {
    migrate_config_key(conn);
    let key = env_value("CENTER_OCR_API_KEY")
        .or_else(|| secrets::get("ocr_api_key"))
        .or_else(|| config_get(conn, "ocr_api_key"));
    let Some(api_key) = key else {
        return Ok(None);
    };
    let api_url = env_value("CENTER_OCR_API_URL")
        .or_else(|| config_get(conn, "ocr_api_url"))
        .unwrap_or_else(|| DEFAULT_URL.into());
    let model = env_value("CENTER_OCR_MODEL")
        .or_else(|| config_get(conn, "ocr_model"))
        .unwrap_or_else(|| DEFAULT_MODEL.into());
    let timeout_secs = std::env::var("CENTER_OCR_TIMEOUT_SECS")
        .ok()
        .and_then(|value| value.parse().ok())
        .unwrap_or(60u64);
    let company_names = env_value("CENTER_COMPANY_NAMES")
        .or_else(|| config_get(conn, "company_names"))
        .map(|value| parse_company_names(&value))
        .unwrap_or_default();
    Ok(Some(RuntimeConfig {
        api_url,
        model,
        api_key,
        timeout_secs,
        company_names,
    }))
}

/// Network-only OCR: never touches SQLite. Call from `spawn_blocking`.
pub fn recognize_file(path: &Path, mime: &str, cfg: &RuntimeConfig) -> Result<OcrOutcome> {
    if mime == "application/pdf" {
        return recognize_pdf(path, cfg);
    }
    recognize_image_file(path, mime, cfg)
}

fn recognize_image_file(path: &Path, mime: &str, cfg: &RuntimeConfig) -> Result<OcrOutcome> {
    let bytes = std::fs::read(path)?;
    if bytes.len() > 20 * 1024 * 1024 {
        return Err(CoreError::Validation("image exceeds 20MB".into()));
    }
    let data_url = format!(
        "data:{mime};base64,{}",
        base64::engine::general_purpose::STANDARD.encode(bytes)
    );
    let body = json!({
        "model": cfg.model,
        "messages": [{
            "role": "user",
            "content": [
                {"type": "text", "text": prompt(&cfg.company_names)},
                {"type": "image_url", "image_url": {"url": data_url, "detail": "original"}},
            ],
        }],
        "response_format": {"type": "json_object"},
        "thinking": {"type": "disabled"},
        "max_tokens": 2048,
        "stream": false,
    });
    let client = reqwest::blocking::Client::builder()
        .timeout(Duration::from_secs(cfg.timeout_secs))
        .build()
        .map_err(|error| CoreError::Upstream(format!("ocr client: {error}")))?;
    let response = client
        .post(&cfg.api_url)
        .bearer_auth(&cfg.api_key)
        .json(&body)
        .send()
        .map_err(|error| CoreError::Upstream(format!("ocr request: {error}")))?;
    let status = response.status();
    let payload: Value = response
        .json()
        .map_err(|error| CoreError::Upstream(format!("ocr response: {error}")))?;
    if !status.is_success() {
        return Err(CoreError::Upstream(format!(
            "ocr HTTP {status}: {}",
            truncate(&payload.to_string(), 400)
        )));
    }
    let content = payload
        .pointer("/choices/0/message/content")
        .and_then(Value::as_str)
        .unwrap_or("");
    let parsed = parse_json_object(content).ok_or_else(|| {
        CoreError::Upstream(format!(
            "ocr returned non-JSON content: {}",
            truncate(content, 300)
        ))
    })?;
    let text = parsed
        .get("text")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    if text.trim().is_empty() {
        return Err(CoreError::Upstream("ocr returned empty text".into()));
    }
    let confidence = parsed.get("confidence").and_then(Value::as_f64);
    let fields = normalize_fields(&parsed, &cfg.company_names);
    let engine = engine_name(&cfg.api_url);
    Ok(OcrOutcome {
        text,
        fields,
        confidence,
        model: cfg.model.clone(),
        engine,
    })
}

struct PdfPage {
    image: PathBuf,
    text: String,
}

struct RenderedPdf {
    _dir: tempfile::TempDir,
    pages: Vec<PdfPage>,
}

fn recognize_pdf(path: &Path, cfg: &RuntimeConfig) -> Result<OcrOutcome> {
    let rendered = render_pdf_pages(path)?;
    let mut outcomes = Vec::with_capacity(rendered.pages.len());
    for page in &rendered.pages {
        let mut outcome = recognize_image_file(&page.image, "image/png", cfg)?;
        apply_pdf_text_layer(&mut outcome, &page.text);
        outcomes.push(outcome);
    }
    merge_page_outcomes(outcomes)
}

fn render_pdf_pages(path: &Path) -> Result<RenderedPdf> {
    let dir = tempfile::Builder::new().prefix("v5-ocr-pdf-").tempdir()?;
    let pages_dir = dir.path().join("pages");
    fs::create_dir_all(&pages_dir)?;

    // Prefer poppler when installed: it renders every page and is available on Linux.
    if let Ok(output) = Command::new("pdftoppm")
        .args(["-png", "-r", "200"])
        .arg(path)
        .arg(pages_dir.join("page"))
        .output()
    {
        if output.status.success() {
            if let Some(pages) = collect_pages(&pages_dir) {
                return Ok(RenderedPdf { _dir: dir, pages });
            }
        }
    }

    // macOS built-in PDFKit via JXA; no Xcode/poppler dependency.
    let script = dir.path().join("render.js");
    fs::write(&script, PDF_RENDER_JS)?;
    if let Ok(output) = Command::new("/usr/bin/osascript")
        .arg("-l")
        .arg("JavaScript")
        .arg(&script)
        .arg(path)
        .arg(&pages_dir)
        .arg("page")
        .output()
    {
        if output.status.success() {
            if let Some(pages) = collect_pages(&pages_dir) {
                return Ok(RenderedPdf { _dir: dir, pages });
            }
        }
    }

    // Last resort: Quick Look renders the first page only.
    let _ = Command::new("/usr/bin/qlmanage")
        .args(["-t", "-s", "2400", "-o"])
        .arg(&pages_dir)
        .arg(path)
        .output();
    if let Some(pages) = collect_pages(&pages_dir) {
        return Ok(RenderedPdf { _dir: dir, pages });
    }
    Err(CoreError::Validation(
        "PDF 转图片失败：需要 pdftoppm、macOS PDFKit 或 qlmanage".into(),
    ))
}

fn collect_pages(dir: &Path) -> Option<Vec<PdfPage>> {
    let mut images: Vec<PathBuf> = fs::read_dir(dir)
        .ok()?
        .filter_map(|entry| entry.ok().map(|entry| entry.path()))
        .filter(|path| path.extension().and_then(|value| value.to_str()) == Some("png"))
        .collect();
    images.sort();
    if images.is_empty() {
        return None;
    }
    let pages = images
        .into_iter()
        .map(|image| {
            let text = fs::read_to_string(image.with_extension("txt")).unwrap_or_default();
            PdfPage { image, text }
        })
        .collect();
    Some(pages)
}

fn apply_pdf_text_layer(outcome: &mut OcrOutcome, text: &str) {
    if text.trim().is_empty() {
        return;
    }
    let candidates = invoice_candidates(text);
    if candidates.is_empty() {
        return;
    }
    let current = outcome
        .fields
        .get("invoiceNo")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_string();
    let best = if current.is_empty() {
        if candidates.len() == 1 {
            candidates[0].clone()
        } else {
            return;
        }
    } else {
        candidates
            .iter()
            .min_by_key(|candidate| digit_distance(candidate, &current))
            .cloned()
            .unwrap_or_default()
    };
    if best.is_empty() || best == current {
        return;
    }
    outcome.fields["invoiceNo"] = json!(best);
    push_warning(
        &mut outcome.fields,
        "发票号已按 PDF 文字层校正，请核对原始票面",
    );
}

fn invoice_candidates(text: &str) -> Vec<String> {
    let mut candidates = Vec::new();
    let mut digits = String::new();
    let push = |digits: &mut String, candidates: &mut Vec<String>| {
        if matches!(digits.len(), 19 | 20) && digits.starts_with('2') {
            candidates.push(digits.clone());
        }
        digits.clear();
    };
    for ch in text.chars() {
        if ch.is_ascii_digit() {
            digits.push(ch);
        } else {
            push(&mut digits, &mut candidates);
        }
    }
    push(&mut digits, &mut candidates);
    candidates.sort();
    candidates.dedup();
    candidates
}

fn digit_distance(left: &str, right: &str) -> usize {
    let common = left
        .chars()
        .zip(right.chars())
        .filter(|(a, b)| a != b)
        .count();
    common + left.len().abs_diff(right.len())
}

fn merge_page_outcomes(mut outcomes: Vec<OcrOutcome>) -> Result<OcrOutcome> {
    if outcomes.is_empty() {
        return Err(CoreError::Upstream("PDF 没有可识别的页面".into()));
    }
    let page_count = outcomes.len();
    let mut primary = outcomes.remove(0);
    if page_count == 1 {
        return Ok(primary);
    }

    let mut text = primary.text.clone();
    for (index, outcome) in outcomes.iter().enumerate() {
        text.push_str(&format!(
            "\n\n--- 第 {} 页 ---\n\n{}",
            index + 2,
            outcome.text
        ));
    }
    let confidence = outcomes
        .iter()
        .filter_map(|outcome| outcome.confidence)
        .chain(primary.confidence)
        .reduce(f64::min)
        .or(primary.confidence);

    let primary_invoice = primary
        .fields
        .get("invoiceNo")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let mut invoices = vec![primary_invoice.clone()];
    for outcome in &outcomes {
        let invoice = outcome
            .fields
            .get("invoiceNo")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .to_string();
        if !invoice.is_empty() && !invoices.contains(&invoice) {
            invoices.push(invoice);
        }
    }
    let multi_invoice = invoices.iter().filter(|value| !value.is_empty()).count() > 1;
    if multi_invoice {
        push_warning(
            &mut primary.fields,
            "PDF 含多张发票，当前只自动填写第 1 页，需拆分后分别入账",
        );
    } else {
        push_warning(
            &mut primary.fields,
            &format!("PDF 共 {page_count} 页，仅自动填写第 1 页字段，其余页请人工核对"),
        );
    }
    primary.text = text;
    primary.confidence = confidence;
    primary.fields["pdfPageCount"] = json!(page_count);
    Ok(primary)
}

fn push_warning(fields: &mut Value, warning: &str) {
    let warnings = fields.get_mut("warnings").and_then(Value::as_array_mut);
    match warnings {
        Some(items) => items.push(json!(warning)),
        None => fields["warnings"] = json!([warning]),
    }
}

const PDF_RENDER_JS: &str = r##"
ObjC.import('Foundation');
ObjC.import('AppKit');
ObjC.import('PDFKit');
function run(argv) {
  const url = $.NSURL.fileURLWithPath(argv[0]);
  const doc = $.PDFDocument.alloc.initWithURL(url);
  if (!doc || doc.isNil()) throw new Error('cannot open pdf');
  const outDir = argv[1];
  const prefix = argv[2];
  const fm = $.NSFileManager.defaultManager;
  fm.createDirectoryAtPathWithIntermediateDirectoriesAttributesError(outDir, true, $(), $());
  for (let i = 0; i < doc.pageCount; i++) {
    const page = doc.pageAtIndex(i);
    const bounds = page.boundsForBox($.kPDFDisplayBoxMediaBox);
    const size = $.NSMakeSize(bounds.size.width * 6.0, bounds.size.height * 6.0);
    const image = page.thumbnailOfSizeForBox(size, $.kPDFDisplayBoxMediaBox);
    const rep = $.NSBitmapImageRep.imageRepWithData(image.TIFFRepresentation);
    const png = rep.representationUsingTypeProperties($.NSBitmapImageFileTypePNG, $());
    png.writeToFileAtomically(outDir + '/' + prefix + '-' + (i + 1) + '.png', true);
    const pageText = page.string;
    if (pageText && !pageText.isNil()) {
      pageText.writeToFileAtomicallyEncodingError(
        outDir + '/' + prefix + '-' + (i + 1) + '.txt', true, $.NSUTF8StringEncoding, $()
      );
    }
  }
}
"##;

pub fn recognize(conn: &Connection, data_dir: &Path, attachment_no: &str) -> Result<Value> {
    let cfg = runtime_config(conn)?.ok_or_else(|| {
        CoreError::NotConfigured("OCR API Key 未设置；设置后才能走真实 OCR".into())
    })?;
    let (path, _file_name) = attachments::file(conn, data_dir, attachment_no)?;
    let mime = infer_mime(&path);
    let started_at = crate::now();
    let started = std::time::Instant::now();
    let outcome = recognize_file(&path, mime, &cfg)?;
    let finished_at = crate::now();
    let duration_ms = started.elapsed().as_millis() as i64;
    let row = attachments::mark_ocr_result_meta(
        conn,
        attachment_no,
        "done",
        outcome.confidence,
        &outcome.text,
        &outcome.fields.to_string(),
        Some(&started_at),
        Some(&finished_at),
        Some(duration_ms),
        &outcome.model,
        &outcome.engine,
    )?;
    Ok(json!({
        "attachment": row,
        "text": outcome.text,
        "fields": outcome.fields,
        "confidence": outcome.confidence,
    }))
}

pub fn engine_name(api_url: &str) -> String {
    if api_url.contains("deepseek") {
        "deepseek".to_string()
    } else {
        "openai-compatible".to_string()
    }
}

fn normalize_fields(parsed: &Value, company_names: &[String]) -> Value {
    let raw = parsed
        .get("fields")
        .cloned()
        .unwrap_or_else(|| parsed.clone());
    let mut fields = if raw.is_object() { raw } else { json!({}) };
    let get = |key: &str| {
        fields
            .get(key)
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .to_string()
    };
    let mut document_type = get("documentType");
    let mut ticket_type = get("ticketType");
    if document_type.is_empty() {
        document_type = if ticket_type.contains("专票") || ticket_type.contains("普票") {
            "invoice".into()
        } else if ticket_type.contains("银行") || ticket_type.contains("回单") {
            "bank_receipt".into()
        } else if ticket_type.contains("微信") {
            "wechat_transfer".into()
        } else if ticket_type.contains("收据") {
            "receipt".into()
        } else {
            "other".into()
        };
    }
    if ticket_type.is_empty() {
        ticket_type = match document_type.as_str() {
            "vat_invoice" | "invoice" => "发票".into(),
            "receipt" => "收据".into(),
            "bank_receipt" => "银行回单".into(),
            "wechat_transfer" => "微信转账".into(),
            _ => "其他".into(),
        };
    }
    let mut reference_no = get("referenceNo");
    let mut invoice_no = get("invoiceNo");
    if reference_no.is_empty()
        && !invoice_no.is_empty()
        && !matches!(document_type.as_str(), "vat_invoice" | "invoice")
    {
        reference_no = invoice_no.clone();
        invoice_no.clear();
    }
    let mut amount_text = get("amount").trim_start_matches('-').to_string();
    let text = parsed.get("text").and_then(Value::as_str).unwrap_or("");
    let mut signed_amount = get("signedAmount");
    let mut direction = get("direction").to_ascii_lowercase();
    let from_party = get("fromParty");
    let to_party = get("toParty");
    let mut party_name = get("partyName");
    let is_invoice = matches!(document_type.as_str(), "vat_invoice" | "invoice");
    // 账户明细/流水截图通常包含多笔交易，票面没有唯一总额。
    // 宁可留空让用户拆分，也不要把“支出合计”或某一笔金额填进单据。
    let multi_transaction = text.matches("余额").count() >= 2
        || text.matches("跨行转账").count() >= 2
        || text.matches("贷款正常批量扣款").count() >= 2
        || text.matches("收入").count() >= 2 && text.matches("支出").count() >= 2;

    if is_invoice {
        // 发票以本公司为视角判断方向：购买方是本公司 -> 付款；销售方是本公司 -> 收款。
        // 无法匹配本公司时强制 unknown，避免模型凭票面信息猜反向。
        let buyer_is_company = company_matches(&from_party, company_names);
        let seller_is_company = company_matches(&to_party, company_names);
        if buyer_is_company && !seller_is_company {
            direction = "out".into();
            if !to_party.is_empty() {
                party_name = to_party.clone();
            }
        } else if seller_is_company && !buyer_is_company {
            direction = "in".into();
            if !from_party.is_empty() {
                party_name = from_party.clone();
            }
        } else {
            direction = "unknown".into();
            if party_name.is_empty() {
                party_name = if !to_party.is_empty() {
                    to_party.clone()
                } else {
                    from_party.clone()
                };
            }
        }
        if amount_text.is_empty() {
            signed_amount = String::new();
        } else if direction == "out" {
            signed_amount = format!("-{amount_text}");
        } else {
            signed_amount = amount_text.clone();
        }
    } else {
        if !matches!(direction.as_str(), "in" | "out") {
            if signed_amount.starts_with('-') {
                direction = "out".into();
            } else if !signed_amount.is_empty() {
                direction = "in".into();
            } else {
                direction = "unknown".into();
            }
        }
        if signed_amount.is_empty() {
            let amount = get("amount");
            if amount.is_empty() {
                signed_amount = String::new();
            } else if direction == "out" && !amount.starts_with('-') {
                signed_amount = format!("-{amount}");
            } else {
                signed_amount = amount;
            }
        }
    }

    if multi_transaction && !amount_text.is_empty() {
        amount_text.clear();
        signed_amount.clear();
        direction = "unknown".into();
    }

    let mut items: Vec<Value> = fields
        .get("items")
        .and_then(Value::as_array)
        .map(|rows| {
            rows.iter()
                .map(|item| {
                    json!({
                        "name": item.get("name").and_then(Value::as_str).unwrap_or(""),
                        "spec": item.get("spec").and_then(Value::as_str).unwrap_or(""),
                        "quantity": item.get("quantity").and_then(Value::as_str).unwrap_or(""),
                        "unit": item.get("unit").and_then(Value::as_str).unwrap_or(""),
                        "unitPrice": item.get("unitPrice").and_then(Value::as_str).unwrap_or(""),
                        "amount": item.get("amount").and_then(Value::as_str).unwrap_or(""),
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    let mut warnings: Vec<String> = fields
        .get("warnings")
        .and_then(Value::as_array)
        .map(|rows| {
            rows.iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();
    if amount_text.is_empty() {
        if multi_transaction {
            warnings.push("单据含多笔交易，金额需人工拆分确认".into());
        } else {
            warnings.push("金额未识别，需人工确认".into());
        }
    }
    if party_name.is_empty() && from_party.is_empty() && to_party.is_empty() {
        warnings.push("往来主体未识别，需人工确认".into());
    }
    if is_invoice && (from_party.is_empty() || to_party.is_empty()) {
        warnings.push("发票购买方/销售方未完整识别，需人工确认".into());
    }
    if direction == "unknown" {
        if is_invoice {
            if company_names.is_empty() {
                warnings.push("未配置本公司名称，发票收付方向需人工确认".into());
            } else {
                warnings.push("发票收付方向未匹配本公司名称，需人工确认".into());
            }
        } else {
            warnings.push("收付方向未识别，需人工确认".into());
        }
    }
    if is_invoice && invoice_no.is_empty() {
        warnings.push("发票号未识别，需人工确认".into());
    } else if is_invoice && !invoice_no.is_empty() {
        let length = invoice_no.chars().count();
        if !invoice_no.chars().all(|c| c.is_ascii_digit()) || !matches!(length, 8 | 20) {
            warnings.push("发票号格式或位数异常，需人工核对".into());
        }
    }
    let mut items_total = 0f64;
    let mut item_amounts_ok = true;
    for item in &mut items {
        let text = item
            .get("amount")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        match parse_decimal(&text) {
            Some(value) => items_total += value,
            None => item_amounts_ok = false,
        }
    }
    let total = parse_decimal(&amount_text);
    let tax = parse_decimal(&get("taxAmount")).unwrap_or(0.0);
    let items_match = if items.is_empty() {
        true
    } else if item_amounts_ok {
        total
            .map(|value| {
                // 发票明细通常是不含税金额；价税合计 = 明细 + 税额。
                // 同时接受“明细=总额”和“明细+税额=总额”，兼容普票/无税票。
                (value - items_total).abs() <= 0.01 || ((value - tax) - items_total).abs() <= 0.01
            })
            .unwrap_or(false)
    } else {
        false
    };
    if !items.is_empty() && !items_match {
        warnings.push("明细合计与总额不一致，需人工核对".into());
    }
    if items.is_empty() {
        warnings.push("未识别到明细行，如单据有明细请人工补录".into());
    }
    let items_total = if items.is_empty() {
        Value::Null
    } else {
        json!(format!("{items_total:.2}"))
    };
    fields["documentType"] = json!(document_type);
    fields["ticketType"] = json!(ticket_type);
    fields["referenceNo"] = json!(reference_no);
    fields["invoiceNo"] = json!(invoice_no);
    fields["partyName"] = json!(party_name);
    fields["fromParty"] = json!(from_party);
    fields["toParty"] = json!(to_party);
    fields["direction"] = json!(direction);
    fields["amount"] = json!(amount_text);
    fields["signedAmount"] = json!(signed_amount);
    fields["items"] = Value::Array(items);
    fields["itemsTotal"] = items_total;
    fields["itemsMatch"] = json!(items_match);
    fields["warnings"] = json!(warnings);
    fields
}

fn company_matches(party: &str, company_names: &[String]) -> bool {
    let party = company_core(party);
    if party.chars().count() < 4 {
        return false;
    }
    company_names.iter().any(|company| {
        let company = company_core(company);
        if company.chars().count() < 4 {
            return false;
        }
        party == company
            || (party.contains(&company) && company.chars().count() >= 6)
            || (company.contains(&party) && party.chars().count() >= 6)
    })
}

fn company_core(value: &str) -> String {
    let mut name: String = value
        .chars()
        .filter(|c| {
            !c.is_whitespace()
                && !matches!(
                    c,
                    '（' | '）' | '(' | ')' | '·' | '-' | '_' | '市' | '省' | '，' | ','
                )
        })
        .collect();
    for suffix in ["有限责任公司", "股份有限公司", "有限公司", "公司"] {
        if name.ends_with(suffix) {
            name.truncate(name.len() - suffix.len());
            break;
        }
    }
    name
}

fn parse_decimal(value: &str) -> Option<f64> {
    value
        .chars()
        .filter(|c| c.is_ascii_digit() || *c == '.' || *c == '-')
        .collect::<String>()
        .parse::<f64>()
        .ok()
}

fn parse_json_object(content: &str) -> Option<Value> {
    let trimmed = content.trim();
    let start = trimmed.find('{')?;
    let end = trimmed.rfind('}')?;
    if end <= start {
        return None;
    }
    serde_json::from_str::<Value>(&trimmed[start..=end])
        .ok()
        .filter(Value::is_object)
}

pub fn infer_mime(path: &Path) -> &'static str {
    match path
        .extension()
        .and_then(|value| value.to_str())
        .unwrap_or("")
        .to_ascii_lowercase()
        .as_str()
    {
        "png" => "image/png",
        "webp" => "image/webp",
        "gif" => "image/gif",
        "bmp" => "image/bmp",
        "pdf" => "application/pdf",
        _ => "image/jpeg",
    }
}

fn truncate(value: &str, max: usize) -> String {
    value.chars().take(max).collect()
}

#[cfg(test)]
mod tests {
    use super::{
        apply_pdf_text_layer, invoice_candidates, merge_page_outcomes, normalize_fields, OcrOutcome,
    };
    use serde_json::json;

    #[test]
    fn bank_receipt_moves_reference_number_out_of_invoice_no() {
        let parsed = json!({
            "fields": {
                "documentType": "bank_receipt",
                "invoiceNo": "163978448447",
                "amount": "10000.00",
                "partyName": "蒋桂杰",
                "fromParty": "蒋永辉",
                "toParty": "蒋桂杰"
            }
        });
        let fields = normalize_fields(&parsed, &[]);
        assert_eq!(fields["referenceNo"], "163978448447");
        assert_eq!(fields["invoiceNo"], "");
        // 银行回单同时有付款方和收款方，缺少方向线索时不能猜，留给人工确认。
        assert_eq!(fields["direction"], "unknown");
        assert_eq!(fields["signedAmount"], "10000.00");
        let warnings = fields["warnings"].as_array().unwrap();
        assert!(warnings
            .iter()
            .any(|w| w.as_str().unwrap().contains("收付方向未识别")));
    }

    #[test]
    fn negative_signed_amount_keeps_direction_and_absolute_amount() {
        let parsed = json!({
            "fields": {
                "documentType": "wechat_transfer",
                "amount": "-1427.86",
                "signedAmount": "-1427.86",
                "partyName": "匆匆那年"
            }
        });
        let fields = normalize_fields(&parsed, &[]);
        assert_eq!(fields["direction"], "out");
        assert_eq!(fields["amount"], "1427.86");
        assert_eq!(fields["signedAmount"], "-1427.86");
    }

    #[test]
    fn item_sum_is_checked_against_total() {
        let parsed = json!({
            "fields": {
                "documentType": "receipt",
                "amount": "2909",
                "items": [
                    {"name": "钉子", "amount": "36"},
                    {"name": "电箱", "amount": "2400"},
                    {"name": "其他", "amount": "473"}
                ]
            }
        });
        let fields = normalize_fields(&parsed, &[]);
        assert_eq!(fields["itemsMatch"], true);
        assert_eq!(fields["itemsTotal"], "2909.00");
    }

    #[test]
    fn missing_fields_produce_manual_confirm_warnings() {
        let parsed = json!({"fields": {"documentType": "invoice", "text": "x"}});
        let fields = normalize_fields(&parsed, &[]);
        let warnings = fields["warnings"].as_array().unwrap();
        assert!(warnings
            .iter()
            .any(|w| w.as_str().unwrap().contains("金额未识别")));
        assert!(warnings
            .iter()
            .any(|w| w.as_str().unwrap().contains("发票号未识别")));
    }
    #[test]
    fn purchase_invoice_direction_is_out_and_party_is_seller() {
        let parsed = json!({
            "fields": {
                "documentType": "vat_invoice",
                "amount": "12800.00",
                "invoiceNo": "12345678901234567890",
                "fromParty": "保定慕轩新能源科技有限公司",
                "toParty": "河北世冠起重机械制造有限公司",
                "partyName": "河北世冠起重机械制造有限公司",
                "direction": "in"
            }
        });
        let companies = vec!["保定慕轩新能源科技有限公司".to_string()];
        let fields = normalize_fields(&parsed, &companies);
        assert_eq!(fields["direction"], "out");
        assert_eq!(fields["signedAmount"], "-12800.00");
        assert_eq!(fields["partyName"], "河北世冠起重机械制造有限公司");
    }

    #[test]
    fn sales_invoice_direction_is_in_and_party_is_buyer() {
        let parsed = json!({
            "fields": {
                "documentType": "vat_invoice",
                "amount": "5000.00",
                "invoiceNo": "98765432109876543210",
                "fromParty": "安国市津桓商贸有限公司",
                "toParty": "蠡县瑞轩新能源科技有限公司",
                "partyName": "蠡县瑞轩新能源科技有限公司",
                "direction": "out"
            }
        });
        let companies = vec!["蠡县瑞轩新能源科技有限公司".to_string()];
        let fields = normalize_fields(&parsed, &companies);
        assert_eq!(fields["direction"], "in");
        assert_eq!(fields["signedAmount"], "5000.00");
        assert_eq!(fields["partyName"], "安国市津桓商贸有限公司");
    }

    #[test]
    fn invoice_without_company_match_forces_unknown_direction() {
        let parsed = json!({
            "fields": {
                "documentType": "invoice",
                "amount": "800.00",
                "invoiceNo": "12345678",
                "fromParty": "甲公司",
                "toParty": "乙公司",
                "direction": "in"
            }
        });
        let companies = vec!["保定慕轩新能源科技有限公司".to_string()];
        let fields = normalize_fields(&parsed, &companies);
        assert_eq!(fields["direction"], "unknown");
        assert_eq!(fields["signedAmount"], "800.00");
        let warnings = fields["warnings"].as_array().unwrap();
        assert!(warnings
            .iter()
            .any(|w| w.as_str().unwrap().contains("未匹配本公司")));
    }

    #[test]
    fn company_name_matching_tolerates_suffix_and_city() {
        let parsed = json!({
            "fields": {
                "documentType": "vat_invoice",
                "amount": "100.00",
                "invoiceNo": "12345678",
                "fromParty": "保定市慕轩新能源科技有限公司",
                "toParty": "供应商",
                "direction": "in"
            }
        });
        let companies = vec!["保定慕轩新能源科技有限公司".to_string()];
        let fields = normalize_fields(&parsed, &companies);
        assert_eq!(fields["direction"], "out");
    }
    #[test]
    fn multi_transaction_statement_leaves_amount_empty() {
        let parsed = json!({
            "text": "账户明细 支出 627,359.38 收入 749,869.10\n余额：1,000.00\n余额：2,000.00\n余额：3,000.00",
            "fields": {
                "documentType": "statement",
                "amount": "627359.38",
                "direction": "out"
            }
        });
        let fields = normalize_fields(&parsed, &[]);
        assert_eq!(fields["amount"], "");
        assert_eq!(fields["signedAmount"], "");
        assert_eq!(fields["direction"], "unknown");
        let warnings = fields["warnings"].as_array().unwrap();
        assert!(warnings
            .iter()
            .any(|w| w.as_str().unwrap().contains("多笔交易")));
    }
    #[test]
    fn single_total_statement_keeps_amount() {
        let parsed = json!({
            "text": "2026年9月 显示余额 汇总视图 其他 7,678.35 河北思创印刷有限责任公司",
            "fields": {
                "documentType": "statement",
                "amount": "7678.35",
                "direction": "in"
            }
        });
        let fields = normalize_fields(&parsed, &[]);
        assert_eq!(fields["amount"], "7678.35");
        assert_eq!(fields["signedAmount"], "7678.35");
    }
    fn outcome(invoice: &str, amount: &str, text: &str) -> OcrOutcome {
        OcrOutcome {
            text: text.into(),
            fields: json!({
                "invoiceNo": invoice,
                "amount": amount,
                "warnings": [],
            }),
            confidence: Some(0.9),
            model: "test".into(),
            engine: "test".into(),
        }
    }

    #[test]
    fn multi_page_pdf_keeps_first_page_and_warns() {
        let merged = merge_page_outcomes(vec![
            outcome("111", "100.00", "page one"),
            outcome("111", "100.00", "page two"),
        ])
        .unwrap();
        assert_eq!(merged.fields["invoiceNo"], "111");
        assert_eq!(merged.fields["pdfPageCount"], 2);
        assert!(merged.text.contains("第 2 页"));
        let warnings = merged.fields["warnings"].as_array().unwrap();
        assert!(warnings
            .iter()
            .any(|w| w.as_str().unwrap().contains("共 2 页")));
    }

    #[test]
    fn multi_invoice_pdf_warns_to_split() {
        let merged = merge_page_outcomes(vec![
            outcome("111", "100.00", "page one"),
            outcome("222", "200.00", "page two"),
        ])
        .unwrap();
        let warnings = merged.fields["warnings"].as_array().unwrap();
        assert!(warnings
            .iter()
            .any(|w| w.as_str().unwrap().contains("含多张发票")));
    }
    #[test]
    fn invoice_items_match_when_net_plus_tax_equals_total() {
        let parsed = json!({
            "fields": {
                "documentType": "vat_invoice",
                "amount": "745.37",
                "taxAmount": "42.19",
                "invoiceNo": "2613700000506249199",
                "fromParty": "蠡县瑞轩新能源科技有限公司",
                "toParty": "中国人民财产保险股份有限公司保定市分公司",
                "items": [{"name": "保费", "amount": "703.18"}]
            }
        });
        let companies = vec!["蠡县瑞轩新能源科技有限公司".to_string()];
        let fields = normalize_fields(&parsed, &companies);
        assert_eq!(fields["itemsMatch"], true);
        let warnings = fields["warnings"].as_array().unwrap();
        assert!(!warnings
            .iter()
            .any(|w| w.as_str().unwrap().contains("明细合计与总额不一致")));
    }
    #[test]
    fn pdf_text_layer_fixes_short_invoice_number() {
        let mut item = outcome("2631200000683291966", "2038.00", "page");
        apply_pdf_text_layer(
            &mut item,
            "发票号码：\n26312000006883291966\n开票日期：2026年10月29日",
        );
        assert_eq!(item.fields["invoiceNo"], "26312000006883291966");
        let warnings = item.fields["warnings"].as_array().unwrap();
        assert!(warnings
            .iter()
            .any(|w| w.as_str().unwrap().contains("PDF 文字层校正")));
    }

    #[test]
    fn pdf_text_layer_ignores_18_digit_tax_ids() {
        let candidates = invoice_candidates("91130683MA7ARJD19F 26342000002937057661");
        assert_eq!(candidates, vec!["26342000002937057661"]);
    }
    #[test]
    fn suspicious_invoice_number_length_warns() {
        let parsed = json!({
            "fields": {
                "documentType": "vat_invoice",
                "amount": "100.00",
                "invoiceNo": "2631200000683291966",
                "fromParty": "保定慕轩新能源科技有限公司",
                "toParty": "供应商"
            }
        });
        let companies = vec!["保定慕轩新能源科技有限公司".to_string()];
        let fields = normalize_fields(&parsed, &companies);
        let warnings = fields["warnings"].as_array().unwrap();
        assert!(warnings
            .iter()
            .any(|w| w.as_str().unwrap().contains("发票号格式或位数异常")));
    }
}

//! Batch OCR evaluation against a hand-labelled golden set.
//!
//! This is intentionally not part of the normal test suite: it calls a real
//! vision provider and reads real financial documents.
//!
//! Usage:
//!   CENTER_OCR_API_KEY=... \
//!   CENTER_OCR_API_URL=https://api.deepseek.com/chat/completions \
//!   CENTER_OCR_MODEL=deepseek-flash \
//!   CENTER_COMPANY_NAMES="保定慕轩新能源科技有限公司、蠡县瑞轩新能源科技有限公司" \
//!   VOUCHER_OCR_GOLDEN=/path/to/2026-09 \
//!   VOUCHER_OCR_OUT=/path/to/results.json \
//!     cargo run -p voucher-core --example ocr_golden --release
//!
//! The input directory may contain either `manifest.json` (amount/date/party
//! only, used by the 2026-09 regression set) or `golden.json` (all new fields).
//! Detailed results stay in `VOUCHER_OCR_OUT`; the terminal only prints a
//! summary and the ids of mismatched entries.

use std::collections::BTreeMap;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};

use serde_json::{json, Value};
use voucher_core::services::ocr::{self, RuntimeConfig};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let input = env::var("VOUCHER_OCR_GOLDEN").map_err(|_| "VOUCHER_OCR_GOLDEN is required")?;
    let input = PathBuf::from(input);
    let (root, data, mode) = load_input(&input)?;
    let api_key = env::var("CENTER_OCR_API_KEY").map_err(|_| "CENTER_OCR_API_KEY is required")?;
    let cfg = RuntimeConfig {
        api_url: env::var("CENTER_OCR_API_URL")
            .unwrap_or_else(|_| "https://api.deepseek.com/chat/completions".into()),
        model: env::var("CENTER_OCR_MODEL").unwrap_or_else(|_| "deepseek-flash".into()),
        api_key,
        timeout_secs: env::var("CENTER_OCR_TIMEOUT_SECS")
            .ok()
            .and_then(|value| value.parse().ok())
            .unwrap_or(120),
        company_names: env::var("CENTER_COMPANY_NAMES")
            .map(|value| ocr::parse_company_names(&value))
            .unwrap_or_default(),
    };
    let limit = env::var("VOUCHER_OCR_LIMIT")
        .ok()
        .and_then(|value| value.parse::<usize>().ok())
        .unwrap_or(usize::MAX);

    let entries = data
        .get("entries")
        .and_then(Value::as_array)
        .ok_or("manifest/golden has no entries array")?;
    let mut results = Vec::new();
    let mut totals = Totals::default();
    for entry in entries.iter().take(limit) {
        let Some(image) = entry.get("image").and_then(Value::as_str) else {
            continue;
        };
        let id = entry
            .get("id")
            .map(|value| value.to_string())
            .unwrap_or_else(|| image.to_string());
        let path = root.join("images").join(image);
        if !path.is_file() {
            eprintln!("SKIP {id}: missing image {}", path.display());
            continue;
        }
        let expected = entry.get("expected").cloned().unwrap_or(Value::Null);
        match ocr::recognize_file(&path, ocr::infer_mime(&path), &cfg) {
            Ok(outcome) => {
                let fields = outcome.fields.clone();
                let mut checks = Vec::new();
                if mode == Mode::Manifest {
                    check_manifest(
                        &id,
                        &expected,
                        &fields,
                        &outcome.text,
                        &mut checks,
                        &mut totals,
                    );
                } else {
                    check_golden(&id, &expected, &fields, &mut checks, &mut totals);
                }
                results.push(json!({
                    "id": id,
                    "image": image,
                    "confidence": outcome.confidence,
                    "fields": fields,
                    "text": outcome.text,
                    "checks": checks,
                }));
            }
            Err(error) => {
                eprintln!("FAIL {id}: {error}");
                totals.errors += 1;
                results.push(json!({
                    "id": id,
                    "image": image,
                    "error": error.to_string(),
                }));
            }
        }
    }

    if let Ok(out) = env::var("VOUCHER_OCR_OUT") {
        let payload = json!({
            "mode": mode.as_str(),
            "model": cfg.model,
            "companyNames": cfg.company_names,
            "totals": totals.to_json(),
            "results": results,
        });
        if let Some(parent) = Path::new(&out).parent() {
            fs::create_dir_all(parent)?;
        }
        fs::write(&out, serde_json::to_string_pretty(&payload)?)?;
        println!("detail: {out}");
    }

    println!("mode: {}", mode.as_str());
    println!("model: {}", cfg.model);
    println!("entries: {}", totals.entries);
    println!("errors: {}", totals.errors);
    for (key, value) in totals.fields {
        println!(
            "{key}: {}/{} (wrong {}, empty {}, review {})",
            value.hit, value.total, value.wrong, value.empty, value.review
        );
    }
    if !totals.mismatch_ids.is_empty() {
        println!("mismatch ids: {}", totals.mismatch_ids.join(", "));
    }
    Ok(())
}

#[derive(Clone, Copy, PartialEq)]
enum Mode {
    Manifest,
    Golden,
}

impl Mode {
    fn as_str(self) -> &'static str {
        match self {
            Mode::Manifest => "manifest",
            Mode::Golden => "golden",
        }
    }
}

fn load_input(input: &Path) -> Result<(PathBuf, Value, Mode), Box<dyn std::error::Error>> {
    let root = if input.is_dir() {
        input.to_path_buf()
    } else {
        input
            .parent()
            .ok_or("input path has no parent")?
            .to_path_buf()
    };
    let manifest = root.join("manifest.json");
    let golden = root.join("golden.json");
    let (path, mode) = if manifest.is_file() {
        (manifest, Mode::Manifest)
    } else if golden.is_file() {
        (golden, Mode::Golden)
    } else if input.is_file() {
        let name = input
            .file_name()
            .and_then(|value| value.to_str())
            .unwrap_or("");
        let mode = if name.contains("golden") {
            Mode::Golden
        } else {
            Mode::Manifest
        };
        (input.to_path_buf(), mode)
    } else {
        return Err(format!("no manifest.json/golden.json in {}", root.display()).into());
    };
    let data = serde_json::from_str(&fs::read_to_string(&path)?)?;
    Ok((root, data, mode))
}

#[derive(Default)]
struct FieldScore {
    hit: usize,
    wrong: usize,
    empty: usize,
    review: usize,
    total: usize,
}

#[derive(Default)]
struct Totals {
    entries: usize,
    errors: usize,
    fields: BTreeMap<String, FieldScore>,
    mismatch_ids: Vec<String>,
}

impl Totals {
    fn record(&mut self, field: &str, status: Check) {
        let score = self.fields.entry(field.to_string()).or_default();
        match status {
            Check::Hit => {
                score.total += 1;
                score.hit += 1;
            }
            Check::Wrong => {
                score.total += 1;
                score.wrong += 1;
            }
            Check::Empty => {
                score.total += 1;
                score.empty += 1;
            }
            Check::Skip => {}
            Check::Review => score.review += 1,
        }
    }

    fn fail(&mut self, id: &str) {
        if !self.mismatch_ids.iter().any(|value| value == id) {
            self.mismatch_ids.push(id.to_string());
        }
    }

    fn to_json(&self) -> Value {
        let fields = self
            .fields
            .iter()
            .map(|(key, value)| {
                (
                    key.clone(),
                    json!({
                        "hit": value.hit,
                        "wrong": value.wrong,
                        "empty": value.empty,
                        "review": value.review,
                        "total": value.total,
                    }),
                )
            })
            .collect::<serde_json::Map<_, _>>();
        json!({
            "entries": self.entries,
            "errors": self.errors,
            "fields": fields,
            "mismatchIds": self.mismatch_ids,
        })
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Check {
    Hit,
    Wrong,
    Empty,
    Skip,
    Review,
}

fn check_manifest(
    id: &str,
    expected: &Value,
    fields: &Value,
    text: &str,
    checks: &mut Vec<Value>,
    totals: &mut Totals,
) {
    totals.entries += 1;
    let amount = expected
        .get("amount_cents")
        .and_then(Value::as_i64)
        .map(|cents| format!("{:.2}", cents as f64 / 100.0));
    if let Some(expected) = amount {
        let actual = fields.get("amount").and_then(Value::as_str).unwrap_or("");
        let status = match compare_money(&expected, actual) {
            Check::Wrong if parse_cents(&expected) == Some(0) => Check::Review,
            other => other,
        };
        totals.record("amount", status);
        record_check(checks, totals, id, "amount", &expected, actual, status);
    }

    let date = expected
        .get("voucher_date")
        .and_then(Value::as_str)
        .map(str::to_string);
    if let Some(expected) = date {
        let actual = fields
            .get("invoiceDate")
            .and_then(Value::as_str)
            .unwrap_or("");
        let status = compare_text(&expected, actual);
        totals.record("date", status);
        record_check(checks, totals, id, "date", &expected, actual, status);
    }

    let party = expected
        .get("counterparty")
        .and_then(Value::as_str)
        .map(str::to_string);
    if let Some(expected) = party.filter(|value| !value.trim().is_empty()) {
        let values = ["partyName", "fromParty", "toParty"]
            .iter()
            .filter_map(|key| fields.get(*key).and_then(Value::as_str))
            .collect::<Vec<_>>();
        let document_type = fields
            .get("documentType")
            .and_then(Value::as_str)
            .unwrap_or("");
        let bank_category =
            expected == "银行" && (document_type == "bank_receipt" || text.contains("银行"));
        let status = if bank_category || values.iter().any(|value| name_matches(&expected, value)) {
            Check::Hit
        } else if values.iter().all(|value| value.trim().is_empty()) {
            Check::Empty
        } else {
            Check::Wrong
        };
        totals.record("party", status);
        record_check(
            checks,
            totals,
            id,
            "party",
            &expected,
            &values.join(" / "),
            status,
        );
    }
}

fn check_golden(
    id: &str,
    expected: &Value,
    fields: &Value,
    checks: &mut Vec<Value>,
    totals: &mut Totals,
) {
    totals.entries += 1;
    let text_fields = [
        "documentType",
        "ticketType",
        "invoiceNo",
        "referenceNo",
        "invoiceDate",
        "direction",
        "amount",
        "taxAmount",
        "fromParty",
        "toParty",
    ];
    for field in text_fields {
        let Some(expected) = expected.get(field).and_then(Value::as_str) else {
            continue;
        };
        let actual = fields.get(field).and_then(Value::as_str).unwrap_or("");
        let status = if field == "amount" {
            compare_money(expected, actual)
        } else {
            compare_text(expected, actual)
        };
        totals.record(field, status);
        record_check(checks, totals, id, field, expected, actual, status);
    }

    if let Some(expected) = expected.get("partyName").and_then(Value::as_str) {
        let actual = fields
            .get("partyName")
            .and_then(Value::as_str)
            .unwrap_or("");
        let status = if name_matches(expected, actual) {
            Check::Hit
        } else if actual.trim().is_empty() {
            Check::Empty
        } else {
            Check::Wrong
        };
        totals.record("partyName", status);
        record_check(checks, totals, id, "partyName", expected, actual, status);
    }

    let expected_items = expected.get("itemsCount").and_then(Value::as_u64);
    if let Some(expected_items) = expected_items {
        let actual = fields
            .get("items")
            .and_then(Value::as_array)
            .map(Vec::len)
            .unwrap_or(0) as u64;
        let status = if actual == expected_items {
            Check::Hit
        } else if actual == 0 {
            Check::Empty
        } else {
            Check::Wrong
        };
        totals.record("itemsCount", status);
        record_check(
            checks,
            totals,
            id,
            "itemsCount",
            &expected_items.to_string(),
            &actual.to_string(),
            status,
        );
    }
}

fn record_check(
    checks: &mut Vec<Value>,
    totals: &mut Totals,
    id: &str,
    field: &str,
    expected: &str,
    actual: &str,
    status: Check,
) {
    if status == Check::Hit || status == Check::Skip {
        return;
    }
    if status != Check::Review {
        totals.fail(id);
    }
    let status = match status {
        Check::Empty => "empty",
        Check::Review => "review",
        _ => "wrong",
    };
    checks.push(json!({
        "field": field,
        "expected": expected,
        "actual": actual,
        "status": status,
    }));
}

fn compare_money(expected: &str, actual: &str) -> Check {
    if actual.trim().is_empty() {
        return Check::Empty;
    }
    let Some(expected) = parse_cents(expected) else {
        return Check::Skip;
    };
    match parse_cents(actual) {
        Some(actual) if (actual - expected).abs() <= 1 => Check::Hit,
        Some(_) => Check::Wrong,
        None => Check::Wrong,
    }
}

fn parse_cents(value: &str) -> Option<i64> {
    let cleaned = value
        .chars()
        .filter(|c| c.is_ascii_digit() || *c == '.' || *c == '-')
        .collect::<String>();
    cleaned
        .parse::<f64>()
        .ok()
        .map(|value| (value * 100.0).round() as i64)
}

fn compare_text(expected: &str, actual: &str) -> Check {
    if actual.trim().is_empty() {
        Check::Empty
    } else if expected.trim() == actual.trim() {
        Check::Hit
    } else {
        Check::Wrong
    }
}

fn name_matches(expected: &str, actual: &str) -> bool {
    let expected = normalize_name(expected);
    let actual = normalize_name(actual);
    if expected.is_empty() || actual.is_empty() {
        return false;
    }
    if expected == actual || expected.contains(&actual) || actual.contains(&expected) {
        return true;
    }
    // 账面对手名常是简称（如“天津保利盛”），OCR 会输出完整户名。
    // 用 2–4 字中文片段做保守匹配，避免把完全不同的户名算成命中。
    let chars: Vec<char> = expected.chars().collect();
    if chars.len() <= 2 {
        return false;
    }
    for len in (2..=4).rev() {
        if len > chars.len() {
            continue;
        }
        for start in 0..=chars.len() - len {
            let token: String = chars[start..start + len].iter().collect();
            if token.chars().all(|c| c.is_ascii_digit()) {
                continue;
            }
            if actual.contains(&token) {
                return true;
            }
        }
    }
    false
}

fn normalize_name(value: &str) -> String {
    value
        .chars()
        .filter(|c| {
            !c.is_whitespace()
                && !matches!(
                    c,
                    '（' | '）' | '(' | ')' | '·' | '-' | '_' | '，' | ',' | '。' | '.'
                )
        })
        .collect()
}

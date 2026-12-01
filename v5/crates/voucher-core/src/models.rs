use serde::{Deserialize, Serialize};

#[derive(Debug, thiserror::Error)]
pub enum CoreError {
    #[error("database error: {0}")]
    Sql(#[from] rusqlite::Error),
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
    #[error("json error: {0}")]
    Json(#[from] serde_json::Error),
    #[error("not found: {0}")]
    NotFound(String),
    #[error("conflict: {0}")]
    Conflict(String),
    #[error("validation: {0}")]
    Validation(String),
    #[error("not configured: {0}")]
    NotConfigured(String),
    #[error("upstream: {0}")]
    Upstream(String),
    #[error("unsupported old schema v{0}; open the archived v4 app instead")]
    OldSchema(i64),
    #[error("unsupported future schema v{0}")]
    FutureSchema(i64),
}

pub type Result<T> = std::result::Result<T, CoreError>;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Page<T> {
    pub items: Vec<T>,
    pub total: i64,
    pub page: i64,
    pub page_size: i64,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DocumentFilter {
    pub q: Option<String>,
    pub status: Option<String>,
    pub period: Option<String>,
    pub doc_kind: Option<String>,
    pub direction: Option<String>,
    pub biz_type: Option<String>,
    pub dest: Option<String>,
    pub party_no: Option<String>,
    pub project_no: Option<String>,
    pub page: Option<i64>,
    pub page_size: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DocumentRow {
    pub id: i64,
    pub doc_no: String,
    pub doc_date: String,
    pub period: String,
    pub doc_kind: String,
    pub direction: String,
    pub biz_type: String,
    pub dest: String,
    pub party_no: String,
    pub party_name: String,
    pub project_no: String,
    pub project_name: String,
    pub amount_cents: i64,
    pub adj_cents: i64,
    pub adj_reason: String,
    pub net_cents: i64,
    pub settled_cents: i64,
    pub unsettled_cents: i64,
    pub settlement_status: String,
    pub summary: String,
    pub material_name: String,
    pub quantity: f64,
    pub unit: String,
    pub ticket_type: String,
    pub invoice_no: String,
    pub invoice_date: String,
    pub status: String,
    pub biz_domain: String,
    pub archive_name: String,
    pub named_at: String,
    pub page_count: i64,
    pub attachment_count: i64,
    pub ocr_status: String,
    pub gl_status: String,
    pub journal_no: String,
    pub source: String,
    pub import_batch_no: String,
    pub note: String,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DocumentInput {
    pub doc_date: Option<String>,
    pub doc_kind: Option<String>,
    pub direction: Option<String>,
    pub biz_type: Option<String>,
    pub dest: Option<String>,
    pub party_no: Option<String>,
    pub project_no: Option<String>,
    pub amount_cents: Option<i64>,
    pub adj_cents: Option<i64>,
    pub adj_reason: Option<String>,
    pub summary: Option<String>,
    pub material_name: Option<String>,
    pub quantity: Option<f64>,
    pub unit: Option<String>,
    pub ticket_type: Option<String>,
    pub invoice_no: Option<String>,
    pub invoice_date: Option<String>,
    pub archive_name: Option<String>,
    pub page_count: Option<i64>,
    pub note: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PaymentRow {
    pub id: i64,
    pub payment_no: String,
    pub direction: String,
    pub pay_date: String,
    pub period: String,
    pub account: String,
    pub amount_cents: i64,
    pub allocated_cents: i64,
    pub unallocated_cents: i64,
    pub allocation_status: String,
    pub party_no: String,
    pub party_name: String,
    pub project_no: String,
    pub project_name: String,
    pub archive_status: String,
    pub note: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PaymentInput {
    pub direction: String,
    pub pay_date: String,
    pub account: Option<String>,
    pub amount_cents: i64,
    pub party_no: Option<String>,
    pub project_no: Option<String>,
    pub note: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SettlementRow {
    pub settlement_no: String,
    pub seq: i64,
    pub document_no: String,
    pub payment_no: String,
    pub amount_cents: i64,
    pub period: String,
    pub voided_at: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AllocationInput {
    pub document_no: String,
    pub amount_cents: i64,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SettlementInput {
    pub payment_no: String,
    pub allocations: Vec<AllocationInput>,
    pub note: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PartyRow {
    pub party_no: String,
    pub code: String,
    pub name: String,
    pub category: String,
    pub roles: Vec<String>,
    pub tax_no: String,
    pub contact: String,
    pub phone: String,
    pub receivable_cents: i64,
    pub received_cents: i64,
    pub payable_cents: i64,
    pub paid_cents: i64,
    pub net_cents: i64,
    pub status: String,
    pub projects: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectRow {
    pub project_no: String,
    pub code: String,
    pub name: String,
    pub r#type: String,
    pub year: i64,
    pub customer: String,
    pub capacity_kw: f64,
    pub contract_amount_cents: i64,
    pub revenue_cents: i64,
    pub cost_cents: i64,
    pub gross_cents: i64,
    pub investment_cents: i64,
    pub recovery_rate: f64,
    pub status: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MeterRow {
    pub meter_no: String,
    pub meter_name: String,
    pub project_no: String,
    pub project_name: String,
    pub price: f64,
    pub ratio: f64,
    pub last_period: String,
    pub energy_kwh: f64,
    pub fee_cents: i64,
    pub share_ratio: f64,
    pub variance_cents: i64,
    pub status: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct JournalLine {
    pub account_code: String,
    pub account_name: String,
    pub debit_cents: i64,
    pub credit_cents: i64,
    pub summary: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct JournalLink {
    pub r#type: String,
    pub no: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct JournalRow {
    pub journal_no: String,
    pub voucher_date: String,
    pub period: String,
    pub summary: String,
    pub status: String,
    pub lines: Vec<JournalLine>,
    pub links: Vec<JournalLink>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TrialRow {
    pub account_code: String,
    pub account_name: String,
    pub opening_debit_cents: i64,
    pub opening_credit_cents: i64,
    pub debit_cents: i64,
    pub credit_cents: i64,
    pub closing_debit_cents: i64,
    pub closing_credit_cents: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PeriodRow {
    pub period: String,
    pub start: String,
    pub end: String,
    pub status: String,
    pub journal_count: i64,
    pub debit_cents: i64,
    pub credit_cents: i64,
    pub balanced: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OptionItem {
    pub value: String,
    pub label: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Meta {
    pub doc_kinds: Vec<OptionItem>,
    pub directions: Vec<OptionItem>,
    pub dests: Vec<OptionItem>,
    pub biz_types: Vec<String>,
    pub doc_statuses: Vec<OptionItem>,
    pub settlement_statuses: Vec<String>,
    pub payment_directions: Vec<OptionItem>,
    pub roles: Vec<String>,
    pub categories: Vec<String>,
    pub units: Vec<String>,
    pub accounts: Vec<OptionItem>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Bootstrap {
    pub meta: Meta,
    pub documents: Vec<DocumentRow>,
    pub document_total: i64,
    pub payments: Vec<PaymentRow>,
    pub settlements: Vec<SettlementRow>,
    pub parties: Vec<PartyRow>,
    pub projects: Vec<ProjectRow>,
    pub meters: Vec<MeterRow>,
    pub journals: Vec<JournalRow>,
    pub trial_balance: Vec<TrialRow>,
    pub periods: Vec<PeriodRow>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PartyInput {
    pub code: Option<String>,
    pub name: Option<String>,
    pub category: Option<String>,
    pub roles: Option<Vec<String>>,
    pub tax_no: Option<String>,
    pub contact: Option<String>,
    pub phone: Option<String>,
    pub address: Option<String>,
    pub short_name: Option<String>,
    pub legacy_kis_code: Option<String>,
    pub remark: Option<String>,
    pub status: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectInput {
    pub code: Option<String>,
    pub name: Option<String>,
    pub r#type: Option<String>,
    pub year: Option<i64>,
    pub parent_no: Option<String>,
    pub biz_type: Option<String>,
    pub sign_date: Option<String>,
    pub complete_date: Option<String>,
    pub grid_date: Option<String>,
    pub contract_no: Option<String>,
    pub contract_amount_cents: Option<i64>,
    pub invest_ratio_bp: Option<i64>,
    pub pay_terms: Option<String>,
    pub address: Option<String>,
    pub contact: Option<String>,
    pub contact_phone: Option<String>,
    pub has_storage: Option<i64>,
    pub status: Option<String>,
    pub remark: Option<String>,
    pub customer_no: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MeterInput {
    pub meter_name: Option<String>,
    pub project_no: Option<String>,
    pub price: Option<f64>,
    pub ratio: Option<f64>,
    pub read_cycle: Option<String>,
    pub install_date: Option<String>,
    pub status: Option<String>,
    pub note: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReadingInput {
    pub period: Option<String>,
    pub reading_date: Option<String>,
    pub prev_reading: Option<f64>,
    pub curr_reading: Option<f64>,
    pub price_snapshot: Option<f64>,
    pub ratio_snapshot: Option<f64>,
    pub share_ratio: Option<f64>,
    pub document_no: Option<String>,
    pub note: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportMasterInput {
    pub parties: Option<Vec<PartyInput>>,
    pub projects: Option<Vec<ProjectInput>>,
    pub meters: Option<Vec<MeterInput>>,
}

#[derive(Debug, Clone, Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct ImportResult {
    pub batch_no: String,
    pub parties: i64,
    pub projects: i64,
    pub meters: i64,
    pub errors: Vec<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OpeningBalanceInput {
    pub period: String,
    pub account_code: String,
    pub debit_cents: i64,
    pub credit_cents: i64,
    pub aux_type: Option<String>,
    pub aux_no: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct JournalInput {
    pub voucher_date: String,
    pub period: Option<String>,
    pub summary: Option<String>,
    pub lines: Vec<JournalLineInput>,
    pub links: Option<Vec<JournalLink>>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct JournalLineInput {
    pub account_code: String,
    pub debit_cents: i64,
    pub credit_cents: i64,
    pub summary: Option<String>,
    pub aux_type: Option<String>,
    pub aux_no: Option<String>,
}

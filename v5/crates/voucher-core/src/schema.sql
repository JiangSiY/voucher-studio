-- Voucher Studio V5 · schema baseline
-- 30 business/ops tables + 7 read-only views. Money is integer cents.
-- This file is the single source of truth for the V5 database shape.

PRAGMA foreign_keys = ON;

-- ---------------------------------------------------------------------------
-- 1. Master data (6)
-- ---------------------------------------------------------------------------
CREATE TABLE IF NOT EXISTS parties (
    party_no        TEXT PRIMARY KEY,
    code            TEXT NOT NULL UNIQUE,
    name            TEXT NOT NULL,
    category_code   TEXT NOT NULL DEFAULT '',
    short_name      TEXT NOT NULL DEFAULT '',
    tax_no          TEXT NOT NULL DEFAULT '',
    address         TEXT NOT NULL DEFAULT '',
    contact         TEXT NOT NULL DEFAULT '',
    phone           TEXT NOT NULL DEFAULT '',
    fax             TEXT NOT NULL DEFAULT '',
    bank_account    TEXT NOT NULL DEFAULT '',
    related_company TEXT NOT NULL DEFAULT '',
    status          TEXT NOT NULL DEFAULT 'active' CHECK (status IN ('active','inactive')),
    remark          TEXT NOT NULL DEFAULT '',
    created_at      TEXT NOT NULL,
    updated_at      TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_parties_name ON parties(name);
CREATE INDEX IF NOT EXISTS idx_parties_category ON parties(category_code, status, name);

CREATE TABLE IF NOT EXISTS party_roles (
    party_no   TEXT NOT NULL REFERENCES parties(party_no) ON DELETE CASCADE,
    role       TEXT NOT NULL,
    created_at TEXT NOT NULL,
    PRIMARY KEY (party_no, role)
);
CREATE INDEX IF NOT EXISTS idx_party_roles_role ON party_roles(role, party_no);

CREATE TABLE IF NOT EXISTS projects (
    project_no            TEXT PRIMARY KEY,
    code                  TEXT NOT NULL UNIQUE,
    name                  TEXT NOT NULL,
    type                  TEXT NOT NULL DEFAULT '',
    year                  INTEGER,
    parent_no             TEXT REFERENCES projects(project_no) ON DELETE SET NULL,
    is_group              INTEGER NOT NULL DEFAULT 0,
    biz_type              TEXT NOT NULL DEFAULT '',
    sign_date             TEXT,
    complete_date         TEXT,
    grid_date             TEXT,
    contract_no           TEXT NOT NULL DEFAULT '',
    contract_amount_cents INTEGER NOT NULL DEFAULT 0,
    invest_ratio_bp       INTEGER NOT NULL DEFAULT 0,
    pay_terms             TEXT NOT NULL DEFAULT '',
    address               TEXT NOT NULL DEFAULT '',
    contact               TEXT NOT NULL DEFAULT '',
    contact_phone         TEXT NOT NULL DEFAULT '',
    has_storage           INTEGER NOT NULL DEFAULT 0,
    status                TEXT NOT NULL DEFAULT 'active' CHECK (status IN ('active','inactive')),
    remark                TEXT NOT NULL DEFAULT '',
    created_at            TEXT NOT NULL,
    updated_at            TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_projects_name ON projects(name);
CREATE INDEX IF NOT EXISTS idx_projects_type ON projects(type, year, status);

CREATE TABLE IF NOT EXISTS project_specs (
    spec_no      TEXT PRIMARY KEY,
    project_no   TEXT NOT NULL REFERENCES projects(project_no) ON DELETE CASCADE,
    detail       TEXT NOT NULL DEFAULT '',
    module_spec  TEXT NOT NULL DEFAULT '',
    module_watt  INTEGER NOT NULL DEFAULT 0,
    quantity     REAL NOT NULL DEFAULT 0,
    note         TEXT NOT NULL DEFAULT '',
    sort_no      INTEGER NOT NULL DEFAULT 0,
    created_at   TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_project_specs_project ON project_specs(project_no, sort_no);

CREATE TABLE IF NOT EXISTS project_parties (
    project_no TEXT NOT NULL REFERENCES projects(project_no) ON DELETE CASCADE,
    party_no   TEXT NOT NULL REFERENCES parties(party_no) ON DELETE CASCADE,
    role       TEXT NOT NULL,
    created_at TEXT NOT NULL,
    PRIMARY KEY (project_no, party_no, role)
);
CREATE INDEX IF NOT EXISTS idx_project_parties_party ON project_parties(party_no, role);

CREATE TABLE IF NOT EXISTS meters (
    meter_no    TEXT PRIMARY KEY,
    meter_name  TEXT NOT NULL,
    project_no  TEXT REFERENCES projects(project_no) ON DELETE SET NULL,
    price       REAL NOT NULL DEFAULT 0,
    ratio       REAL NOT NULL DEFAULT 1,
    read_cycle  TEXT NOT NULL DEFAULT 'monthly',
    install_date TEXT,
    status      TEXT NOT NULL DEFAULT 'active' CHECK (status IN ('active','inactive')),
    note        TEXT NOT NULL DEFAULT '',
    created_at  TEXT NOT NULL,
    updated_at  TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_meters_project ON meters(project_no, status);

-- ---------------------------------------------------------------------------
-- 2. Business (5)
-- ---------------------------------------------------------------------------
CREATE TABLE IF NOT EXISTS documents (
    doc_no          TEXT PRIMARY KEY,
    doc_date        TEXT NOT NULL,
    period          TEXT NOT NULL,
    doc_kind        TEXT NOT NULL CHECK (doc_kind IN
                        ('invoice','contract','receipt','statement','note','split','other')),
    direction       TEXT NOT NULL CHECK (direction IN ('receivable','payable','stock','none')),
    biz_type        TEXT NOT NULL CHECK (biz_type IN
                        ('工商业安装款','工商业光储','自持电站','合资电站','运维服务','电费',
                         '材料采购','施工外包','设计服务','物流运输','差旅','餐饮','办公',
                         '云服务','通讯','固定资产','往来款','工资社保','公司费用','咨询','其他')),
    dest            TEXT CHECK (dest IS NULL OR dest IN ('out','in','company')),
    party_no        TEXT REFERENCES parties(party_no) ON DELETE SET NULL,
    project_no      TEXT REFERENCES projects(project_no) ON DELETE SET NULL,
    amount_cents    INTEGER NOT NULL DEFAULT 0,
    adj_cents       INTEGER NOT NULL DEFAULT 0,
    adj_reason      TEXT NOT NULL DEFAULT '',
    summary         TEXT NOT NULL DEFAULT '',
    material_name   TEXT NOT NULL DEFAULT '',
    quantity        REAL,
    unit            TEXT NOT NULL DEFAULT '',
    ticket_type     TEXT NOT NULL DEFAULT '',
    invoice_no      TEXT NOT NULL DEFAULT '',
    invoice_date    TEXT,
    status          TEXT NOT NULL DEFAULT 'draft' CHECK (status IN ('draft','reviewed','archived','voided')),
    reversal_of     TEXT REFERENCES documents(doc_no) ON DELETE SET NULL,
    archive_name    TEXT NOT NULL DEFAULT '',
    named_at        TEXT,
    page_count      INTEGER NOT NULL DEFAULT 0,
    source          TEXT NOT NULL DEFAULT 'manual' CHECK (source IN ('manual','ocr','import')),
    import_batch_no TEXT NOT NULL DEFAULT '',
    note            TEXT NOT NULL DEFAULT '',
    created_at      TEXT NOT NULL,
    updated_at      TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_documents_period_status ON documents(period, status);
CREATE INDEX IF NOT EXISTS idx_documents_date ON documents(doc_date);
CREATE INDEX IF NOT EXISTS idx_documents_axes ON documents(doc_kind, direction, biz_type);
CREATE INDEX IF NOT EXISTS idx_documents_party ON documents(party_no);
CREATE INDEX IF NOT EXISTS idx_documents_project ON documents(project_no);
CREATE INDEX IF NOT EXISTS idx_documents_invoice ON documents(invoice_no);

CREATE TABLE IF NOT EXISTS attachments (
    attachment_no  TEXT PRIMARY KEY,
    document_no    TEXT NOT NULL REFERENCES documents(doc_no) ON DELETE CASCADE,
    file_name      TEXT NOT NULL,
    mime_type      TEXT NOT NULL DEFAULT '',
    size_bytes     INTEGER NOT NULL DEFAULT 0,
    sha256         TEXT NOT NULL DEFAULT '',
    storage_path   TEXT NOT NULL DEFAULT '',
    page_no        INTEGER NOT NULL DEFAULT 1,
    is_primary     INTEGER NOT NULL DEFAULT 0,
    ocr_status     TEXT NOT NULL DEFAULT 'pending' CHECK (ocr_status IN ('pending','running','done','failed')),
    ocr_confidence REAL,
    ocr_text       TEXT NOT NULL DEFAULT '',
    ocr_fields_json TEXT NOT NULL DEFAULT '{}',
    ocr_started_at TEXT,
    ocr_finished_at TEXT,
    ocr_duration_ms INTEGER,
    ocr_model      TEXT NOT NULL DEFAULT '',
    ocr_engine     TEXT NOT NULL DEFAULT '',
    ocr_error      TEXT NOT NULL DEFAULT '',
    created_at     TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_attachments_document ON attachments(document_no, page_no);
CREATE INDEX IF NOT EXISTS idx_attachments_sha ON attachments(sha256);

CREATE TABLE IF NOT EXISTS payments (
    payment_no   TEXT PRIMARY KEY,
    direction    TEXT NOT NULL CHECK (direction IN ('in','out')),
    pay_date     TEXT NOT NULL,
    period       TEXT NOT NULL,
    account      TEXT NOT NULL DEFAULT '',
    amount_cents INTEGER NOT NULL CHECK (amount_cents > 0),
    party_no     TEXT REFERENCES parties(party_no) ON DELETE SET NULL,
    project_no   TEXT REFERENCES projects(project_no) ON DELETE SET NULL,
    note         TEXT NOT NULL DEFAULT '',
    source       TEXT NOT NULL DEFAULT 'manual' CHECK (source IN ('manual','ocr','import')),
    import_batch_no TEXT NOT NULL DEFAULT '',
    voided_at    TEXT,
    created_at   TEXT NOT NULL,
    updated_at   TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_payments_period ON payments(period, direction);
CREATE INDEX IF NOT EXISTS idx_payments_party ON payments(party_no);
CREATE INDEX IF NOT EXISTS idx_payments_project ON payments(project_no);

CREATE TABLE IF NOT EXISTS settlements (
    settlement_no TEXT NOT NULL,
    settlement_seq INTEGER NOT NULL,
    document_no   TEXT NOT NULL REFERENCES documents(doc_no) ON DELETE RESTRICT,
    payment_no    TEXT NOT NULL REFERENCES payments(payment_no) ON DELETE RESTRICT,
    amount_cents  INTEGER NOT NULL CHECK (amount_cents > 0),
    settled_at    TEXT NOT NULL,
    note          TEXT NOT NULL DEFAULT '',
    voided_at     TEXT,
    created_at    TEXT NOT NULL,
    PRIMARY KEY (settlement_no, settlement_seq)
);
CREATE INDEX IF NOT EXISTS idx_settlements_document ON settlements(document_no);
CREATE INDEX IF NOT EXISTS idx_settlements_payment ON settlements(payment_no);

CREATE TABLE IF NOT EXISTS meter_readings (
    reading_no     TEXT PRIMARY KEY,
    meter_no       TEXT NOT NULL REFERENCES meters(meter_no) ON DELETE CASCADE,
    period         TEXT NOT NULL,
    reading_date   TEXT NOT NULL,
    prev_reading   REAL NOT NULL DEFAULT 0,
    curr_reading   REAL NOT NULL DEFAULT 0,
    price_snapshot REAL NOT NULL DEFAULT 0,
    ratio_snapshot REAL NOT NULL DEFAULT 1,
    share_ratio    REAL NOT NULL DEFAULT 0,
    document_no    TEXT REFERENCES documents(doc_no) ON DELETE SET NULL,
    note           TEXT NOT NULL DEFAULT '',
    created_at     TEXT NOT NULL,
    updated_at     TEXT NOT NULL,
    UNIQUE (meter_no, period)
);

-- ---------------------------------------------------------------------------
-- 3. Accounting (7)
-- ---------------------------------------------------------------------------
CREATE TABLE IF NOT EXISTS accounts (
    account_code TEXT PRIMARY KEY,
    name         TEXT NOT NULL,
    account_type TEXT NOT NULL DEFAULT '',
    level        INTEGER NOT NULL DEFAULT 1,
    parent_code  TEXT REFERENCES accounts(account_code) ON DELETE SET NULL,
    aux_types    TEXT NOT NULL DEFAULT '',
    is_active    INTEGER NOT NULL DEFAULT 1,
    created_at   TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_accounts_parent ON accounts(parent_code, account_code);

CREATE TABLE IF NOT EXISTS gl_periods (
    period     TEXT PRIMARY KEY,
    start_date TEXT NOT NULL,
    end_date   TEXT NOT NULL,
    status     TEXT NOT NULL DEFAULT 'open' CHECK (status IN ('open','closed')),
    closed_at  TEXT,
    created_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS accounting_vouchers (
    journal_no   TEXT PRIMARY KEY,
    voucher_date TEXT NOT NULL,
    period       TEXT NOT NULL REFERENCES gl_periods(period) ON DELETE RESTRICT,
    summary      TEXT NOT NULL DEFAULT '',
    status       TEXT NOT NULL DEFAULT 'draft' CHECK (status IN ('draft','posted','voided')),
    source       TEXT NOT NULL DEFAULT 'manual',
    created_at   TEXT NOT NULL,
    updated_at   TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_accounting_vouchers_period ON accounting_vouchers(period, status);

CREATE TABLE IF NOT EXISTS gl_entries (
    entry_id     INTEGER PRIMARY KEY AUTOINCREMENT,
    journal_no   TEXT NOT NULL REFERENCES accounting_vouchers(journal_no) ON DELETE CASCADE,
    line_no      INTEGER NOT NULL,
    account_code TEXT NOT NULL REFERENCES accounts(account_code) ON DELETE RESTRICT,
    aux_type     TEXT NOT NULL DEFAULT '',
    aux_no       TEXT NOT NULL DEFAULT '',
    debit_cents  INTEGER NOT NULL DEFAULT 0 CHECK (debit_cents >= 0),
    credit_cents INTEGER NOT NULL DEFAULT 0 CHECK (credit_cents >= 0),
    summary      TEXT NOT NULL DEFAULT '',
    UNIQUE (journal_no, line_no),
    CHECK (debit_cents = 0 OR credit_cents = 0)
);
CREATE INDEX IF NOT EXISTS idx_gl_entries_journal ON gl_entries(journal_no, line_no);
CREATE INDEX IF NOT EXISTS idx_gl_entries_account ON gl_entries(account_code, aux_type, aux_no);

CREATE TABLE IF NOT EXISTS journal_links (
    link_id     INTEGER PRIMARY KEY AUTOINCREMENT,
    journal_no  TEXT NOT NULL REFERENCES accounting_vouchers(journal_no) ON DELETE CASCADE,
    entity_type TEXT NOT NULL CHECK (entity_type IN ('document','payment')),
    entity_no   TEXT NOT NULL,
    created_at  TEXT NOT NULL,
    UNIQUE (journal_no, entity_type, entity_no)
);
CREATE INDEX IF NOT EXISTS idx_journal_links_entity ON journal_links(entity_type, entity_no);

CREATE TABLE IF NOT EXISTS gl_opening_balances (
    period        TEXT NOT NULL REFERENCES gl_periods(period) ON DELETE CASCADE,
    account_code  TEXT NOT NULL REFERENCES accounts(account_code) ON DELETE CASCADE,
    aux_type      TEXT NOT NULL DEFAULT '',
    aux_no        TEXT NOT NULL DEFAULT '',
    debit_cents   INTEGER NOT NULL DEFAULT 0 CHECK (debit_cents >= 0),
    credit_cents  INTEGER NOT NULL DEFAULT 0 CHECK (credit_cents >= 0),
    PRIMARY KEY (period, account_code, aux_type, aux_no)
);

CREATE TABLE IF NOT EXISTS account_mappings (
    mapping_id   INTEGER PRIMARY KEY AUTOINCREMENT,
    category_code TEXT NOT NULL DEFAULT '',
    account_code TEXT NOT NULL REFERENCES accounts(account_code) ON DELETE CASCADE,
    aux_type     TEXT NOT NULL DEFAULT '',
    priority     INTEGER NOT NULL DEFAULT 0,
    note         TEXT NOT NULL DEFAULT ''
);

-- ---------------------------------------------------------------------------
-- 4. Ops (12)
-- ---------------------------------------------------------------------------
CREATE TABLE IF NOT EXISTS external_refs (
    ref_id      INTEGER PRIMARY KEY AUTOINCREMENT,
    system      TEXT NOT NULL,
    entity_type TEXT NOT NULL,
    entity_no   TEXT NOT NULL,
    external_id TEXT NOT NULL,
    is_current  INTEGER NOT NULL DEFAULT 1,
    created_at  TEXT NOT NULL,
    UNIQUE (system, entity_type, external_id, is_current)
);
CREATE INDEX IF NOT EXISTS idx_external_refs_entity ON external_refs(entity_type, entity_no);

CREATE TABLE IF NOT EXISTS number_sequences (
    seq_name   TEXT PRIMARY KEY,
    prefix     TEXT NOT NULL,
    next_value INTEGER NOT NULL DEFAULT 1,
    updated_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS audit_events (
    event_id    INTEGER PRIMARY KEY AUTOINCREMENT,
    entity_type TEXT NOT NULL,
    entity_no   TEXT NOT NULL,
    action      TEXT NOT NULL,
    actor       TEXT NOT NULL DEFAULT 'owner',
    payload_json TEXT NOT NULL DEFAULT '{}',
    created_at  TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_audit_events_entity ON audit_events(entity_type, entity_no, created_at);

CREATE TABLE IF NOT EXISTS import_batches (
    batch_no    TEXT PRIMARY KEY,
    kind        TEXT NOT NULL,
    file_name   TEXT NOT NULL DEFAULT '',
    status      TEXT NOT NULL DEFAULT 'pending',
    total_rows  INTEGER NOT NULL DEFAULT 0,
    ok_rows     INTEGER NOT NULL DEFAULT 0,
    error_rows  INTEGER NOT NULL DEFAULT 0,
    created_at  TEXT NOT NULL,
    finished_at TEXT
);

CREATE TABLE IF NOT EXISTS import_rows (
    row_id   INTEGER PRIMARY KEY AUTOINCREMENT,
    batch_no TEXT NOT NULL REFERENCES import_batches(batch_no) ON DELETE CASCADE,
    row_no   INTEGER NOT NULL,
    status   TEXT NOT NULL DEFAULT 'pending',
    message  TEXT NOT NULL DEFAULT '',
    raw_json TEXT NOT NULL DEFAULT '{}'
);
CREATE INDEX IF NOT EXISTS idx_import_rows_batch ON import_rows(batch_no, row_no);

CREATE TABLE IF NOT EXISTS export_batches (
    batch_no   TEXT PRIMARY KEY,
    kind       TEXT NOT NULL,
    status     TEXT NOT NULL DEFAULT 'pending',
    file_path  TEXT NOT NULL DEFAULT '',
    created_at TEXT NOT NULL,
    finished_at TEXT
);

CREATE TABLE IF NOT EXISTS export_items (
    item_id    INTEGER PRIMARY KEY AUTOINCREMENT,
    batch_no   TEXT NOT NULL REFERENCES export_batches(batch_no) ON DELETE CASCADE,
    entity_type TEXT NOT NULL,
    entity_no  TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_export_items_batch ON export_items(batch_no);

CREATE TABLE IF NOT EXISTS ocr_usage (
    period               TEXT PRIMARY KEY,
    calls                INTEGER NOT NULL DEFAULT 0,
    input_tokens         INTEGER NOT NULL DEFAULT 0,
    output_tokens        INTEGER NOT NULL DEFAULT 0,
    estimated_cents      INTEGER NOT NULL DEFAULT 0,
    limit_override_cents INTEGER,
    updated_at           TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS config (
    key        TEXT PRIMARY KEY,
    value      TEXT NOT NULL DEFAULT '',
    updated_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS auth_users (
    user_id       INTEGER PRIMARY KEY AUTOINCREMENT,
    username      TEXT NOT NULL UNIQUE,
    password_hash TEXT NOT NULL,
    created_at    TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS auth_sessions (
    session_id  TEXT PRIMARY KEY,
    user_id     INTEGER NOT NULL REFERENCES auth_users(user_id) ON DELETE CASCADE,
    created_at  TEXT NOT NULL,
    expires_at  TEXT NOT NULL,
    last_seen_at TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_auth_sessions_expires ON auth_sessions(expires_at);

CREATE TABLE IF NOT EXISTS jobs (
    job_id     TEXT PRIMARY KEY,
    kind       TEXT NOT NULL,
    status     TEXT NOT NULL DEFAULT 'pending',
    progress   REAL NOT NULL DEFAULT 0,
    message    TEXT NOT NULL DEFAULT '',
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS schema_migrations (
    version    INTEGER PRIMARY KEY,
    name       TEXT NOT NULL,
    applied_at TEXT NOT NULL,
    checksum   TEXT NOT NULL DEFAULT ''
);

-- ---------------------------------------------------------------------------
-- 5. Views (7)
-- ---------------------------------------------------------------------------
DROP VIEW IF EXISTS v_document_status;
CREATE VIEW v_document_status AS
SELECT
    d.rowid AS id,
    d.doc_no, d.doc_date, d.period, d.doc_kind, d.direction, d.biz_type, d.dest,
    d.party_no, COALESCE(p.name, '') AS party_name,
    d.project_no, COALESCE(pr.name, '') AS project_name,
    d.amount_cents, d.adj_cents, d.adj_reason,
    d.amount_cents - d.adj_cents AS net_cents,
    COALESCE(s.settled_cents, 0) AS settled_cents,
    d.amount_cents - d.adj_cents - COALESCE(s.settled_cents, 0) AS unsettled_cents,
    CASE
        WHEN d.amount_cents - d.adj_cents <= 0 THEN '已结清'
        WHEN ABS(d.amount_cents - d.adj_cents - COALESCE(s.settled_cents, 0)) <= 1 THEN '已结清'
        WHEN d.amount_cents - d.adj_cents - COALESCE(s.settled_cents, 0) < 0 THEN '多收待处理'
        WHEN d.amount_cents - d.adj_cents - COALESCE(s.settled_cents, 0) <= 200 THEN '待抹零'
        ELSE '未结清'
    END AS settlement_status,
    d.summary, d.material_name, d.quantity, d.unit,
    d.ticket_type, d.invoice_no, d.invoice_date,
    d.status AS doc_status, d.reversal_of,
    CASE
        WHEN d.direction = 'receivable' AND d.biz_type IN ('工商业安装款','工商业光储','自持电站','合资电站','运维服务','电费') THEN '项目收入'
        WHEN d.direction = 'stock' THEN '项目成本'
        WHEN d.direction = 'payable' AND (d.dest IS NULL OR d.dest NOT IN ('in','company')) THEN '项目成本'
        WHEN d.biz_type = '固定资产' THEN '固定资产'
        WHEN d.biz_type = '电费' THEN '电费'
        WHEN d.biz_type = '往来款' THEN '往来款'
        WHEN d.biz_type = '工资社保' THEN '工资社保'
        WHEN d.dest = 'company' THEN '公司费用'
        ELSE '未分类'
    END AS biz_domain,
    d.archive_name, d.named_at, d.page_count,
    d.source, d.import_batch_no, d.note, d.created_at, d.updated_at,
    COALESCE(a.attachment_count, 0) AS attachment_count,
    COALESCE(a.ocr_status, 'pending') AS ocr_status,
    CASE WHEN j.journal_no IS NULL THEN '未记账' ELSE '已记账' END AS gl_status,
    COALESCE(j.journal_no, '') AS journal_no
FROM documents d
LEFT JOIN parties p ON p.party_no = d.party_no
LEFT JOIN projects pr ON pr.project_no = d.project_no
LEFT JOIN (
    SELECT document_no, SUM(amount_cents) AS settled_cents
    FROM settlements WHERE voided_at IS NULL GROUP BY document_no
) s ON s.document_no = d.doc_no
LEFT JOIN (
    SELECT document_no, COUNT(*) AS attachment_count,
           CASE
               WHEN SUM(CASE WHEN ocr_status = 'failed' THEN 1 ELSE 0 END) > 0 THEN 'failed'
               WHEN SUM(CASE WHEN ocr_status = 'running' THEN 1 ELSE 0 END) > 0 THEN 'running'
               WHEN SUM(CASE WHEN ocr_status = 'pending' THEN 1 ELSE 0 END) > 0 THEN 'pending'
               ELSE 'done'
           END AS ocr_status
    FROM attachments GROUP BY document_no
) a ON a.document_no = d.doc_no
LEFT JOIN (
    SELECT l.entity_no, MIN(v.journal_no) AS journal_no
    FROM journal_links l
    JOIN accounting_vouchers v ON v.journal_no = l.journal_no
    WHERE l.entity_type = 'document' AND v.status != 'voided'
    GROUP BY l.entity_no
) j ON j.entity_no = d.doc_no;

DROP VIEW IF EXISTS v_unit_arap;
CREATE VIEW v_unit_arap AS
WITH doc AS (
    SELECT party_no,
        SUM(CASE WHEN direction = 'receivable' AND status != 'voided'
                 THEN amount_cents - adj_cents ELSE 0 END) AS receivable_cents,
        SUM(CASE WHEN direction = 'payable' AND status != 'voided'
                 THEN amount_cents - adj_cents ELSE 0 END) AS payable_cents
    FROM documents
    WHERE party_no IS NOT NULL AND party_no != ''
    GROUP BY party_no
), recv AS (
    SELECT d.party_no, SUM(s.amount_cents) AS received_cents
    FROM settlements s
    JOIN documents d ON d.doc_no = s.document_no
    JOIN payments p ON p.payment_no = s.payment_no
    WHERE s.voided_at IS NULL AND p.voided_at IS NULL
      AND p.direction = 'in' AND d.direction = 'receivable'
    GROUP BY d.party_no
), paid AS (
    SELECT d.party_no, SUM(s.amount_cents) AS paid_cents
    FROM settlements s
    JOIN documents d ON d.doc_no = s.document_no
    JOIN payments p ON p.payment_no = s.payment_no
    WHERE s.voided_at IS NULL AND p.voided_at IS NULL
      AND p.direction = 'out' AND d.direction = 'payable'
    GROUP BY d.party_no
)
SELECT p.party_no, p.code, p.name, p.category_code, p.status,
    COALESCE(d.receivable_cents, 0) AS receivable_cents,
    COALESCE(r.received_cents, 0) AS received_cents,
    COALESCE(d.receivable_cents, 0) - COALESCE(r.received_cents, 0) AS receivable_unsettled_cents,
    COALESCE(d.payable_cents, 0) AS payable_cents,
    COALESCE(pd.paid_cents, 0) AS paid_cents,
    COALESCE(d.payable_cents, 0) - COALESCE(pd.paid_cents, 0) AS payable_unsettled_cents,
    COALESCE(d.receivable_cents, 0) - COALESCE(d.payable_cents, 0) AS balance_cents
FROM parties p
LEFT JOIN doc d ON d.party_no = p.party_no
LEFT JOIN recv r ON r.party_no = p.party_no
LEFT JOIN paid pd ON pd.party_no = p.party_no;

DROP VIEW IF EXISTS v_project_pl;
CREATE VIEW v_project_pl AS
SELECT pr.project_no, pr.code, pr.name, pr.type, pr.year, pr.status,
    COALESCE(SUM(CASE WHEN d.status != 'voided' AND d.direction = 'receivable'
                       AND d.biz_type IN ('工商业安装款','工商业光储','自持电站','合资电站','运维服务','电费')
                      THEN d.amount_cents - d.adj_cents ELSE 0 END), 0) AS revenue_cents,
    COALESCE(SUM(CASE WHEN d.status != 'voided'
                       AND ((d.direction = 'payable' AND (d.dest IS NULL OR d.dest NOT IN ('in','company')))
                            OR d.direction = 'stock')
                      THEN d.amount_cents - d.adj_cents ELSE 0 END), 0) AS cost_cents,
    COALESCE(SUM(CASE WHEN d.status != 'voided' AND d.direction = 'receivable'
                       AND d.biz_type IN ('工商业安装款','工商业光储','自持电站','合资电站','运维服务','电费')
                      THEN d.amount_cents - d.adj_cents ELSE 0 END), 0)
    - COALESCE(SUM(CASE WHEN d.status != 'voided'
                       AND ((d.direction = 'payable' AND (d.dest IS NULL OR d.dest NOT IN ('in','company')))
                            OR d.direction = 'stock')
                      THEN d.amount_cents - d.adj_cents ELSE 0 END), 0) AS gross_profit_cents,
    pr.contract_amount_cents
FROM projects pr
LEFT JOIN documents d ON d.project_no = pr.project_no
GROUP BY pr.project_no;

DROP VIEW IF EXISTS v_project_investment;
CREATE VIEW v_project_investment AS
SELECT pr.project_no, pr.code, pr.name,
    COALESCE((SELECT SUM(d.amount_cents - d.adj_cents) FROM documents d
              WHERE d.project_no = pr.project_no AND d.status != 'voided'
                AND d.biz_type = '固定资产'), 0) AS investment_cents,
    COALESCE((SELECT SUM(p.amount_cents) FROM payments p
              WHERE p.project_no = pr.project_no AND p.voided_at IS NULL
                AND p.direction = 'in'), 0) AS cash_in_cents,
    COALESCE((SELECT SUM(p.amount_cents) FROM payments p
              WHERE p.project_no = pr.project_no AND p.voided_at IS NULL
                AND p.direction = 'out'), 0) AS cash_out_cents
FROM projects pr;

DROP VIEW IF EXISTS v_cash_flow;
CREATE VIEW v_cash_flow AS
SELECT period,
    SUM(CASE WHEN direction = 'in' THEN amount_cents ELSE 0 END) AS cash_in_cents,
    SUM(CASE WHEN direction = 'out' THEN amount_cents ELSE 0 END) AS cash_out_cents,
    SUM(CASE WHEN direction = 'in' THEN amount_cents ELSE -amount_cents END) AS net_cents
FROM payments
WHERE voided_at IS NULL
GROUP BY period;

DROP VIEW IF EXISTS v_meter_billing;
CREATE VIEW v_meter_billing AS
SELECT r.reading_no, r.meter_no, m.meter_name, m.project_no, COALESCE(pr.name,'') AS project_name,
    r.period, r.reading_date, r.prev_reading, r.curr_reading,
    r.price_snapshot, r.ratio_snapshot, r.share_ratio, r.document_no, r.note,
    (r.curr_reading - r.prev_reading) * r.ratio_snapshot AS quantity,
    CAST(ROUND((r.curr_reading - r.prev_reading) * r.ratio_snapshot * r.price_snapshot * 100) AS INTEGER) AS amount_cents,
    CAST(ROUND((r.curr_reading - r.prev_reading) * r.ratio_snapshot * r.price_snapshot * 100 * r.share_ratio) AS INTEGER) AS share_cents,
    COALESCE(d.amount_cents - d.adj_cents, 0) AS document_amount_cents,
    CAST(ROUND((r.curr_reading - r.prev_reading) * r.ratio_snapshot * r.price_snapshot * 100) AS INTEGER)
      - COALESCE(d.amount_cents - d.adj_cents, 0) AS difference_cents,
    CASE
        WHEN r.document_no IS NULL OR r.document_no = '' THEN '未关联单据'
        WHEN ABS(CAST(ROUND((r.curr_reading - r.prev_reading) * r.ratio_snapshot * r.price_snapshot * 100) AS INTEGER)
                 - COALESCE(d.amount_cents - d.adj_cents, 0)) <= 200 THEN '一致'
        ELSE '有差异'
    END AS verification_status
FROM meter_readings r
JOIN meters m ON m.meter_no = r.meter_no
LEFT JOIN projects pr ON pr.project_no = m.project_no
LEFT JOIN documents d ON d.doc_no = r.document_no;

DROP VIEW IF EXISTS v_trial_balance;
CREATE VIEW v_trial_balance AS
SELECT p.period, a.account_code, a.name AS account_name, a.account_type,
    COALESCE(ob.debit_cents, 0) AS opening_debit_cents,
    COALESCE(ob.credit_cents, 0) AS opening_credit_cents,
    COALESCE(e.debit_cents, 0) AS debit_cents,
    COALESCE(e.credit_cents, 0) AS credit_cents,
    MAX(0, COALESCE(ob.debit_cents, 0) - COALESCE(ob.credit_cents, 0)
           + COALESCE(e.debit_cents, 0) - COALESCE(e.credit_cents, 0)) AS closing_debit_cents,
    MAX(0, COALESCE(ob.credit_cents, 0) - COALESCE(ob.debit_cents, 0)
           + COALESCE(e.credit_cents, 0) - COALESCE(e.debit_cents, 0)) AS closing_credit_cents
FROM gl_periods p
CROSS JOIN accounts a
LEFT JOIN (
    SELECT period, account_code, SUM(debit_cents) AS debit_cents, SUM(credit_cents) AS credit_cents
    FROM gl_opening_balances GROUP BY period, account_code
) ob ON ob.period = p.period AND ob.account_code = a.account_code
LEFT JOIN (
    SELECT v.period, e.account_code, SUM(e.debit_cents) AS debit_cents, SUM(e.credit_cents) AS credit_cents
    FROM gl_entries e
    JOIN accounting_vouchers v ON v.journal_no = e.journal_no
    WHERE v.status = 'posted'
    GROUP BY v.period, e.account_code
) e ON e.period = p.period AND e.account_code = a.account_code;

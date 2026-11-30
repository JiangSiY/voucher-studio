//! 会计投影（M2）：把台账凭证投影成金蝶分录。
//!
//! 口径与 `财务工作流/tools/make_kis_copy_sheet.py` 完全一致（用户 2026-11-08 定稿）：
//!
//! | 类型 | 分组键 | 借方 | 贷方 |
//! |------|--------|------|------|
//! | 资金收（收款） | 日期 + 账户 | 银行/现金 1 行合计 | 1122 应收账款，按客户多行 |
//! | 资金付（付款） | 日期 + 账户 | 成本/费用按分类多行 | 银行/现金 1 行合计 |
//! | 应收/应付（计提） | 月份 + 分类 | 成本/费用 | 2202 应付账款 |
//!
//! 三条硬规矩：
//! 1. **借贷差一分即拒**——不静默调平，宁可报错让人看；
//! 2. **缺科目映射即报错**，不猜科目；
//! 3. 分录先落 `gl_entries`（status=draft），导出只是同一批数据的另一种排版。
//!
//! 为什么按「日期+账户」汇总：金蝶迷你版不支持凭证导入，只能手抄；一个月 250+ 行
//! 汇总成 40–60 张凭证，20–30 分钟能抄完（脚本注释里的原话）。

use std::collections::BTreeMap;
use std::path::PathBuf;

use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};

use crate::models::biz::{
    DOC_TYPE_CASH_IN, DOC_TYPE_CASH_OUT, DOC_TYPE_PAYABLE, DOC_TYPE_RECEIVABLE,
};
use crate::{CoreError, Result};

/// 应收账款科目（金蝶 KIS 迷你版）
pub const RECEIVABLE_CODE: &str = "1122";
/// 应付账款科目
pub const PAYABLE_CODE: &str = "2202";

/// 库存科目（原材料）。库存单（#117）按子类型与它互转：
/// 采购入库 借 1403 / 贷 2202；领用出库、盘亏 借 成本分类 / 贷 1403；盘盈反向；
/// 退货入库 = 采购入库的反向。科目带**项目**辅助核算（见 [`aux_uses_project`]）。
pub const INVENTORY_CODE: &str = "1403";
pub const INVENTORY_NAME: &str = "原材料";
/// 未分类：不编科目。命中它的单据在投影时记 issue、整批不出凭证，
/// 导出抄单纸时整批拒导（用户 2026-11-29 拍板：不替业务编科目）。
pub const UNCLASSIFIED_BIZ_TYPE: &str = "未分类";

/// 默认科目表（来源：V5「9 科目映射」22 条 + `config/kis_acct_map.json`）。
///
/// 只在 `acct_category_maps` / `acct_account_maps` 为空时写入，之后以库里的为准——
/// 用户改过就不要再覆盖。
const DEFAULT_CATEGORY_MAPS: &[(&str, &str, &str, &str, &str)] = &[
    ("工商业安装款", "500101", "工商业安装收入", "贷", "项目收入"),
    ("电费", "500103", "电费收入", "贷", "项目收入"),
    ("运维服务", "500104", "电站运维收入", "贷", "项目收入"),
    ("并网款", "2203", "预收账款", "贷", "项目收入"),
    ("往来款", "1221", "其他应收款", "借", "往来款"),
    ("材料", "540101", "材料成本", "借", "项目成本"),
    ("施工外包", "540102", "施工外包成本", "借", "项目成本"),
    ("并网费用", "540103", "并网及其他", "借", "项目成本"),
    // 旧名保留：2026-11-27 词表改名前的单据仍可能带「并网费」
    ("并网费", "540103", "并网及其他", "借", "项目成本"),
    ("上料", "540103", "并网及其他", "借", "项目成本"),
    ("业务费", "540103", "并网及其他", "借", "项目成本"),
    ("运费", "540103", "并网及其他", "借", "项目成本"),
    ("电站运维成本", "540105", "电站运维成本", "借", "运维"),
    ("电站租金", "540106", "电站租金", "借", "运维"),
    ("合作方分成", "540107", "合作方分成", "借", "运维"),
    ("自持电站建设", "160107", "自持电站", "借", "固定资产"),
    ("职工薪酬", "560207", "职工薪酬", "借", "工资社保"),
    ("业务招待", "560208", "业务招待费", "借", "公司费用"),
    ("车辆费用", "560216", "车辆费用", "借", "公司费用"),
    ("施工意外险", "560217", "施工意外险", "借", "公司费用"),
    ("其他报销", "560218", "其他报销", "借", "公司费用"),
];

/// 账户 → 科目。V5 改版后「账户」字段装的是结算方式（银行转账/微信/…），
/// 所以键直接用这些值；`_default` 兜底走银行。
///
/// 2026-11-29 按用户拍板统一走 `1012 其他货币资金`：账套的 28 个一级科目里
/// 没有 1002，实际跑的是 1012（明细形如 101206）。用户尚未给 1012 的明细清单，
/// 故先只出一级 1012，实际账户名写在该行摘要里。
const DEFAULT_ACCOUNT_MAPS: &[(&str, &str, &str)] = &[
    ("银行转账", "1012", "其他货币资金"),
    ("工行", "1012", "其他货币资金"),
    ("建行", "1012", "其他货币资金"),
    ("农行", "1012", "其他货币资金"),
    ("现金", "1001", "库存现金"),
    ("微信", "1012", "其他货币资金"),
    ("支付宝", "1012", "其他货币资金"),
    ("承兑", "1121", "应收票据"),
    ("其他", "1012", "其他货币资金"),
    ("_default", "1012", "其他货币资金"),
];

/// 计提时的贷方科目（分类 → 贷方）。缺省一律 2202 应付账款；
/// 职工薪酬与施工意外险记 2241 其他应付款。
///
/// 原为 2211 应付职工薪酬，但设计 §10.2 明写 2211 在账套里「未启用」且
/// 「工资走管理费用 + 应付个人」，故改挂 2241（应付个人）。
const DEFAULT_ACCRUAL_CREDIT: &[(&str, &str, &str)] = &[
    ("职工薪酬", "2241", "其他应付款"),
    ("施工意外险", "2241", "其他应付款"),
];

/// 一笔分录行（借贷两方同构，金额用分）
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct EntryLine {
    pub entry_date: String,
    pub summary: String,
    pub account_code: String,
    pub account_name: String,
    pub debit_cents: i64,
    pub credit_cents: i64,
    pub project_key: String,
    /// 辅助核算名称（只在投影内存里用，不落库）：
    /// 往来类科目记对方名、成本/收入类科目记项目名、无辅助为空串。
    /// 导出抄单纸时再按名字查 `parties.legacy_kis_code` / `projects.code` 拼辅助段。
    #[serde(default)]
    pub aux_name: String,
    pub source_type: String,
    pub source_ref: String,
}

/// 一张凭证（若干分录行 + 借货合计）
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EntryVoucher {
    pub kind: String,
    pub entry_date: String,
    pub summary: String,
    pub lines: Vec<EntryLine>,
    pub debit_cents: i64,
    pub credit_cents: i64,
}

impl EntryVoucher {
    fn balanced(&self) -> bool {
        self.debit_cents == self.credit_cents
    }
}

/// 一期的投影结果（未落库）
#[derive(Debug, Clone, Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct PeriodPlan {
    pub period: String,
    /// 本月数据源：`单据`（当月 `documents` 有行）或 `凭证`（退回 `vouchers+voucher_ext`）。
    /// 用户 2026-11-29 拍板「新单优先，没单的月用凭证兜底」。
    pub source: String,
    /// 单据口径下同月**未被单据/收付款覆盖**的历史凭证张数（页头要注明「另有 N 张未纳入」）
    pub excluded_vouchers: usize,
    pub receipts: Vec<EntryVoucher>,
    pub payments: Vec<EntryVoucher>,
    pub accruals: Vec<EntryVoucher>,
    /// 投影合计：由 core 算好下发，前端只展示，禁止再 `reduce`（AGENTS 零计算红线）。
    pub totals: AccountingTotals,
    /// 需要人看一眼的问题（缺映射、缺分类、金额为零…）；不为空时 `post` 会拒绝
    pub issues: Vec<String>,
}

/// `PeriodPlan` 的合计（命令层/前端只消费，不重算）。
#[derive(Debug, Clone, Copy, Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct AccountingTotals {
    pub vouchers: usize,
    pub debit_cents: i64,
    pub credit_cents: i64,
}

impl PeriodPlan {
    pub fn total_vouchers(&self) -> usize {
        self.receipts.len() + self.payments.len() + self.accruals.len()
    }

    pub fn debit_cents(&self) -> i64 {
        self.receipts
            .iter()
            .chain(self.payments.iter())
            .chain(self.accruals.iter())
            .map(|v| v.debit_cents)
            .sum()
    }

    pub fn credit_cents(&self) -> i64 {
        self.receipts
            .iter()
            .chain(self.payments.iter())
            .chain(self.accruals.iter())
            .map(|v| v.credit_cents)
            .sum()
    }

    /// 全部凭证必须借贷相等，且没有 issues
    pub fn validate(&self) -> Result<()> {
        if !self.issues.is_empty() {
            return Err(CoreError::Invalid(format!(
                "分录还有 {} 个问题要先处理：{}",
                self.issues.len(),
                self.issues.join("；")
            )));
        }
        for v in self
            .receipts
            .iter()
            .chain(self.payments.iter())
            .chain(self.accruals.iter())
        {
            if !v.balanced() {
                return Err(CoreError::Invalid(format!(
                    "「{}」借贷不平：借 {} / 贷 {}（差 {} 分）",
                    v.summary,
                    v.debit_cents,
                    v.credit_cents,
                    v.debit_cents - v.credit_cents
                )));
            }
        }
        Ok(())
    }
}

/// 落库结果
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PostResult {
    pub period: String,
    pub vouchers: usize,
    pub lines: usize,
    pub debit_cents: i64,
    pub credit_cents: i64,
}

/// 科目映射表（前端编辑用）
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CategoryMap {
    pub category: String,
    pub account_code: String,
    pub account_name: String,
    pub direction: String,
    pub biz_domain: String,
    pub note: String,
}

/// 账户映射表
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AccountMap {
    pub account_key: String,
    pub account_code: String,
    pub account_name: String,
    pub note: String,
}

fn table_empty(conn: &Connection, table: &str) -> Result<bool> {
    let n: i64 = conn.query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |r| r.get(0))?;
    Ok(n == 0)
}

/// 首次使用时写入默认科目表（幂等：表非空就什么都不做）
pub fn seed_defaults(conn: &Connection) -> Result<()> {
    if table_empty(conn, "acct_category_maps")? {
        for (cat, code, name, dir, domain) in DEFAULT_CATEGORY_MAPS {
            conn.execute(
                "INSERT INTO acct_category_maps (category, account_code, account_name, direction, biz_domain, note, updated_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, '', datetime('now'))
                 ON CONFLICT(category) DO NOTHING",
                params![cat, code, name, dir, domain],
            )?;
        }
    }
    if table_empty(conn, "acct_account_maps")? {
        for (key, code, name) in DEFAULT_ACCOUNT_MAPS {
            conn.execute(
                "INSERT INTO acct_account_maps (account_key, account_code, account_name, note, updated_at)
                 VALUES (?1, ?2, ?3, '', datetime('now'))
                 ON CONFLICT(account_key) DO NOTHING",
                params![key, code, name],
            )?;
        }
    }
    Ok(())
}

fn category_map(conn: &Connection, category: &str) -> Result<Option<(String, String)>> {
    let mut stmt = conn
        .prepare("SELECT account_code, account_name FROM acct_category_maps WHERE category = ?1")?;
    let mut rows = stmt.query(params![category])?;
    if let Some(r) = rows.next()? {
        let code: String = r.get(0)?;
        let name: String = r.get(1)?;
        // 空科目 = 该类故意不编科目（如「未分类」），调用方按「没有映射」处理
        if code.trim().is_empty() {
            return Ok(None);
        }
        return Ok(Some((code, name)));
    }
    Ok(None)
}

fn account_map(conn: &Connection, account: &str) -> Result<Option<(String, String)>> {
    for key in [account, "_default"] {
        let mut stmt = conn.prepare(
            "SELECT account_code, account_name FROM acct_account_maps WHERE account_key = ?1",
        )?;
        let mut rows = stmt.query(params![key])?;
        if let Some(r) = rows.next()? {
            return Ok(Some((r.get(0)?, r.get(1)?)));
        }
    }
    Ok(None)
}

fn accrual_credit(conn: &Connection, category: &str) -> Result<(String, String)> {
    for (cat, code, name) in DEFAULT_ACCRUAL_CREDIT {
        if *cat == category {
            return Ok((code.to_string(), name.to_string()));
        }
    }
    // 默认贷 2202 应付账款；账户映射表里允许用 `payable` 这个键覆盖成别的科目
    let code = conn
        .query_row(
            "SELECT account_code FROM acct_account_maps WHERE account_key = 'payable'",
            [],
            |r| r.get::<_, String>(0),
        )
        .unwrap_or_else(|_| PAYABLE_CODE.to_string());
    Ok((code, "应付账款".to_string()))
}

/// 参与投影的凭证（voucher + voucher_ext 的关键列）
#[derive(Debug, Clone)]
struct CashRow {
    voucher_no: String,
    date: String,
    amount_cents: i64,
    account: String,
    counterparty: String,
    project_name: String,
    category: String,
}

/// 读一期的凭证。只算**已补必填**的：缺分类/缺金额的会被记 issue 而不是静默跳过。
fn load_cash_rows(conn: &Connection, period: &str, flow: &str) -> Result<Vec<CashRow>> {
    let mut stmt = conn.prepare(
        "SELECT v.voucher_no, v.voucher_date, COALESCE(v.amount_cents, 0), v.counterparty,
                COALESCE(e.account, ''), COALESCE(e.project_name, ''),
                COALESCE(e.category, ''), COALESCE(e.project_key, '')
           FROM vouchers v
           JOIN voucher_ext e ON e.voucher_id = v.id
          WHERE e.doc_type = ?1
            AND substr(v.voucher_date, 1, 7) = ?2
            AND e.deleted_at IS NULL
          ORDER BY v.voucher_date, v.id",
    )?;
    let rows = stmt.query_map(params![flow, period], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, i64>(2)?,
            r.get::<_, String>(3)?,
            r.get::<_, String>(4)?,
            r.get::<_, String>(5)?,
            r.get::<_, String>(6)?,
        ))
    })?;
    let mut out = Vec::new();
    for row in rows {
        let (voucher_no, date, amount_cents, counterparty, account, project_name, category) = row?;
        out.push(CashRow {
            voucher_no,
            date,
            amount_cents,
            account,
            counterparty,
            project_name,
            category,
        });
    }
    Ok(out)
}

/// 月份（YYYY-MM）
/// `2026-11-02` → `11-02`（摘要里只要月日）
fn day_of(date: &str) -> &str {
    date.get(5..).unwrap_or(date)
}

fn month_of(date: &str) -> String {
    date.chars().take(7).collect()
}

/// 项目名压缩：`卢丙哲-585kW-自投电站` → `585kW`（与脚本 `proj_short` 同规则）
fn project_short(name: &str) -> String {
    let normalized = name.replace('－', "-");
    let parts: Vec<&str> = normalized.split('-').filter(|p| !p.is_empty()).collect();
    if parts.len() >= 2 {
        parts[1].to_string()
    } else {
        name.trim().to_string()
    }
}

fn ref_range(rows: &[&CashRow], limit: usize) -> String {
    let mut refs: Vec<&str> = rows.iter().map(|r| r.voucher_no.as_str()).collect();
    refs.sort_unstable();
    refs.dedup();
    if refs.is_empty() {
        return String::new();
    }
    if refs.len() <= limit {
        refs.join("、")
    } else {
        format!("{} 等{}笔", refs[..limit].join("、"), refs.len())
    }
}

fn cat_brief(rows: &[&CashRow]) -> String {
    let mut cats: Vec<&str> = rows
        .iter()
        .map(|r| {
            let c = r.category.trim();
            if c.is_empty() {
                "其他"
            } else {
                c
            }
        })
        .collect();
    cats.sort_unstable();
    cats.dedup();
    cats.join("、")
}

/// 一期的日期边界，左闭右开：`2026-11` → `("2026-11-01", "2026-12-01")`。
///
/// 单据侧用 `documents.doc_date`、流水侧用 `payments.pay_date`；两边同一边界，
/// 避免「凭证在 11 月、单据在 10 月」的双记或漏记（评审 §6.3）。
fn period_bounds(period: &str) -> (String, String) {
    let start = format!("{period}-01");
    let mut parts = period.split('-');
    let year: i32 = parts.next().and_then(|s| s.parse().ok()).unwrap_or(9999);
    let month: i32 = parts.next().and_then(|s| s.parse().ok()).unwrap_or(12);
    let end = if month >= 12 {
        format!("{:04}-01-01", year + 1)
    } else {
        format!("{:04}-{:02}-01", year, month + 1)
    };
    (start, end)
}

/// 当月 `documents` 是否有行（决定走单据口径还是凭证兜底）。
fn document_count(conn: &Connection, start: &str, end: &str) -> Result<i64> {
    Ok(conn.query_row(
        "SELECT COUNT(*) FROM documents WHERE doc_date >= ?1 AND doc_date < ?2",
        params![start, end],
        |r| r.get(0),
    )?)
}

/// 单据口径下，同月**没有被单据/收付款覆盖**的历史凭证张数。
///
/// `voucher_id` 是新表指向旧凭证的唯一线索（documents / payments 各有一列）；
/// 两张新表都没挂的旧凭证就是「未纳入」，页头要如实告诉用户，不能装看不见。
fn uncovered_voucher_count(conn: &Connection, period: &str) -> Result<usize> {
    let n: i64 = conn.query_row(
        "SELECT COUNT(*) FROM vouchers v
          WHERE substr(v.voucher_date, 1, 7) = ?1
            AND NOT EXISTS (SELECT 1 FROM documents d WHERE d.voucher_id = v.id)
            AND NOT EXISTS (SELECT 1 FROM payments p WHERE p.voucher_id = v.id)",
        params![period],
        |r| r.get(0),
    )?;
    Ok(n as usize)
}

/// 生成一期的分录方案（不写库，供「预演」与「写入」共用）。
///
/// 数据源按月自动选择（用户 2026-11-29 拍板）：当月 `documents` 有行 → 单据口径；
/// 否则退回 `vouchers + voucher_ext`（存量凭证兜底）。
pub fn build_period(conn: &Connection, period: &str) -> Result<PeriodPlan> {
    crate::services::period::validate_period(period)?;
    seed_defaults(conn)?;
    let mut plan = PeriodPlan {
        period: period.to_string(),
        ..Default::default()
    };

    let (start, end) = period_bounds(period);
    if document_count(conn, &start, &end)? > 0 {
        plan.source = "单据".into();
        plan.excluded_vouchers = uncovered_voucher_count(conn, period)?;
        let receipts = load_payment_rows(conn, "in", &start, &end)?;
        let payments = load_payment_rows(conn, "out", &start, &end)?;
        let accruals = load_document_rows(conn, &start, &end)?;
        let stock = load_stock_rows(conn, &start, &end)?;
        build_document_receipts(conn, &mut plan, &receipts)?;
        build_document_payments(conn, &mut plan, &payments)?;
        build_document_accruals(conn, &mut plan, &accruals)?;
        build_stock_accruals(conn, &mut plan, &stock)?;
    } else {
        plan.source = "凭证".into();
        let receipts = load_cash_rows(conn, period, DOC_TYPE_CASH_IN)?;
        let payments = load_cash_rows(conn, period, DOC_TYPE_CASH_OUT)?;
        let accruals = load_accrual_rows(conn, period)?;

        build_receipts(conn, &mut plan, &receipts)?;
        build_payments(conn, &mut plan, &payments)?;
        build_accruals(conn, &mut plan, &accruals)?;
    }

    // 借贷不平的凭证直接挂 issue（不在这里调平）
    for v in plan
        .receipts
        .iter()
        .chain(plan.payments.iter())
        .chain(plan.accruals.iter())
    {
        if !v.balanced() {
            plan.issues.push(format!(
                "「{}」借贷差 {} 分",
                v.summary,
                v.debit_cents - v.credit_cents
            ));
        }
    }
    plan.totals = AccountingTotals {
        vouchers: plan.total_vouchers(),
        debit_cents: plan.debit_cents(),
        credit_cents: plan.credit_cents(),
    };
    Ok(plan)
}

/// 一笔收付款（`payments` 行 + 关联出来的往来/项目名）。
#[derive(Debug, Clone)]
struct PaymentRow {
    payment_id: String,
    date: String,
    amount_cents: i64,
    account: String,
    party_name: String,
    project_name: String,
}

/// 一张参与计提的单据（`documents` 行 + 关联出来的往来/项目名）。
#[derive(Debug, Clone)]
struct DocumentRow {
    doc_id: String,
    direction: String,
    biz_type: String,
    /// 库存单的 5 个子类型（领用出库/采购入库/退货入库/盘亏/盘盈）；非库存单为空
    sub_type: String,
    date: String,
    amount_cents: i64,
    /// #117（2026-11-30 用户拍板「计提含调整额」）：计提净额 = amount_cents − adj_cents
    adj_cents: i64,
    party_name: String,
    project_name: String,
}

fn load_payment_rows(
    conn: &Connection,
    direction: &str,
    start: &str,
    end: &str,
) -> Result<Vec<PaymentRow>> {
    let mut stmt = conn.prepare(
        "SELECT p.id, p.pay_date, p.amount_cents, p.account,
                COALESCE(pt.name, ''), COALESCE(pr.name, '')
           FROM payments p
           LEFT JOIN parties pt ON pt.code = p.party_code
           LEFT JOIN projects pr ON pr.code = p.project_code
          WHERE p.direction = ?1 AND p.pay_date >= ?2 AND p.pay_date < ?3
          ORDER BY p.pay_date, p.id",
    )?;
    let rows = stmt.query_map(params![direction, start, end], |r| {
        Ok(PaymentRow {
            payment_id: r.get(0)?,
            date: r.get(1)?,
            amount_cents: r.get(2)?,
            account: r.get(3)?,
            party_name: r.get(4)?,
            project_name: r.get(5)?,
        })
    })?;
    let mut out = Vec::new();
    for row in rows {
        out.push(row?);
    }
    Ok(out)
}

fn load_document_rows(conn: &Connection, start: &str, end: &str) -> Result<Vec<DocumentRow>> {
    // 应收/应付进计提；库存单由 `build_stock_accruals` 按子类型单独编分录（#117）。
    let mut stmt = conn.prepare(
        "SELECT d.id, d.direction, d.biz_type, COALESCE(d.sub_type, ''), d.doc_date,
                d.amount_cents, d.adj_cents,
                COALESCE(pt.name, ''), COALESCE(pr.name, '')
           FROM documents d
           LEFT JOIN parties pt ON pt.code = d.party_code
           LEFT JOIN projects pr ON pr.code = d.project_code
          WHERE d.direction IN ('receivable', 'payable')
            AND d.doc_date >= ?1 AND d.doc_date < ?2
          ORDER BY d.doc_date, d.id",
    )?;
    let rows = stmt.query_map(params![start, end], |r| {
        Ok(DocumentRow {
            doc_id: r.get(0)?,
            direction: r.get(1)?,
            biz_type: r.get(2)?,
            sub_type: r.get(3)?,
            date: r.get(4)?,
            amount_cents: r.get(5)?,
            adj_cents: r.get(6)?,
            party_name: r.get(7)?,
            project_name: r.get(8)?,
        })
    })?;
    let mut out = Vec::new();
    for row in rows {
        out.push(row?);
    }
    Ok(out)
}

fn load_stock_rows(conn: &Connection, start: &str, end: &str) -> Result<Vec<DocumentRow>> {
    let mut stmt = conn.prepare(
        "SELECT d.id, d.direction, d.biz_type, COALESCE(d.sub_type, ''), d.doc_date,
                d.amount_cents, d.adj_cents,
                COALESCE(pt.name, ''), COALESCE(pr.name, '')
           FROM documents d
           LEFT JOIN parties pt ON pt.code = d.party_code
           LEFT JOIN projects pr ON pr.code = d.project_code
          WHERE d.direction = 'stock'
            AND d.doc_date >= ?1 AND d.doc_date < ?2
          ORDER BY d.doc_date, d.id",
    )?;
    let rows = stmt.query_map(params![start, end], |r| {
        Ok(DocumentRow {
            doc_id: r.get(0)?,
            direction: r.get(1)?,
            biz_type: r.get(2)?,
            sub_type: r.get(3)?,
            date: r.get(4)?,
            amount_cents: r.get(5)?,
            adj_cents: r.get(6)?,
            party_name: r.get(7)?,
            project_name: r.get(8)?,
        })
    })?;
    let mut out = Vec::new();
    for row in rows {
        out.push(row?);
    }
    Ok(out)
}

fn account_or_default(account: &str) -> String {
    if account.trim().is_empty() {
        "未分账户".to_string()
    } else {
        account.trim().to_string()
    }
}

fn party_or_unknown(name: &str) -> String {
    if name.trim().is_empty() {
        "未填对方".to_string()
    } else {
        name.trim().to_string()
    }
}

fn payment_brief(rows: &[&PaymentRow]) -> String {
    let mut names: Vec<&str> = rows
        .iter()
        .map(|r| r.party_name.trim())
        .filter(|s| !s.is_empty())
        .collect();
    names.dedup();
    if names.is_empty() {
        "未填对方".into()
    } else if names.len() <= 3 {
        names.join("、")
    } else {
        format!("{} 等{}家", names[..3].join("、"), names.len())
    }
}

fn payment_refs(rows: &[&PaymentRow], limit: usize) -> String {
    let mut refs: Vec<&str> = rows.iter().map(|r| r.payment_id.as_str()).collect();
    refs.sort_unstable();
    refs.dedup();
    if refs.is_empty() {
        return String::new();
    }
    if refs.len() <= limit {
        refs.join("、")
    } else {
        format!("{} 等{}笔", refs[..limit].join("、"), refs.len())
    }
}

fn document_brief(rows: &[&DocumentRow]) -> String {
    let mut names: Vec<&str> = rows
        .iter()
        .map(|r| r.party_name.trim())
        .filter(|s| !s.is_empty())
        .collect();
    names.dedup();
    if names.is_empty() {
        "未填对方".into()
    } else if names.len() <= 3 {
        names.join("、")
    } else {
        format!("{} 等{}家", names[..3].join("、"), names.len())
    }
}

fn document_refs(rows: &[&DocumentRow], limit: usize) -> String {
    let mut refs: Vec<&str> = rows.iter().map(|r| r.doc_id.as_str()).collect();
    refs.sort_unstable();
    refs.dedup();
    if refs.is_empty() {
        return String::new();
    }
    if refs.len() <= limit {
        refs.join("、")
    } else {
        format!("{} 等{}笔", refs[..limit].join("、"), refs.len())
    }
}

/// 往汇总表里加一笔：key = (科目编码, 辅助名称)，
/// value = (科目名称, 金额, 项目名——`project_key` 落库/导出时用，辅助是往来时为空)。
fn add_amount(
    map: &mut BTreeMap<(String, String), (String, i64, String)>,
    code: &str,
    name: &str,
    aux: &str,
    project_key: &str,
    cents: i64,
) {
    let key = (code.to_string(), aux.trim().to_string());
    let e = map
        .entry(key)
        .or_insert_with(|| (name.to_string(), 0, project_key.trim().to_string()));
    e.1 += cents;
}

fn lines_from_map(
    map: BTreeMap<(String, String), (String, i64, String)>,
    date: &str,
    summary: &str,
    debit: bool,
    source_ref: &str,
) -> Vec<EntryLine> {
    map.into_iter()
        .map(|((code, aux), (name, cents, project_key))| EntryLine {
            entry_date: date.to_string(),
            summary: summary.to_string(),
            account_code: code,
            account_name: name,
            debit_cents: if debit { cents } else { 0 },
            credit_cents: if debit { 0 } else { cents },
            project_key,
            aux_name: aux,
            source_type: "单据".into(),
            source_ref: source_ref.to_string(),
        })
        .collect()
}

/// 单据口径的收款：借 1012/现金（按日期+账户汇总），贷 1122 应收（按往来对象）。
fn build_document_receipts(
    conn: &Connection,
    plan: &mut PeriodPlan,
    rows: &[PaymentRow],
) -> Result<()> {
    let mut groups: BTreeMap<(String, String), Vec<&PaymentRow>> = BTreeMap::new();
    for r in rows {
        groups
            .entry((r.date.clone(), account_or_default(&r.account)))
            .or_default()
            .push(r);
    }
    for ((date, account), items) in groups {
        let Some((code, name)) = account_map(conn, &account)? else {
            plan.issues.push(format!(
                "{date} 账户「{account}」没有科目映射（设置 → 科目映射）"
            ));
            continue;
        };
        let total: i64 = items.iter().map(|r| r.amount_cents).sum();
        if total <= 0 {
            plan.issues.push(format!(
                "{date} 账户「{account}」合计金额为 {total} 分，不能出凭证"
            ));
            continue;
        }
        let refs = payment_refs(&items, 4);
        let summary = format!(
            "收 {account} {} 共{}笔（{}）{refs}",
            day_of(&date),
            items.len(),
            payment_brief(&items)
        );
        let mut lines = vec![EntryLine {
            entry_date: date.clone(),
            summary: summary.clone(),
            account_code: code,
            account_name: name,
            debit_cents: total,
            credit_cents: 0,
            project_key: String::new(),
            aux_name: String::new(),
            source_type: "流水".into(),
            source_ref: refs,
        }];
        let mut by_party: BTreeMap<String, Vec<&PaymentRow>> = BTreeMap::new();
        for r in &items {
            by_party
                .entry(party_or_unknown(&r.party_name))
                .or_default()
                .push(r);
        }
        let mut credit_total = 0i64;
        for (party, its) in by_party {
            let amt: i64 = its.iter().map(|r| r.amount_cents).sum();
            credit_total += amt;
            lines.push(EntryLine {
                entry_date: date.clone(),
                summary: format!("收 {party} {}", project_short(&its[0].project_name)),
                account_code: RECEIVABLE_CODE.into(),
                account_name: "应收账款".into(),
                debit_cents: 0,
                credit_cents: amt,
                project_key: its[0].project_name.clone(),
                aux_name: party,
                source_type: "流水".into(),
                source_ref: payment_refs(&its, 4),
            });
        }
        plan.receipts.push(EntryVoucher {
            kind: "收款".into(),
            entry_date: date.clone(),
            summary: format!("收 {account} {} 共{}笔", day_of(&date), items.len()),
            lines,
            debit_cents: total,
            credit_cents: credit_total,
        });
    }
    Ok(())
}

/// 单据口径的付款：借 2202 应付（按往来对象），贷 1012/现金（按日期+账户汇总）。
///
/// 与凭证口径不同：单据口径下付款是「核销应付」，不是「直接记成本」；
/// 成本已经在计提页按单据入账，这里只冲应付，避免同一笔成本记两次。
fn build_document_payments(
    conn: &Connection,
    plan: &mut PeriodPlan,
    rows: &[PaymentRow],
) -> Result<()> {
    let mut groups: BTreeMap<(String, String), Vec<&PaymentRow>> = BTreeMap::new();
    for r in rows {
        groups
            .entry((r.date.clone(), account_or_default(&r.account)))
            .or_default()
            .push(r);
    }
    for ((date, account), items) in groups {
        let Some((code, name)) = account_map(conn, &account)? else {
            plan.issues.push(format!(
                "{date} 账户「{account}」没有科目映射（设置 → 科目映射）"
            ));
            continue;
        };
        let total: i64 = items.iter().map(|r| r.amount_cents).sum();
        if total <= 0 {
            plan.issues.push(format!(
                "{date} 账户「{account}」合计金额为 {total} 分，不能出凭证"
            ));
            continue;
        }
        let refs = payment_refs(&items, 4);
        let summary = format!(
            "付 {account} {} 共{}笔（{}）{refs}",
            day_of(&date),
            items.len(),
            payment_brief(&items)
        );
        let mut by_party: BTreeMap<String, Vec<&PaymentRow>> = BTreeMap::new();
        for r in &items {
            by_party
                .entry(party_or_unknown(&r.party_name))
                .or_default()
                .push(r);
        }
        let mut lines = Vec::new();
        let mut debit_total = 0i64;
        for (party, its) in by_party {
            let amt: i64 = its.iter().map(|r| r.amount_cents).sum();
            debit_total += amt;
            lines.push(EntryLine {
                entry_date: date.clone(),
                summary: format!("付 {party} {}", project_short(&its[0].project_name)),
                account_code: PAYABLE_CODE.into(),
                account_name: "应付账款".into(),
                debit_cents: amt,
                credit_cents: 0,
                project_key: its[0].project_name.clone(),
                aux_name: party,
                source_type: "流水".into(),
                source_ref: payment_refs(&its, 4),
            });
        }
        lines.push(EntryLine {
            entry_date: date.clone(),
            summary: summary.clone(),
            account_code: code,
            account_name: name,
            debit_cents: 0,
            credit_cents: total,
            project_key: String::new(),
            aux_name: String::new(),
            source_type: "流水".into(),
            source_ref: refs,
        });
        plan.payments.push(EntryVoucher {
            kind: "付款".into(),
            entry_date: date.clone(),
            summary: format!("付 {account} {} 共{}笔", day_of(&date), items.len()),
            lines,
            debit_cents: debit_total,
            credit_cents: total,
        });
    }
    Ok(())
}

/// 单据口径的计提：应收单 → 借 1122 / 贷 收入；应付单 → 借 成本 / 贷 2202。
///
/// 分组仍沿用「月份 + 分类」，但额外带方向：同一分类既可能出现在应收也可能出现在应付，
/// 混在一起会把收入和成本对冲掉。
fn build_document_accruals(
    conn: &Connection,
    plan: &mut PeriodPlan,
    rows: &[DocumentRow],
) -> Result<()> {
    let mut groups: BTreeMap<(String, String, String), Vec<&DocumentRow>> = BTreeMap::new();
    for r in rows {
        groups
            .entry((
                month_of(&r.date),
                r.direction.clone(),
                r.biz_type.trim().to_string(),
            ))
            .or_default()
            .push(r);
    }
    for ((month, direction, biz_type), items) in groups {
        // #117（2026-11-30 用户拍板）：计提按净额（amount − adj），与未结口径同向。
        let total: i64 = items.iter().map(|r| r.amount_cents - r.adj_cents).sum();
        if total == 0 {
            continue;
        }
        if biz_type == UNCLASSIFIED_BIZ_TYPE {
            plan.issues.push(format!(
                "{} 张单据的分类是「{UNCLASSIFIED_BIZ_TYPE}」：未分类不编科目，请先给单据指定业务类型",
                items.len()
            ));
            continue;
        }
        let Some((cat_code, cat_name)) = category_map(conn, &biz_type)? else {
            plan.issues
                .push(format!("分类「{biz_type}」没有科目映射（设置 → 科目映射）"));
            continue;
        };
        let receivable = direction == "receivable";
        let date = items[0].date.clone();
        let refs = document_refs(&items, 4);
        let summary = format!(
            "计提 {biz_type} {month}（{}）：{} {refs}",
            if receivable { "应收" } else { "应付" },
            document_brief(&items)
        );
        let (accrual_code, accrual_name) = if receivable {
            (RECEIVABLE_CODE.to_string(), "应收账款".to_string())
        } else {
            accrual_credit(conn, &biz_type)?
        };
        let mut debit_map: BTreeMap<(String, String), (String, i64, String)> = BTreeMap::new();
        let mut credit_map: BTreeMap<(String, String), (String, i64, String)> = BTreeMap::new();
        for d in &items {
            let party = party_or_unknown(&d.party_name);
            let project = d.project_name.trim();
            // 项目辅助是收入/成本的唯一维度：科目需要项目却没有项目，记 issue 不出表。
            if aux_uses_project(&cat_code) && project.is_empty() {
                plan.issues.push(format!(
                    "单据 {} 的业务类型「{biz_type}」对应科目 {cat_code} 需要项目辅助核算，但单据没有项目",
                    d.doc_id
                ));
            }
            let cat_aux = if aux_uses_project(&cat_code) {
                project.to_string()
            } else if aux_uses_party(&cat_code) {
                party.clone()
            } else {
                String::new()
            };
            let net = d.amount_cents - d.adj_cents;
            if net == 0 {
                continue;
            }
            let cents = net.abs();
            // 正常：应收＝借 1122 / 贷 分类；应付＝借 分类 / 贷 应付科目。
            // 净额为负（红字冲回/折让超原额）：借贷互换，金额取绝对值。
            let party_side_is_debit = receivable != (net < 0);
            if party_side_is_debit {
                add_amount(
                    &mut debit_map,
                    &accrual_code,
                    &accrual_name,
                    &party,
                    "",
                    cents,
                );
                add_amount(
                    &mut credit_map,
                    &cat_code,
                    &cat_name,
                    &cat_aux,
                    project,
                    cents,
                );
            } else {
                add_amount(
                    &mut credit_map,
                    &accrual_code,
                    &accrual_name,
                    &party,
                    "",
                    cents,
                );
                add_amount(
                    &mut debit_map,
                    &cat_code,
                    &cat_name,
                    &cat_aux,
                    project,
                    cents,
                );
            }
        }
        let mut lines = lines_from_map(debit_map, &date, &summary, true, &refs);
        lines.extend(lines_from_map(credit_map, &date, &summary, false, &refs));
        let debit_total: i64 = lines.iter().map(|l| l.debit_cents).sum();
        let credit_total: i64 = lines.iter().map(|l| l.credit_cents).sum();
        plan.accruals.push(EntryVoucher {
            kind: "计提".into(),
            entry_date: date,
            summary,
            lines,
            debit_cents: debit_total,
            credit_cents: credit_total,
        });
    }
    Ok(())
}

/// 库存单（`direction = 'stock'`）的分录模型（#117，2026-11-30 用户拍板「建模」）。
///
/// 口径（写进模块注释与开发日志，改之前先看这里）：
/// - 净额 = `amount − adj`；净额为负按红字处理（借贷互换、取绝对值）；
/// - **采购入库**：借 `1403 原材料`（项目辅助）/ 贷 `2202 应付账款`（对方辅助）；
/// - **退货入库**：采购入库的反向（借 2202 / 贷 1403）；
/// - **领用出库 / 盘亏**：借 业务类型对应成本科目（项目辅助）/ 贷 1403；
/// - **盘盈**：领用出库的反向（借 1403 / 贷 成本科目）；
/// - 分录按（月份, 子类型）汇总成一张凭证；缺子类型、分类为「未分类」、
///   分类无科目映射、成本科目需要项目却没有项目 → 记 issue 并跳过该行，不静默丢。
fn build_stock_accruals(
    conn: &Connection,
    plan: &mut PeriodPlan,
    rows: &[DocumentRow],
) -> Result<()> {
    let mut groups: BTreeMap<(String, String), Vec<&DocumentRow>> = BTreeMap::new();
    for r in rows {
        groups
            .entry((month_of(&r.date), r.sub_type.trim().to_string()))
            .or_default()
            .push(r);
    }
    for ((month, sub_type), items) in groups {
        if sub_type.is_empty() {
            plan.issues.push(format!(
                "{month} 有 {} 张库存单据缺少子类型（领用出库/采购入库/退货入库/盘亏/盘盈），无法编分录",
                items.len()
            ));
            continue;
        }
        if !matches!(
            sub_type.as_str(),
            "采购入库" | "退货入库" | "领用出库" | "盘亏" | "盘盈"
        ) {
            plan.issues
                .push(format!("库存子类型「{sub_type}」未建模，无法编分录"));
            continue;
        }
        let total: i64 = items.iter().map(|d| d.amount_cents - d.adj_cents).sum();
        if total == 0 {
            continue;
        }
        let inbound = matches!(sub_type.as_str(), "采购入库" | "退货入库");
        let mut debit_map: BTreeMap<(String, String), (String, i64, String)> = BTreeMap::new();
        let mut credit_map: BTreeMap<(String, String), (String, i64, String)> = BTreeMap::new();
        for d in &items {
            let net = d.amount_cents - d.adj_cents;
            if net == 0 {
                continue;
            }
            let cents = net.abs();
            let party = party_or_unknown(&d.party_name);
            let project = d.project_name.trim();
            // 入库类只动 1403/2202，不需要分类科目；出库类（领用/盘亏/盘盈）才按
            // 业务类型映射成本科目（项目辅助），故分类与项目校验只对出库类生效。
            let (cat_code, cat_name, cat_aux) = if inbound {
                (String::new(), String::new(), String::new())
            } else {
                let biz_type = d.biz_type.trim();
                if biz_type == UNCLASSIFIED_BIZ_TYPE {
                    plan.issues.push(format!(
                        "库存单据 {} 的分类是「{UNCLASSIFIED_BIZ_TYPE}」：未分类不编科目，请先指定业务类型",
                        d.doc_id
                    ));
                    continue;
                }
                let Some((cat_code, cat_name)) = category_map(conn, biz_type)? else {
                    plan.issues.push(format!(
                        "库存单据 {} 的分类「{biz_type}」没有科目映射（设置 → 科目映射）",
                        d.doc_id
                    ));
                    continue;
                };
                let cat_aux = if aux_uses_project(&cat_code) {
                    project.to_string()
                } else if aux_uses_party(&cat_code) {
                    party.clone()
                } else {
                    String::new()
                };
                if aux_uses_project(&cat_code) && project.is_empty() {
                    plan.issues.push(format!(
                        "库存单据 {} 的分类「{biz_type}」对应科目 {cat_code} 需要项目辅助核算，但单据没有项目",
                        d.doc_id
                    ));
                }
                (cat_code, cat_name, cat_aux)
            };
            // 正常方向：采购入库 借 1403 / 贷 2202；领用出库、盘亏 借 成本 / 贷 1403。
            // 退货入库、盘盈 为上述正常方向的反向；净额为负再整体互换。
            let inventory_is_debit = match sub_type.as_str() {
                "采购入库" => true,
                "退货入库" => false,
                "领用出库" | "盘亏" => false,
                "盘盈" => true,
                _ => unreachable!("子类型已在上方白名单内"),
            } != (net < 0);
            let (inv_map, other_map) = if inventory_is_debit {
                (&mut debit_map, &mut credit_map)
            } else {
                (&mut credit_map, &mut debit_map)
            };
            add_amount(
                inv_map,
                INVENTORY_CODE,
                INVENTORY_NAME,
                project,
                project,
                cents,
            );
            if inbound {
                add_amount(other_map, PAYABLE_CODE, "应付账款", &party, "", cents);
            } else {
                add_amount(other_map, &cat_code, &cat_name, &cat_aux, project, cents);
            }
        }
        let date = items[0].date.clone();
        let refs = document_refs(&items, 4);
        let summary = format!(
            "库存 {sub_type} {month}（{}张）：{} {refs}",
            items.len(),
            document_brief(&items)
        );
        let mut lines = lines_from_map(debit_map, &date, &summary, true, &refs);
        lines.extend(lines_from_map(credit_map, &date, &summary, false, &refs));
        if lines.is_empty() {
            continue;
        }
        let debit_total: i64 = lines.iter().map(|l| l.debit_cents).sum();
        let credit_total: i64 = lines.iter().map(|l| l.credit_cents).sum();
        plan.accruals.push(EntryVoucher {
            kind: "计提".into(),
            entry_date: date,
            summary,
            lines,
            debit_cents: debit_total,
            credit_cents: credit_total,
        });
    }
    Ok(())
}

fn build_receipts(conn: &Connection, plan: &mut PeriodPlan, rows: &[CashRow]) -> Result<()> {
    // 分组键：日期 + 账户（V5 的「账户」已是结算方式；同日同账户汇总成一张凭证）
    let mut groups: BTreeMap<(String, String), Vec<&CashRow>> = BTreeMap::new();
    for r in rows {
        let account = if r.account.trim().is_empty() {
            "未分账户"
        } else {
            r.account.trim()
        };
        groups
            .entry((r.date.clone(), account.to_string()))
            .or_default()
            .push(r);
    }
    for ((date, account), items) in groups {
        let Some((code, name)) = account_map(conn, &account)? else {
            plan.issues.push(format!(
                "{date} 账户「{account}」没有科目映射（设置 → 科目映射）"
            ));
            continue;
        };
        let total: i64 = items.iter().map(|r| r.amount_cents).sum();
        if total <= 0 {
            plan.issues.push(format!(
                "{date} 账户「{account}」合计金额为 {total} 分，不能出凭证"
            ));
            continue;
        }
        let refs = ref_range(&items, 4);
        let brief = cat_brief(&items);
        let mut lines = Vec::new();
        lines.push(EntryLine {
            entry_date: date.clone(),
            summary: format!(
                "收 {account} {} 共{}笔（{brief}）{refs}",
                day_of(&date),
                items.len()
            ),
            account_code: code,
            account_name: name,
            debit_cents: total,
            credit_cents: 0,
            project_key: String::new(),
            aux_name: String::new(),
            source_type: "流水".into(),
            source_ref: refs.clone(),
        });
        // 贷方：按客户分组（对方为空写「未填客户」）
        let mut by_party: BTreeMap<String, Vec<&CashRow>> = BTreeMap::new();
        for r in &items {
            let party = if r.counterparty.trim().is_empty() {
                "未填客户".to_string()
            } else {
                r.counterparty.trim().to_string()
            };
            by_party.entry(party).or_default().push(r);
        }
        let mut credit_total = 0i64;
        for (party, its) in by_party {
            let amt: i64 = its.iter().map(|r| r.amount_cents).sum();
            credit_total += amt;
            lines.push(EntryLine {
                entry_date: date.clone(),
                summary: format!(
                    "收 {party} {} {}",
                    project_short(&its[0].project_name),
                    cat_brief(&its)
                ),
                account_code: RECEIVABLE_CODE.into(),
                account_name: "应收账款".into(),
                debit_cents: 0,
                credit_cents: amt,
                project_key: its[0].project_name.clone(),
                aux_name: party.clone(),
                source_type: "流水".into(),
                source_ref: ref_range(&its, 4),
            });
        }
        plan.receipts.push(EntryVoucher {
            kind: "收款".into(),
            entry_date: date.clone(),
            summary: format!("收 {account} {} 共{}笔", day_of(&date), items.len()),
            lines,
            debit_cents: total,
            credit_cents: credit_total,
        });
    }
    Ok(())
}

fn build_payments(conn: &Connection, plan: &mut PeriodPlan, rows: &[CashRow]) -> Result<()> {
    let mut groups: BTreeMap<(String, String), Vec<&CashRow>> = BTreeMap::new();
    for r in rows {
        let account = if r.account.trim().is_empty() {
            "未分账户"
        } else {
            r.account.trim()
        };
        groups
            .entry((r.date.clone(), account.to_string()))
            .or_default()
            .push(r);
    }
    for ((date, account), items) in groups {
        let Some((code, name)) = account_map(conn, &account)? else {
            plan.issues.push(format!(
                "{date} 账户「{account}」没有科目映射（设置 → 科目映射）"
            ));
            continue;
        };
        let total: i64 = items.iter().map(|r| r.amount_cents).sum();
        if total <= 0 {
            plan.issues.push(format!(
                "{date} 账户「{account}」合计金额为 {total} 分，不能出凭证"
            ));
            continue;
        }
        let mut lines = Vec::new();
        let mut debit_total = 0i64;
        let mut mapped = true;
        // 借方：按分类多行
        let mut by_cat: BTreeMap<String, Vec<&CashRow>> = BTreeMap::new();
        for r in &items {
            let cat = if r.category.trim().is_empty() {
                "其他".to_string()
            } else {
                r.category.trim().to_string()
            };
            by_cat.entry(cat).or_default().push(r);
        }
        for (cat, its) in by_cat {
            if cat == UNCLASSIFIED_BIZ_TYPE {
                plan.issues.push(format!(
                    "{} 张单据的分类是「{UNCLASSIFIED_BIZ_TYPE}」：未分类不编科目，请先给单据指定业务类型",
                    its.len()
                ));
                mapped = false;
                continue;
            }
            let Some((acc, acc_name)) = category_map(conn, &cat)? else {
                plan.issues
                    .push(format!("分类「{cat}」没有科目映射（设置 → 科目映射）"));
                mapped = false;
                continue;
            };
            let amt: i64 = its.iter().map(|r| r.amount_cents).sum();
            debit_total += amt;
            lines.push(EntryLine {
                entry_date: date.clone(),
                summary: format!("付 {cat}：{} {}", party_brief(&its), ref_range(&its, 4)),
                account_code: acc,
                account_name: acc_name,
                debit_cents: amt,
                credit_cents: 0,
                project_key: its[0].project_name.clone(),
                aux_name: its[0].project_name.clone(),
                source_type: "流水".into(),
                source_ref: ref_range(&its, 4),
            });
        }
        // 有分类没映射：这张凭证先不出，issues 已经记下是哪一类
        if !mapped {
            continue;
        }
        lines.push(EntryLine {
            entry_date: date.clone(),
            summary: format!(
                "付 {account} {} 共{}笔（{}）{}",
                day_of(&date),
                items.len(),
                cat_brief(&items),
                ref_range(&items, 4)
            ),
            account_code: code,
            account_name: name,
            debit_cents: 0,
            credit_cents: total,
            project_key: String::new(),
            aux_name: String::new(),
            source_type: "流水".into(),
            source_ref: ref_range(&items, 4),
        });
        plan.payments.push(EntryVoucher {
            kind: "付款".into(),
            entry_date: date.clone(),
            summary: format!("付 {account} {} 共{}笔", day_of(&date), items.len()),
            lines,
            debit_cents: debit_total,
            credit_cents: total,
        });
    }
    Ok(())
}

fn party_brief(rows: &[&CashRow]) -> String {
    let mut names: Vec<&str> = rows
        .iter()
        .map(|r| r.counterparty.trim())
        .filter(|s| !s.is_empty())
        .collect();
    names.dedup();
    if names.is_empty() {
        return "未填对方".into();
    }
    if names.len() <= 3 {
        names.join("、")
    } else {
        format!("{} 等{}家", names[..3].join("、"), names.len())
    }
}

/// 计提（应收/应付单据）行
#[derive(Debug, Clone)]
struct AccrualRow {
    voucher_no: String,
    date: String,
    amount_cents: i64,
    category: String,
    counterparty: String,
}

fn load_accrual_rows(conn: &Connection, period: &str) -> Result<Vec<AccrualRow>> {
    let mut stmt = conn.prepare(
        "SELECT v.voucher_no, v.voucher_date, COALESCE(v.amount_cents, 0), v.counterparty,
                COALESCE(e.category, '')
           FROM vouchers v
           JOIN voucher_ext e ON e.voucher_id = v.id
          WHERE e.doc_type IN (?1, ?2)
            AND substr(v.voucher_date, 1, 7) = ?3
            AND e.deleted_at IS NULL
          ORDER BY v.voucher_date, v.id",
    )?;
    let rows = stmt.query_map(
        params![DOC_TYPE_RECEIVABLE, DOC_TYPE_PAYABLE, period],
        |r| {
            Ok(AccrualRow {
                voucher_no: r.get(0)?,
                date: r.get(1)?,
                amount_cents: r.get(2)?,
                counterparty: r.get(3)?,
                category: r.get(4)?,
            })
        },
    )?;
    let mut out = Vec::new();
    for row in rows {
        out.push(row?);
    }
    Ok(out)
}

fn build_accruals(conn: &Connection, plan: &mut PeriodPlan, rows: &[AccrualRow]) -> Result<()> {
    // 分组键：月份 + 分类（月末一次计提，不按天拆）
    let mut groups: BTreeMap<(String, String), Vec<&AccrualRow>> = BTreeMap::new();
    for r in rows {
        let cat = if r.category.trim().is_empty() {
            "其他".to_string()
        } else {
            r.category.trim().to_string()
        };
        groups.entry((month_of(&r.date), cat)).or_default().push(r);
    }
    for ((month, cat), items) in groups {
        let total: i64 = items.iter().map(|r| r.amount_cents).sum();
        if total <= 0 {
            continue;
        }
        if cat == UNCLASSIFIED_BIZ_TYPE {
            plan.issues.push(format!(
                "{} 张单据的分类是「{UNCLASSIFIED_BIZ_TYPE}」：未分类不编科目，请先给单据指定业务类型",
                items.len()
            ));
            continue;
        }
        let Some((acc, acc_name)) = category_map(conn, &cat)? else {
            plan.issues
                .push(format!("分类「{cat}」没有科目映射（设置 → 科目映射）"));
            continue;
        };
        let (credit_code, credit_name) = accrual_credit(conn, &cat)?;
        let refs: Vec<&str> = items.iter().map(|r| r.voucher_no.as_str()).collect();
        let summary = format!(
            "计提 {cat} {month}：{} {}",
            party_brief_accrual(&items),
            {
                let mut v = refs.clone();
                v.sort_unstable();
                v.dedup();
                if v.len() <= 4 {
                    v.join("、")
                } else {
                    format!("{} 等{}笔", v[..4].join("、"), v.len())
                }
            }
        );
        let date = items[0].date.clone();
        let lines = vec![
            EntryLine {
                entry_date: date.clone(),
                summary: summary.clone(),
                account_code: acc,
                account_name: acc_name,
                debit_cents: total,
                credit_cents: 0,
                project_key: String::new(),
                // 计提行只有往来对象、没有项目维度（AccrualRow 无项目列），
                // 故这里不写项目辅助；等计提口径带上项目再补
                aux_name: String::new(),
                source_type: "单据".into(),
                source_ref: refs.first().map(|s| s.to_string()).unwrap_or_default(),
            },
            EntryLine {
                entry_date: date.clone(),
                summary: summary.clone(),
                account_code: credit_code,
                account_name: credit_name,
                debit_cents: 0,
                credit_cents: total,
                project_key: String::new(),
                aux_name: String::new(),
                source_type: "单据".into(),
                source_ref: refs.first().map(|s| s.to_string()).unwrap_or_default(),
            },
        ];
        plan.accruals.push(EntryVoucher {
            kind: "计提".into(),
            entry_date: date,
            summary,
            lines,
            debit_cents: total,
            credit_cents: total,
        });
    }
    Ok(())
}

fn party_brief_accrual(rows: &[&AccrualRow]) -> String {
    let mut names: Vec<&str> = rows
        .iter()
        .map(|r| r.counterparty.trim())
        .filter(|s| !s.is_empty())
        .collect();
    names.dedup();
    if names.is_empty() {
        return "未填对方".into();
    }
    if names.len() <= 3 {
        names.join("、")
    } else {
        format!("{} 等{}家", names[..3].join("、"), names.len())
    }
}

/// 写入 `gl_entries`：同期间先删 draft（已导出/已记账的不动），再写新的一批。
///
/// 为什么只在 draft 上覆盖：`exported` / `booked` 代表已经反映到金蝶，
/// 删掉会让台账号与凭证号对不上。
pub fn post_period(ctx: &crate::CoreContext, period: &str) -> Result<PostResult> {
    // S1：预演、删旧 draft、写新分录必须在同一事务里。
    // 中途任何一条 INSERT 失败都整体回滚，不能留下「旧分录已删、新分录只写一半」的坏账。
    // 闭包内只拿 `&Transaction`；`build_period` 接收 `&Connection`，由 Deref 自动转换，
    // 不得在闭包里再调 `with_conn`/`with_tx`（重入护栏会直接报错）。
    let (vouchers, lines, debit, credit) = ctx.db.with_tx(|tx| {
        let plan = build_period(tx, period)?;
        plan.validate()?;

        tx.execute(
            "DELETE FROM gl_entries WHERE period = ?1 AND status = 'draft'",
            params![period],
        )?;
        let mut vouchers = 0usize;
        let mut lines = 0usize;
        let mut debit = 0i64;
        let mut credit = 0i64;
        for v in plan
            .receipts
            .iter()
            .chain(plan.payments.iter())
            .chain(plan.accruals.iter())
        {
            vouchers += 1;
            for line in &v.lines {
                tx.execute(
                    "INSERT INTO gl_entries
                       (period, entry_date, voucher_no, summary, account_code, account_name,
                        debit_cents, credit_cents, project_key, source_type, source_ref,
                        status, note, created_at)
                     VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,'draft','',datetime('now'))",
                    params![
                        period,
                        line.entry_date,
                        // 批四-A：凭证字号统一为 `记-NNN`（三位、期间内连续）。
                        // 所有 kind 共用同一递增计数器，只改前缀，不改编号序列。
                        format!("记-{:03}", vouchers),
                        line.summary,
                        line.account_code,
                        line.account_name,
                        line.debit_cents,
                        line.credit_cents,
                        line.project_key,
                        line.source_type,
                        line.source_ref,
                    ],
                )?;
                lines += 1;
                debit += line.debit_cents;
                credit += line.credit_cents;
            }
        }
        Ok((vouchers, lines, debit, credit))
    })?;

    Ok(PostResult {
        period: period.to_string(),
        vouchers,
        lines,
        debit_cents: debit,
        credit_cents: credit,
    })
}

/// 导出：KIS 引入 CSV（UTF-8 BOM，Excel 直接可开）
pub fn export_kis_csv(ctx: &crate::CoreContext, period: &str) -> Result<PathBuf> {
    // H1：先校验再拼路径，绝不能让 `../` 进入 `exports.join(period)`。
    crate::services::period::validate_period(period)?;
    let entries = list_entries(ctx, period)?;
    let dir = ctx.paths.exports.join(period);
    std::fs::create_dir_all(&dir)?;
    let path = dir.join(format!("KIS引入_{period}.csv"));
    let mut out = String::from("\u{feff}");
    // 批四-A：字段结构核对（8 列，顺序固定）；KIS/台账粘贴目标的真实列序与
    // 是否需要调整，须以一次真实观察为准——本批不猜未取证格式。
    out.push_str("日期,凭证字号,摘要,科目代码,科目名称,借方,贷方,项目\n");
    for e in &entries {
        out.push_str(&format!(
            "{},{},{},{},{},{:.2},{:.2},{}\n",
            e.entry_date,
            crate::utils::csv::escape_text(&e.voucher_no),
            crate::utils::csv::escape_text(&e.summary),
            e.account_code,
            crate::utils::csv::escape_text(&e.account_name),
            e.debit_cents as f64 / 100.0,
            e.credit_cents as f64 / 100.0,
            crate::utils::csv::escape_text(&e.project_key),
        ));
    }
    std::fs::write(&path, out)?;
    Ok(path)
}

/// 抄单纸 xlsx（收款/付款/计提/校验 四页）
#[derive(Debug, Clone)]
struct AggRow {
    code: String,
    name: String,
    aux: String,
    debit_cents: i64,
    credit_cents: i64,
}

/// 这些科目带**往来**辅助核算（辅助名称取对方名）
fn aux_uses_party(acc: &str) -> bool {
    matches!(acc, "1122" | "2202" | "2203" | "1221" | "2241" | "1121")
}

/// 这些科目带**项目**辅助核算（辅助名称取项目名）
fn aux_uses_project(acc: &str) -> bool {
    matches!(
        acc,
        "500101"
            | "500103"
            | "500104"
            | "540101"
            | "540102"
            | "540103"
            | "540105"
            | "540106"
            | "540107"
            | "160107"
            | "1403"
    )
}

fn party_legacy(conn: &Connection, name: &str) -> Result<Option<String>> {
    // 名称/简称是给人看的，code 是业务主键；单据口径传进来的是名称，
    // 但允许调用方直接给 code（`02-009`），避免同名往来取错行。
    let mut stmt = conn.prepare(
        "SELECT legacy_kis_code FROM parties
          WHERE (code = ?1 OR name = ?1 OR short_name = ?1)
            AND COALESCE(legacy_kis_code, '') <> ''
          ORDER BY CASE WHEN code = ?1 THEN 0 ELSE 1 END
          LIMIT 1",
    )?;
    let mut rows = stmt.query(params![name])?;
    if let Some(r) = rows.next()? {
        return Ok(Some(r.get::<_, String>(0)?));
    }
    Ok(None)
}

fn project_code(conn: &Connection, name: &str) -> Result<Option<String>> {
    let mut stmt = conn.prepare(
        "SELECT code FROM projects
          WHERE (code = ?1 OR name = ?1) AND COALESCE(code, '') <> ''
          ORDER BY CASE WHEN code = ?1 THEN 0 ELSE 1 END
          LIMIT 1",
    )?;
    let mut rows = stmt.query(params![name])?;
    if let Some(r) = rows.next()? {
        return Ok(Some(r.get::<_, String>(0)?));
    }
    Ok(None)
}

/// 把一张张凭证的逐笔分录压成「科目 + 辅助核算」的汇总行。
///
/// 辅助段规则（用户 2026-11-29 拍板）：往来类科目拼 `parties.legacy_kis_code`
/// （例：王汗斌 02-009 的 legacy 是 10-001，故落 `1122-10-001`，绝不能按分类推成
/// `1122-2-009`）；成本/收入类科目拼 `projects.code`。查不到编码整批拒导。
fn aggregate_group(
    conn: &Connection,
    group: &[EntryVoucher],
) -> Result<(Vec<AggRow>, Vec<String>)> {
    use std::collections::BTreeMap;

    let mut problems: Vec<String> = Vec::new();
    // key = (科目编码, 辅助核算名称)；value = (科目名称, 借, 贷)
    let mut acc: BTreeMap<(String, String), (String, i64, i64)> = BTreeMap::new();
    for v in group {
        for line in &v.lines {
            let is_party = aux_uses_party(&line.account_code);
            let is_project = aux_uses_project(&line.account_code);
            let aux_name = if is_party || is_project {
                line.aux_name.trim().to_string()
            } else {
                String::new()
            };
            let code = if aux_name.is_empty() {
                line.account_code.clone()
            } else {
                let resolved = if is_party {
                    party_legacy(conn, &aux_name)?
                } else {
                    project_code(conn, &aux_name)?
                };
                match resolved {
                    Some(c) => format!("{}-{}", line.account_code, c),
                    None => {
                        let kind = if is_party { "往来对象" } else { "项目" };
                        let msg = format!(
                            "科目 {} 的辅助核算「{aux_name}」在{kind}里找不到编码（凭证 {}）",
                            line.account_code, v.summary
                        );
                        if !problems.contains(&msg) {
                            problems.push(msg);
                        }
                        line.account_code.clone()
                    }
                }
            };
            let e = acc
                .entry((code, aux_name))
                .or_insert_with(|| (line.account_name.clone(), 0, 0));
            e.1 += line.debit_cents;
            e.2 += line.credit_cents;
        }
    }
    let rows = acc
        .into_iter()
        .map(|((code, aux), (name, debit_cents, credit_cents))| AggRow {
            code,
            name,
            aux,
            debit_cents,
            credit_cents,
        })
        .collect();
    Ok((rows, problems))
}

/// 页头口径说明：整月只用一个数据源，必须让抄单的人一眼看见用的是哪种。
fn period_source_note(plan: &PeriodPlan) -> String {
    if plan.source == "单据" {
        if plan.excluded_vouchers > 0 {
            format!(
                "本月口径：单据；另有 {} 张历史凭证未纳入",
                plan.excluded_vouchers
            )
        } else {
            "本月口径：单据".to_string()
        }
    } else {
        "本月口径：凭证".to_string()
    }
}

pub fn export_copy_sheet(ctx: &crate::CoreContext, period: &str) -> Result<PathBuf> {
    use rust_xlsxwriter::{Format, FormatAlign, Workbook};

    crate::services::period::validate_period(period)?;
    let plan = ctx.db.with_conn(|c| build_period(c, period))?;
    // 抄单纸是拿去手工录账的，任何 issue（缺映射/未分类/不平）都意味着这张纸会教人记错，
    // 宁可不出。与 handoff「错了比不出更麻烦」同一条规矩。
    plan.validate()?;
    let dir = ctx.paths.exports.join(period);
    std::fs::create_dir_all(&dir)?;
    let path = dir.join(format!("抄单纸_{period}.xlsx"));

    let mut wb = Workbook::new();
    let bold = Format::new().set_bold();
    let money = Format::new().set_num_format("#,##0.00");
    let wrap = Format::new().set_align(FormatAlign::Left).set_text_wrap();

    // 2026-11-29 P9：抄单纸改为**按科目汇总**（原来逐笔平铺、科目只写一级码）。
    // 列序照金蝶凭证录入的顺序：先选科目、再选辅助核算名称、最后填金额。
    let header = ["科目编码", "科目名称", "辅助核算名称", "借方", "贷方"];
    let mut problems: Vec<String> = Vec::new();
    let grouped = ctx.db.with_conn(|c| {
        let mut out = Vec::new();
        for g in [&plan.receipts, &plan.payments, &plan.accruals] {
            out.push(aggregate_group(c, g)?);
        }
        Ok(out)
    })?;
    let sheets = [
        (
            "收款",
            &plan.receipts,
            "收款凭证（按科目汇总）：借 1012 其他货币资金，贷 1122 应收账款（按客户辅助核算）",
        ),
        (
            "付款",
            &plan.payments,
            "付款凭证（按科目汇总）：借 成本/费用（按项目辅助核算），贷 1012 其他货币资金",
        ),
        (
            "计提",
            &plan.accruals,
            "计提凭证（按科目汇总）：借 成本/费用，贷 应付/其他应付款（月末一次）",
        ),
    ];
    for ((sheet_name, group, base_note), (rows, mut sheet_problems)) in
        sheets.into_iter().zip(grouped)
    {
        let note = format!("{base_note}。{}", period_source_note(&plan));
        let sheet = wb.add_worksheet();
        sheet.set_name(sheet_name)?;
        sheet.write_string(0, 0, &note)?;
        sheet.merge_range(0, 0, 0, 4, &note, &wrap)?;
        for (c, h) in header.iter().enumerate() {
            sheet.write_with_format(1, c as u16, *h, &bold)?;
        }
        problems.append(&mut sheet_problems);
        let (mut debit_sum, mut credit_sum) = (0i64, 0i64);
        let mut row = 2u32;
        for r in &rows {
            sheet.write_string(row, 0, &r.code)?;
            sheet.write_string(row, 1, &r.name)?;
            sheet.write_string(row, 2, &r.aux)?;
            if r.debit_cents != 0 {
                sheet.write_with_format(row, 3, r.debit_cents as f64 / 100.0, &money)?;
            }
            if r.credit_cents != 0 {
                sheet.write_with_format(row, 4, r.credit_cents as f64 / 100.0, &money)?;
            }
            debit_sum += r.debit_cents;
            credit_sum += r.credit_cents;
            row += 1;
        }
        sheet.write_with_format(row, 0, "合计", &bold)?;
        sheet.write_with_format(row, 3, debit_sum as f64 / 100.0, &money)?;
        sheet.write_with_format(row, 4, credit_sum as f64 / 100.0, &money)?;
        // 汇总合计必须等于逐笔分录合计（两边都算一遍来对）
        let raw_debit: i64 = group.iter().map(|v| v.debit_cents).sum();
        let raw_credit: i64 = group.iter().map(|v| v.credit_cents).sum();
        if debit_sum != raw_debit || credit_sum != raw_credit || debit_sum != credit_sum {
            problems.push(format!(
                "{sheet_name}页汇总不平：借方 {} 分、贷方 {} 分；逐笔借方 {} 分、贷方 {} 分",
                debit_sum, credit_sum, raw_debit, raw_credit
            ));
        }
        for (c, w) in [(0u16, 18.0), (1, 30.0), (2, 22.0), (3, 16.0), (4, 16.0)] {
            sheet.set_column_width(c, w)?;
        }
        sheet.set_freeze_panes(2, 0)?;
    }
    if !problems.is_empty() {
        // 有问题的抄单纸不出：用户拿它去金蝶录账，错了比不出更麻烦
        return Err(CoreError::Invalid(format!(
            "抄单纸未生成：{}",
            problems.join("；")
        )));
    }

    let sheet = wb.add_worksheet();
    sheet.set_name("校验")?;
    let note = period_source_note(&plan);
    sheet.merge_range(0, 0, 0, 4, &note, &wrap)?;
    for (c, h) in ["项目", "凭证数", "借方合计", "贷方合计", "差额"]
        .iter()
        .enumerate()
    {
        sheet.write_with_format(1, c as u16, *h, &bold)?;
    }
    let mut r = 2u32;
    for (name, group) in [
        ("收款", &plan.receipts),
        ("付款", &plan.payments),
        ("计提", &plan.accruals),
    ] {
        let debit: i64 = group.iter().map(|v| v.debit_cents).sum();
        let credit: i64 = group.iter().map(|v| v.credit_cents).sum();
        sheet.write_string(r, 0, name)?;
        sheet.write_number(r, 1, group.len() as f64)?;
        sheet.write_with_format(r, 2, debit as f64 / 100.0, &money)?;
        sheet.write_with_format(r, 3, credit as f64 / 100.0, &money)?;
        sheet.write_with_format(r, 4, (debit - credit) as f64 / 100.0, &money)?;
        r += 1;
    }
    let total_debit = plan.debit_cents();
    let total_credit = plan.credit_cents();
    sheet.write_with_format(r, 0, "合计", &bold)?;
    sheet.write_with_format(r + 1, 0, "差额（必须为 0）", &bold)?;
    sheet.write_with_format(
        r + 1,
        4,
        (total_debit - total_credit) as f64 / 100.0,
        &money,
    )?;
    wb.save(&path)?;
    Ok(path)
}

/// 导出：V5「8 凭证分录」批量写入用的 JSON（来源类型 + 来源编号幂等）
pub fn export_v5_entries(ctx: &crate::CoreContext, period: &str) -> Result<PathBuf> {
    crate::services::period::validate_period(period)?;
    let entries = list_entries(ctx, period)?;
    let dir = ctx.paths.exports.join(period);
    std::fs::create_dir_all(&dir)?;
    let path = dir.join(format!("V5凭证分录_{period}.json"));
    let rows: Vec<serde_json::Value> = entries
        .iter()
        .map(|e| {
            serde_json::json!({
                "期间": e.period,
                "凭证日期": e.entry_date,
                "凭证字号": e.voucher_no,
                "摘要": e.summary,
                "科目代码": e.account_code,
                "科目名称": e.account_name,
                "借方": e.debit_cents as f64 / 100.0,
                "贷方": e.credit_cents as f64 / 100.0,
                "项目": e.project_key,
                "来源类型": e.source_type,
                "来源编号": e.source_ref,
                "状态": "草稿",
            })
        })
        .collect();
    std::fs::write(&path, serde_json::to_vec_pretty(&rows)?)?;
    Ok(path)
}

/// 分录行（库里的形态，含期间与凭证字号）
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GlEntry {
    pub id: i64,
    pub period: String,
    pub entry_date: String,
    pub voucher_no: String,
    pub summary: String,
    pub account_code: String,
    pub account_name: String,
    pub debit_cents: i64,
    pub credit_cents: i64,
    pub project_key: String,
    pub source_type: String,
    pub source_ref: String,
    pub status: String,
}

pub fn list_entries(ctx: &crate::CoreContext, period: &str) -> Result<Vec<GlEntry>> {
    crate::services::period::validate_period(period)?;
    ctx.db.with_conn(|c| {
        let mut stmt = c.prepare(
            "SELECT id, period, entry_date, voucher_no, summary, account_code, account_name,
                    debit_cents, credit_cents, project_key, source_type, source_ref, status
               FROM gl_entries WHERE period = ?1
              ORDER BY entry_date, voucher_no, id",
        )?;
        let rows = stmt.query_map(params![period], |r| {
            Ok(GlEntry {
                id: r.get(0)?,
                period: r.get(1)?,
                entry_date: r.get(2)?,
                voucher_no: r.get(3)?,
                summary: r.get(4)?,
                account_code: r.get(5)?,
                account_name: r.get(6)?,
                debit_cents: r.get(7)?,
                credit_cents: r.get(8)?,
                project_key: r.get(9)?,
                source_type: r.get(10)?,
                source_ref: r.get(11)?,
                status: r.get(12)?,
            })
        })?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        Ok(out)
    })
}

/// 列出科目映射（前端「设置 → 科目映射」用）
pub fn list_category_maps(ctx: &crate::CoreContext) -> Result<Vec<CategoryMap>> {
    ctx.db.with_conn(|c| {
        seed_defaults(c)?;
        let mut stmt = c.prepare(
            "SELECT category, account_code, account_name, direction, biz_domain, note
               FROM acct_category_maps ORDER BY category",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok(CategoryMap {
                category: r.get(0)?,
                account_code: r.get(1)?,
                account_name: r.get(2)?,
                direction: r.get(3)?,
                biz_domain: r.get(4)?,
                note: r.get(5)?,
            })
        })?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        Ok(out)
    })
}

/// 列账户映射
pub fn list_account_maps(ctx: &crate::CoreContext) -> Result<Vec<AccountMap>> {
    ctx.db.with_conn(|c| {
        seed_defaults(c)?;
        let mut stmt = c.prepare(
            "SELECT account_key, account_code, account_name, note
               FROM acct_account_maps ORDER BY account_key",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok(AccountMap {
                account_key: r.get(0)?,
                account_code: r.get(1)?,
                account_name: r.get(2)?,
                note: r.get(3)?,
            })
        })?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        Ok(out)
    })
}

/// 覆盖式保存一张分类映射（改错科目是最常见的操作）
pub fn upsert_category_map(ctx: &crate::CoreContext, m: &CategoryMap) -> Result<()> {
    if m.category.trim().is_empty() {
        return Err(CoreError::Invalid("分类不能为空".into()));
    }
    if m.account_code.trim().is_empty() {
        return Err(CoreError::Invalid("科目代码不能为空".into()));
    }
    if m.direction != "借" && m.direction != "贷" {
        return Err(CoreError::Invalid(format!(
            "借贷方向只能是「借」或「贷」，收到「{}」",
            m.direction
        )));
    }
    ctx.db.with_conn(|c| {
        c.execute(
            "INSERT INTO acct_category_maps
               (category, account_code, account_name, direction, biz_domain, note, updated_at)
             VALUES (?1,?2,?3,?4,?5,?6,datetime('now'))
             ON CONFLICT(category) DO UPDATE SET
               account_code=excluded.account_code,
               account_name=excluded.account_name,
               direction=excluded.direction,
               biz_domain=excluded.biz_domain,
               note=excluded.note,
               updated_at=excluded.updated_at",
            params![
                m.category.trim(),
                m.account_code.trim(),
                m.account_name.trim(),
                m.direction,
                m.biz_domain.trim(),
                m.note.trim(),
            ],
        )?;
        Ok(())
    })
}

/// 覆盖式保存一张账户映射
pub fn upsert_account_map(ctx: &crate::CoreContext, m: &AccountMap) -> Result<()> {
    if m.account_key.trim().is_empty() {
        return Err(CoreError::Invalid("账户不能为空".into()));
    }
    if m.account_code.trim().is_empty() {
        return Err(CoreError::Invalid("科目代码不能为空".into()));
    }
    ctx.db.with_conn(|c| {
        c.execute(
            "INSERT INTO acct_account_maps
               (account_key, account_code, account_name, note, updated_at)
             VALUES (?1,?2,?3,?4,datetime('now'))
             ON CONFLICT(account_key) DO UPDATE SET
               account_code=excluded.account_code,
               account_name=excluded.account_name,
               note=excluded.note,
               updated_at=excluded.updated_at",
            params![
                m.account_key.trim(),
                m.account_code.trim(),
                m.account_name.trim(),
                m.note.trim(),
            ],
        )?;
        Ok(())
    })
}

/// 期间列表（含分录统计），前端「期间」页用
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PeriodRow {
    pub period: String,
    pub status: String,
    pub vouchers: i64,
    pub debit_cents: i64,
    pub credit_cents: i64,
    pub note: String,
}

pub fn list_periods(ctx: &crate::CoreContext) -> Result<Vec<PeriodRow>> {
    ctx.db.with_conn(|c| {
        let mut stmt = c.prepare(
            "SELECT g.period,
                    COALESCE(p.status, 'open'),
                    COUNT(DISTINCT g.voucher_no),
                    COALESCE(SUM(g.debit_cents), 0),
                    COALESCE(SUM(g.credit_cents), 0),
                    COALESCE(p.note, '')
               FROM gl_entries g
               LEFT JOIN gl_periods p ON p.period = g.period
              GROUP BY g.period
              ORDER BY g.period DESC",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok(PeriodRow {
                period: r.get(0)?,
                status: r.get(1)?,
                vouchers: r.get(2)?,
                debit_cents: r.get(3)?,
                credit_cents: r.get(4)?,
                note: r.get(5)?,
            })
        })?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        Ok(out)
    })
}

/// 关闭 / 重开期间。关账后不再允许覆盖 draft（要改先重开）。
pub fn set_period_status(ctx: &crate::CoreContext, period: &str, status: &str) -> Result<()> {
    crate::services::period::validate_period(period)?;
    if status != "open" && status != "closed" {
        return Err(CoreError::Invalid(format!(
            "期间状态只能是 open / closed，收到「{status}」"
        )));
    }
    ctx.db.with_conn(|c| {
        c.execute(
            "INSERT INTO gl_periods (period, status, note, updated_at)
             VALUES (?1, ?2, '', datetime('now'))
             ON CONFLICT(period) DO UPDATE SET status=excluded.status, updated_at=excluded.updated_at",
            params![period, status],
        )?;
        Ok(())
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::schema;
    use crate::models::biz::BizFields;
    use crate::models::Voucher;
    use crate::models::{NewVoucher, VoucherStatus};

    /// 每个用例一个**独立**临时库目录（t69 / 终验 F3）。
    ///
    /// 旧写法是 `temp_dir()/vs-accounting-{pid}-{纳秒}`：macOS 上 `SystemTime::now()`
    /// 粒度粗到连续两次取值相同（实测 delta 可到 0 ns），同模块 6 个用例并行时会撞进
    /// 同一目录，两个 `Database` 同时跑 `schema::init` → `ALTER` 撞列
    /// （`duplicate column name: …`）。改用 `tempfile::TempDir`：名由库随机生成、
    /// 天然唯一，且 Drop 即删（不再往 /tmp 里留垃圾）。
    ///
    /// 返回 `TempDir` 是为了让目录活到用例结束——只持有 `CoreContext` 的话，
    /// 目录会在 helper 返回时被删掉。
    fn ctx() -> (tempfile::TempDir, crate::CoreContext) {
        let dir = tempfile::TempDir::new().expect("建临时目录");
        let c = crate::CoreContext::init(Some(dir.path().to_path_buf())).unwrap();
        c.db.with_conn(|conn| {
            schema::init(conn)?;
            Ok(())
        })
        .unwrap();
        (dir, c)
    }

    fn add(
        ctx: &crate::CoreContext,
        seq: usize,
        date: &str,
        amount: i64,
        counter: &str,
        biz: BizFields,
    ) -> Voucher {
        ctx.db
            .with_conn(|c| {
                let v = crate::db::repos::voucher_repo::insert(
                    c,
                    &NewVoucher {
                        voucher_no: format!("2026-11-01-{seq:02}"),
                        voucher_date: date.into(),
                        description: "测试".into(),
                        counterparty: counter.into(),
                        amount_cents: Some(amount),
                        status: Some(VoucherStatus::Draft),
                        tags: vec![],
                        note: String::new(),
                        ledger_ref: None,
                    },
                )?;
                crate::services::biz::save(c, v.id, &biz)?;
                Ok(v)
            })
            .unwrap()
    }

    #[test]
    fn seed_writes_default_account_and_category_maps() {
        let (_dir, c) = ctx();
        let cats = list_category_maps(&c).unwrap();
        let accs = list_account_maps(&c).unwrap();
        assert!(cats
            .iter()
            .any(|m| m.category == "材料" && m.account_code == "540101"));
        // 2026-11-29 用户拍板：银行/微信/支付宝统一走 1012（账套无 1002）
        assert!(accs
            .iter()
            .any(|m| m.account_key == "微信" && m.account_code == "1012"));
        assert!(accs
            .iter()
            .any(|m| m.account_key == "_default" && m.account_code == "1012"));
        // 词表改名后「并网费用」必须查得到科目；旧名「并网费」保留兼容
        for name in ["并网费用", "并网费"] {
            assert!(
                cats.iter()
                    .any(|m| m.category == name && m.account_code == "540103"),
                "分类「{name}」应映射到 540103"
            );
        }
        // 「未分类」故意不落科目行：它由 UNCLASSIFIED_BIZ_TYPE 常量在投影时拒掉，
        // 避免被误当成「映射到空科目」而静默出表
        assert!(!cats.iter().any(|m| m.category == UNCLASSIFIED_BIZ_TYPE));
        // 幂等：再跑一次不会重复
        c.db.with_conn(seed_defaults).unwrap();
        assert_eq!(list_category_maps(&c).unwrap().len(), cats.len());
    }

    #[test]
    fn receipt_groups_by_date_and_account_then_customer() {
        let (_dir, c) = ctx();
        add(
            &c,
            1,
            "2026-11-02",
            50_000,
            "张帅",
            BizFields {
                doc_type: DOC_TYPE_CASH_IN.into(),
                category: "电费".into(),
                flow_dir: "收".into(),
                account: "银行转账".into(),
                project_name: "张帅-585kW-自投电站".into(),
                ..Default::default()
            },
        );
        add(
            &c,
            2,
            "2026-11-02",
            30_000,
            "李四",
            BizFields {
                doc_type: DOC_TYPE_CASH_IN.into(),
                category: "电费".into(),
                flow_dir: "收".into(),
                account: "银行转账".into(),
                project_name: "李四-100kW".into(),
                ..Default::default()
            },
        );
        let plan =
            c.db.with_conn(|conn| build_period(conn, "2026-11"))
                .unwrap();
        assert_eq!(plan.receipts.len(), 1, "同日同账户合成一张");
        let v = &plan.receipts[0];
        assert_eq!(v.debit_cents, 80_000);
        assert_eq!(v.credit_cents, 80_000);
        assert!(v.balanced());
        // 贷方按客户拆成两行
        let credits: Vec<_> = v.lines.iter().filter(|l| l.credit_cents > 0).collect();
        assert_eq!(credits.len(), 2);
    }

    #[test]
    fn missing_category_mapping_is_reported_not_guessed() {
        let (_dir, c) = ctx();
        add(
            &c,
            1,
            "2026-11-03",
            10_000,
            "王五",
            BizFields {
                doc_type: DOC_TYPE_CASH_OUT.into(),
                category: "没有的分类".into(),
                flow_dir: "付".into(),
                account: "银行转账".into(),
                ..Default::default()
            },
        );
        let plan =
            c.db.with_conn(|conn| build_period(conn, "2026-11"))
                .unwrap();
        assert!(plan.payments.is_empty());
        assert!(plan.issues.iter().any(|i| i.contains("没有的分类")));
        assert!(plan.validate().is_err());
    }

    #[test]
    fn accrual_groups_by_month_and_category() {
        let (_dir, c) = ctx();
        for (i, (d, a)) in [("2026-11-01", 20_000), ("2026-11-20", 10_000)]
            .into_iter()
            .enumerate()
        {
            add(
                &c,
                i + 1,
                d,
                a,
                "供应商A",
                BizFields {
                    doc_type: DOC_TYPE_PAYABLE.into(),
                    category: "施工外包".into(),
                    ..Default::default()
                },
            );
        }
        let plan =
            c.db.with_conn(|conn| build_period(conn, "2026-11"))
                .unwrap();
        assert_eq!(plan.accruals.len(), 1);
        let v = &plan.accruals[0];
        assert_eq!(v.debit_cents, 30_000);
        assert_eq!(v.credit_cents, 30_000);
        assert_eq!(v.lines.len(), 2);
        assert_eq!(v.lines[1].account_code, PAYABLE_CODE);
    }

    #[test]
    fn post_then_export_kis_csv_and_copy_sheet() {
        let (_dir, c) = ctx();
        add(
            &c,
            1,
            "2026-11-05",
            12_850,
            "张帅",
            BizFields {
                doc_type: DOC_TYPE_CASH_IN.into(),
                category: "电费".into(),
                flow_dir: "收".into(),
                account: "银行转账".into(),
                ..Default::default()
            },
        );
        let r = post_period(&c, "2026-11").unwrap();
        assert_eq!(r.vouchers, 1);
        assert_eq!(r.debit_cents, 12_850);
        let entries = list_entries(&c, "2026-11").unwrap();
        assert_eq!(entries.len(), 2);
        // 同一字号下不得出现完全重复的分录行（同号只允许借/贷两行各一条）。
        let duplicate_lines: i64 = c
            .db
            .with_conn(|conn| {
                Ok(conn.query_row(
                    "SELECT COUNT(*) FROM (
                        SELECT period, voucher_no, entry_date, account_code, debit_cents, credit_cents
                        FROM gl_entries WHERE period = '2026-11'
                        GROUP BY period, voucher_no, entry_date, account_code, debit_cents, credit_cents
                        HAVING COUNT(*) > 1
                     )",
                    [],
                    |r| r.get(0),
                )?)
            })
            .unwrap();
        assert_eq!(duplicate_lines, 0, "同一字号下不得有重复分录行");

        let csv = export_kis_csv(&c, "2026-11").unwrap();
        let text = std::fs::read_to_string(&csv).unwrap();
        assert!(text.contains("1122"));
        assert!(text.contains("128.50"));
        // 抄单纸要按「科目 + 辅助核算」汇总，辅助段取往来对象的 legacy 编码，
        // 故先补一条往来对象主数据（生产里由 P1 的 74 条种子提供）
        seed_party(&c, "张帅", "10-007");
        let xlsx = export_copy_sheet(&c, "2026-11").unwrap();
        assert!(xlsx.exists());
        let json = export_v5_entries(&c, "2026-11").unwrap();
        let rows: Vec<serde_json::Value> =
            serde_json::from_slice(&std::fs::read(&json).unwrap()).unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0]["来源类型"], "流水");
    }

    /// S1：`post_period` 的「删旧 draft + 写新分录」必须在同一事务里。
    /// 用 SQLite 触发器强制第二张凭证插入失败，验证旧分录原样保留、没有半套新行。
    #[test]
    fn post_period_rolls_back_draft_when_insert_fails() {
        fn snapshot(c: &crate::CoreContext) -> Vec<(i64, String, String, String, i64, i64)> {
            list_entries(c, "2026-11")
                .unwrap()
                .into_iter()
                .map(|e| {
                    (
                        e.id,
                        e.voucher_no,
                        e.account_code,
                        e.summary,
                        e.debit_cents,
                        e.credit_cents,
                    )
                })
                .collect()
        }

        let (_dir, c) = ctx();
        add(
            &c,
            1,
            "2026-11-05",
            12_850,
            "张帅",
            BizFields {
                doc_type: DOC_TYPE_CASH_IN.into(),
                category: "电费".into(),
                flow_dir: "收".into(),
                account: "银行转账".into(),
                ..Default::default()
            },
        );
        post_period(&c, "2026-11").unwrap();
        let before = snapshot(&c);
        assert!(!before.is_empty(), "首次 post 应留下 draft 分录");

        // 第二张凭证（不同日期 → 独立凭证号 记-002）
        add(
            &c,
            2,
            "2026-11-06",
            20_000,
            "李四",
            BizFields {
                doc_type: DOC_TYPE_CASH_IN.into(),
                category: "电费".into(),
                flow_dir: "收".into(),
                account: "银行转账".into(),
                ..Default::default()
            },
        );
        c.db.with_conn(|conn| {
            conn.execute_batch(
                "CREATE TRIGGER fail_second BEFORE INSERT ON gl_entries
                 WHEN NEW.voucher_no = '记-002'
                 BEGIN SELECT RAISE(ABORT, 'boom'); END;",
            )?;
            Ok(())
        })
        .unwrap();

        let err = post_period(&c, "2026-11").unwrap_err().to_string();
        assert!(
            err.contains("boom") || err.to_lowercase().contains("abort"),
            "应把触发器错误透出，实际：{err}"
        );

        // 没有事务时：旧行被 DELETE，且已插入的半套 记-001 会留下（id 变化/多出行）。
        let after = snapshot(&c);
        assert_eq!(
            after, before,
            "失败后旧 draft 必须原样保留，不得留下半套新行"
        );

        c.db.with_conn(|conn| {
            conn.execute("DROP TRIGGER fail_second", [])?;
            Ok(())
        })
        .unwrap();
        let r = post_period(&c, "2026-11").unwrap();
        assert_eq!(r.vouchers, 2, "删除触发器后应正常写入两张凭证");
        assert_eq!(snapshot(&c).len(), 4);
    }

    /// M16：KIS 导出的文本列也要中和公式前缀，数值列保持不变。
    #[test]
    fn kis_csv_neutralizes_formula_prefix() {
        let (_dir, c) = ctx();
        add(
            &c,
            1,
            "2026-11-05",
            12_850,
            "张帅",
            BizFields {
                doc_type: DOC_TYPE_CASH_IN.into(),
                category: "电费".into(),
                flow_dir: "收".into(),
                account: "银行转账".into(),
                ..Default::default()
            },
        );
        post_period(&c, "2026-11").unwrap();
        c.db.with_conn(|conn| {
            conn.execute(
                "UPDATE gl_entries SET summary = '=1+1' WHERE period = '2026-11'",
                [],
            )?;
            Ok(())
        })
        .unwrap();
        let path = export_kis_csv(&c, "2026-11").unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(
            text.contains("'=1+1"),
            "KIS CSV 摘要必须中和公式前缀：{text}"
        );
        assert!(text.contains("128.50"), "金额列必须保持数值：{text}");
    }

    /// H1：非法期间必须在查询/导出之前被拒，绝不能拿去拼 `exports/<period>`。
    #[test]
    fn invalid_period_is_rejected_before_query_or_export() {
        let (_dir, c) = ctx();
        for bad in ["../evil", "2026-11/..", "2026-13", "2026-00", "2026-1", ""] {
            assert!(
                c.db.with_conn(|conn| build_period(conn, bad)).is_err(),
                "build_period 应拒绝非法期间 {bad:?}"
            );
            assert!(
                list_entries(&c, bad).is_err(),
                "list_entries 应拒绝非法期间 {bad:?}"
            );
            assert!(
                export_kis_csv(&c, bad).is_err(),
                "export_kis_csv 应拒绝非法期间 {bad:?}"
            );
            assert!(
                export_copy_sheet(&c, bad).is_err(),
                "export_copy_sheet 应拒绝非法期间 {bad:?}"
            );
            assert!(
                export_v5_entries(&c, bad).is_err(),
                "export_v5_entries 应拒绝非法期间 {bad:?}"
            );
        }
        assert!(
            !c.paths.exports.join("../evil").exists(),
            "非法期间不得在 exports 之外创建目录"
        );
    }

    /// 建一条往来对象（只给抄单纸辅助核算用）
    fn seed_party(c: &crate::CoreContext, name: &str, legacy: &str) {
        let id = format!("party-test-{name}");
        c.db.with_conn(|conn| {
            conn.execute(
                "INSERT INTO parties (id, code, name, category, roles, legacy_kis_code, status,
                                      created_at, updated_at)
                 VALUES (?1, ?2, ?2, '02', '[\"customer\"]', ?3, 'active',
                         datetime('now'), datetime('now'))",
                params![id, name, legacy],
            )?;
            Ok(())
        })
        .unwrap();
    }

    #[test]
    fn copy_sheet_refuses_when_party_has_no_legacy_code() {
        let (_dir, c) = ctx();
        add(
            &c,
            1,
            "2026-11-02",
            50_000,
            "无名氏",
            BizFields {
                doc_type: "资金收".to_string(),
                category: "工商业安装款".into(),
                account: "银行转账".into(),
                ..Default::default()
            },
        );
        post_period(&c, "2026-11").unwrap();
        // 往来对象里没有「无名氏」→ 整批拒导，且点名是谁
        let err = export_copy_sheet(&c, "2026-11").unwrap_err().to_string();
        assert!(
            err.contains("1122") && err.contains("无名氏"),
            "拒导文案应点名科目与辅助对象，实际：{err}"
        );
    }

    /// 建一个项目（只给抄单纸项目辅助用）
    fn add_project(c: &crate::CoreContext, code: &str, name: &str) {
        c.db.with_conn(|conn| {
            conn.execute(
                "INSERT INTO projects (id, code, name, created_at, updated_at)
                 VALUES (?1, ?2, ?3, datetime('now'), datetime('now'))",
                params![format!("proj-test-{code}"), code, name],
            )?;
            Ok(())
        })
        .unwrap();
    }

    /// 建一张单据（P1 三表口径：金额恒正、方向由 direction 表达）
    fn add_document(
        c: &crate::CoreContext,
        direction: &str,
        biz_type: &str,
        date: &str,
        amount_cents: i64,
        party_code: &str,
        project_code: &str,
    ) -> String {
        c.db.with_conn(|conn| {
            let doc = crate::services::documents::create(
                conn,
                &crate::services::documents::DocumentInput {
                    direction: direction.into(),
                    biz_type: biz_type.into(),
                    sub_type: if direction == "stock" {
                        Some("采购入库".into())
                    } else {
                        None
                    },
                    doc_date: date.into(),
                    amount_cents,
                    party_code: party_code.into(),
                    project_code: project_code.into(),
                    ..Default::default()
                },
            )?;
            Ok(doc.id)
        })
        .unwrap()
    }

    /// 建一笔收付款（不核销，只验证投影）
    fn add_payment(
        c: &crate::CoreContext,
        direction: &str,
        date: &str,
        amount_cents: i64,
        account: &str,
        party_code: &str,
        project_code: &str,
    ) {
        c.db.with_conn(|conn| {
            crate::services::payments::create(
                conn,
                &crate::services::payments::PaymentInput {
                    direction: direction.into(),
                    pay_date: date.into(),
                    account: account.into(),
                    amount_cents,
                    party_code: party_code.into(),
                    project_code: project_code.into(),
                    ..Default::default()
                },
            )?;
            Ok(())
        })
        .unwrap();
    }

    #[test]
    fn documents_month_uses_documents_and_party_legacy_not_category() {
        let (_dir, c) = ctx();
        add_project(&c, "GY-2026-900", "测试电站");
        // 同月的历史凭证（没挂单据）：应被计入「未纳入」，但不进单据口径
        add(
            &c,
            1,
            "2026-11-02",
            12_000,
            "老客户",
            BizFields {
                doc_type: DOC_TYPE_CASH_IN.into(),
                category: "电费".into(),
                flow_dir: "收".into(),
                account: "银行转账".into(),
                ..Default::default()
            },
        );
        // 新单据：应收 50,000（王汗斌 02-009，电费，项目）
        add_document(
            &c,
            "receivable",
            "电费",
            "2026-11-10",
            50_000,
            "02-009",
            "GY-2026-900",
        );
        // 新流水：收款 30,000（王汗斌）
        add_payment(
            &c,
            "in",
            "2026-11-12",
            30_000,
            "银行转账",
            "02-009",
            "GY-2026-900",
        );
        // 次月 1 日不算本月（左闭右开）
        add_document(
            &c,
            "receivable",
            "电费",
            "2026-12-01",
            99_999,
            "02-009",
            "GY-2026-900",
        );

        let plan =
            c.db.with_conn(|conn| build_period(conn, "2026-11"))
                .unwrap();
        assert_eq!(plan.source, "单据", "当月有单据时用单据口径");
        assert_eq!(plan.excluded_vouchers, 1, "同月 1 张历史凭证未纳入");
        assert_eq!(plan.receipts.len(), 1);
        assert_eq!(plan.receipts[0].debit_cents, 30_000);
        assert!(plan.receipts[0]
            .lines
            .iter()
            .any(|l| l.account_code == RECEIVABLE_CODE && l.aux_name == "平泰用户王汗斌"));
        assert_eq!(plan.accruals.len(), 1, "12-01 的单据不得混进 11 月");
        let v = &plan.accruals[0];
        assert_eq!(v.debit_cents, 50_000);
        assert!(v.lines.iter().any(|l| l.account_code == RECEIVABLE_CODE
            && l.debit_cents == 50_000
            && l.aux_name == "平泰用户王汗斌"));
        assert!(v.lines.iter().any(|l| l.account_code == "500103"
            && l.credit_cents == 50_000
            && l.aux_name == "测试电站"));
        assert!(plan.validate().is_ok());

        // 汇总：王汗斌必须落 1122-10-001，绝不能按分类推成 1122-2-009
        let (rows, problems) =
            c.db.with_conn(|conn| aggregate_group(conn, &plan.accruals))
                .unwrap();
        assert!(problems.is_empty(), "{problems:?}");
        assert!(
            rows.iter()
                .any(|r| r.code == "1122-10-001" && r.aux == "平泰用户王汗斌"),
            "应落 1122-10-001：{rows:?}"
        );
        assert!(
            !rows.iter().any(|r| r.code.contains("2-009")),
            "不得按 category 推出 1122-2-009：{rows:?}"
        );
        assert!(rows.iter().any(|r| r.code == "500103-GY-2026-900"));

        let path = export_copy_sheet(&c, "2026-11").unwrap();
        assert!(path.exists());
        assert_eq!(
            period_source_note(&plan),
            "本月口径：单据；另有 1 张历史凭证未纳入"
        );
    }

    #[test]
    fn month_without_documents_falls_back_to_vouchers() {
        let (_dir, c) = ctx();
        add(
            &c,
            1,
            "2026-11-02",
            12_000,
            "张帅",
            BizFields {
                doc_type: DOC_TYPE_CASH_IN.into(),
                category: "电费".into(),
                flow_dir: "收".into(),
                account: "银行转账".into(),
                ..Default::default()
            },
        );
        let plan =
            c.db.with_conn(|conn| build_period(conn, "2026-11"))
                .unwrap();
        assert_eq!(plan.source, "凭证");
        assert_eq!(plan.excluded_vouchers, 0);
        assert_eq!(plan.receipts.len(), 1);
        assert_eq!(period_source_note(&plan), "本月口径：凭证");
    }

    #[test]
    fn documents_payable_accrual_and_payment_settle_payable() {
        let (_dir, c) = ctx();
        add_project(&c, "GY-2026-901", "测试电站二");
        add_document(
            &c,
            "payable",
            "施工外包",
            "2026-11-05",
            40_000,
            "03-001",
            "GY-2026-901",
        );
        add_payment(
            &c,
            "out",
            "2026-11-06",
            40_000,
            "银行转账",
            "03-001",
            "GY-2026-901",
        );
        let plan =
            c.db.with_conn(|conn| build_period(conn, "2026-11"))
                .unwrap();
        assert_eq!(plan.source, "单据");
        assert!(plan.accruals[0]
            .lines
            .iter()
            .any(|l| l.account_code == "540102"
                && l.debit_cents == 40_000
                && l.aux_name == "测试电站二"));
        assert!(plan.accruals[0]
            .lines
            .iter()
            .any(|l| l.account_code == PAYABLE_CODE
                && l.credit_cents == 40_000
                && l.aux_name == "纪松超"));
        assert!(plan.payments[0]
            .lines
            .iter()
            .any(|l| l.account_code == PAYABLE_CODE && l.aux_name == "纪松超"));
        assert!(plan.payments[0]
            .lines
            .iter()
            .any(|l| l.account_code == "1012" && l.credit_cents == 40_000));
        let (rows, problems) =
            c.db.with_conn(|conn| aggregate_group(conn, &plan.payments))
                .unwrap();
        assert!(problems.is_empty(), "{problems:?}");
        assert!(rows.iter().any(|r| r.code == "2202-3-001"));
        assert!(rows.iter().any(|r| r.code == "1012"));
    }

    #[test]
    fn documents_unclassified_is_reported_and_copy_sheet_refuses() {
        let (_dir, c) = ctx();
        add_document(
            &c,
            "payable",
            UNCLASSIFIED_BIZ_TYPE,
            "2026-11-07",
            10_000,
            "03-001",
            "",
        );
        let plan =
            c.db.with_conn(|conn| build_period(conn, "2026-11"))
                .unwrap();
        assert!(
            plan.issues
                .iter()
                .any(|i| i.contains(UNCLASSIFIED_BIZ_TYPE)),
            "{:?}",
            plan.issues
        );
        assert!(plan.validate().is_err());
        assert!(export_copy_sheet(&c, "2026-11").is_err());
    }

    /// #117（2026-11-30 用户拍板「建模」）：库存单不再整月拒导，按子类型编分录——
    /// 采购入库 借 1403 / 贷 2202；领用出库 借 540101（项目辅助）/ 贷 1403；
    /// 整月抄单纸可正常导出。
    #[test]
    fn stock_purchase_and_issue_are_modeled_with_inventory_account() {
        let (_dir, c) = ctx();
        seed_party(&c, "供应商甲", "10-001");
        // 采购入库（无项目也允许：借存货/贷应付）
        add_document(&c, "stock", "材料", "2026-11-08", 5_000, "供应商甲", "");
        // 领用出库（材料 → 540101 材料成本，项目辅助）
        c.db.with_conn(|conn| {
            crate::services::documents::create(
                conn,
                &crate::services::documents::DocumentInput {
                    direction: "stock".into(),
                    biz_type: "材料".into(),
                    sub_type: Some("领用出库".into()),
                    doc_date: "2026-11-09".into(),
                    amount_cents: 3_000,
                    party_code: String::new(),
                    project_code: "GY-2026-001".into(),
                    ..Default::default()
                },
            )
            .map(|_| ())
        })
        .unwrap();

        let plan =
            c.db.with_conn(|conn| build_period(conn, "2026-11"))
                .unwrap();
        assert_eq!(plan.source, "单据");
        assert!(plan.issues.is_empty(), "{:?}", plan.issues);

        let buy = plan
            .accruals
            .iter()
            .find(|v| v.summary.contains("采购入库"))
            .expect("采购入库分录");
        assert!(buy
            .lines
            .iter()
            .any(|l| l.account_code == INVENTORY_CODE && l.debit_cents == 5_000));
        assert!(buy
            .lines
            .iter()
            .any(|l| l.account_code == PAYABLE_CODE && l.credit_cents == 5_000));

        let issue = plan
            .accruals
            .iter()
            .find(|v| v.summary.contains("领用出库"))
            .expect("领用出库分录");
        assert!(issue.lines.iter().any(|l| l.account_code == "540101"
            && l.debit_cents == 3_000
            && !l.project_key.is_empty()));
        assert!(issue
            .lines
            .iter()
            .any(|l| l.account_code == INVENTORY_CODE && l.credit_cents == 3_000));

        // 库存单不再是整批拒导的理由
        let path = export_copy_sheet(&c, "2026-11").unwrap();
        assert!(path.exists());
    }

    /// #117（用户拍板「计提含调整额」）：计提净额 = amount − adj，借贷两边同额。
    #[test]
    fn accrual_uses_adj_net_amount() {
        let (_dir, c) = ctx();
        seed_party(&c, "客户乙", "10-002");
        c.db.with_conn(|conn| {
            crate::services::documents::create(
                conn,
                &crate::services::documents::DocumentInput {
                    direction: "receivable".into(),
                    biz_type: "工商业安装款".into(),
                    doc_date: "2026-11-03".into(),
                    amount_cents: 100_000,
                    adj_cents: 2_000,
                    adj_reason: "折让".into(),
                    party_code: "客户乙".into(),
                    ..Default::default()
                },
            )
            .map(|_| ())
        })
        .unwrap();

        let plan =
            c.db.with_conn(|conn| build_period(conn, "2026-11"))
                .unwrap();
        let v = plan
            .accruals
            .iter()
            .find(|v| v.summary.contains("工商业安装款"))
            .expect("计提分录");
        assert_eq!(v.debit_cents, 98_000);
        assert_eq!(v.credit_cents, 98_000);
        assert!(v
            .lines
            .iter()
            .any(|l| l.account_code == RECEIVABLE_CODE && l.debit_cents == 98_000));
    }

    /// #117：净额为负（折让超过原额）按红字处理——借贷互换、金额取绝对值。
    #[test]
    fn negative_net_accrual_swaps_sides() {
        let (_dir, c) = ctx();
        seed_party(&c, "客户丙", "10-003");
        c.db.with_conn(|conn| {
            crate::services::documents::create(
                conn,
                &crate::services::documents::DocumentInput {
                    direction: "receivable".into(),
                    biz_type: "工商业安装款".into(),
                    doc_date: "2026-11-04".into(),
                    amount_cents: 1_000,
                    adj_cents: 3_000,
                    adj_reason: "全额折让".into(),
                    party_code: "客户丙".into(),
                    ..Default::default()
                },
            )
            .map(|_| ())
        })
        .unwrap();

        let plan =
            c.db.with_conn(|conn| build_period(conn, "2026-11"))
                .unwrap();
        let v = plan
            .accruals
            .iter()
            .find(|v| v.summary.contains("工商业安装款"))
            .expect("红字计提");
        // 应收净额 -2000 → 贷 1122 / 借 500101，两边各 2000
        assert!(v
            .lines
            .iter()
            .any(|l| l.account_code == RECEIVABLE_CODE && l.credit_cents == 2_000));
        assert!(v
            .lines
            .iter()
            .any(|l| l.account_code == "500101" && l.debit_cents == 2_000));
        assert_eq!(v.debit_cents, 2_000);
        assert_eq!(v.credit_cents, 2_000);
    }

    #[test]
    fn posted_voucher_numbers_are_ji_prefixed_and_unique_per_voucher() {
        let (_dir, c) = ctx();
        // 三笔收款 → 三张凭证，共用同一递增序列。
        for (i, date) in ["2026-11-03", "2026-11-04", "2026-11-05"]
            .iter()
            .enumerate()
        {
            add(
                &c,
                i + 1,
                date,
                1_000 + i as i64,
                "张帅",
                BizFields {
                    doc_type: DOC_TYPE_CASH_IN.into(),
                    category: "电费".into(),
                    flow_dir: "收".into(),
                    account: "银行转账".into(),
                    ..Default::default()
                },
            );
        }
        let r = post_period(&c, "2026-11").unwrap();
        assert_eq!(r.vouchers, 3);

        let rows: Vec<(String, i64, i64)> =
            c.db.with_conn(|conn| {
                let mut stmt = conn.prepare(
                    "SELECT voucher_no, COUNT(*), COUNT(DISTINCT source_ref)
                     FROM gl_entries WHERE period = '2026-11' AND status = 'draft'
                     GROUP BY voucher_no ORDER BY voucher_no",
                )?;
                let mut rows = stmt.query([])?;
                let mut out = Vec::new();
                while let Some(row) = rows.next()? {
                    out.push((row.get(0)?, row.get(1)?, row.get(2)?));
                }
                Ok(out)
            })
            .unwrap();

        // 同期间内字号唯一：3 张凭证 = 3 个不同字号；每个字号只对应一笔凭证
        // （`gl_entries` 是分录行表，一张凭证有借/贷两行，故行数为 2；「至多 1 行」按
        // 凭证口径断言为「一个字号只属于一个 source_ref」，行数断言单列在下方）。
        assert_eq!(rows.len(), r.vouchers);
        let expected: Vec<String> = (1..=3).map(|n| format!("记-{n:03}")).collect();
        let got: Vec<String> = rows.iter().map(|(no, _, _)| no.clone()).collect();
        assert_eq!(got, expected);
        for (no, line_count, source_count) in &rows {
            assert!(no.starts_with("记-"), "字号格式错误: {no}");
            assert_eq!(*line_count, 2, "一张凭证应有借/贷两行: {no}");
            assert_eq!(*source_count, 1, "同一字号不得跨多笔来源凭证: {no}");
        }

        let csv = export_kis_csv(&c, "2026-11").unwrap();
        let text = std::fs::read_to_string(&csv).unwrap();
        assert!(text.contains("记-001"), "KIS CSV 凭证字号列应为记-001");
        assert!(!text.contains("收款-"), "不得再出现收款- 前缀");
    }
}

//! 台账粘贴模板（P5-b）：把软件里的单据 / 收付款渲染成 WPS 台账可直接粘贴的 TSV。
//!
//! # 列序只认实测结构
//!
//! 列序以 `docs/验收基线/证据/2026-11-24-扫描设计/get_schema-副本-20261124.json`
//! （2026-11-24 从真实台账副本读出的结构）为准；旧方案文档里「T1 22 列 / T2 从日期起、
//! 流水序号在第 11 位」是过期口径，不照它。
//!
//! - `3 单据`：列 1 单据号是 AutoNumber（不写），列 19–21 是 Link（项目/对方/资金流水），
//!   列 22–29 是公式与引用 → 本模块只输出 **列 2–18** 共 17 列。
//! - `4 资金流水`：列 9–11 是 Link，列 12 流水号是 Formula，列 13 是对应电费单，
//!   列 14 流水序号是 AutoNumber → 本模块只输出 **列 1–8** 共 8 列。
//!
//! 模板**不带关联列、不带公式列**：关联列由人在台账里点选（方案 §5.4 的 L1），
//! 免得名称差一个字就自动新建一条重复档案。
//!
//! # 先校验、后生成
//!
//! `render_*` 一律把整批数据走一遍校验，问题收进 [`PasteTable::problems`]
//! （带 1 基数据行号 + 列名 + 原因）；**有问题的批次整批不导出**——
//! [`PasteTable::to_tsv`] 在 `problems` 非空时返回 `Err`。之所以不直接让 `render_*`
//! 返回 `Err`：界面需要一次把所有问题列给用户改，而不是改一条跑一次。
//! 台账侧粘帖没有事务、没有撤销，所以宁可整批不粘。

use rusqlite::Connection;

use super::documents::{self, DocumentFilter};
use super::payments::{self, PaymentFilter};
use crate::db::schema::BIZ_TYPES;
use crate::models::biz::TICKET_SPECIAL_VAT;
use crate::{CoreError, Result};

/// T1「3 单据」模板列名（对应台账第 2–18 列，含首尾）。
pub const DOC_COLUMNS: [&str; 17] = [
    "日期",
    "类型",
    "分类",
    "去向",
    "单据金额",
    "摘要",
    "物料名称",
    "数量",
    "单位",
    "票据类型",
    "发票号",
    "开票日期",
    "调整额",
    "调整原因",
    "记账状态",
    "凭证号",
    "备注",
];

/// T2「4 资金流水」模板列名（对应台账第 1–8 列）。
pub const PAYMENT_COLUMNS: [&str; 8] = [
    "原单号",
    "日期",
    "方向",
    "金额",
    "账户",
    "备注",
    "记账状态",
    "凭证号",
];

/// 含制表符/换行时的统一文案（三处粘贴路径共用一套说法）。
const CONTROL_CHAR_MESSAGE: &str =
    "该字段含制表符或换行，粘进台账会串列/多出一行；请先去掉换行与制表符";

/// 一处不能粘贴的问题：哪一行、哪一列、为什么。
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PasteProblem {
    /// 数据行号，**1 基**（1 = 第一条数据，不含表头）；便于用户对着列表数。
    pub row: usize,
    /// 台账列名（与 [`DOC_COLUMNS`] / [`PAYMENT_COLUMNS`] 同一套词）。
    pub column: &'static str,
    pub message: String,
}

/// 一张待粘贴的表：列名（给界面用）+ 行数据 + 问题清单。
///
/// TSV 文本**不含表头**（台账粘贴要「不要选表头」），`header` 只用于界面显示与测试断言列序。
#[derive(Debug, Clone, Default, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PasteTable {
    pub header: Vec<&'static str>,
    pub rows: Vec<Vec<String>>,
    pub problems: Vec<PasteProblem>,
}

impl PasteTable {
    /// 没有问题时才允许粘贴。
    pub fn is_exportable(&self) -> bool {
        self.problems.is_empty()
    }

    /// 生成可直接粘进台账的 TSV（制表符分隔、无表头、无尾随换行）。
    ///
    /// 有 `problems` 时返回 `Err`：整批不导出，避免「粘了一半才发现第 37 行是坏的」。
    pub fn to_tsv(&self) -> Result<String> {
        if let Some(first) = self.problems.first() {
            return Err(CoreError::Invalid(format!(
                "模板有 {} 处问题，整批不导出；第一处：第 {} 行「{}」{}",
                self.problems.len(),
                first.row,
                first.column,
                first.message
            )));
        }
        Ok(self
            .rows
            .iter()
            .map(|row| row.join("\t"))
            .collect::<Vec<_>>()
            .join("\n"))
    }
}

/// `direction` → 台账「3 单据·类型」。台账只认 应收/应付/仓库 三值。
///
/// 资金收/付、电费、合同、发票**不能**进 T1（方案 §5.2）：收付款走 T2，电费走 T3。
pub fn direction_to_doc_type(direction: &str) -> Option<&'static str> {
    match direction {
        "receivable" => Some("应收"),
        "payable" => Some("应付"),
        "stock" => Some("仓库"),
        _ => None,
    }
}

/// `biz_type` → 台账「3 单据·分类」。
///
/// `biz_type` → 台账「3 单据·分类」（21 值单选）。
///
/// 软件与台账**只有两处名字不同**（其余 19 值同名）：台账 21 选项里写的是
/// `并网费` / `其他`，软件 `BIZ_TYPES` 里叫 `并网费用` / `未分类`。用户已拍板
/// 「软件用新名、台账侧不动」，故改名只发生在导出这一层——台账里永远是它自己的词。
pub fn biz_type_to_category(biz_type: &str) -> &str {
    /// (软件值, 台账值)：台账 21 选项里这 2 个名字与软件不同。
    const LEDGER_RENAMES: &[(&str, &str)] = &[("并网费用", "并网费"), ("未分类", "其他")];
    LEDGER_RENAMES
        .iter()
        .find(|(software, _)| *software == biz_type)
        .map_or(biz_type, |(_, ledger)| *ledger)
}

/// 台账 T1 列 5「去向」：库存按子类型分出入库，应收应付一律「公司费用」。
///
/// 用户 2026-11-27 拍板：**应收应付一律填「公司费用」**（台账这一列只有
/// 出库/入库/公司费用 三个选项，没有「客户回款」之类的分类，别自己加）。
/// 库存单据的子类型为空或不在 5 值内时**不猜**——返回 Err 让调用方记 problems，
/// 猜错一个「出库」比空着更糟（台账不会替你校正）。
fn dest_cell(direction: &str, sub_type: Option<&str>) -> std::result::Result<&'static str, String> {
    match direction {
        "stock" => match sub_type {
            Some("领用出库") | Some("盘亏") => Ok("出库"),
            Some("采购入库") | Some("退货入库") | Some("盘盈") => Ok("入库"),
            Some(other) => Err(format!(
                "库存单据的子类型「{other}」不在 5 值白名单（领用出库/采购入库/退货入库/盘亏/盘盈）内，无法推断去向"
            )),
            None => Err("库存单据缺少子类型（领用出库/采购入库/退货入库/盘亏/盘盈），无法推断去向".to_string()),
        },
        "receivable" | "payable" => Ok("公司费用"),
        other => Err(format!(
            "方向「{other}」不在 应收/应付/仓库 之内，无法推断去向"
        )),
    }
}

/// `direction` → 台账「4 资金流水·方向」（收 / 付）。
fn payment_direction_to_flow(direction: &str) -> Option<&'static str> {
    match direction {
        "in" => Some("收"),
        "out" => Some("付"),
        _ => None,
    }
}

/// 台账「记账状态」只有两个选项。
fn booked_label(booked: bool) -> &'static str {
    if booked {
        "已记账"
    } else {
        "未记账"
    }
}

/// 分 → 「元」文本：两位小数、无千分位；负数保留负号（调整额可正可负）。
///
/// `-20050` → `"-200.50"`，`123456` → `"1234.56"`，`0` → `"0.00"`。
pub fn format_cents(cents: i64) -> String {
    // 先取符号、再对绝对值取整取余：`cents / 100` 对 -50 是 0（截断），
    // 直接拼会得到 "0.50"——抹零 -0.50 元粘进台账就变成加价 +0.50 了。
    let sign = if cents < 0 { "-" } else { "" };
    let abs = cents.unsigned_abs();
    format!("{sign}{}.{:02}", abs / 100, abs % 100)
}

/// 台账日期：`yyyy/MM/dd`（零填充）。
///
/// 入参允许 `YYYY-MM-DD` 或 `YYYY/MM/DD`（允许不零填充，如 `2026-3-1`），
/// 但必须是**真实日历日**（`2026-02-30` 不算）。
pub fn format_ledger_date(text: &str) -> Option<String> {
    let text = text.trim();
    let (y, m, d) = parse_date(text)?;
    Some(format!("{y:04}/{m:02}/{d:02}"))
}

/// 解析 `YYYY-MM-DD` / `YYYY/MM/DD`（允许不零填充），校验真实日历日。
fn parse_date(text: &str) -> Option<(i32, u32, u32)> {
    let sep = if text.contains('-') {
        '-'
    } else if text.contains('/') {
        '/'
    } else {
        return None;
    };
    let mut parts = text.split(sep);
    let (y, m, d) = (parts.next()?, parts.next()?, parts.next()?);
    if parts.next().is_some() {
        return None;
    }
    let y: i32 = y.trim().parse().ok()?;
    let m: u32 = m.trim().parse().ok()?;
    let d: u32 = d.trim().parse().ok()?;
    let date = chrono::NaiveDate::from_ymd_opt(y, m, d)?;
    Some((
        chrono::Datelike::year(&date),
        chrono::Datelike::month(&date),
        chrono::Datelike::day(&date),
    ))
}

/// 数量：整数不带小数点（`12.0` → `"12"`），小数最多 3 位并去掉尾零（`12.50` → `"12.5"`）。
///
/// 浮点尾巴（`0.30000000000000004`）直接 `format!("{q}")` 会把 17 位小数写进台账；
/// 组件功率/长度这类数量到 0.001 已经够用，故固定收成 3 位再去尾零。
fn format_quantity(q: f64) -> String {
    if !q.is_finite() {
        return format!("{q}");
    }
    if q.fract() == 0.0 {
        return format!("{}", q as i64);
    }
    let fixed = format!("{q:.3}");
    fixed
        .trim_end_matches('0')
        .trim_end_matches('.')
        .to_string()
}

/// 20 位纯数字（增值税专票的发票号格式，方案 §5.5）。
fn is_20_digits(text: &str) -> bool {
    text.len() == 20 && text.chars().all(|c| c.is_ascii_digit())
}

/// 逐格检查制表符与换行：命中即记问题，整批拒出。
///
/// **不做静默清洗**：台账粘贴没有事务也没有撤销——替用户删掉备注里的换行，
/// 他看到的是「粘成功了」，实际少了一行字；而一个 `\t` 会把该行后面所有列右移。
/// 宁可整批不导出，让他回去改源数据。`row.join("\t")` 本身不做任何转义，
/// 所以这层必须在拼 TSV 之前把脏单元格挡下来。
fn check_control_chars(table: &mut PasteTable) {
    let mut found = Vec::new();
    for (index, row) in table.rows.iter().enumerate() {
        for (col, cell) in row.iter().enumerate() {
            if cell.chars().any(|c| matches!(c, '\t' | '\r' | '\n')) {
                found.push(PasteProblem {
                    row: index + 1,
                    column: table.header.get(col).copied().unwrap_or("单元格"),
                    message: CONTROL_CHAR_MESSAGE.to_string(),
                });
            }
        }
    }
    table.problems.extend(found);
}

/// 渲染 T1「3 单据」模板（10 行表头 + 17 列数据）。
///
/// 校验项：日期可解析、类型在 3 值内、分类在 8 值白名单内、金额 > 0、
/// 专票发票号为 20 位纯数字、开票日期可解析、调整额非 0 时必须有原因。
pub fn render_documents(conn: &Connection, filter: &DocumentFilter) -> Result<PasteTable> {
    let docs = documents::list(conn, filter)?;
    let mut table = PasteTable {
        header: DOC_COLUMNS.to_vec(),
        rows: Vec::with_capacity(docs.len()),
        problems: Vec::new(),
    };

    for (index, view) in docs.iter().enumerate() {
        let row_no = index + 1;
        let doc = &view.document;
        let mut row = Vec::with_capacity(DOC_COLUMNS.len());

        // 列 2 日期
        match format_ledger_date(&doc.doc_date) {
            Some(date) => row.push(date),
            None => {
                table.problems.push(PasteProblem {
                    row: row_no,
                    column: "日期",
                    message: format!(
                        "日期「{}」不是有效日期（应为 YYYY-MM-DD 或 YYYY/MM/DD，且是真实日历日）",
                        doc.doc_date
                    ),
                });
                row.push(doc.doc_date.clone());
            }
        }

        // 列 3 类型
        match direction_to_doc_type(&doc.direction) {
            Some(label) => row.push(label.to_string()),
            None => {
                table.problems.push(PasteProblem {
                    row: row_no,
                    column: "类型",
                    message: format!(
                        "方向「{}」不能进 T1：台账 3 单据只认 应收/应付/仓库",
                        doc.direction
                    ),
                });
                row.push(doc.direction.clone());
            }
        }

        // 列 4 分类（TODO(P5 分类映射)：暂直传 biz_type）
        let category = biz_type_to_category(&doc.biz_type);
        if !BIZ_TYPES.contains(&category) {
            table.problems.push(PasteProblem {
                row: row_no,
                column: "分类",
                message: format!(
                    "业务类型「{}」不在 8 值白名单（{}）内",
                    doc.biz_type,
                    BIZ_TYPES.join("/")
                ),
            });
        }
        row.push(category.to_string());

        // 列 5 去向：库存按子类型分出入库，应收应付一律「公司费用」（用户 2026-11-27 拍板）。
        match dest_cell(&doc.direction, doc.sub_type.as_deref()) {
            Ok(cell) => row.push(cell.to_string()),
            Err(message) => {
                table.problems.push(PasteProblem {
                    row: row_no,
                    column: "去向",
                    message,
                });
                row.push(String::new());
            }
        }

        // 列 6 单据金额
        if doc.amount_cents <= 0 {
            table.problems.push(PasteProblem {
                row: row_no,
                column: "单据金额",
                message: format!(
                    "单据金额必须大于 0（当前 {} 分）；台账不接受 0 元单据",
                    doc.amount_cents
                ),
            });
        }
        row.push(format_cents(doc.amount_cents));

        // 列 7 摘要 ← documents.note（用户口径：软件里唯一的长文本字段用备注填）。
        row.push(doc.note.clone());

        // 列 8 物料名称
        row.push(doc.material_name.clone());

        // 列 9 数量
        row.push(doc.quantity.map(format_quantity).unwrap_or_default());

        // 列 10 单位
        row.push(doc.unit.clone());

        // 列 11 票据类型
        row.push(doc.ticket_type.clone());

        // 列 12 发票号：专票必须 20 位纯数字
        if doc.ticket_type == TICKET_SPECIAL_VAT && !is_20_digits(&doc.invoice_no) {
            table.problems.push(PasteProblem {
                row: row_no,
                column: "发票号",
                message: format!(
                    "票据类型是「{TICKET_SPECIAL_VAT}」时发票号必须是 20 位纯数字（当前「{}」，{} 位）",
                    doc.invoice_no,
                    doc.invoice_no.chars().count()
                ),
            });
        }
        row.push(doc.invoice_no.clone());

        // 列 13 开票日期
        match doc.invoice_date.as_deref() {
            None => row.push(String::new()),
            Some(text) if text.trim().is_empty() => row.push(String::new()),
            Some(text) => match format_ledger_date(text) {
                Some(date) => row.push(date),
                None => {
                    table.problems.push(PasteProblem {
                        row: row_no,
                        column: "开票日期",
                        message: format!(
                            "开票日期「{text}」不是有效日期（应为 YYYY-MM-DD 或 YYYY/MM/DD）"
                        ),
                    });
                    row.push(text.to_string());
                }
            },
        }

        // 列 14 调整额（可正可负）
        row.push(format_cents(doc.adj_cents));

        // 列 15 调整原因：调整额非 0 时必须写明（与 documents::update_adj 同口径）
        if doc.adj_cents != 0 && doc.adj_reason.trim().is_empty() {
            table.problems.push(PasteProblem {
                row: row_no,
                column: "调整原因",
                message: format!(
                    "调整额 {} 分（{} 元）非 0 时必须写调整原因；台账里无原因的调整额会被当成错账",
                    doc.adj_cents,
                    format_cents(doc.adj_cents)
                ),
            });
        }
        row.push(doc.adj_reason.clone());

        // 列 16 记账状态：documents 没有 gl_booked_at，用「是否已有总账凭证号」判定。
        let booked = !doc.gl_voucher_no.trim().is_empty();
        row.push(booked_label(booked).to_string());

        // 列 17 凭证号
        row.push(doc.gl_voucher_no.clone());

        // 列 18 备注：留空——摘要已经用了 note，同一字段只填一处（否则台账里分不清哪条是原始记录）。
        row.push(String::new());

        debug_assert_eq!(row.len(), DOC_COLUMNS.len());
        table.rows.push(row);
    }

    check_control_chars(&mut table);
    Ok(table)
}

/// 渲染 T2「4 资金流水」模板（8 列，首列是「原单号」）。
///
/// 校验项：日期可解析、方向为 收/付、金额 > 0。
pub fn render_payments(conn: &Connection, filter: &PaymentFilter) -> Result<PasteTable> {
    let pays = payments::list(conn, filter)?;
    let mut table = PasteTable {
        header: PAYMENT_COLUMNS.to_vec(),
        rows: Vec::with_capacity(pays.len()),
        problems: Vec::new(),
    };

    for (index, view) in pays.iter().enumerate() {
        let row_no = index + 1;
        let pay = &view.payment;
        let mut row = Vec::with_capacity(PAYMENT_COLUMNS.len());

        // 列 1 原单号：由 `payments.original_no` 提供（P5-a 加的列，t83 接线）。
        // NULL 出空串——台账里就是一个空单元格；不能写成字面 `None`/`null`，
        // 否则粘贴进 WPS 会变成文本 "None"，比留空更难发现。
        row.push(pay.original_no.clone().unwrap_or_default());

        // 列 2 日期
        match format_ledger_date(&pay.pay_date) {
            Some(date) => row.push(date),
            None => {
                table.problems.push(PasteProblem {
                    row: row_no,
                    column: "日期",
                    message: format!(
                        "日期「{}」不是有效日期（应为 YYYY-MM-DD 或 YYYY/MM/DD，且是真实日历日）",
                        pay.pay_date
                    ),
                });
                row.push(pay.pay_date.clone());
            }
        }

        // 列 3 方向
        match payment_direction_to_flow(&pay.direction) {
            Some(label) => row.push(label.to_string()),
            None => {
                table.problems.push(PasteProblem {
                    row: row_no,
                    column: "方向",
                    message: format!("方向「{}」不在 收/付 之内", pay.direction),
                });
                row.push(pay.direction.clone());
            }
        }

        // 列 4 金额
        if pay.amount_cents <= 0 {
            table.problems.push(PasteProblem {
                row: row_no,
                column: "金额",
                message: format!("金额必须大于 0（当前 {} 分）", pay.amount_cents),
            });
        }
        row.push(format_cents(pay.amount_cents));

        // 列 5 账户
        row.push(pay.account.clone());

        // 列 6 备注
        row.push(pay.note.clone());

        // 列 7 记账状态：payments 表没有 gl_booked_at，用「是否挂了总账凭证」判定。
        let booked = pay.voucher_id.is_some();
        row.push(booked_label(booked).to_string());

        // 列 8 凭证号：挂凭证时取 vouchers.voucher_no（付款表只存 voucher_id）。
        let voucher_no: Option<String> = match pay.voucher_id {
            Some(id) => conn
                .query_row("SELECT voucher_no FROM vouchers WHERE id = ?1", [id], |r| {
                    r.get(0)
                })
                .ok(),
            None => None,
        };
        row.push(voucher_no.unwrap_or_default());

        debug_assert_eq!(row.len(), PAYMENT_COLUMNS.len());
        table.rows.push(row);
    }

    check_control_chars(&mut table);
    Ok(table)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cents_and_dates_are_formatted_for_the_ledger() {
        assert_eq!(format_cents(123456), "1234.56");
        assert_eq!(format_cents(0), "0.00");
        assert_eq!(format_cents(5), "0.05");
        assert_eq!(format_cents(-20050), "-200.50");
        assert_eq!(format_cents(-20000), "-200.00");

        assert_eq!(
            format_ledger_date("2026-03-01").as_deref(),
            Some("2026/03/01")
        );
        assert_eq!(
            format_ledger_date("2026-3-1").as_deref(),
            Some("2026/03/01")
        );
        assert_eq!(
            format_ledger_date("2026/03/01").as_deref(),
            Some("2026/03/01")
        );
        assert_eq!(format_ledger_date("2026-02-30"), None, "不是真实日历日");
        assert_eq!(format_ledger_date("2026-13-01"), None);
        assert_eq!(format_ledger_date(""), None);
        assert_eq!(format_ledger_date("2026-03"), None);
    }

    #[test]
    fn enum_mappings_are_the_three_ledger_values_only() {
        assert_eq!(direction_to_doc_type("receivable"), Some("应收"));
        assert_eq!(direction_to_doc_type("payable"), Some("应付"));
        assert_eq!(direction_to_doc_type("stock"), Some("仓库"));
        assert_eq!(direction_to_doc_type("in"), None);
        assert_eq!(direction_to_doc_type(""), None);

        // 只有两处名字与台账不同，其余原样。
        assert_eq!(biz_type_to_category("施工外包"), "施工外包");
        assert_eq!(biz_type_to_category("电费"), "电费");
        assert_eq!(biz_type_to_category("并网费用"), "并网费");
        assert_eq!(biz_type_to_category("未分类"), "其他");

        assert_eq!(payment_direction_to_flow("in"), Some("收"));
        assert_eq!(payment_direction_to_flow("out"), Some("付"));
        assert_eq!(payment_direction_to_flow("receivable"), None);
    }

    #[test]
    fn quantities_and_digits_are_trimmed() {
        assert_eq!(format_quantity(12.0), "12");
        assert_eq!(format_quantity(12.5), "12.5");
        assert_eq!(format_quantity(12.50), "12.5", "去尾零");
        assert_eq!(
            format_quantity(0.30000000000000004),
            "0.3",
            "浮点尾巴收成 3 位"
        );
        assert_eq!(format_quantity(1.23456), "1.235", "最多 3 位，四舍五入");
        assert_eq!(format_quantity(0.001), "0.001");
        assert!(is_20_digits("12345678901234567890"));
        assert!(!is_20_digits("1234567890123456789"), "19 位不算");
        assert!(!is_20_digits("1234567890123456789a"), "非纯数字不算");
    }

    #[test]
    fn tsv_refuses_to_export_when_there_are_problems() {
        let table = PasteTable {
            header: DOC_COLUMNS.to_vec(),
            rows: vec![vec!["2026/03/01".to_string(); DOC_COLUMNS.len()]],
            problems: vec![PasteProblem {
                row: 1,
                column: "单据金额",
                message: "必须大于 0".to_string(),
            }],
        };
        assert!(!table.is_exportable());
        let err = table.to_tsv().unwrap_err();
        assert!(err.to_string().contains("第 1 行「单据金额」"), "{err}");
    }
}

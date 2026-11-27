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
/// TODO(P5 分类映射)：台账「分类」是 21 值的单选（工商业安装款/电费/材料/施工外包…），
/// 用户还没给出软件 8 值 `biz_type` 到那 21 值的正式对照表，所以这一版**原样直传**
/// ——不自己编映射，免得把「施工」错写成「施工外包」这类只有用户能定的口径固化进代码。
/// 用户给出对照表后，**只改这一个函数**（其余调用点不动），并补一条逐值对照的用例。
pub fn biz_type_to_category(biz_type: &str) -> &str {
    biz_type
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
    format!("{}.{:02}", cents / 100, (cents % 100).abs())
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

/// 数量：整数不带小数点（`12.0` → `"12"`），小数按最短可逆文本（`12.50` → `"12.5"`）。
fn format_quantity(q: f64) -> String {
    if q.fract() == 0.0 {
        format!("{}", q as i64)
    } else {
        format!("{q}")
    }
}

/// 20 位纯数字（增值税专票的发票号格式，方案 §5.5）。
fn is_20_digits(text: &str) -> bool {
    text.len() == 20 && text.chars().all(|c| c.is_ascii_digit())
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

        // 列 5 去向：软件三表没有这个字段（台账里是「收入/支出/库存」的用途标记），留空由人填。
        row.push(String::new());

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

        // 列 7 摘要：documents 表没有「摘要/描述」列，留空（备注在列 18），不拿 note 顶替。
        row.push(String::new());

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

        // 列 18 备注
        row.push(doc.note.clone());

        debug_assert_eq!(row.len(), DOC_COLUMNS.len());
        table.rows.push(row);
    }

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

        // TODO(P5 分类映射)：在用户给出对照表前直传，改映射只改这一处。
        assert_eq!(biz_type_to_category("施工"), "施工");
        assert_eq!(biz_type_to_category("电费"), "电费");

        assert_eq!(payment_direction_to_flow("in"), Some("收"));
        assert_eq!(payment_direction_to_flow("out"), Some("付"));
        assert_eq!(payment_direction_to_flow("receivable"), None);
    }

    #[test]
    fn quantities_and_digits_are_trimmed() {
        assert_eq!(format_quantity(12.0), "12");
        assert_eq!(format_quantity(12.5), "12.5");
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

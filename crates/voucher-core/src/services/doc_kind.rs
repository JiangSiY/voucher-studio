//! `doc_kind` 七类定义（方案 §3.2 / §3.3）
//!
//! 七类附件命名公式、必填字段与数据页列序在这里**硬编码**，不做配置界面。
//! `doc_kind` 是从既有 `doc_type` 读时派生的维度，不新增 `voucher_ext` 列：
//! - 历史 `voucher_ext` 的 `doc_type` 原值不动（`voucher_ext` 0 行，见 §3.6）；
//! - `仓库` 是台账 11 仓库下拉 / 01 类型选项的维度，`项目` 是主数据维度，
//!   二者都不占 `doc_kind`（未分类），见 §3.6 / C1-4；
//! - 合同 / 发票是新增类，合同走 H-1′，发票沿用 `archive::doc`（发票号不进文件名）。

use crate::{CoreError, Result};

/// 七类单据（顺序即前端展示顺序）
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum DocKind {
    Receivable,
    Payable,
    Utility,
    Contract,
    Invoice,
    Receipt,
    Payment,
}

impl DocKind {
    pub const ALL: [DocKind; 7] = [
        Self::Receivable,
        Self::Payable,
        Self::Utility,
        Self::Contract,
        Self::Invoice,
        Self::Receipt,
        Self::Payment,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Receivable => "receivable",
            Self::Payable => "payable",
            Self::Utility => "utility",
            Self::Contract => "contract",
            Self::Invoice => "invoice",
            Self::Receipt => "receipt",
            Self::Payment => "payment",
        }
    }

    /// 白名单解析：只接受七个代码值，未知值显式报错（不自动建类）。
    pub fn parse(value: &str) -> Result<Self> {
        match value.trim() {
            "receivable" => Ok(Self::Receivable),
            "payable" => Ok(Self::Payable),
            "utility" => Ok(Self::Utility),
            "contract" => Ok(Self::Contract),
            "invoice" => Ok(Self::Invoice),
            "receipt" => Ok(Self::Receipt),
            "payment" => Ok(Self::Payment),
            other => Err(CoreError::Invalid(format!(
                "未知的 doc_kind「{other}」（可用：{}）",
                Self::ALL
                    .iter()
                    .map(|k| k.as_str())
                    .collect::<Vec<_>>()
                    .join(" / ")
            ))),
        }
    }

    /// 读时兼容：旧 `doc_type` → `doc_kind`。未知值返回 `None`，由调用方决定是否报错。
    ///
    /// 注意：`仓库` 是台账 11 仓库下拉 / 01 类型选项的维度，`项目` 是主数据维度，
    /// 二者都不是 `doc_kind` 类，返回 `None`（未分类）；附件名的「仓」段仍由
    /// `archive::doc` 独立表达，不依赖本映射。
    pub fn from_doc_type(doc_type: &str) -> Option<Self> {
        match doc_type.trim() {
            "应收" => Some(Self::Receivable),
            "应付" => Some(Self::Payable),
            "电费" => Some(Self::Utility),
            "合同" => Some(Self::Contract),
            "发票" => Some(Self::Invoice),
            "资金收" => Some(Self::Receipt),
            "资金付" => Some(Self::Payment),
            "仓库" | "项目" | "" => None,
            _ => None,
        }
    }

    /// 严格读时映射：用于校验 API 传入的 `doc_type` / 派生 `doc_kind`。
    pub fn require_from_doc_type(doc_type: &str) -> Result<Self> {
        match doc_type.trim() {
            "仓库" => Err(CoreError::Invalid(
                "仓库是台账维度，不是 doc_kind；请按台账类型维度处理".into(),
            )),
            "项目" => Err(CoreError::Invalid(
                "「项目」是主数据维度（projects 表），不是 doc_kind；请改用项目主数据命令".into(),
            )),
            other => Self::from_doc_type(other).ok_or_else(|| {
                CoreError::Invalid(format!(
                    "单据类型「{}」无法映射到 doc_kind（可用：应收/应付/电费/合同/发票/资金收/资金付）",
                    other
                ))
            }),
        }
    }

    pub fn spec(self) -> &'static DocKindSpec {
        // `SPECS` 是 const 且七类各一条；万一被改漏，退回第一条而不是 panic。
        match SPECS.iter().find(|s| s.kind == self) {
            Some(spec) => spec,
            None => &SPECS[0],
        }
    }
}

/// 一类单据的四张「写死表」：显示名、必填字段、数据页列序、命名模板。
#[derive(Debug, Clone, Copy)]
pub struct DocKindSpec {
    pub kind: DocKind,
    pub display: &'static str,
    /// 必填字段（中文口径，供数据页/文档直接展示；`services::biz` 做具体字段校验）
    pub required: &'static [&'static str],
    /// 数据页显示列序（方案 §3.2 表）
    pub columns: &'static [&'static str],
    /// 附件命名模板（硬编码，复刻台账公式；不可配置）
    pub naming: &'static str,
}

/// 七类规格总表（唯一真源）
pub const SPECS: &[DocKindSpec] = &[
    DocKindSpec {
        kind: DocKind::Receivable,
        display: "应收",
        required: &["凭证日期", "金额", "对方", "单据类型", "分类"],
        columns: &[
            "编号", "日期", "客户", "项目", "摘要", "金额", "凭证", "状态", "入账",
        ],
        naming: "archive::doc：{yyMMdd}-{项目简称}-应收{单据号:0000}[-{物料}]",
    },
    DocKindSpec {
        kind: DocKind::Payable,
        display: "应付",
        required: &["凭证日期", "金额", "对方", "单据类型", "分类"],
        columns: &[
            "编号", "日期", "对方", "项目", "摘要", "金额", "凭证", "状态", "入账",
        ],
        naming: "archive::doc：{yyMMdd}-{项目简称}-应付{单据号:0000}[-{对方}]",
    },
    DocKindSpec {
        kind: DocKind::Utility,
        display: "电费",
        required: &[
            "凭证日期",
            "金额",
            "对方",
            "单据类型",
            "分类",
            "电费月度",
            "电表号",
        ],
        columns: &["编号", "日期", "电表", "月度", "金额", "凭证", "状态"],
        naming: "archive::meter：{yyMMdd}-{电表}-抄{月度yyMM}-{金额}",
    },
    DocKindSpec {
        kind: DocKind::Contract,
        display: "合同",
        required: &["对方", "项目", "签约日期（凭证日期）"],
        columns: &[
            "编号",
            "日期",
            "对方",
            "项目",
            "摘要",
            "金额",
            "合同期限",
            "凭证",
            "状态",
        ],
        naming: "{yyMMdd}-{项目简称}-H{四位序号}",
    },
    DocKindSpec {
        kind: DocKind::Invoice,
        display: "发票",
        required: &[
            "发票号（专票）",
            "方向",
            "票据类型",
            "开票日期",
            "对方",
            "项目",
        ],
        columns: &[
            "发票号",
            "日期",
            "方向",
            "票据类型",
            "对方",
            "项目",
            "价税合计",
            "税额",
            "凭证",
            "状态",
        ],
        naming: "archive::doc：同应收/应付；发票号与票据类型不进文件名",
    },
    DocKindSpec {
        kind: DocKind::Receipt,
        display: "收款",
        required: &["凭证日期", "金额", "对方", "单据类型", "分类", "账户"],
        columns: &[
            "编号", "日期", "客户", "项目", "账户", "金额", "凭证", "状态", "入账",
        ],
        naming: "archive::cash（flow_dir=收）：{yyMMdd}-{项目简称}-收{流水序号:0000}",
    },
    DocKindSpec {
        kind: DocKind::Payment,
        display: "付款",
        required: &["凭证日期", "金额", "对方", "单据类型", "分类", "账户"],
        columns: &[
            "编号", "日期", "对方", "项目", "账户", "金额", "凭证", "状态", "入账",
        ],
        naming: "archive::cash（flow_dir=付）：{yyMMdd}-{项目简称}-付{流水序号:0000}[-{对方}]",
    },
];

/// 四张表按维度拆开的只读视图（给 API / 测试直接用，避免前端再抄一遍）
pub fn display_names() -> Vec<(&'static str, &'static str)> {
    SPECS.iter().map(|s| (s.kind.as_str(), s.display)).collect()
}

pub fn required_fields() -> Vec<(&'static str, &'static [&'static str])> {
    SPECS
        .iter()
        .map(|s| (s.kind.as_str(), s.required))
        .collect()
}

pub fn display_columns() -> Vec<(&'static str, &'static [&'static str])> {
    SPECS.iter().map(|s| (s.kind.as_str(), s.columns)).collect()
}

pub fn naming_templates() -> Vec<(&'static str, &'static str)> {
    SPECS.iter().map(|s| (s.kind.as_str(), s.naming)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn seven_kinds_have_all_four_tables() {
        assert_eq!(DocKind::ALL.len(), 7);
        for kind in DocKind::ALL {
            let spec = kind.spec();
            assert_eq!(spec.kind, kind);
            assert!(!spec.display.is_empty(), "{} 缺显示名", kind.as_str());
            assert!(!spec.required.is_empty(), "{} 缺必填字段", kind.as_str());
            assert!(!spec.columns.is_empty(), "{} 缺显示列序", kind.as_str());
            assert!(!spec.naming.is_empty(), "{} 缺命名模板", kind.as_str());
        }
        assert_eq!(display_names().len(), 7);
        assert_eq!(required_fields().len(), 7);
        assert_eq!(display_columns().len(), 7);
        assert_eq!(naming_templates().len(), 7);
    }

    #[test]
    fn doc_type_mapping_is_read_only_and_covers_legacy_values() {
        let cases = [
            ("应收", DocKind::Receivable),
            ("应付", DocKind::Payable),
            ("电费", DocKind::Utility),
            ("合同", DocKind::Contract),
            ("发票", DocKind::Invoice),
            ("资金收", DocKind::Receipt),
            ("资金付", DocKind::Payment),
        ];
        for (doc_type, expected) in cases {
            assert_eq!(DocKind::from_doc_type(doc_type), Some(expected));
        }
        assert_eq!(DocKind::from_doc_type("仓库"), None);
        assert_eq!(DocKind::from_doc_type("应付"), Some(DocKind::Payable));
        let warehouse_err = DocKind::require_from_doc_type("仓库").unwrap_err();
        assert!(
            warehouse_err
                .to_string()
                .contains("仓库是台账维度，不是 doc_kind；请按台账类型维度处理"),
            "unexpected error: {warehouse_err}"
        );
        assert_eq!(DocKind::from_doc_type("项目"), None);
        assert_eq!(DocKind::from_doc_type("乱写"), None);
        assert!(DocKind::require_from_doc_type("项目").is_err());
        assert!(DocKind::require_from_doc_type("乱写").is_err());
    }

    #[test]
    fn parse_rejects_unknown_and_accepts_only_seven() {
        for kind in DocKind::ALL {
            assert_eq!(DocKind::parse(kind.as_str()).unwrap(), kind);
        }
        let err = DocKind::parse("warehouse").unwrap_err().to_string();
        assert!(err.contains("未知的 doc_kind"), "{err}");
        assert!(err.contains("receivable"), "{err}");
    }
}

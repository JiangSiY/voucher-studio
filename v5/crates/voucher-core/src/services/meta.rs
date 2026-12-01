use rusqlite::Connection;

use crate::models::{CoreError, Meta, OptionItem, Result};

pub const BIZ_TYPES: &[&str] = &[
    "工商业安装款",
    "工商业光储",
    "自持电站",
    "合资电站",
    "运维服务",
    "电费",
    "材料采购",
    "施工外包",
    "设计服务",
    "物流运输",
    "差旅",
    "餐饮",
    "办公",
    "云服务",
    "通讯",
    "固定资产",
    "往来款",
    "工资社保",
    "公司费用",
    "咨询",
    "其他",
];

pub const ROLES: &[&str] = &[
    "客户",
    "供应商",
    "施工队",
    "业务员",
    "运输",
    "上料",
    "员工",
    "债权人",
    "股东",
    "投资方",
    "电网",
    "EPC",
    "其他",
];

pub const CATEGORIES: &[&str] = &[
    "工商业客户-企业",
    "工商业客户-个人",
    "施工",
    "业务",
    "供应商",
    "运输",
    "上料",
    "员工",
    "债权人",
    "投资方",
    "电网",
    "其他",
];

pub const UNITS: &[&str] = &[
    "件",
    "个",
    "套",
    "台",
    "米",
    "平方米",
    "千瓦",
    "度",
    "项",
    "批",
    "次",
];

pub fn validate_doc_kind(value: &str) -> bool {
    matches!(
        value,
        "invoice" | "contract" | "receipt" | "statement" | "note" | "split" | "other"
    )
}

pub fn validate_direction(value: &str) -> bool {
    matches!(value, "receivable" | "payable" | "stock" | "none")
}

pub fn validate_dest(value: &str) -> bool {
    value.is_empty() || matches!(value, "out" | "in" | "company")
}

pub fn validate_biz_type(value: &str) -> bool {
    BIZ_TYPES.contains(&value)
}

pub fn validate_status(value: &str) -> bool {
    matches!(value, "draft" | "reviewed" | "archived" | "voided")
}

pub fn meta(conn: &Connection) -> Result<Meta> {
    let mut stmt = conn.prepare(
        "SELECT account_code, name FROM accounts WHERE is_active = 1 ORDER BY account_code",
    )?;
    let accounts = stmt
        .query_map([], |row| {
            Ok(OptionItem {
                value: row.get(0)?,
                label: format!("{} {}", row.get::<_, String>(0)?, row.get::<_, String>(1)?),
            })
        })?
        .collect::<std::result::Result<Vec<_>, _>>()?;

    Ok(Meta {
        doc_kinds: vec![
            item("invoice", "发票"),
            item("contract", "合同"),
            item("receipt", "收据"),
            item("statement", "对账单"),
            item("note", "说明"),
            item("split", "分割单"),
            item("other", "其他"),
        ],
        directions: vec![
            item("receivable", "应收"),
            item("payable", "应付"),
            item("stock", "仓库"),
            item("none", "无"),
        ],
        dests: vec![
            item("", "不适用"),
            item("out", "出库"),
            item("in", "入库"),
            item("company", "公司费用"),
        ],
        biz_types: BIZ_TYPES.iter().map(|s| s.to_string()).collect(),
        doc_statuses: vec![
            item("draft", "草稿"),
            item("reviewed", "已复核"),
            item("archived", "已归档"),
            item("voided", "已作废"),
        ],
        settlement_statuses: vec![
            "未结清".into(),
            "已结清".into(),
            "多收待处理".into(),
            "待抹零".into(),
        ],
        payment_directions: vec![item("in", "收"), item("out", "付")],
        roles: ROLES.iter().map(|s| s.to_string()).collect(),
        categories: CATEGORIES.iter().map(|s| s.to_string()).collect(),
        units: UNITS.iter().map(|s| s.to_string()).collect(),
        accounts,
    })
}

fn item(value: &str, label: &str) -> OptionItem {
    OptionItem {
        value: value.to_string(),
        label: label.to_string(),
    }
}

pub fn require(condition: bool, message: &str) -> Result<()> {
    if condition {
        Ok(())
    } else {
        Err(CoreError::Validation(message.to_string()))
    }
}

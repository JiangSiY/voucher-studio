//! 往来对象主数据（`parties`）：核算代码、类别、角色与旧金蝶码。
//!
//! 口径来源：`docs/设计-核算项目统一方案-v2.md` §1.1（编码）、§1.3（借款债权人）、
//! §3（表结构）与附录 A（74 条全量对照）。
//!
//! 三条硬口径：
//! - `code` 是业务主键（`01-001`），`id` 与 `code` 同值；新实体取**同类别** `MAX+1`，
//!   **不复用空号**（中途删掉的号不会让后来者补上，否则已打印的凭证会对错人）；
//! - `roles` 存 JSON 数组：类别只给默认角色，借款债权人等额外角色按 §1.3 叠加
//!   （08-001 蒋永辉、05-004 康小明 既是本类别又兼借款债权人）；
//! - 种子用 `INSERT OR IGNORE`（按 `code` 幂等）：用户改过的名称/备注不会被下次启动覆盖。

use chrono::{SecondsFormat, Utc};
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};

use crate::{CoreError, Result};

/// 11 个往来类别（`code` 前两位）。
///
/// `10 其他` 只作历史映射保留，P1 不再新增：附录 A 的 `02-009 平泰用户王汗斌`
/// 原属旧码 `10-001`，现已并入 `02 工商业客户-个人`。
pub const CATEGORIES: &[(&str, &str)] = &[
    ("01", "工商业客户-企业"),
    ("02", "工商业客户-个人"),
    ("03", "施工"),
    ("04", "业务"),
    ("05", "供应商"),
    ("06", "资方/品牌方"),
    ("07", "电网公司"),
    ("08", "职员"),
    ("09", "户用EPC分包"),
    ("10", "其他"),
    ("11", "银行/金融机构"),
];

/// 角色词表（§3）：一个往来可同时挂多个角色。
pub const ROLES: &[&str] = &[
    "customer",
    "supplier",
    "contractor",
    "business",
    "employee",
    "lender",
    "investor",
    "grid",
    "epc",
];

/// 附录 A 的一行：新码 / 旧码 / 名称 / 类别。
#[derive(Debug, Clone, Copy)]
pub struct SeedParty {
    pub code: &'static str,
    pub legacy_kis_code: &'static str,
    pub name: &'static str,
    pub category: &'static str,
}

/// 附录 A 全量 74 条，顺序与文档一致（同类别内按序号）。
pub const SEED_PARTIES: &[SeedParty] = &[
    SeedParty {
        code: "01-001",
        legacy_kis_code: "1-001",
        name: "安国市津桓商贸有限公司",
        category: "01",
    },
    SeedParty {
        code: "01-002",
        legacy_kis_code: "1-002",
        name: "河北世冠起重机械制造有限公司",
        category: "01",
    },
    SeedParty {
        code: "01-003",
        legacy_kis_code: "1-003",
        name: "保定百佳纺织有限公司",
        category: "01",
    },
    SeedParty {
        code: "01-004",
        legacy_kis_code: "1-004",
        name: "安博机械河北有限公司",
        category: "01",
    },
    SeedParty {
        code: "01-005",
        legacy_kis_code: "1-005",
        name: "保定豪云启纺织科技有限公司",
        category: "01",
    },
    SeedParty {
        code: "01-006",
        legacy_kis_code: "1-006",
        name: "博野县泰顺合纺织品制造有限公司",
        category: "01",
    },
    SeedParty {
        code: "01-007",
        legacy_kis_code: "1-007",
        name: "博野县云纤纺织有限公司",
        category: "01",
    },
    SeedParty {
        code: "01-008",
        legacy_kis_code: "1-008",
        name: "河北神力索具集团有限公司",
        category: "01",
    },
    SeedParty {
        code: "01-009",
        legacy_kis_code: "1-009",
        name: "蠡县纤丝美针织毛巾厂",
        category: "01",
    },
    SeedParty {
        code: "01-010",
        legacy_kis_code: "1-010",
        name: "蠡县和盈纺织有限公司",
        category: "01",
    },
    SeedParty {
        code: "01-011",
        legacy_kis_code: "1-011",
        name: "蠡县聚丰源纺织有限公司",
        category: "01",
    },
    SeedParty {
        code: "01-012",
        legacy_kis_code: "1-012",
        name: "蠡县聚通纺织有限公司",
        category: "01",
    },
    SeedParty {
        code: "01-013",
        legacy_kis_code: "1-013",
        name: "蠡县润博纺织有限公司",
        category: "01",
    },
    SeedParty {
        code: "01-014",
        legacy_kis_code: "1-014",
        name: "蠡县盛峰纺织有限公司",
        category: "01",
    },
    SeedParty {
        code: "01-015",
        legacy_kis_code: "1-015",
        name: "蠡县鑫亚瑞纺织有限公司",
        category: "01",
    },
    SeedParty {
        code: "01-016",
        legacy_kis_code: "1-016",
        name: "蠡县钰鹏纺织有限公司",
        category: "01",
    },
    SeedParty {
        code: "01-017",
        legacy_kis_code: "1-017",
        name: "蠡县泽铄纺织有限公司",
        category: "01",
    },
    SeedParty {
        code: "01-018",
        legacy_kis_code: "1-018",
        name: "保定市清苑区双龙织布厂",
        category: "01",
    },
    SeedParty {
        code: "01-019",
        legacy_kis_code: "1-019",
        name: "庆泰机械",
        category: "01",
    },
    SeedParty {
        code: "01-020",
        legacy_kis_code: "1-020",
        name: "河北绵美",
        category: "01",
    },
    SeedParty {
        code: "01-021",
        legacy_kis_code: "1-021",
        name: "蠡县兴银",
        category: "01",
    },
    SeedParty {
        code: "02-001",
        legacy_kis_code: "2-001",
        name: "邱建辉-南高晃",
        category: "02",
    },
    SeedParty {
        code: "02-002",
        legacy_kis_code: "2-002",
        name: "弓玉峰-枣林",
        category: "02",
    },
    SeedParty {
        code: "02-003",
        legacy_kis_code: "2-003",
        name: "王艳超-大百尺",
        category: "02",
    },
    SeedParty {
        code: "02-004",
        legacy_kis_code: "2-004",
        name: "姚增良-枣林",
        category: "02",
    },
    SeedParty {
        code: "02-005",
        legacy_kis_code: "2-005",
        name: "刘老四-黄庄",
        category: "02",
    },
    SeedParty {
        code: "02-006",
        legacy_kis_code: "2-006",
        name: "刘小乐-大百尺",
        category: "02",
    },
    SeedParty {
        code: "02-007",
        legacy_kis_code: "2-007",
        name: "王振伟-北宗",
        category: "02",
    },
    SeedParty {
        code: "02-008",
        legacy_kis_code: "2-008",
        name: "马龙",
        category: "02",
    },
    SeedParty {
        code: "02-009",
        legacy_kis_code: "10-001",
        name: "平泰用户王汗斌",
        category: "02",
    },
    SeedParty {
        code: "03-001",
        legacy_kis_code: "3-001",
        name: "纪松超",
        category: "03",
    },
    SeedParty {
        code: "03-002",
        legacy_kis_code: "3-002",
        name: "石小松",
        category: "03",
    },
    SeedParty {
        code: "03-003",
        legacy_kis_code: "3-003",
        name: "张奇-定襄",
        category: "03",
    },
    SeedParty {
        code: "03-004",
        legacy_kis_code: "3-004",
        name: "李术兰-定襄",
        category: "03",
    },
    SeedParty {
        code: "03-005",
        legacy_kis_code: "3-005",
        name: "蔚国华-定襄",
        category: "03",
    },
    SeedParty {
        code: "03-006",
        legacy_kis_code: "3-006",
        name: "邢兵-定襄",
        category: "03",
    },
    SeedParty {
        code: "03-007",
        legacy_kis_code: "3-007",
        name: "戎华荣-定襄",
        category: "03",
    },
    SeedParty {
        code: "04-001",
        legacy_kis_code: "4-001",
        name: "博野老马",
        category: "04",
    },
    SeedParty {
        code: "04-002",
        legacy_kis_code: "4-002",
        name: "蒋贵杰",
        category: "04",
    },
    SeedParty {
        code: "04-003",
        legacy_kis_code: "4-003",
        name: "崔川",
        category: "04",
    },
    SeedParty {
        code: "04-004",
        legacy_kis_code: "4-004",
        name: "徐响",
        category: "04",
    },
    SeedParty {
        code: "05-001",
        legacy_kis_code: "5-001",
        name: "保定立旺电力线缆制造有限公司",
        category: "05",
    },
    SeedParty {
        code: "05-002",
        legacy_kis_code: "5-002",
        name: "辛兴腾飞五金",
        category: "05",
    },
    SeedParty {
        code: "05-003",
        legacy_kis_code: "5-003",
        name: "小白楼五金",
        category: "05",
    },
    SeedParty {
        code: "05-004",
        legacy_kis_code: "5-004",
        name: "康小明",
        category: "05",
    },
    SeedParty {
        code: "05-005",
        legacy_kis_code: "5-005",
        name: "天津振源",
        category: "05",
    },
    SeedParty {
        code: "05-006",
        legacy_kis_code: "5-006",
        name: "玖开特种线缆(上海)有限公司",
        category: "05",
    },
    SeedParty {
        code: "05-007",
        legacy_kis_code: "5-007",
        name: "邯郸锦昌新材料科技有限公司",
        category: "05",
    },
    SeedParty {
        code: "05-008",
        legacy_kis_code: "5-008",
        name: "蠡县正大方管",
        category: "05",
    },
    SeedParty {
        code: "05-009",
        legacy_kis_code: "5-009",
        name: "河间恒发胶业",
        category: "05",
    },
    SeedParty {
        code: "05-010",
        legacy_kis_code: "5-010",
        name: "黄秋",
        category: "05",
    },
    SeedParty {
        code: "06-001",
        legacy_kis_code: "6-001",
        name: "深圳创维",
        category: "06",
    },
    SeedParty {
        code: "06-002",
        legacy_kis_code: "6-002",
        name: "邯郸平泰",
        category: "06",
    },
    SeedParty {
        code: "06-003",
        legacy_kis_code: "6-003",
        name: "河北润派",
        category: "06",
    },
    SeedParty {
        code: "06-004",
        legacy_kis_code: "6-004",
        name: "山西定襄空气能项目",
        category: "06",
    },
    SeedParty {
        code: "07-001",
        legacy_kis_code: "7-001",
        name: "国网博野",
        category: "07",
    },
    SeedParty {
        code: "07-002",
        legacy_kis_code: "7-002",
        name: "国网蠡县",
        category: "07",
    },
    SeedParty {
        code: "08-001",
        legacy_kis_code: "8-001",
        name: "蒋永辉",
        category: "08",
    },
    SeedParty {
        code: "09-001",
        legacy_kis_code: "9-001",
        name: "保定晟永岚",
        category: "09",
    },
    SeedParty {
        code: "09-002",
        legacy_kis_code: "9-002",
        name: "保定乾武",
        category: "09",
    },
    SeedParty {
        code: "09-003",
        legacy_kis_code: "9-003",
        name: "祁县钫铭",
        category: "09",
    },
    SeedParty {
        code: "09-004",
        legacy_kis_code: "9-004",
        name: "曲沃昇科",
        category: "09",
    },
    SeedParty {
        code: "09-005",
        legacy_kis_code: "9-005",
        name: "刘华华",
        category: "09",
    },
    SeedParty {
        code: "09-006",
        legacy_kis_code: "9-006",
        name: "曲树林",
        category: "09",
    },
    SeedParty {
        code: "09-007",
        legacy_kis_code: "9-007",
        name: "赵小勇",
        category: "09",
    },
    SeedParty {
        code: "09-008",
        legacy_kis_code: "9-008",
        name: "王浩哲",
        category: "09",
    },
    SeedParty {
        code: "09-009",
        legacy_kis_code: "9-009",
        name: "山西桐朴",
        category: "09",
    },
    SeedParty {
        code: "09-010",
        legacy_kis_code: "9-010",
        name: "天津华锦",
        category: "09",
    },
    SeedParty {
        code: "09-011",
        legacy_kis_code: "9-011",
        name: "贵州迪卡尔",
        category: "09",
    },
    SeedParty {
        code: "11-001",
        legacy_kis_code: "ZQJG-001",
        name: "建设银行-安国支行-保定慕轩",
        category: "11",
    },
    SeedParty {
        code: "11-002",
        legacy_kis_code: "ZQJG-002",
        name: "交通银行",
        category: "11",
    },
    SeedParty {
        code: "11-003",
        legacy_kis_code: "ZQJG-003",
        name: "邢台银行",
        category: "11",
    },
    SeedParty {
        code: "11-004",
        legacy_kis_code: "ZQJG-004",
        name: "工商银行-保定古城支行",
        category: "11",
    },
    SeedParty {
        code: "11-005",
        legacy_kis_code: "ZQJG-005",
        name: "农业银行",
        category: "11",
    },
];

/// 一条往来（返回给命令层 / 界面）。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Party {
    pub id: String,
    pub code: String,
    pub name: String,
    pub category: String,
    pub category_label: String,
    pub roles: Vec<String>,
    pub legacy_kis_code: Option<String>,
    pub short_name: String,
    pub tax_no: String,
    pub contact: String,
    pub address: String,
    pub remark: String,
    pub status: String,
    pub created_at: String,
    pub updated_at: String,
}

/// 新建往来的入参（`code` 由服务端取号，调用方不能指定）。
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct PartyInput {
    pub name: String,
    pub category: String,
    /// 不传则按类别给默认角色；显式传空数组会得到「无角色」，供特殊场景使用。
    pub roles: Option<Vec<String>>,
    pub legacy_kis_code: Option<String>,
    pub short_name: String,
    pub tax_no: String,
    pub contact: String,
    pub address: String,
    pub remark: String,
}

fn now() -> String {
    Utc::now().to_rfc3339_opts(SecondsFormat::Millis, true)
}

/// 类别名（`01` → 工商业客户-企业）；未知类别返回 `None`。
pub fn category_label(category: &str) -> Option<&'static str> {
    CATEGORIES
        .iter()
        .find(|(code, _)| *code == category)
        .map(|(_, label)| *label)
}

/// 校验并返回规范化的类别码（去空格）。
fn require_category(category: &str) -> Result<&'static str> {
    let code = category.trim();
    CATEGORIES
        .iter()
        .find(|(c, _)| *c == code)
        .map(|(c, _)| *c)
        .ok_or_else(|| {
            CoreError::Invalid(format!(
                "未知的往来类别「{category}」（可用：{}）",
                CATEGORIES
                    .iter()
                    .map(|(c, _)| *c)
                    .collect::<Vec<_>>()
                    .join(" / ")
            ))
        })
}

/// 类别的默认角色（§3 的角色词表）。
pub fn default_roles(category: &str) -> Vec<&'static str> {
    match category {
        "01" | "02" => vec!["customer"],
        "03" => vec!["contractor"],
        "04" => vec!["business"],
        "05" => vec!["supplier"],
        "06" => vec!["investor"],
        "07" => vec!["grid"],
        "08" => vec!["employee"],
        "09" => vec!["epc"],
        "11" => vec!["lender"],
        _ => Vec::new(),
    }
}

/// 种子行的角色：类别默认角色 + §1.3 借款债权人。
fn seed_roles(code: &str, category: &str) -> Vec<&'static str> {
    let mut roles = default_roles(category);
    // §1.3：借款债权人不是单独类别，是「本类别 + lender」的双角色
    if matches!(code, "08-001" | "05-004") {
        roles.push("lender");
    }
    roles
}

fn parse_roles(raw: &str) -> Vec<String> {
    serde_json::from_str(raw).unwrap_or_default()
}

fn roles_json(roles: &[String]) -> Result<String> {
    serde_json::to_string(roles).map_err(|e| CoreError::Invalid(format!("roles 序列化失败：{e}")))
}

const SELECT_COLUMNS: &str = "id, code, name, category, roles, legacy_kis_code, short_name, \
                              tax_no, contact, address, remark, status, created_at, updated_at";

fn row_to_party(row: &rusqlite::Row<'_>) -> rusqlite::Result<Party> {
    let category: String = row.get(3)?;
    Ok(Party {
        id: row.get(0)?,
        code: row.get(1)?,
        name: row.get(2)?,
        category_label: category_label(&category).unwrap_or("").to_string(),
        category,
        roles: parse_roles(&row.get::<_, String>(4)?),
        legacy_kis_code: row.get(5)?,
        short_name: row.get(6)?,
        tax_no: row.get(7)?,
        contact: row.get(8)?,
        address: row.get(9)?,
        remark: row.get(10)?,
        status: row.get(11)?,
        created_at: row.get(12)?,
        updated_at: row.get(13)?,
    })
}

/// 幂等导入附录 A 的 74 条往来，返回本次**新插入**的行数。
///
/// `INSERT OR IGNORE` 按 `code` 去重：已存在（含用户改过名称）的行原样保留。
/// 在 [`crate::CoreContext::init`] 启动时调用，生产库开箱即有编码。
pub fn seed_defaults(conn: &Connection) -> Result<usize> {
    let now = now();
    let mut inserted = 0usize;
    for seed in SEED_PARTIES {
        let roles = roles_json(
            &seed_roles(seed.code, seed.category)
                .into_iter()
                .map(str::to_string)
                .collect::<Vec<_>>(),
        )?;
        inserted += conn.execute(
            "INSERT OR IGNORE INTO parties
                 (id, code, name, category, roles, legacy_kis_code,
                  short_name, tax_no, contact, address, remark, status, created_at, updated_at)
             VALUES (?1, ?1, ?2, ?3, ?4, ?5, '', '', '', '', '', 'active', ?6, ?6)",
            params![
                seed.code,
                seed.name,
                seed.category,
                roles,
                seed.legacy_kis_code,
                now
            ],
        )?;
    }
    Ok(inserted)
}

/// 下一个可用编码（同类别 `MAX+1`，不复用空号）。
///
/// 例：`02-009` 已是最大号 → 下一个 `02-010`；即使 `02-005` 被删掉也不会回填。
pub fn next_code(conn: &Connection, category: &str) -> Result<String> {
    let category = require_category(category)?;
    let prefix = format!("{category}-");
    let max: Option<i64> = conn.query_row(
        "SELECT MAX(CAST(substr(code, ?1) AS INTEGER)) FROM parties WHERE code LIKE ?2",
        params![(prefix.len() + 1) as i64, format!("{prefix}%")],
        |r| r.get(0),
    )?;
    Ok(format!("{category}-{:03}", max.unwrap_or(0) + 1))
}

/// 新建往来：取号、按类别给默认角色、写库，返回落库后的完整行。
pub fn create_party(conn: &Connection, input: &PartyInput) -> Result<Party> {
    let name = input.name.trim();
    if name.is_empty() {
        return Err(CoreError::RequiredMissing(vec!["名称".into()]));
    }
    let category = require_category(&input.category)?;
    if category == "10" {
        // 10 其他 只作历史映射，P1 不再新增（避免又长出一批没有角色的往来）
        return Err(CoreError::Invalid(
            "「10 其他」只保留历史映射，新增往来请选 01–09 / 11 的具体类别".into(),
        ));
    }
    let roles: Vec<String> = match &input.roles {
        Some(roles) => {
            for role in roles {
                if !ROLES.contains(&role.as_str()) {
                    return Err(CoreError::Invalid(format!(
                        "未知角色「{role}」（可用：{}）",
                        ROLES.join(" / ")
                    )));
                }
            }
            roles.clone()
        }
        None => default_roles(category)
            .into_iter()
            .map(str::to_string)
            .collect(),
    };
    let code = next_code(conn, category)?;
    let now = now();
    let legacy = input
        .legacy_kis_code
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    conn.execute(
        "INSERT INTO parties
             (id, code, name, category, roles, legacy_kis_code,
              short_name, tax_no, contact, address, remark, status, created_at, updated_at)
         VALUES (?1, ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, 'active', ?11, ?11)",
        params![
            code,
            name,
            category,
            roles_json(&roles)?,
            legacy,
            input.short_name.trim(),
            input.tax_no.trim(),
            input.contact.trim(),
            input.address.trim(),
            input.remark.trim(),
            now
        ],
    )?;
    get_party(conn, &code)
}

/// 列出往来（可按类别过滤；默认不含停用）。
pub fn list_parties(
    conn: &Connection,
    category: Option<&str>,
    include_inactive: bool,
) -> Result<Vec<Party>> {
    let category = match category {
        Some(c) if !c.trim().is_empty() => Some(require_category(c)?),
        _ => None,
    };
    let sql = format!(
        "SELECT {SELECT_COLUMNS} FROM parties
         WHERE (?1 IS NULL OR category = ?1)
           AND (?2 = 1 OR status = 'active')
         ORDER BY category, code"
    );
    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt.query_map(
        params![category, if include_inactive { 1 } else { 0 }],
        row_to_party,
    )?;
    Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
}

/// 按编码（或 id，两者同值）取一条往来。
pub fn get_party(conn: &Connection, code: &str) -> Result<Party> {
    let sql = format!("SELECT {SELECT_COLUMNS} FROM parties WHERE code = ?1 OR id = ?1");
    conn.query_row(&sql, params![code.trim()], row_to_party)
        .optional()?
        .ok_or_else(|| CoreError::NotFound(format!("往来对象「{code}」")))
}

/// 编码是否存在（单据引用主数据时由服务层校验，不建外键）。
pub fn exists(conn: &Connection, code: &str) -> Result<bool> {
    let n: i64 = conn.query_row(
        "SELECT COUNT(*) FROM parties WHERE code = ?1",
        params![code.trim()],
        |r| r.get(0),
    )?;
    Ok(n > 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn seed_codes_are_unique_and_match_categories() {
        assert_eq!(SEED_PARTIES.len(), 74, "附录 A 应为 74 条");
        let mut codes = std::collections::HashSet::new();
        for seed in SEED_PARTIES {
            assert!(codes.insert(seed.code), "编码重复：{}", seed.code);
            assert!(
                seed.code.starts_with(&format!("{}-", seed.category)),
                "编码 {} 与类别 {} 不一致",
                seed.code,
                seed.category
            );
            assert!(category_label(seed.category).is_some());
        }
    }

    #[test]
    fn roles_follow_category_and_lender_overlay() {
        assert_eq!(seed_roles("01-001", "01"), vec!["customer"]);
        assert_eq!(seed_roles("08-001", "08"), vec!["employee", "lender"]);
        assert_eq!(seed_roles("05-004", "05"), vec!["supplier", "lender"]);
        assert_eq!(seed_roles("11-001", "11"), vec!["lender"]);
        assert!(default_roles("10").is_empty());
    }

    #[test]
    fn category_is_validated() {
        assert_eq!(require_category(" 02 ").unwrap(), "02");
        assert!(require_category("12").is_err());
    }
}

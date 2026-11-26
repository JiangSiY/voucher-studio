//! 项目主数据（`projects` 扩列，A 案）：核算代码、类型/年份、父项目、旧码与容量。
//!
//! 口径来源：`docs/设计-核算项目统一方案-v2.md` §1.2（编码与年份规则）、§2（命名）、
//! §3（表结构）与附录 B（63 条全量对照）。
//!
//! 三条硬口径：
//! - 不新建第二张项目表：旧主数据页、台账同步、`master_data` 服务都还指着 `projects`，
//!   另起一张就是两份真值；这里只在既有表上扩列（DDL 见 `db::schema::apply_projects_v2`）。
//! - `code` = `{类型}-{年份:4}-{序号:3}`，新实体取**同类型同年份** `MAX+1`，不复用空号；
//!   年份 = 签约日期所在年，存量 CQ/DQ/DL/HZ/XM 共 7 个无签约日期，**暂记 2026**（2026-11-26 拍板）。
//! - 种子用 `INSERT OR IGNORE`（按 `code` 幂等）：用户改过的名称/容量/备注不会被下次启动覆盖。

use chrono::{Datelike, NaiveDate, SecondsFormat, Utc};
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};

use crate::{CoreError, Result};

/// 7 个项目类型（`code` 第一段），与方案 §1.2 一一对应。
pub const TYPES: &[(&str, &str)] = &[
    ("GY", "工商业安装"),
    ("ZC", "自持项目"),
    ("CQ", "电站长期经营权"),
    ("DQ", "电站短期经营权"),
    ("DL", "户用代理"),
    ("HZ", "合资项目"),
    ("XM", "项目公司"),
];

/// 附录 B 的一行：新码 / 旧码 / 规范名称 / 容量 kW / 备注 / 父项。
///
/// `type` 与 `year` 不单独存：它们就是 `code` 的前两段，由 [`split_code`] 解析，
/// 避免同一事实写两遍后不一致（单测会断言每一行的码都合法）。
#[derive(Debug, Clone, Copy)]
pub struct SeedProject {
    pub code: &'static str,
    pub legacy_kis_code: &'static str,
    pub name: &'static str,
    pub capacity_kw: Option<f64>,
    pub remark: &'static str,
    pub parent_code: Option<&'static str>,
}

macro_rules! seed {
    ($code:expr, $legacy:expr, $name:expr) => {
        SeedProject {
            code: $code,
            legacy_kis_code: $legacy,
            name: $name,
            capacity_kw: None,
            remark: "",
            parent_code: None,
        }
    };
    ($code:expr, $legacy:expr, $name:expr, $capacity:expr) => {
        SeedProject {
            code: $code,
            legacy_kis_code: $legacy,
            name: $name,
            capacity_kw: Some($capacity),
            remark: "",
            parent_code: None,
        }
    };
    ($code:expr, $legacy:expr, $name:expr, $capacity:expr, $remark:expr) => {
        SeedProject {
            code: $code,
            legacy_kis_code: $legacy,
            name: $name,
            capacity_kw: $capacity,
            remark: $remark,
            parent_code: None,
        }
    };
}

/// 附录 B 全量 63 条，顺序与文档一致。
pub const SEED_PROJECTS: &[SeedProject] = &[
    seed!("GY-2024-001", "GY-2024-001", "蠡县纤丝美针织毛巾厂"),
    seed!("GY-2024-002", "GY-2024-002", "斯诺2期"),
    seed!("GY-2024-003", "GY-2024-003", "润通纺织"),
    seed!("GY-2025-001", "GY-2025-001", "三旭毛纺厂"),
    seed!("GY-2025-002", "GY-2025-002", "亿丰纺织"),
    seed!("GY-2025-003", "GY-2025-003", "燕京化纤"),
    seed!("GY-2025-004", "GY-2025-004", "保定澳帛化纤"),
    seed!("GY-2025-005", "GY-2025-005", "李艳军-山西定襄"),
    seed!(
        "GY-2026-001",
        "GY-2026-001",
        "安国市津桓商贸有限公司",
        10.875
    ),
    seed!(
        "GY-2026-002",
        "GY-2026-002",
        "博野县云纤纺织有限公司",
        150.075
    ),
    seed!(
        "GY-2026-003",
        "GY-2026-003",
        "蠡县鑫亚瑞纺织有限公司",
        97.98
    ),
    seed!(
        "GY-2026-004",
        "GY-2026-004",
        "河北世冠起重机械制造有限公司",
        660.24
    ),
    seed!(
        "GY-2026-005",
        "GY-2026-005",
        "博野县泰顺合纺织品制造有限公司",
        299.425
    ),
    seed!(
        "GY-2026-006",
        "GY-2026-006",
        "蠡县和盈纺织有限公司",
        179.775
    ),
    seed!(
        "GY-2026-007",
        "GY-2026-007",
        "保定百佳纺织有限公司",
        239.975
    ),
    seed!("GY-2026-008", "GY-2026-008", "刘小乐", 29.0),
    seed!("GY-2026-009", "GY-2026-009", "蠡县盛峰纺织有限公司", 89.175),
    seed!(
        "GY-2026-010",
        "GY-2026-010",
        "蠡县泽铄纺织有限公司",
        131.225
    ),
    seed!("GY-2026-011", "GY-2026-011", "蠡县钰鹏纺织有限公司", 101.52),
    seed!(
        "GY-2026-012",
        "GY-2026-012",
        "保定市清苑区双龙织布厂",
        150.165
    ),
    seed!(
        "GY-2026-013",
        "GY-2026-013",
        "蠡县聚丰源纺织有限公司",
        199.5
    ),
    seed!(
        "GY-2026-014",
        "GY-2026-014",
        "蠡县润博纺织有限公司",
        150.165
    ),
    seed!("GY-2026-015", "GY-2026-015", "王艳超", 21.15),
    seed!(
        "GY-2026-016",
        "GY-2026-016",
        "河北神力索具集团有限公司",
        999.57
    ),
    seed!(
        "GY-2026-017",
        "GY-2026-017",
        "保定豪云启纺织科技有限公司",
        57.96
    ),
    seed!("GY-2026-018", "GY-2026-018", "刘老四", 30.36),
    seed!(
        "GY-2026-019",
        "GY-2026-019",
        "安博机械河北有限公司",
        199.485
    ),
    seed!(
        "GY-2026-020",
        "GY-2026-020",
        "蠡县聚通纺织有限公司",
        179.775
    ),
    seed!("GY-2026-021", "GY-2026-021", "姚增良", 19.83),
    seed!("GY-2026-022", "GY-2026-022", "蠡县北城医院"),
    seed!("GY-2026-023", "GY-2026-023", "邱建辉", 30.24),
    // 0 容量是实际情况（备注：原 0 容量、口语简称），不是漏填
    seed!(
        "GY-2026-024",
        "GY-2026-024",
        "安国陈",
        Some(0.0),
        "原 0 容量、口语简称"
    ),
    seed!("GY-2026-025", "GY-2026-025", "刘欢", 55.2),
    seed!("GY-2026-026", "GY-2026-026", "弓玉峰光伏项目（枣林）"),
    seed!("GY-2026-027", "GY-2026-027", "西河郭增容", 4.32),
    seed!(
        "GY-2026-028",
        "GY-2026-028",
        "蠡县兴银绒线纺织有限公司",
        999.57
    ),
    seed!("GY-2026-029", "GY-2026-029", "河北冀力"),
    seed!("GY-2026-030", "GY-2026-030", "庆泰"),
    seed!("GY-2026-031", "GY-2026-031", "汉威克【安博】"),
    seed!("GY-2026-032", "GY-2026-032", "保定立旺线缆", 100.8),
    seed!("GY-2026-033", "GY-2026-033", "河北绵美纺织", 350.425),
    seed!("GY-2026-034", "GY-2026-034", "代崔海龙采购"),
    seed!("GY-2026-035", "GY-2026-035", "马龙", 53.25),
    seed!("GY-2026-036", "GY-2026-036", "王振伟", 30.405),
    seed!("GY-2026-037", "GY-2026-037", "张旭盼", 237.6),
    seed!("ZC-2026-001", "ZC-2026-001", "刘铭庄：张小帅、田忙、王余"),
    seed!(
        "ZC-2026-002",
        "ZC-2026-002",
        "斯诺",
        Some(434.0),
        "用户确认 434 kW（原字段 4340000 为误录）"
    ),
    seed!("ZC-2026-003", "ZC-2026-003", "安国：杜小平、墨亚宁、郑峻峰"),
    seed!(
        "ZC-2026-004",
        "ZC-2026-004",
        "蠡县：刘搀、张磊、齐志英、田亚强、李娜、陈磊"
    ),
    seed!("ZC-2026-005", "ZC-2026-005", "腾润", 450.0),
    seed!(
        "ZC-2026-006",
        "ZC-2026-006",
        "保定晟威化纤有限责任公司",
        585.0
    ),
    seed!("ZC-2026-007", "ZC-2026-007", "保定凯丽印刷厂", 200.0),
    seed!("ZC-2026-008", "ZC-2026-008", "凯诗蓝德", 1270.0),
    seed!("ZC-2026-009", "ZC-2026-009", "保定京源", 60.0),
    seed!("ZC-2026-010", "ZC-2026-010", "博野老陈", 106.885),
    seed!("ZC-2026-011", "ZC-2026-011", "保定慕轩", 21.0),
    seed!(
        "CQ-2026-001",
        "CQ-001",
        "平泰贷款转公司租赁-25年",
        None,
        "存量无签约日期，年份暂记 2026"
    ),
    seed!(
        "DQ-2026-001",
        "DQ-001",
        "平泰代还款用户",
        None,
        "存量无签约日期，年份暂记 2026"
    ),
    seed!(
        "DL-2026-001",
        "DL-1",
        "创维户用项目-山西",
        None,
        "存量无签约日期，年份暂记 2026"
    ),
    SeedProject {
        code: "DL-2026-002",
        legacy_kis_code: "DL-1-01",
        name: "山西忻州五寨-天津华锦",
        capacity_kw: None,
        remark: "原三级码 → DL-2026-002，父项 DL-2026-001；存量无签约日期，年份暂记 2026",
        parent_code: Some("DL-2026-001"),
    },
    seed!(
        "HZ-2026-001",
        "HZ-002",
        "越南",
        None,
        "原 HZ-001 已删，重排后无空号；存量无签约日期，年份暂记 2026"
    ),
    seed!(
        "HZ-2026-002",
        "HZ-003",
        "山西定襄空气能项目",
        None,
        "存量无签约日期，年份暂记 2026"
    ),
    seed!(
        "XM-2026-001",
        "XM-001",
        "河北润派新能源科技有限公司",
        None,
        "存量无签约日期，年份暂记 2026"
    ),
];

/// 一条项目（返回给命令层 / 界面）。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Project {
    pub id: String,
    /// 业务编码 `{类型}-{年份}-{序号}`。
    ///
    /// **可能为空串**：`projects.code` 是 P1 才加的列、允许 NULL，存量项目与 P4 之前
    /// 用户在软件里建的项目都可能没有编码。读取侧一律 `COALESCE(code,'')`，
    /// 空串即「无编码」，**不自动补号**（补号属业务口径，要用户定）。
    pub code: String,
    pub name: String,
    /// 类型码（GY/ZC/…）。无编码的历史行为空串——不从名称或 `biz_type` 猜。
    #[serde(rename = "type")]
    pub type_code: String,
    pub type_label: String,
    /// 年份。无编码的历史行为 `0`（未知），同样不猜。
    pub year: i64,
    pub parent_code: Option<String>,
    pub legacy_kis_code: Option<String>,
    pub capacity_kw: Option<f64>,
    /// 电费分成比例（0–1，P3 表层加列，`REAL NOT NULL DEFAULT 0`）。
    ///
    /// 只读带出：录读数时前端要**保存前**就能显示「本次按此比例快照」，
    /// 故 `project_master_list` 必须下发；服务层不在此校验或改写默认值。
    pub share_ratio: f64,
    pub component_spec: String,
    pub has_storage: bool,
    pub sign_date: Option<String>,
    pub complete_date: Option<String>,
    pub contract_amount_cents: Option<i64>,
    pub address: String,
    pub contact: String,
    pub contact_phone: String,
    pub biz_owner: String,
    pub customer_code: String,
    pub remark: String,
    pub status: String,
    pub created_at: String,
    pub updated_at: String,
    /// 合同编号（台账「2 项目.合同编号」）。自由文本，服务层只 trim。
    pub contract_no: String,
    /// 付款条件（台账「2 项目.付款条件」）。**自由文本，不解析**：条款怎么写就怎么存，
    /// 不从中抽「30% 预付」之类结构（2026-11-26 拍板）。
    pub payment_terms: String,
    /// 投资比例，**百分比 0–100**（独资 = 100）。注意与 [`Project::share_ratio`] 区分：
    /// `share_ratio` 是电费分成比例（0–1 小数），这里是投资占比（百分数）。
    pub invest_ratio: f64,
    /// 并网日期 `YYYY-MM-DD`；未并网为 `None`。
    pub grid_date: Option<String>,
    /// 业务员（台账「2 项目.业务员」）。存名字文本，不建外键到往来对象。
    pub salesperson: String,
    /// 施工队（台账「2 项目.施工队」）。同上，存名字文本。
    pub build_team: String,
    /// 归档三件套：合同 / 验收单 / 发票**是否已归档**（0/1）。
    ///
    /// 2026-11-26 拍板：软件侧只记「完成没完成」，文件本体仍走附件体系，
    /// 不再存归档日期/位置那一套（台账那三列是给在线备份用的）。
    pub archive_contract: i64,
    pub archive_acceptance: i64,
    pub archive_invoice: i64,
}

/// 新建项目的入参（`code` 由服务端按类型+年份取号，调用方不能指定）。
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ProjectInput {
    pub name: String,
    #[serde(rename = "type")]
    pub type_code: String,
    /// 无签约日期时用它定年份；两者都给且不一致会被拒绝。
    pub year: Option<i64>,
    pub sign_date: Option<String>,
    pub parent_code: Option<String>,
    pub legacy_kis_code: Option<String>,
    pub capacity_kw: Option<f64>,
    pub component_spec: String,
    /// 「有储能」标记。**更新语义**：`None` = 保留旧值（界面只改别的字段时不许清零）；
    /// 新建时 `None` 按 `false`。
    ///
    /// 曾经是 `bool` + `#[serde(default)]`：前端只发改动字段（如仅 `salesperson`）时
    /// 缺省成 `false` 原样写库，**每次编辑九项资料都会把储能标记抹掉**（终验 F1）。
    pub has_storage: Option<bool>,
    pub contract_amount_cents: Option<i64>,
    pub address: String,
    pub contact: String,
    pub contact_phone: String,
    pub biz_owner: String,
    pub customer_code: String,
    pub remark: String,
    /// P4 九列。**更新语义**：`None` = 保留旧值；`Some("")` = 清空（文本列）；
    /// 新建时 `None` 取默认（文本空串、比例 100、归档 0）。
    pub contract_no: Option<String>,
    pub payment_terms: Option<String>,
    pub invest_ratio: Option<f64>,
    pub grid_date: Option<String>,
    pub salesperson: Option<String>,
    pub build_team: Option<String>,
    /// 只能 0 / 1；其他值由服务层拒绝（不猜「2 是不是表示…」）。
    pub archive_contract: Option<i64>,
    pub archive_acceptance: Option<i64>,
    pub archive_invoice: Option<i64>,
}

fn now() -> String {
    Utc::now().to_rfc3339_opts(SecondsFormat::Millis, true)
}

/// 类型名（`GY` → 工商业安装）；未知类型返回 `None`。
pub fn type_label(type_code: &str) -> Option<&'static str> {
    TYPES
        .iter()
        .find(|(code, _)| *code == type_code)
        .map(|(_, label)| *label)
}

fn require_type(type_code: &str) -> Result<&'static str> {
    let code = type_code.trim();
    TYPES
        .iter()
        .find(|(c, _)| *c == code)
        .map(|(c, _)| *c)
        .ok_or_else(|| {
            CoreError::Invalid(format!(
                "未知的项目类型「{type_code}」（可用：{}）",
                TYPES
                    .iter()
                    .map(|(c, _)| *c)
                    .collect::<Vec<_>>()
                    .join(" / ")
            ))
        })
}

/// 拆 `{类型}-{年份:4}-{序号:3}`；格式不对返回 `None`。
pub fn split_code(code: &str) -> Option<(&str, i64)> {
    let mut parts = code.split('-');
    let type_code = parts.next()?;
    let year_part = parts.next()?;
    if year_part.len() != 4 {
        return None;
    }
    let year: i64 = year_part.parse().ok()?;
    let seq = parts.next()?;
    if parts.next().is_some() || type_label(type_code).is_none() || seq.len() != 3 {
        return None;
    }
    seq.parse::<u32>().ok()?;
    Some((type_code, year))
}

/// 从 `YYYY-MM-DD` 取年份（签约日期）。
fn year_of(sign_date: &str) -> Option<i64> {
    sign_date.get(0..4)?.parse().ok()
}

fn parse_optional(value: &Option<String>) -> Option<&str> {
    value.as_deref().map(str::trim).filter(|s| !s.is_empty())
}

/// 投资比例（百分比）——只做区间校验，不猜业务含义。
fn check_invest_ratio(value: f64) -> Result<f64> {
    if !value.is_finite() || !(0.0..=100.0).contains(&value) {
        return Err(CoreError::Invalid(format!(
            "投资比例必须在 0–100 之间（百分比），收到 {value}"
        )));
    }
    Ok(value)
}

/// 归档标记——只接受 0 / 1。
fn check_archive_flag(label: &str, value: i64) -> Result<i64> {
    match value {
        0 | 1 => Ok(value),
        other => Err(CoreError::Invalid(format!(
            "{label}只能是 0 或 1（是否已完成），收到 {other}"
        ))),
    }
}

/// 并网日期：非空必须是 `YYYY-MM-DD`（与单据/收付款同一口径，不用 SQLite 宽松日期函数）。
///
/// 两步校验，缺一不可：①**字面形状**必须是 4-2-2 的零填充（`chrono` 的 `%Y-%m-%d`
/// 会接受 `2026-3-1` 这种不补零写法，与台账/界面的「YYYY-MM-DD」口径不符）；
/// ②再用 `NaiveDate` 验真日历（`2026-02-30`、`2026-13-01` 由它拒）。
fn check_grid_date(value: &str) -> Result<String> {
    let text = value.trim();
    let bytes = text.as_bytes();
    let shaped = bytes.len() == 10
        && bytes[4] == b'-'
        && bytes[7] == b'-'
        && bytes[..4].iter().all(u8::is_ascii_digit)
        && bytes[5..7].iter().all(u8::is_ascii_digit)
        && bytes[8..].iter().all(u8::is_ascii_digit);
    if !shaped || NaiveDate::parse_from_str(text, "%Y-%m-%d").is_err() {
        return Err(CoreError::Invalid(format!(
            "并网日期「{text}」格式应为 YYYY-MM-DD"
        )));
    }
    Ok(text.to_string())
}

/// 新建时的九列取值（默认值 + 校验一次做完）。
struct P4Columns {
    contract_no: String,
    payment_terms: String,
    invest_ratio: f64,
    grid_date: Option<String>,
    salesperson: String,
    build_team: String,
    archive_contract: i64,
    archive_acceptance: i64,
    archive_invoice: i64,
}

fn p4_columns_for_create(input: &ProjectInput) -> Result<P4Columns> {
    let invest_ratio = match input.invest_ratio {
        Some(value) => check_invest_ratio(value)?,
        None => 100.0,
    };
    let grid_date = match parse_optional(&input.grid_date) {
        Some(text) => Some(check_grid_date(text)?),
        None => None,
    };
    let flag = |label: &str, value: Option<i64>| -> Result<i64> {
        match value {
            Some(v) => check_archive_flag(label, v),
            None => Ok(0),
        }
    };
    Ok(P4Columns {
        contract_no: input
            .contract_no
            .as_deref()
            .unwrap_or("")
            .trim()
            .to_string(),
        payment_terms: input
            .payment_terms
            .as_deref()
            .unwrap_or("")
            .trim()
            .to_string(),
        invest_ratio,
        grid_date,
        salesperson: input
            .salesperson
            .as_deref()
            .unwrap_or("")
            .trim()
            .to_string(),
        build_team: input.build_team.as_deref().unwrap_or("").trim().to_string(),
        archive_contract: flag("合同归档标记", input.archive_contract)?,
        archive_acceptance: flag("验收单归档标记", input.archive_acceptance)?,
        archive_invoice: flag("发票归档标记", input.archive_invoice)?,
    })
}

///
/// `code` / `type` / `year` 三列是 P1 才加的、允许 NULL：存量行与 P4 之前用户建的项目
/// 都可能三者皆 NULL。这里一律 `COALESCE` 成「空串 / 空串 / 0」，让这些行照常读出；
/// **不补号**、也不从名称或 `biz_type` 猜类型（补号与归类都属业务口径）。
const SELECT_COLUMNS: &str = "id, COALESCE(code, ''), name, COALESCE(type, ''), COALESCE(year, 0), \
     parent_code, legacy_kis_code, \
     capacity_kw, component_spec, has_storage, sign_date, complete_date, contract_amount_cents, \
     address, contact, contact_phone, biz_owner, customer_code, remark, status, created_at, updated_at, \
     COALESCE(share_ratio, 0), contract_no, payment_terms, COALESCE(invest_ratio, 100), grid_date, \
     salesperson, build_team, COALESCE(archive_contract, 0), COALESCE(archive_acceptance, 0), \
     COALESCE(archive_invoice, 0)";

fn row_to_project(row: &rusqlite::Row<'_>) -> rusqlite::Result<Project> {
    let type_code: String = row.get(3)?;
    Ok(Project {
        id: row.get(0)?,
        code: row.get(1)?,
        name: row.get(2)?,
        type_label: type_label(&type_code).unwrap_or("").to_string(),
        type_code,
        year: row.get(4)?,
        parent_code: row.get(5)?,
        legacy_kis_code: row.get(6)?,
        capacity_kw: row.get(7)?,
        component_spec: row.get(8)?,
        has_storage: row.get(9)?,
        sign_date: row.get(10)?,
        complete_date: row.get(11)?,
        contract_amount_cents: row.get(12)?,
        address: row.get(13)?,
        contact: row.get(14)?,
        contact_phone: row.get(15)?,
        biz_owner: row.get(16)?,
        customer_code: row.get(17)?,
        remark: row.get(18)?,
        status: row.get(19)?,
        created_at: row.get(20)?,
        updated_at: row.get(21)?,
        share_ratio: row.get(22)?,
        contract_no: row.get(23)?,
        payment_terms: row.get(24)?,
        invest_ratio: row.get(25)?,
        grid_date: row.get(26)?,
        salesperson: row.get(27)?,
        build_team: row.get(28)?,
        archive_contract: row.get(29)?,
        archive_acceptance: row.get(30)?,
        archive_invoice: row.get(31)?,
    })
}

/// 幂等导入附录 B 的 63 条项目，返回本次**新插入**的行数。
///
/// `INSERT OR IGNORE` 按 `code` 去重：已存在（含用户改过名称/容量）的行原样保留。
/// 存量旧项目的 `code` 为 NULL，不受影响；它们仍是可用的项目行（列表里照常显示）。
pub fn seed_defaults(conn: &Connection) -> Result<usize> {
    let now = now();
    let mut inserted = 0usize;
    for seed in SEED_PROJECTS {
        let Some((type_code, year)) = split_code(seed.code) else {
            return Err(CoreError::Invalid(format!(
                "种子项目码格式不合法：{}",
                seed.code
            )));
        };
        inserted += conn.execute(
            "INSERT OR IGNORE INTO projects
                 (id, code, type, year, name, parent_code, legacy_kis_code,
                  capacity_kw, remark, status, created_at, updated_at)
             VALUES (?1, ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, 'active', ?9, ?9)",
            params![
                seed.code,
                type_code,
                year,
                seed.name,
                seed.parent_code,
                seed.legacy_kis_code,
                seed.capacity_kw,
                seed.remark,
                now
            ],
        )?;
    }
    Ok(inserted)
}

/// 下一个可用编码（同类型同年份 `MAX+1`，不复用空号）。
pub fn next_code(conn: &Connection, type_code: &str, year: i64) -> Result<String> {
    let type_code = require_type(type_code)?;
    let prefix = format!("{type_code}-{year:04}-");
    let max: Option<i64> = conn.query_row(
        "SELECT MAX(CAST(substr(code, ?1) AS INTEGER)) FROM projects WHERE code LIKE ?2",
        params![(prefix.len() + 1) as i64, format!("{prefix}%")],
        |r| r.get(0),
    )?;
    Ok(format!("{prefix}{:03}", max.unwrap_or(0) + 1))
}

/// 新建项目：定年份（签约日期年优先）→ 取号 → 写库，返回落库后的完整行。
pub fn create_project(conn: &Connection, input: &ProjectInput) -> Result<Project> {
    let name = input.name.trim();
    if name.is_empty() {
        return Err(CoreError::RequiredMissing(vec!["项目名称".into()]));
    }
    let type_code = require_type(&input.type_code)?;
    let sign_date = parse_optional(&input.sign_date);
    let year = match (sign_date.and_then(year_of), input.year) {
        (Some(from_date), Some(explicit)) if from_date != explicit => {
            return Err(CoreError::Invalid(format!(
                "签约日期 {sign_date:?} 的年份是 {from_date}，与传入的 year={explicit} 不一致"
            )));
        }
        (Some(from_date), _) => from_date,
        (None, Some(explicit)) => explicit,
        (None, None) => Utc::now().year() as i64,
    };
    if !(2000..=2100).contains(&year) {
        return Err(CoreError::Invalid(format!(
            "年份 {year} 不在 2000–2100 之间"
        )));
    }
    if let Some(capacity) = input.capacity_kw {
        if !capacity.is_finite() || capacity < 0.0 {
            return Err(CoreError::Invalid(format!("容量 {capacity} 必须是非负数")));
        }
    }
    let parent = parse_optional(&input.parent_code);
    if let Some(parent) = parent {
        if !exists(conn, parent)? {
            return Err(CoreError::Invalid(format!("父项目「{parent}」不存在")));
        }
    }
    let customer = Some(input.customer_code.trim()).filter(|s| !s.is_empty());
    if let Some(customer) = customer {
        if !crate::services::parties::exists(conn, customer)? {
            return Err(CoreError::Invalid(format!("往来对象「{customer}」不存在")));
        }
    }
    let code = next_code(conn, type_code, year)?;
    // P4 九列：先校验再写，避免「写一半才发现比例越界」（单条 INSERT 本身是原子的，
    // 但把校验前移能让错误信息点名到具体字段，而不是等 SQLite 报 CHECK）。
    let p4 = p4_columns_for_create(input)?;
    let now = now();
    conn.execute(
        "INSERT INTO projects
             (id, code, name, type, year, parent_code, legacy_kis_code, capacity_kw,
              component_spec, has_storage, sign_date, contract_amount_cents,
              address, contact, contact_phone, biz_owner, customer_code, remark,
              status, created_at, updated_at,
              contract_no, payment_terms, invest_ratio, grid_date, salesperson,
              build_team, archive_contract, archive_acceptance, archive_invoice)
         VALUES (?1, ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17,
                 'active', ?18, ?18, ?19, ?20, ?21, ?22, ?23, ?24, ?25, ?26, ?27)",
        params![
            code,
            name,
            type_code,
            year,
            parent,
            parse_optional(&input.legacy_kis_code),
            input.capacity_kw,
            input.component_spec.trim(),
            // 新建：没传就按「无储能」
            if input.has_storage.unwrap_or(false) {
                1i64
            } else {
                0i64
            },
            sign_date,
            input.contract_amount_cents,
            input.address.trim(),
            input.contact.trim(),
            input.contact_phone.trim(),
            input.biz_owner.trim(),
            customer.unwrap_or(""),
            input.remark.trim(),
            now,
            p4.contract_no,
            p4.payment_terms,
            p4.invest_ratio,
            p4.grid_date,
            p4.salesperson,
            p4.build_team,
            p4.archive_contract,
            p4.archive_acceptance,
            p4.archive_invoice
        ],
    )?;
    get_project(conn, &code)
}

/// 改项目主数据（按 `code` 或 `id` 定位）。
///
/// **更新语义：填入即覆盖，不填即保留旧值。** 文本列 `Some("")` 表示**清空**，
/// `None` 表示不动；数值/日期/归档同上。这样界面只提交用户动过的字段也不会把别的列冲掉
/// （P4 拍板：九列都可读可写，但清空必须显式表达，不能靠 `None` 猜）。
///
/// `code`/`type`/`year` 不在这里改：编码是取号结果，改类型等于换身份，
/// 要改请新建项目（方案 §1.2 的取号规则不允许原地改码）。
pub fn update_project(conn: &Connection, code: &str, input: &ProjectInput) -> Result<Project> {
    let old = get_project(conn, code)?;
    let key = old.id.as_str();

    // 只允许改「描述性」字段；name 可改（用户改过的名称不会被种子覆盖，见 seed_defaults）。
    let name = {
        let trimmed = input.name.trim();
        if trimmed.is_empty() {
            old.name.clone()
        } else {
            trimmed.to_string()
        }
    };
    if let Some(capacity) = input.capacity_kw {
        if !capacity.is_finite() || capacity < 0.0 {
            return Err(CoreError::Invalid(format!("容量 {capacity} 必须是非负数")));
        }
    }
    let customer = match input.customer_code.trim() {
        "" => old.customer_code.clone(),
        v => v.to_string(),
    };
    if !customer.is_empty() && !crate::services::parties::exists(conn, &customer)? {
        return Err(CoreError::Invalid(format!("往来对象「{customer}」不存在")));
    }
    let parent = match parse_optional(&input.parent_code) {
        None => old.parent_code.clone(),
        Some(p) => {
            if !exists(conn, p)? {
                return Err(CoreError::Invalid(format!("父项目「{p}」不存在")));
            }
            Some(p.to_string())
        }
    };
    // 老文本列（`String`，serde 分不清「没传」与「传了空串」）：空串一律按「不动」处理，
    // 否则界面只改一个字段、其余缺省成 ""，会把地址/联系人/备注整体清空。
    let text_keep = |new: &str, old_value: &str| -> String {
        let trimmed = new.trim();
        if trimmed.is_empty() {
            old_value.to_string()
        } else {
            trimmed.to_string()
        }
    };
    // P4 新文本列（`Option<String>`）：`None` = 不动，`Some(v)` = 覆盖（`Some("")` 即清空，
    // 这是唯一能清空的入口，故新列不套用「空串即不动」）。
    let text_set = |new: &Option<String>, old_value: &str| -> String {
        match new.as_deref() {
            None => old_value.to_string(),
            Some(v) => v.trim().to_string(),
        }
    };
    let invest_ratio = match input.invest_ratio {
        Some(value) => check_invest_ratio(value)?,
        None => old.invest_ratio,
    };
    let sign_date = parse_optional(&input.sign_date)
        .map(str::to_string)
        .or_else(|| old.sign_date.clone());
    let grid_date = match input.grid_date.as_deref().map(str::trim) {
        None => old.grid_date.clone(),
        Some("") => None,
        Some(text) => Some(check_grid_date(text)?),
    };
    let flag = |label: &str, new: Option<i64>, old_value: i64| -> Result<i64> {
        match new {
            Some(v) => check_archive_flag(label, v),
            None => Ok(old_value),
        }
    };
    conn.execute(
        "UPDATE projects
            SET name=?2, capacity_kw=?3, component_spec=?4, has_storage=?5, sign_date=?6,
                complete_date=?7, contract_amount_cents=?8, address=?9, contact=?10,
                contact_phone=?11, biz_owner=?12, customer_code=?13, parent_code=?14,
                legacy_kis_code=?15, remark=?16, updated_at=?17,
                contract_no=?18, payment_terms=?19, invest_ratio=?20, grid_date=?21,
                salesperson=?22, build_team=?23, archive_contract=?24,
                archive_acceptance=?25, archive_invoice=?26
          WHERE id=?1",
        params![
            key,
            name,
            input.capacity_kw.or(old.capacity_kw),
            text_keep(&input.component_spec, &old.component_spec),
            // 部分更新：没传就不动（旧值可能是 1），别让缺省值把标记清零
            match input.has_storage {
                Some(true) => 1i64,
                Some(false) => 0i64,
                None => {
                    if old.has_storage {
                        1
                    } else {
                        0
                    }
                }
            },
            sign_date.or_else(|| old.sign_date.clone()),
            // 完成日期不属 P4 入参（台账没有对应列），保持旧值不动。
            old.complete_date.clone(),
            input.contract_amount_cents.or(old.contract_amount_cents),
            text_keep(&input.address, &old.address),
            text_keep(&input.contact, &old.contact),
            text_keep(&input.contact_phone, &old.contact_phone),
            text_keep(&input.biz_owner, &old.biz_owner),
            customer,
            parent,
            match parse_optional(&input.legacy_kis_code) {
                Some(v) => Some(v.to_string()),
                None => old.legacy_kis_code.clone(),
            },
            text_keep(&input.remark, &old.remark),
            now(),
            text_set(&input.contract_no, &old.contract_no),
            text_set(&input.payment_terms, &old.payment_terms),
            invest_ratio,
            grid_date,
            text_set(&input.salesperson, &old.salesperson),
            text_set(&input.build_team, &old.build_team),
            flag("合同归档标记", input.archive_contract, old.archive_contract)?,
            flag(
                "验收单归档标记",
                input.archive_acceptance,
                old.archive_acceptance
            )?,
            flag("发票归档标记", input.archive_invoice, old.archive_invoice)?,
        ],
    )?;
    get_project(conn, key)
}

/// 列出项目（可按类型过滤；默认不含停用）。
pub fn list_projects(
    conn: &Connection,
    type_code: Option<&str>,
    include_inactive: bool,
) -> Result<Vec<Project>> {
    let type_code = match type_code {
        Some(t) if !t.trim().is_empty() => Some(require_type(t)?),
        _ => None,
    };
    let sql = format!(
        "SELECT {SELECT_COLUMNS} FROM projects
         WHERE (?1 IS NULL OR type = ?1)
           AND (?2 = 1 OR status = 'active')
         ORDER BY type, year, code, name"
    );
    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt.query_map(
        params![type_code, if include_inactive { 1 } else { 0 }],
        row_to_project,
    )?;
    Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
}

/// 按编码（或 id）取一条项目。
pub fn get_project(conn: &Connection, code: &str) -> Result<Project> {
    let sql = format!("SELECT {SELECT_COLUMNS} FROM projects WHERE code = ?1 OR id = ?1");
    conn.query_row(&sql, params![code.trim()], row_to_project)
        .optional()?
        .ok_or_else(|| CoreError::NotFound(format!("项目「{code}」")))
}

/// 编码是否存在（单据引用主数据时由服务层校验，不建外键）。
pub fn exists(conn: &Connection, code: &str) -> Result<bool> {
    let n: i64 = conn.query_row(
        "SELECT COUNT(*) FROM projects WHERE code = ?1",
        params![code.trim()],
        |r| r.get(0),
    )?;
    Ok(n > 0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    #[test]
    fn seed_codes_are_well_formed_and_unique() {
        assert_eq!(SEED_PROJECTS.len(), 63, "附录 B 应为 63 条");
        let mut codes = std::collections::HashSet::new();
        for seed in SEED_PROJECTS {
            assert!(codes.insert(seed.code), "编码重复：{}", seed.code);
            assert!(
                split_code(seed.code).is_some(),
                "编码格式不合法：{}",
                seed.code
            );
        }
    }

    #[test]
    fn seed_type_distribution_matches_plan() {
        let mut dist: HashMap<&str, usize> = HashMap::new();
        for seed in SEED_PROJECTS {
            let (type_code, _) = split_code(seed.code).unwrap();
            *dist.entry(type_code).or_default() += 1;
        }
        // 附录 B 逐行：GY 45 = 2024:3 + 2025:5 + 2026:37（§1.2 分布表写 37，与附录冲突，以附录为准）
        assert_eq!(dist.get("GY"), Some(&45));
        assert_eq!(dist.get("ZC"), Some(&11));
        assert_eq!(dist.get("CQ"), Some(&1));
        assert_eq!(dist.get("DQ"), Some(&1));
        assert_eq!(dist.get("DL"), Some(&2));
        assert_eq!(dist.get("HZ"), Some(&2));
        assert_eq!(dist.get("XM"), Some(&1));
    }

    #[test]
    fn split_code_rejects_malformed() {
        assert_eq!(split_code("GY-2026-001"), Some(("GY", 2026)));
        assert_eq!(split_code("GY-2026-01"), None);
        assert_eq!(split_code("XX-2026-001"), None);
        assert_eq!(split_code("GY-26-001"), None);
        assert_eq!(split_code("GY-2026-001-01"), None);
    }
}

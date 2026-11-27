//! OCR 二次校验（P4-3，挂账 #91）：金额大小写互校、主数据存在性、同类先例区间。
//!
//! 三条口径（2026-11-26 用户拍板，本层不得另立一套）：
//! - **金额大小写互校**：OCR 小写金额与大写金额文本互证，不一致**标出来**（报出两个数）；
//! - **主数据存在性**：识别出的往来 / 项目名称在 `parties` / `projects` 找不到 → 标黄提示，
//!   **不阻断**；
//! - **同类先例弱校验**：同 `party_code` + 同 `biz_type` 的**全部历史**单据金额区间，
//!   **至少 3 笔**才比；不足 3 笔返回「样本不足，不比较」，而不是「通过」。
//!
//! 本模块是**纯读**的：只有 SELECT，不写库、不改单据状态、不动 OCR 结果。
//! 与 `ocr_validate::validate_amount_uppercase` 的区别：那是抽取期的**破坏性后验**
//! （不一致就清空金额、降置信），这里只出结论给界面标黄，**不碰字段**。
//! 金额一律整数分，区间比较也按分，不出现浮点比较。
//!
//! 三态是刻意的：`Pass`（验过、没问题）/ `Warn`（有问题，提示）/
//! `Unknown`（材料不足，无法判断）——界面必须能把「无法判断」和「通过」分开，
//! 否则用户会把「没查到」当成「没问题」。

use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};

use crate::services::ocr_fields::parse_uppercase_amount;
use crate::Result;

/// 先例弱校验的最小样本数：少于 3 笔不比（口径 ③）。
pub const PRECEDENT_MIN_SAMPLES: i64 = 3;

/// 可剥的标签前缀（OCR 常把标签和名字粘在一起，如「收款方：安国市津桓商贸」）。
///
/// 保守口径：**只认冒号结尾的标签**、**只剥一层**、剥完再 trim；
/// 不做包含匹配、不做模糊、不做同音——宁可判「不在主数据里」也不误配。
const PREFIX_LABELS: [&str; 4] = ["收款方", "付款方", "对方", "户名"];

/// 三项校验的统一三态。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CheckState {
    /// 验过、没问题
    Pass,
    /// 有问题：给界面标黄，但不阻断
    Warn,
    /// 材料不足，无法判断（**不等于**通过）
    Unknown,
}

impl CheckState {
    pub fn code(self) -> &'static str {
        match self {
            CheckState::Pass => "pass",
            CheckState::Warn => "warn",
            CheckState::Unknown => "unknown",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            CheckState::Pass => "通过",
            CheckState::Warn => "提示",
            CheckState::Unknown => "无法判断",
        }
    }
}

/// 名称匹配结果（往来 / 项目共用）。
///
/// `warn` 时带 `attempted_name`（原始文本）与 `stripped_name`（剥前缀后），
/// 点开黄条能看出「拿什么去比的、比到了谁」——前缀规则要不要加宽，靠这个判断。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NameCheck {
    pub state: CheckState,
    /// 实际拿去做匹配的名称（已 trim；剥过前缀时为剥离后的名字）
    pub input: String,
    /// 原始文本（未剥前缀）
    pub attempted_name: Option<String>,
    /// 剥掉一层前缀后的名字（没剥过则为 None）
    pub stripped_name: Option<String>,
    /// 命中时：`parties.name` / `parties.short_name` / `projects.name` 的实际值
    pub matched_name: Option<String>,
    /// 命中方式：`code` / `name` / `short_name`
    pub matched_by: Option<String>,
    pub message: String,
}

impl NameCheck {
    fn unknown(input: impl Into<String>, message: impl Into<String>) -> Self {
        NameCheck {
            state: CheckState::Unknown,
            input: input.into(),
            attempted_name: None,
            stripped_name: None,
            matched_name: None,
            matched_by: None,
            message: message.into(),
        }
    }
}

/// 金额大小写互校结论。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AmountCaseCheck {
    pub state: CheckState,
    /// OCR 小写金额（分）
    pub amount_cents: Option<i64>,
    /// 大写金额解析结果（分）
    pub uppercase_cents: Option<i64>,
    pub message: String,
}

/// 主数据存在性结论（往来 + 项目各一份）。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MasterDataCheck {
    pub state: CheckState,
    pub party: NameCheck,
    pub project: NameCheck,
    pub message: String,
}

/// 同类先例弱校验结论。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PrecedentCheck {
    pub state: CheckState,
    pub party_code: String,
    pub biz_type: String,
    /// 待比较的金额（分）
    pub amount_cents: i64,
    /// 命中样本数（同往来 + 同业务类型的历史单据）
    pub sample_size: i64,
    /// 历史区间下界（分），闭区间
    pub min_cents: Option<i64>,
    /// 历史区间上界（分），闭区间
    pub max_cents: Option<i64>,
    pub message: String,
}

/// 校验入参：既要 OCR 侧材料（文本 + 名称），也要单据侧字段（码 + 业务类型）。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct OcrCheckInput {
    /// OCR 小写金额（分；None = 未识别）
    pub amount_cents: Option<i64>,
    /// OCR 全文（大写金额从里面解析）
    pub text: String,
    /// OCR 识别出的往来对象名称
    pub counterparty: String,
    /// OCR 识别出的项目名称
    pub project_name: String,
    /// 单据侧往来码（先例统计用；为空则先例返回 Unknown）
    pub party_code: String,
    /// 单据侧项目码
    pub project_code: String,
    /// 单据侧业务类型（先例统计的分组维度）
    pub biz_type: String,
}

/// 三类校验的汇总报告。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OcrCheckReport {
    pub amount_case: AmountCaseCheck,
    pub master_data: MasterDataCheck,
    pub precedent: PrecedentCheck,
}

impl OcrCheckReport {
    /// 是否有需要标黄的项（`Unknown` 不标黄：那是「没材料」，不是「有问题」）。
    pub fn has_warnings(&self) -> bool {
        self.amount_case.state == CheckState::Warn
            || self.master_data.state == CheckState::Warn
            || self.precedent.state == CheckState::Warn
    }
}

/// 金额大小写互校（不一致时把两个数都报出来）。
pub fn check_amount_case(amount_cents: Option<i64>, text: &str) -> AmountCaseCheck {
    let text = text.trim();
    if text.is_empty() {
        return AmountCaseCheck {
            state: CheckState::Unknown,
            amount_cents,
            uppercase_cents: None,
            message: "没有 OCR 文本，无法比对大写金额".into(),
        };
    }
    let uppercase_cents = parse_uppercase_amount(text);
    let Some(upper) = uppercase_cents else {
        return AmountCaseCheck {
            state: CheckState::Unknown,
            amount_cents,
            uppercase_cents: None,
            message: "文本里没有可解析的大写金额，无法互校".into(),
        };
    };
    let Some(amount) = amount_cents else {
        return AmountCaseCheck {
            state: CheckState::Unknown,
            amount_cents: None,
            uppercase_cents: Some(upper),
            message: format!("小写金额未识别；大写为 {} 元", yuan(upper)),
        };
    };
    if amount <= 0 {
        return AmountCaseCheck {
            state: CheckState::Unknown,
            amount_cents: Some(amount),
            uppercase_cents: Some(upper),
            message: format!("小写金额 {} 分不是正数，不参与互校", amount),
        };
    }
    if amount == upper {
        return AmountCaseCheck {
            state: CheckState::Pass,
            amount_cents: Some(amount),
            uppercase_cents: Some(upper),
            message: format!("大小写一致：{} 元", yuan(amount)),
        };
    }
    AmountCaseCheck {
        state: CheckState::Warn,
        amount_cents: Some(amount),
        uppercase_cents: Some(upper),
        message: format!(
            "大小写不一致：小写 {} 元，大写 {} 元（差 {} 元），请核对",
            yuan(amount),
            yuan(upper),
            yuan((amount - upper).abs())
        ),
    }
}

/// 主数据存在性：往来 + 项目，找不到只提示不阻断。
pub fn check_master_data(
    conn: &Connection,
    party_code: &str,
    counterparty: &str,
    project_code: &str,
    project_name: &str,
) -> Result<MasterDataCheck> {
    let party = check_party(conn, party_code, counterparty)?;
    let project = check_project(conn, project_code, project_name)?;
    let state = match (party.state, project.state) {
        (CheckState::Warn, _) | (_, CheckState::Warn) => CheckState::Warn,
        (CheckState::Pass, _) | (_, CheckState::Pass) => CheckState::Pass,
        _ => CheckState::Unknown,
    };
    let message = match state {
        CheckState::Warn => format!("{}；{}", party.message, project.message),
        _ => "主数据均能对上".to_string(),
    };
    Ok(MasterDataCheck {
        state,
        party,
        project,
        message,
    })
}

fn check_party(conn: &Connection, party_code: &str, counterparty: &str) -> Result<NameCheck> {
    let code = party_code.trim();
    if !code.is_empty() {
        let hit: Option<(String, String)> = conn
            .query_row(
                "SELECT code, name FROM parties WHERE code = ?1",
                params![code],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        if let Some((code, name)) = hit {
            return Ok(NameCheck {
                state: CheckState::Pass,
                input: code.clone(),
                attempted_name: None,
                stripped_name: None,
                matched_name: Some(name.clone()),
                matched_by: Some("code".into()),
                message: format!("往来码 {code} 命中「{name}」"),
            });
        }
        return Ok(NameCheck {
            state: CheckState::Warn,
            input: code.to_string(),
            attempted_name: Some(code.to_string()),
            stripped_name: None,
            matched_name: None,
            matched_by: None,
            message: format!("往来码「{code}」不在主数据里，请先建档或改选"),
        });
    }
    let raw = counterparty.trim();
    if raw.is_empty() {
        return Ok(NameCheck::unknown("", "未识别往来对象名称，无法校验"));
    }
    match_party_name(conn, raw)
}

fn check_project(conn: &Connection, project_code: &str, project_name: &str) -> Result<NameCheck> {
    let code = project_code.trim();
    if !code.is_empty() {
        let hit: Option<(String, String)> = conn
            .query_row(
                "SELECT code, name FROM projects WHERE code = ?1",
                params![code],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        if let Some((code, name)) = hit {
            return Ok(NameCheck {
                state: CheckState::Pass,
                input: code.clone(),
                attempted_name: None,
                stripped_name: None,
                matched_name: Some(name.clone()),
                matched_by: Some("code".into()),
                message: format!("项目码 {code} 命中「{name}」"),
            });
        }
        return Ok(NameCheck {
            state: CheckState::Warn,
            input: code.to_string(),
            attempted_name: Some(code.to_string()),
            stripped_name: None,
            matched_name: None,
            matched_by: None,
            message: format!("项目码「{code}」不在主数据里，请先建档或改选"),
        });
    }
    let raw = project_name.trim();
    if raw.is_empty() {
        return Ok(NameCheck::unknown("", "未识别项目名称，无法校验"));
    }
    match_project_name(conn, raw)
}

/// 剥一层标签前缀：仅当形如「标签：名字」/「标签:名字」时剥掉标签与冒号。
fn strip_one_prefix(raw: &str) -> Option<String> {
    let (label, rest) = raw.split_once('：').or_else(|| raw.split_once(':'))?;
    let label = label.trim();
    if !PREFIX_LABELS.contains(&label) {
        return None;
    }
    let rest = rest.trim();
    if rest.is_empty() {
        return None;
    }
    Some(rest.to_string())
}

/// 往来按名称匹配：精确（含 `short_name`），失败再剥一层前缀重试一次。
fn match_party_name(conn: &Connection, raw: &str) -> Result<NameCheck> {
    if let Some(hit) = find_party_by_name(conn, raw)? {
        return Ok(hit);
    }
    let Some(stripped) = strip_one_prefix(raw) else {
        return Ok(NameCheck {
            state: CheckState::Warn,
            input: raw.to_string(),
            attempted_name: Some(raw.to_string()),
            stripped_name: None,
            matched_name: None,
            matched_by: None,
            message: format!("往来「{raw}」不在主数据里，请先建档或改选"),
        });
    };
    if let Some(mut hit) = find_party_by_name(conn, &stripped)? {
        hit.attempted_name = Some(raw.to_string());
        hit.stripped_name = Some(stripped.clone());
        hit.message = format!("{}（已剥前缀，原识别为「{raw}」）", hit.message);
        return Ok(hit);
    }
    Ok(NameCheck {
        state: CheckState::Warn,
        input: stripped.clone(),
        attempted_name: Some(raw.to_string()),
        stripped_name: Some(stripped.clone()),
        matched_name: None,
        matched_by: None,
        message: format!(
            "往来「{raw}」不在主数据里（剥掉前缀后试了「{stripped}」也没命中），请先建档或改选"
        ),
    })
}

fn find_party_by_name(conn: &Connection, name: &str) -> Result<Option<NameCheck>> {
    let hit: Option<(String, String, String)> = conn
        .query_row(
            "SELECT code, name, short_name FROM parties \
              WHERE status = 'active' AND (trim(name) = ?1 OR (short_name <> '' AND trim(short_name) = ?1)) \
              ORDER BY CASE WHEN trim(name) = ?1 THEN 0 ELSE 1 END, code LIMIT 1",
            params![name],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()?;
    Ok(hit.map(|(code, party_name, short_name)| {
        let by_name = party_name.trim() == name;
        NameCheck {
            state: CheckState::Pass,
            input: name.to_string(),
            attempted_name: None,
            stripped_name: None,
            matched_name: Some(if by_name {
                party_name.clone()
            } else {
                short_name.clone()
            }),
            matched_by: Some(if by_name { "name" } else { "short_name" }.into()),
            message: format!("往来「{name}」命中 {code}「{party_name}」"),
        }
    }))
}

fn match_project_name(conn: &Connection, raw: &str) -> Result<NameCheck> {
    if let Some(hit) = find_project_by_name(conn, raw)? {
        return Ok(hit);
    }
    let Some(stripped) = strip_one_prefix(raw) else {
        return Ok(NameCheck {
            state: CheckState::Warn,
            input: raw.to_string(),
            attempted_name: Some(raw.to_string()),
            stripped_name: None,
            matched_name: None,
            matched_by: None,
            message: format!("项目「{raw}」不在主数据里，请先建档或改选"),
        });
    };
    if let Some(mut hit) = find_project_by_name(conn, &stripped)? {
        hit.attempted_name = Some(raw.to_string());
        hit.stripped_name = Some(stripped.clone());
        hit.message = format!("{}（已剥前缀，原识别为「{raw}」）", hit.message);
        return Ok(hit);
    }
    Ok(NameCheck {
        state: CheckState::Warn,
        input: stripped.clone(),
        attempted_name: Some(raw.to_string()),
        stripped_name: Some(stripped.clone()),
        matched_name: None,
        matched_by: None,
        message: format!(
            "项目「{raw}」不在主数据里（剥掉前缀后试了「{stripped}」也没命中），请先建档或改选"
        ),
    })
}

fn find_project_by_name(conn: &Connection, name: &str) -> Result<Option<NameCheck>> {
    let hit: Option<(String, String)> = conn
        .query_row(
            "SELECT code, name FROM projects \
              WHERE status = 'active' AND trim(name) = ?1 \
              ORDER BY code LIMIT 1",
            params![name],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
    Ok(hit.map(|(code, name_hit)| NameCheck {
        state: CheckState::Pass,
        input: name.to_string(),
        attempted_name: None,
        stripped_name: None,
        matched_name: Some(name_hit.clone()),
        matched_by: Some("name".into()),
        message: format!("项目「{name}」命中 {code}「{name_hit}」"),
    }))
}

/// 同类先例弱校验：同 `party_code` + 同 `biz_type`、**全部历史**、闭区间。
///
/// 库存单据（`direction = 'stock'`）**同等计入**：用户 2026-11-27 拍板，同一往来、同一
/// `biz_type` 下的库存单据也是这个客户在这类业务上的历史金额，排除它们会让「样本不足」
/// 偏多、区间偏窄。库存的 5 个子类型（领用出库/采购入库/退货入库/盘亏/盘盈）不再细分，
/// 一律按 `biz_type` 归组；`biz_type` 不同仍然不混算（口径未变）。
pub fn check_precedent(
    conn: &Connection,
    party_code: &str,
    biz_type: &str,
    amount_cents: i64,
) -> Result<PrecedentCheck> {
    let party_code = party_code.trim();
    let biz_type = biz_type.trim();
    if party_code.is_empty() || biz_type.is_empty() {
        return Ok(PrecedentCheck {
            state: CheckState::Unknown,
            party_code: party_code.to_string(),
            biz_type: biz_type.to_string(),
            amount_cents,
            sample_size: 0,
            min_cents: None,
            max_cents: None,
            message: "缺少往来码或业务类型，无法取先例".into(),
        });
    }
    let (sample_size, min_cents, max_cents): (i64, Option<i64>, Option<i64>) = conn.query_row(
        "SELECT COUNT(*), MIN(amount_cents), MAX(amount_cents) FROM documents \
          WHERE party_code = ?1 AND biz_type = ?2",
        params![party_code, biz_type],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
    )?;
    if sample_size < PRECEDENT_MIN_SAMPLES {
        return Ok(PrecedentCheck {
            state: CheckState::Unknown,
            party_code: party_code.to_string(),
            biz_type: biz_type.to_string(),
            amount_cents,
            sample_size,
            min_cents,
            max_cents,
            message: format!(
                "样本不足（{sample_size} 笔，需 ≥ {PRECEDENT_MIN_SAMPLES} 笔），不比较"
            ),
        });
    }
    let (Some(lo), Some(hi)) = (min_cents, max_cents) else {
        return Ok(PrecedentCheck {
            state: CheckState::Unknown,
            party_code: party_code.to_string(),
            biz_type: biz_type.to_string(),
            amount_cents,
            sample_size,
            min_cents,
            max_cents,
            message: "先例金额不可用，不比较".into(),
        });
    };
    if (lo..=hi).contains(&amount_cents) {
        return Ok(PrecedentCheck {
            state: CheckState::Pass,
            party_code: party_code.to_string(),
            biz_type: biz_type.to_string(),
            amount_cents,
            sample_size,
            min_cents,
            max_cents,
            message: format!(
                "在历史区间内：{} 元，区间 {}–{} 元（{sample_size} 笔）",
                yuan(amount_cents),
                yuan(lo),
                yuan(hi)
            ),
        });
    }
    Ok(PrecedentCheck {
        state: CheckState::Warn,
        party_code: party_code.to_string(),
        biz_type: biz_type.to_string(),
        amount_cents,
        sample_size,
        min_cents,
        max_cents,
        message: format!(
            "偏离历史区间：本次 {} 元，历史 {}–{} 元（{sample_size} 笔），请确认",
            yuan(amount_cents),
            yuan(lo),
            yuan(hi)
        ),
    })
}

/// 三类一次跑完。**任何一类都不阻断**：只有 SQL 出错才返回 `Err`。
pub fn check(conn: &Connection, input: &OcrCheckInput) -> Result<OcrCheckReport> {
    Ok(OcrCheckReport {
        amount_case: check_amount_case(input.amount_cents, &input.text),
        master_data: check_master_data(
            conn,
            &input.party_code,
            &input.counterparty,
            &input.project_code,
            &input.project_name,
        )?,
        precedent: check_precedent(
            conn,
            &input.party_code,
            &input.biz_type,
            input.amount_cents.unwrap_or(0),
        )?,
    })
}

/// 分 → 「1234.56」（与单据/核销模块同一写法，避免界面两处口径）。
fn yuan(cents: i64) -> String {
    format!("{}.{:02}", cents / 100, (cents % 100).abs())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prefix_is_stripped_only_once_and_only_for_known_labels() {
        assert_eq!(
            strip_one_prefix("收款方：安国市津桓商贸").as_deref(),
            Some("安国市津桓商贸")
        );
        assert_eq!(
            strip_one_prefix("付款方: 某供应商").as_deref(),
            Some("某供应商")
        );
        // 不认识的标签不剥（避免把名字本身当标签）
        assert_eq!(strip_one_prefix("安国市：津桓商贸"), None);
        // 只剥一层：剩下的标签留在名字里，宁可判「不在主数据」
        assert_eq!(
            strip_one_prefix("对方：收款方：某某"),
            Some("收款方：某某".to_string())
        );
    }

    #[test]
    fn amount_case_reports_both_numbers_when_mismatched() {
        let text = "价税合计（大写）：壹仟贰佰元整";
        let r = check_amount_case(Some(120_000), text);
        assert_eq!(r.state, CheckState::Pass);
        let r = check_amount_case(Some(12_000), text);
        assert_eq!(r.state, CheckState::Warn);
        assert!(r.message.contains("120.00"), "{}", r.message);
        assert!(r.message.contains("1200.00"), "{}", r.message);
    }
}

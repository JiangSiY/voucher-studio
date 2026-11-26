//! OCR 字段抽取与自动填单（一图一凭证需求的核心增值能力）
//!
//! 识别文本 → 保守抽取 日期 / 金额 / 对方账户 → 回填凭证空字段 → 附件语义化重命名。
//! 抽取原则：宁可留空也不填错——多义场景（多个无标签金额）直接放弃。
//!
//! v0.20 自动填写门控（宁空勿错落地，`should_autofill`）：
//! - **只自动填 日期 / 金额 / 对方账户 三个字段**，摘要永远人工填写
//! - 金额：只要抽出就填——低档「唯一兜底」经 2026-09 基准实测 ≈98% 正确（多为转账截图），
//!   用户 2026-10-09 拍板放开
//! - 日期 / 对方：Medium 及以上填，Low 不填（留识别结果卡人工确认）

use std::path::Path;

use rusqlite::params;

use crate::db::repos::{attachment_repo, period_repo, snapshot_repo, voucher_repo};
use crate::models::{Attachment, VoucherUpdate};
use crate::services::{naming, voucher_mgr};
use crate::{CoreContext, Result};

/// 填单模式
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FillMode {
    /// 刚导入新凭证：OCR 先于用户编辑，按置信度门控填 日期/金额/对方账户
    Import,
    /// 事后识别/重识别：只填仍为空的字段，绝不覆盖用户已录入内容（日期不动）
    Manual,
}

/// 金额提取来源（供前端展示置信度）
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "lowercase")]
pub enum AmountSource {
    /// 命中「价税合计/合计」等标签——高置信
    Labeled,
    /// 全文唯一金额兜底——低置信（无标签，仅凭唯一性）
    UniqueOnly,
}

/// 字段置信度（v5 版面分析引入；前端可按级别提示用户复核）
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Confidence {
    /// 几何 KV 配对 / 标签命中 + 版面佐证 / 大小写金额互验一致
    High,
    /// 纯文本标签命中（无几何佐证）/ 唯一日期
    Medium,
    /// 启发式兜底（首行店名 / 全文唯一金额）
    Low,
}

/// 各字段置信度（None = 字段未抽出）
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FieldConfidence {
    pub date: Option<Confidence>,
    pub amount: Option<Confidence>,
    pub counterparty: Option<Confidence>,
    pub merchant: Option<Confidence>,
}

/// 机器可读的字段警示（不阻断填单，供结果卡/调用方提示用户确认）
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FieldWarning {
    /// 出问题的字段名（目前只有 `date`）
    pub field: String,
    /// 稳定代码，前端按 code 决定提示样式
    pub code: String,
    /// 中文提示
    pub message: String,
}

/// 期间已锁的稳定 warning code
pub const WARNING_PERIOD_LOCKED: &str = "period_locked";

/// 从 OCR 文本中抽取的结构化字段
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ExtractedFields {
    /// YYYY-MM-DD
    pub date: Option<String>,
    pub amount_cents: Option<i64>,
    pub counterparty: Option<String>,
    /// 商家/销售方（发票「销售方」、小票顶部商家行）
    pub merchant: Option<String>,
    /// 金额提取来源：标签命中（可信）还是全文唯一兜底（低置信）
    pub amount_source: Option<AmountSource>,
    /// 字段级置信度（纯文本路径按来源标档；版面路径由几何佐证改写，
    /// 两路径都会经 ocr_validate 升降级——自动填单按此门控）
    pub confidence: FieldConfidence,
    /// 本条要素由哪个引擎认出（`deepseek` / `cloud` / `local`）。
    /// 只有预览接口（`query::ocr_preview`）填它——结果卡要告诉用户「这次是谁认的」；
    /// 回填路径不需要（引擎已记在 `ocr_cache.engine`）。
    pub engine: Option<String>,
    /// 疑似「流水 / 明细列表页」：一张图里排着多笔交易，任何单一金额/对方都只是其中一行，
    /// 因此金额与对方被刻意留空、日期降为低置信（`should_autofill` 不会写），由用户自己判断。
    pub statement_list: bool,
    /// 不阻断填单的机器可读警示（如 `date` 落在已锁期间）。
    /// 默认空；只有预览/填单入口在拿到 `ctx` 后追加。
    pub warnings: Vec<FieldWarning>,
}

/// 日期若落在已锁期间，追加 `date/period_locked` 警示；只读，不改日期。
///
/// 口径（2026-11-25 用户拍板「C 折中」）：OCR 自动填单照填，但必须让调用方/结果卡
/// 看到「期间已锁，请确认」；`period::ensure_dates_open` 仍只拦人工写入口。
pub fn annotate_period_lock_conn(
    conn: &rusqlite::Connection,
    fields: &mut ExtractedFields,
) -> Result<()> {
    let Some(date) = fields.date.as_deref() else {
        return Ok(());
    };
    let Some(period) = crate::services::period::period_of(date) else {
        return Ok(());
    };
    if !period_repo::is_locked(conn, &period)? {
        return Ok(());
    }
    if fields
        .warnings
        .iter()
        .any(|w| w.field == "date" && w.code == WARNING_PERIOD_LOCKED)
    {
        return Ok(());
    }
    fields.warnings.push(FieldWarning {
        field: "date".to_string(),
        code: WARNING_PERIOD_LOCKED.to_string(),
        message: "期间已锁，请确认".to_string(),
    });
    Ok(())
}

/// [`annotate_period_lock_conn`] 的 `CoreContext` 版本（自行取短锁）。
pub fn annotate_period_lock(ctx: &CoreContext, fields: &mut ExtractedFields) -> Result<()> {
    ctx.db
        .with_conn(|conn| annotate_period_lock_conn(conn, fields))
}

/// 只读派生：给定凭证日期，返回「落在已锁期间」的警示列表（挂账 #92）。
///
/// 与预览路、自动填单路用的是**同一个判定函数** [`annotate_period_lock_conn`]，
/// 所以 `code`（`period_locked`）与文案天然一致，不存在第二份判断。
/// 只读：不写库、不改日期与金额；凭证详情每次读取时现算，改锁期间后无需回填。
pub fn period_lock_warnings_conn(
    conn: &rusqlite::Connection,
    date: Option<&str>,
) -> Result<Vec<FieldWarning>> {
    let mut fields = ExtractedFields {
        date: date.map(str::to_string),
        ..Default::default()
    };
    annotate_period_lock_conn(conn, &mut fields)?;
    Ok(fields.warnings)
}

/// 只读判定：这张凭证的日期，**是不是 OCR 真的填过**（t63 收窄）。
///
/// 判定口径（拿什么和什么比，别改代码不改这句）：
/// `snapshots` 里 `reason='ocr_fill'` 的快照，其 `payload` 是**填单前**状态，
/// 所以「这次 OCR 是否改了日期」＝
/// **该快照 payload 的 `voucherDate` ≠ 其后状态的 `voucherDate`**；
/// 「其后状态」＝下一条快照（任意 reason）的 payload，若没有下一条则取当前 `vouchers.voucher_date`。
///
/// 依赖每次编辑都写快照（`voucher_mgr` 的 update / status / renumber / batch_*、
/// `export`、`ingestion::replace_image`、本文件的 `apply_fields`）。
/// **若将来给 snapshots 加清理/保留逻辑，本判据需同步退化**；退化方向固定为
/// 「判不出来 ⇒ 不提示」（宁漏不误报）——历史手录单日期恒非空、`FillMode::Manual`
/// 又只在日期为空时才填，按日期派生会给每张历史凭证挂一条无意义警示。
///
/// 为什么必须是这个口径：凭证没有 `source` / `created_by` 这类来源列，
/// 附件上的 `ocr_status` 只能证明「跑过识别」（手录单后来补传图也会 done），
/// 只有 OCR 填单写的那条 `ocr_fill` 快照能证明「这次写库是 OCR 干的」。
///
/// 只读：不写库、不加列、不改日期。
pub fn date_came_from_ocr_conn(
    conn: &rusqlite::Connection,
    voucher_id: i64,
    current_date: &str,
) -> Result<bool> {
    // 升序取全链：只有相邻两条才能构成「填单前 → 填单后」的对照。
    let mut stmt = conn
        .prepare("SELECT payload, reason FROM snapshots WHERE voucher_id = ?1 ORDER BY id ASC")?;
    let mut rows = stmt.query(params![voucher_id])?;
    // (该快照 payload 里的日期, reason)
    let mut chain: Vec<(Option<String>, String)> = Vec::new();
    while let Some(row) = rows.next()? {
        let payload: String = row.get(0)?;
        let reason: String = row.get(1)?;
        let date = serde_json::from_str::<serde_json::Value>(&payload)
            .ok()
            .and_then(|v| {
                v.get("voucherDate")
                    .and_then(|d| d.as_str())
                    .map(str::to_string)
            });
        chain.push((date, reason));
    }

    for (i, (before, reason)) in chain.iter().enumerate() {
        if reason != "ocr_fill" {
            continue;
        }
        let after = match chain.get(i + 1) {
            Some((date, _)) => date.as_deref(),
            None => Some(current_date),
        };
        // 两侧日期都读到才比较；读不到（老数据/JSON 异常）按「判不出来」跳过。
        let (Some(before), Some(after)) = (before.as_deref(), after) else {
            continue;
        };
        if before != after {
            return Ok(true);
        }
    }
    Ok(false)
}

/// 金额标签优先级：靠前的优先命中。注意「价税合计」必须排在「合计」之前——
/// `find("合计")` 会命中「价税合计」内部，若顺序颠倒则更具体的标签永远轮不到。
pub(crate) const AMOUNT_LABELS: [&str; 7] =
    ["价税合计", "合计", "总计", "实付", "实收", "小计", "金额"];
const COUNTERPARTY_LABELS: [&str; 4] = ["收款方", "对方账户", "商户", "收款人"];
const MERCHANT_LABELS: [&str; 4] = ["销售方", "开票方", "销售单位", "商家名称"];

/// 从识别文本抽取字段（保守策略）。
/// 置信度按来源标档：标签命中 Medium、启发式兜底 Low、金额按 amount_source 映射——
/// 版面路径（extract_with_layout）会在几何佐证后整体改写 confidence。
pub fn extract(text: &str) -> ExtractedFields {
    let (amount_cents, amount_source) = extract_amount(text);
    let (merchant, merchant_labeled) = extract_merchant_with_source(text)
        .map(|(m, labeled)| (Some(m), labeled))
        .unwrap_or((None, false));
    let cp_by_label = extract_counterparty(text);
    // 微信/支付宝截图专属模式（标签缺失时的第二顺位；实测截图无「收款方」标签）
    let cp_transfer = extract_transfer_target(text);
    // 对方账户回退：收款场景标签（收款方/商户…）缺失时，商家即实际收款对象——
    // 发票「销售方」与小票顶部店名都满足此语义（购买方是记账人自己，不算对方）
    let counterparty = cp_by_label
        .clone()
        .or(cp_transfer.clone())
        .or_else(|| merchant.clone());
    let date = extract_date(text);

    let mut confidence = FieldConfidence::default();
    if merchant.is_some() {
        confidence.merchant = Some(if merchant_labeled {
            Confidence::Medium
        } else {
            Confidence::Low
        });
    }
    if counterparty.is_some() {
        // 标签命中 Medium；「转给」模式 Medium；商家回退沿用商家档（标签 Medium / 首行启发式 Low）
        confidence.counterparty = Some(if cp_by_label.is_some() || cp_transfer.is_some() {
            Confidence::Medium
        } else {
            confidence.merchant.unwrap_or(Confidence::Low)
        });
    }
    if date.is_some() {
        confidence.date = Some(Confidence::Medium); // 合法日历日期唯一取值
    }
    confidence.amount = amount_source.map(|s| match s {
        AmountSource::Labeled => Confidence::Medium,
        AmountSource::UniqueOnly => Confidence::Low,
    });

    ExtractedFields {
        date,
        amount_cents,
        counterparty,
        merchant,
        amount_source,
        confidence,
        ..Default::default()
    }
}

/// v0.12：抽取 + 后验校验（纯文本路径的出口；版面路径在 extract_with_layout 内调用）。
/// 校验层只改写 confidence / 丢弃超窗日期，抽取逻辑本身不动。
pub fn extract_validated(text: &str) -> ExtractedFields {
    use chrono::Datelike;
    let mut f = extract(text);
    let now_year = chrono::Local::now().date_naive().year();
    crate::services::ocr_validate::apply(text, &mut f, now_year);
    f
}

/// 日期：支持 2026-08-20 / 2026.08.20 / 2026/8/20 / 2026年8月20日，取第一个合法日期
/// （v5：pub(crate) 供 ocr_layout 按行解析候选日期）
pub(crate) fn extract_date(text: &str) -> Option<String> {
    for line in text.lines() {
        let chars: Vec<char> = line.chars().collect();
        let mut i = 0;
        while i + 4 <= chars.len() {
            let y: String = chars[i..i + 4].iter().collect();
            if y.chars().all(|c| c.is_ascii_digit()) {
                let sep = chars.get(i + 4).copied();
                if matches!(sep, Some('-') | Some('.') | Some('/') | Some('年')) {
                    if let Some(d) = parse_date_after(&chars, i, &y) {
                        return Some(d);
                    }
                }
            }
            i += 1;
        }
    }
    None
}

/// 年份起点已知，解析其后的月/日（分隔符混用也容忍，如 2026-8.20）
fn parse_date_after(chars: &[char], i: usize, year: &str) -> Option<String> {
    let mut pos = i + 5; // 跳过 4 位年份 + 1 个分隔符
    let (month, next) = read_number(chars, pos)?;
    if !(1..=12).contains(&month) {
        return None;
    }
    pos = next;
    // 月后的分隔符
    if !matches!(
        chars.get(pos).copied(),
        Some('-') | Some('.') | Some('/') | Some('月')
    ) {
        return None;
    }
    pos += 1;
    let (day, _) = read_number(chars, pos)?;
    if !(1..=31).contains(&day) {
        return None;
    }
    let y: i32 = year.parse().ok()?;
    // 用 chrono 校验真实日历（2 月 30 日等不合法）
    chrono::NaiveDate::from_ymd_opt(y, month as u32, day as u32)
        .map(|d| d.format("%Y-%m-%d").to_string())
}

/// 从 pos 起读一段连续数字（容忍千分位逗号），返回 (数值, 结束位置)
fn read_number(chars: &[char], pos: usize) -> Option<(i64, usize)> {
    let mut i = pos;
    let mut digits = String::new();
    while i < chars.len() {
        let c = chars[i];
        if c.is_ascii_digit() {
            digits.push(c);
            i += 1;
        } else if c == ','
            && !digits.is_empty()
            && chars.get(i + 1).is_some_and(|n| n.is_ascii_digit())
        {
            i += 1; // 千分位
        } else {
            break;
        }
    }
    if digits.is_empty() {
        return None;
    }
    Some((digits.parse().ok()?, i))
}

/// 金额：优先按标签优先级取「标签行内跟随后」的数字；无标签时全文仅一个金额才采用。
/// 返回 (金额分, 来源)；来源供前端区分「标签命中（可信）」与「唯一兜底（低置信）」。
fn extract_amount(text: &str) -> (Option<i64>, Option<AmountSource>) {
    for label in AMOUNT_LABELS {
        for line in text.lines() {
            if let Some(idx) = line.find(label) {
                let rest = &line[idx + label.len()..];
                if let Some(cents) = first_money_in(rest) {
                    return (Some(cents), Some(AmountSource::Labeled));
                }
            }
        }
    }
    // 无标签兜底：全文金额只有一个「取值」才采用。同一取值出现多遍不算歧义
    // （支付成功页 = 大字金额 + 明细行同一数字；2026-10-09 用户实报场景）；
    // 出现多个不同取值则放弃，宁可空着不猜
    let mut all = Vec::new();
    for line in text.lines() {
        all.extend(moneys_in(line));
    }
    if let Some(first) = all.first() {
        if all.iter().all(|v| v == first) {
            return (Some(*first), Some(AmountSource::UniqueOnly));
        }
    }
    (None, None)
}

/// 行内所有金额（元，含小数与千分位；「元」后缀或小数部分均可），单位：分。
/// 纯数字（编号/日期段）不算金额；日期样式的 `2026.08.20` 会被模式排除。
fn moneys_in(line: &str) -> Vec<i64> {
    let chars: Vec<char> = line.chars().collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        if !chars[i].is_ascii_digit() {
            i += 1;
            continue;
        }
        // 整数部分（含千分位分隔：半角/全角逗号、逗号+空格、空格）
        let (int_digits, j) = scan_digits(&chars, i);
        // 小数部分（最多两位才像金额）
        let mut frac_digits = String::new();
        let mut k = j;
        let mut has_decimal = false;
        if chars.get(k) == Some(&'.') && chars.get(k + 1).is_some_and(|c| c.is_ascii_digit()) {
            has_decimal = true;
            k += 1;
            while k < chars.len() && chars[k].is_ascii_digit() {
                frac_digits.push(chars[k]);
                k += 1;
            }
        }
        let has_yuan = matches!(chars.get(k).copied(), Some('元'));
        // 日期/版本样式排除：数字后紧跟 .-/ 再跟数字（如 2026.08.20、1.2.3）
        let date_like = matches!(chars.get(k).copied(), Some('.') | Some('-') | Some('/'))
            && chars.get(k + 1).is_some_and(|c| c.is_ascii_digit());

        if (has_yuan || has_decimal) && !date_like {
            if let Some(cents) = to_cents(&int_digits, &frac_digits) {
                out.push(cents);
            }
            i = k;
        } else {
            i = j.max(i + 1);
        }
    }
    out
}

/// 扫描 pos 起的整数串，识别千分位分隔：半角逗号、全角逗号、逗号+空格、单空格。
/// 仅当模式为「首段 1-3 位 + 分隔符 + 恰好 3 位」的重复时合并（标准千分位分组），
/// 防止把无关的相邻数字误并成一个数。返回 (纯数字串, 结束位置)。
fn scan_digits(chars: &[char], pos: usize) -> (String, usize) {
    let mut i = pos;
    let mut first = String::new();
    while i < chars.len() && chars[i].is_ascii_digit() {
        first.push(chars[i]);
        i += 1;
    }
    // 千分位仅当首段 1-3 位才可能成立
    if !(1..=3).contains(&first.len()) {
        return (first, i);
    }
    let mut digits = first;
    loop {
        let sep_len = match chars.get(i) {
            Some(',') | Some('，') => {
                if chars.get(i + 1) == Some(&' ') {
                    2
                } else {
                    1
                }
            }
            Some(' ') => 1,
            _ => break,
        };
        // 分隔符后必须恰好 3 位数字
        let mut j = i + sep_len;
        let mut group = String::new();
        while j < chars.len() && chars[j].is_ascii_digit() && group.len() < 3 {
            group.push(chars[j]);
            j += 1;
        }
        if group.len() == 3 {
            digits.push_str(&group);
            i = j;
        } else {
            break;
        }
    }
    (digits, i)
}

/// 整数位 + 小数位 → 分；小数超过两位（不像金额）返回 None
fn to_cents(int_digits: &str, frac_digits: &str) -> Option<i64> {
    if int_digits.len() > 12 {
        return None; // 异常大数，不像金额
    }
    let int_part: i64 = int_digits.parse().ok()?;
    let cents = match frac_digits.len() {
        0 => int_part * 100,
        1 => int_part * 100 + frac_digits.parse::<i64>().ok()? * 10,
        2 => int_part * 100 + frac_digits.parse::<i64>().ok()?,
        _ => return None,
    };
    Some(cents)
}

/// 行内第一个金额（分）。pub(crate)：版面路径的金额几何配对用它判候选值
pub(crate) fn first_money_in(s: &str) -> Option<i64> {
    moneys_in(s).into_iter().next()
}

/// 大写金额识别与转换（壹贰叁…元 / 角 / 分），逐行扫描取第一个可解析的。
/// 从行内第一个大写数字起解析（容忍「价税合计（大写）：」等标签前缀）；
/// OCR 错认大写（缺字/错字）时返回 None。pub(crate)：ocr_layout（版面互验）与
/// ocr_validate（纯文本互验）共用同一解析，保证两条路径口径一致。
pub(crate) fn parse_uppercase_amount(text: &str) -> Option<i64> {
    const DIGITS: [(&str, u32); 10] = [
        ("零", 0),
        ("壹", 1),
        ("贰", 2),
        ("叁", 3),
        ("肆", 4),
        ("伍", 5),
        ("陆", 6),
        ("柒", 7),
        ("捌", 8),
        ("玖", 9),
    ];
    const UNITS: [(&str, u64); 4] = [("拾", 10), ("佰", 100), ("仟", 1000), ("万", 10_000)];

    for line in text.lines() {
        let t = line.trim();
        if !t.contains('元') {
            continue; // 候选行必须含「元」
        }
        let chars: Vec<char> = t.chars().collect();
        // 起点：第一个大写数字（跳过行首的标签/括号等杂字）
        let Some(start) = chars
            .iter()
            .position(|c| DIGITS.iter().any(|(d, _)| d.starts_with(*c)))
        else {
            continue;
        };
        // 终点：起点后的第一个「元」（含）；「元」后可能跟「整/正」或角分
        let Some(rel_end) = chars[start..].iter().position(|c| *c == '元') else {
            continue;
        };
        let end = start + rel_end + 1;
        let seg = &chars[start..end];
        let mut total: u64 = 0;
        let mut current: u64 = 0;
        let mut ok = true;
        for c in seg {
            if let Some((_, v)) = DIGITS.iter().find(|(d, _)| d.starts_with(*c)) {
                current = *v as u64;
            } else if let Some((_, u)) = UNITS.iter().find(|(d, _)| d.starts_with(*c)) {
                // 万位：清零累计
                if *u == 10_000 {
                    total = (total + current) * 10_000;
                } else {
                    total += current.max(1) * u;
                }
                current = 0;
            } else if *c == '元' {
                total += current;
                break;
            } else {
                ok = false;
                break;
            }
        }
        if !ok || total == 0 {
            continue;
        }
        let mut cents = (total as i64) * 100;
        // 角分：「元」后的「X角Y分」
        let rest: String = chars[end..].iter().collect();
        for (label, mult) in [("角", 10i64), ("分", 1)] {
            if let Some(pos) = rest.find(label) {
                let before: String = rest.chars().take(pos).collect();
                if let Some((_, v)) = DIGITS.iter().find(|(d, _)| before.contains(d)) {
                    cents += *v as i64 * mult;
                }
            }
        }
        return Some(cents);
    }
    None
}

/// 主标签命中后，处理紧跟其后的「子标签」（v0.20 评测发现：微信/银行截图里
/// 「收款方备注」「收款方全称」这类复合标签会把主标签截胡，值被抽成「备注」「全称」等界面词）。
///
/// - 子标签是**名称类**（全称/简称/户名/名称）→ 剥掉，余下才是值（「收款人全称：张三」→ 张三）
/// - 子标签是**异字段**（备注/账号/卡号/单号/记账日…）→ 主标签只是复合词的前半 → 放弃本次命中
/// - 其余情况原样返回（含空串——版面路径的「跨行取值」形态还要用空判定）
pub(crate) fn strip_sub_label(rest: &str) -> Option<&str> {
    const NAME_SUBS: [&str; 4] = ["全称", "简称", "户名", "名称"];
    const OTHER_FIELDS: [&str; 11] = [
        "备注",
        "账号",
        "卡号",
        "单号",
        "單号",
        "序号",
        "记账日",
        "交易日",
        "明细",
        "开户行",
        "开户银行",
    ];
    let trimmed = rest.trim_start_matches(['：', ':', ' ', '　', '-']);
    // 「子标签后紧跟分隔符或行尾」才算复合词（「备注夹」这种就按普通文本处理）
    let is_compound = |word: &str| {
        trimmed.starts_with(word)
            && trimmed[word.len()..]
                .chars()
                .next()
                .is_none_or(|c| matches!(c, '：' | ':' | ' ' | '　'))
    };
    if OTHER_FIELDS.iter().any(|w| is_compound(w)) {
        return None; // 复合词是别的字段（收款方备注/账户单号…），本次命中作废
    }
    if let Some(w) = NAME_SUBS.iter().find(|w| is_compound(w)) {
        return Some(trimmed[w.len()..].trim_start_matches(['：', ':', ' ', '　']));
    }
    Some(trimmed)
}

/// 界面文字黑名单：截图/短信里的 UI 标签词被当「值」抽出时一律丢弃
/// （2026-10-09 评测两轮：微信/银行截图实填错误全为这类词；第二轮补 服务/开户行；
/// 换 PP-OCRv5 后补**繁体变体**——v5 词表含繁体字，会把「備註」等认出来）
const VALUE_NOISE: [&str; 30] = [
    "户名",
    "账号",
    "卡号",
    "备注",
    "全称",
    "简称",
    "单号",
    "單号",
    "序号",
    "记账日",
    "交易日",
    "明细",
    "交易详情",
    "账单详情",
    "支付成功",
    "交易成功",
    "当前状态",
    "转账说明",
    "收款方备注",
    "服务",
    "开户行",
    "开户银行",
    "備註",
    "備注",
    "戶名",
    "帳號",
    "卡號",
    "全稱",
    "簡稱",
    "開戶行",
];

/// 值是否是界面噪音词或残片：
/// - 等值命中黑名单（服务/开户行…）；
/// - 以「的」开头的残片（「商户的交易」被截出的「的交易」）；
/// - 以字段标签词开头（「收款方开户行」整串被当名字——第三轮评测同型 5 例）
pub(crate) fn is_value_noise(s: &str) -> bool {
    const LABEL_PREFIX: [&str; 12] = [
        "收款方",
        "收款人",
        "对方账户",
        "商户",
        "销售方",
        "购买方",
        "户名",
        "账号",
        "卡号",
        "开户行",
        "备注",
        "全称",
    ];
    let t = s.trim();
    VALUE_NOISE.contains(&t) || t.starts_with('的') || LABEL_PREFIX.iter().any(|w| t.starts_with(w))
}

/// 微信/支付宝截图的对方提法：「转账-转给XXX」「扫二维码付款-给XXX」——
/// 这比标签路径更贴近用户账面（实测截图里没有「收款方」标签，只有这两个模式）。
/// 返回名字 + 是否命中。
fn extract_transfer_target(text: &str) -> Option<String> {
    const MARKERS: [&str; 2] = ["转给", "付款-给"];
    for line in text.lines() {
        for marker in MARKERS {
            if let Some(idx) = line.find(marker) {
                let rest = &line[idx + marker.len()..];
                let name: String = rest
                    .chars()
                    .take_while(|c| !matches!(c, '／' | '/' | ' ' | '\t' | '，' | ',' | '。' | '|'))
                    .collect();
                let name = name.trim();
                // 至少 1 个名称性字符（微信昵称可单字，如「冰」；纯数字/标点残片拒绝）
                if !name.is_empty() && name.chars().any(|c| c.is_alphabetic()) {
                    return Some(name.chars().take(30).collect());
                }
            }
        }
    }
    None
}

/// 对方账户：标签后同行内容（去除标点/空白，截断到 30 字符）；
/// 标签不中 → 微信/支付宝「转给」模式；再回退商家。
fn extract_counterparty(text: &str) -> Option<String> {
    for label in COUNTERPARTY_LABELS {
        for line in text.lines() {
            if let Some(idx) = line.find(label) {
                let rest = &line[idx + label.len()..];
                let Some(start) = strip_sub_label(rest) else {
                    continue; // 复合标签是别的字段（收款方备注…）→ 换下一处
                };
                let cleaned = start
                    .trim()
                    .trim_start_matches(['：', ':', ' ', '　', '-'])
                    .trim();
                // 去掉金额尾巴（如「美团平台 ¥35.00」→「美团平台」）
                let name: String = cleaned
                    .chars()
                    .take_while(|c| !c.is_ascii_digit() && *c != '¥' && *c != '￥')
                    .collect();
                let name = name.trim();
                if !name.is_empty() && !is_value_noise(name) {
                    return Some(name.chars().take(30).collect());
                }
            }
        }
    }
    None
}

/// 商家/销售方：标签行内容优先；无标签时取小票顶部首个「纯中文行」（首行大概率是店名）。
/// 与对方账户独立：发票场景两者常同时存在（购买方 vs 销售方）。
fn extract_merchant_with_source(text: &str) -> Option<(String, bool)> {
    for label in MERCHANT_LABELS {
        for line in text.lines() {
            if let Some(idx) = line.find(label) {
                let rest = &line[idx + label.len()..];
                let Some(start) = strip_sub_label(rest) else {
                    continue; // 复合标签（销售方备注…）→ 换下一处
                };
                let cleaned = start
                    .trim()
                    .trim_start_matches(['：', ':', ' ', '　', '-'])
                    .trim();
                // 去掉「名称：xxx」二次标签与数字尾巴
                let cleaned = cleaned.trim_start_matches(['：', ':', ' ', '　']);
                let name: String = cleaned
                    .chars()
                    .take_while(|c| !c.is_ascii_digit() && *c != '¥' && *c != '￥')
                    .collect();
                let name = name.trim();
                if name.chars().count() >= 2 && !is_value_noise(name) {
                    return Some((name.chars().take(30).collect(), true));
                }
            }
        }
    }
    // 兜底：首个「以中文开头且长度≥4」的行视为店名（小票顶部布局）。
    // 行首是字段标签或界面噪音词的行不算店名（「收款方备注 …」曾被当成店名、
    // 再经商家回退污染对方账户——2026-09 基准评测同型）
    for line in text.lines() {
        let t = line.trim();
        let starts_with_label = COUNTERPARTY_LABELS
            .iter()
            .chain(MERCHANT_LABELS.iter())
            .any(|w| t.starts_with(w));
        if t.chars().count() >= 4
            && t.chars()
                .next()
                .is_some_and(|c| c.is_alphabetic() && !c.is_ascii())
            && !t.contains('：')
            && !t.contains(':')
            && !starts_with_label
            && !VALUE_NOISE.iter().any(|w| t.starts_with(w))
        {
            // 去掉金额尾巴（「出租车票 45.00元」→「出租车票」）——
            // 商家会回退为对方账户，带金额会污染凭证字段
            let name: String = t
                .chars()
                .take_while(|c| !c.is_ascii_digit() && *c != '¥' && *c != '￥')
                .collect();
            let name = name.trim();
            if name.chars().count() >= 2 && !is_value_noise(name) {
                return Some((name.chars().take(30).collect(), false));
            }
        }
    }
    None
}

// ---------- 流水 / 明细列表页 ----------

/// 数文本里像日期的 token（`2026-08-19` / `2026/8/19` / `2026.08.19` / `2026年8月19日`）。
///
/// 不引正则：只需「四位年份 + 分隔符 + 月 + 分隔符 + 日」这一种形状，字节扫描足够，
/// 也避免为了一个计数把 regex 拉进 core 的依赖树。
fn count_date_tokens(text: &str) -> usize {
    let b = text.as_bytes();
    let mut n = 0usize;
    let mut i = 0usize;
    while i < b.len() {
        // 票据没有 19xx 场景，只认 20xx 可减少编号/数量里的假日期
        if b[i] == b'2' && i + 8 <= b.len() {
            if let Some(len) = date_token_len(&b[i..]) {
                n += 1;
                i += len;
                continue;
            }
        }
        i += 1;
    }
    n
}

/// 单个日期 token 的字节长度（形如 `2026-08-19` / `2026年8月19日`），不是日期返回 None。
fn date_token_len(rest: &[u8]) -> Option<usize> {
    if rest.len() < 8 || !rest[..4].iter().all(u8::is_ascii_digit) {
        return None;
    }
    let sep = rest[4];
    if matches!(sep, b'-' | b'/' | b'.') {
        let mut i = 5usize;
        let mut month = 0;
        while i < rest.len() && rest[i].is_ascii_digit() && month < 2 {
            i += 1;
            month += 1;
        }
        if month == 0 || rest.get(i) != Some(&sep) {
            return None;
        }
        i += 1;
        let mut day = 0;
        while i < rest.len() && rest[i].is_ascii_digit() && day < 2 {
            i += 1;
            day += 1;
        }
        if day == 0 {
            return None;
        }
        return Some(i);
    }
    // 形态二：2026年8月19日
    const NIAN: &[u8] = "年".as_bytes();
    const YUE: &[u8] = "月".as_bytes();
    const RI: &[u8] = "日".as_bytes();
    if !rest[4..].starts_with(NIAN) {
        return None;
    }
    let mut i = 4 + NIAN.len();
    let mut month = 0;
    while i < rest.len() && rest[i].is_ascii_digit() && month < 2 {
        i += 1;
        month += 1;
    }
    if month == 0 || !rest[i..].starts_with(YUE) {
        return None;
    }
    i += YUE.len();
    let mut day = 0;
    while i < rest.len() && rest[i].is_ascii_digit() && day < 2 {
        i += 1;
        day += 1;
    }
    if day == 0 || !rest[i..].starts_with(RI) {
        return None;
    }
    Some(i + RI.len())
}

/// 疑似「流水 / 账户明细列表页」判定。
///
/// 判据只用**行数证据**，不靠关键词表：一张凭证类票据通常只有 1–2 个日期，而列表页每行
/// 都有一个日期；「余额」在多笔交易的截图里几乎必然出现。宁可漏判（照旧填）不可误判
/// （把正常单据的金额挡掉），所以阈值取「≥3 个日期」这一档最硬的证据。
///
/// 背景（2026-10-26 真机）：8 张导入里有一张账户明细列表，云端把第一行
/// `1158.00 / 袁彦开` 当成凭证要素填了进去——识别没错，是语义判断错。
pub(crate) fn looks_like_statement_list(text: &str) -> bool {
    let dates = count_date_tokens(text);
    let yuan = text.matches('¥').count() + text.matches('￥').count();
    let balance = text.matches("余额").count();
    dates >= 3
        || (dates >= 2 && balance >= 1)
        || (yuan >= 3 && dates >= 1)
        || (balance >= 2 && yuan >= 2)
}

/// 列表页不做要素自动填写：金额与对方清空、日期降为低置信
/// （`should_autofill` 的 Date/Counterparty 只认 High/Medium，因此日期也不会被写入）。
/// 商家保留——附件重命名要用，且列表页里的商户名通常是对的。
pub(crate) fn suppress_for_statement_list(f: &mut ExtractedFields) {
    f.amount_cents = None;
    f.amount_source = None;
    f.counterparty = None;
    f.confidence.date = Some(Confidence::Low);
    f.confidence.amount = Some(Confidence::Low);
    f.confidence.counterparty = Some(Confidence::Low);
    f.statement_list = true;
}

// ---------- 填单 + 重命名 ----------

/// 识别完成后应用：抽取字段回填凭证 + 附件语义化重命名。
/// 任何一步失败都只告警，不影响已完成的 OCR 结果。
/// v5：优先用版面数据（坐标框）做几何配对；无版面回退纯文本抽取。
pub fn apply_for_attachment(
    ctx: &CoreContext,
    voucher_id: i64,
    attachment_id: i64,
    mode: FillMode,
) -> Result<ExtractedFields> {
    let attachment = ctx.db.with_conn(|conn| {
        attachment_repo::get(conn, attachment_id)?
            .ok_or_else(|| crate::CoreError::NotFound(format!("附件 {attachment_id} 不存在")))
    })?;
    let text = attachment.ocr_text.as_deref().unwrap_or("");
    if text.trim().is_empty() {
        return Ok(ExtractedFields::default());
    }

    // 三层优先级（v0.23）：
    // 1. 云端结构化要素——模型直接给「日期/金额/对方」，比本地正则抽得准；命中即用，
    //    且此时**不再看版面坐标**（云端没有版面，旧本地版面会把云端结果盖掉）。
    // 2. 本地版面几何配对（同一次本地识别的坐标框）。
    // 3. 纯文本正则抽取（旧路径，兜底）。
    let cloud_fields = ctx.db.with_conn(|conn| {
        crate::db::repos::ocr_field_cache_repo::get(conn, &attachment.file_hash)
    })?;
    let cloud_json = cloud_fields.and_then(|(engine, _model, json)| {
        // 只有云端产出的要素才当结构化结果（防御：引擎名对不上就当没有）
        if crate::services::ocr::is_cloud_engine(&engine) {
            serde_json::from_str::<serde_json::Value>(&json).ok()
        } else {
            None
        }
    });

    let mut fields = match cloud_json {
        Some(v) => from_structured(&v, text),
        None => {
            let layout = ctx.db.with_conn(|conn| {
                crate::db::repos::ocr_layout_repo::get_layout(conn, attachment_id)
            })?;
            match layout {
                // 第二个元素是识别引擎名；云端不写版面，故这里恒为本地坐标系
                Some((_engine, lines)) if !lines.is_empty() => {
                    crate::services::ocr_layout::extract_with_layout(&lines)
                }
                _ => extract_validated(text),
            }
        }
    };
    // 流水/明细列表页：第一行的金额/对方不是这张凭证的要素，宁可留空让用户填
    if looks_like_statement_list(text) {
        suppress_for_statement_list(&mut fields);
        log::info!("疑似流水/明细列表页，跳过金额与对方的自动填写（附件 {attachment_id}）");
    }
    // 期间锁只做标注：日期照填，warning 随返回值/预览暴露给调用方，不阻断。
    // 即便查锁失败也不能影响已完成的 OCR 填单。
    if let Err(e) = annotate_period_lock(ctx, &mut fields) {
        log::warn!("检查期间锁失败（附件 {attachment_id}），按未锁继续填单：{e}");
    }
    for w in &fields.warnings {
        log::warn!(
            "OCR 自动填单警示（凭证 {voucher_id}，附件 {attachment_id}）：{}/{} — {}",
            w.field,
            w.code,
            w.message
        );
    }
    apply_fields(ctx, voucher_id, &fields, mode)?;
    semantic_rename(ctx, voucher_id, &attachment)?;
    Ok(fields)
}

/// 云端结构化要素 → `ExtractedFields`（v0.23）
///
/// 云端模型（DeepSeek 视觉）直接给出「日期 / 金额 / 对方 / 商家」，比本地正则从文本里
/// 猜标签准得多，所以**命中云端要素就不再走文本抽取**。这里只做两件后验：
/// - 日期年份窗口（超窗丢弃：票据上常印有效期/打印日期，模型偶尔抓错年份）
/// - 名称噪声过滤（模型偶尔把「收款方」这类标签词当名字返回）
///
/// 刻意**不跑** `ocr_validate` 的大写金额互验：本地互验的前提是「标签行数值」与
/// 「大写金额」是两个独立来源；云端结构化值是模型对整图的整体判断，若与文本里的
/// 大写金额不一致，多半是大写那侧被识别错——互验反而会清掉最可靠的字段。
pub fn from_structured(v: &serde_json::Value, _text: &str) -> ExtractedFields {
    // 容错：模型可能把要素包在 {"fields": …} / {"data": …} 里
    let obj = if v.get("date").is_some()
        || v.get("amount").is_some()
        || v.get("counterparty").is_some()
        || v.get("text").is_some()
    {
        v
    } else {
        v.get("fields").or_else(|| v.get("data")).unwrap_or(v)
    };

    let mut out = ExtractedFields::default();

    if let Some(date) = json_scalar(obj, "date").and_then(|s| normalize_date(&s)) {
        out.date = Some(date);
        out.confidence.date = Some(Confidence::High);
    }
    if let Some(cents) = json_scalar(obj, "amount").and_then(|s| normalize_amount_cents(&s)) {
        out.amount_cents = Some(cents);
        out.amount_source = Some(AmountSource::Labeled);
        out.confidence.amount = Some(Confidence::High);
    }
    if let Some(cp) = json_scalar(obj, "counterparty").and_then(|s| clean_name(&s)) {
        out.counterparty = Some(cp);
        out.confidence.counterparty = Some(Confidence::High);
    }
    if let Some(m) = json_scalar(obj, "merchant").and_then(|s| clean_name(&s)) {
        out.merchant = Some(m);
        out.confidence.merchant = Some(Confidence::High);
    }

    // 年份窗口（与 ocr_validate 同口径：当前年 ±3，超窗宁可丢弃也不填错档号）
    if let Some(d) = out.date.clone() {
        if let Some(year) = d.get(0..4).and_then(|y| y.parse::<i32>().ok()) {
            use chrono::Datelike;
            let now_year = chrono::Utc::now().year();
            if (year - now_year).abs() > 3 {
                out.date = None;
                out.confidence.date = None;
            }
        }
    }
    out
}

/// 取 JSON 里的标量字段：字符串去空白后非空才算，数字转字符串（模型可能直接给 1234.56）
fn json_scalar(v: &serde_json::Value, key: &str) -> Option<String> {
    match v.get(key)? {
        serde_json::Value::String(s) => {
            let t = s.trim().to_string();
            if t.is_empty() || t.eq_ignore_ascii_case("null") || t == "无" {
                None
            } else {
                Some(t)
            }
        }
        serde_json::Value::Number(n) => Some(n.to_string()),
        _ => None,
    }
}

/// 日期归一化：容忍 `2026-08-19` / `2026/8/19` / `20260819` / `2026年8月19日` / `26-08-19`
fn normalize_date(raw: &str) -> Option<String> {
    let mut nums: Vec<String> = Vec::new();
    let mut cur = String::new();
    for c in raw.chars() {
        if c.is_ascii_digit() {
            cur.push(c);
        } else if !cur.is_empty() {
            nums.push(std::mem::take(&mut cur));
        }
    }
    if !cur.is_empty() {
        nums.push(cur);
    }

    let (y, m, d) = match nums.len() {
        3 => (nums[0].clone(), nums[1].clone(), nums[2].clone()),
        1 if nums[0].len() == 8 => (
            nums[0][0..4].to_string(),
            nums[0][4..6].to_string(),
            nums[0][6..8].to_string(),
        ),
        _ => return None,
    };
    let y = match y.len() {
        4 => y,
        2 => format!("20{y}"),
        _ => return None,
    };
    let year: i32 = y.parse().ok()?;
    let month: u32 = m.parse().ok()?;
    let day: u32 = d.parse().ok()?;
    chrono::NaiveDate::from_ymd_opt(year, month, day)?;
    Some(format!("{year:04}-{month:02}-{day:02}"))
}

/// 金额归一化：`1234.56` / `¥1,234.56` / `1234.56元` / `1,234` → 分
fn normalize_amount_cents(raw: &str) -> Option<i64> {
    let negative = raw.trim_start().starts_with('-') || raw.contains("−");
    let cleaned: String = raw
        .chars()
        .filter(|c| c.is_ascii_digit() || *c == '.')
        .collect();
    if cleaned.is_empty() || cleaned.matches('.').count() > 1 {
        return None;
    }
    let (int_part, frac_part) = match cleaned.split_once('.') {
        Some((i, f)) => (i, f),
        None => (cleaned.as_str(), ""),
    };
    let yuan: i64 = int_part.parse().ok()?;
    let frac: String = format!("{frac_part:0<2}").chars().take(2).collect();
    let cents: i64 = frac.parse().ok()?;
    let total = yuan.checked_mul(100)?.checked_add(cents)?;
    Some(if negative { -total } else { total })
}

/// 名称清洗：去包裹标点；过短或命中噪声词则丢弃
fn clean_name(raw: &str) -> Option<String> {
    let t = raw
        .trim()
        .trim_matches(|c: char| {
            c == '"' || c == '\'' || c == ' ' || c == ':' || c == '：' || c == '，' || c == ','
        })
        .trim();
    if t.chars().count() < 2 {
        return None;
    }
    if is_value_noise(t) {
        return None;
    }
    Some(t.to_string())
}

/// 门控字段（金额与 日期/对方 的政策不同，见 `should_autofill`）
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FillField {
    Amount,
    Date,
    Counterparty,
}

/// 自动填写门控（「宁空勿错」的落地政策；2026-10-09 用户拍板后的版本）。
///
/// - **金额：只要抽出就填**。低档「唯一兜底」（无标签、全文唯一金额）在 2026-09 基准
///   102 张上实测 57 例 56 对（≈98%；唯一错例为 0.00 元退化样本），且这批票多为
///   微信/转账截图——唯一金额即票面金额。用户明确选择放开；识别结果卡仍按置信度
///   徽标展示供复核；
/// - **日期 / 对方：Medium 及以上填**，Low（启发式兜底）不填——留给识别结果卡人工确认；
/// - `None`（字段未抽出）不填。
pub(crate) fn should_autofill(field: FillField, conf: Option<Confidence>) -> bool {
    match field {
        FillField::Amount => conf.is_some(),
        FillField::Date | FillField::Counterparty => {
            matches!(conf, Some(Confidence::High) | Some(Confidence::Medium))
        }
    }
}

/// 把抽到的字段回填凭证（事务 + 快照，与其他写操作口径一致）。
/// 只填 日期/金额/对方账户 三字段（按 `should_autofill` 门控），摘要永远人工填写。
/// Import 模式日期回填后按新日期重排档号（档号日期以凭证日期为准）。
fn apply_fields(
    ctx: &CoreContext,
    voucher_id: i64,
    fields: &ExtractedFields,
    mode: FillMode,
) -> Result<()> {
    let cfg = ctx.config();
    let engine = naming::NamingEngine::new(&cfg.naming.template);

    ctx.db.with_tx(|tx| {
        let current = voucher_repo::get(tx, voucher_id)?
            .ok_or_else(|| crate::CoreError::NotFound(format!("凭证 {voucher_id} 不存在")))?;

        let mut update = VoucherUpdate::default();
        let mut date_refilled = false;
        match mode {
            FillMode::Import => {
                // 新导入：OCR 先于用户编辑，但只填过门控的三字段
                if let Some(d) = &fields.date {
                    if *d != current.voucher_date
                        && should_autofill(FillField::Date, fields.confidence.date)
                    {
                        update.voucher_date = Some(d.clone());
                        date_refilled = true;
                    }
                }
                if fields.amount_cents.is_some()
                    && should_autofill(FillField::Amount, fields.confidence.amount)
                {
                    update.amount_cents = fields.amount_cents;
                }
                if let Some(c) = &fields.counterparty {
                    if should_autofill(FillField::Counterparty, fields.confidence.counterparty) {
                        update.counterparty = Some(c.clone());
                    }
                }
            }
            FillMode::Manual => {
                // 事后识别：只填空字段，绝不覆盖已录入内容；同样过门控
                if current.voucher_date.is_empty()
                    && fields.date.is_some()
                    && should_autofill(FillField::Date, fields.confidence.date)
                {
                    update.voucher_date = fields.date.clone();
                    date_refilled = true;
                }
                if current.amount_cents.is_none()
                    && fields.amount_cents.is_some()
                    && should_autofill(FillField::Amount, fields.confidence.amount)
                {
                    update.amount_cents = fields.amount_cents;
                }
                if current.counterparty.is_empty() {
                    if let Some(c) = &fields.counterparty {
                        if should_autofill(FillField::Counterparty, fields.confidence.counterparty)
                        {
                            update.counterparty = Some(c.clone());
                        }
                    }
                }
            }
        }

        if update == VoucherUpdate::default() {
            return Ok(()); // 没有可填的字段，不产生空快照
        }

        snapshot_repo::insert(
            tx,
            &crate::models::snapshot::NewSnapshot {
                voucher_id,
                payload: serde_json::to_value(&current)?,
                reason: "ocr_fill".into(),
            },
        )?;
        voucher_repo::update(tx, voucher_id, &update)?;

        // 日期被回填 → 档号重排到新日期（已导出/归档的锁定由内部判断；失败则事务回滚）
        if date_refilled {
            let new_date = fields.date.as_deref().unwrap_or_default();
            if let Some(new_no) = voucher_mgr::renumber_for_date(tx, &engine, voucher_id, new_date)?
            {
                log::info!("OCR 回填日期触发档号重排：凭证 {voucher_id} → {new_no}");
            }
        }
        Ok(())
    })
}

/// 附件语义化重命名：{摘要}-{对方}-{金额元}-{hash8}.{ext}
/// （日期已在档号中，文件名不重复；hash8 保留用于唯一性）
/// 物理文件在附件目录内改名（不跨目录移动），DB 路径同事务更新；失败仅告警。
fn semantic_rename(ctx: &CoreContext, voucher_id: i64, attachment: &Attachment) -> Result<()> {
    let voucher = ctx.db.with_conn(|conn| {
        voucher_repo::get(conn, voucher_id)?
            .ok_or_else(|| crate::CoreError::NotFound(format!("凭证 {voucher_id} 不存在")))
    })?;

    let ext = attachment
        .file_path
        .rsplit('.')
        .next()
        .unwrap_or("img")
        .to_ascii_lowercase();
    let hash8: String = attachment.file_hash.chars().take(8).collect();

    let mut segments: Vec<String> = Vec::new();
    segments.push(voucher.description.clone());
    segments.push(voucher.counterparty.clone());
    if let Some(cents) = voucher.amount_cents {
        segments.push(format!("{}元", crate::models::voucher::format_money(cents)));
    }
    segments.push(hash8);

    let name = build_file_name(&segments, &ext);
    if name == attachment.file_name {
        return Ok(()); // 已是目标名（幂等）
    }

    let dir = match Path::new(&attachment.file_path).parent() {
        Some(d) => d.to_path_buf(),
        None => return Ok(()),
    };
    let dir_str = dir.to_string_lossy().replace('\\', "/");
    let new_rel = format!("{dir_str}/{name}");
    if new_rel == attachment.file_path {
        return Ok(());
    }
    // **纯词法校验**：目标路径此刻必然还不存在，而 `is_inside_attachments` 依赖
    // `canonicalize()` 成功（对缺失文件返回 false）——旧写法
    // `!is_inside_attachments(&new_abs)` 恒成立并直接 return，于是整条语义化重命名链路
    // 是**死代码**（2026-09-23 审计 B6）。这里与读侧 `is_safe_rel` 同口径
    // （拒 `\` / `:` / 绝对路径 / `..`）。
    if !crate::utils::paths::AppPaths::is_safe_rel(&attachment.file_path) {
        log::warn!("语义化重命名：源相对路径非法，已跳过 {new_rel:?}");
        return Ok(());
    }
    if !crate::utils::paths::AppPaths::is_safe_rel(&new_rel) {
        log::warn!("语义化重命名：目标相对路径非法，已跳过 {new_rel:?}");
        return Ok(());
    }
    let old_abs = ctx.paths.attachment_abs(&attachment.file_path);
    let new_abs = ctx.paths.attachment_abs(&new_rel);

    // 物理改名 → DB 更新；DB 失败则改回，保证文件与记录一致
    if let Err(e) = std::fs::rename(&old_abs, &new_abs) {
        log::warn!("附件重命名失败（{}）: {e}", old_abs.display());
        return Ok(()); // 文件被占用等：保留旧名，不影响数据
    }
    let renamed = ctx.db.with_conn(|conn| {
        conn.execute(
            "UPDATE attachments SET file_name = ?1, file_path = ?2 WHERE id = ?3",
            params![name, new_rel, attachment.id],
        )?;
        Ok(())
    });
    if let Err(e) = renamed {
        let _ = std::fs::rename(&new_abs, &old_abs);
        return Err(e);
    }
    Ok(())
}

/// 拼接文件名：逐段清洗非法字符，空段跳过，总长截断 80（不含扩展名）
fn build_file_name(segments: &[String], ext: &str) -> String {
    let parts: Vec<String> = segments
        .iter()
        .map(|s| sanitize_segment(s))
        .filter(|s| !s.is_empty())
        .collect();
    let mut name = parts.join("-");
    if name.chars().count() > 80 {
        name = name.chars().take(80).collect();
    }
    if name.is_empty() {
        name = "voucher".into();
    }
    format!("{name}.{ext}")
}

fn sanitize_segment(s: &str) -> String {
    s.chars()
        .filter(|c| {
            !matches!(
                c,
                '\\' | '/' | ':' | '*' | '?' | '"' | '<' | '>' | '|' | '\n' | '\r' | '\t'
            )
        })
        .collect::<String>()
        .trim()
        .trim_end_matches('.')
        .trim()
        .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_iso_date() {
        assert_eq!(
            extract("开票日期：2026-08-20\n金额：100.00元").date,
            Some("2026-08-20".into())
        );
    }

    #[test]
    fn extracts_chinese_date() {
        assert_eq!(extract("2026年8月5日 午餐").date, Some("2026-08-05".into()));
        assert_eq!(extract("2026.08.20").date, Some("2026-08-20".into()));
        assert_eq!(extract("2026/8/2 快递").date, Some("2026-08-02".into()));
    }

    #[test]
    fn rejects_invalid_calendar_date() {
        assert_eq!(extract("2026-02-30").date, None);
        assert_eq!(extract("2026-13-01").date, None);
    }

    #[test]
    fn extracts_labeled_amount_by_priority() {
        let t = "小计：30.00元\n合计：128.50元";
        assert_eq!(extract(t).amount_cents, Some(12850));
    }

    #[test]
    fn tax_inclusive_total_beats_plain_total() {
        // 发票同时出现「合计（不含税）」与「价税合计」时，应取价税合计
        let t = "合计：100.00元\n价税合计：113.00元";
        assert_eq!(extract(t).amount_cents, Some(11300));
    }

    #[test]
    fn thousands_separator_variants() {
        // OCR 常见千分位变体：此前除半角逗号紧贴外全部被截断（1,234.56 → 234.56）
        assert_eq!(extract("合计：¥1,234.56").amount_cents, Some(123456)); // 半角逗号
        assert_eq!(extract("合计：¥1，234.56").amount_cents, Some(123456)); // 全角逗号
        assert_eq!(extract("合计：¥1, 234.56").amount_cents, Some(123456)); // 逗号+空格
        assert_eq!(extract("合计：¥1 234.56").amount_cents, Some(123456)); // 空格千分位
                                                                           // 多段千分位
        assert_eq!(
            extract("总计：12,345,678.90元").amount_cents,
            Some(1234567890)
        );
    }

    #[test]
    fn non_standard_grouping_not_merged() {
        // 首段 4 位以上 + 分隔符：不是标准千分位，不合并（宁可不识别也不错并）
        assert_eq!(extract("编号 1234,567 未识别金额").amount_cents, None);
    }

    #[test]
    fn extracts_unlabeled_single_amount() {
        assert_eq!(extract("出租车票 45.00元").amount_cents, Some(4500));
    }

    #[test]
    fn repeated_identical_amounts_not_ambiguous() {
        // 支付成功页形态：大字金额 + 明细行是**同一个数字**——不算歧义（2026-10-09 用户实报修复）
        let f = extract("支付成功\n￥2,088.00\n支付金额\n2,088.00");
        assert_eq!(f.amount_cents, Some(208800));
        assert_eq!(f.amount_source, Some(AmountSource::UniqueOnly));
        // 不同取值仍然放弃（宁空勿错不变）
        let g = extract("￥2,088.00\n手续费 3.00 元");
        assert_eq!(g.amount_cents, None);
    }

    #[test]
    fn gives_up_on_multiple_unlabeled_amounts() {
        let t = "编号1234.56\n另一行 78.90 元";
        assert_eq!(extract(t).amount_cents, None);
    }

    #[test]
    fn pure_numbers_are_not_amounts() {
        // 123456 是编号（无「元」无小数），不该被当金额
        assert_eq!(extract("凭证编号：123456").amount_cents, None);
    }

    #[test]
    fn extracts_counterparty() {
        assert_eq!(
            extract("收款方：美团平台\n金额：35.00元").counterparty,
            Some("美团平台".into())
        );
        assert_eq!(
            extract("商户：肯德基（人民广场店） 45.00").counterparty,
            Some("肯德基（人民广场店）".into())
        );
    }

    #[test]
    fn extracts_merchant_from_label() {
        let f = extract("销售方：肯德基有限公司\n合计：45.00元");
        assert_eq!(f.merchant, Some("肯德基有限公司".into()));
    }

    #[test]
    fn extracts_merchant_from_receipt_header() {
        // 无标签小票：首个中文行（≥4 字、无冒号）视为店名
        let f = extract("老娘舅餐饮管理\n门店号 021\n实付 32.50 元");
        assert_eq!(f.merchant, Some("老娘舅餐饮管理".into()));
    }

    #[test]
    fn merchant_label_beats_header() {
        // 标签命中的销售方优先于首行兜底
        let f = extract("某某购物中心\n销售方：星巴克咖啡\n合计：38.00元");
        assert_eq!(f.merchant, Some("星巴克咖啡".into()));
    }

    #[test]
    fn amount_source_labeled_vs_unique() {
        let labeled = extract("合计：128.50元");
        assert_eq!(labeled.amount_source, Some(AmountSource::Labeled));
        let unique = extract("出租车票 45.00元");
        assert_eq!(unique.amount_source, Some(AmountSource::UniqueOnly));
        let none = extract("无金额文本");
        assert_eq!(none.amount_source, None);
    }

    #[test]
    fn counterparty_falls_back_to_invoice_seller() {
        // 发票场景：只有「销售方」标签（购买方是记账人自己，不算对方）——
        // 收款场景标签缺失时，销售方即实际收款对象
        let f = extract("购买方：某某科技有限公司\n销售方：顺丰速运有限公司\n价税合计：113.00元");
        assert_eq!(f.counterparty, Some("顺丰速运有限公司".into()));
        assert_eq!(f.merchant, Some("顺丰速运有限公司".into()));
    }

    #[test]
    fn counterparty_falls_back_to_receipt_merchant() {
        // 无标签小票：顶部店名兜底为商家，进而回退为对方账户
        let f = extract("老娘舅餐饮管理\n门店号 021\n实付 32.50 元");
        assert_eq!(f.counterparty, Some("老娘舅餐饮管理".into()));
        assert_eq!(f.merchant, Some("老娘舅餐饮管理".into()));
    }

    #[test]
    fn counterparty_label_beats_merchant_fallback() {
        // 收款场景标签存在时直接命中，不触发商家回退（两者语义重合也以标签为准）
        let f = extract("收款方：美团平台\n销售方：肯德基有限公司\n合计：45.00元");
        assert_eq!(f.counterparty, Some("美团平台".into()));
        assert_eq!(f.merchant, Some("肯德基有限公司".into()));
    }

    #[test]
    fn counterparty_empty_when_no_merchant_either() {
        // 既无收款标签也无可用商家 → 对方账户留空（保守原则）
        let f = extract("2026-08-20 转账 100.00元");
        assert_eq!(f.counterparty, None);
        assert_eq!(f.merchant, None);
    }

    #[test]
    fn file_name_building() {
        let name = build_file_name(
            &[
                "午餐报销".into(),
                "美团:平台".into(),
                "35.00元".into(),
                "a1b2c3d4".into(),
            ],
            "jpg",
        );
        assert_eq!(name, "午餐报销-美团平台-35.00元-a1b2c3d4.jpg");

        // 空段跳过
        let name2 = build_file_name(
            &["午餐报销".into(), "".into(), "".into(), "a1b2c3d4".into()],
            "png",
        );
        assert_eq!(name2, "午餐报销-a1b2c3d4.png");
    }

    #[test]
    fn long_name_truncated() {
        let long = "很".repeat(200);
        let name = build_file_name(&[long], "jpg");
        assert!(name.chars().count() <= 84); // 80 + ".jpg"
    }

    // ---------- v0.20：纯文本路径置信度标档 + 自动填单门控 ----------

    #[test]
    fn text_path_confidence_by_source() {
        // 金额：标签命中 Medium；全文唯一兜底 Low
        assert_eq!(
            extract("合计：128.50元").confidence.amount,
            Some(Confidence::Medium)
        );
        assert_eq!(
            extract("出租车票 45.00元").confidence.amount,
            Some(Confidence::Low)
        );

        // 日期：合法日期一律 Medium（纯文本无法区分标签与否）
        assert_eq!(
            extract("2026年8月5日").confidence.date,
            Some(Confidence::Medium)
        );

        // 对方：标签命中 Medium
        assert_eq!(
            extract("收款方：美团平台\n合计：35.00元")
                .confidence
                .counterparty,
            Some(Confidence::Medium)
        );
        // 对方：商家回退（首行店名启发式）→ 沿用商家 Low
        assert_eq!(
            extract("老娘舅餐饮管理\n门店号 021\n实付 32.50 元")
                .confidence
                .counterparty,
            Some(Confidence::Low)
        );
        // 商家：标签 Medium / 首行启发式 Low
        assert_eq!(
            extract("销售方：肯德基有限公司\n合计：45.00元")
                .confidence
                .merchant,
            Some(Confidence::Medium)
        );
        assert_eq!(
            extract("老娘舅餐饮管理\n门店号 021\n实付 32.50 元")
                .confidence
                .merchant,
            Some(Confidence::Low)
        );
    }

    #[test]
    fn autofill_gate_matrix() {
        use FillField::*;
        // 金额（2026-10-09 用户拍板放开「唯一兜底」档）：抽出即填
        assert!(should_autofill(Amount, Some(Confidence::High)));
        assert!(should_autofill(Amount, Some(Confidence::Medium)));
        assert!(should_autofill(Amount, Some(Confidence::Low)));
        assert!(!should_autofill(Amount, None));
        // 日期 / 对方：Medium 及以上填，Low 不填
        for f in [Date, Counterparty] {
            assert!(should_autofill(f, Some(Confidence::High)));
            assert!(should_autofill(f, Some(Confidence::Medium)));
            assert!(!should_autofill(f, Some(Confidence::Low)));
            assert!(!should_autofill(f, None));
        }
    }

    #[test]
    fn parse_uppercase_amount_basics() {
        assert_eq!(
            parse_uppercase_amount("价税合计（大写）\n壹佰壹拾叁元整"),
            Some(11300)
        );
        assert_eq!(parse_uppercase_amount("壹佰元整"), Some(10000));
        assert_eq!(parse_uppercase_amount("伍元叁角"), Some(530));
        assert_eq!(parse_uppercase_amount("合计：50.00元"), None); // 无大写
        assert_eq!(parse_uppercase_amount("没有任何金额"), None);
    }

    #[test]
    fn extract_validated_uppercase_cross_check() {
        // 纯文本路径：大写与小写一致 → 金额升 High；不一致 → 放弃金额（宁空勿错）
        let ok = extract_validated("价税合计（大写）：壹佰壹拾叁元整\n（小写）¥113.00");
        assert_eq!(ok.amount_cents, Some(11300));
        assert_eq!(ok.confidence.amount, Some(Confidence::High));
        let bad = extract_validated("（大写）壹佰元整\n合计：¥113.00");
        assert_eq!(bad.amount_cents, None);
    }

    // ---------- v0.20 评测修复：复合标签 / 界面噪音词 / 微信「转给」模式 ----------

    #[test]
    fn compound_label_not_hijacked() {
        // 「收款方备注」是别的字段——不得把主标签的后半截（备注）当对方名
        // （2026-09 基准评测：50 例实填错误全是这一模式）
        let f = extract("收款方备注 二维码收款\n金额：35.00元");
        assert_eq!(f.counterparty, None);
        // 「对方账户单号」同理
        let f2 = extract("对方账户单号：12345\n合计：45.00元");
        assert_eq!(f2.counterparty, None);
        // 第二轮（评测 #143/#158 同型）：「收款方开户行」也是复合词
        let f3 = extract("收款方开户行：中国银行\n合计：45.00元");
        assert_eq!(f3.counterparty, None);
    }

    #[test]
    fn name_sub_label_stripped() {
        // 名称类子标签（全称/名称）剥掉后，余下才是值
        let f = extract("收款人全称：张三\n合计：50.00元");
        assert_eq!(f.counterparty, Some("张三".into()));
        let f2 = extract("销售方名称：肯德基有限公司\n合计：45.00元");
        assert_eq!(f2.merchant, Some("肯德基有限公司".into()));
    }

    #[test]
    fn ui_noise_value_rejected() {
        // 抽出的「值」是界面标签词本身（户名/账号…）→ 丢弃，不是真名字
        let f = extract("收款方：户名\n合计：45.00元");
        assert_eq!(f.counterparty, None);
        let f2 = extract("商户：账号\n合计：45.00元");
        assert_eq!(f2.counterparty, None);
        // 等值判定不让真名字受害
        assert!(is_value_noise("户名"));
        assert!(is_value_noise(" 账号 "));
        assert!(is_value_noise("服务"));
        assert!(is_value_noise("开户行"));
        assert!(is_value_noise("的交易")); // 「商户的交易」被截出的残片
        assert!(is_value_noise("收款方开户行")); // 整串界面词被当名字（第三轮评测同型）
        assert!(is_value_noise("户名张")); // 以标签词开头同样拒
                                           // 繁体变体（换 PP-OCRv5 后评测 #207 同型：v5 词表含繁体，「備註」被当名字）
        assert!(is_value_noise("備註"));
        assert!(is_value_noise("戶名"));
        assert!(is_value_noise("帳號"));
        assert!(!is_value_noise("肯德基"));
        assert!(!is_value_noise("服务部"));
        assert!(!is_value_noise("招商银行"));
    }

    #[test]
    fn wechat_transfer_target_extracted() {
        // 微信转账截图（基准里的主要凭证形态）：无「收款方」标签，用「转给」模式
        let f = extract("转账-转给AA001保利盛钢管～丁圆辉\n-5760.00\n当前状态\n等待对方确认收钱");
        assert_eq!(f.counterparty, Some("AA001保利盛钢管～丁圆辉".into()));
        assert_eq!(f.confidence.counterparty, Some(Confidence::Medium));
        let f2 = extract("扫二维码付款-给冰\n-2000.00\n支付成功");
        assert_eq!(f2.counterparty, Some("冰".into()));
    }

    #[test]
    fn structured_fields_from_cloud_json() {
        let v = serde_json::json!({
            "text": "价税合计 1234.56 元\n杭州某某科技有限公司",
            "date": "2026-08-19",
            "amount": "1234.56",
            "counterparty": "杭州某某科技有限公司",
            "merchant": "杭州某某科技有限公司"
        });
        let f = from_structured(&v, "");
        assert_eq!(f.date.as_deref(), Some("2026-08-19"));
        assert_eq!(f.amount_cents, Some(123_456));
        assert_eq!(f.amount_source, Some(AmountSource::Labeled));
        assert_eq!(f.counterparty.as_deref(), Some("杭州某某科技有限公司"));
        assert_eq!(f.merchant.as_deref(), Some("杭州某某科技有限公司"));
        // 云端给的都是「整图判断」，一律 High
        assert_eq!(f.confidence.date, Some(Confidence::High));
        assert_eq!(f.confidence.amount, Some(Confidence::High));
        assert_eq!(f.confidence.counterparty, Some(Confidence::High));
    }

    #[test]
    fn structured_fields_tolerate_null_number_and_nested() {
        // null / "无" / 缺失 → 不填；数字类型金额可直接用
        let v = serde_json::json!({"date": null, "amount": 88.5, "counterparty": "无"});
        let f = from_structured(&v, "");
        assert!(f.date.is_none());
        assert_eq!(f.amount_cents, Some(8_850));
        assert!(f.counterparty.is_none());

        // 包在 fields 里
        let v = serde_json::json!({"fields": {"date": "20260819", "amount": "9.90"}});
        let f = from_structured(&v, "");
        assert_eq!(f.date.as_deref(), Some("2026-08-19"));
        assert_eq!(f.amount_cents, Some(990));
    }

    #[test]
    fn structured_date_and_amount_normalisation() {
        assert_eq!(normalize_date("2026/8/19").as_deref(), Some("2026-08-19"));
        assert_eq!(
            normalize_date("2026年8月19日").as_deref(),
            Some("2026-08-19")
        );
        assert_eq!(normalize_date("26-08-19").as_deref(), Some("2026-08-19"));
        assert!(normalize_date("2026-02-30").is_none(), "非法日期不接受");
        assert!(normalize_date("看不清").is_none());

        assert_eq!(normalize_amount_cents("¥1,234.56"), Some(123_456));
        assert_eq!(normalize_amount_cents("1234.56元"), Some(123_456));
        assert_eq!(normalize_amount_cents("1,200"), Some(120_000));
        assert_eq!(normalize_amount_cents("-88.00"), Some(-8_800));
        assert!(normalize_amount_cents("1.234.56").is_none());
        assert!(normalize_amount_cents("").is_none(), "空金额不能用 0 冒充");
    }

    #[test]
    fn structured_fields_drop_out_of_window_date_and_noise_names() {
        // 2033 年远超 ±3 年窗口 → 丢弃（避免把有效期当年份）
        let v = serde_json::json!({"date": "2033-01-01", "counterparty": "收款方"});
        let f = from_structured(&v, "");
        assert!(f.date.is_none());
        // 「收款方」是标签词，不当名字
        assert!(f.counterparty.is_none());
    }

    #[test]
    fn date_token_counter_handles_common_layouts() {
        assert_eq!(count_date_tokens("无日期"), 0);
        assert_eq!(count_date_tokens("2026-08-19 一笔"), 1);
        assert_eq!(count_date_tokens("2026/8/19 与 2026.09.24"), 2);
        assert_eq!(count_date_tokens("2026年8月19日"), 1);
        // 编号里的数字组不是日期（缺分隔结构）
        assert_eq!(count_date_tokens("凭证编号 20260819-001"), 0);
    }

    #[test]
    fn statement_list_detected_by_row_evidence_not_keywords() {
        // 账户明细列表：多行日期 + 余额
        let list = "账户明细\n交易时间 2026-10-20 收入 1200.00 余额 5300.00\n交易时间 2026-10-21 支出 88.00 余额 5212.00\n交易时间 2026-10-24 支出 3500.00 余额 1712.00";
        assert!(looks_like_statement_list(list));

        // 单张转账回执：1 个日期 + 一个金额（即使有「余额」字样也不该判成列表页）
        let receipt = "转账回执\n交易时间 2026-10-24 14:22\n收款方：梧桐泪\n金额 3500.00元";
        assert!(!looks_like_statement_list(receipt));

        // 普通发票
        let invoice = "电子发票（普通发票）\n开票日期：2026年8月19日\n价税合计 ¥1,234.56";
        assert!(!looks_like_statement_list(invoice));
    }

    #[test]
    fn statement_list_suppresses_amount_counterparty_and_date() {
        let mut f = ExtractedFields {
            date: Some("2026-10-20".into()),
            amount_cents: Some(530_000),
            counterparty: Some("袁彦开".into()),
            merchant: Some("某某公司".into()),
            ..Default::default()
        };
        suppress_for_statement_list(&mut f);
        assert!(f.statement_list);
        assert!(f.amount_cents.is_none());
        assert!(f.counterparty.is_none());
        // 日期降为低置信 → should_autofill 不放行，等于不填但保留给用户看
        assert!(f.date.is_some());
        assert_eq!(f.confidence.date, Some(Confidence::Low));
        assert!(!should_autofill(FillField::Date, f.confidence.date));
        // 商家留着（附件重命名要用）
        assert_eq!(f.merchant.as_deref(), Some("某某公司"));
    }
}

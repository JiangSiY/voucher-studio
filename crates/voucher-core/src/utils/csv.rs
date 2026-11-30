//! CSV 单元格转义（RFC 4180）与公式注入防护。
//!
//! 三处导出（会计 KIS、台账表格、关联清单）以前各写一份 `csv_escape`，
//! 都只处理逗号/引号/换行，没有处理 `= + - @` 开头的文本——Excel/金蝶打开后
//! 会把它当公式执行（审计 M16）。这里收成唯一实现：
//!
//! - `escape_field`：RFC 4180，只负责引号/逗号/换行/回车的转义；
//! - `escape_text`：在 `escape_field` 之前，对危险前缀加一个前导 `'`（Excel 的文本标记）。
//!
//! **数值不加工**：`-1234.56` 仍按数值输出；只有 `-1+1` 这种“负号开头但不是数值”
//! 的文本才加 `'`。日期、科目代码、金额列不要调用 `escape_text`，避免把数字变文本。

/// RFC 4180：含逗号 / 引号 / 换行 / 回车的字段整体加引号，内部引号翻倍。
pub fn escape_field(s: &str) -> String {
    if s.contains([',', '"', '\n', '\r']) {
        format!("\"{}\"", s.replace('"', "\"\""))
    } else {
        s.to_string()
    }
}

/// 用户可编辑文本的转义（公式注入防护 + RFC 4180）。
pub fn escape_text(s: &str) -> String {
    if needs_formula_guard(s) {
        escape_field(&format!("'{s}"))
    } else {
        escape_field(s)
    }
}

fn needs_formula_guard(s: &str) -> bool {
    match s.as_bytes().first() {
        // Excel/LibreOffice 会把以这些字符开头的单元格当公式/控制字符
        Some(b'=' | b'+' | b'@' | b'\t' | b'\r') => true,
        // 负号只在“不是合法数值”时才是危险文本；负数金额必须保持数值
        Some(b'-') => s.trim().parse::<f64>().is_err(),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rfc4180_quotes_only_when_needed() {
        assert_eq!(escape_field("普通文本"), "普通文本");
        assert_eq!(escape_field("a,b"), "\"a,b\"");
        assert_eq!(escape_field("含\"引号\""), "\"含\"\"引号\"\"\"");
        assert_eq!(escape_field("两行\n文本"), "\"两行\n文本\"");
        assert_eq!(escape_field("回车\r文本"), "\"回车\r文本\"");
    }

    #[test]
    fn text_neutralizes_formula_prefix() {
        for s in ["=1+1", "+1", "@SUM", "-1+1", "\tcmd"] {
            assert_eq!(
                escape_text(s),
                format!("'{s}"),
                "危险前缀应加前导单引号：{s:?}"
            );
        }
        // 回车本身也属于 RFC 4180 需要加引号的字符
        assert_eq!(escape_text("\rcmd"), "\"'\rcmd\"");
    }

    #[test]
    fn negative_numbers_stay_numbers() {
        for s in ["-1234.56", "-0.01", "-1"] {
            assert_eq!(escape_text(s), s, "负数金额不得被当成文本：{s}");
        }
    }

    #[test]
    fn dangerous_text_with_comma_is_quoted_after_guard() {
        assert_eq!(escape_text("=1,2"), "\"'=1,2\"");
    }
}

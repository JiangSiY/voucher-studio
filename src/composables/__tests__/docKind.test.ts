// @vitest-environment node
/**
 * doc_kind 展示层助手（批一）。
 *
 * 能证什么：列名→渲染类型的映射（六种 + 未知回退 text）、日期本地化、金额千分位、
 * 未知 doc_kind code 一律回退「未分类」。
 * 不能证什么：服务端 `doc_kind_list` 的真值（那是 Rust 侧契约，另有 invoke 契约与
 * DataPage 交互测试覆盖）。
 */
import { describe, expect, it } from "vitest";
import { columnType, docKindLabel, formatDate, formatMoney, UNCLASSIFIED_LABEL } from "../docKind";

describe("列渲染类型", () => {
  it("六种类型都按声明映射（不按值猜）", () => {
    expect(columnType("金额")).toBe("money");
    expect(columnType("价税合计")).toBe("money");
    expect(columnType("日期")).toBe("date");
    expect(columnType("状态")).toBe("enum");
    expect(columnType("方向")).toBe("enum");
    expect(columnType("票据类型")).toBe("enum");
    expect(columnType("入账")).toBe("bool");
    expect(columnType("凭证")).toBe("image");
    expect(columnType("客户")).toBe("text");
  });

  it("未知列名回退 text（后端新增列不会让整页报错）", () => {
    expect(columnType("未来才有的列")).toBe("text");
    expect(columnType("")).toBe("text");
  });
});

describe("金额", () => {
  it("分 → 千分位人民币、固定两位小数（复用 fmtAmount）；空值给破折号", () => {
    expect(formatMoney(123_456_700)).toBe("¥1,234,567.00");
    expect(formatMoney(123_456)).toBe("¥1,234.56");
    expect(formatMoney(0)).toBe("¥0.00");
    expect(formatMoney(null)).toBe("—");
    expect(formatMoney(undefined)).toBe("—");
  });
});

describe("日期本地化", () => {
  it("ISO 日期 → 中文年月日", () => {
    expect(formatDate("2026-11-25")).toBe("2026年11月25日");
    expect(formatDate("2026-01-05T10:00:00")).toBe("2026年1月5日");
  });

  it("空值给破折号；认不出的格式原样返回（不丢信息）", () => {
    expect(formatDate("")).toBe("—");
    expect(formatDate(null)).toBe("—");
    expect(formatDate("2026/11/25")).toBe("2026/11/25");
  });
});

describe("doc_kind 展示名", () => {
  const kinds = [
    { code: "receivable", display: "应收" },
    { code: "utility", display: "电费" },
  ];

  it("按服务端声明的展示名取", () => {
    expect(docKindLabel("utility", kinds)).toBe("电费");
  });

  it("空 code 与未知 code 一律「未分类」（旧「仓库」不得被当成 payable）", () => {
    expect(docKindLabel("", kinds)).toBe(UNCLASSIFIED_LABEL);
    expect(docKindLabel("warehouse", kinds)).toBe(UNCLASSIFIED_LABEL);
    expect(UNCLASSIFIED_LABEL).toBe("未分类");
  });
});

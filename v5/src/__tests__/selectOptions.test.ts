import { describe, expect, it } from "vitest";
import {
  filterOptions,
  findOption,
  isSameOptionValue,
  labelSegments,
  normalizeOptions,
} from "../components/selectOptions";

describe("normalizeOptions", () => {
  it("把字符串/数字数组统一成 value+label", () => {
    expect(normalizeOptions(["发票", 2026])).toEqual([
      { value: "发票", label: "发票", disabled: undefined },
      { value: 2026, label: "2026", disabled: undefined },
    ]);
  });

  it("保留对象数组的 value/label/disabled", () => {
    expect(normalizeOptions([{ value: "invoice", label: "发票", disabled: true }])).toEqual([
      { value: "invoice", label: "发票", disabled: true },
    ]);
  });

  it("allLabel 在最前面补空值项", () => {
    const options = normalizeOptions(["收", "付"], "全部");
    expect(options[0]).toEqual({ value: "", label: "全部", disabled: undefined });
    expect(options).toHaveLength(3);
  });

  it("原数组已带空值项时不再重复插入", () => {
    const options = normalizeOptions([{ value: "", label: "不选往来" }, "张三"], "不选往来");
    expect(options.filter((option) => option.value === "")).toHaveLength(1);
  });

  it("空输入不报错", () => {
    expect(normalizeOptions(undefined)).toEqual([]);
    expect(normalizeOptions(null)).toEqual([]);
  });
});

describe("filterOptions", () => {
  const options = normalizeOptions(["保定百佳纺织有限公司", "蠡县兴银", "Invoice"]);

  it("空查询返回全部", () => {
    expect(filterOptions(options, "")).toHaveLength(3);
    expect(filterOptions(options, "   ")).toHaveLength(3);
  });

  it("按标签包含匹配，忽略大小写与首尾空白", () => {
    expect(filterOptions(options, " 纺织 ").map((option) => option.label)).toEqual([
      "保定百佳纺织有限公司",
    ]);
    expect(filterOptions(options, "INVOICE").map((option) => option.label)).toEqual(["Invoice"]);
  });

  it("无匹配时返回空数组", () => {
    expect(filterOptions(options, "不存在")).toEqual([]);
  });

  it("不修改原数组", () => {
    filterOptions(options, "");
    expect(options).toHaveLength(3);
  });
});

describe("labelSegments", () => {
  it("无查询时整段不高亮", () => {
    expect(labelSegments("发票", "")).toEqual([{ text: "发票", hit: false }]);
  });

  it("切出命中的片段", () => {
    expect(labelSegments("保定百佳纺织", "百佳")).toEqual([
      { text: "保定", hit: false },
      { text: "百佳", hit: true },
      { text: "纺织", hit: false },
    ]);
  });

  it("重复命中全部切出", () => {
    expect(labelSegments("aXaXa", "x").map((segment) => segment.hit)).toEqual([
      false,
      true,
      false,
      true,
      false,
    ]);
  });
});

describe("isSameOptionValue / findOption", () => {
  it("null / undefined / 空串视为同一个空值", () => {
    expect(isSameOptionValue("", null)).toBe(true);
    expect(isSameOptionValue(undefined, "")).toBe(true);
    expect(isSameOptionValue(0, "")).toBe(false);
  });

  it("数字与字符串按显示值比较", () => {
    expect(isSameOptionValue(12, "12")).toBe(true);
  });

  it("findOption 找得到当前值", () => {
    const options = normalizeOptions([{ value: 1, label: "一" }]);
    expect(findOption(options, 1)?.label).toBe("一");
    expect(findOption(options, 2)).toBeNull();
  });
});

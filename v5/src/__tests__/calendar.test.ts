import { describe, expect, it } from "vitest";
import {
  isValidDateString,
  monthGrid,
  normalizeDateInput,
  parseDateString,
  shiftMonth,
  toDateString,
  todayString,
  weekdayLabels,
} from "../components/calendar";

describe("parseDateString", () => {
  it("解析合法日期为本地 Date", () => {
    const date = parseDateString("2026-10-30");
    expect(date?.getFullYear()).toBe(2026);
    expect(date?.getMonth()).toBe(9);
    expect(date?.getDate()).toBe(30);
  });

  it("拒绝不存在的日期与杂格式", () => {
    expect(parseDateString("2026-02-30")).toBeNull();
    expect(parseDateString("2026-13-01")).toBeNull();
    expect(parseDateString("2026/10/30")).toBeNull();
    expect(parseDateString("")).toBeNull();
  });

  it("isValidDateString 与 parse 一致", () => {
    expect(isValidDateString("2026-10-30")).toBe(true);
    expect(isValidDateString("2026-2-30")).toBe(false);
  });
});

describe("normalizeDateInput", () => {
  it("补零", () => {
    expect(normalizeDateInput("2026-1-3")).toBe("2026-01-03");
  });

  it("接受斜杠、点与紧凑写法", () => {
    expect(normalizeDateInput("2026/01/03")).toBe("2026-01-03");
    expect(normalizeDateInput("2026.1.3")).toBe("2026-01-03");
    expect(normalizeDateInput("20260103")).toBe("2026-01-03");
  });

  it("空串表示清空", () => {
    expect(normalizeDateInput("")).toBe("");
    expect(normalizeDateInput("   ")).toBe("");
  });

  it("非法输入返回 null（由调用方回退）", () => {
    expect(normalizeDateInput("2026-02-30")).toBeNull();
    expect(normalizeDateInput("明天")).toBeNull();
    expect(normalizeDateInput("2026-10")).toBeNull();
  });
});

describe("monthGrid", () => {
  it("固定 6×7 共 42 格，周日开头", () => {
    const grid = monthGrid(2026, 9);
    expect(grid).toHaveLength(6);
    expect(grid[0]).toHaveLength(7);
    expect(grid.flat()).toHaveLength(42);
    // 2026-10-01 是周四，网格从 2026-09-27（周日）开始
    expect(grid[0][0].date).toBe("2026-09-27");
    expect(grid[0][0].inMonth).toBe(false);
    expect(grid[0][4].date).toBe("2026-10-01");
    expect(grid[0][4].inMonth).toBe(true);
  });

  it("当月天数正确标记", () => {
    const cells = monthGrid(2026, 9).flat();
    expect(cells.filter((cell) => cell.inMonth)).toHaveLength(31);
    expect(cells.some((cell) => cell.date === "2026-10-31")).toBe(true);
  });

  it("闰年二月", () => {
    const cells = monthGrid(2028, 1).flat();
    expect(cells.filter((cell) => cell.inMonth)).toHaveLength(29);
    expect(cells.some((cell) => cell.date === "2028-02-29")).toBe(true);
  });
});

describe("shiftMonth / weekdayLabels", () => {
  it("跨年加减", () => {
    expect(shiftMonth(2026, 11, 1)).toEqual({ year: 2027, month: 0 });
    expect(shiftMonth(2026, 0, -1)).toEqual({ year: 2025, month: 11 });
  });

  it("表头从周日开始", () => {
    expect(weekdayLabels(0)).toEqual(["日", "一", "二", "三", "四", "五", "六"]);
  });
});

describe("toDateString / todayString", () => {
  it("按本地时区格式化，不因 UTC 偏移串日", () => {
    const date = new Date(2026, 9, 1);
    expect(toDateString(date)).toBe("2026-10-01");
    expect(todayString(new Date(2026, 0, 5))).toBe("2026-01-05");
  });
});

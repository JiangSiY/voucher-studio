import { describe, expect, it } from "vitest";
import { computePlacement, isRectVisible } from "../components/popover";

const viewport = { width: 1280, height: 800 };

function trigger(top: number, left = 100, width = 120, height = 27) {
  return { top, left, width, height, bottom: top + height };
}

describe("computePlacement", () => {
  it("下方放得下时向下展开，宽度对齐触发器", () => {
    const placement = computePlacement(trigger(40), { width: 120, height: 200 }, viewport);
    expect(placement.side).toBe("bottom");
    expect(placement.top).toBe(40 + 27 + 6);
    expect(placement.width).toBe(120);
    expect(placement.left).toBe(100);
  });

  it("下方放不下时翻到上方", () => {
    const placement = computePlacement(trigger(700), { width: 120, height: 260 }, viewport);
    expect(placement.side).toBe("top");
    expect(placement.top + 260).toBe(700 - 6);
  });

  it("两边都放不下时选空间大的一侧并限制高度", () => {
    const placement = computePlacement(trigger(300), { width: 120, height: 700 }, viewport);
    expect(placement.maxHeight).toBeLessThanOrEqual(473);
    expect(placement.maxHeight).toBeGreaterThan(0);
    expect(placement.top).toBeGreaterThanOrEqual(0);
  });

  it("内联单元格可以比触发器更宽，且不越过右边界", () => {
    const placement = computePlacement(
      trigger(100, 1180, 80),
      { width: 260, height: 200 },
      viewport,
      {
        minWidth: 260,
      },
    );
    expect(placement.width).toBe(260);
    expect(placement.left).toBe(1280 - 260 - 8);
  });

  it("不越过左边界", () => {
    const placement = computePlacement(trigger(100, 2), { width: 200, height: 100 }, viewport);
    expect(placement.left).toBe(8);
  });

  it("minHeight 保证极端情况下仍有最小高度", () => {
    const placement = computePlacement(
      trigger(790, 100, 120, 10),
      { width: 120, height: 300 },
      {
        width: 1280,
        height: 800,
      },
    );
    expect(placement.maxHeight).toBeGreaterThanOrEqual(96);
  });
});

describe("isRectVisible", () => {
  it("在视口内为真", () => {
    expect(isRectVisible(trigger(100), viewport)).toBe(true);
  });

  it("整体滚出视口为假", () => {
    expect(isRectVisible(trigger(-100), viewport)).toBe(false);
    expect(isRectVisible(trigger(900), viewport)).toBe(false);
  });
});

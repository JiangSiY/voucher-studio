// @vitest-environment node
/**
 * 附件图片候选路径与回退阶梯（纯逻辑）。
 *
 * 2026-09-23 缺陷后定口径：候选一律用**后端下发的绝对路径**（`fileAbs`），
 * 原样透传、不做任何分隔符替换；字段缺失按占位处理。
 * 批二起增强面退役，只保留原图候选。
 */
import { describe, expect, it } from "vitest";
import { candidatePaths, nextFallbackStep, pickCandidate } from "../useAttachmentFallback";

const ABS = "/Users/x/Library/Application Support/VoucherStudio/attachments";

describe("candidatePaths（绝对路径口径）", () => {
  it("绝对路径原样透传（不做任何分隔符替换，也不做归一化）", () => {
    const odd = "/Volumes/备份 盘/attachments/2026/08/x.jpg";
    expect(candidatePaths({ fileAbs: odd })).toEqual([odd]);
    expect(candidatePaths({ fileAbs: `${ABS}/2026/08/含 空格 & 符号.jpg` })).toEqual([
      `${ABS}/2026/08/含 空格 & 符号.jpg`,
    ]);
  });

  it("字段缺失 → 空数组（调用方显示占位，绝不自行拼路径）", () => {
    expect(candidatePaths({})).toEqual([]);
    expect(candidatePaths({ fileAbs: null })).toEqual([]);
  });
});

describe("pickCandidate / nextFallbackStep", () => {
  const a = { fileAbs: "a.jpg" };

  it("按步取候选，用尽返回 null（调用方显示占位）", () => {
    expect(pickCandidate(a, 0)).toBe("a.jpg");
    expect(pickCandidate(a, 1)).toBeNull();
    expect(pickCandidate(a, 99)).toBeNull();
  });

  it("失败步进不超过候选数（用尽后停在末值，避免越界）", () => {
    expect(nextFallbackStep(0, 1)).toBe(1);
    expect(nextFallbackStep(1, 1)).toBe(1);
  });
});

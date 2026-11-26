/**
 * 单据核销状态（P1）展示层口径：四态文案/语气/提示 + 未知值回退「—」。
 *
 * 能证什么：`docStatus*` 四个导出对**后端四个稳定 statusCode** 的映射逐字正确，
 * 未知/缺失/null 一律回退「—」（存量凭证没有单据时的现实情况），金额格式化同 `fmtAmount`。
 * 不能证什么：四个 code 的**判定阈值**在 Rust `documents::classify`（那里有服务层用例），
 * 本文件不重算金额，只守「前端不另写一套文案」。
 */
import { describe, expect, it } from "vitest";

import {
  DOC_STATUS_COLUMN,
  DOC_STATUS_EMPTY,
  DOC_STATUS_ORDER,
  docStatusAmount,
  docStatusHint,
  docStatusLabel,
  docStatusMeta,
  docStatusTone,
  isDocStatusCode,
} from "../docStatus";

describe("四态文案映射", () => {
  it("四个后端 code 的文案与语气", () => {
    expect(docStatusLabel("settled")).toBe("已结清");
    expect(docStatusLabel("overpaid")).toBe("多收待处理");
    expect(docStatusLabel("rounding")).toBe("待抹零");
    expect(docStatusLabel("open")).toBe("未结清");

    expect(docStatusTone("settled")).toBe("ok");
    expect(docStatusTone("overpaid")).toBe("danger");
    expect(docStatusTone("rounding")).toBe("warn");
    expect(docStatusTone("open")).toBe("info");
  });

  it("提示语解释判定口径（不写阈值以外的猜测）", () => {
    expect(docStatusHint("settled")).toContain("0.01 元");
    expect(docStatusHint("rounding")).toContain("2 元");
    expect(docStatusHint("overpaid")).toContain("超过");
    expect(docStatusHint("open")).toContain("未核销余额");
  });

  it("筛选用顺序＝欠款 → 抹零 → 多收 → 结清", () => {
    expect(DOC_STATUS_ORDER).toEqual(["open", "rounding", "overpaid", "settled"]);
  });

  it("列名常量就是「单据状态」", () => {
    expect(DOC_STATUS_COLUMN).toBe("单据状态");
  });
});

describe("未知值与存量数据回退「—」", () => {
  it("未知 code / null / undefined / 空串都不猜，回退占位", () => {
    for (const code of ["", "unknown", null, undefined]) {
      expect(docStatusLabel(code)).toBe(DOC_STATUS_EMPTY);
      expect(docStatusTone(code)).toBe("none");
      expect(docStatusMeta(code)).toBeNull();
      expect(isDocStatusCode(code)).toBe(false);
    }
  });

  it("未知值的提示说明「还没建单据」而不是报错", () => {
    expect(docStatusHint(null)).toContain("还没建单据");
  });

  it("白名单只认四个 code", () => {
    expect(isDocStatusCode("settled")).toBe(true);
    expect(isDocStatusCode("overpaid")).toBe(true);
    expect(isDocStatusCode("rounding")).toBe(true);
    expect(isDocStatusCode("open")).toBe(true);
    expect(isDocStatusCode("Settled")).toBe(false);
  });
});

describe("金额文案", () => {
  it("分 → ¥ + 千分位两位小数（与全仓 fmtAmount 同口径）", () => {
    expect(docStatusAmount(123_456)).toBe("¥1,234.56");
    expect(docStatusAmount(1)).toBe("¥0.01");
    expect(docStatusAmount(0)).toBe("¥0.00");
  });

  it("缺值显示「—」", () => {
    expect(docStatusAmount(null)).toBe(DOC_STATUS_EMPTY);
    expect(docStatusAmount(undefined)).toBe(DOC_STATUS_EMPTY);
  });
});

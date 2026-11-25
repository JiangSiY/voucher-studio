// @vitest-environment jsdom
/**
 * 单据类型常量与后端同源（2026-11-25 验收反馈补测）。
 *
 * 能证什么：前端 `DOC_TYPES` 与后端 `crates/voucher-core/src/services/biz.rs`
 * 的 `DOC_TYPES` 是同一组 9 个值。少了「合同」「发票」，界面上就永远录不进这两类，
 * 而列表却会显示「未分类」——这类不同源只有比对两处常量才发现得了。
 */
import { describe, expect, it } from "vitest";
import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { DOC_TYPES } from "../bizFields";

describe("单据类型常量", () => {
  it("与后端 DOC_TYPES 逐值同源（9 个值）", () => {
    const rs = readFileSync(
      resolve(process.cwd(), "crates/voucher-core/src/services/biz.rs"),
      "utf8",
    );
    const block = rs.match(/pub const DOC_TYPES: &\[&str\] = &\[([\s\S]*?)\];/);
    expect(block, "后端 DOC_TYPES 常量未找到").toBeTruthy();
    const names = [...block![1].matchAll(/DOC_TYPE_([A-Z_]+)/g)].map((m) => m[1]);
    // 后端用常量名，前端用中文值：靠 models/biz.rs 的映射把常量名翻成中文再比
    const models = readFileSync(
      resolve(process.cwd(), "crates/voucher-core/src/models/biz.rs"),
      "utf8",
    );
    const zh = names.map((n) => {
      const m = models.match(new RegExp(`pub const DOC_TYPE_${n}: &str = "([^"]+)"`));
      expect(m, `DOC_TYPE_${n} 未在 models/biz.rs 定义`).toBeTruthy();
      return m![1];
    });
    expect([...DOC_TYPES]).toEqual(zh);
  });

  it("包含批二新增的合同与发票", () => {
    expect(DOC_TYPES).toContain("合同");
    expect(DOC_TYPES).toContain("发票");
  });
});

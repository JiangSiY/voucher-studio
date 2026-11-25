// @vitest-environment jsdom
/**
 * OCR 字段警示（批四-F）：后端 `warnings` 必须在界面上看得见。
 *
 * 背景：后端 `ocr_fields::annotate_period_lock` 在日期落在已锁期间时**照填**日期，
 * 同时在返回值里追加 `{field:"date", code:"period_locked", message:"期间已锁，请确认"}`。
 * 前端此前完全没消费这个字段——等于「不静默拒填、但要让人确认」的拍板结论只落了一半。
 *
 * 能证什么：
 * - 有 warnings → 结果卡出现非阻断提示条，文案是后端 `message` 原文（不吞、不改写）；
 * - 有 warnings → 面板自动展开（默认折叠会让人看不到提示）；
 * - 无 warnings / 字段缺省 → 界面与以前完全一致（不出现空提示条、徽标不变）；
 * - 多条全部展示、`field/code` 相同只显示一条（去重）；
 * - 提示不阻断填单：「全部填入」仍可点。
 */
import { beforeEach, describe, expect, it } from "vitest";
import { mount } from "@vue/test-utils";
import { createPinia, setActivePinia } from "pinia";
import type { ExtractedFields, FieldWarning } from "../../api/client";
import OcrResultCard from "../OcrResultCard.vue";

function fields(over: Partial<ExtractedFields> = {}): ExtractedFields {
  return {
    date: "2026-09-05",
    amountCents: 123456,
    counterparty: "供电所",
    merchant: "国家电网",
    amountSource: "labeled",
    confidence: { date: "high", amount: "high", counterparty: "medium", merchant: "medium" },
    engine: "deepseek",
    statementList: false,
    ...over,
  };
}

const PERIOD_LOCKED: FieldWarning = {
  field: "date",
  code: "period_locked",
  message: "期间已锁，请确认",
};

function mountCard(extracted: ExtractedFields | null, fieldsBusy = false) {
  return mount(OcrResultCard, { props: { extracted, fieldsBusy } });
}

beforeEach(() => {
  setActivePinia(createPinia());
});

describe("OCR 字段警示（date / period_locked）", () => {
  it("有 warnings：显示后端原文，并自动展开面板", async () => {
    const wrapper = mountCard(fields({ warnings: [PERIOD_LOCKED] }));
    await wrapper.vm.$nextTick();

    const warn = wrapper.find("[data-ocr-warnings]");
    expect(warn.exists()).toBe(true);
    expect(warn.text()).toContain("期间已锁，请确认");
    expect(warn.find('[data-warn-field="date"]').exists()).toBe(true);
    expect(warn.find('[data-warn-code="period_locked"]').exists()).toBe(true);

    // 默认折叠会让人看不到提示 → 有警示时自动展开
    expect(wrapper.find(".cp-toggle").attributes("aria-expanded")).toBe("true");
    // 徽标里也带一条，折叠态一眼可见
    expect(wrapper.find(".cp-badge").text()).toContain("1 条提示");
  });

  it("提示不阻断填单：有警示时「全部填入」仍可点", async () => {
    const wrapper = mountCard(fields({ warnings: [PERIOD_LOCKED] }));
    const applyAll = wrapper.findAll("button").find((b) => b.text().includes("全部填入"));
    expect(applyAll).toBeTruthy();
    await applyAll!.trigger("click");
    expect(wrapper.emitted("applyAll")).toHaveLength(1);
  });

  it("无 warnings（含字段缺省）：界面与以前一致，不出现空提示条", async () => {
    for (const extracted of [fields(), fields({ warnings: [] })]) {
      const wrapper = mountCard(extracted);
      await wrapper.vm.$nextTick();
      expect(wrapper.find("[data-ocr-warnings]").exists()).toBe(false);
      expect(wrapper.find(".cp-badge").text()).toBe("识别到 4 项");
      // 没有警示时保持默认折叠，不打扰
      expect(wrapper.find(".cp-toggle").attributes("aria-expanded")).toBe("false");
    }
  });

  it("多条警示全部展示，同 field/code 去重后只显示一条", async () => {
    const wrapper = mountCard(
      fields({
        warnings: [
          PERIOD_LOCKED,
          PERIOD_LOCKED, // 后端两条路径拼接后的重复
          { field: "amount", code: "amount_review", message: "金额需复核" },
        ],
      }),
    );
    await wrapper.vm.$nextTick();

    const items = wrapper.findAll(".ext-warn-item");
    expect(items).toHaveLength(2);
    expect(items.map((i) => i.text())).toEqual(["期间已锁，请确认", "金额需复核"]);
    expect(wrapper.find(".cp-badge").text()).toContain("2 条提示");
  });

  it("空 message 不渲染（避免出现只有图标的空行）", async () => {
    const wrapper = mountCard(
      fields({ warnings: [{ field: "date", code: "period_locked", message: "" }] }),
    );
    await wrapper.vm.$nextTick();
    expect(wrapper.find("[data-ocr-warnings]").exists()).toBe(false);
  });
});

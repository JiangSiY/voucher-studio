// @vitest-environment jsdom
/**
 * UI-H2：弹层卸载时焦点必须归还触发元素。
 * ModalHost 用 v-if 挂载 Dialog，关闭时 `open` 从未变 false，只能靠 onBeforeUnmount 归还。
 */
import { afterEach, describe, expect, it } from "vitest";
import { mount } from "@vue/test-utils";
import { nextTick } from "vue";
import Dialog from "../Dialog.vue";

afterEach(() => {
  document.body.replaceChildren();
});

describe("Dialog 焦点归还", () => {
  it("打开时焦点进入卡片，卸载时回到触发按钮", async () => {
    const trigger = document.createElement("button");
    trigger.textContent = "设置";
    document.body.append(trigger);
    trigger.focus();

    const wrapper = mount(Dialog, {
      props: { open: true, title: "设置" },
      attachTo: document.body,
    });
    await nextTick();
    expect(document.activeElement?.classList.contains("modal-card")).toBe(true);

    wrapper.unmount();
    expect(document.activeElement).toBe(trigger);
  });

  it("触发按钮已被移除时不抛错", async () => {
    const trigger = document.createElement("button");
    document.body.append(trigger);
    trigger.focus();
    const wrapper = mount(Dialog, {
      props: { open: true, title: "设置" },
      attachTo: document.body,
    });
    await nextTick();
    trigger.remove();
    expect(() => wrapper.unmount()).not.toThrow();
  });
});

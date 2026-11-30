// @vitest-environment jsdom
/** UI-M9/M14：登录失败必须可被读屏播报；主按钮对比度用 accent-fill。 */
import { afterEach, describe, expect, it, vi } from "vitest";
import { flushPromises, mount } from "@vue/test-utils";
import LoginPage from "../LoginPage.vue";

const login = vi.fn().mockRejectedValue(new Error("密码不正确，还可尝试 4 次"));
vi.mock("../../stores/session", () => ({
  useSessionStore: () => ({
    needsSetup: false,
    loggedIn: false,
    refresh: vi.fn().mockResolvedValue(undefined),
    login,
    setup: vi.fn(),
    logout: vi.fn(),
  }),
}));
vi.mock("vue-router", () => ({
  useRoute: () => ({ query: {} }),
  useRouter: () => ({ replace: vi.fn() }),
}));

afterEach(() => {
  vi.clearAllMocks();
  document.body.replaceChildren();
});

describe("登录页错误播报", () => {
  it("失败后出现 role=alert，并把输入标记为 aria-invalid", async () => {
    const wrapper = mount(LoginPage, { attachTo: document.body });
    await flushPromises();
    await wrapper.find('input[type="password"]').setValue("12345678");
    await wrapper.find("form").trigger("submit");
    await flushPromises();

    const alert = wrapper.find('[role="alert"]');
    expect(alert.exists()).toBe(true);
    expect(alert.text()).toContain("密码不正确");
    expect(wrapper.find('input[type="password"]').attributes("aria-invalid")).toBe("true");
  });
});

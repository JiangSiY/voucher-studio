// @vitest-environment node
/** 品牌/标题/隐私文案的静态守卫（审计 M8/M12/M13）。 */
import { describe, expect, it } from "vitest";
import { repoFile } from "./helpers/designGuard";

describe("品牌、标题与隐私文案", () => {
  it("全站用户可见名统一「凭证中心」，浏览器标题按路由更新", () => {
    expect(repoFile("src/pages/LoginPage.vue")).toContain("凭证中心");
    expect(repoFile("index.html")).toContain("<title>凭证中心</title>");
    expect(repoFile("public/manifest.webmanifest")).toContain('"name": "凭证中心"');
    const router = repoFile("src/router/index.ts");
    expect(router).toContain("afterEach");
    expect(router).toContain("凭证中心");
  });

  it("隐私文案不再声称所有数据只在本机，明确 OCR/WebDAV 的去向", () => {
    const login = repoFile("src/pages/LoginPage.vue");
    expect(login).toContain("OCR");
    expect(login).toContain("WebDAV");
    expect(login).not.toContain("数据留在这台机器上");
    expect(login).toContain("background: var(--accent-fill)");
  });

  it("帮助页与密钥页不再写四个页签/只写钥匙串", () => {
    expect(repoFile("src/components/dialogs/HelpDialog.vue")).toContain("七个页签");
    const secrets = repoFile("src/components/settings/SecretsTab.vue");
    expect(secrets).toContain("config/secrets.json");
  });
});

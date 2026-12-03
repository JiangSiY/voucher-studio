import { expect, test } from "@playwright/test";

async function createDraft(page: import("@playwright/test").Page): Promise<string> {
  const response = await page.request.post("/api/documents", {
    data: {
      docDate: "2026-10-31",
      docKind: "invoice",
      direction: "receivable",
      bizType: "工商业安装款",
      amountCents: 123400,
      summary: "e2e draft",
    },
  });
  expect(response.ok()).toBeTruthy();
  const doc = (await response.json()) as { docNo: string };
  expect(doc.docNo).toBeTruthy();
  const upload = await page.request.post(`/api/documents/${doc.docNo}/attachments`, {
    headers: { "x-file-name": "e2e.png", "content-type": "image/png" },
    data: Buffer.from(
      "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAFgwJ/lK3Q6wAAAABJRU5ErkJggg==",
      "base64",
    ),
  });
  expect(upload.ok()).toBeTruthy();
  return doc.docNo;
}

test("all pages render without console errors", async ({ page }) => {
  const errors: string[] = [];
  page.on("console", (message) => {
    if (message.type() === "error") errors.push(message.text());
  });
  page.on("pageerror", (error) => errors.push(error.message));

  for (const [path, heading] of [
    ["/workbench", "工作台"],
    ["/documents", "单据"],
    ["/funds", "资金"],
    ["/parties", "往来"],
    ["/projects", "项目"],
    ["/meters", "电表"],
    ["/accounting", "会计"],
    ["/settings", "设置"],
  ] as const) {
    await page.goto(path);
    await expect(page.getByRole("heading", { level: 1 })).toContainText(heading);
  }
  expect(errors).toEqual([]);
});

test("document can be reviewed, archived and voided", async ({ page }) => {
  const docNo = await createDraft(page);
  await page.goto(`/documents?detail=${docNo}`);
  const drawer = page.locator(".p-drawer");
  await expect(drawer).toBeVisible();
  await expect(drawer.locator(".p-status").first()).toHaveText("草稿");

  await drawer.getByRole("button", { name: "复核", exact: true }).click();
  await expect(drawer.locator(".p-status").first()).toHaveText("已复核");

  await drawer.getByRole("button", { name: "归档", exact: true }).click();
  await expect(drawer.locator(".p-status").first()).toHaveText("已归档");

  page.once("dialog", (dialog) => dialog.accept());
  await drawer.getByRole("button", { name: "作废", exact: true }).click();
  await expect(drawer.locator(".p-status").first()).toHaveText("已作废");
  await expect(drawer.getByRole("button", { name: "复核" })).toBeDisabled();
});

test("archived document rejects inline editing in the table", async ({ page }) => {
  const docNo = await createDraft(page);
  await page.goto(`/documents?detail=${docNo}`);
  const drawer = page.locator(".p-drawer");
  await expect(drawer).toBeVisible();

  await drawer.getByRole("button", { name: "复核", exact: true }).click();
  await expect(drawer.locator(".p-status").first()).toHaveText("已复核");
  await drawer.getByRole("button", { name: "归档", exact: true }).click();
  await expect(drawer.locator(".p-status").first()).toHaveText("已归档");
  await expect(drawer.getByRole("button", { name: "保存", exact: true })).toBeDisabled();
  await drawer.getByRole("button", { name: "关闭", exact: true }).click();

  let patched = false;
  page.on("request", (request) => {
    if (request.method() === "PATCH" && request.url().includes("/api/documents/")) patched = true;
  });

  await page.getByLabel("全局搜索").fill(docNo);
  const row = page.locator(".p-table tbody tr").filter({ hasText: docNo });
  await expect(row).toBeVisible();
  await row.locator("td").filter({ hasText: "e2e draft" }).first().click();

  await expect(page.locator(".p-toast")).toContainText("已归档单据只读");
  await expect(page.locator(".p-cell-input")).toHaveCount(0);
  expect(patched).toBe(false);
});

test("inline edit failure rolls the cell back", async ({ page }) => {
  const docNo = await createDraft(page);
  await page.goto("/documents");
  await page.getByLabel("全局搜索").fill(docNo);
  const row = page.locator(".p-table tbody tr").filter({ hasText: docNo });
  await expect(row).toBeVisible();

  await page.route("**/api/documents/*", (route) => {
    if (route.request().method() !== "PATCH") return route.continue();
    return route.fulfill({
      status: 409,
      contentType: "application/json",
      body: JSON.stringify({
        code: "conflict",
        message: `document ${docNo} is archived and cannot be edited`,
      }),
    });
  });

  const cell = row.locator("td").filter({ hasText: "e2e draft" }).first();
  await cell.click();
  const input = row.locator(".p-cell-input");
  await input.fill("改过的摘要");
  await input.press("Enter");

  await expect(page.locator(".p-toast")).toContainText("保存失败");
  await expect(row).toContainText("e2e draft");
  await expect(row).not.toContainText("改过的摘要");
});

test("settings exposes password, WebDAV and archive restore", async ({ page }) => {
  await page.goto("/settings");
  await page.getByText("认证与会话").click();
  const authDialog = page.getByRole("dialog", { name: "认证与会话" });
  await expect(authDialog).toContainText("连续 5 次密码错误会锁定 5 分钟");
  await authDialog.getByRole("button", { name: "关闭", exact: true }).last().click();

  await page.getByRole("button", { name: /备份与恢复/ }).click();
  await page.getByRole("button", { name: /WebDAV 配置/ }).click();
  const dialog = page.getByRole("dialog", { name: "WebDAV 配置" });
  await expect(dialog).toContainText("坚果云");
  await dialog.getByRole("button", { name: "取消", exact: true }).click();

  await expect(page.getByText("归档文件")).toBeVisible();
});

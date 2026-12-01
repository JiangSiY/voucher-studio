import { expect, test } from "@playwright/test";

async function createDraft(page: import("@playwright/test").Page): Promise<string> {
  const response = await page.request.post("/api/documents", {
    data: {
      docDate: "2026-10-31",
      docKind: "invoice",
      direction: "receivable",
      bizType: "工商业安装款",
      amountCents: 9800,
      summary: "e2e mobile",
    },
  });
  expect(response.ok()).toBeTruthy();
  const docNo = ((await response.json()) as { docNo: string }).docNo;
  const upload = await page.request.post(`/api/documents/${docNo}/attachments`, {
    headers: { "x-file-name": "e2e.png", "content-type": "image/png" },
    data: Buffer.from(
      "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAFgwJ/lK3Q6wAAAABJRU5ErkJggg==",
      "base64",
    ),
  });
  expect(upload.ok()).toBeTruthy();
  return docNo;
}

test.use({ viewport: { width: 390, height: 844 } });

test("mobile navigation and read-only document flow", async ({ page }) => {
  await page.goto("/workbench");
  const nav = page.locator(".p-mobile-nav");
  await expect(nav).toBeVisible();
  await expect(page.locator(".p-side")).toBeHidden();

  await nav.getByRole("button", { name: "单据" }).click();
  await expect(page).toHaveURL(/\/documents/);
  await expect(page.getByRole("heading", { level: 1 })).toContainText("单据");
  await expect(page.getByRole("button", { name: /新建单据/ })).toBeHidden();

  const docNo = await createDraft(page);
  await page.goto(`/documents?detail=${docNo}`);
  const drawer = page.locator(".p-drawer");
  await expect(drawer).toBeVisible();
  await expect(drawer.locator(".p-status").first()).toHaveText("草稿");

  // No inline editing on mobile: drawer fields are readonly, but status actions remain.
  await expect(drawer.locator("input[readonly]").first()).toBeVisible();

  await drawer.getByRole("button", { name: "复核", exact: true }).click();
  await expect(drawer.locator(".p-status").first()).toHaveText("已复核");
  await drawer.getByRole("button", { name: "归档", exact: true }).click();
  await expect(drawer.locator(".p-status").first()).toHaveText("已归档");

  page.once("dialog", (dialog) => dialog.accept());
  await drawer.getByRole("button", { name: "作废", exact: true }).click();
  await expect(drawer.locator(".p-status").first()).toHaveText("已作废");
});

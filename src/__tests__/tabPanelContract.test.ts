// @vitest-environment node
/** UI-M10：有 role=tab 的地方必须有 role=tabpanel 与 aria-controls。 */
import { describe, expect, it } from "vitest";
import { repoFile } from "./helpers/designGuard";

const FILES = [
  "src/pages/SettingsPage.vue",
  "src/components/dialogs/ExportDialog.vue",
  "src/pages/AccountingViewsPage.vue",
  "src/pages/ReconcilePage.vue",
  "src/pages/PrintCenterPage.vue",
  "src/components/ledger/LedgerImportDialog.vue",
];

describe("Tab 面板语义", () => {
  it("六组 tablist 都有 tabpanel 与 aria-controls", () => {
    for (const file of FILES) {
      const src = repoFile(file);
      expect(src, `${file} 缺 role=tabpanel`).toContain('role="tabpanel"');
      expect(src, `${file} 缺 aria-controls`).toContain("aria-controls");
      expect(src, `${file} 缺 aria-labelledby`).toContain("aria-labelledby");
    }
  });
});

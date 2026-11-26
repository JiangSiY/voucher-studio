# P4-g 凭证详情显示 OCR 警示（t64）——真机取证

## 环境（临时库 + 临时端口，未碰生产库与 8787）
- 后端：`CARGO_TARGET_DIR=/tmp/t64-target cargo build -p center-server`（含 t62 `b13038f` 的 warnings 派生）
- 启动：`CENTER_DATA_DIR=/tmp/t64-data CENTER_ADDR=127.0.0.1:8792 CENTER_PASSWORD=t64pass123 CENTER_SECRETS_FILE=/tmp/t64-data/secrets.json CENTER_WEB_DIR=<repo>/dist`
- 健康：`GET /api/health` → `{"ok":true,"version":"0.25.0"}`；登录 `POST /api/auth/login` → `{"ok":true}`
- 前端：`npm run build` 后的 `dist/`（本次改动已编入）

## 造数与后端原文
1. `lock_period {"period":"2026-11"}` → `null`（锁定 2026-11）
2. `create_memo_voucher` → 凭证 `2026-11-18-01`（id 1，金额 88000 分，日期落在已锁月）
3. `get_voucher {"id":1}` → `warnings: [{"code":"period_locked","field":"date","message":"期间已锁，请确认"}]`

## 浏览器实测（playwright，`http://127.0.0.1:8792/?v=t64#/data`）
- **有警告**：展开该凭证右栏 → 警示区文本 = 「1 条提示 不影响保存，请自行确认。• 期间已锁，请确认」
  - 文案与 `get_voucher` 返回的 `message` **逐字一致**（前端没有第二套措辞）
  - 区域为**一个** `.callout.warning.ed-warn`（不弹窗、不打断输入）
  - 截图 `01-有警告-期间已锁.png`
  - 注：该凭证同时命中既有的「封账」规则（`list_period_locks` → 2026-11），所以页面顶部还有一条封账 callout、保存按钮因**封账**而禁用——这与 warnings 无关（warnings 自身只提示；无封账时保存照常，见用例「警告不阻断保存」）。
- **无警告**：`unlock_period {"period":"2026-11"}` 后 `get_voucher` → `warnings: []`；刷新后
  - `.ed-warn` 数量 = **0**，`.callout` 数量 = **0**（不占位、不留空白）
  - 保存按钮 `disabled = false`
  - 截图 `02-无警告-不占位.png`

## 用例（`npm run test` 实跑 61 文件 389 例；本单新增 1 文件 4 例）
`src/components/voucher/__tests__/voucherEditorWarnings.test.ts`（`// @vitest-environment jsdom`）：
1. 1 条警告 → 渲染 1 行、文案逐字等于后端 `message`、无折叠按钮、标题「1 条提示」
2. 0 条警告 → `warnings: []` 与 `warnings` 缺省两种都不渲染该区、页面不含「条提示」
3. 2 条警告 → **只有 1 个**提示区、「2 条提示」、两行文案按序、点「收起」只隐藏明细（数量仍在）、再点恢复
4. 警告不阻断保存 → 改金额后保存按钮可用、点下去 `updateVoucher` 真的被调用 1 次、提示仍在

## 门禁
`npm run typecheck` 0；`npm run lint` 0；`npm run format:check` → All matched files use Prettier code style!；
`npm run test` → 61 文件 389 例全过；`npm run build` → ✓ built in 1.33s。

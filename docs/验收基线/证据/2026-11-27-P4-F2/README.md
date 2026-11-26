# P4-k 修 F2：「期间已锁」从死角救回——并进封账那一条（t70）

## 结论先说
- 已封账 + `period_locked`：页面**只有一条**提示（封账 callout），里面追加一句
  「（该日期由 OCR 识读填入，请核对是否应落在已封账期间）」。API 有、页面也看得见，
  不再出现 P4-h 那种「过滤成永远不可见」的死角。
- 未封账（或表单里把日期改到未锁月份）+ `period_locked`：该条**独立显示**在警示区。
- 其它 code 的警告不受影响，仍在警示区。

## 环境（临时库 + 临时端口，未碰生产库与 8787）
- 后端：`CARGO_TARGET_DIR=/tmp/t70-target cargo build -p center-server`（50.98s）
- 启动：`CENTER_DATA_DIR=/tmp/t70-data CENTER_ADDR=127.0.0.1:8791 CENTER_PASSWORD=t70pass123 CENTER_SECRETS_FILE=/tmp/t70-data/secrets.json CENTER_WEB_DIR=<repo>/dist`
- 健康 `{"ok":true,"version":"0.25.0"}`；登录 `{"ok":true}`
- 前端：`npm run build`（本改动已编入）

## 造数（关键在于「日期确实是 OCR 填进去的」）
后端只在**日期被 OCR 改过**时才派生该警告（`ocr_fields::date_came_from_ocr_conn`：`ocr_fill`
快照的 payload 日期与其后状态不同）。真机没有可跑的 OCR 引擎，故按同一判据在临时库里
补一条 `ocr_fill` 快照（只动 `/tmp/t70-data/voucher.db`，生产库无关）：

1. 凭证 1：先建 `2026-10-05`，解锁 2026-11 后把日期改到 `2026-11-18`，再锁回 2026-11；
   `snapshots` 末位补 `ocr_fill` 一条、其 payload 日期写 `2026-10-05`
   → `get_voucher` 返回 `warnings:[{"code":"period_locked","field":"date","message":"期间已锁，请确认"}]`
2. 凭证 2：`2026-08-01` → `2026-09-10`（未锁月），同样补 `ocr_fill` 快照 → `warnings: []`
   （后端只在日期落在锁住月份时才提示，这条用来确认「无警告时不占位」）

## 浏览器实测（playwright，`http://127.0.0.1:8791/?v=t70#/data`，密码 `t70pass123`）
### ① 封账 + period_locked（凭证 1，日期 2026-11-18）
页面 `.callout` 实际文字（原样抄录，两行是同一个提示区）：

```
2026-11 已封账，该凭证不可修改。 如确需调整，请先到「设置 → 凭证参数 → 期间管理」解锁
（解锁意味着该月数据可能需要重新导出）。
期间已锁，请确认（该日期由 OCR 识读填入，请核对是否应落在已封账期间）
```

- `[data-lock-ocr]` 存在、`[data-warnings]` **不存在** → 只有一条提示，没有第二块
- 页面上不出现 `period_locked` 代码字样
- 截图 `01-封账时合并成一条-含OCR说明.png`

### ② 未封账 + period_locked（同一凭证，把表单日期改成 2026-10-05）
- 封账 callout 消失；警示区出现，文字：

```
1 条提示 不影响保存，请自行确认。
• 期间已锁，请确认
```

- 截图 `02-未封账时独立警示区.png`
- 说明：日期是**服务端**的 2026-11-18 在锁住月份（警告因此仍在），封账判定看的是**表单**里的月份，
  两者不同就是这条独立提示的用武之地。

## 用例（`npm run test` 实跑 61 文件 393 例；该文件 8 例）
`src/components/voucher/__tests__/voucherEditorWarnings.test.ts`：
1. 封账 + `period_locked` → 只有一条提示、含「OCR 识读填入」、不出现第二块、无代码字样
2. 封账 + 其它 code → 封账一条 + 该条一条（共两条）
3. 未封账 + `period_locked` → 独立警示区一条、文案等于后端 message
4. 封账但无任何警告 → 不占位（没有 OCR 那句、也没有警示区）

## 门禁
`npm run typecheck` 0；`npm run test` 61 文件 393 例全过；`npm run lint` 0；
`npm run format:check` → All matched files use Prettier code style!；`npm run build` → ✓ built in 1.35s。

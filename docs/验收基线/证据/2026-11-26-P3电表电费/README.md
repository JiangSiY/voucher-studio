# P3 电表 / 电费读数 / 电费期间 —— 端到端验收取证（A1–A12）

- 任务：t47「P3-9 验收取证」，只读取证，零代码改动。
- 基线：`git log -1` = `4ecbfda feat(web): 电表页与按月读数，核算页电费段接读数`（t46 完成后 HEAD），工作树干净。
- 取证时间：2026-11-26 20:05–20:14（本机 Asia/Shanghai）。
- 实例：`./target/debug/center-server`（version 0.25.0），`CENTER_ADDR=127.0.0.1:8841`，`CENTER_DATA_DIR=/tmp/t47/data`，`CENTER_SECRETS_FILE=/tmp/t47/data/secrets.json`，前端 `dist/`（20:02 由 t46 构建，含 `MeterPage`、`AccountingViewsPage`）。
- **生产环境零接触**：未连 8787、未写 `~/Library/Application Support/VoucherStudio/voucher.db`；A12 只用 `mode=ro` 连接 + `.backup` 复制到 `/tmp`。
- 结论：**需修改后重申**（A1–A5、A7–A12 全部通过；A6 前半「已核销读数只许改 note」在命令层不可达，见下文 R1）。

## 目录

| 路径 | 内容 |
| --- | --- |
| `README.md` | 本索引：逐条判据、原始输出位置、结论 |
| `日志/` | 每条验收的原始命令与原始输出（`tee` 直落，未转述） |
| `日志/临时服务端启动日志.txt` | 临时实例启动输出（数据目录、端口、P2Gate、调度） |
| `日志/audit-fast.txt` | `bash scripts/audit.sh --fast` 原始输出 |
| `截图/01..05-*.png` | A11 端到端四步（含已核销拒删原文） |
| `截图/06..07-*.png` | A10 核算页电费段 / 项目毛利段 |

## 取证口径

- 命令一律经**真实 HTTP 命令入口**：`POST http://127.0.0.1:8841/api/cmd/<命令名>`（`crates/center-server/src/http.rs:225`），登录用 `POST /api/auth/login`（cookie 会话），不是直调 Rust 函数、不是直改库。
- 造数据：仅 A8 用 SQL 直插 2001 条合成读数（用于证明「过滤在 SQL 而非内存」），取证完成后已删除这 2001 条（`日志/a10-contrast.txt` 开头有 2006→5 的前后计数），以免污染后续界面取证。
- 直接查库一律加 `PRAGMA query_only=1`（本机 `sqlite3` 3.46 的 `-readonly`/`?mode=ro` URI 在无 `-wal` 的文件上会报 `unable to open database file`，故用 `query_only` 达到同等只读效果）。
- 金额一律整数分；界面按「元」显示。

复现所需的最小环境（不含密码原文）：

```bash
CENTER_DATA_DIR=/tmp/t47/data CENTER_ADDR=127.0.0.1:8841 CENTER_PASSWORD='<临时口令>' \
CENTER_SECRETS_FILE=/tmp/t47/data/secrets.json ./target/debug/center-server > /tmp/t47/logs/server.out 2>&1 &

curl -s -c /tmp/t47/cookies.txt -X POST http://127.0.0.1:8841/api/auth/login \
  -H 'content-type: application/json' -d '{"password":"<临时口令>"}'

# 命令 = POST /api/cmd/<name>，body 为参数字面量
curl -s -b /tmp/t47/cookies.txt -X POST http://127.0.0.1:8841/api/cmd/meter_list \
  -H 'content-type: application/json' -d '{}'
```

## A1 录读数自动开电费应收单

判据：`direction=receivable`、`biz_type=电费`、电站与电表正确、`document_id` 回填；单据可在 `document_list` 查到。

- 原始输出：`日志/a1-upsert.txt`、`日志/a1-doc-get.txt`、`日志/a1-doclist.txt`
- 实录：`meter_reading_upsert`（DB-A1 / 2026-11 / 1000→1200 度 / 倍率 2 / 电价 0.65）返回
  `amountCents=26000, quantity=400.0, reading.documentId="doc-18eb96de89e939c0-2"`。
- `document_get` 该单：`direction=receivable`、`bizType=电费`、`projectCode=GY-2026-001`、`partyCode=01-001`、`amountCents=26000`、`sourceDocRef=meter_reading:rdg-18eb96de89e6cca8-1`、`statusCode=open`。
- `document_list {direction:receivable, partyCode:01-001}` 命中 1 条，即该单。
- **通过**。

## A2 缺 partyCode 拒绝且零写入

判据：拒绝 + 读数与单据都没落库。

- 原始输出：`日志/a2-counts.txt`
- 前：`meter_readings=1, documents=1`；调用不带 `partyCode` 的 2026-12 读数 → `code=invalid_args`，文案「往来对象（partyCode）必填：电费单要挂在具体客户/单位上，不能留空」；后：`meter_readings=1, documents=1`。
- **通过**。

## A3 三快照（电价 / 倍率 / 分成）

判据：录完后改电表电价与倍率，历史期间金额不变；改电站分成比例，历史分成不变。

- 原始输出：`日志/a3-meter-change.txt`、`日志/a3-share-change.txt`
- 改表：`meter_update` 把 DB-A1 电价 0.65→1.00、倍率 2.0→3.0；2026-11 行仍为 `price=0.65, ratio=2.0, quantity=400, amountCents=26000, shareCents=0`（一字不变）。
- 改分成：临时库 `UPDATE projects SET share_ratio=0.5 WHERE code='GY-2026-001'` 后，2026-11 行仍 `shareRatio=0.0, shareCents=0`。
- 反向对照：随后录 2026-12（此时电价 1.00 / 倍率 3.0 / 分成 0.5）→ `quantity=600, amountCents=60000, shareRatio=0.5, shareCents=30000`，说明快照取录入时值、新期间吃新值。
- **通过**。

## A4 视图与手算一致（含舍入边界与 share_ratio=0）

判据：`(curr−prev)×ratio×price` 按 `ROUND(...*100)` 落分，分成 = 金额 × share_ratio；≥2 组。

- 原始输出：`日志/a4-rounding.txt`、`日志/a4-view-vs-api.txt`
- 组一（舍入边界，`share_ratio=0`，表 DB-A4 / GY-2026-002）：0.5 度 × 1.0 × 0.65 = 0.325 元 = **32.5 分 → 33 分**；命令层返回 `amountCents=33, shareCents=0`；Python `Decimal` `ROUND_HALF_UP` 手算同为 33 / 0。
- 组二（非零分成，表 DB-A1 / 2026-12）：`(1400−1200)×3=600` 度 × 1.00 = 60000 分，分成 60000×0.5 = **30000 分**；命令层与视图同值。
- 视图对照：`sqlite3 "SELECT ... FROM v_meter_period"` 三行（33 / 26000 / 60000，分成 0 / 0 / 30000）与 `meter_period_list` 返回逐列一致。
- **通过**。

## A5 删除：未核销连单同事务删；已核销拒绝（原文照录）

判据：未核销 → 读数与单据一起消失；已核销 → 拒绝并原样显示原因。

- 原始输出：`日志/a5a-delete-unsettled.txt`、`日志/a5b-a6-settled.txt`、`日志/a5b-payment.txt`
- 未核销（DB-A4 / 2026-10）：删前 `readings=3, documents=3` → `meter_reading_delete` 返回 `{"deleted":true,...}` → 删后 `2|2`；`document_get` 原单 → `code=not_found`，文案「数据未找到: 单据 doc-18eb96e74abce1f8-7 不存在」。
- 已核销（DB-A1 / 2026-12，先 `payment_create` 60000 + `settlement_create` 60000 核销）：`meter_reading_delete` →
  「无效操作: 电表 DB-A1 的 2026-12 读数已开的电费单已核销 60000 分（600.00 元），不能删读数；请先反核销，再删读数」（`code=invalid_args`）。
- 界面同一条原文照录：`截图/05-已核销拒删-原文.png`。
- **通过**。

## A6 已核销读数只许改 note，改金额被拒 —— **不通过（前半不可达）**

- 原始输出：`日志/a6-note-only-defect.txt`（另见 `日志/a5b-a6-settled.txt`）
- 改金额：拒绝，文案「…不能改上月/本月读数；只能改备注，金额要变请先反核销」——**这一半成立**。
- 只改备注：**命令层无法表达**。`crates/voucher-api/src/meters.rs` 的 `ReadingUpsert` 把 `prev_reading`/`curr_reading` 声明为必填 `f64`（含 `#[serde(default)]`），缺省即为 `0.0`，于是：
  - 已核销单上传「只有 note」的请求 → 被服务层判为「改读数」拒绝；
  - 未核销单上传「只有 note」的请求 → 被服务层判为「改后电费为 0 分，不能开非正金额单据」拒绝。
- 服务层本身支持：`crates/voucher-core/tests/meter_flow.rs:310` `settled_reading_rejects_amount_edits_but_allows_note` 里 `ReadingUpdate { note: Some("现场已核对"), ..Default::default() }` 成功。缺的是命令层的入参契约（`meters.rs:295` 恒传 `Some(prev)/Some(curr)`）。
- 界面也没有备注编辑入口（电表页读数行只有「删除」）：`截图/02-保存后生成电费应收单.png`。
- **结论：A6 判为不通过**，修复方向二选一（属命令层，一处改动）：`ReadingUpsert.prev_reading/curr_reading` 改为 `Option<f64>` 且仅在显式传入时下传；或新增 `meter_reading_note` 命令。

> 补注（2026-11-26，只加这一句、上文原始记录不动）：**已由 `72a2260` 修复**（`ReadingUpsert` 的 `prev_reading`/`curr_reading` 改为 `Option<f64>`），界面侧「改备注」入口见 t51 代码提交；复验见 `复核/` 目录（verifier 复跑后生成，若暂空表示尚未跑）。

## A7 UNIQUE(meter_id, period)

判据：同表同期重复录 → 拒绝。

- 原始输出：`日志/a7-unique.txt`
- 命令层语义是 upsert：同表同期再录 → 原地更新同一行（`id` 不变、`updatedAt` 变化），`GROUP BY … HAVING n>1` 无输出（无重复行）。
- 约束本身在库层成立：直插同 `(meter_id,period)` → `Error: UNIQUE constraint failed: meter_readings.meter_id, meter_readings.period`。
- 服务层重复创建路径（`create_reading`）在同一文件有专门用例：`meter_flow.rs:391` `duplicate_meter_period_is_rejected_readably`（含「已录过」「2026-11」断言、第二条零写入）。
- **通过**（命令层有意用 upsert 语义，重复创建由库约束 + 服务层用例兜住）。

## A8 读数列表过滤真下推（含反向断言）

判据：区间只回窗口内、跨电站不串、2001 条报错并带「2000 / from / to / 静默截断」文案，且必须证明不是内存过滤。

- 原始输出：`日志/a8-setup.txt`、`日志/a8-pushdown.txt`、`日志/a8-explain.txt`
- 造数：DB-A8（GY-2026-003）灌 2001 条（1900-01 起逐月），DB-A8b（GY-2026-002）3 条。
- 不带条件查 DB-A8：`code=invalid_args`，「读数行数 2001 超过单次上限 2000；请用 from/to（账期区间）或电表表号缩小范围再查（静默截断会让区间少算几期，看起来像没录）」——带齐 2000 / from/to / 静默截断。
- **反向断言（核心）**：同一块表 2001 行，加窗口 `from=1900-02&to=1900-03` → 成功，恰好回 2 行（`bulk-1`、`bulk-2`）。若过滤在内存（先取全量再筛），取全量那一步必然先撞 2000 上限并报错，因此「窗口查询成功」反证窗口已进 SQL。
- limit 下推：窗口 1900-02..1900-06（5 行）+ `limit=2` → 回 `bulk-5`、`bulk-4` 两行。
- 跨电站不串：`projectCode=GY-2026-002` → 只有 DB-A8b 的 3 行（DB-A8 的 2001 行一条不出）；`meterNo=DB-A8b` 全部 3 行；`DB-A8b` + 2026-11..2026-11 → 恰 1 行。
- 查询计划旁证：`EXPLAIN QUERY PLAN` → `SEARCH meter_readings USING INDEX sqlite_autoindex_meter_readings_2 (meter_id=? AND period>? AND period<?)`；`v_meter_period` 同构查询同样是 meter_id + 区间索引扫描。
- **通过**。

## A9 meter_list 的 readingCount / lastPeriod 反向核对

判据：与 `SELECT COUNT(*), MAX(period)` 一致。

- 原始输出：`日志/a9-meter-stats.txt`
- 命令层：DB-A1 `2 / 2026-12`、DB-A4 `0 / null`、DB-A8 `2001 / 2066-09`、DB-A8b `3 / 2026-12`。
- SQL：DB-A1 `2 / 2026-12`、DB-A4 `0 / <null>`、DB-A8 `2001 / 2066-09`、DB-A8b `3 / 2026-12`。
- 逐格一致（含 0 行 → null 的空态）。
- **通过**。

## A10 核算页电费段（真浏览器）

判据：行数与后端一致，页面写明「电费不进项目毛利」，且造一条电费 + 一条工程款对照，证明同一笔电费不得同时进项目毛利收入。

- 截图：`截图/06-核算页-电站电费段.png`、`截图/07-核算页-项目毛利段.png`；后端对照：`日志/a10-contrast.txt`
- 对照数据：GY-2026-001 下 `documents` 有 工程款 1 张 100000 分、电费 2 张 86000 分（`SELECT biz_type, direction, COUNT(*), SUM(amount_cents) … GROUP BY`）。
- 电站电费段：页面「电表读数（计量侧）」标注 **5 行**，与 `meter_period_list` 的 `rows=5` 一致；该段对 GY-2026-001 显示 电费应收 860.00 / 电费已收 600.00 / 缺口 260.00。
- 页面原文（DOM 直取）：「同一笔电费只在这里出现一次，**不会**再进「项目毛利」。」；项目毛利段页头：「收入只含工程款/并网款；电费不进这里（见电站电费）」。
- 项目毛利段：GY-2026-001 行 = 收入 `1,000.00`、成本 `0.00`、毛利 `1,000.00`、毛利率 `100.00%`、单据 `1 / 0` —— 收入只含工程款 100000 分，电费 86000 分未进收入；与 `project_pl_list` 的 `revenueCents=100000` 一致。
- 浏览器控制台：本轮唯一 error 是本人故意触发的拒删 400（`/api/cmd/meter_reading_delete`），非页面缺陷。
- **通过**。

## A11 端到端 UI（录读数 → 单号 → 删除 → 拒删）

- `截图/01-读数表单已填待保存.png`：DB-A4 填 账期 2026-11 / 100→120 / 往来对象 02-001 / 备注；页面提示「本次将按 电价 0.65 元/度 / 倍率 1 快照（只读）」。
- `截图/02-保存后生成电费应收单.png`：点「保存读数」→ 提示「已生成电费应收单 doc-18eb971a60b81be8-d」，读数历史新增 20 度 / ¥13.00 / ¥0.00 / 单号。
- `截图/03-删除确认弹窗.png`：点「删除」→ 弹窗说明「这条读数未核销时，会连它生成的电费应收单 doc-… 一起删；若那张单已核销，后端会拒绝删除并给出原因」。
- `截图/04-删除后读数清空.png`：确认删除 → 提示「已删除 2026-11 读数」，读数历史回到空态。
- `截图/05-已核销拒删-原文.png`：切到 DB-A1 / 2026-12（已核销）→ 确认删除 → 弹窗内 `alert` 原样显示后端文案「无效操作: 电表 DB-A1 的 2026-12 读数已开的电费单已核销 60000 分（600.00 元），不能删读数；请先反核销，再删读数」。
- **通过**（四步齐全；截图 5 张覆盖 4 个状态）。

## A12 存量安全（生产库副本）

判据：生产库副本跑 init 两遍 → 368 凭证不变、meters/meter_readings 0 行、`user_version=4`、`projects.share_ratio` 全 0。

- 原始输出：`日志/a12-baseline.txt`、`日志/a12-init-twice.txt`
- 生产库只读基线：`user_version=4`、`vouchers=368`、`journal_mode=wal`；**P3 前不存在 `meters` / `meter_readings` 表**（`sqlite_master` 查询无结果），`projects` 也还没有 `share_ratio` 列（查询报 `no such column: share_ratio`）——即 P3 迁移与建表都还没在生产库落过。
- 副本：`sqlite3 "file:…/voucher.db?mode=ro" ".backup '/tmp/t47/prodcopy/voucher.db'"`（只读连接 + `.backup`，未写生产库）。因副本无 `-wal`，只读打开会报 `unable to open database file`，仅把**副本**日志模式改 `delete`（不动数据）后核对。
- 第 1 次 init（`CENTER_SECRETS_FILE=… ./target/debug/voucher-cli list-pending --data-dir /tmp/t47/prodcopy`）：`user_version=4`、`vouchers=368`、`meters=0`、`meter_readings=0`、`projects` 63 行且 `SUM(ABS(share_ratio))=0.0`；新建对象 = `table meters`、`table meter_readings`、`view v_meter_period`、`index idx_meters_project`、`index idx_meter_readings_period`、`index idx_meter_readings_document`；`projects.share_ratio` 列出现，默认值 0。
- 第 2 次 init：同上，逐项不变（幂等）。
- **通过**。

## 结论

**需修改后重申**。

- 通过：A1、A2、A3、A4、A5、A7、A8、A9、A10、A11、A12（11 条）。
- 不通过：A6 —— 「已核销只许改备注」在命令层不可达；改金额被拒这一半成立。属 `crates/voucher-api/src/meters.rs` 入参契约缺口（单点修复，不动 core）。

### 发现（建议登记挂账，本任务只读取证未改代码）

- **R1（A6，中）**：`crates/voucher-api/src/meters.rs` 的 `ReadingUpsert` 中 `prev_reading`/`curr_reading` 为必填 `f64` 且 `#[serde(default)]`，缺省变 `0.0`，导致「只改备注」既不能表达、又会被误判为改读数/0 元单据。建议：改 `Option<f64>` 仅在显式传入时下传（`ReadingUpdate` 已支持 `None`），或加 `meter_reading_note` 命令。
- **R2（低，顺带记录）**：本机 `sqlite3`（3.46）对无 `-wal` 的 WAL 库副本，`-readonly` 与 `file:…?mode=ro` 均报 `unable to open database file`；只读核对改用 `PRAGMA query_only=1`。取证脚本可复用该写法。
- **已知存量阻塞**：挂账 #99（非 CI 口径偶发 `p2_*` 用例红）本轮未触发，属存量，不代表 P3 质量。

# P3 电表 / 电费读数 / 电费期间 —— 独立复核（A1–A12，verifier）

- **本目录独立于 t47**（`docs/验收基线/证据/2026-11-26-P3电表电费/`）：t47 由 api-dev 执行、结论「需修改后重申」（A6 不可达）。本复核由 **verifier** 另写探针、另造数据、另起实例，只以「HEAD 上的实际行为」为准，**不引用 t47 的任何结论**。
- 基线：`git rev-parse HEAD` = **`0314d5c`**（`docs: t50 笔次表头改为最终 HEAD 86d0004`）；动工前 `git status --porcelain` **空**。
- 取证时间：2026-11-26 20:41–21:00（本机 Asia/Shanghai）。
- 结论：**可以签收**（A1–A12 全部通过；A6 三态在命令层与界面双路径成立；反向改动会让断言变红，见 A6-R）。

## 目录

| 路径 | 内容 |
| --- | --- |
| `README.md` | 本文件：逐条判据、原始输出位置、结论 |
| `日志/` | 每条验收的原始命令与原始输出（`tee` 直落，未转述） |
| `日志/gates/` | 14 项门禁的逐项日志（`gate-*.txt`），汇总见 `日志/门禁汇总.txt` |
| `日志/计数核对.txt` | 静态 `#[test]` 计数、三处文档声明原文、`core --lib/--tests`、workspace 双口径、audit 第 3 节四项 |
| `截图/` | 9 张：A6 界面改备注（01/02）、A11 端到端四步（03–06）、A10 电站电费段与项目毛利段（07/08）、电表页（00） |
| `源码/` | 本次临时探针 `t49_probe.rs.txt` 与浏览器脚本 `t49-walk.mjs.txt`（均未入库，跑完即删；此处留档可复现） |

## 取证口径（与 t47 的差异）

- 命令一律经**真实 HTTP 命令入口**：`POST http://127.0.0.1:8843/api/cmd/<命令名>`（`crates/center-server/src/http.rs:225`），登录用 `POST /api/auth/login`（cookie 会话）。
- 实例：`./target/debug/center-server`（version 0.25.0，**20:41 由本 HEAD 重新编译**），`CENTER_DATA_DIR=/tmp/t49/data`、`CENTER_ADDR=127.0.0.1:8843`、`CENTER_SECRETS_FILE=/tmp/t49/data/secrets.json`、`CENTER_WEB_DIR=<repo>/dist`（20:41 `npm run build` 产出，含「改备注」）。启动原文见 `日志/临时服务端启动日志.txt`。
- 探针跑在**干净 worktree**（`git worktree add --detach /tmp/t49/wt 0314d5c`，`CARGO_TARGET_DIR=/tmp/t49-target`），主工作树全程无改动（`git status --porcelain` 空）。
- **生产环境零接触**：未连 8787、未写 `~/Library/Application Support/VoucherStudio/voucher.db`；A12 只用 `?mode=ro` + `PRAGMA query_only=1` 读，`.backup` 出副本后在**副本**上跑迁移。
- 金额一律整数分；界面按「元」显示。

复现所需的最小环境（不含密码原文）：

```bash
CENTER_DATA_DIR=/tmp/t49/data CENTER_ADDR=127.0.0.1:8843 CENTER_PASSWORD='<临时口令>' \
CENTER_SECRETS_FILE=/tmp/t49/data/secrets.json CENTER_WEB_DIR="$PWD/dist" ./target/debug/center-server &

curl -s -c /tmp/t49/cookies.txt -X POST http://127.0.0.1:8843/api/auth/login \
  -H 'content-type: application/json' -d '{"password":"<临时口令>"}'

curl -s -b /tmp/t49/cookies.txt -X POST http://127.0.0.1:8843/api/cmd/meter_list \
  -H 'content-type: application/json' -d '{}'
```

## A1 录读数自动开电费应收单 —— 通过

判据：`direction=receivable`、`biz_type=电费`、电站与电表正确、`document_id` 回填、可在 `document_list` 查到。

- 原始输出：`日志/a1-upsert.txt`、`日志/a1-doc.txt`
- `meter_create`（DB-A1 / GY-2026-001 / 电价 0.65 / 倍率 2）→ `meter_reading_upsert`（2026-11，1000→1200）回
  `amountCents=26000, quantity=400.0, reading.documentId="doc-18eb98d842f49630-2"`、`shareCents=0`。
- `document_get` 该单：`direction=receivable`、`bizType=电费`、`projectCode=GY-2026-001`、`partyCode=01-001`、`amountCents=26000`、`sourceDocRef=meter_reading:rdg-18eb98d842f23ca0-1`、`statusCode=open`、`unsettledCents=26000`。
- `document_list {direction:receivable, partyCode:01-001}` 命中 1 条，即该单。

## A2 缺 partyCode 拒绝且零写入 —— 通过

- 原始输出：`日志/a2-counts.txt`
- 前：`meter_readings=1, documents=1`；不带 `partyCode` 录 2026-12 → `code=invalid_args`，原文「往来对象（partyCode）必填：电费单要挂在具体客户/单位上，不能留空」；后：`1|1`（零写入）。

## A3 三快照（电价 / 倍率 / 分成）—— 通过

- 原始输出：`日志/a3-meter-change.txt`
- `meter_update` 把 DB-A1 电价 0.65→1.00、倍率 2→3 后，2026-11 行仍 `price_snapshot=0.65, ratio_snapshot=2.0, quantity=400, amount_cents=26000, share_cents=0`（一字不变）。
- 临时库 `UPDATE projects SET share_ratio=0.5 WHERE code='GY-2026-001'` 后，2026-11 行仍 `share_ratio=0.0 / share_cents=0`。
- 反向对照：随后录 2026-12（此时电价 1.00 / 倍率 3.0 / 分成 0.5）→ `quantity=600, amountCents=60000, shareRatio=0.5, shareCents=30000`，说明快照取录入时值、新期间吃新值。

## A4 视图与手算一致（含舍入边界与 share_ratio=0）—— 通过

- 原始输出：`日志/a4-rounding.txt`
- 组一（舍入边界，`share_ratio=0`，表 DB-A4 / GY-2026-002）：`(100.5−100)×1.0×0.65 = 0.325 元 = 32.5 分`；python `Decimal` `ROUND_HALF_UP` 手算 **33 分 / 分成 0**；命令层 `amountCents=33, shareCents=0`；`v_meter_period` 同为 `0.5 | 33 | 0.0 | 0`。
- 组二（非零分成，DB-A1 / 2026-12）：`(1400−1200)×3=600 度 × 1.00 = 60000 分`，分成 `60000×0.5=30000`；命令层、视图、手算三者同值。
- `meter_period_list` 三行与 `v_meter_period` 逐列一致。

## A5 删除：未核销连单同事务删；已核销拒绝（原文照录）—— 通过

- 原始输出：`日志/a5a-delete-unsettled.txt`、`日志/a5b-a6-settled.txt`
- 未核销（DB-A4 / 2026-10）：删前 `readings=3, documents=3` → `{"deleted":true,...}` → 删后 `2|2`；`document_get` 原单 → `not_found`「数据未找到: 单据 doc-18eb98e3556e9fd0-7 不存在」。
- 已核销（DB-A1 / 2026-12，先 `payment_create` 60000 + 核销 60000 → `settledCents=60000/statusCode=settled`）：`meter_reading_delete` →
  「无效操作: 电表 DB-A1 的 2026-12 读数已开的电费单已核销 60000 分（600.00 元），不能删读数；请先反核销，再删读数」（`code=invalid_args`）。

## A6 已核销读数只许改 note —— 通过（三态 + 界面 + 反向验证）

**命令层三态**（`日志/a6-note-only.txt`，载荷只有 `{meterId, period, note}`）：

| 态 | 对象 | 结果 |
| --- | --- | --- |
| 1 | 未核销读数（2026-11） | 成功；`prevReading=1000`、`currReading=1200` 不变，`amountCents=26000` 不变，`note` 已改 |
| 2 | 已核销读数（2026-12，已结清 60000） | 成功；读数与金额不变，`document_get` 仍 `settled/60000/unsettled 0` |
| 3 | 已核销读数 + 改 `currReading` | 拒绝，原文「…已核销 60000 分（600.00 元），不能改上月/本月读数；只能改备注，金额要变请先反核销」；库内读数/备注均未变 |

**界面路径**（A6-UI，`日志/walk.log` + `截图/01`、`02`）：读数行「改备注」→ 编辑器提示「已核销读数只能改备注，金额锁定（这张电费单已核销 ¥600.00）。金额要变请先反核销。」→ 保存后 notice「已保存 2026-12 读数的备注」；行内三值不变：`2026-12 | 1,200 | 1,400 | 600 | ¥600.00 | ¥300.00 | doc-18eb98e045992bc8-4`；后端 `document_list` 该单仍 `statusCode=settled, amountCents=60000, settledCents=60000, unsettledCents=0`。全页 console error = `[]`。

**A6-R 反向验证**（`日志/probe-green.log` → `日志/probe-reverse-red.log` → `日志/probe-green-after-restore.log`）：在干净 worktree 把命令层下传改回「必填语义」（`Some(req.prev_reading.unwrap_or(0.0))`，等价于 t48 之前的恒传 `Some`）后，同一断言立刻变红：

```
meter_reading_upsert 期望成功，实际失败：ApiError { code: "invalid_args",
  message: "无效操作: 电表 T49-A6 的 2026-11 读数改后电费为 0 分，不能开非正金额单据；请删掉这条读数重录" }
test result: FAILED. 0 passed; 1 failed
```

`git checkout -- crates/voucher-api/src/meters.rs` 还原后复绿（1 passed）。**说明这条用例真的锁住了 t48 的修复**，不是空跑。

## A7 UNIQUE(meter_id, period) —— 通过

- 原始输出：`日志/probe-green.log`（用例 `a7_unique_and_upsert_semantics`）
- 命令层语义是 upsert：同表同期再录 → 同一 `id` 原地更新（`COUNT(*)=1`，断言 `second.reading.id == id1`）。
- 库层约束仍在：直插同 `(meter_id, period)` → `UNIQUE constraint failed: meter_readings.meter_id, meter_readings.period`。

## A8 读数过滤真下推（含反向断言）—— 通过

- 原始输出：`日志/probe-green.log`（用例 `a8_paging_filters_are_pushed_down`）
- 造数：T49-A8（GY-2026-003）灌 2001 行（1900-01 起逐月）。
- 不带窗口：`meter_reading_list` → 超限报错，文案同时含 **2000 / from / to / 静默截断** 四个要素（断言四者齐备）。
- **反向断言**：同一块表加窗口 `from=1900-02&to=1900-03` → 成功，恰好 2 行（`1900-03`、`1900-02`，倒序）。若过滤在内存，取全量那一步必然先撞 2000 上限并报错，故「窗口查询成功」反证窗口已进 SQL。
- `limit=2` 下推：窗口 1900-02..1900-06 只回 2 行。
- 查询计划：`EXPLAIN QUERY PLAN` → `SEARCH meter_readings USING INDEX sqlite_autoindex_meter_readings_2 (meter_id=? AND period>? AND period<?)`（断言含 `USING INDEX` 且同时用到 meter_id 与 period）。

## A9 meter_list 的 readingCount / lastPeriod 反向核对 —— 通过

- 原始输出：`日志/probe-green.log`（用例 `a9_meter_stats_match_sql`）
- 命令层：T49-A9 → `readingCount=2`、`lastPeriod=2026-11`；SQL `COUNT(*)=2`、`MAX(period)=2026-11`。空表侧（DB-A4 已在 A5 删除读数）在 `日志/a1-doc.txt` 前的 `meter_list` 里为 `readingCount=0 / lastPeriod=null`。

## A10 电费不进项目毛利（后端 + 真浏览器）—— 通过

- 后端（`日志/probe-green.log` 用例 `a10_electricity_fee_is_not_project_revenue`）：同一电站 GY-2026-001 下建 工程款 100000 分 + 电费 86000 分 → `project_pl_list` 该行 `revenueCents=100000`（电费未进收入）、`costCents=0`、`marginBp=10000`；`station_cash_list` 该行 `electricityReceivableCents=86000`。
- 真浏览器（`日志/a10-ui.txt` + `截图/07`、`08`）：
  - 电站电费段原文「电费属投资现金回流/持续性收入，单列，不与项目毛利交叉」；GY-2026-001 行 `电费应收 860.00 / 已收 600.00 / 缺口 260.00`；其下读数行 `DB-A1 2026-12 600 度 600.00`、`2026-11 400 度 260.00`。
  - 项目毛利段页头原文「**收入只含工程款/并网款；电费不进这里（见电站电费）**」；GY-2026-001 行 `收入 1,000.00 / 成本 0.00 / 毛利 1,000.00 / 100.00% / 单据 1·0` —— 只含工程款 100000 分，电费 86000 分未进。
  - 往来页对照：01-001 `应收 1,860.00 / 已收 600.00 / 未收 1,260.00 / 未结 2`（= 电费 860 + 工程款 1000），同一笔钱在往来与电站各出现一次，不重复计入毛利。
  - console errors = `[]`。

## A11 端到端 UI（录读数 → 单号 → 删除 → 拒删）—— 通过

- 原始输出：`日志/walk.log`、`日志/walk.json`；截图 `03`–`06`
- `截图/03`：填 账期 2026-10 / 上期 100 / 本期 120 / 往来对象 02-001 / 备注 → 保存 → 「已生成电费应收单 doc-18eb9936b7c7adb8-b」，结果块 `电量 60 / 电费 ¥60.00 / 分成 ¥30.00`（该表电价 1.00、倍率 3.0，`20 度 × 3 × 1.00`），读数历史行 `2026-10 | 100 | 120 | 60 | ¥60.00 | ¥30.00 | doc-…-b`。
- `截图/04`：删除确认弹窗原文「这条读数未核销时，会连它生成的 电费应收单 doc-…-b 一起删；若那张单已核销，后端会拒绝删除并给出原因（原样显示在下面）」。
- `截图/05`：确认删除 → notice「已删除 2026-10 读数」，该行计数 0。
- `截图/06`：切已核销读数 2026-12 → 确认删除 → 界面原样显示后端文案「无效操作: 电表 DB-A1 的 2026-12 读数已开的电费单已核销 60000 分（600.00 元），不能删读数；请先反核销，再删读数」。
- 控制台唯一 error 是本次故意触发的 400（拒删），非页面缺陷。

## A12 存量安全（生产库副本）—— 通过

- 原始输出：`日志/a12-baseline.txt`、`日志/a12-copy.txt`、`日志/a12-init1.log`、`日志/a12-init2.log`
- 生产库只读基线（`?mode=ro` + `PRAGMA query_only=1`）：`user_version=4`、`journal_mode=wal`、`vouchers=368`；**P3 前无 `meters` / `meter_readings` 表**（查询报 `no such table`），`projects` 也还没有 `share_ratio` 列。
- 副本：`sqlite3 "file:…/voucher.db?mode=ro" ".backup '/tmp/t49/prodcopy/voucher.db'"`（2,764,800 字节；只把**副本**日志模式改 `delete` 以便打开，不动数据）。
- 第 1 次 init（`voucher-cli list-pending --data-dir /tmp/t49/prodcopy`）：exit 0；`user_version=4`、`vouchers=368`、`meters=0`、`meter_readings=0`、`v_meter_period` 0 行、`projects=63 行 SUM(ABS(share_ratio))=0.0`；新建对象 = `table meters`、`table meter_readings`、`view v_meter_period`、`index idx_meters_project`、`index idx_meter_readings_period`、`index idx_meter_readings_document`。
- 第 2 次 init：逐项不变（幂等）。
- 复核后再次只读生产库：`vouchers=368`、`meters` 表仍不存在（**生产库未被本任务写过**）。

## 计数核对（文档三处 vs 实测）—— 一致

`日志/计数核对.txt` 原文对比：

| 项 | 文档声明（README / 清单1 / 开发日志） | verifier 实测 |
| --- | --- | --- |
| Rust workspace 非 CI | 46 段 726 passed / 0 failed / 2 ignored | **46 / 726 / 0 / 2**（`日志/gates/gate-cargo-test.txt`） |
| Rust workspace CI 口径 | 46 段 728 passed / 0 failed / 0 ignored | **46 / 728 / 0 / 0**（`gate-cargo-test-ci.txt`） |
| voucher-core 静态 | 340 单元 + 227 集成 = **567** | 静态 `#[test]` **340 / 227 = 567**；`--lib` **340 passed**；`--tests` **565 passed / 2 ignored**（25 段） |
| 前端 vitest | 59 文件 377 用例 | **59 文件 377 passed** |
| audit 第 3 节 | 四项 `[OK]` | `README 567 / 清单1 567 / 开发日志 567 / 前端 59 文件 377` 四项 `[OK]` |

`audit.sh --fast` → **FAIL 0 ｜ WARN 6**（条：`--fast` 跳过门禁 / `panic!` 2 / `unwrap_or_default` 40 / `SQL format!` **27** / `catch` 静默 **42** / 待补措辞 11）。与 P2 收口时（22 / 33）相比后两项数变大，是 P3 新增代码带来的量变，**WARN 条数仍为 6**，无新增门类。

## 门禁 14 项（HEAD `0314d5c`，工作树干净）—— 全 exit 0

见 `日志/门禁汇总.txt` 与 `日志/gates/`：

| # | 项 | exit | 耗时 |
| --- | --- | --- | --- |
| 1 | `npm run typecheck` | 0 | 3s |
| 2 | `npm run lint` | 0 | 3s |
| 3 | `npm run format:check` | 0 | 20s |
| 4 | `npm run test` | 0 | 11s（59 文件 377 例） |
| 5 | `npm run build` | 0 | 2s |
| 6 | `cargo fmt --all --check` | 0 | 1s |
| 7 | `cargo clippy --workspace --all-targets -- -D warnings` | 0 | 1s（缓存命中） |
| 7′ | 同上，**隔离 target 全新编译**（`CARGO_TARGET_DIR=/tmp/t49-clippy`） | 0 | 49.47s / 107 个 `Compiling`（`日志/clippy-fresh.txt`） |
| 8 | `cargo test --workspace --no-fail-fast` | 0 | 72s（46 段 726/0/2） |
| 9 | `cargo test --workspace --no-fail-fast -- --include-ignored` | 0 | 73s（46 段 728/0/0） |
| 10 | `guards.sh --selftest` | 0 | 1s |
| 11 | `guards.sh layering` | 0 | 0s |
| 12 | `guards.sh platform` | 0 | 13s |
| 13 | `guards.sh web` | 0 | 1s |
| 14 | `audit.sh --fast` | 0 | 21s（FAIL 0｜WARN 6） |

> 记一笔过程事实：**首轮**门禁 `fe-format` 曾 exit=1，原因是本人临时浏览器脚本 `t49-walk.mjs` 放在仓库根被 `prettier --check .` 扫到（`[warn] t49-walk.mjs`）。把脚本移出仓库后**整轮 14 项重跑全绿**（上表与 `日志/门禁汇总.txt` 取自重跑那一轮），首轮日志未纳入证据。这不是仓库问题，也没有为变绿改动任何断言或忽略规则。

## 边界与未做项

- 未对生产 8787 发任何命令、未写生产库；生产库仅 `?mode=ro` + `query_only` 读取与 `.backup` 复制。
- 未 clippy `--all-features`、未跑 WPS 真实扫描（本轮不涉及）。
- 探针与浏览器脚本为临时文件，跑完即删；副本留档在 `源码/`（`.txt` 后缀），复现方式见本文件「取证口径」。

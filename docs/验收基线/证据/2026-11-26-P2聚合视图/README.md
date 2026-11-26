# P2 聚合视图（核算）验收取证 —— A1–A14

- 取证任务：t27（verifier）；零代码改动，只在临时数据目录/临时端口内跑。
- 口径来源：`docs/方案-P2-聚合视图-一页计划.md` §2（视图 SQL）、§4.2（`aggregate.rs` 签名）、§5（命令）、§7（A1–A14）、§12（用户拍板 Q1–Q7）。
- 用户拍板要点（决定手算基准）：Q1「业务属于成本」；Q2「电费另算」→ **电费不进项目毛利**；Q3 净额（`amount − adj`）；Q4 `payback_bp` 恒 `NULL`；Q6 不做期末勾稽；Q7 整数万分比。
- 证据结构：本文件（逐条结论 + 手算基准）+ `日志/`（探针与 14 项门禁原始输出、前后对照、走查文本）+ `截图/`（真浏览器走查 PNG + 同页 JSON 快照）+ `源码/`（探针/前态探针/造数脚本，均为临时文件留档，未入库为 `.rs`）。

## 0. 状态

| 项 | 结果 |
|---|---|
| 取证基线 | **HEAD `9c98fd5`**（`9c98fd5c8c5e66e3b38e8e3281a52549e1c8826a`，t25 命令层收口）；探针/门禁/走查都在该提交的干净树上跑，工作树当时只有本证据目录未跟踪 |
| A1–A14 | **13 条通过 + A5 两段取证通过**（A5 按计划字面「核销 100000」会被 #98 上限拒绝，见 §4 A5 与 §8.1） |
| 三条硬口径 | **全部通过**：电费不进项目收入、业务算成本、毛利率可复算（§4 A9 三条断言 + §2） |
| 门禁 14 项 | **全 exit 0**（§5；非 CI 669/0/2、CI 671/0/0、前端 58 文件 351 例、audit FAIL 0｜WARN 6） |
| 浏览器走查 | **数据层读数通过**（§6：三块数据、抽屉开合、未挂合计、空态；console 0 error）；**类别标签与类型筛选的正确性不在此列**（B1/B2/B3 待 t30+t31 修后复跑，见 §8.4） |
| #102 / #103 | 前后对照见 §7；**#102 后端已还清，前端只有核销台用上，数据页仍是整表 500 条（§8.2）** |
| 总判 | **数据层：A1–A14 14 条通过；页面契约层：存在 3 个待修阻塞（B1 筛选静默失效 / B2 类别标签 11 项错 8 项 / B3 CQ·DQ·DL 语义错，见 §8.4），修后需复跑 A11/A12 与真浏览器走查**。本文件 §4–§7 的证据只覆盖数据层（视图口径 / 命令返回值 / 页面读数一致性），不构成页面契约层的通过结论 |
| B1/B2/B3 后续 | t30（后端 `23d8779`）+ t31（前端 `58d72b3`）修复；t32 在 `35868bc` 复跑全部通过（证据 `终验复跑/README.md`），`#102/#103` 同批还清 |
| #110 与最终状态 | t33（后端 `781801c`）+ t34（前端 `283d719`）+ t36（核销台 `884fe09`）修复；t35/t37 端到端复跑通过，清单定稿 **17 项 = 15 通过 / 2 附条件 / 0 未通过**（基线 `c7719c9`，见 `签收清单.md`） |
| 用户签收 | **2026-11-26 用户答复「签收 P2」并要求现在重装生产**（队长转述，见 §11）；2 项附条件性质见 §11.1 |
| 生产重装 | **2026-11-26 16:43 落点 `bbf53e5`**：生产二进制与本仓库 release 构建仅差签名与 1 字节头部字段、`web/assets` 15 文件与 `dist` 逐文件 sha256 相同、命令注册用「生产二进制副本隔离运行」实跑证明（见 §12） |

## 1. 手工计算基准（先算好，再用实现核对；不是拿实现的结果当基准）

夹具统一：临时库（`CoreContext::init(Some(tmp))`），金额单位**分**；单号/对象码用 P1 种子里的真实码。

| # | 造数 | 手算应得 | 用哪个视图/命令核 |
|---|---|---|---|
| A1 全额 | 应收 `100000`（party=08-001 蒋永辉）；收款 `60000` + `40000` 两笔，各全额核销 | `settled=100000`、`unsettled=0`、`status_code=settled`；ARAP：`receivable_unsettled_cents=0`、`received_cents=100000` | `v_document_status` + `v_counterparty_arap` + `counterparty_arap_list` |
| A2 部分 | 应收 `100000`，核销 `60000` 一笔 | `unsettled=40000`、`status_code=open`；ARAP `receivable_unsettled_cents=40000`、`receivable_open_docs=1` | 同上 |
| A3 超额被拒 | 在 A1 之上再核销 `100001`（单据已结清，可核销 0） | `settle` 返回 `Invalid`，文案含「可核销余额 0 分」（P1 原文为「超额核销：单据 … 可核销余额 0 分（0.00 元），本次 100001 分」）；`settlements` 行数仍为 2（A1 的两笔），不新增 | `settlement_create` + `SELECT COUNT(*) FROM settlements` |
| A4 抹零 | 应收 `100000`，核销 `99800`（差 `200` 分 = 2 元） | `unsettled=200`、`status_code=rounding`（`ABS(200) ≤ 200`）；ARAP 未收仍 **200**（视图不自动抹零）；`receivable_open_docs=1`（rounding 计入 open） | 同上 |
| A5 多收 | 应收 `100000` + `adj_cents=20000`（原因：「合同外增项」，t13 起 adj≠0 必须写原因）+ 核销 `100000` | `unsettled = 100000 − 20000 − 100000 = −20000`、`status_code=overpaid`；ARAP `receivable_unsettled_cents=−20000`（**负值保留**） | 同上 |
| A6 跨期 | 单据 `doc_date=2026-10-05`，核销 `settled_at=2026-11-02`；查询期间 `2026-11-01..2026-12-01` | 无期间：未收 = 差额；有期间：`period_received_cents=核销额`、`period_receivable_cents=0`；页面文案「本期发生额≠余额变动」由前端测试断言（本任务核数字） | `counterparty_arap_list` 的 `period*` 列 |
| A7 一致性 | 任意夹具（用 A1+A2+A5+A8 的混合库） | `SUM(v_counterparty_arap.receivable_unsettled_cents) == SUM(v_document_status.unsettled_cents WHERE direction='receivable' AND party_code<>'')`；应付对称 | 纯 SQL |
| A8 未挂对象 | 建一张 `party_code=''` 的应收 `50000` | ARAP 不出现该金额（`party_code<>''` 过滤）；`aggregate_totals.unassigned_receivable_docs=1`（且金额不进任何对象行） | `v_counterparty_arap` + `aggregate_totals` |
| A9 项目毛利 | 项目 `GY-2026-001`：收入 `100000`（`biz_type=工程款`，direction=receivable）、成本 `60000`（`biz_type=材料`，direction=payable）；另建 `direction='stock'` 的 `50000` | `revenue_cents=100000`、`cost_cents=60000`、`gross_profit_cents=40000`、`margin_bp=4000`；stock 单据**不计**（毛利仍 40000） | `v_project_pl` + `project_pl_list` |
| A10 只有成本 | 项目上只有成本 `60000`，无收入 | `gross_profit_cents=−60000`、`margin_bp IS NULL`（不除零、不出现 Infinity/NaN） | 同上 |
| A11 电站 | `type='ZC'` 项目：电费应收 `30000`、核销 `10000`；`payments` 进账 `50000`、出账 `20000` | `electricity_unsettled_cents=20000`、`cash_in_cents=50000`、`cash_out_cents=20000`、`payback_bp IS NULL`（Q4） | `v_station_cash` + `station_cash_list` |
| A12 电表 | `meter_period_list` / `aggregate::meter_period` | `Err(NotImplemented)`；API 错误码 `not_implemented`（不是 500、不是空数组） | 命令层 |
| A13 幂等 | 连调两次 `schema::init` | 第二次不报错；`SELECT COUNT(*) FROM v_biz_type_role` 恒为 8 | 纯 SQL |
| A14 空库 | 全新库（无单据） | `v_counterparty_arap` 74 行、`v_project_pl` 63 行、`v_station_cash` 63 行；金额列全 `0`、无 `NULL` | 纯 SQL |

> A14 的「三视图各返回 74/63 行」按主数据行数：ARAP 以 `parties`（74）为左表，项目两视图以 `projects`（63）为左表。

## 2. 三条口径的独立证据（用户拍板项，不与实现共用推理）

1. **电费不进项目收入**：`v_project_pl.revenue_cents` 只含 `biz_type IN ('工程款','并网款')`。取证方式：①在 A9 夹具里追加一张 `biz_type='电费'` 的应收 `30000`，断言项目 `revenue_cents` **仍为 100000**（不是 130000）；②`SELECT biz_type, role FROM v_biz_type_role` 中 `电费` 的 role 不是 `revenue`（代码按拍板取 `neutral`/单列）；③`grep` 视图 SQL 确认 `revenue` 分支不含「电费」。
2. **业务算成本**：`v_biz_type_role` 里 `业务` 的 role = `cost`；在 A9 夹具追加一张 `biz_type='业务'` 的应付 `10000`，断言 `cost_cents=70000`、`gross_profit_cents` 由 40000 降到 30000。
3. **「业务」= 成本后毛利率变化可复算**：加业务成本前后 `margin_bp` 分别为 `4000`（40.00%）与 `3000`（30.00%）；手算 `(100000−60000)/100000=40%`、`(100000−70000)/100000=30%`，与视图一致；且 `margin_bp` 为整数万分比（Q7）。

## 3. #99 观察（WPS 用例脆弱性，与本批改动无关）

- web-dev 报：同一棵树非 CI 口径 `cargo test --workspace --no-fail-fast` 出现 `661 passed / 8 failed / 2 ignored`，8 红全是 `services::wps_p2::tests::p2_*`（`P2_E_TIMEOUT`、「应只有一个进程取得资格」）；CI 口径（`-- --include-ignored`）同树 0 红。
- 本条在 #99 已登记；本次取证按「如实记录复现次数 + 两口径差异 + 与本批改动无关的判据」处理，**不改断言**。复现记录见 §5 门禁结果与 `日志/test-workspace*.txt`。


## 4. A1–A14 逐条结果

运行环境：HEAD `9c98fd5` 的独立 worktree `/tmp/t27/wt-final`，`CARGO_TARGET_DIR=/tmp/t27-target`，命令
`cargo test -p voucher-api --test t27_probe -- --nocapture`（临时探针，跑完即删除，源码见 `源码/探针源码.rs.txt`），
原始输出 `日志/探针输出.txt`（`test result: ok. 1 passed; 0 failed`）。所有造数都走真实命令层（`document_create` /
`payment_create` / `settlement_create`），SQL 校验直查 sqlite。

| # | 手算基准 | 实测 | 判定 |
|---|---|---|---|
| A1 | 应收 1000，收款 600+400 → 未结 0、已结清 | `settled=100000/unsettled=0/status=已结清`；ARAP 100000/100000/0、openDocs 0；视图 SQL 同值 | 通过 |
| A2 | 应收 1000，核销 600 → 未结 400 未结清 | `unsettled=40000/status=未结清`；ARAP 40000、openDocs 1 | 通过 |
| A3 | 已结清单再核销 1000.01 → 拒，报可核销余额 | `invalid`：`超额核销：单据 … 可核销余额 0 分（0.00 元），本次 100001 分`；核销行 2→2 不变 | 通过 |
| A4 | 差 200 分（2 元）→ 待抹零；差 201 分 → 未结清 | `unsettled=200/待抹零(rounding)`；边界对照 201 → `open`；ARAP 未收仍 200（视图不自动抹零） | 通过 |
| A5 | 应收 1000 + adj 200 + 核销 1000 → −200 多收 | 计划字面写法被 **#98 上限（amount−adj=80000）**拒绝（见 §8.1）；对照单核销到上限 80000 → settled；**直写 100000 后** `unsettled=-20000/多收待处理(overpaid)`，ARAP 负值 −20000 原样保留 | 通过（两段取证） |
| A6 | 单据 10-05、核销 11-02 属期间 11-01..12-01 | 无期间：应收 100000/已收 60000/未收 40000；期间过滤 → `periodReceivable=0 periodReceived=60000` | 通过 |
| A7 | SUM(ARAP) == SUM(v_document_status)（有对象部分） | 应收 210401 = 210401（差 0）；应付 130000 = 130000（差 0）；行内不变式违例 0 行 | 通过 |
| A8 | 未挂对象的单据不进 ARAP，但计入 totals | `unassignedReceivableDocs=1`；ARAP 中 `party_code=''` 行 0/金额 0；该单在状态视图未收 50000 | 通过 |
| A9 | 1000 工程款 / 600 材料 → 毛利 400、40%；加电费不变；加业务 100 → 毛利 300、30% | `revenue=100000 cost=60000 gross=40000 margin_bp=4000`；加电费 30000 后仍 `100000/60000/40000`；加业务 10000 后 `cost=70000 gross=30000 margin_bp=3000`；手算复算一致；`stock 50000` 不计入 | 通过（三条硬口径） |
| A10 | 只有成本 600 → 毛利 −600、比率 NULL 不除零 | `revenue=0 cost=60000 gross=-60000 margin_bp=Null`；`|margin_bp|>1e8` 的伪值行 0 | 通过 |
| A11 | 电费应收 300 核销 100 → 缺口 200；现金 500/200；回本率 NULL | `elecRecv=30000 elecReceived=10000 elecUnsettled=20000 cashIn=50000 cashOut=20000 payback=Null`；同项目 `v_project_pl.revenue=0` | 通过 |
| A12 | 电表未建表 → not_implemented | `未实现: meter_period：P3 建表后开放`（错误码 `not_implemented`） | 通过 |
| A13 | 同目录二次 init 幂等，角色表恒 8 行 | 三次 `CoreContext::init` 均成功；`v_biz_type_role` 行数 8 | 通过 |
| A14 | 空库三视图按主数据行数出行、金额 0 无 NULL | ARAP 74 行 / PL 63 行 / STATION 63 行；NULL 金额行 0；金额合计 0 | 通过 |

补充说明（判定依据，不是自述）：

- A3 的「核销行数 before=2 after=2」是拒绝后直查 `settlements` 计数，证明**拒绝不落半截数据**。
- A4 的 200 分容差是「状态判定」容差，不是「视图金额」容差：`v_document_status.unsettled_cents` 仍返回 200，ARAP 也仍算 200 未收——与 §2.1 口径一致。
- A5 的两段：第一段证明**服务层按 #98 上限拒绝**（与验收②同源），第二段把历史/外部多收数据直接写进 `settlements`（先建 `payments` 行避免外键失败），证明**视图对负未收不取绝对值、状态为「多收待处理」**。
- A8 的 `party_code=''` 单据用 `aggregate_totals` 的 `unassignedReceivableDocs` 计数，视图侧 0 行/0 金额。

## 5. 门禁 14 项（HEAD `9c98fd5`，全 exit 0）

原始日志在 `日志/`（同名 `.txt`），汇总 `日志/门禁汇总.txt`、关键数字 `日志/门禁关键数字.txt`。

| # | 门 | exit | 关键输出 |
|---|---|---|---|
| 1 | `npm run typecheck` | 0 | `vue-tsc --noEmit` 无输出 |
| 2 | `npm run lint` | 0 | eslint 无告警 |
| 3 | `npm run format:check` | 0 | `All matched files use Prettier code style!` |
| 4 | `npm run test` | 0 | `Test Files 58 passed (58)`、`Tests 351 passed (351)` |
| 5 | `npm run build` | 0 | `✓ built in 1.41s` |
| 6 | `cargo fmt --all --check` | 0 | 无 diff |
| 7 | `cargo clippy --workspace --all-targets -- -D warnings` | 0 | 仅 `proc-macro-error2 v2.0.1` future-incompat 提示 |
| 8 | `cargo test --workspace --no-fail-fast` | 0 | **669 passed / 0 failed / 2 ignored**（41 个 test 二进制） |
| 9 | 同 + `-- --include-ignored`（CI 口径） | 0 | **671 passed / 0 failed / 0 ignored** |
| 10 | `bash scripts/guards.sh --selftest` | 0 | `门禁脚本自证通过` |
| 11 | `bash scripts/guards.sh layering` | 0 | 分层检查通过 |
| 12 | `bash scripts/guards.sh platform` | 0 | 平台检查通过（无 Tauri / OpenCV 残留） |
| 13 | `bash scripts/guards.sh web` | 0 | `Web 四门 + 文档防回潮全部通过`（`WPS 9 文件 134 例`） |
| 14 | `bash scripts/audit.sh --fast` | 0 | **FAIL 0 ｜ WARN 6**（既有 6 条，未新增） |

## 6. 真浏览器走查（临时数据目录 + 临时端口，未碰生产）

- 造数：`/tmp/t27/seed.rs`（临时 test，`VOUCHER_T27_UI_DIR=/tmp/t27/ui-data`）用命令层建出 A1/A2/A4/A8/A9/A10/A11 夹具，输出见 `日志/造数输出.txt`。
- 起服务：`CENTER_DATA_DIR=/tmp/t27/ui-data CENTER_ADDR=127.0.0.1:8821`（有数据）与 `CENTER_DATA_DIR=/tmp/t27/ui-empty … :8822`（空库），`CENTER_PASSWORD`/`CENTER_SECRETS_FILE` 均为临时值，`/api/health` 200；跑完即 kill（`日志/临时服务端启动日志.txt`）。
- 浏览器：Playwright（仓库自带 `node_modules/playwright`），真实点击 tab/行/chip，截图为 2x（`截图/*.png`），同页数据落 `截图/*.json`；文本日志 `日志/浏览器走查-有数据.txt`、`-空库.txt`、`-筛选空态.txt`。

| 检查项 | 实测 |
|---|---|
| 三块数据（往来应收应付） | 74 行；`01-001` 应收 2,300.00 / 已收 600.00 / 未收 1,700.00 / 应付 1,300.00 / 净 400.00 / 未结 6 张；`08-001` 未收 200.00；`02-001` 未收 2.00（A4 抹零） |
| 三块数据（项目毛利） | 63 行；`GY-2026-001` 3,500.00 / 0.00 / 100.00%；`GY-2026-002` 1,000.00 / 700.00 / 300.00 / 30.00%；`GY-2026-003` 毛利率「—」 |
| 三块数据（电站电费） | 63 行；`GY-2026-002` 电费缺口 300.00；`ZC-2026-001` 电费应收 300.00 / 已收 100.00 / 缺口 200.00 / 进账 500.00 / 出账 200.00 / 回本率「—」 |
| 未挂合计 | 底部「未挂往来对象的单据 1 张应收 0 张应付 · 未挂项目的单据 0 张 · 未结净额合计（全部对象）602.00」 |
| 抽屉开合 | 点电站页首行 → `.dd-panel[role=dialog]` 标题「博野县云纤纺织有限公司」、副标「GY-2026-002 · 工商业安装」，正文含「电费应收300.00…项目成本700.00回本率—（回本率需等 P4…P2 恒为「—」）」；点「关闭」后 `drawerPresentAfterClose=false` |
| 期间筛选 | 点「本月」→ 合计追加「本期发生额≠余额变动，二者不勾稽（Q6）」 |
| 空态 | 空库三视图仍 74/63/63 行全 0（A14 口径，**不是空表**）；搜索「不存在的对象zzz」→ 0 行 + 「该筛选下没有数据 / 换一个期间或去掉筛选再试。」且合计仍在（截图 `07-arap-筛选空态.png`） |
| 控制台 | 有数据/空库/筛选空态三次走查 `console errors = []` |

## 7. #102 / #103 前后对照（同一套断言，改前/改后各跑一次）

前态取 `d60c7a3`（P2 视图/命令落地前的计划提交）的 worktree `/tmp/t27/wt-before`，命令
`cargo test -p voucher-api --test t27_before -- --nocapture`，原始输出 `日志/前态-102-103-探针.txt`、源码 `源码/前态探针源码.rs.txt`。

| 项 | 改前（`d60c7a3`） | 改后（`9c98fd5`） |
|---|---|---|
| `document_list({"voucherId":1})` | 参数被忽略，**整表 2 行**返回 | 只返回该凭证 1 行（`voucherId=[Some(1)]`）；无过滤对照 16 行 |
| 前端数据页取数 | `src/pages/DataPage.vue:524-536` `api.documentList({limit:500})` 整表自建索引；注释「document_list 没有按凭证过滤的入参」已过期 | 核销台 `src/components/voucher/SettlementDesk.vue:256` 已带 `voucherId`；数据页**仍是整表 500**（§8.2） |
| `biz_type_list` | `unknown_command「未知命令：biz_type_list」` | `bizTypes(8)` / `stockSubTypes(5)` 正常返回 |
| 前端白名单来源 | `SettlementDesk.vue:43` 硬编码 `BIZ_TYPES` | 改为命令取数（`bizTypes`） |

`git grep` 层面前后证据：`日志/102-103-前后对照-grep.txt`。

## 8. 观察与非阻塞发现

### 8.1 A5 与计划字面不一致（口径差异，已在 #98 登记）

计划 A5 写「adj 20000 + 核销 100000 → −20000」，但 #98 之后服务层上限是 `amount − adj`（本单 80000），
所以**正常命令路径无法造出多收**；多收只能来自历史迁移/外部数据。本次按「服务层拒绝（证据保留）+ 直写 settlements
验证视图口径」两段取证，视图行为与 §2.1 手算完全一致。若要让 A5 可正常造出，需要业务上允许「核销额 > amount−adj」，
这属规则变更，不在本批范围。

### 8.2 #102 前端只还了一半

后端 `document_list` 已支持 `voucherId`，核销台也已用上；但 `src/pages/DataPage.vue:524-536` 仍是
`api.documentList({ limit: 500 })` 整表拉取后按 `voucherId` 建索引，注释还写着「document_list 没有按凭证过滤的入参」。
影响：单据超过 500 张时，列表「单据状态」列会缺（不是算错，是取不到）。建议后续批次改成按当前页凭证 id 过滤。

### 8.4 页面契约层的 3 个阻塞（t29 契约对照查出；本文件的数据层证据不覆盖它们）

取证当时由 t29（core-dev）并行做了「命令入参 / 视图列 / 前端取值」三方对照（结果见同目录 `契约对照.md`），查出 3 个阻塞级问题，均由 t30（后端）+ t31（前端）修复：

| 编号 | 问题 | 与本文件结论的关系 |
|---|---|---|
| B1 | 项目、电站「类型」筛选静默失效：前端传 `type`、后端 serde 认 `typeCode`，未知键被丢弃 → 选类型后仍返回全量且不报错 | 我的 A9–A11 是「按项目码直查」的视图口径验证，**不经过 `type` 筛选**，故不冲突；但用户在页面选类型会看到未筛选结果 |
| B2 | 类别标签 11 项错 8 项（`category_label` 缺失/错位） | 页面「对象」列标签会与主数据类别不符；A1–A8 的金额口径不受影响 |
| B3 | CQ / DQ / DL 项目类型语义错（下拉文案与后端枚举不一致） | 属前端下拉与字典，不影响 `v_project_pl` 的金额与毛利率 |

因此本文件的总判按「数据层 14 条通过；页面契约层 3 个阻塞待修，修后复跑 A11/A12 与真浏览器走查」表述，**不写「P2 整体能签」**（2026-11-26 队长口径）。

### 8.3 #99 WPS 用例脆弱性（与本批无关，如实复现）

同一棵树非 CI 口径 `cargo test --workspace --no-fail-fast` 结果：**这次 669 passed / 0 failed / 2 ignored，未复现 8 红**；
CI 口径 671/0/0。web-dev 报的 8 红（`services::wps_p2::tests::p2_*`，`P2_E_TIMEOUT`）本轮未出现，仍按 #99 保留观察，
不改断言、不改用例。

## 9. 复跑方式

```bash
# 1) 探针（零代码改动：跑完删掉临时测试文件）
git worktree add /tmp/t27/wt-final 9c98fd5
cp 源码/探针源码.rs.txt /tmp/t27/wt-final/crates/voucher-api/tests/t27_probe.rs
cd /tmp/t27/wt-final && CARGO_TARGET_DIR=/tmp/t27-target \
  cargo test -p voucher-api --test t27_probe -- --nocapture

# 2) 门禁 14 项：见 日志/门禁汇总.txt 中每条的 exit 与日志文件
bash scripts/guards.sh --selftest && bash scripts/guards.sh layering && \
bash scripts/guards.sh platform && bash scripts/guards.sh web
bash scripts/audit.sh --fast

# 3) 浏览器走查：造数（源码/造数源码.rs.txt）→ 起 center-server（临时 CENTER_DATA_DIR + 临时端口）→ Playwright
```

（本轮所有服务与临时 worktree 已清理；`/tmp/t27/*` 为一次性产物，仓库内只保留本目录的日志/截图/源码文本。）

## 10. 提交后复查（`c97b879`）

本目录提交为 `c97b879`（提交内容仅 `docs/`）。提交后在同一工作树重跑两道与文档相关的门，原始输出 `日志/提交后复查/`：

| 门 | 结果 |
|---|---|
| `bash scripts/guards.sh web` | **exit 0**（`Web 四门 + 文档防回潮全部通过`） |
| `bash scripts/audit.sh --fast` | **exit 0，FAIL 0 ｜ WARN 7** |

比基线多出的第 7 条 WARN 是 `vitest 实测不可用，前端用例数退回静态计数`，原因**不是本次提交**：复查时工作树里有另一位成员未提交的 WIP（`crates/voucher-api/src/{aggregate,lib}.rs` 新增 `party_category_list` / `project_type_list` 两条命令、`tests/p2_commands.rs`、`crates/voucher-core/src/services/aggregate.rs`、`src/pages/DataPage.vue`），前端 `src/api/client.ts` 尚未跟上，导致
`src/api/__tests__/invoke-contract.test.ts:87` 的「服务端有、客户端没有」断言失败 → `npx vitest run` 1 failed / 350 passed，audit 因此走静态计数分支并告警（`日志/提交后复查/vitest-失败原因-after-c97b879.txt`）。

- 本文档 §5 的 14 项全绿是 **基线 `9c98fd5` 干净树**的实跑结果（前端 58 文件 351 例全绿），与上述 WIP 无关；本提交只动 `docs/`，不可能改变 vitest 结果。
- 按纪律**未替他人修改**：没有 `stash`、没有改他人文件、没有改断言，只如实记录。等该 WIP 提交后，`audit.sh --fast` 的 WARN 应回到 6 条。

## 11. 用户签收（2026-11-26）

**答复口径**（队长 t38 派单转述，原文）：「用户 2026-11-26 已决定：**签收 P2**，并要求**现在重装生产**」。
说明：我本人没有直接收到用户消息，此条按队长转述记录，**不冒充用户原话**；用户若另有原话，以队长留存为准。

| 项 | 内容 |
|---|---|
| 签收对象 | 同目录 `签收清单.md`（基线 `c7719c9`，**17 项 = 15 通过 / 2 附条件 / 0 未通过**） |
| 签收时间 | 2026-11-26（P2 终验与 t37 复跑之后、生产重装之前） |
| 签收后的动作 | 生产重装，落点提交 `bbf53e5`（构建与安装时间 2026-11-26 16:43，见 §12） |
| 未纳入签收范围 | `签收清单.md` §四「已知限制与未做项」13 条（设计边界与后续批次事项，非缺陷） |

### 11.1 「2 项附条件」是什么性质（均非本批缺陷）

| 项 | 附条件的原因 | 性质与关闭条件 |
|---|---|---|
| `meter_period_list`（清单第 6 项） | 用户 Q5 拍板「电表读数纯派生、P3 建 `meters` 表后才开放」；命令现返回 `not_implemented`「未实现: meter_period：P3 建表后开放」 | **契约先锁、实现后置**的设计约定，不是缺功能；P3 建表并实现 `aggregate::meter_period` 后销 |
| `#99`（WPS P2 用例脆弱性，清单第 17 项备注） | `services::wps_p2::tests::p2_*` 在**非 CI 口径**（`cargo test --workspace --no-fail-fast`，不加 `--include-ignored`）高负载时偶发假红：`P2_E_TIMEOUT` / 「应只有一个进程取得资格」；CI 口径同树 0 红 | **存量脆弱用例**，与本批 P2 改动无关（本轮 t37 未复现：非 CI 679/0/2、CI 681/0/0）；用例改造属后续清理，不影响 P2 交付项结论 |

## 12. 生产重装独立复核（2026-11-26 16:43，落点 `bbf53e5`）

**说明**：重装由队长执行（`deploy/install-macos.sh`）；本节全部数字与结论由我**自己跑命令复得**，不是抄队长给的输出。原始日志：`重装验证-20261126/日志/01-artifacts.txt`、`05-errlog-tail.txt`、`06-web-assets.txt`、`07-prod-db.txt`、`08-gates.txt`。

### 12.1 六项事实（自跑）

| # | 项 | 实测值 | 命令 |
|---|---|---|---|
| 1 | 生产二进制路径 | `/Users/apple/Library/Application Support/Center/bin/center-server` | `ls -l` |
| 2 | 大小 / mtime | **10,680,352 B** / **2026-11-26 16:43:33**（晚于最后一个 P2 代码提交 `884fe09`，也晚于本批文档提交 `bbf53e5` 的 16:41） | `stat -f '%z %Sm'` |
| 3 | `codesign -v` | **exit 0**；`Mach-O thin (arm64)`、`flags=0x2(adhoc)`、`Signature=adhoc` | `codesign -v` / `codesign -dv` |
| 4 | 进程 pid | **30665**（旧 30646 已随 bootout 退出） | `pgrep -fl 'Center/bin/center-server'` |
| 5 | `/api/health` | **200** `{"ok":true,"version":"0.25.0"}` | `curl -s -w '%{http_code}'` |
| 6 | sha256 | `b43a8bae97beda9a9c79618e179f5440f706722555afbbe254e8be7a5bcf1656` | `shasum -a 256` |

`err.log`（`~/Library/Application Support/VoucherStudio/logs/center-server.err.log`）本次重启段的关键行：

```
[2026-11-26 16:43:33] INFO  退出前备份完成：voucher-snapshot-20261126-164333.zip
[2026-11-26 16:43:33] INFO  Center 服务端已退出
[2026-11-26 16:43:34] INFO  数据目录：/Users/apple/Library/Application Support/VoucherStudio
[2026-11-26 16:43:34] INFO  前端目录：/Users/apple/Library/Application Support/VoucherStudio/web
[2026-11-26 16:43:34] INFO  P2Gate 已按签署授权 Open：signed_by=用户本人（长期只读授权确认单 v0.1，2026-11-25） signed_at=2026-11-25T22:27:00+00:00 tables=[3, 4] daily=22:00
[2026-11-26 16:43:34] INFO  WPS 扫描调度：下一次 22:00（18985 秒后）
[2026-11-26 16:43:34] INFO  Center 服务端已监听 http://127.0.0.1:8787
[2026-11-26 16:43:34] INFO  主数据巡检完成：无重名项目
```

`logs/logbook.jsonl` 末条：`2026-11-26T16:43:33 backup 退出前备份完成：voucher-snapshot-20261126-164333.zip`。

### 12.2 产物同一性：生产二进制 = 本仓库 `bbf53e5` 的 release 构建

队长给的 sha256 与 `target/release/center-server` 不同（安装脚本会 ad-hoc 重签），所以换了一条不依赖签名的判定：

```bash
cp <prod> /tmp/t38/sig/prod.bin ; cp <repo>/target/release/center-server /tmp/t38/sig/release.bin
codesign --remove-signature /tmp/t38/sig/prod.bin /tmp/t38/sig/release.bin
cmp -l /tmp/t38/sig/prod.bin /tmp/t38/sig/release.bin
```

- 去掉签名后两者**大小相同**（10,659,248 B）；
- `cmp -l` **只有 1 处不同**：偏移 `1715`（八进制输出 `001` vs `002`，即 `0x01`/`0x02`），落在 Mach-O 文件头 load commands 区（`__LINKEDIT` 段描述附近），不在代码段/数据段；
- 分段哈希（`otool -s <seg> <sec> | tail -n +2 | shasum -a 256`）**全同**：`__TEXT,__text`、`__TEXT,__cstring`、`__TEXT,__const`、`__DATA,__data` 四个段 prod==release。

证据：`日志/03-binary-diff.txt`、`日志/04-section-hashes.txt`。结论：生产跑的就是本仓库这份 release 构建（除签名与 1 字节头部字段）。

### 12.3 前端资产同一性

| 项 | 实测 |
|---|---|
| 生产 `~/Library/Application Support/VoucherStudio/web/assets` | 15 个文件 |
| 仓库 `dist/assets` | 15 个文件 |
| 逐文件 sha256 | **全部相同**（`diff <(prod shasum) <(dist shasum)` 无输出） |
| `index.html` | 两侧 sha256 同为 `948b7f73ff425df0c6411c4ee2996760ca2f105fa2fb37f5493162e1477037ef` |
| 新命令字面量 | 生产资产里 `document_status_bulk` 命中 `index-dXYHToYZ.js`；`party_category_list` / `project_type_list` 命中 `AccountingViewsPage-gg5HGjbV.js` 与 `index-dXYHToYZ.js`；`单据状态` 命中 `DataPage-tGNuwK7q.js` |

证据：`日志/06-web-assets.txt`。

### 12.4 命令注册：判据修正 + 决定性证据

**先纠正一条判据（队长已采纳）**：原计划的「无会话时应 401/403 而不是 404 unknown_command」**在本服务上不成立**，因为鉴权先于分发：

- `crates/center-server/src/http.rs:225-227`：`("POST", cmd_path) if cmd_path.starts_with("/api/cmd/") => { require_user(&st, &headers)?; … rpc::run(...) }` —— 未登录一律 401，命令名不参与判断；
- 实测（生产 8787，装后）：`counterparty_arap_list` / `document_status_bulk` / `party_category_list` / 不存在的 `nosuch_command_xyz` **四条全 401**（`日志/09-http-probe.txt`）；
- 另两处口径修正：路由是 **`POST /api/cmd/<命令名>`**（不是 `/api/cmd`）；**已登录时未注册命令返回 `400` + `code=unknown_command`**（不是 404）——在临时实例上实测（`日志/09-http-probe.txt` 第 10 段）。
- `strings` 依旧不可用（#106 的坑）：生产二进制里 `document_status_bulk`、`counterparty_arap_list`、`document_create`、`counterparty_list` 计数**全 0**（`日志/02-literals.txt` 首段）。

**决定性证据（不碰生产、不猜字面量）**：把**生产二进制原文件**复制到 `/tmp`，用**隔离数据目录 + 临时端口**启动（`CENTER_DATA_DIR=/tmp/t38/prodrun-data`、`:8842`、临时密码、临时 secrets 文件；生产库与 8787 全程未参与），登录后逐条 `POST /api/cmd/<命令名>`：

| 命令 | HTTP | 返回要点 | 判断 |
|---|---|---|---|
| `counterparty_arap_list` | 200 | 74 行，含 `categoryLabel":"工商业客户-企业"`（t30 新增字段） | 已注册且是 P2 代码 |
| `project_pl_list` | 200 | 63 行 | 已注册 |
| `station_cash_list` | 200 | 63 行 | 已注册 |
| `aggregate_totals` | 200 | `{netUnsettledCents:0,…}` | 已注册 |
| `party_category_list` | 200 | 11 项（`01`…`11`，t30 新增命令） | 已注册且是 P2 代码 |
| `project_type_list` | 200 | 7 项（GY/ZC/CQ/DQ/DL/HZ/XM） | 已注册且是 P2 代码 |
| `meter_period_list` | 400 | `not_implemented`「未实现: meter_period：P3 建表后开放」 | 已注册（按设计） |
| `document_status_bulk` | 400 | `invalid_args`「参数 voucherIds 解析失败…」——**说明已分发到命令实现**（未注册只会是 `unknown_command`） | 已注册且是 t33 代码 |
| `document_list` | 200 | `[]`（空库） | 已注册 |
| `settlement_create` | 400 | `invalid_args`「参数 documentId 解析失败…」 | 已注册 |
| `nosuch_command_xyz`（对照） | 400 | `unknown_command`「未知命令：nosuch_command_xyz」 | 证明「未注册」长这样 |

证据：`日志/10-prod-binary-commands.txt` 与 `日志/prodcmd-*.json`。
**结论**：生产二进制（sha256 `b43a8bae…`，与生产同文件）确实注册了 P1 与 P2 的全部命令；`unknown_command` 对照组证明这不是「所有名字都 200」的假阳性。
附带一条不依赖运行的判据（队长提供、我复核）：`grep -a -c -F <字面量>` 命中 `category_label`=2、`meter_period`=1、`not_implemented`=1、`v_biz_type_role`=3、`v_project_pl`=3、`v_counterparty_arap`=3，而命令名 `document_status_bulk`/`counterparty_arap_list`/`document_create`=0——`category_label` 是 t30 才引入的字段名，它出现在二进制里说明 P2 后端代码确实装上了（`日志/02-literals.txt`）。

### 12.5 生产库只读核对（`sqlite3 "file:…?mode=ro" -readonly`）

| 表 | 行数 | 与 P1 签收时对比 |
|---|---|---|
| `vouchers` | **368** | 同（P1 368） |
| `parties` | **74** | 同 |
| `projects` | **63** | 同 |
| `documents` | **0** | 同（生产尚未建 P1/P2 单据） |
| `payments` | **0** | 同 |
| `settlements` | **0** | 同 |

视图 5 个：`v_biz_type_role` / `v_counterparty_arap` / `v_document_status` / `v_project_pl` / `v_station_cash`；行数分别为 8 / 74 / 0 / 63 / 63；`PRAGMA quick_check` = `ok`。
**只读**：全程只用 `mode=ro` 连接，未执行任何写语句（无 `INSERT/UPDATE/DELETE/PRAGMA` 写操作；`CREATE`/`ALTER` 一次都没有）。证据：`日志/07-prod-db.txt`。

### 12.6 装后门禁复查（`bbf53e5`，仓库工作树，不作为「重跑 14 项」）

| 门 | 结果 | 日志 |
|---|---|---|
| `bash scripts/guards.sh --selftest` | exit 0（自测 7+3 / 3+2 / 1+1 / 6+6 全过） | `日志/guards---selftest.txt` |
| `bash scripts/guards.sh layering` | exit 0 | `日志/guards-layering.txt` |
| `bash scripts/guards.sh platform` | exit 0 | `日志/guards-platform.txt` |
| `bash scripts/guards.sh web` | exit 0（「Web 四门 + 文档防回潮全部通过」） | `日志/guards-web.txt` |
| `bash scripts/audit.sh --fast` | exit 0，**FAIL 0 ｜ WARN 6** | `日志/audit-fast.txt` |

WARN 6 条与 t37 逐字相同：`跳过门禁（--fast）`、「`panic!` 共 2 处」、「`unwrap_or_default` 共 40 处」、「`SQL format!` 拼接 22 处」、「`catch` 块：完全空 0 处（应为 0）；静默 33 处」、「有 11 处「待补/未实装」措辞」。14 项全量门禁不重复跑（t37 已在 `c7719c9` 全绿，`bbf53e5` 只有文档提交，见 `终验复跑/t37/`）。

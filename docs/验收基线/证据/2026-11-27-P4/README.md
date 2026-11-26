# P4 终验与验收取证（A1–A14）

- **任务**：t67「P4 终验与验收取证：A1–A14 逐条实证」
- **执行人**：verifier（独立于实现方；本目录全部命令与原始输出由 verifier 亲自跑）
- **基线**：`git rev-parse HEAD` = `50888a7`（docs: P4 计数收口），开工前 `git status --porcelain` **0 行**
- **工位**：干净 worktree `/tmp/t67/wt`（`git worktree add --detach 50888a7`）+ 独立 target `/tmp/t67-target`；真浏览器用临时数据目录 `/tmp/t67/ui-data` 与临时端口 **8851**；生产库只用 `.backup` 只读副本（`/tmp/t67/prodcopy`）
- **未做**：未改产品代码（唯一的临时改动见 A13 反向验证，已 `git checkout --` 还原并留前后两次输出）、未碰生产库与 8787、未调用真实 WPS/DeepSeek、未改 README/清单1/开发日志里的任何数字

## 0. 结论

**总体结论：需修改后重申（不建议现在签收）。**

A1–A14 中 **12 条通过**、**2 条不通过**（A9、A12）；另外在 A2 的执行过程中发现 1 个 **P4 新引入的数据损坏缺陷**（F1，高危）。数据层（迁移、校验、三态、先例区间、读时派生、生产副本幂等）全部实测通过；不通过的两条都在「交付项的可达性 / 门禁的稳定性」上：

| # | 结论 | 一句话 |
|---|------|--------|
| A1 | 通过 | 九列可回补、二次 init 不重复、`user_version` 恒 4 |
| A2 | **通过（九字段）＋发现 F1** | 九字段逐个更新只动自己；但同一入口会把 `has_storage` 清零 |
| A3 | 通过 | 投资比例/并网日期的后端驳回文案与合法落库 |
| A4 | 通过 | 无编码老项目在列表里 200、读出空串、库里仍 NULL |
| A5 | 通过 | 大小写互校 / 主数据缺失 / 样本不足三态可区分且不写库 |
| A6 | 通过 | 3 笔先例区间、端点闭区间、库存单排除 |
| A7 | 通过 | 期间锁只警示「OCR 真填过的日期」 |
| A8 | 通过 | 读时派生：无 warn 列、解锁即消失 |
| A9 | **不通过** | 右栏警示块在真实链路**不可达**（F2） |
| A10 | 通过 | 列表路径不下发 warnings、详情按需派生 |
| A11 | 通过 | 生产副本两次 init：368 张不变、无新增表、九列补默认值 |
| A12 | **不通过** | 14 项门禁中 `cargo test` 两轮全量各红 1 例（F3/F4）；CI 口径 771/0/0 绿 |
| A13 | 通过 | 蓄意破坏判据 → 用例变红；还原 → 复绿（前后两次输出都在） |
| A14 | 通过 | `ocr_check` 18 例清单与新增用例核对一致 |

## 1. 逐条证据

命令一律在 `/tmp/t67/wt`（干净 worktree）或主树执行；原始日志在 `日志/`，探针源码在 `源码/`。

### A1 迁移幂等：九列可回补、二次 init 不变、`user_version` 恒 4

`cargo test -p voucher-core --test t67_core -- --nocapture`（`日志/probe-core.log`）

```
A1 初始列数 35，九列齐备
A1 删九列后 26 列: contract_no=0 payment_terms=0 invest_ratio=0 grid_date=0
   salesperson=0 build_team=0 archive_contract=0 archive_acceptance=0 archive_invoice=0
A1 重跑 CoreContext::init → 35 列，九列全在；存量行 invest_ratio=100.0、archive*=0、
   grid_date=NULL、四文本=''
A1 第二次 schema::init 列清单与指纹均未变；user_version=4
```

### A2 九字段逐个更新只动自己（＋F1）

`日志/probe-core.log` 里九段 `A2 ... 变动列=[...]` 各自只有该字段本身（contract_no / payment_terms / invest_ratio / grid_date / salesperson / build_team / archive_contract / archive_acceptance / archive_invoice 各 1 行）。九字段口径**通过**。

同一次执行记录了 F1：

```
A2 改 salesperson → 变动列=["salesperson","has_storage"]（has_storage 由 1 变 0）
```

F1 的端到端复现（真服务 8851 + 命令层，`日志/a2-has-storage-clobber.txt`）：

```
-- 2) 改前： GY-2026-038|T67含储能项目|1|          ← has_storage=1
-- 3) 只传销售员（主数据页「九项资料」表单本来就只发改动字段）
   {"id":"GY-2026-038","name":"T67含储能项目","salesperson":"王五","hasStorage":false}
-- 4) 改后回读： GY-2026-038|T67含储能项目|0|王五   ← has_storage 被清零
```

### A3 投资比例 0–100 / 并网日期格式

`cargo test -p voucher-api --test t67_api -- --nocapture`（`日志/probe-api.log`）

```
A3 建项目 → GY-2026-038
A3 investRatio=101 → code=invalid message=无效操作: 投资比例必须在 0–100 之间（百分比），收到 101
A3 investRatio=-1  → code=invalid message=无效操作: 投资比例必须在 0–100 之间（百分比），收到 -1
A3 gridDate=2026-3-1   → code=invalid message=无效操作: 并网日期「2026-3-1」格式应为 YYYY-MM-DD
A3 gridDate=2026-02-30 → code=invalid message=无效操作: 并网日期「2026-02-30」格式应为 YYYY-MM-DD
A3 合法值 investRatio=60.0 gridDate="2026-06-30"
```

### A4 无编码老项目仍可列表（P4-d）

```
A4 列表 200，共 64 行；老行读出 code=String("") type=String("") year=0 typeLabel=String("")
A4 库内原值 code=None type=None year=None（应全 None）
A4 改无编码行的九项资料 → salesperson="张三" investRatio=80.0
```

### A5 三类校验三态可区分、不写库

```
A5-① 大小写不一致 → Warn：「大小写不一致：小写 1200.00 元，大写 1000.00 元（差 200.00 元），请核对」
A5-② 主数据缺失 → Warn（往来/项目各一条），documents 计数 0 → 0（未写库）
A5-③ 2 笔先例 → Unknown：「样本不足（2 笔，需 ≥ 3 笔），不比较」
```

### A6 同类先例区间（3 笔起判、端点闭区间、排除库存单）

```
A6 3 笔 [100000,120000,140000] → Pass  sample=3 min=100000 max=140000
A6 端点 100000 / 140000 → Pass（闭区间）
A6 99999 / 140001 → Warn：「偏离历史区间：本次 … 元，历史 1000.00–1400.00 元（3 笔），请确认」
A6 库存单（9,999,999 分，材料/采购入库）被排除 → material 样本 0 → Unknown
```

### A7 期间锁只警示「OCR 真填过的日期」

```
A7-① 手录单 2026-03-15（锁 2026-03）warnings=[]，snapshots 里 ocr_fill=0 条
A7-② OCR 改日期为 2026-03-16 → 恰好 1 条 {"field":"date","code":"period_locked","message":"期间已锁，请确认"}
A7-③ OCR 只填金额（日期保持 2026-11-27）→ warnings=[]
```

### A8 读时派生（不落列、解锁即消失）

```
A8 锁定期详情 1 条；PRAGMA table_info(vouchers) 无 warn* 列
A8 解锁后 warnings=[]，snapshots 2 → 2（派生不写库）
```

### A9 右栏显示后端 warnings —— **不通过（F2）**

真浏览器（8851，三张造出来的凭证，`日志/a9-dom.txt`、`日志/a9-api-warnings.log`、`截图/`）：

| 凭证 | API `get_voucher().warnings` | 页面 `.callout`（封账） | 页面 `[data-warnings]` | 识别结果卡 |
|------|------------------------------|------------------------|------------------------|------------|
| T67-OCR-LOCKED（id=1，2026-03-15，锁期） | **1 条 period_locked** | 有 | **无** | 「⚠ 1 条提示 / 期间已锁，请确认」 |
| T67-MANUAL-LOCKED（id=2，2026-03-20，锁期） | 0 条 | 有 | 无 | 无（无 OCR 快照） |
| T67-OPEN（id=3，2026-04-10，未锁） | 0 条 | 无 | 无 | 无 |

console errors 0 条。**三例的 `[data-warnings]` 全部不出现**：唯一「后端确有一条 `period_locked`」的凭证在页面上也看不到该块。

### A10 列表路径不下发 warnings

```
A10 list_vouchers 返回 20 行（total=30），耗时 760.167µs；
    首行键 = amountCents counterparty createdAt description id ledgerRef note status tags updatedAt voucherDate voucherNo
A10 列表行里是否出现 warnings 字段：false
A10 同凭证详情 warnings=[]（列表 0 条 vs 详情按需派生）
```

浏览器侧请求（`日志/a9-dom.txt` 同页采集）：`list_vouchers` 1 次，换凭证时只有 `get_voucher` 1 次/张，没有任何「按行补 warnings」的请求。

### A11 生产库副本两次 init：368 张不变、无新增表、九列补默认值

```
备份：sqlite3 "file:…/voucher.db?mode=ro" ".backup /tmp/t67/prodcopy/voucher.db" → 2,805,760 B
基线：user_version=4  vouchers=368  parties=74  projects=63  表数 50
      projects 列（基线）：… share_ratio（**尚无 P4 九列**，说明生产二进制仍是 21:03 版）
init 第 1 遍 / 第 2 遍：exit=0「没有待归档凭证。」
init 后：user_version=4  vouchers=368  parties=74  projects=63  表数 50
表清单 diff（before vs after）：无新增表
projects 九列已补：contract_no payment_terms invest_ratio grid_date salesperson build_team
                   archive_contract archive_acceptance archive_invoice
九列取值：63 行全部 invest_ratio=100.0、archive* 全 0、grid_date 全 NULL、四文本全 ''
```

### A12 14 项门禁 —— **不通过（F3/F4）**

`bash /tmp/t67/gates.sh`（主树 HEAD `50888a7`，工作区 0 行；`日志/gates/门禁汇总.txt` 与 15 份分门日志）

| # | 门 | exit | 耗时 | 结果 |
|---|----|------|------|------|
| 1 | `npm run typecheck` | 0 | 3s | — |
| 2 | `npm run lint` | 0 | 3s | — |
| 3 | `npm run format:check` | 0 | 12s | — |
| 4 | `npm run test` | 0 | 5s | **61 文件 / 392 例通过** |
| 5 | `npm run build` | 0 | 2s | — |
| 6 | `cargo fmt --all --check` | 0 | 0s | — |
| 7 | `cargo clippy --workspace --all-targets -- -D warnings` | 0 | 43s | 仅 `proc-macro-error2` future-incompat 提示 |
| 8 | `cargo test --workspace --no-fail-fast` | **101** | 83s | **768 passed / 1 failed / 2 ignored** |
| 9 | `cargo test --workspace --no-fail-fast -- --include-ignored`（CI 口径） | 0 | 80s | **771 passed / 0 failed / 0 ignored** |
| 10–13 | `guards.sh --selftest / layering / platform / web` | 0 | 1s/0s/14s/0s | — |
| 14 | `bash scripts/audit.sh --fast` | 0 | 21s | **FAIL 0 ｜ WARN 6** |

audit 的 6 条 WARN（原文）：`跳过门禁（--fast）`、`panic! 共 2 处`、`unwrap_or_default 共 40 处`、`SQL format! 拼接 27 处`、`catch 块：完全空 0 处（应为 0）；静默 43 处`、`有 11 处「待补/未实装」措辞`。

`cargo test` 的失败**可复现为不稳定**（同一提交、同一棵树）：

- 第 1 次全量：`services::wps_p2::tests::p2_https_hostname_mismatch_stops_before_http_request` → `left: "P2_E_TIMEOUT" / right: "P2_E_HOST"`（`日志/gates/cargo-test.txt`）
- 第 2 次全量（重跑）：`services::accounting::tests::missing_category_mapping_is_reported_not_guessed` → `duplicate column name: meter_month`（`日志/a12-cargo-test-rerun.log`）
- 单跑各 3–5 次全绿（`日志/a12-flaky-single.log`、`日志/a12-accounting-single.log`）
- CI 口径同树 771/0/0 exit 0

计数核对（与 t66 自述比对）：Rust 静态 `#[test]` = `crates/voucher-core/src` **344** + `tests` **263** = **607**（一致）；`cargo test -p voucher-core --lib -- --list` = 344（一致）；前端 **61 文件 / 392 例**（一致）；audit **FAIL 0｜WARN 6**（一致）。**唯一不一致的是非 CI 口径的全量结果**：自述 769/0/2，实测 768/1/2（另有偶发时红到 accounting 模块）。

### A13 反向验证：蓄意破坏判据 → 必须变红 → 还原 → 复绿

临时改动（worktree 内）`crates/voucher-core/src/services/ocr_fields.rs` 的 `date_came_from_ocr_conn` 开头加短路 `if std::env::var("T67_FORCE_OCR_DATE").is_ok() { return Ok(true); }`（等价「闸门恒真」，+5 行）：

```
T67_FORCE_OCR_DATE=1 cargo test -p voucher-core --test ocr_check manual_voucher_in_locked_period_stays_silent
→ FAILED：手录单不该挂期间锁警示：[FieldWarning { field: "date", code: "period_locked", message: "期间已锁，请确认" }]
```

还原命令与结果：

```
git checkout -- crates/voucher-core/src/services/ocr_fields.rs   # git diff --stat 空
cargo test -p voucher-core --test ocr_check -- locked
→ 3 passed（manual / ocr_amount_only / ocr_filled）
```

原始输出：`日志/a13-reverse-red.log`、`日志/a13-restore-green.log`。

### A14 `ocr_check` 用例清单与新增用例

```
cargo test -p voucher-core --test ocr_check -- --list → 18 tests, 0 benchmarks
```

18 个用例名见 `日志/a14-ocr-check-list.log`（含 `amount_case_*` / `master_data_*` / `prefix_*` / `precedent_*` / `report_combines_*` / `manual_voucher_in_locked_period_stays_silent` / `ocr_filled_date_in_locked_period_warns_exactly_once` / `ocr_filled_date_in_open_period_stays_silent` / `warning_disappears_after_unlock_of_ocr_filled_date` / `ocr_that_only_filled_amount_does_not_warn_for_locked_period`）。

## 2. Findings（编号 / 严重度 / 可执行措辞）

### F1（**高**）`project_master_update` 的部分更新会把 `has_storage` 清零

- **位置**：`crates/voucher-core/src/services/projects.rs:789-820`（`update_project` 的 UPDATE 里 `has_storage=?5` 取 `if input.has_storage {1} else {0}`，而 `ProjectInput.has_storage` 是**非 Option** `bool`，缺省 false）；命令与前端入口都属 P4 新代码（`git log -S 'pub fn update_project'` → `56900ab`，`-S '"project_master_update"'` → 同一提交）。
- **触发现场**：`src/pages/MasterDataPage.vue:300-368` 的「九项资料」表单**只把改动字段放进 payload**（`if (ratio !== f.original.investRatio) payload.investRatio = ratio;` 同款逐字段判断），从不发 `hasStorage`。
- **后果**：在界面里改任意一项九项资料（例如只改销售员），该项目的「是否含储能」被静默改为「否」——主数据被改坏且无提示、无留痕。
- **证据**：`日志/probe-core.log`（A2）、`日志/a2-has-storage-clobber.txt`（真服务 + 命令层端到端，`has_storage` 1→0）。
- **建议修法**：把 `ProjectInput.has_storage` 改 `Option<bool>`（`None` = 不动，与九列同一套 `text_set`/`flag` 口径），或让 UPDATE 用 `has_storage=COALESCE(?5, has_storage)`；补一条「只传 salesperson 时 has_storage 不变」的服务层用例。

### F2（**中高**）P4-g 的「右栏显示后端 warnings」在真实链路不可达

- **位置**：`crates/voucher-core/src/services/voucher_mgr.rs:367-404`（详情只产出 `period_locked` 一种 warning）+ `src/components/voucher/VoucherEditor.vue:490-492`（`visibleWarnings` 在 `lockedPeriod` 为真时过滤掉 `period_locked`）。
- **机理**：`period_locked` 只在该凭证所在期间**已锁**时产生；而 `lockedPeriod` 用的是同一张 `period_locks` 表（`api.listPeriodLocks()` → `list_period_locks`）。两者同源 ⇒ 有 warning 必然 `lockedPeriod` 为真 ⇒ 该条被过滤 ⇒ `[data-warnings]` 在真实页面永不出现（单测能过是因为直接注入 `detail.warnings`）。
- **证据**：`日志/a9-dom.txt`（API 有 1 条、页面无块）、`截图/t67-a9-1-ocr-locked.png`。
- **补充**：同一句提示在「识别结果」卡（`OcrResultCard` ← `ocr_preview_fields`）里仍然可见，信息未丢失——所以这是「交付项未达成」，不是「用户看不到任何提示」。
- **建议修法**：二选一——① 把 `period_locked` 从去重名单里放出来（封账 callout 与逐字段警示职责不同：前者说「不能改」，后者说「这一项是 OCR 填的」）；② 后端详情除 `period_locked` 外也产出 `amount_outlier` / `master_data_*` 等 code，让「其它 code 照常显示」这条分支真的有输入。改完补一条「锁期 + OCR 改日期 ⇒ 页面出现 `[data-warnings]`」的组件用例。

### F3（**中**）全量非 CI 口径测试不稳定：临时库目录名撞车导致并行迁移失败

- **现象**：同一提交 `50888a7`、同一棵树，两次 `cargo test --workspace --no-fail-fast` 各红 1 例（`wps_p2` 超时 / `accounting` 撞列），单跑全绿（`日志/a12-cargo-test-summary.txt`）。
- **根因（已复现）**：`crates/voucher-core/src/services/accounting.rs:1223-1237` 的测试 `ctx()` 用 `temp_dir()/vs-accounting-{pid}-{nanos}` 命名库目录；macOS 上 `SystemTime::now()` 粒度粗（实测连续两次取值相同 **45/49**、最小 delta **0 ns**），并行用例会撞到同一目录 → 两个 `Database` 在同一文件上同时跑 `schema::init` → `has_column` 读到旧 schema 后 `ALTER` 撞列。
- **决定性的复现**：临时用例 `源码/t67_collision.rs.txt` 强制两线程用同一目录并发 init，**20 轮 20 次失败**（`duplicate column name: attachment_required / customer_code / grid_date / invest_ratio / salesperson / ledger_booked_at`、`database is locked`，`日志/a12-collision-summary.txt`）。
- **范围**：同款「pid+nanos」命名在 `crates/*` 共 36 个文件里出现；本次症状只落在 `accounting` 模块（同模块 6 个用例并行）。
- **与 P4 的关系**：失败列里出现 `grid_date / invest_ratio / salesperson`（P4 九列）只是因为迁移顺序靠后；九列的迁移本身有 `has_column` 守卫、A1 已实测幂等。**属测试隔离缺陷，不是产品缺陷**，但它让「门禁全绿」不成立。
- **建议修法**：本仓已有 `vendor-core/tests/common::test_ctx()`（`tempfile::TempDir`，全局唯一）；把 `accounting.rs` 这类自建 `ctx()` 换成 `common::test_ctx()`，或至少改成「进程内原子计数器」而非时钟。

### F4（**低**）`wps_p2` 网络类用例在并行全量下偶发超时（#99 家族）

- `p2_https_hostname_mismatch_stops_before_http_request` 在全量并发时拿到 `P2_E_TIMEOUT`（期望 `P2_E_HOST`），单跑 3/3 绿（`日志/a12-flaky-single.log`）。与 P4 改动无关，属既知 #99 家族；建议给这类用例加串行标记（`--test-threads=1` 的分组或 `serial`）。

## 3. 边界与未做

- 全部数据来自**临时目录**（`tempfile` / `/tmp/t67/ui-data`）与**生产库只读副本**；生产库、8787 生产实例、真实 WPS/DeepSeek 全程未触碰。
- A9 的浏览器走查用调试构建的 `center-server`（由 worktree `50888a7` 编出）+ 仓库 `dist`（本次门禁 `fe-build` 产物），临时端口 8851，跑完已停。
- 未改 `README.md` / 清单1 / 开发日志的任何数字（三处 567 / 607 / 61 文件 392 与实测一致，见 A12）。
- A12 的两次全量重跑会写入各自 target 目录（`/tmp/t67-target`、主树 `target/`）；主树 `target/` 属构建产物、不入库。

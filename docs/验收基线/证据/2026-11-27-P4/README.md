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

---

# 二次终验（2026-11-27，t72）

- **执行人**：verifier（仍由我独立复核，不采信实现方自述）
- **基线**：`git rev-parse HEAD` = **`20fff78`**（fix(core): P2 本机桩服不再假超时…收 #99/F4），开工前 `git status --porcelain` **0 行**
- **被复验的四项修复**：F1 `fe4e7e7`（`ProjectInput.has_storage → Option<bool>`）、F2 `4d3b29d`（「期间已锁」并进封账 callout，撤销 t65 的过滤）、F3 `f289bd1`（测试临时目录改 TempDir/原子序号）、F4 `20fff78`（桩服 accept 不再假超时）
- **工位**：干净 worktree `/tmp/t72/wt` + 独立 target `/tmp/t72-target`；真浏览器用临时数据目录 `/tmp/t72/ui-data` 与临时端口 **8851**（`dist` 取主树本次 `fe-build` 产物）；生产库与 8787 全程未触碰
- **本节不改上一节**：上一轮的 A1–A14 结论、F1–F4 与「需修改后重申」原样保留（那是当时的时点结论）；本节是复验后的新时点

## 0b. 结论（三档）

**可提交签署（附两条已知项，见 §2b-附注）。**

A2 / A9 / A12 三条本轮重点复核全部转绿；F1–F4 四项修复都能被独立证据钉住：

| 项 | 上一轮（50888a7） | 本轮（20fff78） |
|----|------------------|-----------------|
| A2 九字段 + `has_storage` 回归 | 九字段通过，**F1 高危**（只改销售员把储能清零） | 九字段通过；**只改销售员后 `has_storage` 仍为 1**；显式 `false` 仍能清 |
| A9 右栏警示可见性 | **不通过**（`[data-warnings]` 真实页面永不出现） | **通过**：封账 callout 内出现「期间已锁，请确认（该日期由 OCR 识读填入…）」，可见警示区**只有一块**；未封账时独立成块 |
| A12 14 项门禁 | **不通过**（`cargo test` 2 次全量各红 1 例） | **通过**：14 项全 exit 0；`cargo test --workspace --no-fail-fast` **连跑 3 次全 0 failed**；CI 口径 773/0/0 |
| F3 测试隔离 | 同款 `pid+nanos` 命名 36 处撞目录 | 20 轮并发上下文两两目录不同、全绿；**蓄意同目录并发**（空目录 10 轮）9 轮报错、1 轮双成功，事后库均完好（会响，不静默写坏） |
| F4 桩服假超时 | — | workspace 连跑 3 次 0 failed（本轮即判据） |

两条已知项（不影响签署判据，但要记账）：①三处文档计数仍写 `607 / 61 文件 392`，本批新增用例后实测 **`608`（344 单元 + 264 集成）/ `61 文件 393`** ⇒ audit 从 WARN 6 升到 WARN 10，其中 4 条是计数漂移；②「识别结果」面板（P4 前既有，走 `ocr_preview_fields`）会把同一句后端 message 再列一次，属不同上下文，非 F2 回归。

## 1b. A2 复跑：九字段逐个只改自己 + `has_storage` 回归（本轮必须绿）

探针 `源码/t72_core.rs.txt`（`cargo test -p voucher-core --test t72_core -- --nocapture`，`日志/probe-core.log`）：

```
A2 基线指纹：id='GY-2026-038' … has_storage=0 … contract_no='HT-A2' payment_terms='3/7'
            invest_ratio=55.0 grid_date='2026-05-01' salesperson='张三' build_team='李四队'
            archive_contract=1 archive_acceptance=1 archive_invoice=1
A2 只改 contract_no      → 变动列：["contract_no: 'HT-A2' → 'HT-A2-改'"]
A2 只改 payment_terms    → 变动列：["payment_terms: '3/7' → '5/5'"]
A2 只改 invest_ratio     → 变动列：["invest_ratio: 55.0 → 30.0"]
A2 只改 grid_date        → 变动列：["grid_date: '2026-05-01' → '2026-06-01'"]
A2 只改 salesperson      → 变动列：["salesperson: '张三' → '王五'"]
A2 只改 build_team       → 变动列：["build_team: '李四队' → '赵六队'"]
A2 只改 archive_contract → 变动列：["archive_contract: 1 → 0"]
A2 只改 archive_acceptance → 变动列：["archive_acceptance: 1 → 0"]
A2 只改 archive_invoice  → 变动列：["archive_invoice: 1 → 0"]
test result: ok. 4 passed; 0 failed   （含 A2 / F1 / F3×2）
```

**F1 回归（服务层，自造数据）**：

```
F1 建库后：has_storage=1 capacity_kw=123.5 contract_amount_cents=4500000
F1 只改 salesperson 后：has_storage=1 capacity_kw=123.5 contract_amount_cents=4500000 salesperson='王五'
F1 变动列：["salesperson: '' → '王五'"]          ← 只有 1 列，储能/容量/合同额都没被带走
F1 显式 hasStorage=false → has_storage=0          ← Option 语义的另一半仍成立
```

**F1 回归（命令层，走界面真实载荷）** `源码/t72_api.rs.txt`（`日志/probe-api.log`）：

```
F1 建项目 → GY-2026-038；hasStorage=true
F1 只改 salesperson 后 → hasStorage=true salesperson="王五" capacityKw=123.5
F1 只改名后 → hasStorage=true
F1 显式 hasStorage=false → 返回 false；回读 false
test result: ok. 2 passed; 0 failed
```

顺带复核 A3 未回归：`investRatio=101 / -1`、`gridDate=2026-3-1 / 2026-02-30` 四条驳回文案与上一轮逐字一致，合法值 `60.0 / 2026-06-30` 正常落库。

## 1c. A9 复跑：真浏览器，可见警示区只有一块且有 OCR 说明

`源码/t72-walk.mjs.txt`（Playwright 走真实登录：密码框 → `#/workbench` → `#/data` → 点击行展开；`日志/walk.log`、`截图/`）：

| 场景 | 可见 `.callout.warning` | 其中内容 | `[data-warnings]`（可见） | 页面上「期间已锁，请确认」出现次数 |
|------|------------------------|----------|---------------------------|--------------------------------------|
| ① T72-OCR-LOCKED（2026-03-15，已封账） | **1 块** | 「2026-03 已封账…」+ **「期间已锁，请确认（该日期由 OCR 识读填入，请核对是否应落在已封账期间）」** | **无** | 2（封账 callout 1 次 + 识别结果面板 1 次，见附注②） |
| ② 同一张凭证把日期改到 2026-04-10（未封账、不保存） | **1 块** | 「1 条提示 / 不影响保存，请自行确认。期间已锁，请确认」 | **有（独立成块）** | 2（独立警示区 1 次 + 识别结果面板 1 次） |
| ③ T72-MANUAL-LOCKED（手录，2026-03-20，已封账） | 1 块 | 只有封账说明，**无** OCR 说明 | 无 | 0 |

- 页面可见文本里**不出现** `period_locked` 代码字样（三例均 `bodyHasCodeLiteral=false`）。
- console errors：三例全程 **0 条**。
- 截图：`截图/t72-a9-1-locked-ocr.png`（①）、`t72-a9-2-unlocked-independent.png`（②）、`t72-a9-3-manual-locked.png`（③）。

**关于「不能出现两块」的判定口径**：DOM 里 `.callout.warning` 共 2 个，但同一时刻**可见的只有 1 个** —— 数据页对表格版与卡片版各渲染一份编辑器（`.data-expand` / `.data-card-expand`，媒体查询隐藏其一）。本轮统计一律按 `getBoundingClientRect()` 非零过滤，避免把响应式副本误判成「两块提示」。

## 1d. A12 复跑：14 项门禁 + workspace 连跑 3 次

`bash /tmp/t72/gates.sh`（主树 `20fff78`，工作区 0 行；`日志/门禁/门禁汇总.txt` 与 16 份分门日志）

| # | 门 | exit | 耗时 | 结果 |
|---|----|------|------|------|
| 1 | `npm run typecheck` | 0 | 3s | — |
| 2 | `npm run lint` | 0 | 2s | — |
| 3 | `npm run format:check` | 0 | 12s | — |
| 4 | `npm run test` | 0 | 5s | **61 文件 / 393 例通过** |
| 5 | `npm run build` | 0 | 2s | — |
| 6 | `cargo fmt --all --check` | 0 | 1s | — |
| 7 | `cargo clippy --workspace --all-targets -- -D warnings` | 0 | 45s | 仅 `proc-macro-error2` future-incompat |
| 8 | `cargo test --workspace --no-fail-fast` #1 | 0 | 79s | **771 passed / 0 failed / 2 ignored**（50 段） |
| 8′ | 同上 #2 | 0 | 79s | **771 / 0 / 2** |
| 8″ | 同上 #3 | 0 | 83s | **771 / 0 / 2** |
| 9 | `cargo test … -- --include-ignored`（CI 口径） | 0 | 78s | **773 passed / 0 failed / 0 ignored**（50 段） |
| 10–13 | `guards.sh --selftest / layering / platform / web` | 0/0/0/0 | 1s/0s/16s/0s | — |
| 14 | `bash scripts/audit.sh --fast` | 0 | 24s | **FAIL 0 ｜ WARN 10** |

audit 的 10 条 WARN 原文（`日志/门禁/audit-fast.txt`）：

```
[WARN] 跳过门禁（--fast）
[WARN] README 写 voucher-core 607，实测 608
[WARN] 清单1 写 607，实测 voucher-core 608
[WARN] 开发日志写 607，实测 voucher-core 608
[WARN] 清单1 前端写 61 文件 392 用例，实测 61 文件 393 用例
[WARN] panic! 共 2 处
[WARN] unwrap_or_default 共 40 处
[WARN] SQL format! 拼接 27 处
[WARN] catch 块：完全空 0 处；静默 43 处
[WARN] 有 11 处「待补/未实装」措辞      → FAIL 0 ｜ WARN 10
```

其中 4 条是**本批新增用例后文档未同步**（F1 加 1 个 core 用例、F2 加 1 个 web 用例）：静态 `#[test]` 实测 `crates/voucher-core/src` **344** + `tests` **264** = **608**，前端 `find src -name "*.test.ts"` = **61 文件**、vitest 实测 **393 例**。另 6 条与上一轮逐条相同。**未替文档主人改这三个文件**（README / 清单1 / 开发日志不在本轮 in-scope）。

## 1e. F3 复核：会响，不静默写坏

`源码/t72_core.rs.txt` 的两个用例（`日志/probe-core.log`）：

```
F3 同目录库文件 712704 字节，第一个上下文仍存活，开始并发第二个 init
F3 同目录并发 init：第二个也成功（未报错）      ← 已有完整 schema 时不再 ALTER，属「无事可做」
F3 第一个上下文仍可用：projects 列数=35
F3 事后 init 成功：projects 列数=35，projects 行数=63

F3 空目录并发 init 10 轮：双成功 1 轮 / 有报错 9 轮；首轮样本 ["A=None", "B=None"]
F3 第 0…19 轮：…/projects 列数=35            ← 20 轮各自独立 TempDir
F3 20 轮目录两两不同：20 个唯一（应 20）
```

判读：**蓄意**把两个 init 压到同一个空目录时，10 轮里 9 轮当场报错（另 1 轮双成功），而且每轮事后都能正常 init、列数仍是 35 —— 即「撞了会响、不静默写坏」；正常路径（每测各自 TempDir）20 轮并发零冲突，与 `f289bd1` 的修法一致。

## 1f. 复现命令（本轮原样）

```bash
# 门禁（16 行，含 workspace 连跑 3 次）
bash /tmp/t72/gates.sh          # 汇总落在 /tmp/t72/logs-gates/门禁汇总.txt

# 探针（在干净 worktree 里跑，跑完删）
cd /tmp/t72/wt
CARGO_TARGET_DIR=/tmp/t72-target cargo test -p voucher-core --test t72_core -- --nocapture
CARGO_TARGET_DIR=/tmp/t72-target cargo test -p voucher-api  --test t72_api  -- --nocapture

# A9 真浏览器
VOUCHER_T72_UI_DIR=/tmp/t72/ui-data CARGO_TARGET_DIR=/tmp/t72-target \
  cargo test -p voucher-core --test t72_ui_seed -- --nocapture
CARGO_TARGET_DIR=/tmp/t72-target cargo build -p center-server
CENTER_DATA_DIR=/tmp/t72/ui-data CENTER_ADDR=127.0.0.1:8851 CENTER_WEB_DIR="$PWD/dist" \
  CENTER_PASSWORD=t72-verify-2026 CENTER_SECRETS_FILE=/tmp/t72/ui-data/secrets.json \
  ./target/debug/center-server &
node node_modules/.t72-walk.mjs   # 脚本见 源码/t72-walk.mjs.txt
```

## 2b. 附注（两条已知项）

① **文档计数漂移**：三处仍写 `607` 与 `61 文件 392`，实测 `608` / `393`（详情见 §1d 的 4 条 WARN）。属文档同步，不影响功能判据；建议签署前同步，以免 audit 长期停在 WARN 10。
② **同一句提示在「识别结果」面板再出现一次**：`div.ext-warn > span.ext-warn-item`（`ocr_preview_fields` 路径，P4 之前就有）会把 `期间已锁，请确认` 作为 OCR 字段提示列出。它不是 `[data-warnings]` 块，与封账 callout 的合并口径不冲突；但用户在同一页会读到两遍同一句。是否收敛属产品取舍，本轮如实记录、不改代码。

## 3b. 边界

- 只写了 `docs/验收基线/证据/2026-11-27-P4/`；`crates/`、`src/`、`scripts/`、`README.md`、清单1、开发日志均未改。
- 探针与造数脚本都跑在 `/tmp/t72/wt`（worktree）里，主树始终干净；临时服务 8851 与 Playwright 脚本用完即删。
- 生产库与生产实例（8787）全程只读/未触碰；未调用真实 WPS/DeepSeek。

---

# 用户签收（2026-11-28）

- **原话**：「签 p4 和 p5」
- **日期**：2026-11-28
- **来源**：**用户本人在会话中直接下达，非 captain 转述**
- **签收基线**：`8cbc72e7e333a87a02b468156cbd411885cf7a21`
  （`docs: P5 终局计数统一——648（348+300）/ 53 段 822·824 / 64 文件 414 例`）
- **记录人**：verifier（只登记用户决定与范围，不代签、不改任何结论）
- **签收的到底是哪一版**：本目录 §0 的「需修改后重申」是 t67（基线 `50888a7`）的**时点**结论；F1–F4 修复后由 t72 二次终验（基线 `20fff78`）复跑改判为「可提交签署」，见本目录「# 二次终验（2026-11-27，t72）」一节。用户本次签收的是**修复后的 P4**，不是 §0 那一版。

## 签收范围

1. **主数据九字段**：合同编号（`contract_no`）、付款条件（`payment_terms`）、投资比例（`invest_ratio`）、并网日期（`grid_date`）、业务员（`salesperson`）、施工队（`build_team`），以及归档三标记（`archive_contract` / `archive_acceptance` / `archive_invoice`）——`apply_projects_v2` 幂等回补 + `update_project` 逐字段更新 + `project_master_update` 命令 + 主数据页表单。
2. **OCR 二次校验三类**：金额大小写一致性（`amount_case`）、主数据存在性（往来/项目，含前缀剥离）、同类先例金额区间（同往来 + 同 `biz_type`，样本 ≥ 3 笔才比较）。
3. **`document_update_adj` 窄入口**：调整额与调整原因单独成命令（只写 `adj_cents` / `adj_reason`），不再由前端整份回传 `DocumentInput`（收 #105）。

## 已知限制（如实列，不粉饰）

1. **库存/单据方向的录入入口只在核销台**（凭证详情的核销台 `SettlementDesk`），主数据页不提供建单入口——想给某往来/项目补一张应收/应付单，得先从凭证侧进核销台「新建单据并核销」。
2. **并网日期的前端校验是 4-2-2 字面校验**：原生 `<input type="date">` 拦不住手输 `2026-3-1` 这类形状，最终由后端 `check_grid_date` 的 `%Y-%m-%d` 严格解析驳回（错误文案「并网日期「2026-3-1」格式应为 YYYY-MM-DD」）；也就是说**前端提示与后端拒绝可能不同步**，以服务端为准。
3. **OCR 三类校验只提示、不阻断**：`CheckState::Warn` 不拦保存，用户自行确认（2026-11-26 口径）。仪表盘/右栏的警示是「提醒」，不是「闸门」。
4. **同类先例样本把库存单据同等计入**（`direction='stock'` 与其他方向一视同仁，5 个库存子类型都算）：用户 2026-11-27 拍板——同一往来、同一 `biz_type` 的采购入库也属同类先例，故先例区间可能被库存单拉宽/拉偏，属有意取舍。
5. **空码历史项目照常列出、不自动编号**：`code`/`type_code`/`year` 为 NULL 的存量项目在列表里照常显示（读出 `code="" / type="" / year=0`），库内仍是 NULL，**不会**被自动补号；要补号须手工走 `project_master_update`。

## 不在本次签收范围

- P2 聚合视图 / P3 电表电费 / P5 台账模板（各自有独立签收记录，见同日期其它证据目录）。
- 生产装机与数据现状：P4 九字段属**纯 schema 增量**（`projects` 加列），本轮签收不对生产库做任何写入要求；生产装机事实登记在 P5 签收节（同一 HEAD 同一次装机）。

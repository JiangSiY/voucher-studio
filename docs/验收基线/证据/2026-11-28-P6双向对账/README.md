# P6 双向对账（单据 / 流水域）独立验收取证

> 执行人：verifier（独立于 P6 实现方）。**本文件正文只记录实跑结果、不代签；顶部「用户签收」节只登记用户本人的决定（来源、基线、范围），不代表 verifier 的评审结论。**
> 取证日期：2026-11-28（Asia/Shanghai）。
> 基线：`git rev-parse HEAD` = `b49b7fe0185a81634bf9774d7152e6853e07db93`
> （`fix(core): P6 对账文案改人话——去掉函数名/表名/列名`），开工前 `git status --porcelain` = 0 行。

## 用户签收（2026-11-28）

- **来源**：**用户在问答中选「签 P6（推荐）」**（2026-11-28）。记录人 verifier——这是对用户在选项中的选择的登记，**不是直接引语**，也不代用户补语气。
- **签收基线**：`87161f3`（`docs: P6 计数增量收口——674（348+326）/ 57 段 859·861 / 65 文件 423 例（t105）`）；登记时 `git log --oneline -1` 复核一致，工作树 0 行。
- **签收范围**（P6 交付项）：
  1. 对账「钥匙」两列：`documents.ledger_no`（台账单据号）、`payments.ledger_seq`（台账流水序号），各带 `WHERE … IS NOT NULL` 的部分唯一索引，一个台账行只能对一张单据 / 一笔流水。
  2. 四色对账服务 `crates/voucher-core/src/services/recon.rs`：单据域 / 流水域，绿（对上）/ 黄（金额·日期·对方有差）/ 红（本次差集）/ 灰（缺号或重号，无法比对）；容差按「严格大于」判定，未结差不改颜色。
  3. 命令 `recon_compare`（比对，只读）与 `recon_claim`（认领，含 `dryRun` 预演）。
  4. 自动认领：从 `wps_links` / `wps_record_index`（单据 sheet 3、流水 sheet 4）取台账编号写回，已有不同号或目标被占一律记冲突、不覆盖。
  5. 对账页 `#/reconcile`：凭证 / 单据 / 流水三域切换、四色卡片与明细、补号区（先预演 / 确认认领）、`scopeNote` 人话说明。
- **已知限制（照实登记）**：
  1. 对账只走**离线 CSV**；WPS 直连只读金额交叉核查**不做**（理由与时间见 §7 第 1 条）。
  2. `dryRun` 零写入只有**集成用例 + 临时库真机**证据，**生产库没跑过真认领**。
  3. 单次 CSV 未测 **2000 行以上**。
  4. 界面「确认认领」按钮**真机未点过**（走查只点了「先预演」，即写 0 条路径）。
  5. 流水域**缺键组合**用例未覆盖全（同号重复仅有服务层用例）。
- **与正文实跑基线的关系**：§0–§9 的 A1–A10 与两条反向验证实跑于 `b49b7fe`；`b49b7fe..87161f3` 之间只有 `052491d`（本文件取证提交）、`0615a08`/`87161f3`（计数收口）、以及 t104 两笔代码提交 `0a24015`（台账号可显式清空，即 §6-O1 的修复）、`fc38cca`（keyring 用例改用进程唯一账号，即 §6-O2 的修复）。**本次签收未在 `87161f3` 重跑 A1–A10**；如需以签收基线复跑，应另派取证。

## 0. 结论表

| 项 | 结论 | 一句话判据 |
| --- | --- | --- |
| A1 单据域四色 | **通过** | 4 行 CSV + 3 张单据 → 绿 1 / 黄 1 / 红 1 / 灰 1，计数与明细逐条相等；另跑 4 行 CSV + 4 张单据的全色矩阵（含软件单边红、空号灰）= 绿 1 / 黄 1 / 红 2 / 灰 2 |
| A2 流水域按 `ledger_seq` 配对 | **通过** | 同一业务键 `SEQ-1` 在流水域配到 `pay-…`、在单据域配到 `doc-…`；流水域报告只 1 行，单据域独有的 `DOC-ONLY` 不混入 |
| A3 金额差「严格大于」容差才黄 | **通过** | 差 1 分：容差 0 → 黄、容差 1 → 绿；差 100 分：容差 100 → 绿、容差 99 → 黄 |
| A4 未结差不改颜色 | **通过** | 尾差 1 分只回 `unsettledGapCents=1`、`message` 不含「未结差」；尾差 101 分 `message` 出现「未结差」、颜色仍是绿；金额也差时颜色只由金额决定（黄） |
| A5 缺键进灰不进红 | **通过** | 空号行 / 同号重复两行 / 软件无号行 → `red=0`、`gray=4`，reason 分别为 `missing_ledger_ref` ×1、`ledger_duplicate` ×2、`software_missing_key` ×1 |
| A6 红只表示本次差集 + 文案无内部标识 | **通过** | `scopeNote` 原文含「『红』只代表本次差集，不等于台账漏记」；`scopeNote` + 全部 `message` + 界面渲染文本扫描 `ledger_check/ledger_no/ledger_seq/documents/payments/voucher_id` **0 命中**；反证：把 `ledger_check` 塞回 `scope_note` 后断言立刻红 |
| A7 `dryRun:true` 零写入 | **通过** | 预演前后 `documents` 全表快照（逐列 `quote()` 拼接）逐字节相等；同数据真跑后 `claimed=2` 且快照变样；反证：把预演事务改成 `COMMIT` 后断言立刻红 |
| A8 部分唯一索引生效 | **通过** | 第二张单据抢 `G-1` → 拒，文案「台账单据号 G-1 已被另一张单据认领（单据 doc-…）；一个台账行只能对一张单据」；清空首条后可被别行认领 |
| A9 认领冲突不覆盖 | **通过** | 「已有不同号」与「目标被别行占用」两条都进 `conflicts`，库内 `OLD-201` 保留、被占用行仍 `NULL`、占用者 `TAKEN-202` 不动 |
| A10 只读 | **通过** | `compare`（两域各一次）+ `claim(dryRun)` 前后，`documents/payments/vouchers/parties/projects` 五表快照全部相等 |
| 反向验证①（文案检查有效性） | **通过** | 改回含 `ledger_check` 的文案 → A6 红（exit 101）；`git checkout --` 还原后复绿（1 passed） |
| 反向验证②（零写入检查有效性） | **通过** | 把预演事务从 `ROLLBACK` 改成 `COMMIT` → A7 红（exit 101）；还原后复绿（1 passed） |
| 14 项门禁 | **13 绿 / 1 红** | 前端五门、fmt、clippy、goards 四门、workspace（非 CI / CI）均 exit 0；`audit.sh --fast` **exit 1 / FAIL 4**（三处 Rust 计数与清单1 前端计数未随 P6 同步，见 §4.2） |

**总体**：P6 的十条功能验收（A1–A10）与两条反向验证全部通过；门禁只剩「文档计数口径」一项红，属文档同步缺失，不是 P6 功能缺陷（详见 §4.2 / §6-O3）。

## 1. 环境与方法

- 工位：`git worktree add --detach /tmp/t103/wt b49b7fe`，`CARGO_TARGET_DIR=/tmp/t103-target`；主树（`/Users/apple/Downloads/开发/voucher-studio`）工作树 0 行改动，全程未被修改。
- 探针：`crates/voucher-api/tests/t103_probe.rs`（临时测试文件，跑完删除，未入库；全文见 `源码/t103_probe.rs.txt`）。命令层走 `voucher_api::dispatch`，等价于界面走的 `/api/cmd/<命令>`；只改台账号的两处走服务层 `documents::update_ledger_no`（原因见 §6-O1）。
- 造数：全部 `tempdir` + 合成数据；界面走查另建 `/tmp/t103/ui-data`（脚本 `源码/t103_ui_seed.rs.txt`）。
- 未使用生产库、未连 8787、未调真实 WPS。

## 2. A1–A10 逐条

命令（全部在 worktree 内）：

```bash
CARGO_TARGET_DIR=/tmp/t103-target cargo test -p voucher-api --test t103_probe -- --nocapture --test-threads=1
# → test result: ok. 10 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out
```

原始输出：`日志/probe-final.log`（含每条命令的入参与返回 JSON 原文）。

### A1 单据域四色（`a1_four_colors_document_scope`）

- 造数：3 张单据（`T-001` 1000.00 / `T-002` 1000.00 / 第 3 张不登记台账号），CSV 3 行（`T-001` 1000.00、`T-002` 1200.00、`T-003` 300.00）。
- 实测：`rows=3, matched=2, green=1, yellow=1, red=1, gray=1`；明细逐条 `T-001=green/matched`、`T-002=yellow/amount_gap`、`T-003=red/ledger_only`、无号单据 `gray/software_missing_key`；四种颜色的「计数字段」与「明细里该颜色的行数」逐一对齐（探针里直接遍历比对）。
- 全色矩阵（`A1b`）：4 行 CSV + 4 张单据 → `green=1, yellow=1, red=2`（台账单边 + 软件单边各 1）、`gray=2`（CSV 空号行 + 软件无号单），`items.len()=6`。
- 文件:行：计数与展示口径来自 `crates/voucher-core/src/services/recon.rs:176`（`compare_csv`）与 `:483`（`compare_row`）；界面只读 `report.green/yellow/red/gray`（`src/pages/ReconcilePage.vue:443` 起四色卡片）。

### A2 流水域按 `payments.ledger_seq` 配对（`a2_payment_scope_pairs_by_ledger_seq`）

- 同一业务键 `SEQ-1` 同时存在于一张单据与一笔流水：流水域报告 `docId = pay-18ec355eb008c520-c`（`payments` 行），单据域报告 `docId = doc-18ec355eb002ba40-b`（`documents` 行）。
- 反向：单据域独有的 `DOC-ONLY` 在流水域报告里 0 命中（`items.len()=1`、`red=0`），证明两域各查各的表，不串号。
- 文件:行：`load_documents` / `load_payments` 分别查 `documents.ledger_no` 与 `payments.ledger_seq`（`recon.rs:578` / `:625`）。

### A3 容差是「严格大于」（`a3_tolerance_is_strictly_greater`）

| 场景 | 结果 |
| --- | --- |
| 差 1 分，容差 0 | `yellow=1`，`reason=amount_gap` |
| 差 1 分，容差 1 | `green=1`，`reason=matched`（等于不算超） |
| 差 100 分，容差 100 | `green=1` |
| 差 100 分，容差 99 | `yellow=1` |

文件:行：`recon.rs:483` 的 `diff > tolerance`（严格大于）。

### A4 未结只回字段、不改颜色（`a4_unsettled_gap_never_changes_color`）

- 尾差 1 分（台账未结 999.99 / 软件 1000.00）：`unsettledGapCents=1`、`color=green`、`message` 不含「未结差」。
- 尾差 101 分：`unsettledGapCents=101`、`color=green`、`message` 含「未结差」。
- 金额同时差 200 元 + 尾差 101 分：`color=yellow`（颜色只由金额/日期/对方决定），`message` 里既有金额差也有未结差。
- 文件:行：`recon.rs:34`（`UNSETTLED_GAP_HINT_CENTS = 100`）与 `:483` 之后只在 `gap > 100` 时才往 `message` 追加。

### A5 缺键进灰不进红（`a5_missing_or_duplicate_keys_are_gray_not_red`）

- 三种缺键同时出现：CSV 空号行、CSV 同号 `E-2` 重复两行、软件侧无号单据。
- 实测：`red=0, yellow=0, green=0, gray=4`；`reasons = ["missing_ledger_ref", "ledger_duplicate", "ledger_duplicate", "software_missing_key"]`；只有空号行与软件无号行的 `ledgerRef` 为 `null`（两行带号，仍参与重复判定）。
- 文件:行：`recon.rs` 缺键/重复分支（`no_ref_column` / `missing_ledger_ref` / `ledger_duplicate` / `software_missing_key`）。

### A6 红只表示本次差集 + 文案无内部标识（`a6_scope_note_is_human_and_free_of_internal_names`）

`scopeNote` 原文（单据域）：

> 本次只比单据层（按台账单据号配对）。CSV 只覆盖一段时，软件侧多出来的行可能只是「不在本次范围」，所以『红』只代表本次差集，不等于台账漏记。要对凭证，请把上面的域切到『凭证』。

- 断言：含「不等于台账漏记」；`scopeNote` + 每条 `message` 全文不含 `ledger_check` / `ledger_no` / `ledger_seq` / `documents` / `payments` / `voucher_id`。
- 界面侧同一句话原样渲染（`src/pages/ReconcilePage.vue:442`，`data-recon-scope`），浏览器扫描见 §5。
- 反证：见 §3-①。

### A7 `dryRun:true` 零写入（`a7_dry_run_writes_nothing_and_real_claim_does`）

- 造数：2 张凭证各挂 1 张单据，`wps_links`（sheet 3）+ `wps_record_index` 给出 `K-101` / `K-102`。
- 预演：`{"claimed":2,"conflicts":[],"noIndex":0,"skippedExisting":0}`；`documents` 全表快照前后**完全相等**。
- 真跑：同样 `claimed=2`，快照**变样**（证明快照本身能发现写入），之后 `documents` 中确有 `…=K-101` / `…=K-102`。
- 文件:行：`crates/voucher-api/src/recon.rs:117-135`（`dry_run_claim`：`BEGIN IMMEDIATE` → 认领 → `ROLLBACK`）。

### A8 部分唯一索引生效（`a8_partial_unique_index_blocks_second_claim`）

- 第二张单据抢同一台账单据号：`code=invalid`，`message=无效操作: 台账单据号 G-1 已被另一张单据认领（单据 doc-18ec355ec4461330-15）；一个台账行只能对一张单据`（不是 sqlite 原文）。
- 清空首条后，同一号可被另一行认领成功（`ledgerNo=G-1`）。
- 文件:行：索引 `crates/voucher-core/src/db/schema.rs:1597`（`idx_documents_ledger_no … WHERE ledger_no IS NOT NULL`）；人话文案 `crates/voucher-core/src/services/documents.rs:534`。

### A9 认领冲突不覆盖（`a9_claim_conflicts_never_overwrite`）

- 情形一（已有不同号）：单据上已写 `OLD-201`，WPS 索引给 `NEW-201` → `conflicts[0] = {current:"OLD-201", target:"NEW-201", holder:null}`，reason「已有台账单据号 OLD-201，这次 WPS 给出的编号是 NEW-201；保留原号、未覆盖，请人工确认该用哪一个。」
- 情形二（目标被占）：目标 `TAKEN-202` 已被另一行占用 → `conflicts[1] = {current:null, target:"TAKEN-202", holder:"doc-…"}`，reason「台账单据号 TAKEN-202 已被另一行（内部编号 doc-…）占用，未覆盖。」
- 库内：`OLD-201` 保留、被占用行仍 `NULL`、占用者 `TAKEN-202` 不动；`claimed=0`。

### A10 只读（`a10_compare_and_dry_run_are_read_only`）

- 对 `documents/payments/vouchers/parties/projects` 五表各做「逐列 `quote()` 拼接」快照；执行 `compare(document)` + `compare(payment)` + `claim(dryRun)` 后五表快照全部相等（预演 `claimed=1`，说明确实走到了写路径又回滚）。

## 3. 两条反向验证（硬性要求）

改动只发生在 worktree，主树从未改动；两次都已 `git checkout --` 还原（`git diff --stat` 为空）。改动原文与还原命令见 `源码/reverse-验证-改动.txt`。

### ① 把 `scope_note` 改回含 `ledger_check` → A6 必须红

```bash
# crates/voucher-core/src/services/recon.rs:283  「本次只比{}层（按台账{}配对）…」→ 插入「ledger_check 」
cargo test -p voucher-api --test t103_probe a6_scope_note -- --nocapture
# → thread 'a6_…' panicked: scopeNote 含内部标识「ledger_check」（用户可见文案不许出现）
# → test result: FAILED. 0 passed; 1 failed   exit=101
git checkout -- crates/voucher-core/src/services/recon.rs
cargo test -p voucher-api --test t103_probe a6_scope_note -- --nocapture
# → test result: ok. 1 passed   exit=0
```

原始输出：`日志/reverse1-scope-note-red.log`、`日志/reverse1-scope-note-green.log`。

### ② 把预演事务从 `ROLLBACK` 改成 `COMMIT` → A7 必须红

```bash
# crates/voucher-api/src/recon.rs:124  conn.execute_batch("ROLLBACK") → ("COMMIT")
cargo test -p voucher-api --test t103_probe a7_dry_run -- --nocapture
# → assertion `left == right` failed: dryRun:true 必须零写入（documents 快照不等）
# → test result: FAILED. 0 passed; 1 failed   exit=101
git checkout -- crates/voucher-api/src/recon.rs
cargo test -p voucher-api --test t103_probe a7_dry_run -- --nocapture
# → test result: ok. 1 passed   exit=0
```

原始输出：`日志/reverse2-dryrun-red.log`、`日志/reverse2-dryrun-green.log`。

## 4. 门禁 14 项实跑

脚本：`/tmp/t103/gates.sh`（由既有门禁脚本模板改路径，逐条记录 exit 与耗时）；汇总原文 `日志/门禁汇总.txt`，分门日志 `日志/gates/*.txt`。

### 4.1 实数

| # | 门 | exit | 耗时 | 关键数字 |
| --- | --- | --- | --- | --- |
| 1 | 前端 typecheck | 0 | 3s | `vue-tsc --noEmit` 无输出 |
| 2 | 前端 lint | 0 | 3s | eslint 无告警 |
| 3 | 前端 format:check | 0 | 17s | prettier 全通过 |
| 4 | 前端 test | 0 | 7s | **65 文件 / 423 用例 passed** |
| 5 | 前端 build | 0 | 1s | `✓ built`，产出 `dist/`（`ReconcilePage-IddICd2B.js` 13.13 kB） |
| 6 | `cargo fmt --all --check` | 0 | 1s | 无 diff |
| 7 | `cargo clippy --workspace --all-targets -- -D warnings` | 0 | 63s | 仅 `proc-macro-error2 v2.0.1` future-incompat 提示 |
| 8 | `cargo test --workspace --no-fail-fast` | **101（首轮）/ 0（复跑）** | 146s / 154s | 首轮 856 passed / **1 failed** / 2 ignored；复跑 **857 passed / 0 failed / 2 ignored（57 段）** |
| 9 | 同上 `-- --include-ignored`（CI 口径） | 0 | 114s | **859 passed / 0 failed / 0 ignored（57 段）** |
| 10 | `guards.sh --selftest` | 0 | 0s | 注入/撤销各 1 通过 |
| 11 | `guards.sh layering` | 0 | 0s | 越层 7+3 |
| 12 | `guards.sh platform` | 0 | 22s | 平台 3+2 |
| 13 | `guards.sh web` | 0 | 0s | Web 四门 + 文档防回潮 |
| 14 | `audit.sh --fast` | **1** | 32s | **FAIL 4 ｜ WARN 6**（见 §4.2） |

首轮 8 号门的唯一红：`crates/voucher-core/tests/keyring_native.rs::keyring_secret_roundtrip` 报
`Keyring(PlatformFailure(Error { code: -25299, message: "The specified item already exists in the keychain." }))`。
成因是历史上某次中断的运行把 `VoucherStudioTest / test_account` 留在钥匙串里，而该用例的 `set` 不覆盖已有项。
单独重跑该用例已通过（`1 passed; … finished in 36.41s`，结束时自己把条目删掉），随后整轮 workspace 复跑 **0 红**。
原始日志：`日志/gates/test-workspace.txt`（首轮）、`日志/gates/test-workspace-rerun.txt`（复跑）、`日志/gates/test-workspace-ci.txt`。

### 4.2 audit 的 4 条 FAIL（文档计数未随 P6 同步）

```
实测：Rust 673（单元 348 + 集成 325）；前端 65 文件 423 用例（vitest 实测）
[FAIL] README 写 654 …            差 -19
[FAIL] 清单1 写 654 …             差 -19
[FAIL] 开发日志 写 654 …          差 -19
[FAIL] 清单1 前端写 64 文件 414 用例，实测 65 文件 423 用例
```

- 这是**文档落后于代码**：P6 落地时新增的 `crates/voucher-core/tests/recon.rs`（13 例）与 `crates/voucher-api/tests/p6_commands.rs`（10 例）没有反映到 README / 清单1 / 开发日志；前端新增对账页用例（+1 文件 +9 例）也没同步。
- 与本取证无关：本任务未改 `crates/`、`src/`、`scripts/`，证据目录也不参与计数（audit 只数 `crates/**` 与 `src/**/*.test.ts`）。
- 处置建议（不在本任务范围）：由文档口把三处 Rust 数字改成 673、清单1 前端改成 65 文件 423 用例，再跑 `bash scripts/audit.sh --fast` 应变 FAIL 0；6 条 WARN 为既有基线（`--fast` 跳过门禁 / `panic!` 2 / `unwrap_or_default` 43 / SQL `format!` 27 / catch 静默 46 / 待补措辞 11）。

## 5. 界面走查（仅用于 A6 文案扫描与四色展示核对）

- 实例：`/tmp/t103-target/debug/center-server`，`CENTER_DATA_DIR=/tmp/t103/ui-data`（tempdir 造数）、`CENTER_ADDR=127.0.0.1:8871`、`CENTER_WEB_DIR=<repo>/dist`、临时口令、`CENTER_SECRETS_FILE` 指向临时文件；跑完已停。生产 8787 全程未触碰。
- 步骤：真实登录（`#/login` 填密码 → `#/workbench`）→ `#/reconcile` → 切「单据（3 单据）」→ 选 CSV（浏览器 file input → `/api/upload?mode=stage`）→ 重新比对 → 截图；再切「流水（4 资金流水）」重复；最后点「先预演」抓补号区文案。
- 结果：
  - 单据域渲染 `绿 1 / 黄 1 / 红 1 / 灰 2`，`台账 4 行 · 明细 5`，`容差 0.00 元`，明细里 `UI-2` 行为「金额差 200.00 元（台账 1200.00 元 / 软件 1000.00 元，容差 0.00 元）」；
  - 流水域 `绿 1 / 黄 0 / 红 1 / 灰 0`（`UI-SEQ-9` 为台账单边红）；
  - `scopeNote` 与后端原文逐字一致；
  - 补号区文案：「预演结果（未写库） / 可写 · 已写 0 / 已有同号跳过 0 / 无可用索引 0」；
  - **整页渲染文本（`document.body.innerText`）扫描 6 个内部标识 → 0 命中**；`console` 错误 `[]`。
- 截图：`截图/recon-document.png`、`截图/recon-payment.png`、`截图/recon-claim.png`（自拍，2026-11-28 20:33，实例 8871）。
- 说明：web-dev 自述有 4 张界面截图，但未入库、我无法核对拍摄时间与实例，故**未采用**；本目录 3 张为本任务实拍。
- 原始文本：`日志/ui-innertext-document.txt`、`日志/ui-innertext-payment.txt`、`日志/ui-claim-area.txt`、`日志/walk.json`、`日志/server-8871.log`。

## 6. 观察（不构成本批阻塞，供后续处置）

- **O1 `document_update` 清不掉台账号**：`documents::update` 先 `normalize_ledger_no`（空串 → `None`），再按「`None` = 沿用旧值」处理，于是命令层传 `ledgerNo:""` 实际不会清空；能清空的只有服务层 `documents::update_ledger_no(conn,id,Some(""))`，而它**没有命令层入口**。影响：误认领/串号要走 WPS 重拉或直连库才能纠正（A8 的「清空后重新认领」因此只能走服务层验证）。`crates/voucher-core/src/services/documents.rs:566-575`。
- **O2 keyring 用例不幂等**：`keyring_secret_roundtrip` 用 `set` 写固定条目，历史中断留下的残留会让整轮 `cargo test --workspace` 长期红（本次即如此），需手工清理才能绿。
- **O3 文档计数未随 P6 同步**：即 §4.2，`audit --fast` 硬红 exit 1。

## 7. 未做 / 做不到

1. **WPS 直连只读金额交叉核查——用户 2026-11-28 决定不做**：原设想是拿 22:00 那轮长期只读单取回的台账数据做一层交叉核查；实际该单只取回**单据 7 列 + 流水 5 列**，**缺日期与对方**，因此它只能判「金额对不对」，判不了「是不是同一笔」——两种错在这条路上无法区分，容易给出误导性结论。CSV 主路（离线导出 → 四色比对）已覆盖同一目标且信息更全，再加这条路收益低、易误导，故**决定不做**。相应地，真实 WPS 写链路（`wps_record_index.business_key` 的真实来源）仍未跑，本文件的 `business_key` 均由合成数据注入（需真实授权与网络）。
2. **未在生产库跑真认领**：生产库全程只读且本次未读；`claim` 只在 tempdir 合成库上跑过（含 `dryRun` 与真跑）。
3. **未验证 2000 行以外的 CSV / 超长台账**：A1–A10 用 1–4 行 CSV；`compare` 无行数上限（`PASTE_MAX_ROWS` 只约束粘贴导出，未覆盖此处），大批量表现未测。
4. **未核对流水域的重复序号与缺号组合**：A5 的三种缺键在单据域覆盖，流水域只做了 A2 的正向配对；流水侧同号重复仅有服务层测试覆盖（`crates/voucher-core/tests/recon.rs`），本次未另造。
5. **界面未测补号「确认认领」真实写入**：界面只点了「先预演」（零写入），确认认领的写入与冲突列表 UI 未点（避免把合成库写脏后再截图）；该路径由 A7/A9 在命令层覆盖。

## 8. 复现命令

```bash
# 1) 探针（十条）
git worktree add --detach /tmp/t103/wt b49b7fe
cp 源码/t103_probe.rs.txt /tmp/t103/wt/crates/voucher-api/tests/t103_probe.rs
cd /tmp/t103/wt && CARGO_TARGET_DIR=/tmp/t103-target \
  cargo test -p voucher-api --test t103_probe -- --nocapture --test-threads=1
# 2) 反向验证：按 源码/reverse-验证-改动.txt 改两行 → 单跑对应用例应变红 → git checkout -- 还原 →
#    再单跑应复绿
# 3) 门禁 14 项：见 日志/门禁汇总.txt 头部（脚本 /tmp/t103/gates.sh，逐条 exit + 耗时）
# 4) 界面：造数（源码/t103_ui_seed.rs.txt，VOUCHER_T103_UI_DIR=/tmp/t103/ui-data）→ 起 8871 →
#    跑 源码/t103-walk.mjs.txt（需在仓库根，才能解析 node_modules/playwright）
```

## 9. 边界声明

- 未改 `crates/`、`src/`、`scripts/`；主树 `git status` 全程 0 行（证据目录除外）。
- 未读写生产库（`~/Library/Application Support/VoucherStudio/`）、未连 8787、未调真实 WPS。
- 临时实例 8871、worktree `/tmp/t103/wt`、探针与造数脚本均已清理；源码副本仅存于本目录 `源码/` 供复核。
- 本文件不含「签收」结论，签收由用户本人决定。

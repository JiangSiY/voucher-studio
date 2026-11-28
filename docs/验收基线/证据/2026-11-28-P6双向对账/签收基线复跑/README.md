# P6 签收基线复跑（87161f3）

> **本文件只回答一件事：在签收基线 `87161f3` 上重跑 P6 的 A1–A10 与两条反向验证，结果是否通过。**
> 签收结论已在 t106 登记（见上一级 `README.md` 的「用户签收（2026-11-28）」节），本文件**不重复、不改动**它。
> 执行人：verifier。复跑日期：2026-11-28（Asia/Shanghai）。

## 0. 结论

**复跑通过。** 在 `87161f3` 上：A1–A10 十条全部复跑通过；新增 A11（台账号显式清空后的对账行为）通过；两条反向验证都按预期变红、还原后复绿；14 项门禁全部 exit 0（含 `audit.sh --fast` FAIL 0｜WARN 6）。

| 组 | 结论 | 判据 |
| --- | --- | --- |
| A1–A10（`87161f3` 重跑） | **通过** | 探针 11 例 1 次跑完 `test result: ok. 11 passed; 0 failed`（含 A11），逐条原始输出见 §2 |
| A11 台账号显式清空（t103 未做） | **通过** | 清空后 `ledgerNo=null`、库内列 `NULL`，对账结果由「绿」变为「灰 `software_missing_key` + 红 `ledger_only`」，不再显示绿/黄 |
| 反向验证①`scopeNote` 塞回 `ledger_check` | **通过（按预期变红）** | A6 `FAILED`，exit 101；`git checkout --` 还原后 1 passed |
| 反向验证②`dryRun` 的 `ROLLBACK` 改 `COMMIT` | **通过（按预期变红）** | A7 `FAILED`「dryRun:true 必须零写入」，exit 101；还原后 1 passed |
| 14 项门禁 | **通过** | 14 项全 exit 0；`audit.sh --fast` FAIL 0｜WARN 6 |

## 1. 基线与工位

```
$ git log --oneline -1
6fad858 docs: P7a 打印册子只读侦察——现有链路/PDF 方式/按月缺口（t107）
$ git status --porcelain
（0 行）
```

- **取证基线 = `87161f3`**（`docs: P6 计数增量收口——674（348+326）/ 57 段 859·861 / 65 文件 423 例（t105）`）：探针跑在该 sha 的独立 worktree 上（`git worktree add --detach /tmp/t108/wt 87161f3`），`CARGO_TARGET_DIR=/tmp/t108-target`。
- 跑门禁时主树 HEAD 已前进到 `6fad858`（期间他人在主树落了 t106 `cc60055` 与 t107 `6fad858` 两个**纯文档**提交）。核过差异，`87161f3..HEAD` 只有 3 个文件、全部在 `docs/` 下：

```
$ git diff --name-only 87161f3..HEAD
docs/开发日志.md
docs/评审-P7打印册子-侧写.md
docs/验收基线/证据/2026-11-28-P6双向对账/README.md
$ git log --oneline 87161f3..HEAD
6fad858 docs: P7a 打印册子只读侦察——现有链路/PDF 方式/按月缺口（t107）
cc60055 docs: P6 用户签收登记 + 「22:00 直连只读金额交叉核查」决定不做（t106）
```

  → **代码与 `87161f3` 完全一致**，门禁数字对 `87161f3` 的代码成立；差异只有文档，且不影响 `audit` 的用例计数（14 项实测见 §5）。
- 未碰生产库与 8787；所有造数在 tempdir；反向验证的临时改动已全部还原（§4 末）。

## 2. A1–A10 在 `87161f3` 逐条复跑

命令（worktree 内，探针沿用 t103 那套脚本/数据，仅改名 `t108_probe.rs` 并追加 A11）：

```bash
CARGO_TARGET_DIR=/tmp/t108-target \
  cargo test -p voucher-api --test t108_probe -- --nocapture --test-threads=1
# → test result: ok. 11 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.58s
```

完整 stdout：`日志/probe-final.log`（773 行）；探针源码：`源码/t108_probe.rs.txt`。

### A1 单据域四色（`a1_four_colors_document_scope`）

RAW：
```
A1 报告：{
  "gray": 1, "green": 1,
  "items": [ { "color": "green", "docNo": "T-001", "ledgerRef": "T-001", "reason": "matched",
               "message": "编号「T-001」对上，金额/日期/对方都在容差内。", … }, … ],
  "rows": 3, "yellow": 1, "red": 1, "matched": 2
A1 通过：4 行 CSV / 3 张单据 → 绿1 黄1 红1 灰1，计数=明细
```
另跑的 A1b 全色矩阵（断言在探针内，输出见同一段日志）：`rows=4 / green=1 / yellow=1 / red=2 / gray=2`、`items.len()=6`。**通过。**

### A2 流水域按 `ledger_seq` 配对（`a2_payment_scope_pairs_by_ledger_seq`）

RAW：
```
A2 通过：流水域配 pay-18ec3a478d0a0f28-d、单据域配 doc-18ec3a478d052940-c，两域键不串
```
（同业务键 `SEQ-1` 在流水域配到 `payments` 行、单据域配到 `documents` 行；流水域报告 `items.len()=1`、`red=0`，单据域独有的 `DOC-ONLY` 未混入。）**通过。**

### A3 金额差「严格大于」容差才黄（`a3_tolerance_is_strictly_greater`）

RAW（差 1 分 / 容差 0）：
```
A3 差1分/容差0：{ "green": 0, "yellow": 1,
  "items": [ { "color": "yellow", "docNo": "C-1", "ledgerAmountCents": 100001,
               "message": "金额差 0.01 元（台账 1000.01 元 / 软件 1000.00 元，容差 0.00 元）",
               "reason": "amount_gap", … } ] }
```
同段日志另有：差 1 分 / 容差 1 → 绿；差 100 分 / 容差 100 → 绿；差 100 分 / 容差 99 → 黄。**通过。**

### A4 未结差不改颜色（`a4_unsettled_gap_never_changes_color`）

RAW（尾差 101 分）：
```
A4 尾差101分：{ "green": 1, "yellow": 0, "gray": 0,
  "items": [ { "color": "green", "docNo": "D-1", "reason": "matched",
               "message": "未结差 1.01 元（台账公式列可能有尾差）",
               "unsettledGapCents": 101, … } ] }
```
尾差 1 分那例 `message` 不含「未结差」、同样绿；金额也差 200 元时颜色只由金额决定（黄）。**通过。**

### A5 缺键进灰不进红（`a5_missing_or_duplicate_keys_are_gray_not_red`）

RAW：
```
A5 reasons = ["missing_ledger_ref", "ledger_duplicate", "ledger_duplicate", "software_missing_key"]
```
（报告计数 `red=0 / gray=4`，探针内逐个断言 reason 顺序与 `ledgerRef` 为 null 的条数 = 2。）**通过。**

### A6 红只表示本次差集 + 文案无内部标识（`a6_scope_note_is_human_and_free_of_internal_names`）

RAW：
```
A6 scopeNote 原文：
本次只比单据层（按台账单据号配对）。CSV 只覆盖一段时，软件侧多出来的行可能只是「不在本次范围」，所以『红』只代表本次差集，不等于台账漏记。要对凭证，请把上面的域切到『凭证』。
A6 全部用户可见文案（后端）：
本次只比单据层（按台账单据号配对）。… 金额差 200.00 元（台账 1200.00 元 / 软件 1000.00 元，容差 0.00 元）
台账有、软件无：单据号「F-404」在软件里找不到对应的单据。
A6 流水域 scopeNote：
本次只比流水层（按台账流水序号配对）。…
A6 通过：scopeNote 与全部 message 均无内部标识
```
（断言检查的 6 个标识：`ledger_check` / `ledger_no` / `ledger_seq` / `documents` / `payments` / `voucher_id`。）**通过。**

### A7 `dryRun:true` 零写入（`a7_dry_run_writes_nothing_and_real_claim_does`）

RAW：
```
A7 dryRun 结果：{ "claimed": 2, "conflicts": [], "noIndex": 0, "skippedExisting": 0 }
A7 认领后 documents：["doc-18ec3a479b6c66d8-14=K-101", "doc-18ec3a479b7396b0-15=K-102"]
```
（预演前后 `documents` 全表指纹逐字节相等；同数据真跑后指纹变样并落 `K-101` / `K-102`。预演零写入的有效性另由 §4-② 反证。）**通过。**

### A8 部分唯一索引生效（`a8_partial_unique_index_blocks_second_claim`）

RAW：
```
A8 第二条被拒：code=invalid message=无效操作: 台账单据号 G-1 已被另一张单据认领（单据 doc-18ec3a479e459e88-16）；一个台账行只能对一张单据
A8 清空后第二条：{ "document": { … "ledgerNo": "G-1" … } }
```
**注**：本基线（含 t104 `0a24015`）上，「清空后重新认领」这一步走的是**命令层** `document_update { …, "ledgerNo": "" }` → 返回 `ledgerNo: "G-1"`（换行写入成功）——t103 当时只能走服务层，这条差异正是 §3 补测的动机。**通过。**

### A9 认领冲突不覆盖（`a9_claim_conflicts_never_overwrite`）

RAW：
```
A9 认领结果：{ "claimed": 0,
  "conflicts": [
    { "current": "OLD-201", "holder": null, "id": "doc-…-19", "target": "NEW-201",
      "reason": "已有台账单据号 OLD-201，这次 WPS 给出的编号是 NEW-201；保留原号、未覆盖，请人工确认该用哪一个。" },
    { "current": null, "holder": "doc-…-1b", "id": "doc-…-1a", "target": "TAKEN-202",
      "reason": "台账单据号 TAKEN-202 已被另一行（内部编号 doc-…-1b）占用，未覆盖。" } ],
  "noIndex": 0, "skippedExisting": 0 }
A9 认领后库内：[("doc-…-19", Some("OLD-201")), ("doc-…-1a", None), ("doc-…-1b", Some("TAKEN-202"))]
```
**通过。**

### A10 只读（`a10_compare_and_dry_run_are_read_only`）

RAW：
```
A10 dryRun：{ "claimed": 1, "conflicts": [], "noIndex": 0, "skippedExisting": 0 }
A10 通过：5 张表指纹前后一致
```
（`documents` / `payments` / `vouchers` / `parties` / `projects` 五表在 `compare`×2 + `claim(dryRun)` 前后指纹相等。）**通过。**

## 3. A11 新增：台账号显式清空后的对账行为（t103 未做）

动机：t104 `0a24015` 改的正是 `ledger_no` 写入路径（`Some("")` = 显式清空），而 t103 的 A1–A10 是在它**之前**的 `b49b7fe` 上跑的——这条路径在签收基线是否还成立，必须单独看。

RAW（同一份 CSV `C-11,2026-11-01,1000.00,安国市津桓商贸有限公司`，前后各跑一次比对）：

```
A11 清空前：{ "green": 1, "gray": 0, "red": 0,
  "items": [ { "color": "green", "docNo": "C-11", "ledgerRef": "C-11", "reason": "matched",
               "message": "编号「C-11」对上，金额/日期/对方都在容差内。" } ] }

A11 清空返回：{ "document": { …, "ledgerNo": null, … } }
A11 库内 ledger_no = None

A11 清空后：{ "green": 0, "gray": 1, "red": 1,
  "items": [ { "color": "red", "ledgerRef": "C-11", "reason": "ledger_only",
               "message": "台账有、软件无：单据号「C-11」在软件里找不到对应的单据。" },
             { "color": "gray", "reason": "software_missing_key", "ledgerRef": null, … } ] }
A11 通过：清空台账号 → 灰(software_missing_key) + 红(ledger_only)，无绿无黄
```

- 清空动作走**命令层**（界面同路径）：`document_update` 整份 `DocumentInput` + `ledgerNo: ""`。
- 断言：返回值 `ledgerNo` 为 `null`；库内 `documents.ledger_no` 为 `NULL`（不是空串）；比对结果**不再是绿/黄**，而是灰（软件行缺号）+ 红（台账那行变成台账单边）。
- 结论：**通过**——清空后台账号确实回到「缺号」语义，与 §6-O1 修复后的口径一致。

## 4. 两条反向验证（在 `87161f3` 上重做）

两处改动只在 worktree `/tmp/t108/wt`，改完 `git checkout --` 还原；主树从未被改动。还原后 worktree `git status --porcelain` 只剩未跟踪的探针文件（随后移出），最终 0 行。

### ① 把程序员话塞回 `scope_note` → A6 必红

改动：`crates/voucher-core/src/services/recon.rs:283` 的文案里插入 `（ledger_check 见 recon.rs）`。

```
$ CARGO_TARGET_DIR=/tmp/t108-target cargo test -p voucher-api --test t108_probe a6_scope_note -- --nocapture
thread 'a6_scope_note_is_human_and_free_of_internal_names' panicked at crates/voucher-api/tests/t108_probe.rs:398:9:
scopeNote 含内部标识「ledger_check」（用户可见文案不许出现）
test result: FAILED. 0 passed; 1 failed; 0 ignored; 0 measured; 10 filtered out   → exit 101

$ git checkout -- crates/voucher-core/src/services/recon.rs
$ … a6_scope_note …
test result: ok. 1 passed; 0 failed   → exit 0
```
原始输出：`日志/reverse1-scope-note-red.log`、`日志/reverse1-scope-note-green.log`。

### ② `dryRun` 的 `ROLLBACK` 改 `COMMIT` → A7 必红

改动：`crates/voucher-api/src/recon.rs:124` `conn.execute_batch("ROLLBACK")` → `("COMMIT")`。

```
$ … cargo test -p voucher-api --test t108_probe a7_dry_run -- --nocapture
thread 'a7_dry_run_writes_nothing_and_real_claim_does' panicked at crates/voucher-api/tests/t108_probe.rs:544:5:
assertion `left == right` failed: dryRun:true 必须零写入（documents 快照不等）
test result: FAILED. 0 passed; 1 failed; 0 ignored; 0 measured; 10 filtered out   → exit 101

$ git checkout -- crates/voucher-api/src/recon.rs
$ … a7_dry_run …
test result: ok. 1 passed; 0 failed   → exit 0
```
原始输出：`日志/reverse2-dryrun-red.log`、`日志/reverse2-dryrun-green.log`。

还原后完整探针再跑一次：`test result: ok. 11 passed; 0 failed`（`日志/probe-final.log` 末行）。

## 5. 14 项门禁（签收基线代码上全跑）

脚本 `/tmp/t108/gates.sh`（沿用 t103 模板，改日志路径与标题）；逐条 exit 与耗时见 `日志/gates/门禁汇总.txt`，分门原始日志在 `日志/gates/*.txt`。

| # | 门 | exit | 耗时 | 关键数字 |
| --- | --- | --- | --- | --- |
| 1 | `npm run typecheck` | 0 | 3s | 无输出 |
| 2 | `npm run lint` | 0 | 2s | 无告警 |
| 3 | `npm run format:check` | 0 | 14s | 全通过 |
| 4 | `npm run test` | 0 | 6s | **65 文件 / 423 用例 passed** |
| 5 | `npm run build` | 0 | 1s | `✓ built in 1.36s` |
| 6 | `cargo fmt --all --check` | 0 | 1s | 无 diff |
| 7 | `cargo clippy --workspace --all-targets -- -D warnings` | 0 | 0s（缓存） | 仅 `proc-macro-error2 v2.0.1` future-incompat |
| 8 | `cargo test --workspace --no-fail-fast` | 0 | 140s | **57 段 859 passed / 0 failed / 2 ignored** |
| 9 | 同上 `-- --include-ignored`（CI 口径） | 0 | 90s | **57 段 861 passed / 0 failed / 0 ignored** |
| 10 | `guards.sh --selftest` | 0 | 1s | 通过 |
| 11 | `guards.sh layering` | 0 | 0s | 通过 |
| 12 | `guards.sh platform` | 0 | 18s | 通过 |
| 13 | `guards.sh web` | 0 | 0s | 通过（含文档防回潮） |
| 14 | `audit.sh --fast` | 0 | 25s | **FAIL 0 ｜ WARN 6** |

6 条 WARN 为既有基线（`--fast` 跳过门禁 / `panic!` 2 / `unwrap_or_default` 43 / SQL `format!` 27 / catch 静默 46 / 待补措辞 11）。汇总行原文：

```
=== 汇总 ===
  FAIL 0 ｜ WARN 6
```

**14 项全部 exit 0**，`日志/gates/门禁汇总.txt` 的「exit 非 0 的门」一节输出为「（全部 exit 0）」。

## 6. 与 t103 的差异（只记差异，不重述结论）

| 项 | t103（`b49b7fe`） | 本复跑（`87161f3`） |
| --- | --- | --- |
| A1–A10 探针 | 10 例 | 10 例原样复跑 + A11 = **11 例** |
| A8「清空后重新认领」 | 只能走服务层 `documents::update_ledger_no` | 走**命令层** `document_update { ledgerNo: "" }`（t104 `0a24015` 修好） |
| 新增 A11 | — | 清空台账号 → 灰 + 红（§3） |
| 门禁 | 13 绿 / 1 红（audit FAIL 4：文档计数漂移） | **14 绿 / 0 红**（t102/t105 已把计数收口） |
| 非 CI 全量 | 857 / 0 / 2 | **859 / 0 / 2** |

## 7. 边界与未做

- 只在命令层与服务层取证；**界面未重新走查**（本轮不涉及界面改动，t103 的界面截图仍在上一级 `截图/`）；界面「确认认领」按钮真机仍未点过。
- 未连生产库、未连 8787、未调真实 WPS；`wps_record_index` 的编号仍由合成数据注入。
- 单次 CSV 仍只测 1–4 行，**2000 行以上未测**；流水域缺键组合仍未单独造数。
- 本文件不写签收结论，也不改动上一级 README 的签收节。

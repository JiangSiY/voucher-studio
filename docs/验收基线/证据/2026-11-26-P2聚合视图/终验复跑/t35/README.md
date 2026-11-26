# t35 收口终验复跑（verifier 独立执行，2026-11-26）

- **基线** `HEAD e457d99`（docs: t34 前端批量取状态收口…），开跑前 `git status --porcelain` **0 行**
- **范围** 只读复跑 + 新增证据；`crates/`、`src/`、`scripts/`、`README.md` 零改动
- **结论** 14 项门禁全 exit 0（`audit --fast` FAIL 0｜WARN 6）；#110 端到端通过（请求级证据见下）；A11/A12 与核销台徽标即时更新抽验通过。另发现核销台同源缺陷（见 §4），不属本批修，登记候选挂账。
- **环境** 全部临时目录与临时端口：`/tmp/t35/ui-520`（520 张凭证库，8825）、`/tmp/t35/ui-badge`（3 张凭证小库，8826）；`CENTER_PASSWORD=t35-verify-2026`、`CENTER_SECRETS_FILE=/tmp/t35/secrets*.json`；跑完两个实例已 kill。**未碰生产库与 8787/8798/8799 端口**。
- **原始日志** 本目录 `日志/`（22 份）、`截图/`（5 张）。探针与造数脚本是**临时文件**（跑在 `git worktree --detach` 的 `/tmp/t35/wt`，`CARGO_TARGET_DIR=/tmp/t35-target`），未入库，防止污染他人门禁；源码随日志以文本形式复述在 §5。

## 1. 14 项门禁（`/tmp/t35/gates.sh`，一次跑完，逐条 `$?`）

| 门 | 结果 | 关键输出 |
|---|---|---|
| frontend-typecheck | exit 0 / 4s | vue-tsc 无报错 |
| frontend-lint | exit 0 / 2s | eslint 无报错 |
| frontend-format | exit 0 / 11s | `All matched files use Prettier code style!` |
| frontend-test | exit 0 / 5s | **58 文件 / 359 例**全过（`Test Files 58 passed (58)`、`Tests 359 passed (359)`） |
| frontend-build | exit 0 / 1s | `✓ built in 1.27s`（`DataPage-Ce98Ov1l.js` 93.52 kB / gzip 31.25 kB） |
| cargo-fmt | exit 0 / 1s | `--all --check` 无差异 |
| cargo-clippy | exit 0 / 34s | `--workspace --all-targets -- -D warnings`，仅 `proc-macro-error2 v2.0.1` future-incompat 提示 |
| cargo-test | exit 0 / 275s | **43 个测试二进制 / 679 passed / 0 failed / 2 ignored**（非 CI 口径） |
| cargo-test-ci | exit 0 / 65s | `-- --include-ignored`：**681 passed / 0 failed / 0 ignored** |
| guards-selftest | exit 0 / 1s | 四道 grep 门禁自证有效 |
| guards-layering | exit 0 / 0s | 越层门禁通过（命令层无 `db::`/`Database`/`rusqlite`/裸 `with_conn(tx)`） |
| guards-platform | exit 0 / 11s | 平台门禁通过 |
| guards-web | exit 0 / 1s | 文档防回潮（含「WPS 9 文件 134 例」计数一致） |
| audit-fast | exit 0 / 19s | **FAIL 0 ｜ WARN 6** |

`audit --fast` 的 6 条 WARN 原文（`日志/audit-fast.txt`）：

```
[WARN] 跳过门禁（--fast）
[WARN] panic! 共 2 处（应在测试或不可达分支）
[WARN] unwrap_or_default 共 40 处（静默容错：确认是「有意」还是「掩盖损坏」）
[WARN] SQL format! 拼接 22 处
[WARN] catch 块：完全空 0 处（应为 0）；静默 33 处——需逐个确认
[WARN] 有 11 处「待补/未实装」措辞，需确认是否已过期
```

**WARN 是否 6 的判定：是 6，且无计数漂移**（t33 时期它曾顶到 7，第一百七十六笔记的成因是 `status_by_vouchers` 的动态 `IN (?N)` 占位符被启发式记成 SQL format!；第一百七十七笔记的另一次 7 是清单1 前端 357 vs 实测 359 的计数漂移，已由 t34 同步）。该误报条目的三步复查（我在当前 HEAD 独立复核，`crates/voucher-core/src/services/documents.rs:671-730`）：

1. 拼进 SQL 文本的只有 `?N` 占位符 —— `(1..=unique.len()).map(|i| format!("?{i}"))`，无任何用户输入；
2. 值全部经 `params_from_iter(unique.iter())` 绑定（未做字符串拼接值）；
3. 占位符个数与绑定值个数一致 —— 两边都取自 `unique`，长度天然相同。

→ 三步均成立，属已知误报，**未修改 audit 规则、未改计数**。

## 2. #110 端到端复跑（自建 520 张凭证库，未复用 web-dev 的 `/tmp/t34-data`）

造数（`日志/t35-seed520.txt`）：`/tmp/t35/ui-520`，520 张凭证 `PZ-500-0001..0520`，每张挂**一张**应收单据（1000 元，`01-001` / `GY-2026-002`），其中前 8 张全额核销 → `documents=520 挂凭证=520 settled=8`；同一份造数也确认旧路径 `document_list(limit=500)` 只回 **500** 行（20 张被丢）。

真浏览器（端口 8825，密码与 secrets 全临时；`日志/walk110.log`、`日志/walk110.json`、`截图/110-第11页.png`）：

| 观察点 | 实测 |
|---|---|
| 「共 N 条」 | 共 520 条，11 页（10×50 + 1×20） |
| 第 1–10 页 | 每页 50 行全 `open`「未结清」 |
| **第 11 页** | 20 行：`PZ-500-0020..0009` 共 12 行 `open`；**`PZ-500-0008..0001` 共 8 行 `settled`「已结清」**——与库里 `settled=8` 完全一致 |
| `document_status_bulk` | **11 次 = 11 页**，请求体 id 数依次 `50,50,50,50,50,50,50,50,50,50,20` |
| `document_list(limit=500)` | **0 次**（全部翻页期间） |
| console errors | `[]` |

→ #110 的数据页路径：**通过**（修复前 t32 在同规模库上第 11 页 20 行全「—」，其中 0001/0002 实为 settled）。

## 3. 抽验：回归面与核销台徽标即时更新

- **A11/A12**（`日志/probe-a11-a12.txt`，探针 1 passed）：
  `elecRecv=30000 elecReceived=10000 elecUnsettled=20000 cashIn=50000 cashOut=20000 payback=Null`；
  同项目 `v_project_pl.revenue=0`（电费不进项目收入）；
  `meter_period_list` → `not_implemented`「未实现: meter_period：P3 建表后开放」。
- **筛选正反向**（同一探针）：正向 `typeCode GY/ZC/CQ/DQ/DL/HZ/XM = 45/11/1/1/2/2/1`、`category 01/02/05/11 = 21/9/10/5`；反向故意传错键 `type`/`catgory` → **静默忽略返回全量**（63/63、74），未知取值 → 0 行不报错。
- **三口径硬断言**（`日志/three-hard-asserts.txt`，小库 `/tmp/t35/ui-badge` 只读取视图）：
  `v_biz_type_role` 八值 = 工程款/并网款→`revenue`、材料/施工/运输/上料/**业务**→`cost`、**电费**→`electricity`；
  `GY-2026-002` `revenue=200000 cost=0 gross=200000 margin_bp=10000`，手算 `200000-0` 与 `200000*10000/200000` 均一致。
- **核销台徽标即时更新**（`日志/t35-walk-badge.json`、`截图/badge-1..3`，端口 8826 小库 3 张凭证）：
  初始 `BADGE-OPEN=open`、`BADGE-SETTLED=settled`、`BADGE-NODOC=none`；
  展开 `BADGE-OPEN` → 核销台「本次金额 1000」+ 本凭证行分配 1000 → 确认核销；
  **同一页未刷新**，`BADGE-OPEN` 徽标变 `settled`「已结清」；
  期间只发 **1 次** `document_status_bulk`，`voucherIds=[1]`（只重问被清缓存的那一行，未整页重取）。

## 4. 新发现（不属 #110 数据页路径，登记候选挂账）

**核销台仍整表拉取**：`src/components/voucher/SettlementDesk.vue:264-267` 的 `load()` 仍是
`api.documentList({ limit: 500 })` + `api.paymentList({ limit: 500 })`，再在本地 `find(d.document.voucherId === props.voucher.id)` 找「本凭证」。

在 **520 张单据**的库上展开 `PZ-500-0009`（该凭证确有单据）实测（`日志/walk110.log`、`截图/110-核销台-520单据库.png`）：

- 候选行 **500**（真值 520）、**本凭证行 0**；
- 界面提示「**本凭证还没建单据**，暂无核销记录」——与事实相反（该凭证有单据，只是在第 501 行之后）；
- 期间 `document_list(limit=500)` **2 次**（核销台一次加载被触发两遍）。

判据：与 #110 同源（全表拉取 + 本地索引），但发生在核销台，不在本次 #110 的数据页路径上；生产当前 368 凭证、368 张单据，**尚未触发**。建议按 #102 的既有能力（`document_list({voucherId})`）改掉，属 P1 界面的后续修，是否排 P2 由队长/用户定。

## 5. 临时脚本（未入库，复现用）

- 造数 `t35_seed520.rs`：`VOUCHER_T35_UI_DIR=<目录> cargo test -p voucher-api --test t35_seed520 -- --nocapture`
  （520 张 `create_memo_voucher` + `document_create`，前 8 张 `payment_create` + `settlement_create` 全额核销）
- 造数 `t35_seed_badge.rs`：`VOUCHER_T35_BADGE_DIR=<目录> cargo test -p voucher-api --test t35_seed_badge -- --nocapture`
- 探针 `t35_probe.rs`：从 t27/t32 探针原样搬来（只改测试函数名），覆盖 A11/A12 + 筛选正反向 + 字典。
- 走查 `t35-walk110.mjs` / `t35-walk-badge.mjs`：仓库根目录跑（`import 'playwright'` 需要 `node_modules` 解析），跑完即删；请求级统计在 `page.on('request')` 里按 `POST /api/cmd/<cmd>` 归类。

## 6. 边界

- 未对生产库发起任何读取或写入；未向生产 `/api/cmd` 发任何命令（两个临时实例的 `CENTER_DATA_DIR` 都在 `/tmp/t35/`）。
- 未修改任何代码、断言、计数；`git status --porcelain` 全绿后才提交本目录。
- #99（`wps_p2` 并发假红）：本轮非 CI 口径一次通过（679/0/2，275s），未复现；该条仍按存量脆弱用例处理。

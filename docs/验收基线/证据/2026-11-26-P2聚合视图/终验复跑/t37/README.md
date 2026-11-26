# t37 终验第二次复跑（verifier 独立执行，2026-11-26）

- **基线** `HEAD c7719c9`（docs: t36 核销台按凭证取行收口…），开跑前 `git status --porcelain` **0 行**
- **范围** 只读复跑 + 新增证据；`crates/`、`src/`、`scripts/`、`README.md` 零改动
- **结论** 14 项门禁全 exit 0（`audit --fast` **FAIL 0｜WARN 6**）；清单第 16 项（核销台取数）由「未通过」改判 **通过**；t36 顺带清掉的聚合页 `limit:500` 实测不影响行数与加载时间。
- **环境** 临时目录与临时端口：造数库 `/tmp/t37/ui-520`（8831）、空库 `/tmp/t37/ui-empty`（8832）；`CENTER_PASSWORD=t37-verify-2026`、`CENTER_SECRETS_FILE=/tmp/t37/secrets*.json`、`CENTER_WEB_DIR=<repo>/dist`；跑完两个实例已关停。**未碰生产库与 8787/8798/8799**。
- **原始日志** `日志/` 24 份、`截图/` 3 张。造数 test 与走查脚本是临时文件（造数在 `git worktree --detach` 的 `/tmp/t37/wt` + `CARGO_TARGET_DIR=/tmp/t37-target`，跑完 `worktree remove`），未入库。

## 1. 14 项门禁（`/tmp/t37/gates.sh`，一次跑完，逐条 `$?`）

| 门 | 结果 | 关键输出 |
|---|---|---|
| frontend-typecheck | exit 0 / 4s | vue-tsc 无报错 |
| frontend-lint | exit 0 / 2s | eslint 无报错 |
| frontend-format | exit 0 / 11s | `All matched files use Prettier code style!` |
| frontend-test | exit 0 / 6s | **58 文件 / 362 例**全过（t36 的 3 例新增已在内） |
| frontend-build | exit 0 / 2s | `✓ built in 1.42s` |
| cargo-fmt | exit 0 / 0s | `--all --check` 无差异 |
| cargo-clippy | exit 0 / 5s | `--workspace --all-targets -- -D warnings`，仅 `proc-macro-error2 v2.0.1` future-incompat |
| cargo-test | exit 0 / 74s | **43 个测试二进制 / 679 passed / 0 failed / 2 ignored** |
| cargo-test-ci | exit 0 / 65s | `-- --include-ignored`：**681 passed / 0 failed / 0 ignored** |
| guards-selftest | exit 0 / 1s | 四道 grep 门禁自证有效 |
| guards-layering | exit 0 / 0s | 越层门禁通过 |
| guards-platform | exit 0 / 12s | 平台门禁通过 |
| guards-web | exit 0 / 1s | 文档防回潮通过 |
| audit-fast | exit 0 / 23s | **FAIL 0 ｜ WARN 6** |

`audit --fast` 6 条 WARN 原文与 t35 完全一致（`日志/audit-fast.txt`）：

```
[WARN] 跳过门禁（--fast）
[WARN] panic! 共 2 处（应在测试或不可达分支）
[WARN] unwrap_or_default 共 40 处（静默容错：确认是「有意」还是「掩盖损坏」）
[WARN] SQL format! 拼接 22 处
[WARN] catch 块：完全空 0 处（应为 0）；静默 33 处——需逐个确认
[WARN] 有 11 处「待补/未实装」措辞，需确认是否已过期
```

→ **WARN 6 确认**：6 条与 t35 逐字相同，无新增、无计数漂移（t36 同步前曾报 7，同步后回落 6）。

## 2. 复跑清单第 16 项：核销台按凭证取行（t36 `884fe09`）

### 2.1 造数（自建，未复用 `/tmp/t34-data`）

`/tmp/t37/ui-520`（`日志/seed520.txt`）：521 张凭证、520 张单据（每张 1000 元应收，`01-001` / `GY-2026-002`），前 8 张全额核销 → `settled=8 payments=8`；另有 `T37-NODOC-01` **无单据**。

### 2.2 哪张凭证「落在第 501 行之后」

`document_list` 排序是 `doc_date DESC, created_at DESC, id DESC`（`crates/voucher-core/src/services/documents.rs:606`），**后插入的排在最前**，所以旧 `limit=500` 窗口丢的是**最早建的 20 张**。逐条核排名（`日志/window-rank.txt`）：

| 凭证 | 单据 | 排名 | 在旧 500 行窗口内 |
|---|---|---|---|
| PZ-500-0001 | `doc-…-0` | 520 | 否 |
| **PZ-500-0009** | **`doc-18eb8b5b6126eb60-8`** | **512** | **否（目标）** |
| PZ-500-0020 | `doc-…-13` | 501 | 否 |
| PZ-500-0021 | `doc-…-14` | 500 | 是 |
| PZ-500-0520 | `doc-…-207` | 1 | 是 |

API 侧同口径复核（`日志/window500.json`，登录后直接 `POST /api/cmd/document_list {"limit":500}`）：**500 行，`voucherId` 范围 21..520，不含 voucher 9**。

### 2.3 真机（8831，520 张单据库）

| 观察点 | 实测 |
|---|---|
| 数据页总量 | 共 521 条、每页 50 → 11 页 |
| 定位 | `PZ-500-0009` 在**第 11 页 第 13 行**（旧窗口外的那一张） |
| 核销台「本凭证」 | `单据 doc-18eb8b5b6126eb60-8`，title「本凭证已建单据」 |
| 可核销余额 | 填本次金额 1000 后显示 `已分配 ¥0.00 可核销余额 ¥1,000.00` |
| 未结 | 正文含「未结 ¥1,000.00」 |
| 空态 | 仅「还没有核销记录」（单据存在，只是没核销过），**没有**「还没建单据」 |
| 无单据凭证 | `T37-NODOC-01` → 「未建单据」+「本凭证还没建单据，暂无核销记录」 |
| console errors | `[]` |

截图：`截图/1-核销台-501行之后凭证.png`、`截图/2-核销台-无单据凭证.png`。

### 2.4 请求级断言（`日志/walk37.log`、`walk37.json`）

```
REQ document_list 总数=8 其中带voucherId=4 无limit=8
REQ 违规（无voucherId 且带 limit）=0
REQ document_list 入参样本=[{"voucherId":9},{"onlyOpen":true},{"voucherId":9},{"onlyOpen":true},{"voucherId":521},{"onlyOpen":true}]
```

→ 走查期间 `document_list` 只出现 `{voucherId:N}`、`{onlyOpen:true}` 两种入参；**没有任何调用同时满足「无 `voucherId`」与「带 `limit`」**（0 次）。旧代码的 `{limit:500}` 形态在请求里彻底消失。

## 3. 顺带核 t36 的超范围改动：聚合页去掉 `limit:500`

| 观察点 | 实测（520 张单据库） |
|---|---|
| 往来应收应付 | **74 行**，`01-001` = 应收 520,000.00 / 已收 8,000.00 / 未收 512,000.00 / 未结单据 512（手算：520×1000 元、8×1000 元，一致） |
| 项目毛利 | **63 行**，`GY-2026-002` = 收入 520,000.00 / 成本 0.00 / 毛利 520,000.00 / 100.00% / 520 单 0 成本单 |
| 电站电费 | **63 行**，`GY-2026-002` = 容量 150.075 kW / 电费应收 0.00 / 已收 0.00 / 缺口 0.00 / 进账 8,000.00 / 出账 0.00 / 回本率「—」 |
| 底部合计 | 「未挂往来对象的单据 0 张应收 0 张应付 · 未挂项目的单据 0 张 · 未结净额合计（全部对象）512,000.00」 |
| 行数是否被截断 | 服务端 `counterparty_arap_list` 74 行、`project_pl_list` 63 行、`station_cash_list` 63 行（`日志/agg-*.json`），与页面行数逐一对齐 |

耗时（`日志/timing.txt`，Playwright 三次重进 `/ #/accounting-views` 到表格渲染 + 1.2s 稳定）：

| 库 | run1 | run2 | run3 |
|---|---|---|---|
| 空库（137 条主数据，8832） | 1249 ms | 1214 ms | 1214 ms |
| 520 张单据（8831） | 1244 ms | 1214 ms | 1214 ms |

服务端三条聚合命令耗时（curl `%{time_total}`，520 张单据）：`counterparty_arap_list` **4.7 ms**、`project_pl_list` **3.5 ms**、`station_cash_list` **3.0 ms**；`document_list {voucherId:9}` **1.5 ms**。

→ **没有变慢**：520 张单据与空库逐次相同（差 ≤5 ms，落在噪声内），行数未被截断，三段数据与手算一致。**不需要服务端上限**（当前规模无实测问题；行数极大时仍无上限，已作为第 13 条写进签收清单的「已知限制」）。

## 4. 边界与自我限定

- 生产库**未读写**；生产 8787 与队友的 8798/8799 实例未触碰；两个临时实例（8831/8832）已关停。
- 未改任何代码/断言/计数；`git status --porcelain` 在提交本目录前为 0 行。
- 本轮只看**核销台取数**这一项与聚合页行数/耗时，未重跑 A1–A14（t27/t32 已覆盖，代码未变）。
- 造数时先按「后插入排后面」写了 `PZ-500-0519/0520`，核排名后改用 `PZ-500-0009`；这一反复已如实留在 `日志/seed520.txt` 的更正段里。

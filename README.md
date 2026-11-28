# Voucher Studio

凭证整理打印工具 —— Rust + Tauri 2 + Vue 3 跨平台重写版（前身为 PySide6 版 voucher-print v4.3，旧数据不保留，全新空库上线）。

> **已被 Web 方案取代（2026-11-24）**：本文件描述的「Tauri 2 桌面版 + WPS 台账双向同步」定位已作废。
> 现行定位为**纯 Web（浏览器 + center-server 常驻）**：软件＝数据接收/保存/转换/输出中心，WPS 台账＝在线备份（非主录入入口），不再有桌面版、不再向 WPS 写入。
> 现行方案：`docs/开发方案-Web版.md`（[链接](docs/开发方案-Web版.md)）——**v8，2026-11-25 闭合核验-7 收口**（文件名已去版本号，版本记在该文件头部）；本文保留为演进记录，正文不再更新。
> **附加说明（本文件）**：2026-11-24：项目转向纯 Web 方案，见 `docs/开发方案-Web版.md`；下述桌面版状态为历史记录
> **注记日期**：2026-11-25（按 `docs/开发方案-Web版.md` 附录 A 执行归档）。
> **命令已过时**：下文出现的 `npm run tauri dev` / `npm run tauri build` / `bash package-macos.sh` / `src-tauri/` 均随桌面壳于 2026-11-25 批一退役而删除；**现行命令以 `AGENTS.md`「关键命令」为准**（`npm run dev` + `cargo run -p center-server` + `bash deploy/install-macos.sh`），下文数字亦为当时快照。

> **2026-11-28 P6 地基：对账「钥匙」两列（t95，HEAD `8c769e2`）**：用户拍板甲案——软件侧各存一列台账编号（`documents.ledger_no` = 台账「3 单据」单据号、`payments.ledger_seq` = 「4 资金流水」流水序号），粘贴后人工回填一次，此后精确对账。两列用 `has_column` + `ALTER TABLE ADD COLUMN` 幂等补在末尾，唯一性用**部分唯一索引**（`WHERE ... IS NOT NULL`，空值不占号）；索引不写进建表批次（老库列还没补会报 `no such column`），统一由 `apply_ledger_keys` 在建表之后补列再建索引；8 值老库重建（`rebuild_documents_biz_type_check`）按 `has_column` 决定是否带上 `ledger_no`，避免已回填的台账号在重建时丢失。服务层 `None` = 不改、`Some("")` = 清空，窄入口 `update_ledger_no` / `update_ledger_seq` 只写一列 + 时间戳，唯一冲突翻人话（「台账单据号 X 已被另一张单据认领（单据 Y）」）。`SCHEMA_VERSION` 仍 4。用例口径（**本批实跑**）：`crates/voucher-core/tests/p6_ledger_keys.rs` 6 例；`cargo test -p voucher-core` → **652 passed / 0 failed**；`cargo test --workspace --no-fail-fast` → **54 段 828 passed / 0 failed / 2 ignored**（/tmp/t95-nonci.log）；CI 口径 `-- --include-ignored` → **54 段 830 passed / 0 failed / 0 ignored**（/tmp/t95-ci.log）；静态 **voucher-core 654 = 348 单元 + 306 集成** → **voucher-core 共 654 用例**；前端 **64 文件 414 用例**（本批零前端改动，vitest 实测）；WPS 九文件仍 **136 例**（23/47/10/5/15/8/11/7/10，未动）。`cargo fmt --all --check` → 0；`cargo clippy -p voucher-core --all-targets -- -D warnings` → 0；`bash scripts/audit.sh --fast` → **FAIL 0 ｜ WARN 6**。

> **2026-11-27 P5 终局计数统一（t91，HEAD `1a0b2f8`（实测于其前一提交 `37f603d`，`1a0b2f8` 仅文档））**：P5 四批（t81 21 分类、t79 粘贴模板、`paste_render` 的 `filter` 入参、前端接线）之后计数又分叉；用户此前要求**冻结**计数到 P5 收尾，故三处一直停在 P5-c 的 632 / 52 段 796·798 / 61 文件 393。本单解冻后按**当前 HEAD 实跑值**统一（不抄任何人的汇报）：`cargo test --workspace --no-fail-fast` → **53 段 822 passed / 0 failed / 2 ignored**（/tmp/t91-nonci.log）；`env -u CENTER_SECRETS_FILE cargo test --workspace --no-fail-fast -- --include-ignored` → **53 段 824 passed / 0 failed / 0 ignored**（/tmp/t91-ci.log）；`cargo test -p voucher-core` → **646 passed / 2 ignored**，与静态 `#[test]` 的 **348 单元 + 300 集成 = 648** 互证（646+2=648，口径自洽）→ **voucher-core 共 648 用例**；`npm run test` → 前端 **64 文件 414 用例**（414 passed / 0 failed）；WPS 九文件静态仍 **136 例**（23/47/10/5/15/8/11/7/10，本批未动、口径行不改）。`scripts/guards.sh` 自 #108 起已无硬编码计数（WPS 口径只从清单1 解析），本单核对后**未改脚本**；`bash scripts/audit.sh --fast` → **FAIL 0 ｜ WARN 6**、`bash scripts/guards.sh --selftest` → **exit 0**。P5 收口范围：21 分类七组、粘贴模板两表（T1 17 列 / T2 8 列）、`payments.original_no` 原单号、调整额窄入口（`document_update_adj`）。

> **2026-11-27 P5-c 业务类型 8 值 → 台账 21 分类（t81，核心 `cb85055`、api 配套 `372b32e`）**：按用户 2026-11-27 逐条拍板的七角色 21 值重建 `documents.biz_type` CHECK（收入 3：工商业安装款/并网款/运维服务；成本 6：材料/施工外包/上料/业务费/运费/合作方分成；投资 1：自持电站建设；期间费用 8：并网费用/电站运维成本/电站租金/职工薪酬/业务招待/车辆费用/施工意外险/其他报销；电费 1；往来款；未分类），旧值按 `BIZ_TYPE_RENAMES` 一次性改名（工程款→工商业安装款、施工→施工外包、业务→业务费、运输→运费），`v_biz_type_role` 变 21 行、`v_project_pl` 新增 `investment_cents`（投资不进成本与毛利）、`v_station_cash.payback_bp` 改为「现金回流 ÷ 投资额」。**SQLite 改不了 CHECK，旧库靠重建表**（摘掉引用 documents 的视图 → 建新表 → `INSERT…SELECT` 改名 → 换名 → 补 5 个索引 → 外键校验），幂等、不丢行、`SCHEMA_VERSION` 仍 4。用例口径（**本批实跑**）：workspace **52 段 796 passed / 0 failed / 2 ignored**、CI 口径 **52 段 798 passed / 0 failed / 0 ignored**；**voucher-core 共 632 用例**（348 单元 + 284 集成）；前端仍 **61 文件 393 用例**（本批零前端改动）；WPS 九文件 **136 例**（未动）（**经 t91 终局统一**：HEAD `1a0b2f8`（实测于其前一提交 `37f603d`，`1a0b2f8` 仅文档） 实测 voucher-core **648**（348 单元 + 300 集成）、非 CI **53 段 822**、CI **824**、前端 **64 文件 414 用例**，以顶部 t91 节为准。）

> **2026-11-27 P5-b 台账粘贴模板骨架（t79，代码 `61a9d01`）**：按 **2026-11-24 实测台账结构**（`docs/验收基线/证据/2026-11-24-扫描设计/get_schema-副本-20261124.json`）出粘贴模板，不按旧方案文档的 22 列口径：`3 单据` 只输出第 2–18 列（17 列，首列日期——第 1 列单据号是 AutoNumber，19–21 是 Link，22–29 是公式/引用，都不写），`4 资金流水` 只输出第 1–8 列（8 列，首列原单号）。`services/paste.rs` 的 `render_documents` / `render_payments` 返回 `{ header, rows, problems }`，**先校验后生成**：日期不可解析（含 `2026-02-30`）、类型/分类不在白名单、金额非正、专票发票号不是 20 位纯数字、调整额非 0 却没原因，全部进 `problems`（1 基行号 + 列名 + 原因），`PasteTable::to_tsv()` 在有问题时返回 `Err`——**整批不导出**，避免粘贴到台账第 37 行才发现坏行（WPS 粘贴无事务、无撤销）。金额全程 i64 分不转浮点（`format_cents(123456) = "1234.56"`，负调整额保留符号）；分类 ← `biz_type` **暂直传**，`TODO(P5 分类映射)` 标在 `biz_type_to_category()` 上——台账「分类」是 21 值单选，对照表未定前不自己编映射。新增 `crates/voucher-core/tests/paste_render.rs` **8 例**（17 列首列日期、8 列首列原单号、分→元两位小数、坏行点名并整批拒导、空库空表、TSV 无表头、专票发票号与调整原因校验、分类直传不臆造）。用例口径（**HEAD `31f99ad` 实跑**）：`cargo test --workspace --no-fail-fast` → **51 段 788 passed / 0 failed / 2 ignored**；CI 口径 `-- --include-ignored` → **51 段 790 passed / 0 failed / 0 ignored**；**voucher-core 共 624 用例**（348 单元 + 276 集成，本批贡献 4 单元 + 8 集成）；前端仍 **61 文件 393 用例**（本批零前端改动）；WPS 九文件 **136 例**（23/47/10/5/15/8/11/7/10，未动、口径行不改）。`cargo fmt --all --check` 0、`cargo clippy --workspace --all-targets -- -D warnings` 0（在 HEAD `ef58c21` + 本批两文件的干净 worktree 上验，避让他人未提交的 `PaymentInput.original_no` 改动）；guards 四门 exit 0；`bash scripts/audit.sh --fast` → FAIL 0 ｜ WARN 6。

> **2026-11-27 P4-m 计数第三次收口（t73，HEAD `5a95c12`）**：P4 收尾后 `crates/` 又落了四个缺陷修复（F1 项目部分更新清零「有储能」`fe4e7e7`、F2「期间已锁」并进封账提示 `4d3b29d`、F3 测试临时目录并行撞库 `f289bd1`、F4 本机桩服假超时 `20fff78`），三处计数仍停在 t66 的 607 / 769·771 / 61 文件 392，`audit.sh --fast` 因此从 WARN 6 升到 10（多出的 4 条全是这处漂移）。本单按**当前 HEAD 实跑值**统一（不抄任何人的汇报）：`cargo test --workspace --no-fail-fast` → **50 段 771 passed / 0 failed / 2 ignored**（/tmp/t73-nonci.log）；同条加 `-- --include-ignored` → **50 段 773 passed / 0 failed / 0 ignored**（/tmp/t73-ci.log）；`cargo test -p voucher-core --lib` → **344 passed**、`--tests` → **606 passed / 2 ignored**（606+2=608，与静态 `#[test]` 的 344 + 264 互证），voucher-core 共 608 用例；`npm run test` → 前端 **61 文件 393 用例**（393 passed / 0 failed）；WPS 九文件静态仍 **136 例**（23/47/10/5/15/8/11/7/10，本批未动、口径行不改）。本单零代码改动，`cargo fmt --all --check` 与 `clippy --workspace --all-targets -- -D warnings` 未引入新差异；guards 四门 exit 0、`bash scripts/audit.sh --fast` → FAIL 0 ｜ WARN 6。同批销账 #99（F4：桩服 accept 线程不再因瞬时错误退出 + 测试客户端预算 60s，断言零放宽）。
> **2026-11-27 P4 计数收口（t66，HEAD `6150375`）**：t59–t65 六批（t59 OCR 三类、t60 九项入口、t61 空码兜底、t62 `warnings` 回传、t63 收窄到「OCR 真填过日期」、t64/t65 界面显示与去重）都动了 `crates/` 与 `src/`，但没人同步计数行，导致三处数字停在 t56 的 583/745/747。本单按**当前 HEAD 实跑值**统一（不抄任何人的汇报）：`cargo test --workspace --no-fail-fast` → **50 段 769 passed / 0 failed / 2 ignored**（/tmp/t66-nonci.log）；同条加 `-- --include-ignored` → **50 段 771 passed / 0 failed / 0 ignored**（/tmp/t66-ci.log）；`cargo test -p voucher-core --lib` → **344 passed**、`--tests` → **605 passed / 2 ignored**，**voucher-core 共 607 用例**（静态 `#[test]`：344 单元 + 263 集成，`grep -rhoE '#\[test\]' crates/voucher-core/src|tests`）；`npm run test` → 前端 **61 文件 392 用例**（392 passed / 0 failed）；WPS 九文件静态仍 **136 例**（23/47/10/5/15/8/11/7/10，本批未动、口径行不改）。`cargo fmt --all --check` 与 `cargo clippy --workspace --all-targets -- -D warnings` 本批零代码改动故未引入新差异；guards 四门 exit 0、`bash scripts/audit.sh --fast` → FAIL 0。（**经 t73 统一**：HEAD `5a95c12` 实测 voucher-core **608**（344 单元 + 264 集成）、非 CI **50 段 771**、CI **773**、前端 **61 文件 393 用例**，以顶部 t73 节为准。）
> **2026-11-27 P4-b 调整额窄入口接前端 + 主数据改单封装（t57）**：核销台保存调整额改调 `document_update_adj`（入参只有 `{"id","adjCents","adjReason"}` 三个键），删掉 `docInputFromRecord()` 那份 23 字段手抄清单——后端窄入口由 t54 提供，前端从此不再抄 `DocumentInput`（`grep -rn "docInputFromRecord" src/` **0 命中**，`grep -rn "document_update_adj" src/` 只命中封装与唯一调用点）。返回的是「详情」形状（`{document, settledCents, unsettledCents, status, statusCode, settlements}`），界面直接拿它刷新上限与提示，不再自己重算。同时在 `src/api/client.ts` 补 `projectMasterUpdate` 与 `ProjectUpdateInput`（`{id} & Partial<ProjectMasterInput>`，注释写明「不传 = 保留、空串 = 清空」，封装层不替调用方补空串），`ProjectMaster` / `ProjectMasterInput` 补齐 t56 的九列（`contractNo` / `paymentTerms` / `investRatio` **百分比 0–100** / `gridDate` / `salesperson` / `buildTeam` / `archiveContract|Acceptance|Invoice: 0|1`）——**invoke 契约用例因此回绿**（差集缺 `project_master_update` 是缺口，不是豁免理由）。用例 `settlementDesk.test.ts` 25 → **26 例**（负向 −300 上限变大 / 正向 +100 未结变小，两条都锁 `Object.keys(payload).sort()` 恰为 `["adjCents","adjReason","id"]`，并断言不再调 `document_update`）；前端实测 **59 文件 378 用例**；Rust 侧零改动（`crates/` 不在本单范围），**voucher-core 仍 583 个**（342 单元 + 241 集成）、非 CI **49 段 745**、CI **747**（沿用 t56 的 HEAD `9c817b0` 口径，本机复跑一致）。（经 t66 统一：voucher-core **607**（344 单元 + 263 集成）、非 CI **50 段 769**、CI **771**、前端 **61 文件 392 用例**，以顶部 t66 节为准。）真机三步（临时库 `/tmp/t57-data` + 端口 **8793**，未碰生产库与 8787）：应收 1000、已核销 600 的单据，adj **−200** → 上限 1200、未结 ¥600.00；改回 **0** → 未结 ¥400.00；**+500** → 后端原文「无效操作: 调整后上限（金额 100000 分 − 调整 50000 分 = 50000 分）低于已核销 60000 分，请先反核销」逐字上屏、表单不关；网络面板实测请求体就是那三个键。截图与命令原文见 `docs/验收基线/证据/2026-11-27-P4调整额窄入口/`。

> **2026-11-26 P4-1 主数据九列扩展（t56，代码 `56900ab`）**：台账 `2 项目` 表有 33 列、软件 `projects` 只有 23 列，差的那几列以前只能写在备注里（挂账从 P3 起就有）。本单向 `projects` 用 `has_column` + `ALTER TABLE` **幂等追加九列**（`contract_no` / `payment_terms` / `invest_ratio` / `grid_date` / `salesperson` / `build_team` / `archive_contract` / `archive_acceptance` / `archive_invoice`），`SCHEMA_VERSION` 仍 **4**、不清库、存量 63 条走 DDL 默认值（文本空串、**投资比例 100 = 独资**、三个归档标记 0、并网日期 NULL）。**四条口径按用户 2026-11-26 拍板落地**：①投资比例是**百分比 0–100**（与 `share_ratio` 的 0–1 分成比例是两码事，注释写在字段上）；②付款条件是**自由文本、不解析**（条款怎么写就怎么存，不从中抽结构）；③归档三件套是**三个「是否已完成」标记**（只收 0/1，文件本体仍走附件体系）；④并网日期非空必须 `YYYY-MM-DD`——除 `NaiveDate` 验真日历外还**先查 4-2-2 零填充字面形状**（`chrono` 的 `%Y-%m-%d` 会接受 `2026-3-1`，与台账口径不符）。服务层：`Project`/`ProjectInput` 带出九字段（`ProjectInput` 侧是 `Option`，语义 = `None` 保留旧值 / `Some("")` 清空），新增 `projects::update_project(conn, code, &ProjectInput)`——只改描述性字段（类型/年份/编码不动，改类型请新建），老 `String` 列**空串即保留**（避免界面只提交部分字段把地址/联系人/备注整体清空），三个归档与投资比例逐个校验。命令层新增 **`project_master_update`**（`{"id", …ProjectInput}`，只解包、校验全在 core），`project_master_list` / `project_master_create` 自动带出九字段（`#[serde(rename_all="camelCase")]`，零重算）。新增 `crates/voucher-core/tests/projects_p4.rs` **8 例**（种子里程碑默认值与编码不变、迁移幂等且版本仍 4、**删掉九列模拟老库后重跑 init 逐列补回默认值**、新建回读九列、比例端点 0/100 接受而 101/−1/100.5/NaN 拒绝、日期五种非法形态拒绝、归档只收 0/1、更新「不传即保留 / 显式空串才清空」）；`crates/voucher-api/tests/p1_commands.rs` **+2 例**（列表九字段默认值、建改往返与四组非法入参 → `invalid`、不存在 → `not_found`）。用例口径（**HEAD `9c817b0` 实跑**）：`cargo test --workspace --no-fail-fast` → **49 段 745 passed / 0 failed / 2 ignored**（/tmp/t56-ws2.log）；CI 口径 `-- --include-ignored` → **49 段 747 passed / 0 failed / 0 ignored**（/tmp/t56-ws-ci.log）；**voucher-core 共 583 用例**（342 单元 + 241 集成，本批贡献 +8 例）；前端用例数不变 **59 文件 377 用例**；WPS 九文件仍 **136 例**。`cargo fmt --all --check` 对本批六个文件 0 差异（整仓残留 diff 只在他人未提交的 `wps_p2.rs`）、`cargo clippy --workspace --all-targets -- -D warnings` 0、guards 四门 exit 0、`bash scripts/audit.sh --fast` → FAIL 0。**两处待接**：`src/api/client.ts` 还没有 `projectMasterUpdate` 封装（前后端 invoke 契约用例因此红 1 例，归前端下一单）；老 `String` 列无法通过 API 清空（`Some("")` 只对新九列生效），属刻意保守。
> **2026-11-26 P4-a 调整额窄入口与计数对齐（t54，HEAD `f1de607`）**：核销台保存调整额过去靠「整份 `DocumentInput` 回传 `document_update`」，前端手抄 23 个输入字段，后端给 `documents` 加列而前端漏同步就会把新列写空（挂账 #105）。本单在服务层加 `documents::update_adj(conn, paths, id, adj_cents, adj_reason)`、命令层注册 `document_update_adj`（入参 `{"id","adjCents","adjReason"}`），**SQL 只写 `adj_cents` / `adj_reason` / `updated_at` 三列**，其余列一个不读不写——加列不再影响这条路径；校验与 `update` 同源（`adj_cents != 0` 必须写原因、调整后上限不得低于已核销），审计抽成 `audit_adj_change`（`kind="document"`，含旧→新分/元、原因、旧→新核销上限；写审计失败只 `log::error!` 不回滚），`document_update` 的整体替换语义**保留**给编辑器用。新增 `crates/voucher-core/tests/documents_adj_only.rs` **5 例**（`PRAGMA table_info` 拼 `quote()` 指纹逐列反证只改两列、原因空白零写入连 `updated_at` 不动、已核销 600 时压上限被拒且报数、审计两条含新旧值与原因且同值不重复记、两条路径并存）；`crates/voucher-api/tests/p1_commands.rs` **+1 例**（只发三个参数即成功、空白原因 `invalid`、`document_update` 仍可改 adj、`document_update_adj_x` 落 `unknown_command`）。**#105 关闭**：后端窄入口已可用，前端改调它是下一单（web 侧）的事，届时删掉 `docInputFromRecord()` 那份手抄清单。用例口径（**2026-11-26 最终 HEAD `efa1a27` 实跑**；本批代码 `f1de607` 之后紧接 `907a4c9`（#107，+2 单元 +1 集成、WPS 侧 +2 例），树又往前走了一格，故数字按最终 HEAD 复核）：`cargo test --workspace --no-fail-fast` → **48 段 735 passed / 0 failed / 2 ignored**（/tmp/t54-head2-nonci.log；在 `f1de607` 上为 732/2）；`env -u CENTER_SECRETS_FILE cargo test --workspace --no-fail-fast -- --include-ignored` → **48 段 737 passed / 0 failed / 0 ignored**（/tmp/t54-head2-ci.log；`f1de607` 上为 734/0）；**voucher-core 共 575 用例**（342 单元 + 233 集成；本批自身贡献 +5 例，`f1de607` 上为 340 + 232 = 572）；前端仍 **59 文件 377 用例**（本批零前端改动）；WPS 九文件 **136 例**（23/47/10/5/15/8/11/7/10——`wps_p2.rs` 45→47 随 `907a4c9` 而来，口径行已同步，否则 `guards.sh web` 的文档防回潮会红）。`cargo fmt --all --check` 对我的四个文件为 0 差异（残留 diff 只在他人在改的 `projects.rs`/`wps_p2.rs`/`lib.rs` 行）、`cargo clippy --workspace --all-targets -- -D warnings` 0；guards 四门 exit 0；`bash scripts/audit.sh --fast` → FAIL 0 ｜ WARN 10（三处计数已按本段对齐，其余为历史人工项）。（**经 t56 覆盖**：HEAD `9c817b0` 实测 voucher-core 583、49 段 745/747，以本节为准；本段 575/735/737 为历史快照。）
> **2026-11-26 P3-12 计数终局统一（t50，HEAD `ea167ee`）**：t45（`8d5df38`）、t46、t48（`72a2260`）三批各自写过计数，互相打脸（718/720、720/722、…）。按用户要求做一次**终局统一**：以下数字为最终 HEAD 实跑值，**此前的计数注记一律视为历史快照，以本节为准**（历史句子保留不删）。实跑：`cargo test --workspace --no-fail-fast` → **46 段 726 passed / 0 failed / 2 ignored**（/tmp/t50-nonci.log）；`env -u CENTER_SECRETS_FILE cargo test --workspace --no-fail-fast -- --include-ignored` → **46 段 728 passed / 0 failed / 0 ignored**（/tmp/t50-ci.log）；`cargo test -p voucher-core --lib` → **340 passed**，`--tests` → **565 passed / 2 ignored**（静态 **340 + 227 = 567**，新增例在 `voucher-api`，core 数不变）；`npm run test` → 前端 **59 文件 377 用例**（377 passed / 0 failed；`ceb5e11` 的 +3 例已提交，HEAD 实测）；WPS 九文件静态 **134 例**（23/45/10/5/15/8/11/7/10，未动）。`scripts/guards.sh` 自 #108 起不含任何硬编码用例数，本次核对后**无改动**。
> **2026-11-26 P3-7 主数据下发份额比例（t45，`8d5df38`）**：`crates/voucher-core/src/services/projects.rs` 的 `Project` 增 `share_ratio: f64`，`SELECT_COLUMNS` 末尾取 `COALESCE(share_ratio, 0)`，`row_to_project` 按索引 22 取；列表与详情共用同一 SQL（`project_master_list` 与建单回读口径一致）。命令层零改动——`#[serde(rename_all = "camelCase")]` 使 `to_value` 直接出 `shareRatio`（f64，默认 0）。**只读带出，不校验、不改默认值**。新增命令层两例（`p1_commands.rs` 6→8）：0.5→0.5 与 0.35→0.35、默认→数字 0 且断言列 `NOT NULL DEFAULT 0`。口径（**2026-11-26 实跑，含本批 +2 例**）：非 CI **46 段 720 passed / 0 failed / 2 ignored**、CI 口径 **722 passed / 0 failed / 0 ignored**；**voucher-core 仍 567**（340 单元 + 227 集成，新增两例在 `voucher-api`）。**上上段 P3-6/P3-8 注记里的 718/720 是 `8d5df38` 之前的快照，以本段为准。**（经 t50 终局统一：非 CI 726 / CI 728、前端 59 文件 377，以顶部「P3-12 计数终局统一」节为准；本段 720/722 亦为历史快照。）
> **2026-11-26 P3-6 / P3-8 电表页与分成比例前置显示（t44 `4ecbfda` + t46 本批）**：电表页 `src/pages/MeterPage.vue`（t44）把「表清单 + 按月录读数 + 自动开电费单提示」接到 P3 命令上；本批（t46）补「保存前就能看见分成比例」：`src/api/client.ts` 的 `ProjectMaster` 增 `shareRatio: number`，页面用 `selectedProject`（按选中表的 `projectCode` 在 `project_master_list` 里取）拼出「本次将按 电价 X / 倍率 N / 分成 R 快照」的 R，**不再等保存后才从读数返回值看到**。**R = 0（或电站资料缺失）时不显示 `0.00%`**，改写「该电站未设分成比例（保存后按 0 计）」——`0.00%` 会让人以为确定是 0，实际是「这个电站还没设比例」；缺省按 0 计是后端口径，界面只说明后果、不改数值。「电价/倍率/分成三字段只读、保存后写入快照」的既有约束不变，提交载荷仍**不带** `price`/`ratio`/`shareRatio`（用例锁住 `arg.shareRatio === undefined`）。用例 `src/pages/__tests__/meterPage.test.ts` **11 例**（新增 2：`shareRatio=0.5` 选中即显示 `50.00%`；`shareRatio=0` 显示「未设分成比例」且整段不含 `0.00%`）。口径（**2026-11-26 实跑**）：`npm run typecheck` / `lint` / `format:check` 全 0，前端 **59 文件 374 用例**、`npm run build` ✓；Rust 侧本批零改动，干净 HEAD `0ad802e` 实测非 CI **46 段 718 passed / 0 failed / 2 ignored**、CI 口径 **720 passed / 0 failed / 0 ignored**；**voucher-core 共 567 用例**（340 单元 + 227 集成）；WPS 仍 **9 文件 134 例**（未动）。（经 t50 终局统一：非 CI 726 / CI 728、前端 59 文件 377，以顶部「P3-12 计数终局统一」节为准；本段 718/720 与 374 均为历史快照。）`scripts/guards.sh` 无前端/Rust 数字可改（WPS 口径自 #108 起只从清单1 解析，本次核对 `grep -nE "372|359|134" scripts/guards.sh` 除注释外零命中）。
> **2026-11-26 P3-4 读数下推与电表统计（t42，`e789431`，还 #111 服务层半边）**：`services/meters.rs` 的 `ReadingFilter` 增 `project_code` / `period_from` / `period_to`，全部**在 SQL 里下推**（电站走 `meter_id IN (SELECT id FROM meters WHERE project_code = ?)`，期间走 `period >= from AND period < 次月`；`from` 含该月、`to` 含该月，与 `aggregate::Period` 同语义），不再先全查再内存过滤。新增 `METER_READING_MAX_ROWS = 2000`，超限**报错**并提示「用 from/to 或表号缩小范围」（不给 `limit` 时按上限取满，原来默认 500 会让 520 条静默少 20 条）。新增 `list_meters_with_stats`：一条 `LEFT JOIN` + `GROUP BY` 出 `reading_count` 与 `last_period`，不做 N+1。口径（**2026-11-26 实跑**）：`meter_flow` **16 passed**（+4）、`--lib meters` 2 passed、workspace 非 CI **714 passed / 0 failed / 2 ignored**、CI 口径 **716 passed / 0 ignored**；**voucher-core 共 567 用例**（340 单元 + 227 集成）。
> **2026-11-26 P3-2 电表服务层（t40，`81687b6`）**：新增 `crates/voucher-core/src/services/meters.rs`——`meters` / `meter_readings` 的增改查，以及**录读数自动开电费应收单**（`direction='receivable'`、`biz_type='电费'`、`project_code` 取电表所属电站、`amount_cents` = 视图算出的电费；`party_code` 必须调用方**手选**，缺则 `RequiredMissing` 且零写入），生成后回填 `meter_readings.document_id`。**三份快照**：电价 / 倍率 / 电站分成比例在录入时定格，后改 `meters.price` 不动历史；**三公式只在 `v_meter_period` 算**，服务层只 `SELECT` 视图（与 P2 `aggregate.rs` 同铁律）。删读数：已核销（单据 `settled_cents > 0`）拒删，未核销则读数与它开的单**同一事务一起删**、不留孤儿单；改读数：已核销只能改备注。`aggregate::meter_period` 去掉 `NotImplemented`，改查 `v_meter_period`，`MeterPeriodFilter.period` 改 `Period` 窗口（左闭右开、按 `YYYY-MM` 整月比较并有上限 2000）。口径（**2026-11-26 实跑**）：`meter_flow` **12 passed**、`--lib meters` **2 passed**、workspace 非 CI **699 passed / 0 failed / 2 ignored**、CI 口径 **701 passed / 0 ignored**；**voucher-core 共 563 用例**（340 单元 + 223 集成）。
> **2026-11-26 P3-1 电表表层（t39，`e26e93c`）**：`crates/voucher-core/src/db/schema.rs` 新增 `SCHEMA_METER`——`meters`（表号唯一、所属电站、缺省电价、倍率、抄表周期）、`meter_readings`（读数、**电价/倍率/分成比例三份快照**、生成的电费单据 `document_id`、可选凭证挂接、`UNIQUE(meter_id, period)`）两表 + `v_meter_period` 视图（11 列：`meter_no` / `project_code` / `period` / `prev_reading` / `curr_reading` / `ratio` / `price` / `quantity` / `amount_cents` / `share_ratio` / `share_cents`），`projects` 走 `has_column` 加 `share_ratio REAL NOT NULL DEFAULT 0`（存量 63 行默认 0 = 不分成）。**派生不落列**：电量/电费/分成金额都不建列，一律由视图现算（`amount_cents = ROUND((curr−prev)×ratio×price×100)`，分成同式再乘 `share_ratio`），与 P2 未收余额同一口径。`SCHEMA_VERSION` 仍 **4**（未 bump、不清库）。新用例 `crates/voucher-core/tests/meter_schema.rs` **6 例**（11 列列名与列序、金额手算 260000 分、按分四舍五入、同表同月唯一、表号唯一、对已有 P1/P2 数据重跑 `init` 不清库）；`p2_views.rs` 的「P2 不得建 `meters`/`v_meter_period`」断言随口径前移改为「建成且依赖先于视图」。口径（**2026-11-26 实跑**）：`meter_schema` 6 passed、`p2_views` 7 passed、workspace 非 CI **685 passed / 2 ignored**、CI **687 passed / 0 ignored**；**voucher-core 共 549 用例**（338 单元 + 211 集成）。服务/命令/界面三段不在本批（t40 起接）。
> **2026-11-26 核销台改为按凭证取行（t36，#110 同类残留）**：`src/components/voucher/SettlementDesk.vue` 的 `load()` 原先 `documentList({ limit: 500 })` + `paymentList({ limit: 500 })` 拉全表再本地 `find` 本凭证的行，单据超过 500 行时本凭证那行可能落在窗口外 → 台面**误报「本凭证还没建单据」**（真机 520 行时窗口从 voucherId 21 起，voucher 3 的单据确实不在里面）。现改为 `Promise.all` 三条：`documentList({ voucherId })`（本凭证那张，最多一行）、`paymentList({ voucherId })`（本凭证那笔款）、`documentList({ onlyOpen: true })`（候选池，不传 limit）；`ownDoc = ownDocs[0]`、`ownPayment = payments[0]`，不再整表 `find`。`src/api/client.ts` 的 `PaymentFilter` 补 `voucherId`（服务端 `payments::list` 的 `?4` 早支持）。顺手清掉同一根因的第三处静默上限：`src/pages/AccountingViewsPage.vue` 三条聚合调用不再下发 `limit: 500`（`grep -rn 'limit: 500' src/` 现为 **0 命中**）。用例 `settlementDesk.test.ts` 22 → **25 例**（>500 张且本凭证行不在候选池仍认出「单据 DOC-OWN」、无单据仍「未建单据」、核销后仍按 `voucherId` 取）。真浏览器（临时库 `/tmp/t34-data` + 端口 8798，520 行单据）：第 11 页展开 `PZ-500-0003` → 「单据 doc-18eb897506432bd8-6」、未结 ¥1,000.00；无单据凭证 `T36-NODOC-01` → 「未建单据」。门禁（**2026-11-26 实跑**）：typecheck/lint/format:check 全 0，前端 **58 文件 362 用例**（原 359），`npm run build` ✓ 1.39s；Rust 侧本批零改动，沿用 t33 的 **voucher-core 共 543 用例**、非 CI `679 passed / 2 ignored`、CI `681 passed / 0 ignored`。证据见 `docs/验收基线/证据/2026-11-26-P2聚合视图/终验复跑/`。
> **2026-11-26 数据页单据状态改为按页批量取（t34，#110 前端半边）**：`src/pages/DataPage.vue` 删掉 `api.documentList({ limit: 500 })` 的全表拉取与那段过期注释，改为只问**当前页**的凭证 id：`src/api/client.ts` 新增 `DocumentStatusBulk` 类型与 `documentStatusBulk(voucherIds)` 封装（对应 t33 的 `document_status_bulk`），`DocumentFilter` 顺带补上 t33 支持的 `voucherId`。去重与防串页三件套都在页面里兜住：`docStatusFetched`（问过的 id）+ `docStatusInFlight`（正在飞的 id）保证同一页只发一条请求（翻页时 `goto` 与 `watch(query)` 各发一次 `load`，实测 `document_status_bulk` 每页恰好 1 次），`docStatusSeq` 让晚到的旧响应整包作废（不把上一页的状态写到新页），`onSaved()` 清掉被核销那一行的缓存以便徽标立刻更新。无单据的凭证（存量 368 张）保持「—」、不回填。用例 `src/pages/__tests__/dataPageDocStatus.test.ts` 7 → **9 例**（四态徽标、无单据「—」、本页 20 行只发一条 bulk 且只带这 20 个 id、翻页只带新页 id、旧响应晚到不覆盖）。真浏览器（临时库 `/tmp/t34-data` + 端口 8798，520 张凭证、11 页）：第 11 页 20 行中 `PZ-500-0001/0002` 显示「已结清」、`0003`「未结清」、其余「—」（修复前该页 20 行全「—」），实测 11 次 bulk 对应 11 页、`document_list` **0 次**；证据见 `docs/验收基线/证据/2026-11-26-P2聚合视图/终验复跑/`。用例口径（**2026-11-26 实跑**）：前端 **58 文件 359 用例**（原 357）；Rust 侧本批零改动，沿用 t33 的 **voucher-core 共 543 用例**（338 单元 + 205 集成）、非 CI `679 passed / 2 ignored`、CI `681 passed / 0 ignored`。
> **2026-11-26 数据页单据状态批量接口（t33，修 #110）**：数据页原先把 `document_list(limit=500)` 拉回后按 `voucherId` 建本地索引，单据超过 500 张时第 501 张之后的凭证状态一律显示「—」，其中已结清的被误标成「无单据」（verifier 实测 520 张时 `PZ-500-0001/0002` 库里是 settled 却显示「—」）。修法是把「按凭证取状态」下沉成一条服务层入口：`crates/voucher-core/src/services/documents.rs` 新增 `status_by_vouchers(conn, &[i64]) -> HashMap<i64, DocumentStatus>`，一次 `WHERE voucher_id IN (?,…)` 查完（状态仍由 `classify()` 现算，视图不参与判定）；空入参直接返回空 map、**不发 SQL**；超过 `STATUS_BULK_MAX_VOUCHERS = 1000` 明确报错让调用方分批，**不静默截断**（截断正是 #110 的成因）；重复 id 只查一次。命令层 `document_status_bulk`（`crates/voucher-api/src/documents.rs` + dispatch 注册）入参 `{"voucherIds":[…]}`，出 `{"statuses":{"<voucherId>":{…}},"missing":[…]}``：`statuses` 里缺席＝该凭证**没有挂单据**（页面显示「—」），`missing` 显式列出，前端可区分「无单据」与「未查到」。用例：`crates/voucher-core/tests/settlement_flow.rs` +3 例（520 张批量取回第 519/520 张已结清且与单张出口同口径、空入参在无表空库上不报错＝确实没查库、超 1000 张报错并去重）；`crates/voucher-api/tests/p1_commands.rs` +2 例（空数组/有单据/无单据/重复 id 四态、520 张回归并取证旧路径 500 行只剩 500 张可见、20 张被丢）。用例口径（**2026-11-26 实跑**）：`cargo test --workspace --no-fail-fast` → **679 passed / 0 failed / 2 ignored**（41 个测试二进制 + 2 段 Doc-tests）；CI 口径 `-- --include-ignored` → **681 passed / 0 failed / 0 ignored**；**voucher-core 共 543 用例**（338 单元 + 205 集成，`settlement_flow` 15→18 例）；`crates/voucher-api/tests/p1_commands.rs` 4→**6 例**；前端未动（t34 接），`SCHEMA_VERSION` 仍 4、未写生产库。
> **2026-11-26 P2 契约修复（后端，t30）**：修 t29 契约对照报的三条阻塞里属后端的部分，口径一句话「视图/服务层是唯一真源，前端不许自己造词表」。① **B2 根因**：`crates/voucher-core/src/services/aggregate.rs` 的 `ArapRow` 补 `category_label` 字段并在 SELECT 里取视图已有的 `v_counterparty_arap.category_label`（`serde` camelCase 出 `categoryLabel`），往来行不再只有「02」这种裸码。② **词表下沉**：新增服务层 `party_categories()` / `project_types()` 与命令 `party_category_list`（11 项）/ `project_type_list`（7 项），标签直接遍历 `parties::CATEGORIES`、`projects::TYPES` 常量（`dict_from` 只做结构转换，**全仓仍一份定义**）；`CQ` 由后端定名「电站长期经营权」，不再是前端写的「村企」。③ **筛选真正生效**：`crates/voucher-api/tests/p2_commands.rs` 里原来的 `{"type":"GY"}` 改为 `{"typeCode":"GY"}`（后端保持 camelCase，不用 `serde(alias)` 掩盖不一致），并补「选了 GY 不得回 ZC」「选 02 只回 02」两条断言——两条都做过反向验证（把键名改回 `type`、把 `category_label` 冒充成码，测试分别以「选了 GY 却回了 ZC」「categoryLabel 与类别码不一致」变红）。用例口径（**2026-11-26 实跑**）：`cargo test --workspace --no-fail-fast` → **674 passed / 0 failed / 2 ignored**（41 个测试二进制 + 2 段 Doc-tests）；CI 口径 `-- --include-ignored` → **676 passed / 0 failed / 0 ignored**；`crates/voucher-api/tests/p2_commands.rs` 由 7 例增至 **12 例**；voucher-core 静态仍 **540**（338 单元 + 202 集成，本批只动 api 侧用例）；前端 58 文件 351 用例未动（前端半边另派）。S6（`year`/`partyCode` 后端支持前端不传）已只读核实：缺省即「不限」、不影响数字正确性；S7（`limit` 固定 500 静默截断）只记建议、未改行为。
> **2026-11-26 P2 界面层·核算页（t26，`51a2db4`）**：新增 `src/pages/AccountingViewsPage.vue`（往来应收应付 / 项目毛利 / 电站电费三段式：筛选条 + 表格 + 右侧抽屉）与 `src/components/DetailDrawer.vue`；顶栏页签由 5 项扩到 6 项（「核算」插在「会计投影」之前），`terminologyContract` / `registrationContract` 的硬断言随之 5→6；`src/api/client.ts` 补 P2 五条命令（`counterparty_arap_list` / `project_pl_list` / `station_cash_list` / `aggregate_totals` / `biz_type_list`）并顺带包上已注册的 `meter_period_list`（P3 前固定返回 `not_implemented`，按错误处理、不当空数组）。口径全部来自后端：收入只含工程款/并网款、成本为材料/施工/运输/上料/业务、**电费只在电站表出现、不进项目毛利**（用例断言 55.55/11.11/44.44 在毛利页一个都不出现）；`marginBp` 为整数万分比、`paybackBp` 在 P2 恒 `null` 显示「—」；底部固定行显式写出「未挂往来对象的应收 N 张 / 应付 M 张、未挂项目 K 张」（全 0 也照实写，不用「—」糊），有期间时并排提示「本期发生额 ≠ 余额变动，二者不勾稽」。**挂账 #103 闭合**：`SettlementDesk.vue` 里手抄的 `BIZ_TYPES` 删除，改由 `src/composables/bizTypes.ts` 的 `useBizTypes()` 从 `biz_type_list` 取白名单（取不到只禁用下拉并提示，不再兜底本地表）。数据页支持核算页下钻（`?counterparty=` 精确 / `?keyword=` 服务端模糊，仍是后端过滤）。用例口径（**2026-11-26 实跑，`51a2db4` 上**）：`cargo test --workspace --no-fail-fast -- --include-ignored` → **671 passed / 0 failed / 0 ignored**（41 个测试二进制 + 2 段 Doc-tests）；同树非 CI 口径复跑 661 passed / **8 failed** / 2 ignored——8 红全是 `services::wps_p2::tests::p2_*` 的跨进程/本地 HTTPS 用例（`P2_E_TIMEOUT`），即挂账 #99 已登记的脆弱用例（同树 CI 口径 0 红）；**voucher-core 共 540 用例**（338 单元 + 202 集成）；前端实测 **58 文件 351 用例**（新增 `accountingViews` 12 例、`bizTypes` 4 例）。

> **2026-11-26 P2-1 聚合视图（t23，`8781abe`）**：`crates/voucher-core/src/db/schema.rs` 新增 `SCHEMA_AGGREGATE`，四视图一律 `CREATE VIEW IF NOT EXISTS`、`init()` 在 `SCHEMA_SETTLE` 之后执行，`SCHEMA_VERSION` 仍为 4：`v_biz_type_role`（`biz_type` 八值 → `revenue`（工程款/并网款）/ `cost`（材料/施工/运输/上料/业务）/ `electricity`（电费），全仓唯一一处定义）、`v_counterparty_arap`（17 列）、`v_project_pl`（14 列，`margin_bp` 整数万分比）、`v_station_cash`（13 列，`payback_bp` 恒 `NULL` 待 P4）。三条硬约束：余额列一律 `FROM v_document_status`（禁止第二套 `amount-adj-settled`）、**电费绝不进项目收入**（只在电站现金流单列一次）、金额一律整数分。`v_meter_period` 只留 P3 规格、本批不建（`meters` 表未建，建视图会 `no such table`）。新增 `tests/p2_views.rs` 7 例（A13 重复 init 幂等、A14 空库 74/63 行可查、A7 ARAP 与 `v_document_status` 对齐、电费不进项目收入、业务算成本、八值映射、标签同源）。用例口径（**2026-11-26 实跑，`f019e9d` 实树**）：`cargo test --workspace --no-fail-fast -- --include-ignored` → **671 passed / 0 failed / 0 ignored**（41 个测试二进制 + 2 段 Doc-tests）；非 CI 口径 669 passed / 0 failed / 2 ignored；voucher-core 共 540 用例（338 单元 + 202 集成）；前端 58 文件 351 用例（`npm run test` 实测）。**同批命令层（t25，`f019e9d`）**：`crates/voucher-api/src/aggregate.rs` 注册 `counterparty_arap_list` / `project_pl_list` / `station_cash_list` / `meter_period_list` / `aggregate_totals` / `biz_type_list` 六条命令，只解包参数与映射错误码，聚合口径一律调 `voucher-core::services::aggregate`，api 层不重算余额；`meter_period_list` 在 P3 建表前原样透传 `not_implemented`（不是空数组、不是 500）；`biz_type_list` 直接下发 `schema.rs` 的 `BIZ_TYPES` / `STOCK_SUB_TYPES`（前端不再手抄白名单，**#103 闭合**）；`document_list` / `payment_list` 的 `voucherId` 过滤整对象透传（**#102 闭合**）；新增 `crates/voucher-api/tests/p2_commands.rs` 7 例。`scripts/guards.sh` 的 WPS 口径改为从 `docs/验收基线/清单1-非GUI测试映射.md` 的「9 文件 134 例（23/45/…）」一行解析并逐文件对账（**#108 关闭**）。
> **2026-11-26 P1 核销三表·表层地基**：`documents` / `payments` / `settlements` 三表 + `v_document_status` 视图（判定顺序：`ABS(unsettled) <= 1` 分 → 已结清；`unsettled < 0` → 多收待处理；`0 < unsettled <= 200` 分 → 待抹零；其余未结清，`unsettled = amount_cents - adj_cents - settled_cents`）；`parties` 新建表、`projects` 走 A 案扩列（`has_column` + `ALTER TABLE ADD COLUMN`，`code` 用部分唯一索引允许存量行 NULL）；137 条种子（parties 74 / projects 63）按 `docs/设计-核算项目统一方案-v2.md` 附录 A/B 写成 Rust 常量表，在 `CoreContext::init` 里幂等 `INSERT OR IGNORE` 导入；`SCHEMA_VERSION` 仍为 4（未 bump）。新增 `services/parties.rs`、`services/projects.rs`（取号 `{类别:2}-{序号:3}` / `{类型}-{年份:4}-{序号:3}`，同类型同年份 MAX+1、不复用空号）与 `tests/settlement_schema.rs` 7 例。**同批服务层（2026-11-26）**：`services/documents.rs` / `payments.rs` / `settlements.rs` 为唯一计算入口（金额一律整数分；未核销余额派生、不落列；反核销＝硬删 `settlements` 行 + logbook 审计；`naming::archive` 的应收/应付/仓段改由 `direction` 决定，旧中文标签经 `doc_type_direction` 兼容），新增 `tests/settlement_flow.rs` 8 例与命名 1 例。**同批命令层（2026-11-26）**：`crates/voucher-api` 的 `dispatch` 注册 15 条 snake_case 命令（`document_list/get/create/update/status`、`payment_list/create`、`settlement_create/delete`、`party_list/create/next_code`、`project_master_list/create`、`party_seed_apply`），新建四个薄封装模块 `documents` / `payments` / `settlements` / `parties`：只解包参数、映射错误码，金额口径、状态判定与核销上限一律调 `voucher-core`，api 层不复算；单据详情额外带 `settlements` 明细（核销台据此取行 id 反核销），反核销传 `ctx.paths` 以写 logbook 审计；入参解析 helper `input<T>` 从 `master_data` 上移到 `lib.rs` 供四处共用，新增 `tests/p1_commands.rs` 4 例（种子幂等 0/0、取号连续、建单→收款→核销→结清→反核销端到端、非法入参映射 `invalid`/`invalid_args`）。用例口径（**2026-11-26 实跑，CI 口径；`a2d3366` + t13 实树**）：`cargo test --workspace --no-fail-fast -- --include-ignored` → **643 passed / 0 failed / 0 ignored**（40 个测试二进制；非 CI 口径 641 passed / 0 failed / 2 ignored）；voucher-core 519 用例（t13 时点，338 单元 + 181 集成；`tests/settlement_flow.rs` 15 例，含 adj 正负四例与款项侧额度三例；`tests/documents_adj.rs` 4 例）。**同轮 P2 取证（2026-11-26）**：`48ba417`（扫描/只读失败落盘打码原始响应，+2 例）与 `0010499`（`wps-p2-longterm` 手动轮，+1 例）后，WPS 侧 9 文件 **134 例**。**调整额可改（t13）**：`adj_cents != 0` 时服务层强制要求 `adj_reason` 非空（否则 `invalid`，文案给单位与举例）；改单时调整额或原因实际变化才往 `logbook.jsonl` 记一条审计（单据 id、方向、旧→新调整额与旧→新核销上限、原因），其他字段改动不留痕；`documents::update` 签名增 `&AppPaths`，命令层传 `ctx.paths`；**同批界面层（2026-11-26，`521da93` + `a2d3366`）**：新增 `src/components/voucher/SettlementDesk.vue` 核销台（候选单据取同方向 `open`/`rounding` 并带未结与状态文案、自动匹配、逐笔 `settlement_create`、已核销明细与撤销核销）与 `src/composables/docStatus.ts` 四态文案；数据页在「状态」后固定插入「单据状态」列（`documentStatusMap` 由 `document_list` 按 `voucherId` 建索引，存量凭证显示「—」，命令缺失时静默降级）。二次核销改为复用本凭证已挂的那笔收付款（`idx_payments_voucher` 规定一张凭证最多一笔）。前端新增 `docStatus` 9 例、`settlementDesk` 16 例、`dataPageDocStatus` 7 例，实测 **56 文件 335 用例**（329 为 t4 时点值；`settlementDesk` 在 t14 增至 22 例后现值 335）。**同批核销台「调整额」入口（2026-11-26，`32d202b`）**：`SettlementDesk.vue` 增加折叠的「调整额」区（标题旁显示当前值，0 显示「无」并列出原因；「修改」展开调整额（元、允许负数）与必填原因，原因为空时前端禁用保存），保存走 `document_update`、把 `document_get` 取回的单据整份回传（只换 `adjCents`/`adjReason`），成功后重取 `document_get` 让可核销上限与状态徽标立即刷新，后端拒绝文案原样展示；`settlementDesk` 用例 16→22，前端实测 **56 文件 335 用例**。**同轮修挂账 #98 / #100**：可核销上限改取 `amount_cents - adj_cents`（与 `unsettled` 同口径；`adj_cents` 可正可负、不与收/付方向绑定），`settle()` 增第二道款项侧额度校验（同一笔收付款的核销合计 ≤ 其 `amount_cents`，超出报「该笔收款/付款剩余可核销 X 分」，先单据侧后款项侧）。边界：未写生产库、未发真实请求；`guards.sh web` / `--selftest` 的 SIGPIPE 假红已由 705872c 修复（开发日志第一百五十四笔）。

> **2026-11-24 干跑补两道门 + CLI 库路径守卫 + restore 覆盖守卫（Mock，零真实写入）**：`w2-create-dry-run` 输入增 `required_refs`/`required_ref_ids`/`target_voucher_id`，输出每条带 `gate`（`reference`/`target_voucher`），判定仍全部由核心 preflight 给出（未加错误码、未复制规则）。CLI 新增 `existing_db_path()`（`crates/voucher-cli/src/main.rs:89`），排在 `CoreContext::init` 之前，`list-pending`/`c5-fingerprint`/`import-ledger` 缺库即 exit 1 且**不建目录不建库**（后两者输出带 `database` 路径）。`restore --target` 指向已有数据（`voucher.db` 非 0 字节或 `-wal`/`-shm` 存在）时必须显式 `--allow-overwrite`，放行时先把 `voucher.db`+`-wal`+`-shm` 移入 `backups/pre-restore-<UTC>` 再落位——**避免旧 WAL 回放到新库**。全量实跑 **620 passed / 0 failed / 0 ignored**（34 个 test 二进制）；`voucher-cli` **50**（4+5+21+2+6+12）；`voucher-core` 静态 **551**（376 单元 + 175 集成），加壳 3 共 **554**；`services::wps` **177**；前端 **47 文件 247 用例**。边界：仍 `transport=mock`、零真实 WPS 请求、未写生产库、C5 写入阻断维持、G1 未放行；另 S0-02/S0-04 两条证据按事实更正（见开发日志第一百四十六笔）。

> **2026-11-24 W2 三段式写入路径 + 只读状态命令（Mock，零真实写入）**：`WpsCreateFlow` 三段式落地——业务键统一走 `business_key_for`、每条过 doc guard（05/07 复用 `SHEET_DEDUPE_ONLY` 拒写）、只经 `WpsWriteSession` 逐条写（每条独立幂等键、**无批量接口**）、仅成功记录回填 `wps_links`（新增 `WpsStore::insert_link`，`ON CONFLICT(sheet_id,record_id)` 幂等、`voucher_id` 留 NULL）；并列 `create_meter_records` 走 09 门，两守卫互不嵌套。回填失败分支用 `LinkWriter` trait 注入缝补了独立用例（错误不被吞、只发 1 次不重发、其它成功记录不受影响）。新增只读命令 `wps_sync_status`（`crates/voucher-api/src/wps_status.rs`）：`lastSyncAt`/`lastScanComplete`/`pendingCount`/`unknownCount`/`pendingItems`（仅 sheetId/idempotencyKey/code/state，不回显字段值），只查本地 SQLite、不构造客户端、不读凭据、零网络。前端据此把「最后同步时间」与「待处理队列」两处空态换成真实数据（徽标只算 `pendingCount`，`unknownCount` 单独成句）。全量实跑 **590 passed / 0 failed / 0 ignored**；`voucher-core` 静态 **551**（376 单元 + 175 集成），加壳 3 共 **554**；`services::wps` 过滤口径实测 **177**；前端 **47 文件 247 用例**。边界：仍 `transport=mock`、零真实 WPS 请求、未写生产库、C5 写入阻断维持、G1 未放行。

> **2026-11-24 W2 写入预检层（干跑）落地（Mock，零真实写入）**：新增 `crates/voucher-core/src/services/wps_create.rs` 的 `WpsCreateFlow::dry_run`，只复用既有 `W2Sync::preflight` 做请求前判定——空业务键 `WPS_E_BUSINESS_KEY_MISSING`、同批重复业务键 `WPS_E_BATCH_DUPLICATE`、05/07 查重专用 `WPS_E_DEDUPE_ONLY`、01/08/10 仅引用 `WPS_E_REFERENCE_ONLY` 均整批拒绝；不复制规则、不新增错误码、**不提供任何写入口**（C5 写入阻断维持）。新增 6 例（成功干跑、空业务键、同批重复键、05/07、01 引用、源码无写入符号静态判据），并给既有 05/07 阻断用例补四表零增量断言；全量实跑 **574 passed / 0 failed / 0 ignored**；`voucher-core` 静态 **544**（369 单元 + 175 集成），加壳 3 共 **547**；`services::wps` 过滤口径实测 **170**；前端 46 文件 239 用例（t3 前端新增重授权条/查看范围门 2 文件 12 例）。边界：仍 `transport=mock`、未接任何生产命令或桌面入口、零真实 WPS 请求、未写生产库。
>
> **2026-11-24 A2 扫描运行（scan-run）实现完成（授权单待签）**：按设计 v0.3 落地 `P2ScanRun`——运行级只消费一次（`grant_id`）、单逻辑会话（`initialize` ≤2 / `notify` ≤2 / `DELETE` ≤1）、两遍独立全扫并逐表 `sha256` 互比、页数锁死（2/1/8/8/1/1/1）、`P2_E_INCOMPLETE`/`P2_E_DRIFT`/`P2_E_INCONSISTENT` 三类停止码；预算 `P2_SCAN_MAX_READS=74`、`P2_SCAN_MAX_TOTAL_REQUESTS=80`。CLI 新增 `wps-p2-scan`（**无 `--cursor`/`--page`**，外部游标一律拒绝；默认 `offline` 零发网；`https` 需 `--allow-real-endpoint` + `--token-file`；`--check` 不建库）。离线验收 8 例（规格边界/两遍一致/指纹不等/缺页/越界整页拒绝/目标越界零请求/主体缺失不烧授权/主体不符零请求）+ CLI 15 例；**2026-11-24 第二轮补 Q2 约束落码**（`approved_file_id` 目标绑定、`approved_subject` 主体绑定、`check_subject` 先于 `consume`）；全量实跑 **568 passed / 0 failed / 0 ignored**；`voucher-core` 静态 **538**（363 单元 + 175 集成），加壳 3 共 **541**，`services::wps` 口径 **168**；前端 44 文件 227 用例。**授权单 `A2扫描级授权-01.json` 已于 2026-11-24 01:10Z 签署并消费一次**（首跑 `exit 0`，见证据 §5）；原件不含 `approved_file_id`，按 Q2 落码后的规则不可复跑，再跑须新签；扫描证据不构成 C5 ①②③、不解除写入阻断。
>
> **2026-11-23 P2 支持页游标续取（`--cursor`）**：`P2ReadRequest` 的数值 `offset` 换成 `cursor: Option<String>`，请求体 `offset` 原样透传服务端游标（首屏 `None` → `""`），CLI 增 `--cursor <游标>`；此前写死首屏、无法取第二页。核心用例把「非首屏拒绝」改为「游标原样进入请求体」，并补 `page_size` 不符仍零请求。全量实跑 **554 passed / 0 failed / 0 ignored**；`voucher-core` 静态 **530**（363 单元 + 167 集成），加壳 **533**，`services::wps` 口径 **164**；`voucher-cli` **14 例**（新增 `--cursor` 预检不建库）；前端 44 文件 227 用例。边界：单次授权仍只取一页，第二页需另签单并把上一页 `cursor` 传入。
>
> **2026-11-23 P2 只读 CLI 增字段级统计（`--stats`，不落值）（上一轮）**：`wps-p2-read --stats` 在成功输出里附 `stats`——逐字段的**非空计数 + JSON 类型分布 + 类日期计数**，只统计授权内的列，**不回显任何字段值**（note 明写）。用途：回答「金额是数值还是字符串」「日期返回形状」「自增列是否可读」这类 W2 写入映射问题。实现为 CLI 内本地聚合（`field_stats`），核心读取路径未改；新增单元测试 3 例（类型/日期形态/越权列忽略，断言输出不含 `1234.56`、`20260819-001`）。`voucher-cli` 用例 **10 → 13**；全量实跑 **553 passed / 0 failed / 0 ignored**；`voucher-core` 静态 **530**（363 单元 + 167 集成），加壳 **533**，`services::wps` 口径 **164**；前端 44 文件 227 用例。边界：仍只连显式授权的端点、单次授权、窗口/预算照旧；真实副本 stats 需再签一张单。
>
> **2026-11-23 C5 本地辅助证据（指纹；不关闭 C5）（上一轮）**：新增 `services/wps_c5.rs` 与 `voucher-cli c5-fingerprint`——对本地索引做**全字段指纹**（逐表按 `record_id` 排序，`fields_json` 规范化后取 `sha256`），两次比对可发现扫描期间的数据漂移，且只报表号与计数、不回显字段值。实跑（Mock 全量拉取）：`records=3 combined=1666f03db874 sheets=3 stable=true`，人工漂移后 `changed_sheets=[1]`。**边界**：无快照 token，不能证明源端一致，因此**不解除 C5 写入阻断**，真实 C5 仍按决策表 §4 三项归档。全量实跑 **553 passed / 0 failed / 0 ignored**；`voucher-core` 静态 **530**（363 单元 + 167 集成），加壳 **533**，`services::wps` 口径 **164**；前端 44 文件 227 用例。证据：[`docs/验收基线/证据/2026-11-23-C5-指纹/证据.md`](docs/验收基线/证据/2026-11-23-C5-指纹/证据.md)。

> **2026-11-23 P2 分页游标修复（27 vs 50 已定位）**：第二发 CLI 收到 27 条、插件同参数 50 条——根因是 SkillHub 的 `offset` 是**不透明字符串游标**（首屏 `""`），入口却发了数字 `0`。已改为发 `"offset": ""` 并把响应 `data.detail.offset` 作为 `cursor` 输出；新增本机 HTTPS 用例断言 `cursor` 与请求体形状，`services::wps_p2` 39 → **40 例**。全量实跑 **544 passed / 0 failed / 0 ignored**；`voucher-core` 静态 **524**（357 单元 + 167 集成），加壳 **527**，`services::wps` 口径 **158**；前端 44 文件 227 用例。待闭环：再签一发授权单确认 CLI 返回 50 条；Q2（单副本隔离）与真实 429/400006 仍未取得。证据：[`docs/验收基线/证据/2026-11-19-S0/A2授权单-合成专用表首联.md`](docs/验收基线/证据/2026-11-19-S0/A2授权单-合成专用表首联.md) §4.6。

> **2026-11-23 P2 首联真实调用一次 + 响应信封形状修复**：合成表授权单 `A2-SYN-20261123-02`（`fields=["code"]`）已签署并执行**一次**：预检 `ok`，执行 `exit 1` 报 `P2_E_MALFORMED`——真实端点的 `tools/call` 文本是 WPS 信封 `{code,message,data:{detail:{records,offset}}}`，旧 `validate_records` 只认顶层 `records`；该授权已在发网前登记消费，**不可重放**，`DELETE` 未发。用同一 MCP 工具的插件通道对同一合成表复核：只批 `code` 时响应只回 `code` → **Q1（服务端按 `fields` 裁剪）成立**。已修 `validate_records` 接受裸 `records` / `data.records` / `data.detail.records` 三种形状，`wps_p2` 36 → **39 例**（新增信封形状成功与越界整页拒绝）。全量实跑 **543 passed / 0 failed / 0 ignored**；Rust 静态 `voucher-core` **523**（356 单元 + 167 集成），加壳 3 共 **526**，`services::wps` 口径 **157**；前端 44 文件 227 用例。仍未验证：`DELETE` 是否被接受、Q2（单副本隔离）、C5；P2 未整体授权、A2 未重签、真实副本 C1–C6 未执行、S0/G1 未签。证据：[`docs/验收基线/证据/2026-11-19-S0/A2授权单-合成专用表首联.md`](docs/验收基线/证据/2026-11-19-S0/A2授权单-合成专用表首联.md) §4.3。

> **2026-11-23 P2 最小只读 CLI 补真实端点模式（默认关闭）**：`voucher-cli wps-p2-read` 增 `--transport https`，须同时满足 `--allow-real-endpoint` + `--token-file`（缺一退出 2），授权单端点主机非回环时才放行；凭据只从显式文件读一行，不读钥匙串/环境变量/argv，失败即停且错误里不含 token；`--check` 仍只预检（输出 `real_endpoint`/`credential_file`，不建状态库、不含 token）。本轮新增 `voucher-cli` 集成 4 例（守卫三连、空凭据、真实模式预检），`voucher-cli` 共 **10 例**；全量实跑 **540 passed / 0 failed / 0 ignored**；Rust 静态不变 `voucher-core` **520**（353 单元 + 167 集成），加壳 3 共 **523**，`services::wps` 口径 **154**；前端 **44 文件 227 用例**。**仍未发生任何真实调用**：WPS 端是否接受 Bearer/`Mcp-Session-Id`/`tools/call`/`DELETE` 仍待 A2 签署后执行一次；合成表已建成（`file_id` 掩码 `jcpy…MLtD`、`sheet_id=2`、60 行 3 列），首联 `fields` 只批 `["code"]` 以验证 Q1 服务端裁剪。P2 未授权执行、A2 未签、真实副本 C1–C6 未执行、S0/G1 未签。证据：[`docs/验收基线/证据/2026-11-23-P2-CLI/入口证据.md`](docs/验收基线/证据/2026-11-23-P2-CLI/入口证据.md) §8。

> **2026-11-23 数据页入账入口键盘与可访问性小修（verifier 复核后）**：移动卡片与桌面表格的「已入账」按钮补 `@keydown.space.stop`（Space 不再冒泡展开卡片；浏览器里 Space 仍按原生语义在 keyup 触发一次 click，只写一次库）；移动卡片 `div[role=button]` 与桌面表格行补 `aria-expanded`，展开态如实传给辅助技术，未重构成嵌套 button 结构（卡内必须可点入账，是已知取舍）。`src/pages/__tests__/DataPage.test.ts` 增至 7 例（新增：卡片按钮上按 Space 不展开、不调 `get_voucher`、整条链路只写一次库），前端实跑 **44 文件 227 用例**（原 226）。另修正 `docs/开发方案.md` B5 段动作数（两个 → 三个）与开发日志第一百一十六、一百一十七笔字段名（对齐 AGENTS 模板「关键提交（sha + 标题）」）。

> **2026-11-23 数据页补回「人工勾已入账」入口（B5 补收尾）**：B5 换 IA 时随台账页退役的 `set_ledger_booked` 动作已接回数据页——桌面「入账」列与移动卡片标记均可点（`@click.stop` 不误触行展开、逐行防连点、失败走 toast），「待入账」视图勾上后该行自然消失（过滤条件本就是 `!booked`）。前端新增 `src/pages/__tests__/DataPage.test.ts` 6 例（成功只发一次/取消/在途禁用/失败不误改/不展开/移动卡片），实跑 **44 文件 226 用例**（五门全过，build 1.03s）。Rust 计数不变（`voucher-core` 353 单元 + 167 集成 = **520**，加壳 3 共 **523**；本轮零 Rust 改动，`cargo clippy` 与全量 `cargo test` 交验收方，`cargo fmt --all --check` 通过）。挂账 #71（批次撤销 `undo_import_batch` 仍只有命令层）不变。

> **2026-11-23 前端死代码收敛（B5 补收尾）**：补删 `src/pages/LedgerPage.vue`（755 行）及其 10 例测试——路由自 B5 起已是 `/ledger` → `/reconcile`，该页生产无引用；`LedgerImportDialog`（6 例）保留，并把「导入台账 CSV」接进数据页「导入批次」视图（B5 换 IA 时漏接的入口）。前端实跑 **43 文件 220 用例**（原 44 文件 230 用例；五门 `typecheck` / `lint` / `format:check` / `test` / `build` 全过，build 971ms）。Rust 计数不变（`voucher-core` 353 单元 + 167 集成 = **520**，加壳 3 共 **523**；本轮未改 Rust，全量 `cargo test` 未复跑、交由验收方，`cargo fmt --all --check` 通过）。批次撤销仍只有命令层，界面入口见挂账 #71。

> **2026-11-23 P2 跨进程消费登记验收（上一轮）**：`voucher-core` 测试 **520 个**（353 单元 + 167 集成；`wps_p2` 32 → **36 例**——新增独立子进程验收：正常退出后重启、两进程并发、登记提交后发网前中断，均只允许一次消费且零重复请求），加壳 3 共 **523**；全量实跑 **536 passed / 0 failed / 0 ignored**（含新增 `voucher-cli` 集成 6 例：P2 最小只读 CLI 的端点白名单/离线默认/单次授权状态库；须在无文件沙箱的终端执行，见下方 OCR 说明）。前端 **44 文件 230 用例**。`services::wps` 过滤口径 **154**（wps 29 + pull 15 + 09 11 + index 8 + doc guard 7 + wps_w2 21 + credentials 8 + wps_w2_dev 15 + wps_http 4 + wps_p2 36）。**跨进程证据**：子进程复用测试二进制（`current_exe --exact … p2_child_worker`）调用同一 `P2ReadOnlyEntry` 与同一 `SqliteP2State`；A 完成读取 4 次请求后退出，B 同授权得 `P2_E_ALREADY_USED`、新增 0；并发两进程 `ok=1 used=1`、服务端总计 4；登记提交后由测试用同步点暂停、父进程确认 0 请求后终止，重启仍 `P2_E_ALREADY_USED`、请求仍 0，时点由文件标记固定而非 `sleep`。**真实端点/账号主体/服务端只读权限仍未取得**，P2 未授权执行、A2 不签；真实副本 C1–C6 未执行，S0/G1 未签。证据：[`docs/验收基线/证据/2026-11-22-P2-只读入口/入口证据.md`](docs/验收基线/证据/2026-11-22-P2-只读入口/入口证据.md) §3.4。

> **2026-11-23 P2 跨重启消费登记与越界脱敏（上一轮）**：`voucher-core` 测试 **516 个**（349 单元 + 167 集成；`wps_p2` 25 → **32 例**——新增重建入口/并发/发网前中断后不可再启动、状态库不可用零请求、超长窗口与超上限授权零请求、`DELETE` 失败记「未确认」且不追加请求、预算耗尽记「未发送」原因），加壳 3 共 **519**；全量实跑 **526 passed / 0 failed / 0 ignored**（须在无文件沙箱的终端执行，见下方 OCR 说明）。前端 **44 文件 230 用例**。`services::wps` 过滤口径 **150**（wps 29 + pull 15 + 09 11 + index 8 + doc guard 7 + wps_w2 21 + credentials 8 + wps_w2_dev 15 + wps_http 4 + wps_p2 32）。**跨重启失效**：`P2Grant` 增 `grant_id`；`P2Consumption` + 隔离 SQLite `SqliteP2State`（只存授权号/登记时间/掩码副本号/窗口终点），发网前 `INSERT` 原子登记，冲突即 `P2_E_ALREADY_USED`，状态库不可用即 `P2_E_STATE` 本地停止；窗口 ≤15 分钟、整场 ≤8 次在 `preflight` 强制。**越界脱敏**：响应出现未授权字段时只给固定提示 + 错误码 + 表号，不回显字段名/值。**终止状态**：`P2Termination` 区分「已确认 / 未确认（本地已关闭）/ 未发送（原因）」。**真实端点/账号主体/服务端只读权限仍未取得**，P2 未授权执行、A2 不签；真实副本 C1–C6 未执行，S0/G1 未签。证据：[`docs/验收基线/证据/2026-11-22-P2-只读入口/入口证据.md`](docs/验收基线/证据/2026-11-22-P2-只读入口/入口证据.md)。

> **2026-11-22 P2 只读入口第二轮（HTTPS 传输 + 读取预算修正，上一轮）**：`voucher-core` 测试 **503 个**（336 单元 + 167 集成；本轮 `wps_p2` 由 13 例增至 **19 例**——新增 6 例真实 HTTPS：本机测试服务、私 CA 信任、主机名不匹配、重定向目标 0 请求、响应越界整页拒绝、错误目标/写动作零连接），加壳 3 共 **506**；全量实跑 **513 项（511 passed / 2 failed / 0 ignored）**，失败两例为 `ocr_flow` 的 Apple Vision 识别波动，**在干净 HEAD `39421fb` 上同样复现**（日志 `/tmp/vs-p2fix-test.log`、`/tmp/vs-p2fix-test2.log`），与本轮改动无关。前端 **44 文件 230 用例**。`services::wps` 过滤口径 **137**（wps 29 + pull 15 + 09 11 + index 8 + doc guard 7 + wps_w2 21 + credentials 8 + wps_w2_dev 15 + wps_http 4 + wps_p2 19）。**读取预算**：单次逻辑读取最多真实发出 3 次 `dbsheet.list_records`（含会话重建后的重发与超时），修复旧实现「发出 4 次却记 3 次、可再发第 4 次」的偏差；第 4 条成功响应不再被取用。`HttpsP2Transport` 已接线（reqwest 阻塞客户端、`.no_proxy()`、严格证书/主机名校验、不跟随重定向、Bearer 与 `Mcp-Session-Id`），**真实端点/账号主体/服务端只读权限仍未取得**，故 P2 未授权执行、A2 不签；真实副本 C1–C6 未执行，S0/G1 未签。证据：[`docs/验收基线/证据/2026-11-22-P2-只读入口/入口证据.md`](docs/验收基线/证据/2026-11-22-P2-只读入口/入口证据.md)。

> **2026-11-22 W2/S0 本地交付收口（上一轮：结构化反馈 + 回环 HTTP 边界 + 400006/429 + C5 阻断入口）**：`voucher-core` 测试 **497 个**（330 单元 + 167 集成；本轮 `wps_p2` 新增 13 例——P2 只读入口默认关闭、预检零请求、范围派生、TLS/主机名/重定向与重试上限），加壳 3 共 **500**；全量实跑 **507 passed / 0 failed / 0 ignored**（`CENTER_SECRETS_FILE=/tmp/vs-headless-secrets.json RUST_TEST_THREADS=1`；静态 487 ≠ 实跑 494，差在 voucher-api/doctest 目标，**无跳过项**）。前端 **44 文件 230 用例**。`services::wps` 过滤口径 **131**（wps 29 + pull 15 + 09 11 + index 8 + doc guard 7 + wps_w2 21 + credentials 8 + wps_w2_dev 15 + wps_http 4 + wps_p2 13）。W2 批次返回 `authRequired`/`cooldownUntil`：400006 提示重新授权并保留待处理项、429 提示冷却截止时间；`pending`/`unknown` 不自动重发。回环 HTTP 传输仅接受 `127.0.0.1`/`localhost`/`[::1]`，无 TLS/DNS、不跟随重定向；**真实 WPS 端点仍未接线**，真实副本 C1–C6 未执行；S0/G1 未签。桌面 Mock 面板现有 8 个按钮（拉取/正常/超时/缺引用/授权失效 400006/限流 429/C5 阻断/恢复授权），7 个已有走查记录，C5 阻断以进程内入口测试留证（11 表扫描完成、`snapshot_verified=false`、`create=0`、`runs=0/intents=0/scans=11`，正常对照 `create=2`，见 [`docs/验收基线/证据/2026-11-22-C5-入口阻断/`](docs/验收基线/证据/2026-11-22-C5-入口阻断/)）；界面文案 + 临时库行级增量见 [`docs/验收基线/证据/2026-11-22-桌面走查-W2Mock/`](docs/验收基线/证据/2026-11-22-桌面走查-W2Mock/)，两条提示已目视。

> **2026-11-20 S0/W2 凭据链与本地证据（上一轮）**：`voucher-core` 测试 **473 个**（306 单元 + 167 集成；新增 `wps_credentials` 2、`wps::tests` 2、`wps_w2` 3、`wps_pull` 2、`log_retention` 1 等），加壳 3 共 **476**；全量实跑 **481 passed / 0 failed / 0 ignored**（跳过 2 个既有备份测试：`plaintext_options_no_encryption`、`cloud_parts_split_and_compose_roundtrip` 在沙箱内挂起，未计通过；静态 476 ≠ 实跑 481）。前端 **44 文件 230 用例**。`services::wps` 过滤口径 **107**（wps 29 + pull 15 + 09 11 + index 8 + doc guard 7 + wps_w2 21 + credentials 8 + dev 8）。W2 仍仅 Mock/临时库；真实 HTTP/生产写未启；S0 只做本地补证，未签。

> **2026-11-20 W2 桌面 Mock 入口 + S0 补证（启动隔离/凭据门）**：`voucher-core` 测试 **461 个**（294 单元 + 167 集成；本轮新增 12 例：`wps_pull` 2、`wps_w2` 4、`wps_credentials` 6），加壳 3 共 **464**；全量实跑 **471 passed / 0 failed / 0 ignored**（含 voucher-api 4 + doctest 1 + 桌面入口集成 1；静态 464 ≠ 实跑 471）。桌面入口另加 `voucher-api/tests/dev_w2_entry.rs` 1 例、`dev_w2` 启动/守卫 4 例。前端不变 **44 文件 230 用例**。`services::wps` 过滤口径 96（wps 26 + pull 13 + 09 11 + index 8 + doc guard 7 + wps_w2 17 + wps_credentials 6 + wps_w2_dev 8）。W2 桌面入口仅 Mock/临时库，真实 HTTP/生产写未启；S0 只做本地补证，未签。

## 功能特性

- **凭证管理**：编号自动生成（命名规则可配置）、状态流转（草稿/已复核/已导出/已归档）、快照历史、**收支方向**（原「标签」，只用来表达金额正负）
- **图片导入**：拖放/文件选择导入，MD5 自动去重，支持 BMP/JPEG/PNG/WebP，**并支持 PDF**（v0.25 起：多页 PDF 归档为一条附件，记页数，不做 OCR 增强）
- **OCR 识别**：**云端优先、本地兜底**（v0.23 起）——默认走 DeepSeek 视觉 API（`deepseek-flash`，一次调用同时返回全文与日期/对方/金额，准确度基准见 `docs/开发日志.md` 第六十七笔），识别时图片会上传（约 0.003 元/张）；云端不可用（未配 Key / 断网 / 报错）自动回退**本地 Apple Vision**（系统自带、零模型资产、完全离线）；设置页可锁定 `自动 / 云端 / 本地` 三档与云端协议（DeepSeek / 自建 HTTP，兼容旧接口）；识别结果缓存、批量补识别
- **智能记账**：OCR 识别结果结构化抽取（日期/金额/对方账户/商户），凭证表单一键填入
- **批量操作**：批量状态流转、批量编辑（日期/备注/收支方向）、批量导出 PDF
- **待处理驱动**（v0.18 起的主骨架；原称「收件箱驱动」）：首页是**待办流水线**——待识别 → 待核对 → 待打印 → 疑似重复，每项可就地推进；完成的项自动隐藏（不给已完成的事留版面），全部清零时给明确状态
- **全部凭证**（原称「资料库」）：**双行列表**（缩略图 + 摘要 + 金额 / 编号 · 日期 · 状态）+ **右侧编辑器**（选中即看大图与字段，**可就地改全部字段**：日期/摘要/对方/金额/状态/收支方向/备注，另含换图、重跑识别、裁剪、修改历史；双击/回车展开编辑区，⌘⇧E 切换展宽——原独立编辑页已并入此处）；精确筛选（状态 / **收支方向**（下拉：收入·支出·未标）/ 对方 / 金额区间 / 金额未填 / 对方未填 / OCR 状态 / 导出覆盖 / **未被佐证**）与五种排序；跨页选择集与"按筛选全选"；右栏在编辑器下方另有**「相关凭证」**与**「所属事项组」**两块（v0.22 起）
- **台账**（v0.25 起）：把「月度清单 → 建凭证 → 补附件 → 等入账」做成一条流水线。**v0.27 B5 起入口并入数据页的视图 chip（开发中，尚未发版）**（原独立「台账」页退役）：**待补凭证**（有台账号但没图）→ **待入账**（有图、可人工勾「已入账」）→ **导入批次**（每次导入是一批，可回看）。导入向导（选类型 收款 / 付款 / 计提 → 选 CSV → **自动预演** 新建 / 已存在 / 坏行 → 写入）在数据页「导入批次」视图的**「导入台账 CSV」**按钮打开；**批次撤销**仍只有命令层，新 IA 未接界面入口（挂账 #71；撤销只动「未补附件、未导出」的凭证并逐条说明保留原因）；台账号是幂等键，同一笔重复导只命中不重复建。绕过界面也能跑：`crates/voucher-cli` 提供 `import-ledger` 与 `list-pending`（`财务工作流/tools/ledger_to_voucher.py` 走的就是它）
- **凭证关联 / 佐证**（v0.22 起）：有些凭证要另一张凭证来解释——右栏可建立**附件说明**（一张说明凭证解释另一张）与**明细**（一次付款/一笔事项下的多张凭证，用**事项组**承载）两种关系，双向可见、可写说明文本、可解除；列表能筛「**未被佐证**」（既无关联也不在任何组）；新建页可建**无图凭证**（说明 / 备忘 / 原始凭证分割单）。纪律：**关联不带金额、不改任何合计口径**（关联 ≠ 抵消），组的合计只是派生展示值；每个关系建立/解除都写 append-only 审计，删凭证时关联级联清理但**留痕独立存活**
- **任务中心**（v0.21.0 起）：导入 / 关闭前备份 / 生成导出 / 批量识别 / 重建增强这些长任务统一进**内容区左下的全局浮层**，换页不丢、可最小化；有总量画进度条、后端不报进度走不确定态，完成后可一键「打开文件 / 开始核对」（右下角仍留给 toast 结果提示）
- **洞察**：统一时间窗控制器（本月 / 近 3 月 / 近 6 月 / 今年 / 自定义）驱动**月度趋势 + 状态分布 + 月度透视 + 导出覆盖度**；月度透视可按对方/收支方向切换，**每行精确下钻**到「全部凭证」；另有存储占用台账（原图体积走数据库，增强版体积按需计算）
- **图片增强**：扫描件七步增强管线（倾斜矫正→透视矫正→自动裁边→中值去噪→Unsharp 锐化→灰度→自适应二值化，单步失败自动跳过）；增强版用于 OCR 与 PDF 导出，带命中率统计与智能缓存清理
- **搜索**：按编号/摘要/备注/OCR 全文关键词检索
- **导出与打印**：**日报是主线**——表格正文/表头/金额/合计一律 **12pt（小四）**、列宽按 A1（金额**独立预留 40mm**，不再被「对方账户」压到）、摘要超宽折两行、按行高贪心分页（省纸紧凑 / 账本式双模板保留）、图片附录（竖票 3×3 / 横票 2×2）；日报**默认带「相关凭证清单」页**（按关系类型分类小计，页首印"金额不并入合计"）并另存**关联清单 CSV**，单次可关；表格式导出 Excel / CSV 与导出批次历史保留。**年度汇总报表与「单份 PDF」（含卡片风格 / 每行列数 / 预览）均已下线**——打印中心只剩日报一条主线
- **对账**：微信/支付宝账单 CSV 与库内凭证只读对账（同日同金额匹配），差异报告 CSV 导出
- **重复凭证核查**：同日期同金额的疑似重复进入「重复核查」队列，可并排比对（图片 + 字段差异高亮 + 置信度证据）后处置——**标记"不是重复"**（不改动凭证）或**确认重复并删除多余的一份**（二次确认 + 留痕，含被删凭证快照）。已处置的对不再重复提示。注：「重复」在本项目分三义——**内容重复**（同一张图，导入期 MD5 阻断）、**疑似重复**（同日期同金额，本入口）、**编号重复**（编号唯一约束）
- **备份与恢复**：本地 zip 备份（带版本清单，快照 + 内容寻址附件包增量）+ WebDAV 云备份（可选：age 加密，ChaCha20-Poly1305 AEAD 整文件密封）+ 定时/退出前自动备份；恢复走「待恢复文件 + 重启生效」流程，避免运行中替换数据库。**增强版图片属"可重建缓存"、不入备份包**——恢复后界面自动回退原图显示（后端不会下发指向不存在文件的增强路径），需要增强版时可在 设置 → 扫描矫正 一键重建
- **安全**：敏感凭据（WebDAV 密码、云端 OCR API Key）存入系统凭据库（macOS 钥匙串 / Keychain），密钥不明文落盘
- **稳定性**：数据目录文件锁 + 单实例保护，同一目录同一时刻只允许一个实例写入；异常退出后启动健康检查并提供恢复选项

## Center 网页版（v0.26 起；开发中，尚未发版）

同一个 Rust 内核，多了一层**网页服务端**：浏览器就是客户端，桌面版保留为离线增强版。

- **一条命令起服务**：`cargo run -p center-server`（默认 `127.0.0.1:8787`）；首次访问在浏览器里设置访问密码，之后用密码登录（`HttpOnly` 会话 Cookie，30 天）
- **多端**：手机/另一台电脑打开同一个地址即可（经 Tailscale 私网或反向代理），无需安装客户端；桌面版继续用 `npm run tauri dev`
- **上传**：网页里拖放即可（图片/PDF 批量），台账清单 CSV 也从同一个上传口进
- **台账字段**（v0.26）：每张凭证多出「入账要素」——单据类型 / 分类 / 结算账户 / 项目 / 票据类型 / 发票号 / 来源单据号 / 物料；面板实时显示**还缺哪些必填**，并给出按 V5 公式算出的**归档名**
- **按台账改名**：一键把附件改成 `260716-张帅-应付0001-某供应商` 这种台账口径的名字（先落盘后写库，重名自动 `-2` 避让）
- **会计投影**（v0.26）：按月把台账凭证折成借贷分录——收款按日+账户、付款按日+账户、计提按月+分类；导出 **KIS 引入 CSV / 抄单纸 xlsx / V5「凭证分录」JSON**，科目映射可在页面里改
- **三类汇总册**（v0.26 M3）：在「打印与导出」勾几张凭证 → **图片册**（一页一张原图 + 名称 + 信息，末尾清单）/ **发票册**（只收填了票据类型的，字段在上票面在下）/ **PDF 合并**（多份 PDF 原件按顺序并成一份 + 清单）
- **必填闸门**：台账凭证（或已填过入账要素的凭证）没补齐字段不允许复核——复核是"这张能入账"的承诺
- **台账对账**（v0.26 M4）：台账页「对账」页签选一份台账导出 CSV → 逐条比对凭证库，分六类差异：**缺凭证 / 金额不符 / 日期不符 / 对方不符 / 多余凭证 / 编号异常**（可设容差放过尾差），差异表一键导 CSV。只读比对，不改凭证也不改台账；主键是 `ledger_ref`（`cash:`/`doc:` 前缀与裸编号都认）
- **冷备演练**（v0.26 M5）：`bash deploy/drill-coldstandby.sh` —— 备份 → 还原到空目录 → 起第二个实例 → 比对两边凭证条数与金额，全程只用临时目录，不碰真实账本；接管机器上可用 `voucher-cli restore --zip <备份.zip> --target <空目录>`

**部署（用户 2026-11-18 定稿）**：公司那台 Mac 常开做主机（`launchd` 守护 + `tailscale serve` 提供私网 HTTPS），i3 PC 作冷备；**不买云服务器**，成本只有云端 OCR（约 0.003 元/张）。

- 装成常驻服务：`bash deploy/install-macos.sh`（`--no-build` 用已构建二进制、`--uninstall` 卸载保留数据）
- 冷备接管：新机器上 `voucher-cli restore --zip <备份.zip> --target <数据目录>` → 用同一个二进制起服务；接管目标 ≤15 分钟

## 代码审计

- **审计指南**：[`docs/审计指南.md`](docs/审计指南.md)（15 个维度 / 四级严重度 / 闭环三档 L1–L3 / 报告模板）
- **一键自动检查**：`bash scripts/audit.sh`（门禁复用 + 用例数三处口径实测 + 危险模式计数 + 契约守卫存在性 + 文档纪律抽查；`--fast` 跳过门禁，`--strict` 可接 CI）
- **最近一次审计**：[`docs/voucher-studio-audit-2026-09-27.md`](docs/voucher-studio-audit-2026-09-27.md)（P0 0 / P1 6 全部修完 / P2 3 已挂账）

## 文档

- **开发方案**：[`docs/开发方案.md`](docs/开发方案.md)（阶段计划 / 评审门 / 风险登记）
- **UI 设计正本**：[`docs/UI-设计规范-Loon.md`](docs/UI-设计规范-Loon.md)（2026-11-04 起：渐变画布 / 玻璃内容卡 / 令牌 / 无障碍回退）；历史正本 [`docs/UI-设计规范-macOS27.md`](docs/UI-设计规范-macOS27.md)
- **开发日志（唯一过程证据源）**：[`docs/开发日志.md`](docs/开发日志.md)（批次七字段记录 + 文末**挂账表**）
- **术语表（非程序员版）**：[`docs/术语表.md`](docs/术语表.md)（当字典查，每次问到新词就补一条）· 配套 [`docs/学习路线-非程序员版.md`](docs/学习路线-非程序员版.md)
- **方案（v0.22 打印日报与凭证关联）**：[`docs/方案-v2-打印日报与凭证关联（定稿）.md`](docs/方案-v2-打印日报与凭证关联（定稿）.md)（执行契约）· 分析底稿 [`docs/方案-打印日报改进-分析底稿.md`](docs/方案-打印日报改进-分析底稿.md)· 关联详版 [`docs/方案-凭证关联与佐证.md`](docs/方案-凭证关联与佐证.md)· 外部实践 [`docs/调研-凭证关系-外部实践.md`](docs/调研-凭证关系-外部实践.md)
- **真机走查**：[`docs/走查清单.md`](docs/走查清单.md) + [`docs/验收基线/`](docs/验收基线/)（清单1 非 GUI 测试映射 / `清单2-真机验证45项.md` **实际 50 项**（文件名沿旧，2026-09-27 增补 #46–50）/ `清单3-GUI场景32个.md` **实际 36 项**（文件名沿旧，+33 与 U 节 34–36））

## 技术栈

| 层 | 技术 |
|---|---|
| 业务核心 | Rust（`crates/voucher-core`，不依赖 Tauri，可独立测试） |
| 命令层 | `crates/voucher-api`（原桌面壳 `src-tauri` 的调用面，2026-11-25 批一起直接由 HTTP 路由驱动） |
| 网页服务 | `crates/center-server`：hyper 1 + tokio，认证 / RPC / 上传 / 附件 / SPA 托管（单用户密码会话，PBKDF2-SHA256） |
| 本地 OCR | ort 2.0 RC（`=2.0.0-rc.13`；上游暂无 2.x 正式版，故精确 pin，见 `crates/voucher-core/Cargo.toml` 注释）+ RapidOCR PP-OCRv5 模型 |
| 数据库 | SQLite（rusqlite，显式事务 UoW 模式） |
| 前端 | Vue 3 + TypeScript + Vite + Pinia + Vue Router |
| UI | **v0.27 起工作台重构（B1–B5 已落地；开发中，尚未发版——当前发布版本 0.25.0）**：网页端为唯一设计基准，顶部 52px Header + 四个固定页签「工作台 / 数据 / 对账 / 会计投影」，打印导出、设置、备份、重复核查、帮助全部改为弹层；桌面端改用系统原生标题栏，不再为窗口按钮预留内边距；暖色语义令牌（Claude 系强调色 + 中文衬线显示字），正文 15px、输入 16px、字号三档可调；旧侧栏 / 页头 / 底部 tab 已退役。数据页已接真实数据与行内编辑、新建条目强制凭证（B2a/B2b，2026-11-18）；工作台 KPI/图表/待办、对账与五弹层已落地（B3/B4），旧页清场、PWA 壳层与视觉基线已完成（B5）。**自 v0.17.0 起仅支持 macOS**，v0.26 起同一内核也以网页服务形态运行（手机/平板走浏览器）。设计口径见 [`docs/开发方案.md`](docs/开发方案.md) §5.9（B5 落正本；当前取值以 `src/styles/tokens.css` 为准） |

## 环境要求

仅支持 **macOS**（Apple Silicon / arm64）。开发环境：

- Rust 1.75+（stable）+ Xcode Command Line Tools
- Node.js 20+
- **已不需要 OpenCV 与 libclang**（2026-11-25 批二删除扫描增强与本地 Vision，全仓 `Cargo.toml` 已无 `opencv` 依赖）：原「源码编译 OpenCV 4.10 并让 `PKG_CONFIG_PATH` 指向其 `lib/pkgconfig`」与「`libclang` 符号链接」两条前置**一律作废**；Linux 侧 CI 也已去掉 `libopencv-dev`/`clang`/`libclang-dev`。

## 开发

```bash
npm install                  # 安装前端依赖
npm run dev                  # 前端开发服务器（热更新）
cargo run -p center-server   # 后端（另开一个终端；默认 127.0.0.1:8787，托管 dist/ 与 /api/*）
```

常用命令：

```bash
npm run typecheck          # 前端类型检查
npm run format             # 全量排版（Prettier；提交前跑一次）
npm run format:check       # 只检查排版是否合规（门禁用，CI 同款）
npm run test               # 前端单元测试（Vitest）
cargo test --workspace     # 后端测试（2026-11-25 批四实测：35 组 587 例 / 585 passed / 0 failed / 2 ignored；voucher-core 328 单元 + 150 集成，共 478 用例；另 CLI 54、api 33、center-server 22；前端 53 文件 297 例；桌面壳已退役，无「加壳 3 例」）
cargo test --workspace --no-fail-fast -- --include-ignored  # 与 CI 同口径（含 #[ignore] 真跑；单目标失败不中止其余）
cargo clippy --workspace --all-targets  # Lint
cargo fmt --all            # 格式化
```

构建缓存长期会长得很大（682 个依赖 × debug/release/test 三套 profile × 15 个测试目标，`target/` 曾涨到 39 GB）。
定期清理用仓库脚本（默认只预览，`--apply` 才删；只动 `target/`，不碰源码与 `.git`）：

```bash
bash scripts/clean-build.sh                  # 预览体积与将清理的内容
bash scripts/clean-build.sh --apply          # 清 dev 档 + 旧版本发布件（保留 release 依赖缓存）
bash scripts/clean-build.sh --apply --all    # 全量 cargo clean（下次构建全量重编）
bash scripts/clean-build.sh --apply --sweep  # 叠跑 cargo sweep（需 cargo install cargo-sweep）
```

`Cargo.toml` 已对 dev 档减重（`debug = "line-tables-only"` + 第三方依赖 `debug = false`），
`target/debug` 通常只有原来的一半以下。

### 视觉回归（改样式后跑一遍）

改 CSS / 版式后，用它确认没有肉眼没注意到的回归（Playwright + `__TAURI_INTERNALS__` mock，无需真机）：

```bash
npm run dev                          # 先起前端（脚本也会尝试自起 vite:5173）
node scripts/visual/capture.mjs      # 重截 6 个页面 → docs/验收基线/视觉基线/
node scripts/visual/compare.mjs      # 与基线逐像素对比（阈值 0.5%，超了非零退出）
```

基线在 `docs/验收基线/视觉基线/`；每张图对应一个页面（资料库列表/编辑器、洞察、打印中心、设置、帮助）。
**确认要改版式时**才跑 `capture.mjs` 更新基线，并把副本归档到 `docs/验收基线/证据/<日期>-G3-<版本>/`（见该目录 README）。

## 构建

纯 Web：**没有打包环节**（桌面壳 `src-tauri/` 与 `package-macos.sh` 已于 2026-11-25 批一删除，见 `docs/开发方案-Web版.md` §8.1 / §8.4）。

```bash
npm run dev                    # 前端开发服务器（热更新）
cargo run -p center-server     # 后端：默认 127.0.0.1:8787，托管 dist/ 与 /api/*
npm run build                  # 产出 dist/（center-server 的 CENTER_WEB_DIR 指这里）
```

常驻部署（launchd 保活 + `tailscale serve` 终止 TLS）：`bash deploy/install-macos.sh`，细节见 `deploy/README.md`。

**OpenCV 与 Apple Vision 已在批二删除**（扫描增强 C1-6、本地 OCR §8.3），因此**不再需要** OpenCV 4.10、libclang 与 `PKG_CONFIG_PATH`——全仓 `Cargo.toml` 已无 `opencv` 依赖（`grep -rn opencv crates/` = 0）。原「OpenCV dylib 绝对路径 → 收进 Frameworks」那套约束随桌面包一起消失。

### 安装（部署到另一台机器）

远端只需要两样东西：`center-server` 二进制与 `dist/`（`bash deploy/install-macos.sh` 会一并装好并注册 launchd）。**不需要 dmg、不需要代码签名与公证、不需要 `xattr -dr com.apple.quarantine`**——没有 `.app` 可装。

打不开时的自检从「验签 / 查动态库路径」换成：`curl -sS http://127.0.0.1:8787/api/health`（应回 JSON）与 `launchctl list | grep com.center.server`（第二列应为 `0`）。

### 发版（一条命令）

脚本仍是 `scripts/release.sh`，链路已是纯 Web：

```bash
# 前置：先在本版开发日志写条目 + 写 docs/release-notes/<版本>.md（脚本会强制检查）
bash scripts/release.sh 0.22.3            # 预览：只打印步骤，不改任何文件
bash scripts/release.sh 0.22.3 --apply    # 真正发版
```

预检（干净/在 main/已推送/**锁文件一致性** `cargo metadata --locked` + `npm ci --dry-run`/日志与说明就绪）→ 门禁 → 过期产物清理 → 版本号 bump → **构建 `center-server` + `dist/`** → 产物硬校验（`sha256sums`）→ 提交 + tag + `gh release create` + 下载回来复核 + 收尾清理（`--keep-build` 可跳过）。**不再有 `tauri build`、`package-macos.sh`、dmg 与 updater 产物**。

> 2026-10-18 教训（**历史**）：手工发版连续三次漏了 `package-macos.sh`，发布件在别的机器上会 dyld `Library not loaded`。
> 该脚本与整条桌面打包链已于 2026-11-25 批一退役，此条保留作演进记录；现在校验的是 `sha256sums` 与 `dist/` 完整性。

### 自动更新（维护者）

> **随桌面版与 updater 链退役，该机制已不存在**（2026-11-25 批一/二），本节保留作历史记录。

应用内置「设置 → 通用 → 软件更新 → 检查更新」；打包版会读 GitHub Release 的
`latest.json`，比对版本后自动下载、验签、替换并重启。**开发模式（`tauri dev`）不检查更新**。

维护者需要知道的三件事：

原机制要点（**均已失效**，仅存查）：更新私钥 `~/.tauri/*.key` 与 `tauri.conf.json` 的 `plugins.updater.pubkey`、
`bundle.createUpdaterArtifacts=false` + `release.sh` 另打更新包、`latest.json` 随 Release 上传——三者都随桌面版与 updater 链在
2026-11-25 批一/批二退役，仓库里已无对应配置与脚本。

## 目录结构

```
├── crates/voucher-core/   # 业务核心（models / db / services / utils）
├── crates/voucher-api/    # 命令层：96 条命令的唯一实现（桌面与网页共用）
├── crates/center-server/  # 网页服务端（认证 / RPC / 上传 / 附件 / SPA）
├── src-tauri/             # Tauri 壳（commands / platform）
├── src/                   # Vue 3 前端（pages / components / stores）
├── assets/ocr-models/     # 本地 OCR 模型（PP-OCRv5）
├── spikes/ocr-poc/        # G1 Spike B 验证工程（24 张合成凭证，报告见 report.json）
└── docs/开发方案.md        # 开发方案（阶段计划 / 评审门 / 风险登记）
```

## 数据存储

- 桌面版（macOS）：`~/Library/Application Support/VoucherStudio`
- 网页服务端：`CENTER_DATA_DIR` 指定的目录（默认同样是上面的路径）；密钥改用 `config/secrets.json`（0600），不再依赖 Keychain

包含：`voucher.db`（SQLite）、`attachments/`（附件图片）、`backups/`（备份）、`exports/`（导出 PDF）、`models/`（OCR 模型）、`logs/`。

## 许可证

[MIT](LICENSE)

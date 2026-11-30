# 验收基线 · 清单一：非 GUI 测试映射（cargo test ↔ v4.3 断言语义）

> 固化日期：2026-08-20（G2 评审门前，对应开发方案决策 4）。
> v4.3 源机不在本机，本清单按 v4.3 功能域（开发方案 §3 映射表）与新库测试全集逐条对齐；
> migration 类测试（test_migration / test_migrate_ledger）随旧数据路径退役，不迁移。
> 基线（**G1 固化时点**，2026-08-20）：**45 个测试全绿**（lib 18 + core_flow 23 + spike_a_print 4）。**截至 v0.14.0（2026-09-17）实为 212 个**（121 单元 + 91 集成）——见下方修订注记。

> **2026-11-30 P1/P2 审计修复（代码 `49736bb`）**：期间锁、恢复回滚、单实例锁、WebDAV 无附件下载、负数金额格式、流式资产/下载、错误码 5xx、本地日期、skip link、会计合计下沉、上传唯一目录、日志清理。**本批实跑**：`voucher-core` **372 单元 + 344 集成 = 716**；前端 **74 文件 454 用例**；WPS **9 文件 136 例**（未动）。即 `voucher-core` 测试 **716 个**。下一节 P9 的 711 为上一批历史快照，保留不改。
> **2026-11-30 P9 库存核算（分支 `feat/p9-stock-20261130`）**：#117 库存单按子类型编分录（1403 原材料 ↔ 2202 / 成本科目），计提净额 = amount − adj（负额红字互换）；会计模块 17 例。**本批实跑**：Rust 全量（skip 沙箱阻塞的 keyring）全绿；`voucher-core` 静态 **370 单元 + 341 集成 = 711**；前端仍 **74 文件 454 用例**；WPS **9 文件 136 例**（未动）。即 `voucher-core` 测试 **711 个**。上一节（小修清账）原句保留，以本节为准。
> **2026-11-30 小修清账（分支 `fix/small-20261130`）**：#93 金额符号全部放开（documents 表重建摘 CHECK、服务层只做类型校验；收付款/核销仍须正数）；#71 批次行内「撤销本批次」；#57/#80/#88/#92 核证销账；#83 `npm ci` 冷装五门。**本批实跑**：前端 **74 文件 454 用例**全绿；`voucher-core` 静态 **368 单元 + 341 集成 = 709**；WPS **9 文件 136 例**（未动）。即 `voucher-core` 测试 **709 个**。上一节（Batch 4）原句保留，以本节为准。
> **2026-11-30 审计修复 Batch 4（安装器，分支 `fix/audit-2026-11-ops`）**：`install-macos.sh` 加 `--locked`、dist 新鲜度、旧二进制/web/plist 备份、健康失败回滚、P2 保留、`--dry-run`/`--rollback`。**本批实跑**：`bash -n` 通过；dry-run 无落位；前端 **73 文件 452 用例**全绿（新增 deployContract 3 例）；`voucher-core` 未动，仍 **708（368 单元 + 340 集成）**；WPS **136 例**。即 `voucher-core` 测试 **708 个**。**事故与恢复**：首次 dry-run 参数解析缺陷导致误装一次，已 `--rollback` 并核验生产健康与 plist 数据目录恢复；解析改为 while 循环后重测。上一节（UI Batch 3）原句保留，以本节为准。

> **2026-11-30 审计修复 UI Batch 3（工作台图表/时间窗，分支 `fix/audit-2026-11-workbench`）**：工作台增加本月/近 3 月/今年区间，KPI/榜单/导出覆盖度同区间；趋势图 12 个可聚焦点 + tooltip + 金额/张数 + 数据表 + 下钻；DataPage 深链补 `dateFrom/dateTo`。**本批实跑**：前端 **72 文件 449 用例**全绿；`npm run build` 成功；新增 3 例。`voucher-core` 未动，仍 **708（368 单元 + 340 集成）**；WPS **136 例**（未动）。即 `voucher-core` 测试 **708 个**。上一节（UI Batch 2）原句保留，以本节为准。

> **2026-11-30 审计修复 UI Batch 2（数据表 / 焦点 / toast / 语义，分支 `fix/audit-2026-11-ui`）**：数据表 ≤1000px 改卡片 + 表格横向滚动 + 列语义类 + 全宽；Dialog 卸载归还焦点；toast 移到顶栏下方；默认 `date_desc` 显示 ▼/`aria-sort=descending`；品牌统一「凭证中心」；6 组 tablist 补 tabpanel；DataPage 请求序号防串页。**本批实跑**：`npm run typecheck` / `lint` / `format:check` / `test` → 前端 **71 文件 445 用例**全绿；`npm run build` → 成功；新增前端测试 5 文件 13 例。`voucher-core` 未动，仍 **708（368 单元 + 340 集成）**；WPS **9 文件 136 例**（未动）。即 `voucher-core` 测试 **708 个**。上一节（P0-B）原句保留，以本节为准。

> **2026-11-30 审计修复 P0-B（资源白名单 / 安全头 / 凭据 / 恢复上限，分支 `fix/audit-2026-11`）**：`/api/asset`、`/api/download` 加 `DataScope`；所有响应加 nosniff / Referrer-Policy / X-Frame-Options / Permissions-Policy，HTML 加 CSP、上传 HTML/SVG 加 sandbox；`webdav.passwordSet` 改为 `SecretStore` 实读纠正；`session_user` 5 分钟窗口才写；恢复解压加单条/总量/条目数上限。**本批实跑**：`cargo test -p center-server` → **31 passed / 0 failed**；`cargo test -p voucher-core --lib entry_limit` → 1 passed；`cargo test -p voucher-api webdav_password_set_reflects_active_secret_store` → 1 passed；`cargo fmt --all --check` → 0；`cargo clippy --workspace --all-targets -- -D warnings` → 0；前端 **66 文件 432 用例**全绿（`npm run test`）。`voucher-core` 静态 **368 单元 + 340 集成 = 708**；WPS **9 文件 136 例**（23/47/10/5/15/8/11/7/10，未动）。即 `voucher-core` 测试 **708 个**。上一节（P0-A）原句保留，以本节为准。

> **2026-11-30 审计修复 P0-A（数据完整性 / 期间 / CSV，分支 `fix/audit-2026-11`）**：`post_period` 收进 `with_tx`；会计域统一 `validate_period` 并在 `exports.join(period)` 前拦截；三处 CSV 改用 `utils::csv` 的 RFC4180 + 公式注入防护；PBKDF2 120k → 600k 且旧哈希登录后透明升级。**本批实跑**：`cargo test -p voucher-core --lib` → **367 passed / 0 failed**；`cargo test -p center-server` → **28 passed / 0 failed**；`cargo test -p voucher-core --tests -- --skip ocr_ --skip perf_bench` → **35 个测试二进制的非 OCR 集成用例全绿**（OCR 流因本机 mock 冷启动过慢另行复跑）；`cargo fmt --all --check` → 0；`cargo clippy --workspace --all-targets -- -D warnings` → 0。`voucher-core` 静态 **367 单元 + 340 集成 = 707**；前端 **66 文件 432 用例**（本批零前端改动）；WPS **9 文件 136 例**（23/47/10/5/15/8/11/7/10，未动）。即 `voucher-core` 测试 **707 个**。上一节（t126）原句保留，以本节为准。

> **2026-11-29 P7a 计数统一（t117，基线 `ec34b26`，工作树干净）**：P7 月册四段（骨架 `04b7e73` / 附件压缩 `968bc7b` / 命令层 `009dfd0` / 界面段）与 `5123fc0`（t114 体积估算改纯函数）、`acc32a7`（t112 OCR 用例去冷启动假红）、`6fe8ee4`（t118 明细表金额列 18→26mm）之后的一次统一。**本批实跑**：非 CI `cargo test --workspace --no-fail-fast` → **57 段 882 passed / 0 failed / 2 ignored**；CI 口径（`env -u CENTER_SECRETS_FILE … -- --include-ignored`）→ **57 段 884 passed / 0 failed / 0 ignored**；`voucher-core` 静态 **352 单元 + 340 集成 = 692**，与 `cargo test -p voucher-core` 的 690 passed + 2 ignored 互证；前端 **66 文件 432 用例**（`npm run test` 全 passed）；WPS **9 文件 136 例**（23/47/10/5/15/8/11/7/10，未动）。即 `voucher-core` 测试 **692 个**。上一节（t109/t111）原句保留，以本节为准。

> **2026-11-28 P7a-③ 月册命令层（t111，代码 `009dfd0`）**：`crates/voucher-api/src/album.rs` 新增 `album_plan` / `album_build` 两条命令（dispatch P7 段），入参 `{month, sections?, attachmentPerPage?, imageQuality?, fileName?}` 与服务层 `AlbumSpec` 同形（camelCase），**零计算**：页数、四段页区间、两档小计、凭证/附件数、体积估算、耗时全部原样透传，本层只解包、映射错误码、校验月份字面形状。`album_build` 只往导出目录写一个 PDF（缺省 `album-<month>.pdf`），回 `{path,totalPages,bytes,elapsedMs}`；库零写入、不记批次。新增 `crates/voucher-api/tests/p7_commands.rs` **5 例**：与服务层输出逐字段一致、build 产物存在且字节与磁盘一致、关附件段页数变小、坏月份与 `attachmentPerPage` 非 4/9 → `invalid_args`（非 serde 原文）、`original` 体积 > `shrink`（同一张 1700×40 PNG 对照，手搓 stored-deflate，不引新依赖）。用例口径（**本批实跑**）：`cargo test -p voucher-api` → **14 个目标 107 passed / 0 failed**；`cargo fmt --all --check` → 0；`cargo clippy --workspace --all-targets -- -D warnings` → 0；voucher-core 测试 **688 个（348 单元 + 339 集成）**（本批零改 `crates/voucher-core/`，其中 4 例为 P7a-② `968bc7b` 所加，本轮把三处停在 683 的漂移一次对齐）；前端 **65 文件 423 用例**；WPS 侧 **9 文件 136 例**（23/47/10/5/15/8/11/7/10，本批未动；本行即 `scripts/guards.sh` 逐文件对账的口径行）。`SCHEMA_VERSION` 仍 **4**。

> **2026-11-28 P7a-① 月册骨架（t109，代码 `04b7e73`）**：新增 `crates/voucher-core/src/services/album.rs`——`album_plan`（只算页数与「按业务类型 / 按往来对象」两档小计，不产 PDF、不读图片文件）与 `album_build`（封面 / 月汇总表 / 凭证明细表 / 附件页四段产册；A4 单面、两孔装订左边距 18mm、页脚统一「<月> 第 N / 共 M 页」，M 由同一套排版规则先算定、写完校验页数自洽）。明细沿用日报行高口径（首页 24 行、后续 28 行，摘要折两行 12mm，按实际行高贪心分页）；附件 `ceil(附件数 / 4|9)`；空月份只出封面；四段可分别关闭；月份与每页张数有校验。内存上附件一次只解码一张，`AlbumObserver` 可测并发，368 张用例断言峰值 == 1。`SCHEMA_VERSION` 仍 4、未改 `db/schema.rs` 与 `pdf.rs`（日报 10mm 边距不动）、无新依赖。用例口径（**本批实跑**）：`crates/voucher-core/tests/album.rs` **9 例**；`voucher-core` 测试 **683 个（348 单元 + 335 集成）**；`cargo test --workspace --no-fail-fast` → **58 段 868 passed / 0 failed / 2 ignored**（/tmp/t109-ws.log，exit 0）；CI 口径 `env -u CENTER_SECRETS_FILE … -- --include-ignored` → **58 段 870 passed / 0 failed / 0 ignored**（/tmp/t109-ci.log，exit 0）；静态 `voucher-core` **683 个**（348 单元 + 335 集成）；前端 **65 文件 423 用例**（本批零前端改动）；WPS 侧 **9 文件 136 例**（未动）。`cargo fmt --all --check` → 0；`cargo clippy -p voucher-core --all-targets -- -D warnings` → 0；`bash scripts/audit.sh --fast` → **FAIL 0 ｜ WARN 6**；`bash scripts/guards.sh --selftest` → **exit 0**。

> **2026-11-28 P6 计数增量收口（t105，HEAD `fc38cca`）**：t104 两笔（`0a24015` 台账号可显式清空 + `fc38cca` keyring 用例改用进程唯一账号）改了行为与用例，t102 落的三处数字（673 / 857·859 / 65 文件 423）随即过期（audit FAIL 3）。**两处变动都属「少了就说不清」的缺口**：①`0a24015` 让 `documents.ledger_no` / `payments.ledger_seq` 能真正清空（此前 `None` 与 `""` 在窄入口里都被当「不改」，人工回填错了台账号只能删行重建），新增集成用例覆盖「清空—再认领—唯一索引仍生效」；②`fc38cca` 把 keyring 用例的账号名改成进程唯一（同一台机上多人并跑时，同名项直接撞 `-25299` 假红），属加固而非新增语义。本轮按**当前 HEAD 实跑值**统一（不抄任何人的汇报）：`cargo test --workspace --no-fail-fast` → **57 段 859 passed / 0 failed / 2 ignored**（/tmp/t105-nonci.log，exit 0）；`env -u CENTER_SECRETS_FILE cargo test --workspace --no-fail-fast -- --include-ignored` → **57 段 861 passed / 0 failed / 0 ignored**（/tmp/t105-ci.log，exit 0）；`cargo test -p voucher-core` → **672 passed / 0 failed / 2 ignored**（35 条 result：lib + 34 个集成测试二进制），与静态 `#[test]` 的 **348 单元 + 326 集成 = 674** 互证（672+2=674，口径自洽），即 voucher-core 测试 **674 个**（348 单元 + 326 集成）；`npm run test` → 前端 **65 文件 423 用例**（423 passed / 0 failed，本批零前端改动，vitest 实测）；WPS 侧 **9 文件 136 例**（23/47/10/5/15/8/11/7/10，本批未动；本行即 `scripts/guards.sh` 逐文件对账的口径行）。`scripts/guards.sh` 自 #108 起无硬编码计数，核对后**未改动脚本**；`bash scripts/audit.sh --fast` → **FAIL 0 ｜ WARN 6**、`bash scripts/guards.sh --selftest` → **exit 0**。

> **2026-11-28 P6 计数收口（t102，HEAD `b49b7fe`）**：P6 五段（对账「钥匙」两列 t95 `8c769e2` → 四色对账服务 → 两条命令 `recon_compare` `65ea752` / `recon_claim` `053f3a3`（含 `dryRun` 预演、零写入）→ 认领服务 `1b15383` → 对账页界面 `d02c988` 与文案收口 `b49b7fe`）都动了 `crates/` 与 `src/`，但没人同步计数行，三处数字停在 654 / 54 段 828·830 / 64 文件 414，`audit.sh --fast` 因此变成 **FAIL 4**。本单按**当前 HEAD 实跑值**统一（不抄任何人的汇报）：`cargo test --workspace --no-fail-fast` → **57 段 857 passed / 0 failed / 2 ignored**（/tmp/t102-nonci.log，exit 0）；`env -u CENTER_SECRETS_FILE cargo test --workspace --no-fail-fast -- --include-ignored` → **57 段 859 passed / 0 failed / 0 ignored**（/tmp/t102-ci.log，exit 0）；`cargo test -p voucher-core` → **671 passed / 0 failed / 2 ignored**（35 条 result：lib + 34 个集成测试二进制），与静态 `#[test]` 的 **348 单元 + 325 集成 = 673** 互证（671+2=673，口径自洽），即 voucher-core 测试 **673 个**（348 单元 + 325 集成）；`npm run test` → 前端 **65 文件 423 用例**（423 passed / 0 failed，vitest 实测）；WPS 侧 **9 文件 136 例**（23/47/10/5/15/8/11/7/10，本批未动；本行即 `scripts/guards.sh` 逐文件对账的口径行）。`scripts/guards.sh` 自 #108 起无硬编码计数，核对后**未改动脚本**；`bash scripts/audit.sh --fast` → **FAIL 0 ｜ WARN 6**、`bash scripts/guards.sh --selftest` → **exit 0**。（**经 t105 统一**：HEAD `fc38cca` 实测 voucher-core **674**（348 单元 + 326 集成）、非 CI **57 段 859**、CI **861**、前端 **65 文件 423 用例**，本段 673 / 857·859 / 65 文件 423 为历史快照，以顶部 t105 节为准。）

> **2026-11-28 P6 地基：对账「钥匙」两列（t95，代码 `8c769e2`）**：用户拍板甲案——软件侧各存一列台账编号（`documents.ledger_no` = 台账「3 单据」单据号、`payments.ledger_seq` = 「4 资金流水」流水序号），粘贴后人工回填一次，此后精确对账。两列用 `has_column` + `ALTER TABLE ADD COLUMN` 幂等补在末尾，唯一性用**部分唯一索引**（`WHERE ... IS NOT NULL`，空值不占号）；索引不写进建表批次（老库列还没补会报 `no such column`），统一由 `apply_ledger_keys` 在建表之后补列再建索引；8 值老库重建（`rebuild_documents_biz_type_check`）按 `has_column` 决定是否带上 `ledger_no`，避免已回填的台账号在重建时丢失。服务层 `None` = 不改、`Some("")` = 清空，窄入口 `update_ledger_no` / `update_ledger_seq` 只写一列 + 时间戳，唯一冲突翻人话（「台账单据号 X 已被另一张单据认领（单据 Y）」）。`SCHEMA_VERSION` 仍 4。用例口径（**本批实跑**）：`crates/voucher-core/tests/p6_ledger_keys.rs` 6 例；`cargo test -p voucher-core` → **652 passed / 0 failed**；`cargo test --workspace --no-fail-fast` → **54 段 828 passed / 0 failed / 2 ignored**（/tmp/t95-nonci.log）；CI 口径 `-- --include-ignored` → **54 段 830 passed / 0 failed / 0 ignored**（/tmp/t95-ci.log）；静态 **voucher-core 654 = 348 单元 + 306 集成**，即 voucher-core 测试 **654 个**（348 单元 + 306 集成）；前端 **64 文件 414 用例**（本批零前端改动，vitest 实测）；WPS 九文件仍 **136 例**（23/47/10/5/15/8/11/7/10，未动）。`cargo fmt --all --check` → 0；`cargo clippy -p voucher-core --all-targets -- -D warnings` → 0；`bash scripts/audit.sh --fast` → **FAIL 0 ｜ WARN 6**。（**经 t102 统一**：HEAD `b49b7fe` 实测 voucher-core 测试 **673 个**（348 单元 + 325 集成）、非 CI **57 段 857**、CI **859**、前端 **65 文件 423 用例**，本段 654 / 828·830 / 64 文件 414 为历史快照，以顶部 t102 节为准。）

> **2026-11-27 P5 终局计数统一（t91，HEAD `1a0b2f8`（实测于其前一提交 `37f603d`，`1a0b2f8` 仅文档））**：P5 四批（t81 21 分类、t79 粘贴模板、`paste_render` 的 `filter` 入参、前端接线）之后计数又分叉；用户此前要求**冻结**计数到 P5 收尾，故三处停在 P5-c 的 632 / 52 段 796·798 / 61 文件 393。本单解冻后按**当前 HEAD 实跑值**统一：`cargo test --workspace --no-fail-fast` → **53 段 822 passed / 0 failed / 2 ignored**（/tmp/t91-nonci.log）；`env -u CENTER_SECRETS_FILE … -- --include-ignored` → **53 段 824 passed / 0 failed / 0 ignored**（/tmp/t91-ci.log）；`cargo test -p voucher-core` → **646 passed / 2 ignored**，与静态 `#[test]` 的 **348 单元 + 300 集成 = 648** 互证 → voucher-core 测试 **648 个**；`npm run test` → 前端 **64 文件 414 用例**（414 passed / 0 failed）；WPS 侧 **9 文件 136 例**（23/47/10/5/15/8/11/7/10，本批未动；本行即 `scripts/guards.sh` 解析的口径行附近，未改数字）。`scripts/guards.sh` 自 #108 起无硬编码计数，本次核对后**未改动脚本**；`bash scripts/audit.sh --fast` → **FAIL 0 ｜ WARN 6**、`guards.sh --selftest` → **exit 0**。

> **2026-11-27 P5-c 业务类型 21 分类（t81）**：`documents.biz_type` CHECK 重建为七角色 21 值，旧值一次性改名（工程款→工商业安装款、施工→施工外包、业务→业务费、运输→运费），`v_biz_type_role` 21 行、`v_project_pl` 增 `investment_cents`、`v_station_cash.payback_bp` 改为现金回流÷投资额。新增 `crates/voucher-core/tests/biz_type_vocab.rs` **6 例**（21 值逐个可写、非法值被 CHECK 拒、旧库迁移改名且不丢行/二次 init 不重建、角色分布 3/6/1/8/1/1/1、投资与期间费用不进成本与毛利、回本率与投资额为 0 时 NULL）；`crates/voucher-api/tests` 两个文件里的旧类型字面量与 8 值白名单断言随改名更新。用例口径（**本批实跑**）：workspace **52 段 796 passed / 0 failed / 2 ignored**、CI 口径 **52 段 798 / 0 / 0**；voucher-core 测试 **632 个**（348 单元 + 284 集成）；前端仍 **61 文件 393 用例**；WPS 侧 9 文件口径未变（**经 t91 终局统一**：HEAD `1a0b2f8`（实测于其前一提交 `37f603d`，`1a0b2f8` 仅文档） 实测 voucher-core **648**（348 单元 + 300 集成）、非 CI **53 段 822**、CI **824**、前端 **64 文件 414 用例**，以顶部 t91 节为准。）

> **2026-11-27 P5-b 台账粘贴模板骨架（t79，代码 `61a9d01`）**：新增 `crates/voucher-core/tests/paste_render.rs` **8 例**（`paste.rs` 另带 4 条 `#[cfg(test)]` 单元）——T1「3 单据」17 列且首列日期、T2「4 资金流水」8 列且首列原单号、分→元两位小数、坏行（金额 0 / `2026-02-30` / 专票发票号非 20 位 / 调整额无原因）进 `problems` 并整批拒导、空库空表、TSV 无表头、分类直传不臆造。列序只认 2026-11-24 实测结构，旧 22 列口径作废。用例口径（**HEAD `31f99ad` 实跑**）：workspace **51 段 788 passed / 0 failed / 2 ignored**、CI 口径 **51 段 790 passed / 0 failed / 0 ignored**；voucher-core 测试 **624 个**（348 单元 + 276 集成）；前端仍 **61 文件 393 用例**；WPS 侧 9 文件口径未变（本批未动）。`cargo fmt --all --check` / `clippy --workspace --all-targets -- -D warnings` / guards 四门 / `audit.sh --fast` 均 0。

> **2026-11-27 P4-m 计数第三次收口（t73，HEAD `5a95c12`）**：P4 收尾后 `crates/` 又落了四个缺陷修复（F1 项目部分更新清零「有储能」`fe4e7e7`、F2「期间已锁」并进封账提示 `4d3b29d`、F3 测试临时目录并行撞库 `f289bd1`、F4 本机桩服假超时 `20fff78`），三处计数仍停在 t66 的 607 / 769·771 / 61 文件 392，`audit.sh --fast` 因此从 WARN 6 升到 10（多出的 4 条全是这处漂移）。本单按**当前 HEAD 实跑值**统一（不抄任何人的汇报）：`cargo test --workspace --no-fail-fast` → **50 段 771 passed / 0 failed / 2 ignored**（/tmp/t73-nonci.log）；同条加 `-- --include-ignored` → **50 段 773 passed / 0 failed / 0 ignored**（/tmp/t73-ci.log）；`cargo test -p voucher-core --lib` → **344 passed**、`--tests` → **606 passed / 2 ignored**（606+2=608，与静态 `#[test]` 的 344 + 264 互证），voucher-core 测试 **608 个**（344 单元 + 264 集成）；`npm run test` → 前端 **61 文件 393 用例**（393 passed / 0 failed）；WPS 九文件静态仍 **136 例**（23/47/10/5/15/8/11/7/10，本批未动、口径行不改）。本单零代码改动，`cargo fmt --all --check` 与 `clippy --workspace --all-targets -- -D warnings` 未引入新差异；guards 四门 exit 0、`bash scripts/audit.sh --fast` → FAIL 0 ｜ WARN 6。同批销账 #99（F4：桩服 accept 线程不再因瞬时错误退出 + 测试客户端预算 60s，断言零放宽）。
> **2026-11-27 P4 计数收口（t66，HEAD `6150375`）**：t59–t65 六批（t59 OCR 三类、t60 九项入口、t61 空码兜底、t62 `warnings` 回传、t63 收窄到「OCR 真填过日期」、t64/t65 界面显示与去重）都动了 `crates/` 与 `src/`，但没人同步计数行，导致三处数字停在 t56 的 583/745/747。本单按**当前 HEAD 实跑值**统一（不抄任何人的汇报）：`cargo test --workspace --no-fail-fast` → **50 段 769 passed / 0 failed / 2 ignored**（/tmp/t66-nonci.log）；同条加 `-- --include-ignored` → **50 段 771 passed / 0 failed / 0 ignored**（/tmp/t66-ci.log）；`cargo test -p voucher-core --lib` → **344 passed**、`--tests` → **605 passed / 2 ignored**，voucher-core 测试 **607 个**（静态 `#[test]`：344 单元 + 263 集成，`grep -rhoE '#\[test\]' crates/voucher-core/src|tests`）；`npm run test` → 前端 **61 文件 392 用例**（392 passed / 0 failed）；WPS 九文件静态仍 **136 例**（23/47/10/5/15/8/11/7/10，本批未动、口径行不改）。`cargo fmt --all --check` 与 `cargo clippy --workspace --all-targets -- -D warnings` 本批零代码改动故未引入新差异；guards 四门 exit 0、`bash scripts/audit.sh --fast` → FAIL 0。（**经 t73 统一**：HEAD `5a95c12` 实测 voucher-core **608**（344 单元 + 264 集成）、非 CI **50 段 771**、CI **773**、前端 **61 文件 393 用例**，以顶部 t73 节为准。）
> **2026-11-27 P4-b 调整额窄入口接前端 + 主数据改单封装（t57）**：核销台保存调整额改调 `document_update_adj`（只用 `id` / `adjCents` / `adjReason` 三个键），`docInputFromRecord()` 23 字段手抄清单删除（`grep -rn "docInputFromRecord" src/` 0 命中）；`src/api/client.ts` 补 `projectMasterUpdate` 封装与 `ProjectUpdateInput`，`ProjectMaster`/`ProjectMasterInput` 补齐九列（投资比例是百分比 0–100，别与 `shareRatio` 的 0–1 混），invoke 契约用例回绿（不加白名单豁免）。`settlementDesk.test.ts` 25 → **26 例**（两条都锁载荷恰为三个键）。口径（**2026-11-27 本机实跑**）：`npm run typecheck` / `lint` / `format:check` 全 0；前端 **59 文件 378 用例**（基 377，本单 +1 净增）；`npm run build` ✓1.38s；`bash scripts/guards.sh web` 末行「OK：Web 四门 + 文档防回潮全部通过」；`cargo test --workspace --no-fail-fast` exit 0（47 二进制 + 2 Doc-tests = 49 条 result，**745 passed / 0 failed / 2 ignored**，/tmp/t57-rust2.log；首跑曾有一例 `p2_https_hostname_mismatch_stops_before_http_request` 报 `P2_E_TIMEOUT`＝挂账 #99 的脆弱用例，单独重跑即 ok，与本单无关）；Rust 本批零改动，**voucher-core 仍 583 个**（342 单元 + 241 集成）；WPS 侧 **9 文件 136 例**（23/47/10/5/15/8/11/7/10，未动；本行即 `scripts/guards.sh` 解析的口径行）。真机三步（临时库 + 端口 8793）与命令原文见 `docs/验收基线/证据/2026-11-27-P4调整额窄入口/`。

> **2026-11-26 P4-1 主数据九列扩展（t56，代码 `56900ab`）**：`projects` 幂等追加九列（`contract_no` / `payment_terms` / `invest_ratio` / `grid_date` / `salesperson` / `build_team` / `archive_contract` / `archive_acceptance` / `archive_invoice`），`SCHEMA_VERSION` 仍 4；服务层带出九字段并新增 `projects::update_project`（`ProjectInput` 侧 `Option`：`None` 保留 / `Some("")` 清空），命令层新增 `project_master_update`。四条口径按用户拍板：投资比例百分比 0–100（独资默认 100）、付款条件自由文本不解析、归档三件套三个 0/1 标记、并网日期非空必须 `YYYY-MM-DD`（先查 4-2-2 零填充字面形状再验真日历）。新增 `crates/voucher-core/tests/projects_p4.rs` **8 例**（种子默认值与编码、迁移幂等且版本仍 4、删列模拟老库后逐列补回、九列往返、比例端点与越界、日期五种非法形态、归档只收 0/1、更新「不传即保留／显式空串才清空」）与 `p1_commands.rs` **+2 例**（列表九字段默认值、建改往返与非法入参）。用例口径（**HEAD `9c817b0` 实跑**）：workspace 非 CI **49 段 745 passed / 0 failed / 2 ignored**（/tmp/t56-ws2.log）、CI 口径 **49 段 747 passed / 0 failed / 0 ignored**（/tmp/t56-ws-ci.log）；voucher-core 测试 **583 个**（342 单元 + 241 集成，本批 +8）；前端 **59 文件 377 用例**（本批零前端改动）；WPS 侧 **9 文件 136 例**（23/47/10/5/15/8/11/7/10，未动；本行即 `scripts/guards.sh` 解析的口径行）。**注**：提交时 `audit.sh --fast` 实测前端报 **378 例**，多出的 1 例来自他人未提交的 `settlementDesk.test.ts` 改动（#105 前端改调窄入口），提交方需把前端数一并 377→378；本行写 377 是 HEAD 已提交口径。
> **2026-11-26 P4-a 调整额窄入口与计数对齐（t54，HEAD `f1de607`）**：新增 `documents::update_adj` 与命令 `document_update_adj`（只写 `adj_cents`/`adj_reason`/`updated_at`），审计抽成 `audit_adj_change` 供 `update` 与窄入口共用；`document_update` 整体替换语义保留。新增 `crates/voucher-core/tests/documents_adj_only.rs` **5 例**（逐列不变、原因必填零写入、已核销下限报数、审计新旧值与原因、同值不重复记）与 `p1_commands.rs` **+1 例**（三参数即成功／`unknown_command` 兜底）。**#105 关闭**（前端改调窄入口另派）。用例口径（**2026-11-26 最终 HEAD `efa1a27` 实跑**；`f1de607` 之后紧跟 `907a4c9`（#107）加了 +2 单元 +1 集成与 WPS +2 例，故按最终 HEAD 复核）：workspace 非 CI **48 段 735 passed / 0 failed / 2 ignored**、CI 口径 **737 passed / 0 failed / 0 ignored**；voucher-core 测试 **575 个**（342 单元 + 233 集成；`f1de607` 上为 572 = 340 + 232）；前端仍 **59 文件 377 用例**；WPS 侧 **9 文件 136 例**（23/47/10/5/15/8/11/7/10，`wps_p2.rs` 45→47 随 `907a4c9`；本行即 `scripts/guards.sh` 解析的口径行）。（**经 t56 覆盖**：HEAD `9c817b0` 实测 583 个、49 段 745/747，以本节为准；本段 575/735/737 为历史快照。）
> **2026-11-26 P3-12 计数终局统一（t50，HEAD `ea167ee`）**：t45（`8d5df38`）、t46、t48（`72a2260`）三批各自写过计数，互相打脸（718/720、720/722、…）。按用户要求做一次**终局统一**：以下数字为最终 HEAD 实跑值，**此前的计数注记一律视为历史快照，以本节为准**（历史句子保留不删）。实跑：`cargo test --workspace --no-fail-fast` → **46 段 726 passed / 0 failed / 2 ignored**（/tmp/t50-nonci.log）；`env -u CENTER_SECRETS_FILE cargo test --workspace --no-fail-fast -- --include-ignored` → **46 段 728 passed / 0 failed / 0 ignored**（/tmp/t50-ci.log）；`cargo test -p voucher-core --lib` → **340 passed**，`--tests` → **565 passed / 2 ignored**（静态 **340 + 227 = 567**，新增例在 `voucher-api`，core 数不变）；`npm run test` → 前端 **59 文件 377 用例**（377 passed / 0 failed；`ceb5e11` 的 +3 例已提交，HEAD 实测）；WPS 九文件静态 **134 例**（23/45/10/5/15/8/11/7/10，未动）。WPS 九文件口径行 `9 文件 134 例（23/45/10/5/15/8/11/7/10）` 未动（`scripts/guards.sh` 只从本文件解析，脚本内无硬编码，本次核对**无改动**）。
> **2026-11-26 P3-7 主数据下发份额比例（t45，`8d5df38`）**：`crates/voucher-core/src/services/projects.rs` 的 `Project` 增 `share_ratio: f64`，`SELECT_COLUMNS` 末尾取 `COALESCE(share_ratio, 0)`，`row_to_project` 按索引 22 取；列表与详情共用同一 SQL（`project_master_list` 与建单回读口径一致）。命令层零改动——`#[serde(rename_all = "camelCase")]` 使 `to_value` 直接出 `shareRatio`（f64，默认 0）。**只读带出，不校验、不改默认值**。新增命令层两例（`p1_commands.rs` 6→8）：0.5→0.5 与 0.35→0.35、默认→数字 0 且断言列 `NOT NULL DEFAULT 0`。口径（**2026-11-26 实跑，含本批 +2 例**）：非 CI **46 段 720 passed / 0 failed / 2 ignored**、CI 口径 **722 passed / 0 failed / 0 ignored**；**voucher-core 仍 567**（340 单元 + 227 集成，新增两例在 `voucher-api`）。**上上段 P3-6/P3-8 注记里的 718/720 是 `8d5df38` 之前的快照，以本段为准。**（经 t50 终局统一：非 CI 726 / CI 728、前端 59 文件 377，以顶部「P3-12 计数终局统一」节为准；本段 720/722 亦为历史快照。）
> **2026-11-26 P3-6 / P3-8 电表页与分成比例前置显示（t44 `4ecbfda` + t46）**：电表页把表清单、按月录读数与自动开单提示接到 P3 命令；t46 补「保存前显示分成比例」——`ProjectMaster` 增 `shareRatio`，页面按选中表的 `projectCode` 从 `project_master_list` 取电站资料拼出「电价 X / 倍率 N / 分成 R」，R=0 时写「该电站未设分成比例（保存后按 0 计）」而不是 `0.00%`；三字段只读约束不变、提交载荷不带 `price`/`ratio`/`shareRatio`。新增 `meterPage` 2 例（50% 显示 / 未设置文案）。用例口径（**2026-11-26 实跑**）：前端 **59 文件 374 用例**；Rust 本批零改动，干净 HEAD `0ad802e` 实测非 CI 46 段 **718 passed / 0 failed / 2 ignored**、CI 口径 **720 passed / 0 failed / 0 ignored**；voucher-core 测试 **567 个**（340 单元 + 227 集成）；（经 t50 终局统一：非 CI 726 / CI 728、前端 59 文件 377，以顶部「P3-12 计数终局统一」节为准；本段 718/720 与 374 均为历史快照。）WPS 侧仍 **9 文件 134 例**（23/45/10/5/15/8/11/7/10，口径见 `scripts/guards.sh`）。
> **2026-11-26 P3-4 读数下推与电表统计（t42，`e789431`，还 #111 服务层半边）**：`ReadingFilter` 增 `project_code` / `period_from` / `period_to` 并在 SQL 下推（电站子查询、期间 `period >= from AND period < 次月`），不再内存过滤；`METER_READING_MAX_ROWS = 2000` 超限报错并提示缩小范围（默认 limit 改为取满上限）；新增 `list_meters_with_stats` 一条 LEFT JOIN 出 `readingCount` / `lastPeriod`。新增 `crates/voucher-core/tests/meter_flow.rs` 4 例（520 条跨两表早区间反向断言、电站互不串、统计与 COUNT/MAX 一致、超限文案）。用例口径（**2026-11-26 实跑**）：`meter_flow` 16 passed、`--lib meters` 2 passed、workspace 714 passed / 2 ignored、CI 716 passed / 0 ignored；voucher-core 测试 **567 个**（340 单元 + 227 集成）。
> **2026-11-26 P3-2 电表服务层（t40，`81687b6`）**：新增 `services/meters.rs`——电表与读数的增改查、录读数**自动开电费应收单**（`receivable` + `电费`，往来对象必须手选、缺则零写入）、电价/倍率/分成比例**三份录入时快照**、未核销删读数**连单同事务删**（已核销拒删、已核销只能改备注）。三公式只在 `v_meter_period` 算，服务层只查视图；`aggregate::meter_period` 去掉 `NotImplemented` 改查视图，期间窗口按 `YYYY-MM` 左闭右开。新增 `crates/voucher-core/tests/meter_flow.rs` **12 例** + `meters.rs` 内 **2 例**（账期校验、月末取日）。用例口径（**2026-11-26 实跑**）：`meter_flow` 12 passed、`--lib meters` 2 passed、workspace 699 passed / 2 ignored、CI 701 passed / 0 ignored；voucher-core 测试 **563 个**（340 单元 + 223 集成）。
> **2026-11-26 P3-1 电表表层（t39，`e26e93c`）**：`db/schema.rs` 新增 `SCHEMA_METER`——`meters` / `meter_readings` 两表 + `v_meter_period` 视图（11 列，列名与列序照 P3 规格），`projects` 走 `has_column` 加 `share_ratio`（存量 63 行默认 0）。读数存**电价/倍率/分成比例三份快照**，电量、电费、分成金额**派生不落列**（视图现算，`ROUND(...*100)` 落到分）。`SCHEMA_VERSION` 仍 4；新增 `crates/voucher-core/tests/meter_schema.rs` **6 例**（列名列序、金额手算、四舍五入、两处唯一约束、重跑 init 不清库）；`p2_views.rs` 的「不得建 meters/v_meter_period」断言随口径前移改为「建成且依赖先于视图」。用例口径（**2026-11-26 实跑**）：`meter_schema` 6 passed、`p2_views` 7 passed、workspace 685 passed / 2 ignored、CI 687 passed / 0 ignored；voucher-core 测试 **549 个**（338 单元 + 211 集成）。
> **2026-11-26 核销台改为按凭证取行（t36，修 #110 同类残留）**：`SettlementDesk.load()` 不再 `documentList({limit:500})` + `paymentList({limit:500})` 整表后本地 `find`，改为 `{ voucherId }` 过滤直接取本凭证那张单据与那笔款（候选池用 `onlyOpen` 且不传 limit）；`PaymentFilter` 补 `voucherId`。同一根因的第三处静默上限一并清掉（`src/pages/AccountingViewsPage.vue` 三条聚合调用去掉 `limit: 500`），`grep -rn 'limit: 500' src/` **0 命中**。用例 `settlementDesk.test.ts` 22 → **25 例**（>500 张仍认出本凭证单据 / 无单据仍「未建单据」/ 核销后仍按 voucherId 取）；前端实测 **58 文件 362 用例**（原 359）；Rust 侧零改动，voucher-core 仍 **543 个**（338 单元 + 205 集成）。真机 520 行第 11 页与无单据台面见 `docs/验收基线/证据/2026-11-26-P2聚合视图/终验复跑/`。
>
> **2026-11-26 数据页单据状态改为按页批量取（t34，修 #110 前端）**：`src/pages/DataPage.vue` 删掉 `documentList({ limit: 500 })` 全表拉取，改为只问当前页凭证 id 的 `document_status_bulk`；`src/api/client.ts` 补 `DocumentStatusBulk` 与 `documentStatusBulk(voucherIds)` 封装。去重/防串页：`docStatusFetched` + `docStatusInFlight` 保证每页一条请求，`docStatusSeq` 丢弃晚到旧响应，`onSaved()` 清该行缓存让核销后徽标即时更新；无单据仍「—」。用例 `dataPageDocStatus.test.ts` 7 → **9 例**；前端实测 **58 文件 359 用例**（原 357）；Rust 侧零改动，voucher-core 仍 **543 个**（338 单元 + 205 集成）。真浏览器 520 张第 11 页见 `docs/验收基线/证据/2026-11-26-P2聚合视图/终验复跑/`。
>
> **2026-11-26 数据页单据状态批量接口（t33，修 #110）**：数据页原先 `document_list(limit=500)` 拉回后本地按 `voucherId` 建索引，单据超过 500 张时尾页凭证状态一律「—」，已结清的被误标成「无单据」（520 张时 `PZ-500-0001/0002` 实为 settled）。服务层新增 `documents::status_by_vouchers(conn, &[i64]) -> HashMap<i64, DocumentStatus>`：一次 `WHERE voucher_id IN (?,…)` 查完（`classify()` 现算，视图不参与判定），空入参不发 SQL、超 `STATUS_BULK_MAX_VOUCHERS = 1000` 明确报错不分批静默截断、重复 id 只查一次；命令 `document_status_bulk` 入参 `{"voucherIds":[…]}`，出 `{"statuses":{…},"missing":[…]}`，map 里缺席＝该凭证没挂单据（`missing` 显式列出）。新增用例：`tests/settlement_flow.rs` **+3 例**（520 张批量取回第 519/520 张已结清且与单张同口径、空入参在空库上不报错＝确未查库、超限报错并去重）、`crates/voucher-api/tests/p1_commands.rs` **+2 例**（四态与 520 张回归，并取证旧路径只剩 500 张可见、20 张被丢）。用例口径（**2026-11-26 实跑**）：`cargo test --workspace --no-fail-fast` → **679 passed / 0 failed / 2 ignored**；CI 口径 → **681 passed / 0 failed / 0 ignored**；voucher-core 测试 **543 个**（338 单元 + 205 集成）；`p1_commands.rs` 6 例；前端未动（t34 接）。
> **2026-11-26 P2 契约修复·前端半边（t31）**：把 t30 下发的字典接到界面，前端不再有第二份词表。① **B1**：`src/api/client.ts` 的 `PlFilter` / `StationFilter` 键名由 `type` 改为 `typeCode`（后端就是 `type_code`，不加 alias），`AccountingViewsPage` 的 `projectPlList` / `stationCashList` 两处入参同步；真浏览器点「GY 工商业安装」后项目表 63 行 → **45 行且全部 GY**（ZC-2026-001 刘铭庄从页面消失）。② **B2**：删掉 `AccountingViewsPage.vue` 那份 11 项手抄类别词表（原「02 供应商」「11 其他」等 8 项标签与真值不符），改拉 `party_category_list`；行内与抽屉的类别名改用后端 `categoryLabel`；真浏览器点「02 工商业客户-个人」后往来表 74 行 → **9 行且全部 02**（蒋永辉 08-001 消失）。③ **B3**：删掉 `CQ 村企 / DQ 地面 / DL 独立`，改拉 `project_type_list`（真值 CQ 电站长期经营权 / DQ 电站短期经营权 / DL 户用代理）。④ `src/api/client.ts` 补 `partyCategoryList()` / `projectTypeList()` 两条封装，`invoke-contract` 的「仅在 dispatch 未封装」红随之消失。字典取不到时下拉禁用并说明原因，**不退回手抄表**。用例：`src/pages/__tests__/accountingViews.test.ts` 12 → **18 例**（+6：类别字典 12 项且不含旧错标签、类型字典 8 项且 CQ/DQ/DL 用真义、选 02 只发 `category='02'`、选 GY 只发 `typeCode='GY'` 且不含 `type`、类别名取 `categoryLabel`、字典失败禁用不兜底）。前端实测 **58 文件 357 用例**（vitest）；Rust 侧本批零改动，voucher-core 仍 540（338 + 202）。

> **2026-11-26 P2 契约修复（后端，t30）**：修 t29 契约对照报的三条阻塞里属后端的部分，口径一句话「视图/服务层是唯一真源，前端不许自己造词表」。① **B2 根因**：`crates/voucher-core/src/services/aggregate.rs` 的 `ArapRow` 补 `category_label` 字段并在 SELECT 里取视图已有的 `v_counterparty_arap.category_label`（`serde` camelCase 出 `categoryLabel`），往来行不再只有「02」这种裸码。② **词表下沉**：新增服务层 `party_categories()` / `project_types()` 与命令 `party_category_list`（11 项）/ `project_type_list`（7 项），标签直接遍历 `parties::CATEGORIES`、`projects::TYPES` 常量（`dict_from` 只做结构转换，**全仓仍一份定义**）；`CQ` 由后端定名「电站长期经营权」，不再是前端写的「村企」。③ **筛选真正生效**：`crates/voucher-api/tests/p2_commands.rs` 里原来的 `{"type":"GY"}` 改为 `{"typeCode":"GY"}`（后端保持 camelCase，不用 `serde(alias)` 掩盖不一致），并补「选了 GY 不得回 ZC」「选 02 只回 02」两条断言——两条都做过反向验证（把键名改回 `type`、把 `category_label` 冒充成码，测试分别以「选了 GY 却回了 ZC」「categoryLabel 与类别码不一致」变红）。用例口径（**2026-11-26 实跑**）：`cargo test --workspace --no-fail-fast` → **674 passed / 0 failed / 2 ignored**（41 个测试二进制 + 2 段 Doc-tests）；CI 口径 `-- --include-ignored` → **676 passed / 0 failed / 0 ignored**；`crates/voucher-api/tests/p2_commands.rs` 由 7 例增至 **12 例**；voucher-core 静态仍 **540**（338 单元 + 202 集成，本批只动 api 侧用例）；前端 58 文件 351 用例未动（前端半边 t31 另派）。S6（`year`/`partyCode` 后端支持前端不传）已只读核实：缺省即「不限」、不影响数字正确性；S7（`limit` 固定 500 静默截断）只记建议、未改行为。
> **2026-11-26 P2 界面层·核算页（t26，`51a2db4`）**：新增 `src/pages/AccountingViewsPage.vue`（三段式：往来应收应付 / 项目毛利 / 电站电费，筛选条 + 表格 + 右侧抽屉）与 `src/components/DetailDrawer.vue`（`role="dialog"`，遮罩/Esc/关闭三条关法）、`src/composables/bizTypes.ts`（白名单缓存）；顶栏页签 5→6（「核算」在「会计投影」前），`terminologyContract` / `registrationContract` 硬断言同步改 6 项；`src/api/client.ts` 补 P2 五条命令 + `meter_period_list`。**电费不进项目毛利（用例）**：`project_pl_list` 只喂工程款/并网款与成本四类，电费 300 元那笔在毛利页渲染时 55.55 / 11.11 / 44.44 一个都不出现，电费只在电站表出现；`marginBp` 为 `null` 时显示「—」并在 title 写明分母为 0；`paybackBp` P2 恒 `null`。**未挂对象/未挂项目显式暴露**：`aggregate_totals` 的 `unassignedReceivableDocs` / `unassignedPayableDocs` / `unassignedProjectDocs` 固定在表格下方写出「N 张 / M 张 / K 张」，全 0 也照实写（用例断言 3/2/5 与 0 两种极端）。**#103 闭合**：`SettlementDesk.vue` 手抄 `BIZ_TYPES` 删除，改 `useBizTypes()` 从 `biz_type_list` 取；失败只禁用下拉并提示，不兜底本地表（`bizTypes` 4 例锁住缓存/并发/失败/重试）。新增用例：`src/pages/__tests__/accountingViews.test.ts` **12 例**、`src/composables/__tests__/bizTypes.test.ts` **4 例**。用例口径（**2026-11-26 实跑，`51a2db4` 上**）：`cargo test --workspace --no-fail-fast -- --include-ignored` → **671 passed / 0 failed / 0 ignored**（41 个测试二进制 + 2 段 Doc-tests）；同树非 CI 口径复跑 661 passed / **8 failed** / 2 ignored——8 红全是 `services::wps_p2::tests::p2_*`（`P2_E_TIMEOUT`，挂账 #99 的已登记脆弱用例，CI 口径同树 0 红）；voucher-core 测试 **540 个**（338 单元 + 202 集成）；WPS 侧仍 **9 文件 134 例**；前端实测 **58 文件 351 用例**。 **同批命令层（t25，`f019e9d`）**：新增 `crates/voucher-api/src/aggregate.rs` 六条命令（`counterparty_arap_list` / `project_pl_list` / `station_cash_list` / `meter_period_list` / `aggregate_totals` / `biz_type_list`），只解包参数与映射错误码，口径一律调 `voucher-core::services::aggregate`，api 层不重算余额；`meter_period_list` 在 P3 前透传 `not_implemented`；`biz_type_list` 下发 `BIZ_TYPES`/`STOCK_SUB_TYPES`（#103 后端部分）；`document_list`/`payment_list` 的 `voucherId` 过滤整对象透传（#102）；新增 `crates/voucher-api/tests/p2_commands.rs` **7 例**（ARAP 未结与合计一致、电费不进项目收入、电站电费缺口与 `payback_bp` 恒 null、`meter_period` 报 `not_implemented`、白名单 8+5、`voucherId` 命中/不命中/不过滤三态）。

> **2026-11-26 P2-1 聚合视图（t23，`8781abe`）**：`SCHEMA_AGGREGATE` 四视图幂等建成（`CREATE VIEW IF NOT EXISTS`，`init()` 在 `SCHEMA_SETTLE` 之后执行，`SCHEMA_VERSION` 仍为 4）：`v_biz_type_role`（八值 → `revenue`/`cost`/`electricity`）、`v_counterparty_arap` **17 列**、`v_project_pl` **14 列**、`v_station_cash` **13 列**；`v_meter_period` 只留 P3 规格、本批不建。余额列一律 `FROM v_document_status`，电费只在 `v_station_cash` 单列（绝不进项目收入），金额一律整数分、比率整数万分比。新增 `tests/p2_views.rs` **7 例**：A13（重复 `schema::init` 幂等、视图定义不变、`PRAGMA user_version` 仍 4、`meters` 表不存在）、A14（空库只有种子时三视图可查，`v_counterparty_arap`/`v_project_pl`/`v_station_cash` 74/63/63 行、收支全 0）、A7（`SUM(receivable_unsettled_cents)` 与 `SUM(v_document_status.unsettled_cents)`（`direction='receivable'` 且挂了往来对象）完全对齐，每行满足「未收 = 原额 − 调整 − 已收」，`party_code=''` 被排除）、电费不进项目收入（工程款 1000 + 电费 300 → `revenue_cents` 只 100000，电费只在电站视图 300/100/200）、业务算成本（业务 1000 + 材料 500 → 成本 150000、毛利 350000、`margin_bp=7000`）、八值映射全覆盖、`category_label`/`type_label` 与 Rust 常量逐值相等且列数 2/17/14/13。用例口径（**2026-11-26 实跑，干净树 `d60c7a3` + t23**）：`cargo test --workspace --no-fail-fast -- --include-ignored` → **650 passed / 0 failed / 0 ignored**；非 CI 口径 648 passed / 0 failed / 2 ignored；voucher-core 测试 **526 个**（338 单元 + 188 集成；其中 `tests/p2_views.rs` 7 例）。WPS 侧 **9 文件 134 例**（23/45/10/5/15/8/11/7/10）——`scripts/guards.sh` 已改为从本行解析口径并逐文件对账（**#108 关闭**）。
> **2026-11-26 P1 核销三表·表层地基**：`documents` / `payments` / `settlements` 三表 + `v_document_status` 视图（`unsettled = amount_cents - adj_cents - settled_cents`；`ABS<=1` 已结清 / `<0` 多收待处理 / `<=200` 待抹零 / 其余未结清）、`parties` 新表与 `projects` A 案扩列、137 条种子（parties 74 / projects 63）幂等导入。新增用例：`crates/voucher-core/tests/settlement_schema.rs` **7 例**（种子计数与抽查、二次导入不覆盖用户改动、往来/项目取号连续不复用、视图与手算一致、白名单与正金额、历史凭证改删安全）、`services::parties` / `services::projects` 单元 **6 例**。**同批服务层（2026-11-26）**：`tests/settlement_flow.rs` **8 例**（①应收 1000＋收款 600/400 结清并与视图比对 ②超额 1200 拒绝且报可核销余额 ③撤销核销硬删并写 logbook 审计 ④重复核销对可读报错 ⑤方向/业务类型/库存子类型/金额恒正 ⑥无单据禁核销＋候选取向 ⑦收付款带分配原子回滚 ⑧已核销单据禁改方向/不得低于已核销），`services::naming::archive` 单元 +1（段由 `direction` 决定）。**同批命令层（2026-11-26）**：新增 `crates/voucher-api/tests/p1_commands.rs` **4 例**（`party_seed_apply` 幂等 0/0 与 74/63 条主线、`party_next_code`→`party_create` 取号连续、单据→收款→核销→结清→反核销端到端含 `document_list` 状态过滤与 `payment_list` 分配余额、非法入参一律映射 `invalid`/`invalid_args` 而非 `db`），`dispatch` 注册 15 条命令、四个薄封装只解包不计算。用例口径（**2026-11-26 实跑；`a2d3366` + t13 实树**）：`cargo test --workspace --no-fail-fast -- --include-ignored` → **643 passed / 0 failed / 0 ignored**（40 个测试二进制）；非 CI 口径 641 passed / 0 failed / 2 ignored（两个 `#[ignore]` 同前）；`voucher-core` 测试 **519 个**（338 单元 + 181 集成；新增 `tests/documents_adj.rs` **4 例**：调整额非 0 而原因为空建单/改单均被拒且不落库、调整额 0→−200 元后上限变 1200 元并留审计含旧→新与原因、调整额未变只改备注不留痕、既有两条守卫（禁改方向/上限不得低于已核销）仍生效)；**同轮 P2 取证（2026-11-26）**：`48ba417`（扫描/只读失败落盘打码原始响应，+2 例）与 `0010499`（`wps-p2-longterm` 手动轮，+1 例）后，WPS 侧 **9 文件 134 例**（23/45/10/5/15/8/11/7/10，口径见 `scripts/guards.sh`）。**同批界面层（2026-11-26）**：新增 `src/components/voucher/SettlementDesk.vue` 核销台（同方向候选单据带未结与状态文案、自动匹配、逐笔核销、撤销核销、二次核销复用本凭证已挂的收付款）与 `src/composables/docStatus.ts` 四态文案，数据页在「状态」后插入「单据状态」列；前端新增 `docStatus` 9 例、`settlementDesk` 16 例、`dataPageDocStatus` 7 例，实跑 **56 文件 335 用例**（329 为 t4 时点值；`settlementDesk` 在 t14 增至 22 例后现值 335，2026-11-26 第一百六十四笔按实跑对齐）。**同批核销台「调整额」入口（2026-11-26，`32d202b`）**：`SettlementDesk.vue` 折叠「调整额」区（当前值/原因展示、「修改」展开金额与必填原因、原因为空禁用保存、保存走 `document_update` 整份回传、成功后重取 `document_get` 刷新上限与徽标、后端拒绝原文展示），`settlementDesk` 由 16 例增至 **22 例**（调整额 6 例：折叠态/0 显示「无」/展开回填/原因必填拦截/整份回传并刷新/后端拒绝原文/反核销后上限回落），前端实跑 **56 文件 335 用例**。`tests/settlement_flow.rs` 现共 **15 例**：原 8 例之外，+4 例核销上限随 `adj_cents` 正负移动（应收/应付 × ±5000 分，断言上限 = 金额 − 调整、核销到上限后未结 0、再核销 1 分被拒且报「可核销余额 0 分（0.00 元）」），+3 例款项侧额度（600 元收款全额给 A 后给 B 被拒、反核销后额度恢复；200/400 分笔分到 0；付款侧文案对称且两侧都超时先报单据侧）。

> **2026-11-25 批四·字号/导出筛选与门禁定稿**：凭证字号统一 `记-{:03}`；导出前四类筛选（日期/状态/有无附件/是否已导出）在落库前生效；`scripts/guards.sh` 新增 Web 四门（越权回归 / 密钥后端 / 备份调度 / 门禁脚本自证）与批二三个文档面防回潮，`--selftest` 对每门做「注入必须报错 / 撤销必须通过」。用例口径（**2026-11-25 实跑**）：Rust `cargo test --workspace` **35 组、585 passed / 0 failed / 2 ignored**（静态 `#[test]` 合计 **587**）；`voucher-core` 测试 **478 个**（328 单元 + 150 集成）；CLI 54、`voucher-api` 33、`center-server` 22（含 4 个 `#[tokio::test]`）；WPS 侧 **9 文件 131 例**；前端 **53 文件 297 用例**（`npm run test` 实测）。585 + 2 = 587 是同一批用例的两种口径：两个 `#[ignore]`（`crates/voucher-core/tests/voucher_flow.rs:229`/`:1240`）在 `--include-ignored`（CI 口径）下会真跑。门禁证据：`bash scripts/guards.sh --selftest`（越层 7+3、平台 3+2、作用域 1+1、Web 四门各 1 注入 + 1 撤销）与 `bash scripts/guards.sh web` 均 exit 0。

> **2026-11-25 批三·数据页六项能力**：排序白名单扩到 17 值、分组/排序在 SQL 侧下推（C1-14 B 案，先分组再分页）、`biz_fields_batch` 批量取字段、服务端 `has_attachment`；前端接分组/排序/筛选增强/列显隐/单元格内编辑。用例口径（**2026-11-25 实跑**）：Rust `cargo test --workspace` **34 组、575 passed / 0 failed / 2 ignored**；`voucher-core` 测试 **474 个**（327 单元 + 147 集成）；CLI 54、`voucher-api` 27、`center-server` 22；前端 **51 文件 278 用例**。独立复核（`f423d73` + `f49b62f`）结论通过，报告见 [`2026-11-25-Web实施取证/批三复核.md`](证据/2026-11-25-Web实施取证/批三复核.md)。

> **2026-11-25 批二·附件类型与删除面收口**：`doc_kind` 七类与合同名 H-1′ 落地；删除面（WPS 写三段 / dev W2 / Apple Vision / 增强整链 / `wps_c5` / `wps_http` / `wps_credentials_status`）全部退役，表结构按 C1-13 保留。用例口径（**2026-11-25 实跑**）：Rust `cargo test --workspace` **32 组、567 passed / 0 failed / 2 ignored**；`voucher-core` 测试 **474 个**（327 单元 + 147 集成）；CLI 54、`voucher-api` 19、`center-server` 22（含 4 个 `#[tokio::test]`）；WPS 侧 **9 文件 131 例**（删前 186 → −55）；前端 **49 文件 256 用例**。两个 `#[ignore]`（`crates/voucher-core/tests/voucher_flow.rs:229` / `:1240`）在 `--include-ignored`（CI 口径）下会真跑，故本行的「567 passed」与 CI 的 569 是同一批用例的两种口径。

> **2026-11-25 批一·删壳（桌面壳退役）**：`src-tauri/` 整目录删除（16 个 `.rs` / 2645 行 + 3 例），`Cargo.toml` members 5 → 4，九条桌面专属命令与 `capabilities` 分发一并移除。用例口径随之改：**Rust 工作区 33 组、`653 passed / 0 failed / 5 ignored`**（`--include-ignored` 为 **658 passed / 0 failed / 0 ignored**）；`voucher-core` 测试 **563 个**（388 单元 + 175 集成），**不再有「加壳 3 共 N」句式**（壳已不存在）；`center-server` 从 **0 → 21 例**（批一新增备份调度/恢复落位/扫描调度/SSE/登录限速用例）；前端 **47 文件 252 用例**（实测，删 `updaterContract` 5 例、增 `safeListen` 8 例、`ocrEngineContract` +1）。账目自洽：632 − 3 + 29 = 658。

> **2026-11-24 P2 状态库与 W2 干跑保护**。`voucher-core` 测试 **558 个**（383 单元 + 175 集成），含壳 561，Rust 工作区 632 通过。前端 **47 文件 247 用例**。

> **2026-11-24 干跑两道门 + CLI 库路径守卫 + restore 覆盖守卫**：`w2-create-dry-run` 增 `required_refs`/`required_ref_ids`/`target_voucher_id` 与 `outcomes[].gate`（新增 4 例，共 12）；CLI `existing_db_path()` 前置守卫（新增 `db_path_guard.rs` 5 例）；`restore --target` 覆盖守卫含 WAL 一并落备份（新增 `restore_guard.rs` 6 例）。`voucher-core` 测试 **551 个**（376 单元 + 175 集成）、加壳 3 共 **554**、`services::wps` 过滤口径实测 **177**；`voucher-cli` **50 例**；全量 **620 passed / 0 failed / 0 ignored**；前端未改，沿用 **47 文件 247 用例**。边界：`transport=mock`、零真实请求、未写生产库。

> **2026-11-24 W2 三段式写入 + 只读状态命令**：`WpsCreateFlow::create_doc_records`（守卫 → 逐条写 → 回填 `wps_links`；新增 `WpsStore::insert_link`；并列 `create_meter_records` 走 09 门）与 `create_doc_records_marks_pending_backfill_when_link_write_fails`（`LinkWriter` 注入缝，不删表/不动 schema）；新增只读命令 `wps_sync_status`（`voucher-api` 纯函数 + Tauri 壳命令 + invoke 注册，只读本地库、零网络）。`voucher-core` 测试 **551 个**（376 单元 + 175 集成）、加壳 3 共 **554**、`services::wps` 过滤口径实测 **177**；全量 **590 passed / 0 failed / 0 ignored**；前端 **47 文件 247 用例**（新增 `w2SyncStatus.test.ts` 8 例）。边界：`transport=mock`、零真实请求、未写生产库。

> **2026-11-24 W2 写入预检层（干跑）**：新增 `services/wps_create.rs`（`WpsCreateFlow::dry_run`，只调既有 `W2Sync::preflight`，无写入口、无新错误码、无重复规则）；新增 6 例（成功干跑/空业务键/同批重复键/05、07 查重专用/01 仅引用/源码无写入符号静态判据），并给 `wps_w2::preflight_blocks_reference_and_dedupe_tables` 补四表零增量断言。`voucher-core` 测试 **544 个**（369 单元 + 175 集成）、加壳 3 共 **547**、`services::wps` 过滤口径实测 **170**；全量 **574 passed / 0 failed / 0 ignored**；前端 **46 文件 239 用例**（t3 前端重授权条/查看范围门新增 2 文件 12 例）。边界：`transport=mock`、未接 CLI/桌面入口、零真实请求、未写生产库。
>
> **2026-11-24 A2 扫描运行（scan-run）实现**：`P2ScanRun`（运行级只消费一次、单逻辑会话、两遍独立全扫 + 逐表 `sha256` 互比、页数锁死、`P2_E_INCOMPLETE`/`P2_E_DRIFT`/`P2_E_INCONSISTENT`）与 CLI `wps-p2-scan`（无外部游标、`--check` 不建库、`https` 三重开关）。新增 `p2_scan` 集成 8 例 + CLI 15 例（2026-11-24 第二轮补 Q2 约束落码：目标绑定/主体绑定/先校验后消费 3 例 + CLI 3 例）；`voucher-core` 测试 **538 个**（363 单元 + 175 集成）。全量 **568 passed / 0 failed / 0 ignored**；`voucher-core` **538**（363 + 175）、加壳 **541**、`services::wps` **168**；授权单待签、签前零真实请求。
>
> **2026-11-23 P2 页游标续取（`--cursor`）**：`P2ReadRequest.offset` → `cursor: Option<String>`，游标原样进入 `offset` 字段；CLI 增 `--cursor`；核心用例改为「游标透传」，`page_size` 不符仍零请求。全量 **554 passed / 0 failed / 0 ignored**；`voucher-core` **530**（363 + 167）、加壳 **533**、`services::wps` **164**；`voucher-cli` **14 例**；前端 44 文件 227 用例。
>
> **2026-11-23 P2 CLI 字段级统计（`--stats`）（上一轮）**：`wps-p2-read --stats` 输出逐字段非空计数 + JSON 类型分布 + 类日期计数，只统计授权列、**不回显字段值**；`voucher-cli` 用例 10 → **13**。全量 **553 passed / 0 failed / 0 ignored**；`voucher-core` 测试 **530 个**（363 + 167）、加壳 **533**、`services::wps` 口径 **164**；前端 44 文件 227 用例。
>
> **2026-11-23 C5 本地辅助证据（指纹）（上一轮）**：`services/wps_c5.rs` + `voucher-cli c5-fingerprint`，对本地索引做全字段指纹（规范化 `fields_json` 后 `sha256`），两次比对发现漂移；Mock 实跑 `records=3 stable=true`，人工漂移 `changed_sheets=[1]`。**不解除 C5 写入阻断**（无快照 token，不能证源端一致）。`voucher-core` 测试 **530 个**（363 单元 + 167 集成）、加壳 **533**、`services::wps` 口径 **164**；全量 **550 passed / 0 failed / 0 ignored**；前端 44 文件 227 用例。证据：[`2026-11-23-C5-指纹/证据.md`](证据/2026-11-23-C5-指纹/证据.md)。

> **2026-11-23 P2 分页游标修复（27 vs 50 已定位）**：`offset` 应为不透明字符串游标（首屏空串），入口曾发数字 `0`；已修并输出 `cursor`，新增 1 例本机 HTTPS 回归，`wps_p2` **40 例**；`voucher-core` 测试 **524 个**（357 单元 + 167 集成）、加壳 **527**、`services::wps` 口径 **158**；全量 **544 passed / 0 failed / 0 ignored**；前端 44 文件 227 用例。待闭环：再签一发确认 CLI 返回 50 条；Q2 与真实 429/400006 仍未取得。证据：[`2026-11-19-S0/A2授权单-合成专用表首联.md`](证据/2026-11-19-S0/A2授权单-合成专用表首联.md) §4.6。

> **2026-11-23 P2 首联真实调用一次（WPS 信封形状）+ 解析修复**：`A2-SYN-20261123-02` 执行一次得 `P2_E_MALFORMED`，真实记录在 `data.detail.records`；修 `validate_records` 接受三种形状，`wps_p2` 36 → **39 例**；全量实跑 **543 passed / 0 failed / 0 ignored**，`voucher-core` 测试 **523 个**（356 单元 + 167 集成）、加壳 **526**、`services::wps` 口径 **157**；前端 44 文件 227 用例。Q1 成立（只批 `code` 只回 `code`），`DELETE`/Q2/C5 仍待；P2 未授权、A2 未重签、C1–C6 未执行、S0/G1 未签。证据：[`2026-11-19-S0/A2授权单-合成专用表首联.md`](证据/2026-11-19-S0/A2授权单-合成专用表首联.md) §4.3。

> **2026-11-23 P2 最小只读 CLI 真实端点模式（默认关闭）**：`voucher-cli` 增 `--transport https`，须 `--allow-real-endpoint` + `--token-file` 双开关（缺一退出 2、不建状态库）；凭据只读显式文件一行、不回显；`--check` 仅预检。新增 4 例（守卫/空凭据/真实模式预检），`voucher-cli` 共 **10 例**；全量实跑 **540 passed / 0 failed / 0 ignored**；`voucher-core` 静态 **520**（353 单元 + 167 集成），加壳 3 共 **523**，`services::wps` 口径 **154**；前端 **44 文件 227 用例**。**未发生真实调用**：协议假设仍待 A2 签署后一次验证；P2 未授权、A2 未签、C1–C6 未执行、S0/G1 未签。证据：[`2026-11-23-P2-CLI/入口证据.md`](证据/2026-11-23-P2-CLI/入口证据.md) §8。
> **2026-11-23 数据页入账入口键盘与可访问性小修（verifier 复核后）**：本轮**未改 Rust**，`voucher-core` 计数不变 **520 个**（353 单元 + 167 集成），加壳 3 共 **523**，`services::wps` 过滤口径 **154**；全量 `cargo test` 本轮未复跑（沿用第一百一十五笔 536 passed / 0 failed / 0 ignored）。移动卡片与桌面表格入账按钮补 `@keydown.space.stop`，`.data-card` 与桌面表格行补 `aria-expanded`；`src/pages/__tests__/DataPage.test.ts` 增至 7 例（新增：卡片按钮上按 Space 不展开且整条链路只写一次库），前端实跑 **44 文件 227 用例**（原 44 文件 226 用例）；前端五门 + `cargo fmt --all --check` 实跑通过。

> **2026-11-23 数据页补回「人工勾已入账」入口（B5 遗留补收尾）**：本轮**未改 Rust**，`voucher-core` 计数不变 **520 个**（353 单元 + 167 集成），加壳 3 共 **523**，`services::wps` 过滤口径 **154**；全量 `cargo test` 本轮未复跑（交验收方复跑，沿用第一百一十五笔 536 passed / 0 failed / 0 ignored）。前端新增 `src/pages/__tests__/DataPage.test.ts` 6 例（成功只发一次并翻标签 / 再点取消 / 在途禁用防连点 / 失败不误改且有 toast / `@click.stop` 不展开 / 移动卡片同样可改），实跑 **44 文件 226 用例**（原 43 文件 220 用例）；前端五门 + `cargo fmt --all --check` 实跑通过。

> **2026-11-23 前端死代码收敛（B5 补收尾）**：本轮**未改 Rust**，`voucher-core` 计数不变 **520 个**（353 单元 + 167 集成），加壳 3 共 **523**，`services::wps` 过滤口径 **154**；全量 `cargo test` 本轮未复跑（交由验收方复跑，沿用第一百一十五笔 536 passed / 0 failed / 0 ignored）。前端实跑 **43 文件 220 用例**（删 `src/pages/LedgerPage.vue` 及其 10 例测试；`LedgerImportDialog` 6 例保留并把向导接进数据页「导入批次」视图）；前端五门 + `cargo fmt --all --check` 实跑通过。

> **2026-11-23 P2 跨进程消费登记验收**：`voucher-core` 测试 **520 个**（353 单元 + 167 集成；`wps_p2` 32 → **36 例**，新增独立子进程重启/并发/登记后中断三项，均零重复请求），加壳 3 共 **523**；全量实跑 **536 passed / 0 failed / 0 ignored**（新增 `voucher-cli` 集成 6 例；无文件沙箱终端，沙箱内 OCR 两例会降级）；前端 **43 文件 220 用例**（2026-11-23 收敛后实测；原 44 文件 230 用例）；`services::wps` 过滤口径 **154**。跨进程证据见 [`2026-11-22-P2-只读入口/入口证据.md`](证据/2026-11-22-P2-只读入口/入口证据.md) §3.4；真实端点/账号/权限仍未取得，P2 未授权、A2 不签；真实副本 C1–C6 未执行，S0/G1 未签。

> **2026-11-23 P2 跨重启消费登记与越界脱敏（上一轮）**：`voucher-core` 测试 **516 个**（349 单元 + 167 集成；`wps_p2` 25 → **32 例**，新增重建入口/并发/发网前中断、状态库不可用、超长窗口与超上限、`DELETE` 失败「未确认」、预算耗尽「未发送」），加壳 3 共 **519**；全量实跑 **526 passed / 0 failed / 0 ignored**（无文件沙箱终端；沙箱内 OCR 两例会降级）；前端 **44 文件 230 用例**；`services::wps` 过滤口径 **150**。窗口 ≤15 分钟与整场 ≤8 次已在 `preflight` 强制；真实端点/账号/权限仍未取得，P2 未授权、A2 不签；真实副本 C1–C6 未执行，S0/G1 未签。

> **2026-11-22 P2 只读入口第二轮（HTTPS 传输 + 读取预算修正，上一轮）**：`voucher-core` 测试 **503 个**（336 单元 + 167 集成；`wps_p2` 13 → **19 例**，新增 6 例真实 HTTPS 与读取预算断言），加壳 3 共 **506**；全量实跑 **513 项（511 通过 / 2 失败 / 0 跳过）**，2 例为 `ocr_flow` 的 Vision 识别波动，干净 HEAD `39421fb` 同样复现；前端 **44 文件 230 用例**；`services::wps` 过滤口径 **137**。读取预算：单次读取最多 3 次 `list_records`（含重建重发/超时），第 4 次成功不被取用。`HttpsP2Transport` 已接线并经本机 HTTPS 服务验证（私 CA、主机名、重定向 0 跟随），真实端点/账号/权限仍未取得，P2 未授权、A2 不签；真实副本 C1–C6 未执行，S0/G1 未签。

> **2026-11-22 W2/S0 本地交付收口（上一轮：结构化反馈 + 回环 HTTP 边界 + 400006/429 + C5 阻断入口）**：`voucher-core` 测试 **497 个**（330 单元 + 167 集成；本轮 `wps_p2` 新增 13 例：P2 只读入口默认关闭、发网前预检零请求、范围派生、TLS/主机名/重定向与重试上限），加壳 3 共 **500**；全量实跑 **507 passed / 0 failed / 0 ignored**，**无跳过项**；前端 **44 文件 230 用例**；`services::wps` 过滤口径 **131**。W2 返回 `authRequired`/`cooldownUntil`，400006 需重授权、429 给冷却截止时间，结果不明项不自动重发；面板 8 个按钮，7 个已于 2026-11-22 人工点击走查、两条提示已目视（截图与库增量见 `2026-11-22-桌面走查-W2Mock/`），C5 阻断留进程内入口证据（`2026-11-22-C5-入口阻断/`）。回环 HTTP 传输落地但真实端点未接线；真实副本 C1–C6 未执行，S0/G1 未签。

> **2026-11-20 S0/W2 凭据链与本地证据（上一轮）**：`voucher-core` 测试 **473 个**（306 单元 + 167 集成），加壳 3 共 **476**；全量实跑 **481 passed / 0 failed / 0 ignored**（跳过 2 个既有备份测试；`plaintext_options_no_encryption`、`cloud_parts_split_and_compose_roundtrip` 沙箱挂起）；前端 **44 文件 230 用例**；`services::wps` 过滤口径 **107**。新增凭据 provider、400006/429、500 run 保留、30 天日志清理、C5 快照阻断；W2 仍仅 Mock，S0 未签。

> **2026-11-20 W2 桌面 Mock 入口 + S0 补证（启动隔离/凭据门）**：`voucher-core` 测试 **461 个**（294 单元 + 167 集成；本轮新增 12 例：`wps_pull` 2、`wps_w2` 4、`wps_credentials` 6），加壳 3 共 **464**；全量实跑 **471 passed / 0 failed / 0 ignored**（含 voucher-api 4 + doctest 1 + 桌面入口集成 1；静态 464 ≠ 实跑 471）。桌面入口另加 `voucher-api/tests/dev_w2_entry.rs` 1 例、`dev_w2` 启动/守卫 4 例。前端不变 **44 文件 230 用例**。`services::wps` 过滤口径 96（wps 26 + pull 13 + 09 11 + index 8 + doc guard 7 + wps_w2 17 + wps_credentials 6 + wps_w2_dev 8）。W2 桌面入口仅 Mock/临时库，真实 HTTP/生产写未启；S0 只做本地补证，未签。

> **2026-11-20 W1-B4+doc guard**：`voucher-core` 测试 **421 个（#65 已修复）**（255 单元 + 166 集成；B4 在 `wps_09` 补 4 例：无 view_id、非法期间、合法期间、UPSERT 写库失败归一；A 主线新增 `wps_doc_guard` 7 例），加壳 3 共 **424**；前端新增 dataPageContract 2 例，**44 文件 230 用例**。`services::wps` 过滤口径 51→58（含 doc guard 7）；`wps_09` 7→11；`wps_index` 8（B3 增 1、B4 未增删）。
>
> **2026-11-19 W1-B3**：`voucher-core` 测试 **410 个**（244 单元 + 166 集成，新增 `wps_09` 7 例、页上限 1 例、05/07/08/10 字段依据 1 例），加壳 3 共 **413**；前端不变 **44 文件 228 用例**。`services::wps` 过滤口径 38→47。
> **2026-11-19 W1-B2**：`voucher-core` 测试 **401 个**（235 单元 + 166 集成，新增 `wps_pull` 8 例），加壳 3 共 **404**；前端不变 **44 文件 228 用例**。`services::wps` 过滤口径 30→38，B1 的 30 例不变。
> **2026-11-19 W1-B1**：`voucher-core` 测试 **393 个**（227 单元 + 166 集成，新增 `wps_index` 7 例），加壳 3 共 **396**；前端不变 **44 文件 228 用例**。`services::wps` 过滤口径 23→30，旧 23 例不变。
>
> **2026-11-18 工作台重构 B5**：前端 vitest **44 文件 228 用例**（旧页契约与旧页测试随页面删除；新增 `workbenchContract`/`reconcileContract`/`modalContract`）。Rust 口径不变（360/363）。
>
> **2026-11-18 工作台重构 B3/B4**：前端 vitest **57 文件 340 用例**（新增 `workbenchContract` 3、`reconcileContract` 3、`modalContract` 3；`dataPageContract` 增深链断言）。Rust 口径不变（360/363）。
>
> **2026-11-18 工作台重构 B2（B2a/B2b）**：`voucher-core` 测试 **360 个**（src 内联 **194** + tests 集成 **166**，新增 `record_attachment_flow` 7 例；`voucher_flow` 41、`dashboard_flow` 20 补附件夹具），加 `src-tauri` 3 例共 **363**；集成目标 `cargo test -p voucher-core --tests` 全绿。前端 vitest **54 文件 331 用例**（实测；旧页契约删 2 份，新增 `dataPageContract` 3 例）。单元全量长跑待 #58 复跑。
>
> **2026-11-04 Loon 化批次**：新增 `src/__tests__/loonVisualContract.test.ts` 8 例（画布/玻璃卡/纸面/
> 工具栏副标题），并改写 `visualConsistencyContract` 的筛选栏断言与 `libraryPolishContract` 的吸顶断言；
> 前端 vitest **实测 57 文件 / 360 用例**（原 56 / 352）。Rust 侧本批零改动，计数不变。
>
> ⚠️ **修订注记（2026-09-09 初版；2026-10-16 按当前工作区更新）**：本文档固化于 G1 门，测试全集此后持续增长。
> 截至 **2026-11-18（Center 网页版 M0–M2 收口）**：`voucher-core` 测试 **342 个**（src 内联 **184** + tests/ 集成 **158**
> ——本轮内联 +12：`services/biz` 4 例（台账字段往返 / 未知类型拒绝 / 必填条件 / 归档名切换）、
> `services/accounting` 5 例（默认映射播种 / 收款分组 / 缺映射不猜 / 计提分组 / 落草稿再导出）、
> `services/naming::archive` 3 例（V5 四条公式的样例断言），含
> backup_flow 11 / **dashboard_flow 20** / db_resilience 5 / **dup_review_flow 7** / **dup_decisions_upgrade 1** / enhance_e2e 24 /
> **ledger_import_flow 6（2026-11-14 新增：台账 CSV 导入的字段映射 / 幂等 / 坏行不中断 / dry-run / 缺列拒绝）** /
> **ledger_batches 8（2026-11-14 新增：批次落库与归属 / 待补附件与待入账口径 / 撤销边界与重复撤销 / 重导不改归属）** /
> **keyring_native 1** / ocr_flow 9 / **ocr_eval 1（`VOUCHER_OCR_EVAL` 门控，CI 默认不跑）** / spike_a_print 5 / **voucher_flow 43** / **voucher_link_flow 11 + print_appendix 1（v0.22 关联批 / 批次③ / 收⑦ 收支方向 / 状态多选）** / **spike_a_print 1（v0.22 批次①b：原 5 例中 4 例测卡片版式，随「单份 PDF」下线删除，保留日报样张探针）** / webdav_mock 5）；
> 另 `src-tauri` **3** 个（恢复残留清理 + 2026-09-23 新增：半截待恢复库被拒且活库不丢、
> 合法待恢复库正常落位）；前端 vitest **59 文件 376 用例**（2026-11-14 台账页 `LedgerPage.test.ts` 10 例 + `LedgerImportDialog.test.ts` 6 例加入后**实测**值；原 56/352，2026-10-26 `ocrEngineContract.test.ts` 6 例加入时；文档一律写实测、不再并列 `it(` 静态计数——有动态生成用例，静态数会长期差 1；含 `DuplicateReviewPage.test.ts` 8 例交互测试、
> `dateRange.test.ts` 13 例时间窗口径用例，以及 2026-09-27 新增的 `registrationContract.test.ts` 5 例通用登记守卫、
> `timerContract.test.ts` 3 例前端资源清理守卫；2026-09-28 右栏编辑器改造后 `LibraryPage.test.ts` 增至 9 例（7 字段保存 / 双击展宽 / `focus` 深链），另补 `voucherEditorLayout.test.ts` 3 例布局契约——锁住「表单一条标签列」，防「每行各算宽度」的错位复发）；
> Rust 侧另有 `tests/perf_bench.rs`（1 例，`VOUCHER_BENCH=1` 门控，CI 默认不跑性能断言）。
> **2026-10-24 v0.22 关联批收口（关联逻辑三修 + 徽标 + 备份断言）**：`voucher_link_flow.rs` 新增 3 例——
> ① `appendix_rows_lists_each_link_once_when_both_ends_share_the_day`（同一天两张都传进附页时，
> 同一对只列一次、小计不重复计；**只传主凭证侧**同样只列一次）；
> ② `group_writes_are_audited`（建组/加成员/移出成员/删组各写 append-only 组审计，
> 幂等重复加入不重复留痕）；③ `link_counts_for_list_badges`（列表徽标的 explains/detail/组数计数，
> 一次查一页、不做 N+1）→ 集成 135 → **138**、`voucher-core` 292 → **295**、总数 **298**。
> `backup_flow.rs` 的 `backup_and_restore_roundtrip` 补 P1 断言：备份是 `VACUUM INTO` 整库快照，
> 恢复后 `voucher_links` / `voucher_group_items` / `voucher_link_events` / `voucher_group_events`
> 四表内容必须随库恢复（用例数不变，仍 11）。
> 前端 `voucherRelationContract.test.ts` 9 → **10 例**（列表行关系徽标 + 「+N」展开、命令表 10 → 12 个）
> → 前端 **55 文件 345 用例**。
> **2026-10-26 v0.23 OCR 换代**：删除 PP-OCRv5/ONNX 体系（`ocr_local.rs` + 21MB 模型资产 + `ort` 依赖），
> 本地引擎改为 Apple Vision（`crates/voucher-core/src/services/ocr_vision.rs`，手写 objc FFI、零新增依赖），
> 云端新增 DeepSeek 视觉协议（`ocr.rs` 的 `DeepseekEngine`）与三档策略 `auto/cloud/local`。
> 测试侧：`ocr_flow.rs` 的 `local_ocr_end_to_end` 改为 `vision_ocr_end_to_end`（`#[ignore]` + macOS，
> CI macos job 覆盖），`g2_closed_loop_import_ocr_pdf` 改为显式本地引擎，新增 3 例——
> ① `cloud_engine_is_preferred_and_cached`（mock 云端：文本来自云端、缓存 `engine=cloud`、健康状态记录）；
> ② `cloud_fields_take_priority_over_local_layout`（同附件同时有本地版面与云端要素时，取云端要素）；
> ③ `auto_mode_falls_back_to_local_when_cloud_fails`（云端连不上 → 回退本地并记 `last_cloud_error`，`#[ignore]`）；
> 内联新增 `ocr_vision` 6 例（同行合并 / 标签值拼接 / 置信度 0.3 过滤 / 阅读顺序 / 坐标翻转）+ `ocr_fields::from_structured` 4 例
> → 单元 157 → **169**、集成 138 → **141**、`voucher-core` 295 → **310**、总数 298 → **313**。
> 前端新增 `ocrEngineContract.test.ts` 5 例（三档引擎 / 两种云端协议 / 旧 PP-OCRv5 文案清零 / `ocr_health` 命令对应 / 默认 auto+deepseek）
> → **56 文件 350 用例**。
> **2026-10-26 v0.23.1（三处优化，第六十八笔）**：
> 内联新增 `ocr_fields` 3 例（日期 token 计数 / 列表页行数证据判据 / 列表页抑制金额与对方）；
> 集成新增 `ocr_flow` 2 例（`statement_list_page_does_not_autofill_amount_or_counterparty`、
> `import_runs_cloud_ocr_in_parallel_chunks`——后者带一个多连接迷你 HTTP mock，验 4 张图分块并发全部拿到云端文本）
> → 单元 169 → **172**、集成 141 → **143**、`voucher-core` 310 → **315**、总数 313 → **318**。
> 前端 `ocrEngineContract.test.ts` +1 例（结果卡显示引擎标签与列表页提示）→ **56 文件 352 用例**。
>
> 口径说明：本机 `keyring_native`（1 例）因沙箱内 Keychain 拒绝返回 `UNIX[Operation not permitted]`
> 而失败，属环境限制，不随本批改动变化（CI 上正常）。
> 2026-10-09 OCR 置信度门控批新增 8 例（纯文本路径置信度标档 / 填单门控矩阵 / 大写金额解析 / 大写互验扩展至纯文本路径），内联 134 → **142**；
> 同日新增评测 harness `tests/ocr_eval.rs`（1 例，`VOUCHER_OCR_EVAL=<基准集目录>` 门控，跑生产同款链路：增强→本地 OCR→抽取→门控填单，
> 与 2026-09 基准 102 张逐字段比对），集成 128 → **129**；
> 同日评测驱动加固新增 5 例（复合标签不截胡 / 名称类子标签剥离 / 界面噪音词拒收 / 微信「转给」模式 / 版面右邻噪音拒收——首轮评测 50 例对方实填错误全为「户名/账号/备注」类界面词），内联 142 → **147**；
> 2026-10-09 换 PP-OCRv5 模型批新增 1 例（`pinned_model_files_intact`：随包三模型逐字节 SHA256 锁定，防静默换模/损坏），内联 147 → **148**；
> 2026-10-09 用户实报修复（两栏支付页金额漏抽）新增 3 例（唯一兜底同值重复 / 两栏支付页金额几何配对 / 两栏日期右邻），内联 148 → **151**；
> **2026-10-16 侧栏收起 + 去掉分组**（用户要求）新增 3 例：内联 1 例（`sidebar_collapsed_roundtrips_as_camel_case`：默认展开 + `sidebarCollapsed` camelCase 落盘读回，
> 内联 151 → **152**）、集成 1 例（`sidebar_collapsed_persists_across_contexts`：写盘后新上下文读回，voucher_flow 42 → 43，集成 129 → **130**）、
> 前端新增 1 个文件 2 例（`composables/__tests__/sidebarCollapse.test.ts`：根属性 `data-sidebar-collapsed` 通道）；
> 同批改写 `layouts/__tests__/WorkbenchLayout.test.ts`（5 例，原分组折叠 4 例）、`__tests__/iaContract.test.ts`（9 例，新增「扁平一列」「整栏收起」「顶部让开交通灯带」三条契约）、
> `stores/__tests__/configLayout.test.ts`（7 例，原 4 例；新增收起状态落盘与预览模式只改界面）；
同日用户真机走查两次改位置并复跑：收起开关自工具栏最左移到**侧栏底部版本行上方那一行**（整行按钮，`iaContract` 增第 9 例锁位置）、
> `.sidebar-header` 上留白改为 `calc(var(--toolbar-h) - var(--s-2))` 让开交通灯带（例数不变，仅断言）。
> **2026-10-16 界面细节打磨批**（渲染层审查后的第一批修复）新增 2 个前端文件 8 例、改写 1 例：
> `__tests__/a11yContract.test.ts`（4 例：减动效通配兜底 / 提高对比度令牌映射 / 危险 toast 断言式通道 / 窄窗收起开关文案隐藏）、
> `pages/__tests__/exportHistoryContract.test.ts`（4 例：格式列与三格式标签 / 打开按钮 title 随格式 / 批次状态「已完成」/ 过时「点击进入编辑页」已清）、
> `pages/__tests__/printCenterLayout.test.ts`（4 → 5 例：「全选筛选结果」未勾选时也不禁用）。Rust 侧本批未动（仍 **282 = 152 + 130**）。
> **2026-10-16 界面细节打磨第二批**（浮层焦点契约 + 命令面板接线 + 金额口径）新增 3 个前端文件 11 例：
> `composables/__tests__/useModal.test.ts`（4 例：首焦点 / Tab 双向回绕 / Esc 与 escape:false / 关闭归还焦点）、
> `__tests__/dialogContract.test.ts`（3 例：三个浮层都接 useModal 且声明 aria-modal / 查看器 escape:false / 命令面板按键只注册一次）、
> `__tests__/moneyDisplayContract.test.ts`（4 例：打印中心、OCR 卡片、凭证卡片、编辑器重复提示的金额都走 `fmtAmount`）。Rust 侧仍未动。
> **2026-10-16 界面细节打磨第三批**（未保存修改的离开保护，P1 中唯一会丢数据的一条）改写 1 个文件 +4 例：
> `pages/__tests__/LibraryPage.test.ts` 9 → **13 例**（改字段后点另一行先确认且「留在此页」保住草稿 / 干净时切行不打扰 /
> 路由守卫脏数据挂起导航、拒绝与放行两条路径 / `beforeunload` 脏数据取消关闭）；同批文件头补记「已实装离开保护」。
> Rust 侧未动。
> **2026-10-16 界面细节打磨第四批**（P1 剩余五条：收件箱待办行次要动作 / 搜索截断明示 / 设置第二条保存路径 / 恢复确认文案 / 帮助页）
> 新增 3 个前端文件 11 例、改写 1 个文件 +2 例：
> `pages/__tests__/inboxSearchPolishContract.test.ts`（5 例：次要动作是独立按钮且不在主按钮内 / 行容器结构 / 搜索多取 1 条只用于判断截断 /
> 截断时标题带 `+` 与下一步提示 / 恢复确认按钮不再承诺「就绪并重启」）、
> `__tests__/settingsSavePathContract.test.ts`（3 例：`withLiveAppearance` 是唯一覆盖入口 / 设置页不再内联拼 payload / 备份 Tab「测试连接」走同一 helper 并讲清会一并保存）、
> `pages/__tests__/helpPageContract.test.ts`（5 例：快捷键只列已实装 / 不列 ⌘⇧Enter 与 ⌥←→ / 入口名与侧栏一致且旧称已清 / 9 个入口都有说明 / macOS 钥匙串与侧栏收起、搜索上限已写明）、
> `stores/__tests__/configLayout.test.ts` 7 → **9 例**（`withLiveAppearance` 用运行期值覆盖草稿且不改原对象 / 预览模式原样返回）。Rust 侧未动（仍 **282 = 152 + 130**）。
> **2026-10-16 界面细节打磨第五批**（P2 前半：资料库筛选去重 / 批量改状态二次确认 / 选图入口键盘可达 / toast 去重与上限）
> 新增 1 个前端文件 6 例、改写 1 个文件 +3 例：
> `pages/__tests__/libraryPolishContract.test.ts`（6 例：资料库不再有第二份筛选行与死开关 / 空态的可点「清空全部筛选」/ 批量改状态走确认框且文案含跨页量 / 该确认框不是危险样式 / 两处拖放区都是 role=button 且 Enter 与 Space 可触发）、
> `stores/__tests__/toast.test.ts` 3 → **6 例**（连续重复提示合并为一条且文案不同不合并 / 合并时新回调覆盖旧动作 / 同屏最多 4 条超出丢最旧）。
> 同时删除已死的 `.filter-bar.advanced` 与 `.scope` 样式。Rust 侧未动（仍 **282 = 152 + 130**）。
> **2026-10-16 界面细节打磨第五批补丁**（用户实报 `configStore.withLiveAppearance is not a function`）：把侧栏外观覆盖逻辑
> 从 config store 的**方法**搬成纯函数 `composables/liveAppearance.ts`——pinia 的 store 实例按 id 缓存，dev 下改 store 源码只换定义、
> 不换实例，页面会拿到没有新方法的旧实例（生产打包与 vitest 都正常，只有运行中的 dev 客户端会炸）；store 同时补 `acceptHMRUpdate` 双保险。
> 新增 `composables/__tests__/liveAppearance.test.ts`（2 例：用运行期值覆盖侧栏宽度与收起态且不改原对象 / 运行期外观缺失时原样返回）、
> `__tests__/settingsSavePathContract.test.ts` 3 → **4 例**（新增：store 不再挂该方法、且已接 HMR）、
> `stores/__tests__/configLayout.test.ts` 9 → **7 例**（两个 `withLiveAppearance` 用例迁至上述新文件）。Rust 侧未动（仍 **282 = 152 + 130**）。
> **2026-10-16 深色侧栏材质对比度批**（用户真机反馈「深色下侧栏半透明层对比度不太行」）：`src/styles/tokens.css`
> 深色 `--bg-sidebar` 不透明度 0.35 → **0.94**（浅色侧保持 0.28 不动——同一轮用户明确要「看得到玻璃」），
> 深色主题块与 `@media (prefers-color-scheme: dark)` 兜底块两处同步；`__tests__/a11yContract.test.ts` 4 → **5 例**
> （新增：深色侧栏不透明度 ≥0.85、浅色侧 ≤0.35，防两侧被顺手改成一样）。Rust 侧未动（仍 **282 = 152 + 130**）。
> **2026-10-16 任务中心批**（用户「再然后做任务中心」；规范 §1.5 明文要求）新增 3 个前端文件 13 例：
> `stores/__tests__/tasks.test.ts`（6 例：开任务自动展开 / 进度只对运行中生效 / 失败留原文且完成后带动作 / 已完成最多留 3 条且运行中不丢 / 清除与逐条关闭 / 空列表胶囊文案）、
> `components/__tests__/TaskCenter.test.ts`（6 例：无任务不渲染 / 确定态进度与 aria-valuenow / 未知总量走不确定态 / 完成后动作按钮执行并移除 / 最小化只收列表 / 失败显示错误原文）、
> `__tests__/taskCenterContract.test.ts`（7 例：浮层挂 App.vue / 可最小化 / 进度条两态 / 不与 toast 抢角且 z-index 低于 toast / 导入与关闭前备份接线 / 导出·OCR·增强三处接线 / store 的观察面齐全）。
> Rust 侧未动（仍 **282 = 152 + 130**）。
> **2026-10-16 侧栏瘦身 + 排行时间窗 + toast 规范对齐批**（用户点名四项）新增 3 个前端文件 11 例、改写 2 个、Rust +1 例：
> `__tests__/toastSpecContract.test.ts`（4 例：右上角 / 宽 320 与圆角 10 走 `--radius-toast` / ≤760 上限同步 / 规范表那一行同值）、
> `__tests__/insightsWindowContract.test.ts`（5 例：页面传区间 / 面板 props+watch+口径标注 / api 透传 / 命令层 / core 的 `RangeFilter` 区间优先）、
> `__tests__/iaContract.test.ts` 10 → **12 例**（新增：徽标是压在图标上的角标且 99+ 截断、左上角图标已去掉只留可拖留白）、
> `composables/__tests__/sidebarResize.test.ts` 与 `__tests__/config-defaults.test.ts` 改数值（184 / 220 / 400）、
> `__tests__/taskCenterContract.test.ts` 的 toast 角落断言改右上角。
> Rust 侧新增 `voucher_flow.rs::rankings_respect_date_range`（排行与标签统计按日期闭区间过滤、单边区间生效、**区间优先于 months**），
> 集成 130 → **131**、voucher-core 282 → **283**、总数 **286**（281 通过 + 5 ignored）。
> **2026-10-16 上下文翻张批**（用户「上一张、下一张前端实装」）新增 2 个前端文件 14 例、改写 1 个文件 +3 例：
> `composables/__tests__/neighborNav.test.ts`（8 例：位置文案三态 / 用当前 id 与列表同口径 query 取相邻张 / 未选中不发请求 /
> **在途响应不覆盖新响应** / 取数失败静默隐藏 / `clear()` 让在途响应失效）、
> `__tests__/voucherNeighborContract.test.ts`（6 例：右栏可见入口与禁用态 / ⌥←/→ 排在输入框早退之后 / 翻张上下文就是列表 `query()` 且筛选变化重拉 /
> 「保存并下一张」优先跨页 / 走 `showFocused` 安全动线 / 帮助页与规范同步为已实装）、
> `pages/__tests__/LibraryPage.test.ts` 13 → **16 例**（箭头位置与禁用态、点下一张跳到相邻张、⌥→ 同动线、改筛选重拉位置）。
> Rust 侧未动（仍 **283 = 152 + 131**）。
> **2026-10-16 真机走查收口 + ⌘⇧Enter 批**（用户「真机走查通过…去掉挂账，复核通过并下一张实装」）改写 1 个前端文件 +3 例、反转 2 处断言：
> `pages/__tests__/LibraryPage.test.ts` 16 → **19 例**（⌘⇧Enter 置「已复核」+ 保存 + 翻相邻张 / 已是已复核且无改动只翻张不写库 / ⌘Enter 不被抢且状态保持原值）、
> `pages/__tests__/helpPageContract.test.ts` 与 `__tests__/voucherNeighborContract.test.ts` 的 ⌘⇧Enter 断言由「不得出现 / 仍未实装」反转为「必须出现 / 已实装」。
> **2026-10-16 打印日报改版 + 年度报表下线批（方案 v2 定稿批次①上）**：`services/pdf.rs` 日报表格 8.5/9pt → **12pt（小四）**、
> 列宽改 A1（编号 40 / 摘要 68 / 对方 42 / **金额独立预留 40**）、行高 8/12mm、摘要折两行、两套模板共用**贪心分页**，
> 新增 3 例（`daily_layout_invariants` / `daily_pagination_never_overflows` / `summary_wraps_to_two_lines`）、
> 删除 2 例（`yearly_columns_layout_golden` 与 `voucher_flow::export_yearly_report_pdf_and_batch`，**年度汇总报表按用户决定下线**）；
> 内联 152 → **154**、集成 131 → **130**、`voucher-core` 283 → **284**、总数 **287**（282 通过 + 5 ignored）；前端未动。
> **2026-10-16 凭证关联 / 事项组数据层（方案 v2 批次②上）**新增 `tests/voucher_link_flow.rs` **4 例**：
> 关联归一化+幂等+双向可见+审计留痕（建/解都追加、解除幂等）、删凭证级联清关联但**审计留痕独立存活**、
> 事项组建/加成员幂等/顺序/移出/按凭证查组/删组级联、**老库升级安全**（四张表按需补齐且凭证一张不少）；
> 另把此前**漏登记**的 `dup_decisions` / `ocr_layouts` 补进 `voucher_flow.rs` 的表清单断言。
> 集成 130 → **134**、`voucher-core` 284 → **288**、总数 **287 → 291**；前端当时未动（`client.ts` 仅加类型与 10 个 invoke 封装）。
> **2026-10-16 批次②下（右栏 UI + 「未被佐证」筛选）**：新增 `tests/voucher_link_flow.rs::unlinked_filter_matches_only_vouchers_without_links_or_groups`
> （未被佐证＝无任何关联且不在任何组；`unlinked: false` 只筛已有佐证；解除关联后回到未被佐证；`None` 不筛）
> → 集成 134 → **135**、`voucher-core` 288 → **289**、总数 **291 → 292**；
> 前端新增 `__tests__/voucherRelationContract.test.ts` **5 例**（右栏两区块挂 `shown.id` 且走 `focusFromLink` /
> 关联区块模板不得出现「合计」（关联 ≠ 抵消）/ 组内合计必须标注「派生值」/ 10 个命令名一一对应 /
> 「未被佐证」控件+URL 回显+清空三处都在）→ 前端 **50 文件 296 用例**。
> **2026-10-16 批次②收尾（P1′ 无图凭证）**：`voucher_link_flow.rs` 新增
> `memo_voucher_without_image_is_allowed_and_does_not_break_flows`（无图凭证＝**没有附件**的说明条目：
> 编号自动生成、列表可见、缩略图缺席、金额留空不参与合计、日报照样出且批次张数不受影响、
> 能被「未被佐证」筛到）→ 集成 135 → **136**、`voucher-core` 289 → **290**、总数 **292 → 293**；
> 前端 `voucherRelationContract.test.ts` 5 → **7 例**（新增：说明条目入口存在且不走导入路径 / 列表对无图凭证有占位图标）
> → 前端 **50 文件 298 用例**。
> **2026-10-16 批次③（打印默认带佐证）**：新增 `tests/print_appendix.rs` **1 例**
> （日报附带「相关凭证清单」页：关掉＝1 页、默认开＝+1 页、**批次张数只数主凭证且相关凭证不进 `export_items`**、
> 当天无关联则不加页、清单超 24 行继续分页、另存 CSV 且最后一列显式写「否（仅参考）」；
> 无开关时不写 CSV）→ 集成 136 → **137**、`voucher-core` 290 → **291**、总数 **293 → 294**；
> 前端 `voucherRelationContract.test.ts` 7 → **8 例**（打印中心「附带相关凭证清单」开关**默认开**）→ **50 文件 299 用例**。
> **2026-10-16 批次①b（删「单份 PDF」）**：Rust 删卡片版式（`pdf::generate` / `draw_card` / `PdfInput` /
> `PdfOptions.card_style|columns` / `export_vouchers_pdf` / `export_with_defaults` / `images_of` / `print.card_style|columns|group_by_day`）
> 与 `export_pdf` 命令；`spike_a_print` 5 → **1 例**（保留日报样张 + `report.json`，卡片断言删除）、
> 4 处把"单份导出"当载体的 E2E 改走**日报导出**（`enhance_e2e` 3 + `voucher_flow`/`ocr_flow` 各 1）→
> 集成 137 → **133**、`voucher-core` 291 → **287**、总数 **294 → 290**；前端删 `VoucherCard.vue` 及其测试、
> `moneyDisplayContract` 减 1 例 → **49 文件 292 用例**。
> **2026-10-16 右栏编辑器重设计批（B 批，用户点名的四处 + 分区重构）**新增
> `__tests__/editorRedesignContract.test.ts` **6 例**：关系与组插在核心字段之后、识别结果之前（含 `#relations` 插槽）；
> 识别结果/修改历史经 `CollapsiblePanel` 且**默认折叠**、折叠态带徽标；两个区块控件同为一行（flex nowrap + 窄栏媒体查询折行）；
> 附件操作行 `flex-wrap: nowrap` 且未展宽收成纯图标；未保存状态提到右栏头部（`dirty` 事件驱动）；
> 表单高频前置（摘要→日期→金额→状态）且只读编号行移出、备注自适应、操作条吸底 → 前端 **50 文件 298 用例**。
> **同日补记（按钮与输入框同高）**：用户截图反馈「按钮和输入框大小不一致」——根因是行内按钮用了 `.btn-sm`
> （高 `--control-h-sm` = 26px）而 `.input` 是 `--control-h-md`（32px）；两个关联区块的建立行改为显式 grid
> （类型/搜索/搜索按钮同排 + 说明独占下一行铺满，不再截断），行内按钮一律 `.btn`；顺带排查同类问题并修
> 搜索页「清除筛选」（同排整排 `.input`）。契约测试 6 → **7 例**（新增「与输入框同排的按钮一律 md」）→ **50 文件 299 用例**。
> **同日再补（状态分段按钮 + 日期/金额条件并排）**：用户定「状态改为分段按钮，便于操作」；
> 「日期和金额要不要并排，根据页面的控件利用率决定」。实装：状态行由 `<select>` 改为 `role="radiogroup"`
> 的四个按钮（草稿/已复核/已导出/已归档，`aria-checked` + Roving tabindex + ←/→ 切换）；
> 日期+金额合并为一行 `.ed-pair`，**展宽档两列、常规档堆叠**（测算：常规档值格 ≈212px，并排后每格 ≈100px
> 低于原生日期框 ~130px 的可用宽度；展宽档值格 ≈452px，并排每格 ≈222px 富余）。
> 契约测试 7 → **9 例**；`LibraryPage.test.ts` 的状态交互由 `setValue` 改「点分段按钮」→ 前端 **50 文件 301 用例**。
> **2026-10-17 补（对方账户+收支方向同排 / 标签改方向 / 对齐修正）**：用户「日期/金额标签与输入框未对齐；
> 标签和对方账户也做并排；标签改为收支方向（只用标签表示金额正负），可用分段按钮代替输入框」——
> 实装：① 成对行外标签改为与子标签**同一行**（去掉 `margin-top`）；② 对方账户与**收支方向**按同一套
> 成对规则并排；③ 原自由文本「标签」输入框改为 `role="radiogroup"` 的 **未标 / 收入 / 支出** 分段按钮，
> 值写进 `tags`（**非方向旧标签原样保留**，并在下方小字只读展示 `其他标签：…`，不静默丢数据）。
> 契约测试 9 → **11 例**；`LibraryPage.test.ts` 的标签交互由 `setValue` 改「点 支出」→ 前端 **50 文件 303 用例**。
> **2026-10-17 收⑦（「标签」措辞全应用统一为「收支方向」）**：Rust 新增
> `voucher_link_flow.rs::direction_none_filter_matches_vouchers_without_income_or_expense_tag`
> （「未标」＝标签里既无收入也无支出；`tags` 精确匹配收入/支出；**非法 JSON 兜底视为未标且查询不报错**）→
> 集成 133 → **134**、`voucher-core` 287 → **288**、总数 **290 → 291**；前端：列表与打印中心的标签筛选改
> **下拉**（全部/收入/支出/未标）、洞察按钮改「按收支方向」、仪表盘卡片与导出表头改「收支方向」、
> 契约测试 11 → **13 例** → 前端 **50 文件 305 用例**。
> **2026-10-17 方案 A（图片与字段并排 + 标签移到输入框上方）**：用户确认 A 及三项前提后实施——
> `VoucherEditor.vue` 改两列外壳（`.editor-main`，展宽档 图片|字段）+ 字段改**标签在上**（`.ed-field`）、
> **取消两组并排**（`.ed-pair*` 全部退休）、`LibraryPage.vue` 的 `.split--wide` 右栏下限 560 → **720px**；
> **契约改写（不是放宽）**：`components/voucher/__tests__/voucherEditorLayout.test.ts` 由「一条标签列」
> 改为「单列堆叠 / 标签在上 / **不得出现 `max-content` 标签列、`ed-row`、`ed-pair`**」三条，
> `__tests__/editorRedesignContract.test.ts` 的 4 条并排断言改写为方案 A 断言。
> **用例数不变**（前端仍 **50 文件 305 用例**；Rust 未动 **291**）。
> **2026-10-17 竖图预览 + 常规档容器查询（同一批追加）**：`base.css` 凭证预览框改竖向
> `aspect-ratio: 10/22`、`max-height: 420px`，并把 `.att-card img` 的 `object-fit` 由 **cover 改 contain**
> （原来会把长截图上下裁掉）；`.editor` 加 `container-type: inline-size` +
> `@container (min-width: 380px)` → **常规档右栏够宽时也能"图片|字段"并排**（老 WebKit 忽略 → 退回堆叠）。
> 契约测试 13 → **15 例**（竖向预览不裁图 / 容器查询两列）→ 前端 **50 文件 307 用例**；Rust 未动 **291**。
> **2026-10-17 收⑧（筛选多选 + 面板并排 + 字段面板标题）**：四项筛选（状态/OCR/缺项/收支方向）改成
> `MultiSelect` 多选下拉；去掉「导出覆盖」与「对方账户（精确）」控件（URL 参数仍读，下钻不回退）；
> 后端新增 `VoucherQuery.statuses: Vec<String>`（SQL `IN (...)`）+
> `voucher_link_flow.rs::multi_status_filter_matches_any_of_the_statuses`（多选命中 / 单值兼容 / 空不筛）
> → 集成 134 → **135**、`voucher-core` 288 → **289**、总数 **291 → 292**；
> 右栏四个面板（相关凭证/事项组/识别结果/修改历史）2×2 并排（容器 ≥560px）、字段面板加标题「凭证字段」、
> 无翻张信息时不渲染翻张条；契约测试 15 → **16 例** → 前端 **50 文件 309 用例**。
> **2026-10-17 线上缺陷修复（关联凭证无法完成）**：`RelatedVouchers.vue` 的「说明」输入框漏了 `rel-note` 类
> → 它落在网格第 2 行第 1 列，把 `auto` 列撑到约 400px，**中间的关键词输入框被挤成 0 宽**（看不见/点不到），
> 用户反馈"没有位置可以关联其他凭证"。修复：补类 + 搜索空结果给明确提示；
> 新增**组件动线测试** `components/voucher/__tests__/relatedVouchers.test.ts`（3 例：控件齐全且说明独占整行 /
> 输入→搜索→点候选→调 linkVouchers / 搜不到给提示）+ 契约 1 例（说明必须带 rel-note）
> → 前端 **51 文件 313 用例**；Rust 未动 **292**。
> **2026-10-17 第二次塌陷修复 + 合计行重叠修复**：①「建立关联」的说明行**又**挤掉关键词框（这次表现为
> "两个搜索"按钮）→ `.rel-pick` 从 grid 改**两行 flex**（`.rel-pick-row` 放三件、说明在行外）；
> ② 日报合计行「张数」原先右对齐到"右边界 − 2mm"，12pt 下与金额叠在右下角 → 改为**金额左侧 6mm**，
> 并抽出纯函数 `total_line_x()` + 单测 `total_line_labels_do_not_overlap`（三组大额样例断言不重叠、不越界）；
> 另用 PyMuPDF 对真实 PDF 抽样核验：`44 张` 结束于 485.2pt、金额起于 502.1pt（间隙 5.96mm，无重叠）
> → 单测 **+1**、Rust 总数 **292 → 293**（voucher-core 290 = 155 单元 + 135 集成）；前端未变 **51 文件 313 用例**。
> **2026-10-17 列表筛选栏整理**：三个复选框（金额未填 / 对方未填 / 未被佐证）合并为一个「**缺项**」下拉
> （三者互斥；URL 回显仍接受 `amountEmpty` / `counterpartyEmpty` / `unlinked` 三种旧参数）、
> 筛选栏 **吸顶**（滚动列表与编辑器时不动）、去掉右侧「N 张」、列表 **每页 10 条**（`pageSize = 10`，
> 分页控件自动跟随）。契约：`voucherRelationContract` 的「未被佐证」一条改写为下拉口径、
> `libraryPolishContract` **+1 例**（吸顶/缺项下拉/无张数/每页 10 条）→ **50 文件 308 用例**；Rust 未动 **291**。
> Rust 侧本批未动（仍 **290**）。
> Rust 侧未动（仍 **283 = 152 + 131**）。
> 前端合计数 **49 文件 291 用例**（2026-10-16 当日轨迹：43 文件 257 → 清除死代码批净减 17（删 `dirtyGuard` 9 / `neighborNav` 12 / `VoucherNavBar` 3，新增 `terminologyContract` 3 与 `deadCodeContract` 1）→ 42 文件 240 → 任务中心批 +19 → 45 文件 259 → 侧栏瘦身 / 排行时间窗 / toast 规范对齐批 +11 → 47 文件 270 → 上下文翻张批 +18（含 `neighborNav` 回归的 8 例）→ 49 文件 288 → 真机走查收口 + ⌘⇧Enter 批 +3 → **49 文件 291**；更早 41 文件 247 / 38 文件 232 / 35 文件 217）。
> 计数口径：`cargo test --workspace --no-fail-fast -- --include-ignored` 实际产出（**281 通过 + 5 `#[ignore]`**（含上述新 2 例）= 286）。
> 下表逐条映射以 G1 时点为准，未随版本滚动更新；
> **H 节「微信监听」对应功能已于 v0.7.x 移除（提交 50d2adb），该组用例已删除**，不再作为验收项；
> 单测名 `schema_creates_seven_tables` 已演进为 `schema_creates_eight_tables`（voucher_flow.rs），
> `core_flow` 测试文件已改组为 `voucher_flow.rs`；本表 I 节 #38 `keyring_secret_roundtrip` **测试名不变**，
> 但 2026-09-16 起迁至独立文件 `tests/keyring_native.rs`（隔离进程级凭据后端设置，原生用例与内存后端用例不再同进程竞争）。
> 新增域（对账/期间锁/裁剪/WebDAV mock/DB 容错/**重复凭证处置**）见对应验收文档与 README。
> **v0.16 新增的两组用例**（下表未逐条展开）：`dup_review_flow.rs` 7 例覆盖
> 证据分档（同图/同对方/同摘要）、判定幂等（含反向传参归一化）、已判定不再入队与不再提示、
> 留痕删除（被删凭证 JSON + 附件清单 + 物理文件清理）、审计不随凭证删除消失、
> 封账月拒删但允许标注（事务回滚不留假留痕）、越组守卫；`dup_decisions_upgrade.rs` 1 例覆盖
> **老库升级不丢数据**（还原成无处置表的老库后重新初始化 → 凭证齐全 + 表补齐可写）。

## A. 数据库与仓储（v4.3 `db/`）

| # | 测试 | 断言语义（v4.3 对应） | 状态 |
|---|------|----------------------|------|
| 1 | `schema_creates_eight_tables` | 建库产出 8 张表 + user_version（schema.py 建表语义；G1 时 7 表，后演进为 8） | ✅ |
| 2 | `voucher_crud_roundtrip` | 凭证增查改删闭环 + 字段往返无损（voucher CRUD） | ✅ |
| 3 | `duplicate_voucher_no_rejected` | 凭证编号唯一约束：重复编号被拒（UNIQUE 语义） | ✅ |
| 4 | `update_creates_snapshot` | 修改前落快照（快照审计约定：数据是生命线） | ✅ |
| 5 | `set_status_creates_snapshot` | 状态变更前落快照（reason=status） | ✅ |
| 6 | `export_creates_snapshot_and_marks_exported` | 导出改状态前落快照（reason=export）+ 状态流转为已导出 | ✅ |
| 7 | `config_roundtrip_via_context` | 配置读写往返（config.py 语义） | ✅ |

## B. 录入与去重（v4.3 `ingestion` / `dedup.py`）

| # | 测试 | 断言语义 | 状态 |
|---|------|---------|------|
| 8 | `import_images_dedups_and_ocr_text_searchable` | 图片导入建卡 + 附件行落库 + OCR 文本可搜（ingestion 闭环） | ✅ |
| 9 | `import_batch_dedups_same_content` | 同批同内容图片只入库一次（MD5 去重，批内可见性缺陷回归） | ✅ |
| 10 | `delete_vouchers_cleans_attachment_files` | 删除凭证：附件行级联清空 + 物理文件清理 + 幂等 | ✅ |
| 11 | `local_ocr_end_to_end` | 本地 OCR 引擎端到端：加载模型 → 识别图片 → 文本落库 | ✅ |
| 12 | `ocr_cache_hits_without_network` | OCR 缓存按内容哈希命中，不重复识别（ocr_cache 表语义） | ✅ |

## C. 命名规则（v4.3 `naming.py` + naming_rules.json）

| # | 测试 | 断言语义 | 状态 |
|---|------|---------|------|
| 13 | `naming::validate_accepts_known_tokens` | 模板校验：未知令牌报错、无 {seq} 自动补、未闭合 { 报错 | ✅ |
| 14 | `naming::preview_renders` | 预览渲染：{date} 压缩为 YYYYMMDD、{seq} 三位序号 | ✅ |
| 15 | `naming_seq_skips_holes_after_deletion` | 序号跳过删除空洞（UNIQUE 碰撞回归） | ✅ |
| 16 | `update_with_blank_voucher_no_keeps_old` | 更新空白编号视为不修改（NOT NULL 语义防御） | ✅ |

## D. 搜索（v4.3 `services/search.py`）

| # | 测试 | 断言语义 | 状态 |
|---|------|---------|------|
| 17 | `search_escapes_like_wildcards` | LIKE 通配符转义：%/_ 为字面匹配不误命中全部 | ✅ |
| 18 | `ocr::extract_text_supports_common_shapes` | 云端返回多格式解析（text / data.text / result） | ✅ |

## E. 导出与 PDF（v4.3 `services/export.py` + `pdf/`）

| # | 测试 | 断言语义 | 状态 |
|---|------|---------|------|
| 19 | `export_pdf_and_batch_recorded` | 导出 = PDF 落盘 + 批次/明细记录 + 批次号冲突递增 | ✅ |
| 20 | `pdf::truncate_keeps_short_strings` | 长文本截断带省略号、短文本原样（卡片排版语义） | ✅ |
| 21 | `pdf::width_estimation` | CJK/ASCII 宽度估算（省墨排版的字符预算） | ✅ |
| 22 | `imaging::ext_and_mime` | 扩展名 ↔ MIME 映射 + 图片格式识别 | ✅ |

## F. 备份与恢复（v4.3 `webdav_backup.py`，升级为 3-2-1）

| # | 测试 | 断言语义 | 状态 |
|---|------|---------|------|
| 23 | `backup_and_restore_roundtrip` | 备份 zip 可恢复（数据库 + 配置往返无损） | ✅ |
| 24 | `backup_includes_attachments_and_drill_passes` | 附件入包 + sha256 清单 + 恢复演练通过 | ✅ |
| 25 | `tampered_backup_rejected_by_checksum` | 篡改备份被校验和拒绝（完整性防线） | ✅ |
| 26 | `secondary_dir_gets_copy_of_backup` | 异盘双写：备用份目录出现副本（3-2-1 第二介质） | ✅ |
| 27 | `unwritable_secondary_dir_warns_but_backup_succeeds` | 异盘失败不阻断主备份 + 产生告警（非阻断语义） | ✅ |
| 28 | `backup::gfs_keeps_daily_window_weekly_and_monthly` | GFS 分层保留：日/周/月各自留量正确 | ✅ |
| 29 | `backup::gfs_empty` / `gfs_zero_daily_zero_weekly` | GFS 边界：零保留配置不 panic、空列表安全 | ✅ |
| 30 | `backup::date_parsing_from_file_name` | 备份文件名日期解析（保留策略的时间轴依据） | ✅ |

## G. 调度与文件锁（v4.3 `scheduler.py` / `file_lock.py`）

| # | 测试 | 断言语义 | 状态 |
|---|------|---------|------|
| 31 | `scheduler::due_logic` | 到期判定：从未跑/刚跑/超时/坏时间戳四种分支 | ✅ |
| 32 | `file_lock::lock_acquire_and_conflict` | 文件锁获取与冲突检测 | ✅ |
| 33 | `file_lock_prevents_second_instance` | 第二实例启动被拒（并发写保护，数据是生命线） | ✅ |

## H. 微信监听（v4.3 `wechat.py`）——⚠️ 功能已移除（v0.7，提交 50d2adb）

> 本功能（微信收件夹目录监听自动入库）已随 v0.7 移除，对应测试 #34–37 已删除，不再列为验收项。
> 现存「微信」相关能力仅为**账单 CSV 对账**（reconcile，见 `reconcile_matches_and_reports_gaps`）。

| # | 测试 | 断言语义（v4.3 对应） | 状态 |
|---|------|----------------------|------|
| 34 | `wechat::settle_requires_quiet_then_two_equal_samples` | 写入稳定判定：静默期 + 尺寸双采样 | 🗑️ 已移除 |
| 35 | `wechat::new_event_resets_sampling` | 新事件重置计时与采样（持续写入不误判） | 🗑️ 已移除 |
| 36 | `wechat::stuck_or_missing_files_expire` | 消失文件超时放弃（防 pending 泄漏） | 🗑️ 已移除 |
| 37 | `wechat::empty_file_never_settles_but_expires` | 零字节占位不误报稳定 | 🗑️ 已移除 |

## I. 凭据（v4.3 `crypto.py` → keyring）

| # | 测试 | 断言语义 | 状态 |
|---|------|---------|------|
| 38 | `keyring_secret_roundtrip` | 凭据写入系统凭据库 → 新进程可读出（密钥永不落盘明文） | ✅ |

## J. G1 Spike 验证（阶段 1 退出标准）

| # | 测试 | 断言语义 | 状态 |
|---|------|---------|------|
| 39 | `spike_a_print::a4_geometry_and_pagination_exact` | G1-SpikeA 标准②③：A4 几何 + 21张/页 + 附录 4图/页 分页精确 | ✅ |
| 40 | `spike_a_print::cjk_font_embedded_with_cid_encoding` | G1-SpikeA 标准①：CJK 字体嵌入 + Identity-H 编码（无豆腐块前提） | ✅ |
| 41 | `spike_a_print::card_pages_contain_no_raster_content` | G1-SpikeA 标准④：卡片页零位图（控制区不可能混入的架构保证） | ✅ |
| 42 | `spike_a_print::write_poc_sample_and_report` | 样张 + report.json 留档（spikes/print-poc/） | ✅ |

## K. 遗留与说明

| 事项 | 说明 |
|------|------|
| `write_poc_sample_and_report` 样张复制 | PDF 被阅读器锁定时跳过覆盖（判定已由断言完成，样张仅留档） |
| WebDAV 真实服务器验证 | 上传重试/远端保留清理逻辑已实现，待坚果云/Nextcloud 实测（真机清单 §35） |
| macOS 侧 Spike A | 字体候选含 PingFang/STHeiti/Songti；待 Mac 设备按风险表「Spike 结论过期」条目复验 |
| v4.3 原始测试文件 | 源机不在本机；断言语义按开发方案 §3 功能域映射表重建，见上表「断言语义」列 |

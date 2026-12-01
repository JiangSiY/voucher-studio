# AGENTS.md — voucher-studio 仓库约定

凭证管理**纯 Web 工具**（Rust 后端 + Vue 3 前端，浏览器为客户端）。业务核心在 `crates/voucher-core`，命令层与 HTTP 服务在 `crates/voucher-api` + `crates/center-server`，前端在 `src/`。
**桌面壳（Tauri）已于 2026-11-25 批一退役**：`src-tauri/` 不存在，`tauri dev` / `tauri build` / `package-macos.sh` 均已删除，不要再照旧文档执行。
现行方案：`docs/开发方案-Web版.md`（版本记在该文件头部）；过程与证据档案：`docs/开发日志.md`。
文档冲突时按此顺序取舍：本文档 → `docs/开发方案-Web版.md` → `docs/开发日志.md` → `README.md`（**历史记录**，大量 Tauri 命令已过时，**不要照做**）。

## 目录

| 路径 | 职责 |
|---|---|
| `crates/voucher-core` | 业务核心。金额、汇总、分页等**计算必须留在这里** |
| `crates/voucher-api` | 命令层：只解包、校验、错误码映射，**零计算** |
| `crates/center-server` | HTTP 服务，默认 `127.0.0.1:8787` |
| `crates/voucher-cli` | CLI 工具 |
| `src/` | Vue 3 + Vite + Pinia + vue-router，dev 端口 5173（strictPort） |
| `crates/*/tests`、`src/__tests__` | 集成 / 契约测试 |
| `deploy/`、`scripts/` | 部署脚本、门禁与审计脚本 |

## 关键命令

**预览验证一律用开发模式，不要打包**（2026-09-27 用户要求，2026-11-25 随形态调整）：改完前端跑
`npm run dev` 看效果（热更新）；改完 Rust 需要重启服务端 `cargo run -p center-server`（默认 `127.0.0.1:8787`）。
常驻部署走 `bash deploy/install-macos.sh`（`launchd` + `tailscale serve` 提供私网 HTTPS），**没有桌面打包环节**。

```bash
npm run typecheck && npm run lint && npm run format:check && npm run test && npm run build   # 前端五门
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace --no-fail-fast -- --include-ignored            # 与 CI 同口径（含 #[ignore] 真跑）
bash scripts/guards.sh --selftest && bash scripts/guards.sh layering && bash scripts/guards.sh platform
```

**测试不得依赖桌面会话**（2026-11-25 批一教训）：任何测试若读写系统钥匙串，在没有图形会话的环境（CI、`tmux`、远程 shell）会**永久阻塞**。Rust 测试一律走文件凭据后端（`CENTER_SECRETS_FILE` 指向临时文件）或直接在测试里注入内存 `SecretStore`，**不要**让裸跑 `cargo test` 依赖外部环境变量才通过。

**本机（macOS）跑 cargo 的环境**：

- `. "$HOME/.cargo/env"`（工具链 PATH；harness 的 shell 快照会覆盖 PATH，不 source 会 `cargo: command not found`）

**已不需要 OpenCV / libclang**（2026-11-25 批二删除扫描增强与本地 Vision 后，全仓 `Cargo.toml` 已无 `opencv` 依赖，`grep -rn opencv crates/` = 0）：原先的 `PKG_CONFIG_PATH="$HOME/.local/opencv-4.10/lib/pkgconfig"`、`$HOME/lib` 下的 libclang 符号链接 与 `pkg-config --modversion opencv4` 判据**一律作废**，不要再照着准备；只有当某个 crate 重新引入 `opencv` 时才需要（届时再把本节补回）。

## 红线

- **零计算**：页数、金额、汇总、分页、体积估算都由 `voucher-core` 算好，`voucher-api` 命令层只做解包、校验、错误码映射与透传，不落任何业务计算。
- **`SCHEMA_VERSION` 慎改**（当前 4）：加列一律 `has_column` + `ALTER TABLE` 幂等迁移；**bump 会触发 v<4 的清库分支，把用户数据清空**（见 `crates/voucher-core/src/db/schema.rs`）。

## 文档纪律（四条）

1. **改动代码后**：`README.md` 与 `docs/开发方案-Web版.md` 中与之相关的数字/描述必须同步（尤其用例数、依赖版本、文件路径、功能开关）。规范类文档**以代码实况为准**直接改写；涉及历史决策处保留「（原 X，自 vY 起改为 Z）」形式，不抹演进痕迹。
2. **`docs/voucher-studio-*` 报告是时点快照**（`-health-check-*`、`-project-analysis-*`、`-fix-status-*`、`-status-audit-*`、`-audit-*` 五族）：**正文永不修改**。需要更新时只在文件头部追加「校正注记」，并在其中指向当前真源。审计报告统一命名 `docs/voucher-studio-audit-YYYY-MM-DD.md`（日期粒度，模板见 `docs/审计指南.md`）；自动核对：`bash scripts/audit.sh` 第 7.4 节按 glob 检查全部快照是否带头部注记。
3. **排版由 Prettier 统一**（挂账 #6，2026-10-18）：格式一律不手调，提交前跑 `npm run format`；门禁里 `npm run format:check` 与 typecheck/lint 并列。ESLint 只管正确性（已接 `eslint-config-prettier/flat` 关掉冲突规则），Prettier 只管排版。`.prettierignore` 排除 `docs/`、`*.md`、`package-lock.json`、`.github/` 与 shell 脚本——文档是中文散文+表格，格式化只会制造无意义 diff。
4. **用例数只有一个口径**：Rust 用 `#[test]` 静态计数（单元 = `crates/voucher-core/src`，集成 = `crates/voucher-core/tests`）。它同时出现在 `README.md` 测试命令段、`docs/验收基线/清单1-非GUI测试映射.md` 修订注记、`docs/开发日志.md` 即时条目——三处必须一致。**前端 vitest 一律写「实测」**（`npm run test` 报的「文件数 + 用例数」；2026-10-18 起不再写 `it(` 静态计数：有动态生成用例，静态数会长期差 1）。自动核对：`bash scripts/audit.sh`（见 `docs/审计指南.md`）。

## 开发日志纪律（强制）

出现以下任一时机，**必须在 `docs/开发日志.md` 末尾（即时区）追加一条**，并同步更新文末「当前挂账」表：

- 版本号 bump；过门（G1–G4）；完成一次审计/体检；CI 修复或 CI 规则变更；任何"改动源码"的批次收口。

条目固定 7 字段：**日期 / 版本·门 / 触发 / 关键提交（sha + 标题）/ 门禁证据（命令 + 结果 + run 号或日志路径）/ 产出物 / 遗留与挂账**。
历史条目为重建内容时必须标注「重建」与依据来源（tag / 提交 / 报告），不得伪装成当时的即时记录。

## 验收证据归档

真机走查（G3/G4）的截图与脚本**必须入库**，不要放在仓库外的临时目录：

- 目录：`docs/验收基线/证据/<日期>-G3-vX.Y.Z/`
- 走查结论写入独立记录表并引用这些路径；**不要**使用 `file:///` 绝对路径链接到仓库外（仓库外目录随时会被清理——`.archive-g3-step/` 等 7 个历史走查目录已全部丢失，导致 G1–G3 的证据链断裂）。

## 提交规范

- 中文 conventional commits：`feat(scope):` / `fix(scope):` / `docs:` / `test:` / `refactor:` / `chore:` / `ci:`；scope 常用 `core` / `api` / `center` / `web` / `frontend` / `test` / `ci`（`tauri` 随桌面壳退役，不再使用）。
- 一个逻辑变更一笔提交；文档与代码**分开提交**。
- 提交前确保：`git status` 无意外文件混入；上表五门 + Rust 三门 + 两道 grep 门禁通过（本地环境见上文 macOS 段）。门禁的**唯一真源**是 `scripts/guards.sh`（`bash scripts/guards.sh layering` / `platform`，`--selftest` 可自证模式有效；CI 与 `scripts/audit.sh` 都调它，不得再各自内联一份——2026-09-27 审计发现两处定义已漂移）。
- **提交前先查笔号（并行共享树，2026-11-27 起）**：`grep -c '第.*笔' docs/开发日志.md` 不足为凭（同一笔号可被两单各写一次，计数照样对得上）。改 `docs/开发日志.md` 前必须两步对照：先 `git log -1 --format=%s` 看**上一笔落在哪个号**（提交信息里都有），再 `grep -n '^## 第.*笔：' docs/开发日志.md | tail -3` 看文件末尾三笔，取两者较大者 +1 作为本次笔号。**撞号时后落笔的一方改号**（不要求对方改），并在该笔标题或正文写明撞号原因（范本：第一百九十二笔「笔号因与同期 t56 的『第一百九十一笔』撞号而后移」）。
- **提交一律带显式 pathspec**：`git commit -F /tmp/msg.txt -- <paths...>`；代码与文档分开提交（同上条「一个逻辑变更一笔提交」）。**禁止** `git commit -a`、**禁止** `git commit --amend` 配 pathspec（两者都会把共享工作树里他人未提交的改动卷进自己的提交，P1 期间已发生两次：api-dev 的 amend 卷走 core-dev 的两文件、t56 的 `baa2814` 卷走 core-dev 的 #107 销账）。本条同时落实 `docs/交接-开发执行-v1.md` 铁律⑤（提交信息走文件，避免 `-m` 里的反引号被 bash 当命令替换）——**提交机制以本节为唯一真源**，交接文档那一条只保留铁律本身，不再另开一份。
- **提交后立刻自证**：`git show --stat HEAD` 逐行核对文件清单，只允许出现本单 in-scope 的路径；再 `git show --stat HEAD | head -1` 确认提交信息是本单的。**若发现卷走了他人改动，不要 `git reset`、不要改写历史**（共享工作树里的 reset 会把别人已提交的内容一起撤掉，P1 期间 `git reset --mixed` 已伤过一次），改为**前向提交**修正：补一笔更正文档/说明提交，写明「本笔（sha）误含 X 的改动，归属见 Y」（范本：`d73e4cb` 为 `baa2814` 卷走内容补号 + 说明）。
- **推送前先 `git fetch`**，确认与 `origin/main` 的关系再推（历史上出现过"本地领先/落后各若干"的分叉情形）。

## 工作方式

- 动手前先读本文档与 `docs/开发方案-Web版.md` 相关章节；改完按上文门禁跑验证，**把实际结果（命令与输出）给用户看**，不要只说「应该没问题」。

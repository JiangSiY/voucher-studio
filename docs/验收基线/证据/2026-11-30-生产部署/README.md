# 审计修复生产部署与临时端口验收（2026-11-30）

## 1. 代码与合并

- 分支：`fix/audit-2026-11`、`-ui`、`-workbench`、`-ops` 四个堆叠 PR。
- 合并顺序：#1 → #2 → #3 → #4；`main` = `8f0c7d4`（Merge PR #4）。
- 合并前修 CI：`ocr_flow.rs` 全文件 macOS 门控、`BackupTab.vue` Prettier（`138feeb`）。
- main CI（run `46343487078`）：Rust / Frontend / Format / Dependency audit 全绿，结论 success。

## 2. 生产部署（2026-11-30 11:27）

命令：`bash deploy/install-macos.sh --no-build`（release 二进制来自 main 构建；dist 已是最新）。

| 项 | 部署前 | 部署后 |
|---|---|---|
| launchd pid | 38036 | **63083** |
| 二进制 | `0a45a1746b4a3fab`（P9） | `13fa640c9a001348`（ad-hoc 重签后） |
| 未签名目标 | — | `target/release/center-server` `1b6761d8861ca707`；与生产去除签名后仅 1 字节 Mach-O 头差异 |
| 数据目录 | `~/Library/Application Support/VoucherStudio` | 不变 |
| P2 | 0 | **0（保留）** |
| 健康 | `{"ok":true,"version":"0.25.0"}` | 同 |
| 数据库 | `vouchers 368 / documents 0` | 同（未写生产） |
| 前端标题 | — | `<title>凭证中心</title>` |
| 新 chunk | — | `WorkbenchPage-D8Y3CEmW.js`、`DataPage-CwNJ2PCr.js` |

启动日志确认：凭据后端 = `config/secrets.json`；WebDAV 密码未设置；备份加密密码未设置；
`备份未加密` warning；P2Gate 仍打印 Open（见 §5 风险）。

安全头实测：`nosniff`、`Referrer-Policy: no-referrer`、`X-Frame-Options: DENY`、
`Permissions-Policy`、CSP（`default-src 'self'; ... frame-ancestors 'none'`）。

部署前已用只读 `.backup` 快照（368 张凭证）留档；安装器自身保留 `.prev` 二进制/plist/web，
健康失败会自动回滚。

## 3. 临时端口验收（127.0.0.1:8799）

- 环境：main release 二进制 + 最新 dist；生产只读 `.backup` 快照（368 张凭证、0 documents）；
  附件目录只读复制；临时账号仅用于验收；**未写生产**。
- 结果：
  - 登录成功；`/api/auth/status` → `{"loggedIn":true,"needsSetup":false}`。
  - 工作台 12 个图表点 + 12 行数据表；标题「工作台 · 凭证中心」。
  - 数据页 1440 表格可见；768/400 卡片可见；无页面横向溢出。
  - 设置弹层打开焦点在卡片内；Esc 后焦点回到「设置」按钮。
  - `get_config`：`webdav.enabled=true` 但 `passwordSet=false`（H3 生效）。
  - `/api/asset`、`/api/download` 读 `config/app.json` 均 400；download 读 `backups` 200；
    asset 读 `backups` 400。
  - 2026-11 抄单纸导出成功；页头「本月口径：凭证」；因 `voucher_ext=0` 仅表头+合计。
  - 控制台 **0 pageerror / 0 console error**（复制附件后）。
- 截图：`workbench-1440.png`、`data-1440.png`、`data-768.png`、`data-400.png`、`login-1440.png`。

## 4. 生产验收边界

- 未登录生产（不知道当前密码，未修改密码）；生产登录页/认证状态正常，UI 验收在临时端口完成。
- 生产 WebDAV 密码仍未录入（`passwordSet=false`），云端备份会失败；需用户在设置中重新录入。
- 生产备份仍为**明文**（`backup.encrypted=false`）；需用户设置备份密码后开启加密并做恢复演练。
- `documents` 仍 0 行，P9 单据口径验收待有数据后复跑。

## 5. 遗留风险

- **Rust 依赖**：`cargo audit` 10 vulnerabilities（zip 2.4.2 含 9.1 critical、libsqlite3-sys 0.30.1 medium 等），已建 issue #5；本次未升级。
- **P2 日志误导**：`CENTER_P2_ENABLE=0` 时启动仍打印“P2Gate 已按签署授权 Open”，未打印 enabled/wired 实际状态；H4 只修了安装器保留，未改日志代码。
- **H2 备份加密**：用户决策待定；当前生产备份为明文。
- **Auto-fix**：PR 栏提示仓库未匹配本会话目录，未能开启；可在 PR 栏手动标记 Linked by Claude。

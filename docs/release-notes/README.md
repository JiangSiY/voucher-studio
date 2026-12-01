# Release 说明（`docs/release-notes/`）

每次发版前在这里放一份 `<版本号>.md`，作为 GitHub Release 的正文；`scripts/release.sh` 会**强制检查**它存在
（缺了直接拒绝发版），保证 Release 说明不会被忘掉。

约定：
- 文件名 = 纯版本号，如 `0.22.3.md`（不带 `v`）；
- 内容面向用户：本版做了什么、修了什么、装/用方法（参考历史 Release 正文）；
- **必须含「安装」一节，按纯 Web 口径写**：远端只需要 `center-server` 二进制与 `dist/`，用
  `bash deploy/install-macos.sh` 装成 `launchd` 常驻服务（`--no-build` 用已构建产物、`--uninstall` 卸载保留数据）；
  装完自检 = `curl -sS http://127.0.0.1:8787/api/health` 返回 JSON（`{"ok":true,...}`）+
  `launchctl list | grep com.center.server` 第二列为 `0`；
- **不要再写** dmg、代码签名与公证、`xattr -dr com.apple.quarantine`、`otool -L` 自检——桌面壳与打包链已于
  2026-11-25 批一退役，仓库里没有 `.app` 可装（见 `AGENTS.md`「关键命令」与 README「构建」）；
- 发布后**不要删**，它们是各版本的正式说明存档。

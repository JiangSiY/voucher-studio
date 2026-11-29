# P9 生产装机与 2026-11 抄单纸实跑（2026-11-29）

## 1. 装机前后

| 项 | 装前（P1–P7） | 装后（含 P9） |
|---|---|---|
| launchd | `com.center.server` running | running |
| pid | 51705 | **94031** |
| 二进制 | 11,173,536 B / sha256 前 16 `1d799eca38f53b6e` | **11,239,280 B / 前 16 `0a45a1746b4a3fab`** |
| 健康检查 | `{"ok":true,"version":"0.25.0"}` | `{"ok":true,"version":"0.25.0"}` |
| 前端 | 旧 `dist` | `web/assets/AccountingPage-BHhFmCcf.js` 含「本月口径」 |

命令：`bash deploy/install-macos.sh`（release 构建 1m38s；落位 + `codesign --force --sign -` +
`rsync dist → $DATA_DIR/web` + `launchctl bootout/bootstrap` + health check + `tailscale serve`）。
`SCHEMA_VERSION` 未动，仍 4；装机未改生产库结构。

## 2. 生产 2026-11 抄单纸实跑

按仓库铁律「绝不直接写生产库」，本次用生产库的**只读 `.backup` 快照**跑导出：

```bash
sqlite3 "file:$HOME/Library/Application Support/VoucherStudio/voucher.db?mode=ro" \
  ".backup '/tmp/p9-prod-snapshot/voucher.db'"
CENTER_SECRETS_FILE=/tmp/p9-prod-snapshot/secrets.json \
  cargo run -q -p voucher-core --example p9_prod_export -- /tmp/p9-prod-snapshot 2026-11
```

快照实测：`vouchers 368 / voucher_ext 0 / documents 0 / payments 0 / parties 74 / projects 63`。

产物：`exports/2026-11/抄单纸_2026-11.xlsx`（7,971 B，sha256 前 16 `f4f4d8c3d01b1d4b`），
已复制到 `~/Library/Application Support/VoucherStudio/exports/2026-11/`。

### 结果与解释

- 页头三页均为 **「本月口径：凭证」**——当月 `documents=0`，按拍板规则退回凭证兜底，
  行为符合预期。
- 但表内**只有表头 + 合计行，没有分录**：生产 `voucher_ext` 仍 **0 行**，而凭证口径的
  收款/付款/计提都从 `vouchers JOIN voucher_ext` 取数（评审 §7 已预判「首版会出空表」）。
  这不是 P9 缺陷；等新录入凭证带上 `voucher_ext`（或 `documents` 有行）后重跑即可。
- 校验页「差额（必须为 0）」为 0。

## 3. 复跑触发

- 生产出现 `documents` 行后，再跑一次 2026-11（将切到「本月口径：单据」，并出现
  「另有 N 张历史凭证未纳入」）；
- 或新凭证补齐 `voucher_ext` 后，用凭证兜底口径重跑。
- 复跑时优先走页面「导出抄单纸」（会写 `exports/<期间>/`），不要在服务运行时直接开生产库。

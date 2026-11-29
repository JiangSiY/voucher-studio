# P6+P7 生产装机独立验证（2026-11-29，t123）

**目的**：captain 已把 P6（双向对账）与 P7（月册）装到生产，但「命令是否真的注册」不能用
`grep -a`/字节匹配证明（本机对任何命令名都是 0 命中，见 §4），无会话直接 POST 又一律 401。
本单按 t53 用过的 **B 案**补证：**生产二进制副本 + 隔离数据目录 + 本地建会话**，逐条 POST 看真实的
业务码（`unknown_command` vs 正常分发），并照 t53 口径重做六项装机自证。

**边界**：不写生产库、不碰 8787 会话、不调真实 WPS；临时实例跑完即杀（8867）。

---

## 0. 结论

| # | 检查项 | 结果 |
| --- | --- | --- |
| 1 | 六项装机自证（二进制大小/时间/前 16 位 sha256、codesign、pid、health、生产库只读计数） | **通过**（§1，与 captain 报数逐项一致） |
| 2 | B 案：生产二进制副本 + 隔离库 + 本地会话 | **通过**（§2，副本 sha256 与生产逐字节相同） |
| 3 | P6/P7 命令注册 | **全部已注册**：6 条命令 5×200 + recon_compare 200（首次给不存在 CSV 得 404 `not_found`，属已分发后的业务错误）；对照 `nosuch_command_xyz` = **400 `unknown_command`**（§3） |
| 4 | `album_plan` 页数 vs 实际 PDF | **一致**：2 张凭证 → `totalPages=2`，`album_build` 产出 2 页、页脚「第 1 / 共 2 页」「第 2 / 共 2 页」（§3.3） |
| 5 | `album_build` 产物位置 | `/tmp/t123/data/exports/t123-2026-11.pdf`（隔离目录 `exports/` 下，23,122 B） |
| 6 | 生产未被写 | 复读生产库仍 `vouchers=368 / documents=0`，health 200、pid 仍 **51705**（§5） |

**装机过程如实记录**：`deploy/install-macos.sh` 的 launchd bootstrap **连续两次**报
`Bootstrap failed: 5: Input/output error`，服务一度停住（`/api/health` 连接失败），
由 captain 手动 `bootout` + `bootstrap` 后恢复（pid 51705）。**不是一次成功**。
本单只复核恢复后的最终状态，未重放装机脚本。

---

## 1. 六项装机自证（原始输出 `日志/01-prod-binary.txt`、`日志/02-prod-db.txt`）

| 项 | 实测 |
| --- | --- |
| 二进制路径 | `~/Library/Application Support/Center/bin/center-server` |
| 大小 / mtime | **11,173,536 B** / **2026-11-29 17:12:57** |
| sha256（前 16） | **`1d799eca38f53b6e`**（全量 `1d799eca38f53b6eb6e6f037eb7c5844b964ef8b05696e7f0d3fad2df4afdefe`） |
| codesign | `codesign -v` **exit 0**；`Mach-O thin (arm64)`、`flags=0x2(adhoc)`、`CodeDirectory v=20400 size=21999 hashes=681+2`、`Signature=adhoc` |
| 进程 | **pid 51705**（`pgrep -fl "Center/bin/center-server"`） |
| `/api/health` | **200** `{"ok":true,"version":"0.25.0"}`（`日志/health.json`） |
| 生产库只读 | `user_version=4`、`quick_check=ok`；**vouchers 368 / parties 74 / projects 63**；documents / payments / settlements / meters / meter_readings **全 0**；视图 6 个（`v_biz_type_role`/`v_counterparty_arap`/`v_document_status`/`v_meter_period`/`v_project_pl`/`v_station_cash`）；`documents.ledger_no`、`payments.ledger_seq`、`payments.original_no` 均在 |

读法：`sqlite3 "file:$HOME/Library/Application Support/VoucherStudio/voucher.db?mode=ro" -readonly`（全程只读）。

---

## 2. B 案工位（原始输出 `日志/03-copy.txt`、`日志/04-server.log`、`日志/05-login.txt`）

- 副本：`cp` 生产二进制 → `/tmp/t123/prodrun-center-server`，sha256 与生产**完全相同**
  （`1d799eca…defe`），即「跑的就是生产那份代码」。
- 隔离实例：`CENTER_DATA_DIR=/tmp/t123/data`、`CENTER_ADDR=127.0.0.1:8867`、
  `CENTER_WEB_DIR=<生产 web>`（只读引用）、`CENTER_SECRETS_FILE=/tmp/t123/data/secrets.json`、
  `CENTER_PASSWORD=t123-verify-2026`；`/api/health` = 200。
- 建会话：`POST /api/auth/login {"password":"t123-verify-2026"}` → **200 `{"ok":true}`**（首次设密，落在隔离库）。
- 隔离库造数：两条 `create_memo_voucher` → 200（id 1/2，2026-11-05/06，123,400 分 / 50,000 分，`draft`），
  隔离库 `vouchers=2 / documents=0 / payments=0`（`日志/06`–`08`、`日志/14`）。
  - 附带观察：`status` 枚举只接受 `draft/reviewed/exported/archived`；先传「草稿」得
    **400 `invalid_args`**「参数 newVoucher 解析失败：unknown variant `草稿`」——**这本身也证明命令已分发**
    （未知命令不会走到参数解析）。

---

## 3. 命令注册：逐条 POST（原始输出 `日志/09-commands.txt`、`10-recon-compare.txt`、`11-album-build.txt`、`12-pdf-pages.txt`、`13-unauth-401.txt`）

### 3.1 结果表

| 命令 | HTTP | 业务码 / 关键返回 | 判定 |
| --- | --- | --- | --- |
| `album_plan` | **200** | `totalPages=2`、`estimatedBytes=6000`、sections=cover 1–1 / detail 2–2、`voucherCount=2` | 已注册 |
| `album_build` | **200** | `{"bytes":23122,"elapsedMs":17,"path":"/tmp/t123/data/exports/t123-2026-11.pdf","totalPages":2}` | 已注册 |
| `recon_compare`（CSV 不存在） | 404 | `not_found`「数据未找到: CSV 不存在：/tmp/t123/none.csv」 | 已分发（业务错误，非 unknown_command） |
| `recon_compare`（真 CSV） | **200** | `rows=2 / red=2 / green=0 / yellow=0 / gray=0`，两条 `ledger_only`，`scopeNote` 正常 | 已注册 |
| `recon_claim`（dryRun） | **200** | `{"claimed":0,"conflicts":[],"noIndex":0,"skippedExisting":0}` | 已注册 |
| `document_status_bulk` | **200** | `{"missing":[1,2],"statuses":{}}`（无单据 → 全 missing，符合预期） | 已注册 |
| `biz_type_list` | **200** | `bizTypes` 21 项、`stockSubTypes` 5 项、`bizTypeRoles` 21 项、`roleLabels` 7 项 | 已注册 |
| **`nosuch_command_xyz`（对照）** | **400** | **`unknown_command`「未知命令：nosuch_command_xyz」** | 对照组生效 |

> 判据说明：**未登录**时 `require_user` 先拦，任何命令名都返回 **401 `unauthorized`**（含 `nosuch_command_xyz`，
> `日志/13-unauth-401.txt`）——所以「无会话 POST 看 404/401」区分不了命令是否注册。
> **登录后**未注册命令才返回 **400 `unknown_command`**，这才是可用的判据。

### 3.2 为什么不用 `grep -a`（`日志/16-strings-zero.txt`）

生产二进制里 `album_plan`/`album_build`/`recon_compare`/`recon_claim`/`document_status_bulk`/`biz_type_list`
的 `grep -a -c -F` **全部 0**；连**已知旧命令** `counterparty_list` 也是 **0**。
→ 命令名不以求值形式留在二进制字节里，字面量法在本机永远「看不见」，不能作为判据（与 captain 的观察一致）。

### 3.3 `album_plan` 页数与实际 PDF

- `album_plan {"month":"2026-11"}` → `totalPages=2`（1 封面 + 1 明细，2 张凭证、0 附件、汇总 0 页）。
- `album_build {"month":"2026-11","imageQuality":"shrink"}` → 文件、`totalPages=2`、23,122 B、17 ms。
- PDFKit 直读 `页数=2`，页脚：`2026-11 第 1 / 共 2 页`、`2026-11 第 2 / 共 2 页`（`日志/12-pdf-pages.txt`）。
- 观察（如实记）：`estimatedBytes=6000` 比实测 23,122 B **低 3.9 倍**——`estimateBasis=source-bytes`
  且 0 附件时按 2 个文本页 ×3,000 B 计；小册子里字体/字库/结构开销占比高，估算只在「附件为主」的月份才准
  （2026-10 真实月册偏差 −0.14%，见 `../2026-11-29-P7月册/列宽修复/README.md` §5）。这是估算口径的已知边界，不是注册问题。

---

## 4. 六项自证与 B 案的关系

六项自证证明「装的是哪份二进制、跑起来的进程是谁、库是什么状态」；B 案证明「这份二进制里 P6/P7 命令确实能分发」。
两者合起来才能回答「P6+P7 到生产了吗」——缺任一环，都只能算间接推断。

---

## 5. 生产未被写（`日志/15-prod-db-after.txt`）

临时实例全程用 `/tmp/t123/data`，结束后复读生产：
`vouchers=368`、`documents=0`；`/api/health` 200；pid 仍 **51705**（未重启、未被本单影响）。
临时实例 8867 已 kill，`/tmp/t123` 内的 PDF 与副本留在本机未入库。

---

## 6. 复现

```bash
BIN="$HOME/Library/Application Support/Center/bin/center-server"
cp "$BIN" /tmp/t123/prodrun-center-server
CENTER_DATA_DIR=/tmp/t123/data CENTER_ADDR=127.0.0.1:8867 \
CENTER_WEB_DIR="$HOME/Library/Application Support/VoucherStudio/web" \
CENTER_PASSWORD=t123-verify-2026 CENTER_SECRETS_FILE=/tmp/t123/data/secrets.json \
  /tmp/t123/prodrun-center-server &
curl -s -c cookies.txt -X POST http://127.0.0.1:8867/api/auth/login \
  -H 'content-type: application/json' -d '{"password":"t123-verify-2026"}'
curl -s -b cookies.txt -X POST http://127.0.0.1:8867/api/cmd/album_plan \
  -H 'content-type: application/json' -d '{"month":"2026-11"}'
curl -s -b cookies.txt -X POST http://127.0.0.1:8867/api/cmd/nosuch_command_xyz \
  -H 'content-type: application/json' -d '{}'      # 期望 400 unknown_command
```

`cmd.sh`（批量 POST 包装）与 `pgcount.swift`（PDFKit 页数/页脚）随证据入库，可直接复用。

---

## 7. 未做与限制

1. 未重放 `deploy/install-macos.sh`（captain 已手动恢复；本单只验最终状态）。
2. 未对生产 8787 发任何 `/api/cmd` 调用（无生产口令，且写类会改生产数据）。
3. 未调真实 WPS（`recon_claim` 只跑 dryRun，隔离库无 `wps_links`/`wps_record_index` 数据）。
4. 未测 `album_build` 的 `original`/9 宫格等分支（与本单目的无关，t116/t118 已测）。
5. 生产前端 assets 与 `dist` 的逐文件 sha256 由 captain 核过；本单未重复（不改变结论）。

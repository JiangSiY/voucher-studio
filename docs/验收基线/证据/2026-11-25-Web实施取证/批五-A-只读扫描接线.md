# 批五-A：按签署授权加载 P2Gate + 每日 22:00 一轮只读扫描

> 证据日：2026-11-26。授权依据：同目录《长期只读授权确认单.md》第六节，用户本人于
> 2026-11-25T22:27:00Z 签署（file_id `Egynh1PRpxMFFnV5FZ1vxxAyznRrPuVmh`、所有表与字段、
> 每日 1 轮 22:00）。本文件只记实测事实，不含签署结论。

## 一、为什么要改

签署前 `P2Gate` 是**写死 Closed** 的两处硬编码：

- `crates/center-server/src/main.rs:168` 把 `P2Gate::Closed` 传给 `jobs::scan_loop`；
- `crates/voucher-api/src/wps_p2_web.rs:29` `fn current_gate(_ctx) -> P2Gate { P2Gate::Closed }`。

也就是说，即使授权单签了，服务端也永远只打印「WPS 扫描跳过：P2Gate=Closed」，绝不发网。

## 二、改成了什么（提交 `561f205`）

| 层 | 变化 |
| --- | --- |
| `voucher-core::services::wps_p2` | `P2Grant.long_term`；`load_long_term_grant` 逐项校验 file_id / signed_by / signed_at / daily_rounds=1 / daily_time=22:00 / sheets / page_size / max_total_requests，任一不符即拒绝；`run_long_term_round` 只走 `P2ReadOnlyEntry`（`list_records`） |
| `voucher-api::wps_p2_web` | `GateLoad` + `load_gate`/`current_gate`；`status` 返回真实 Open/Closed 与来源；扫描按 gate → 接线 → 预算三级判断，缺 token/state 才报 `p2_not_wired` |
| `center-server::jobs` | 每日 22:00–22:15 窗口、一天一轮（从 logbook 恢复日期，重启不重跑）、失败/429 当日停止、每轮写 logbook（查询数 / 记录数 / 预算上限） |
| `deploy` | plist 模板与 installer 增 4 个变量：`CENTER_P2_ENABLE`（默认 0）、`CENTER_P2_GRANT`、`CENTER_P2_TOKEN_FILE`、`CENTER_P2_STATE_DB` |

授权文件落在数据目录（不进仓库）：`~/Library/Application Support/VoucherStudio/config/p2_grant.json`，
其中 `signed_by` / `signed_at` 直接抄自授权单第六节；`sheets` 为「3 单据」「4 资金流水」及比对所需最小字段。

## 三、实测证据

| 证据 | 结果 |
| --- | --- |
| `cargo fmt --all --check` | 通过 |
| `cargo clippy --workspace --all-targets -- -D warnings` | 0 warning（仅 upstream `proc-macro-error2` future-incompat 提示） |
| `env -u CENTER_SECRETS_FILE cargo test --workspace --no-fail-fast` | **35 组 592 passed / 0 failed / 2 ignored**（基线 585 + 新增 7） |
| 生产启动日志（23:48，首次带授权部署） | `P2Gate 已按签署授权 Open：signed_by=用户本人（长期只读授权确认单 v0.1，2026-11-25） signed_at=2026-11-25T22:27:00+00:00 tables=[3, 4] daily=22:00` |
| 调度日志 | `WPS 扫描调度：下一次 22:00（79880 秒后）` |
| 窗口保护 | 在隔离实例（8790）手动调用 `wps_p2_scan` → `{"error":{"code":"P2_E_WINDOW","message":"P2_E_WINDOW: 当前时间不在签批执行窗口内，已拒绝"}}`。**未发生任何真实请求**，这是窗口与「每日一轮」按授权生效的正向证据 |
| 保护未削弱 | 只读动作仍仅 `list_records`；单轮 ≤3、整场 ≤8；`P2Action::parse` 仍拒 create/update |

## 四、尚未发生、需等到 22:00 的一步

**首次真实读取尚未执行**：授权书写的是每日 1 轮 22:00，部署时（23:48）已过当日窗口，
按「一天一轮、不补跑」纪律，首次真实读取将在 **2026-11-26 22:00–22:15** 自动发生。
届时应产出：

1. logbook 一行 `kind=wps_scan`，含实际查询数与记录数；
2. `p2_scan_state.db` 内的轮次记账；
3. 台账侧真实行数 / 键字段名（C2-11、C2-12 的收官证据，替换 2026-11-25 的 `get_schema` 口径）。

## 五、已知限制（如实登记）

1. **窗口策略（2026-11-26 用户拍板：允许当日补跑一次）**：22:00 到点后，当天内任意时刻只要还没跑过就补跑一次；一天仍只跑一轮。机器睡过 22:00 但当天醒来仍会补跑；若跨到次日才醒，则当天这一轮放弃，等下一个 22:00。
2. **每表只读首页**：`page_size=50` 且 cursor 不持久化，长期轮次不会翻完整表；全量核对仍需 CLI 或更大预算。
3. **授权范围比实现宽**：签署单写「所有表和所有字段」，实现当前只覆盖 `3 单据` / `4 资金流水` 与比对最小字段（更窄＝更安全）；扩表需改 `load_long_term_grant` 的白名单。
4. **token 是长期凭据**：`config/p2_token`（0600）取自本机 `~/.dsh/dsh-wps.json`，有效期至 2027-10 左右，到期或换账号需重新放置，否则 22:00 会以失败结束当日。

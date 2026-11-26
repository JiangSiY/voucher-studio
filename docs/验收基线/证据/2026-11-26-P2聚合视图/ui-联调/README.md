# 核算页真联调（t28）—— 临时服务 + 真浏览器 六项核对

- 任务：**t28 P2-4b 核算页真联调**（attempt 2），2026-11-26 14:56–15:06 跑完。
- 基线：`9c98fd5`（t25 命令层收口，六条聚合/白名单命令已注册）。
- 原则：**不碰生产库、不碰 8787**；临时数据目录与临时端口，全部命令走 HTTP，不是 mock。
- 同目录另有 `01-arap-all.png`…`04-station.png`，属 `c97b879`（P2-5 验收取证）的走查截图，**保留未动**；
  本轮证据一律用带语义后缀的新文件名（`-74rows` / `-3rows` / `-no-electricity` / `-cash` / `06`…`07`）。

## 1. 环境（可复现）

```bash
# 二进制（临时 target，不写仓库）
CARGO_TARGET_DIR=/tmp/p2-ui-target cargo build -p center-server        # exit 0，1m18s

# 临时库 + 临时端口；密码只在临时文件里
CENTER_DATA_DIR=/tmp/p2-ui/data \
CENTER_ADDR=127.0.0.1:8796 \
CENTER_PASSWORD=p2uipass123 \
CENTER_SECRETS_FILE=/tmp/p2-ui/secrets.json \
CENTER_WEB_DIR=/Users/apple/Downloads/开发/voucher-studio/dist \
  /tmp/p2-ui-target/debug/center-server

curl -s http://127.0.0.1:8796/api/health                       # {"ok":true,"version":"0.25.0"}
curl -s -X POST -d '{"password":"p2uipass123"}' \
  -H 'Content-Type: application/json' http://127.0.0.1:8796/api/auth/login   # {"ok":true}
```

浏览器：Chromium（playwright MCP）→ `http://127.0.0.1:8796/#/accounting-views`，未登录会跳
`/#/login?next=/accounting-views`，用上面的临时密码登录。

## 2. 最小数据集（全部用种子里的真实对象/项目码，金额单位：分）

| 造数 | 内容 | 命令 id |
|---|---|---|
| 应收（工程款） | `100000`，对象 `08-001` 蒋永辉，项目 `GY-2026-001` | `doc-18eb85fc2ec42958-0` |
| 收款 ×2 | `60000` + `40000`，各自全额核销上面那张 → 已结清 | `pay-18eb85ff28cbfaf0-5`、`pay-18eb85ff2994e870-7` |
| 电费应收 | `30000`，对象 `07-001` 国网博野，项目 `ZC-2026-001` | `doc-18eb85fc2fb0b7f0-1` |
| 成本（材料） | `60000`，对象 `08-001`，项目 `GY-2026-001` | `doc-18eb85fc30a3ce68-2` |
| 只有成本的项目 | `50000`，对象 `05-001` 保定立旺，项目 `GY-2024-001` | `doc-18eb85fc3188db20-3` |
| 不挂对象不挂项目 | `50000` 应收，`partyCode=""`、`projectCode=""` | `doc-18eb85fc32583528-4` |
| 电站现金流 | 进账 `50000`、出账 `20000`，都挂项目 `ZC-2026-001` | `pay-18eb85ff2a6da8b8-9`、`pay-18eb85ff2b802e10-a` |
| 下钻用凭证 ×2 | 客户「蒋永辉」「甲方」各一张（数据页是**凭证**列表，不是单据） | id 1、2 |

手算基准（先算再比对，不拿实现结果当基准）：

- 往来：08-001 应收 100000/已收 100000/未收 0，应付 60000/未付 60000 → 净 −60000；
  05-001 未付 50000 → 净 −50000；07-001 未收 30000 → 净 +30000；应收未结合计 30000、应付 110000。
- 合计：未挂对象应收 1 张、未挂应付 0 张、未挂项目 1 张、净额 −80000。
- 项目毛利：GY-2026-001 收入 100000 − 成本 60000 = 40000（4000bp）；GY-2024-001 0 − 50000 = −50000（毛利**率** NULL）；
  ZC-2026-001 收入 0、成本 0（**电费不进毛利**）。
- 电站：ZC-2026-001 电费应收 30000 / 已收 0 / 缺口 30000、进账 50000、出账 20000、项目成本 0、回本率 NULL。

## 3. 六项核对（逐条有截图或输出）

| # | 核对项 | 结果 | 证据 |
|---|---|---|---|
| ① | 三段数据与手算一致 | ✅ 往来 74 行（非零 3 行：+/300、−500、−600，净 −800）；项目 63 行；电站 63 行 | `01-arap-74rows.png`、`03-pl-no-electricity.png`、`04-station-cash.png`、`命令输出.txt` §1–§4 |
| ② | 电费不出现在项目毛利收入 | ✅ 毛利页 ZC-2026-001 收入 0.00、成本 0.00；整个毛利页文本里**没有** `300.00`；页签提示「收入只含工程款/并网款；电费不进这里」 | `03-pl-no-electricity.png`、`命令输出.txt` §3 |
| ③ | 底部「未挂往来 N 张 / 未挂项目 K 张」与造数对得上 | ✅ 「未挂往来对象的单据 1 张应收 0 张应付 · 未挂项目的单据 1 张 · 未结净额合计（全部对象）−800.00」 | `02-arap-footer-3rows.png`、`命令输出.txt` §2 |
| ④ | 抽屉开合与 Esc | ✅ 点行开 `[role="dialog"]`（蒋永辉：应收 1,000.00/已收 1,000.00/未收 0.00、应付 600.00/未付 600.00、单据 1/1、底部「在数据页查看相关凭证」）；按 Esc 后 `document.querySelector('[role="dialog"]')` 为 `null` | `05-drawer-open.png`；Esc 后 `dialogAfterEsc: false` |
| ⑤ | `?counterparty=` 下钻落到数据页且筛选生效 | ✅ 抽屉里点「在数据页查看相关凭证」→ `#/data?counterparty=蒋永辉`；请求体 `{"page":1,"pageSize":50,"sort":"date_desc","counterparty":"蒋永辉"}`；列表「共 1 条」（不筛是「共 2 条」），筛选面板自动展开且「对方」= 蒋永辉 | `06-data-no-filter-2rows.png`、`07-data-drill-filtered-1row.png`、本节 §4 |
| ⑥ | `meter_period_list` 报 `not_implemented` 时页面不乱 | ✅ 命令层：HTTP 400 `{"error":{"code":"not_implemented","message":"未实现: meter_period：P3 建表后开放"}}`（不是空数组、不是 500）；页面**不调用**该命令（只用 4 条聚合 + `biz_type_list`），74 行照常渲染、无 `.av-error`；控制台唯一一条 error 是本条探针自己 fetch 的 400 | `命令输出.txt` §6 |

补充实测（同一环境）：`onlyUnsettled=true` → 3 行；`onlyWithActivity=true` → 项目 2 行、电站 3 行；
页面勾「只看未结清」后往来表 74 → 3 行（见 `02-arap-footer-3rows.png`）。

## 4. 本轮修的前端缺陷（1 处，6 行）

`src/pages/DataPage.vue` `seedFiltersFromQuery()`（约 929–936 行）：下钻时把 URL 参数落成**生效筛选**后，
同时 `filterOpen.value = true` 展开筛选面板。

- 改前：筛选确实生效（后端过滤，列表 1 条），但面板是收起的，页面上看不出「为什么只剩 1 条」，像数据丢了；
- 改后：面板自动展开，「对方」输入框里就是 `蒋永辉`，用户可直接改/重置；
- 只改这一处，未改筛选语义（仍是后端过滤，前端零过滤），未改 URL 保留策略。

## 5. 观察项（本轮不改，交队长判断）

1. 金额列显示 `300.00` 无 `¥`：页面副标题已声明「金额按「元」显示（后端给整数分）」，且 `fmtAmount` 是
   `moneyDisplayContract` 指定的唯一格式化入口，本轮**不动**。
2. 未挂合计文案「1 张应收 0 张应付」可读但略挤，若改文案需同步 `src/pages/__tests__/accountingViews.test.ts`
   的断言，本轮不动。
3. 往来表默认渲染全部 74 个对象（零余额占多数）：属设计选择（未挂/零余额也要可见），可用「只看未结清」收敛。

## 6. 门禁

主工作树在本轮跑门禁时红了 1 条，**与本改动无关**：别人未提交的
`crates/voucher-api/src/lib.rs:515-516` 新增了 `party_category_list` / `project_type_list` 两个 dispatch 分支，
而 `src/api/__tests__/invoke-contract.test.ts` 要求前端 1:1 封装（`client.ts invoke 133 / dispatch 139`）。

因此按 `9c98fd5` 开干净 worktree（`/tmp/t28-clean`），只把本轮改的 `src/pages/DataPage.vue` 放进去实跑：

```
npm run typecheck   → exit 0
npm run lint        → exit 0
npm run format:check→ All matched files use Prettier code style!
npm run test        → Test Files 58 passed (58) / Tests 351 passed (351)
npm run build       → ✓ built in 1.52s（DataPage-1dYsqGzs.js 93.22 kB / gzip 31.15 kB）
exit=0
```

Rust 侧本轮零改动，未跑 `cargo test`。

## 7. 文件清单

| 文件 | 内容 |
|---|---|
| `命令输出.txt` | 5 条聚合命令的原始数值、`meter_period_list` 的 400 错误体、过滤开关行数 |
| `01-arap-74rows.png` | 往来应收应付：74 行、表头 9 列、「只看未结清」未勾 |
| `02-arap-footer-3rows.png` | 勾「只看未结清」后 3 行 + 底部合计（未挂 1/0/1、净 −800.00） |
| `03-pl-no-electricity.png` | 项目毛利：GY-2026-001 1,000.00 / 600.00 / 400.00 / 40.00% |
| `04-station-cash.png` | 电站电费：ZC-2026-001 电费 300/0/300、进账 500、出账 200、回本率「—」 |
| `05-drawer-open.png` | 抽屉打开（蒋永辉明细 + 下钻按钮） |
| `06-data-no-filter-2rows.png` | 数据页无筛选：共 2 条 |
| `07-data-drill-filtered-1row.png` | 下钻后：共 1 条 + 筛选面板展开（对方=蒋永辉） |

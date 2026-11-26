# P2 终验复跑（t32）

- 执行：verifier（独立复跑，未采信 t30/t31/t28 的自述）
- 日期：2026-11-26
- 基线：HEAD `35868bcc22fdafef45feebd641a486fb0abd7157`（`docs: t31 前端契约修复收口——字典上屏、typeCode 实点取证与第一百七十五笔`）
- 工作树：开跑前 `git status --porcelain` **0 行**（干净）；本目录仅为新增证据，`crates/`、`src/`、`scripts/`、`README.md` 零改动
- 依据：t30 代码 `23d8779`、t31 代码 `58d72b3`、t28 代码 `e224ed5`（均在上述 HEAD 祖先里）

本目录只回答两件事：**数据层是否全部通过**、**页面契约层是否全部通过**。签收由用户决定，本文不写签收结论。

---

## 1. 门禁 14 项（干净树实跑）

原始日志见 [`日志/门禁汇总.txt`](日志/门禁汇总.txt) 与同名各门日志，逐条 exit 码与耗时如下（`2026-11-26T15:25` 起跑）：

| # | 门 | 命令 | exit | 实数 |
|---|---|---|---|---|
| 1 | 前端类型 | `npm run typecheck` | 0 | 无输出（`vue-tsc --noEmit` 通过） |
| 2 | 前端 lint | `npm run lint` | 0 | 无告警 |
| 3 | 前端格式 | `npm run format:check` | 0 | `All matched files use Prettier code style!` |
| 4 | 前端测试 | `npm run test` | 0 | **58 文件 / 357 例通过** |
| 5 | 前端构建 | `npm run build` | 0 | `✓ built in 1.30s` |
| 6 | 格式 | `cargo fmt --all --check` | 0 | 无 diff |
| 7 | clippy | `cargo clippy --workspace --all-targets -- -D warnings` | 0 | 仅 `proc-macro-error2` future-incompat 提示 |
| 8 | Rust 测试（非 CI） | `cargo test --workspace --no-fail-fast` | 0 | **43 组 `test result`；674 passed / 0 failed / 2 ignored** |
| 9 | Rust 测试（CI） | 同上 + `-- --include-ignored` | 0 | **43 组；676 passed / 0 failed / 0 ignored** |
| 10 | guards 自证 | `bash scripts/guards.sh --selftest` | 0 | 模式有效 |
| 11 | guards 分层 | `bash scripts/guards.sh layering` | 0 | 无越层引用 |
| 12 | guards 平台 | `bash scripts/guards.sh platform` | 0 | `src-tauri` 等桌面痕迹为 0 |
| 13 | guards Web | `bash scripts/guards.sh web` | 0 | 文档防回潮计数通过 |
| 14 | 审计 | `bash scripts/audit.sh --fast` | 0 | **FAIL 0 ｜ WARN 6** |

**审计 WARN 判定：6 条，与预期一致**（不是 7）。逐条原文（[`日志/audit-fast.txt`](日志/audit-fast.txt)）：

```
[WARN] 跳过门禁（--fast）
[WARN] panic! 共 2 处（应在测试或不可达分支）
[WARN] unwrap_or_default 共 40 处（静默容错：确认是「有意」还是「掩盖损坏」）
[WARN] SQL format! 拼接 22 处
[WARN] catch 块：完全空 0 处（应为 0）；静默 33 处——需逐个确认
[WARN] 有 11 处「待补/未实装」措辞，需确认是否已过期
```

t27 复查时多出的第 7 条是 `vitest 实测不可用`（当时他人 WIP 导致 invoke 契约测试失败、audit 退回静态计数）。本轮该条**已消失**，`npm run test` 实测 357 例被 audit 正常读到，说明 WARN 7→6 的回落成立。

门禁脚本：`/tmp/t32/gates.sh`（逐条记 exit + 耗时，非 0 即列在汇总末尾）；本轮汇总末尾为「（全部 exit 0）」。

---

## 2. A11 / A12 复跑 + 筛选正反向

探针（临时文件，源码留档 [`源码/探针.rs.txt`](源码/探针.rs.txt)）在 HEAD 的 detached worktree 里跑，`CARGO_TARGET_DIR=/tmp/t32-target`，原始输出 [`日志/probe.txt`](日志/probe.txt)：`1 passed; 0 failed`。

### 2.1 A11 电站电费与现金流

夹具：`ZC-2026-001` 电费应收 30000、核销 10000；进账 50000、出账 20000。

```
elecRecv=30000 elecReceived=10000 elecUnsettled=20000 cashIn=50000 cashOut=20000
payback=Null type=ZC typeLabel=自持项目
同项目 v_project_pl.revenue=0（电费不得进项目收入）
```

判定：缺口 20000、`paybackBp` 恒 `null`（Q4）、电费不进项目收入（Q2）——全部与计划一致。

### 2.2 A12 电表

```
错误码=not_implemented 原文=「未实现: meter_period：P3 建表后开放」
```

判定：仍按契约返回 `not_implemented`，没有被伪装成空数组。

### 2.3 筛选正向（正确键 `typeCode` / `category`）

| 命令 | 入参 | 返回行数 | 视图 COUNT 对照 | 混入他型/他类 |
|---|---|---|---|---|
| `project_pl_list` | `{"typeCode":"GY"}` | 45 | 45 | 0 |
| `project_pl_list` | `{"typeCode":"ZC"}` | 11 | 11 | 0 |
| `project_pl_list` | `{"typeCode":"CQ"}` | 1 | 1 | 0 |
| `project_pl_list` | `{"typeCode":"DQ"}` | 1 | 1 | 0 |
| `project_pl_list` | `{"typeCode":"DL"}` | 2 | 2 | 0 |
| `project_pl_list` | `{"typeCode":"HZ"}` | 2 | 2 | 0 |
| `project_pl_list` | `{"typeCode":"XM"}` | 1 | 1 | 0 |
| `station_cash_list` | `{"typeCode":"GY"}` | 45 | 45 | 0（其中 ZC 0 行） |
| `station_cash_list` | `{"typeCode":"ZC"}` | 11 | 11 | 0 |
| `counterparty_arap_list` | `{"category":"01"}` | 21 | 21 | 0 |
| `counterparty_arap_list` | `{"category":"02"}` | 9 | 9 | 0 |
| `counterparty_arap_list` | `{"category":"05"}` | 10 | 10 | 0 |
| `counterparty_arap_list` | `{"category":"11"}` | 5 | 5 | 0 |

45+11+1+1+2+2+1 = 63（项目/电站全量）；`category=02` 的 9 行 < 全量 74 行 → 过滤确实在收窄，B1 在**前端已修 + 后端正确键生效**。

### 2.4 筛选反向（故意传错键）

```
project_pl_list({type:GY})   → 63 行（全量 63），其中非 GY 18 行 → 错键被静默忽略、返回全量
station_cash_list({type:ZC}) → 63 行（全量 63），其中 GY 45 行 → 同样静默忽略
counterparty_arap_list({catgory:02} 拼错键) → 74 行（全量 74）→ 静默忽略
已知键+未知取值：pl(typeCode=XX)=0 行、station(XX)=0 行、arap(category=99)=0 行（0/0/0，且不报错）
```

判定：B1 的**根因仍在 serde 层**——过滤结构体没开 `deny_unknown_fields`，错键被丢掉后等价于「不筛选」，不会报错。前端已改用 `typeCode`（见 §3），所以用户路径已正确；但**任何脚本/第三方调用传 `type` 都会静默拿到全量**，这条必须留在证据里，避免以后有人把它当成「后端会校验」。
`typeCode` 传未知值过滤到 0 行而不是报错，也一并记录。

### 2.5 字典与行内类别（B2 的数据面）

- `party_category_list` → 11 项，逐项与 `crates/voucher-core/src/services/parties.rs` 的 `CATEGORIES` 完全一致（码与标签全对，见 [`日志/probe.txt`](日志/probe.txt)）。
- `project_type_list` → 7 项，逐项与 `projects.rs` 的 `TYPES` 一致。
- 74 行 ARAP 的 `categoryLabel` 与 `CATEGORIES` 映射 **0 行不一致**；抽查 `02-001` = `工商业客户-个人`。

---

## 3. 真浏览器复跑

环境：`CENTER_DATA_DIR=/tmp/t32/ui-data`（临时目录，造数见 [`日志/ui-fixture.txt`](日志/ui-fixture.txt)）、`CENTER_ADDR=127.0.0.1:8823`、`CENTER_WEB_DIR=<repo>/dist`（HEAD 上 `npm run build` 产物）、`CENTER_PASSWORD`/`CENTER_SECRETS_FILE` 全临时；跑完 `pkill` 已确认进程消失。**未触碰生产库与 8787 生产实例。**

脚本用仓库自带 `playwright`（临时 `.mjs`，跑完删除，源码留档 [`源码/走查.mjs.txt`](源码/走查.mjs.txt)、[`源码/走查-精确.mjs.txt`](源码/走查-精确.mjs.txt)）；原始输出 [`日志/walk.log`](日志/walk.log)、[`日志/walk-precise.log`](日志/walk-precise.log)。三轮走查 `console errors = []`。

### 3.1 往来类别下拉：11 项逐项核对（B2 核心）

页面实际渲染（含首项「全部类别」共 12 个 option）：

```
[0] 全部类别
[1] 01 工商业客户-企业        [2] 02 工商业客户-个人
[3] 03 施工                  [4] 04 业务
[5] 05 供应商                [6] 06 资方/品牌方
[7] 07 电网公司              [8] 08 职员
[9] 09 户用EPC分包           [10] 10 其他
[11] 11 银行/金融机构
```

与 `parties::CATEGORIES` 逐项对照：

| 码 | Rust 常量 | 页面下拉 | 一致 |
|---|---|---|---|
| 01 | 工商业客户-企业 | 01 工商业客户-企业 | ✅ |
| 02 | 工商业客户-个人 | 02 工商业客户-个人 | ✅ |
| 03 | 施工 | 03 施工 | ✅ |
| 04 | 业务 | 04 业务 | ✅ |
| 05 | 供应商 | 05 供应商 | ✅ |
| 06 | 资方/品牌方 | 06 资方/品牌方 | ✅ |
| 07 | 电网公司 | 07 电网公司 | ✅ |
| 08 | 职员 | 08 职员 | ✅ |
| 09 | 户用EPC分包 | 09 户用EPC分包 | ✅ |
| 10 | 其他 | 10 其他 | ✅ |
| 11 | 银行/金融机构 | 11 银行/金融机构 | ✅ |

修复前的 8 项错标签（B2）在页面上已不存在；下拉 `disabled=false`（字典取到）。

### 3.2 项目类型下拉：7 项逐项核对

```
[0] 全部类型
[1] GY 工商业安装     [2] ZC 自持项目
[3] CQ 电站长期经营权 [4] DQ 电站短期经营权
[5] DL 户用代理       [6] HZ 合资项目
[7] XM 项目公司
```

与 `projects::TYPES` 逐项一致（7/7，含 B3 涉及的 CQ/DQ/DL 三个语义标签）。

### 3.3 行内类别与抽屉

- 74 行「类别」列全部显示标签（`行内仍是裸码的行数 = 0`），首 5 行均为 `工商业客户-企业`。
- 选 `category=02` → 9 行，类别列集合 `["工商业客户-个人"]`。
- 抽屉副标题：`02-002 · 类别 工商业客户-个人`；电站抽屉：`ZC-2026-001 · 自持项目`——走的是后端 `categoryLabel`/`typeLabel`。

### 3.4 类型筛选在页面上生效（选 GY 后非 GY 消失）

| 页面 | 全量 | 选 GY | 非 GY 残留 | 选 ZC | 非 ZC 残留 |
|---|---|---|---|---|---|
| 项目毛利 | 63 | **45** | **0** | 11 | 0 |
| 电站电费 | 63 | **45** | **0** | 11 | 0 |

观察（非缺陷，记录行为）：`typeCode` 在「项目毛利」和「电站电费」两页**共享同一个筛选状态**，切页会沿用上一页选中的类型（首轮走查从 ZC 切到电站页时，电站页直接显示 11 行）；清空即回 63 行。

### 3.5 下钻到数据页：筛选面板展开（t28 修复）

从电站抽屉点「在数据页查看相关凭证」：

```
url = #/data?keyword=%E5%88%98%E9%93%AD%E5%BA%84%EF%BC%9A...（项目名）
filterFormPresent = true        # [data-filters] 表单真的渲染出来了
expanded = true                 # 筛选按钮 aria-expanded="true"
keywordInput = ["刘铭庄：张小帅、田忙、王余"]
```

判定：深链把 `keyword` 落成生效筛选，**并且自动展开筛选面板**，用户能看到「为什么只剩这几条」。

### 3.6 截图

[`截图/`](截图/) 共 12 张（2x）：

- `01-arap-类别下拉.png`、`02-arap-类别02.png`、`03-arap-抽屉.png`
- `04-pl-全量.png`、`05-pl-GY.png`、`06-pl-ZC.png`
- `07-station-GY.png`、`07b-station-ZC.png`、`08-station-抽屉.png`
- `09-数据页-下钻.png`
- `10-110-第1页.png`、`11-110-第11页.png`
- 同页 JSON：`console-errors.json`、`console-errors-110.json`（均为 `[]`）

---

## 4. #110 复核：单据 >500 时状态列缺行（实测）

代码现状（`src/pages/DataPage.vue:534` 附近）：

```js
const rows = await api.documentList({ limit: 500 });   // 注释仍写「没有按凭证过滤的入参」，已过期
```

实测夹具（临时库 `/tmp/t32/ui-500`，见 [`日志/ui-fixture.txt`](日志/ui-fixture.txt)）：

```
vouchers = 520  documents = 520  挂凭证的单据 = 520
状态分布 = open 512 / settled 8
document_list(limit=500) 返回 500 行（真实 520 张单据）
```

浏览器（8824，同样临时目录/密码/已 kill）：

| 页面 | 行数 | `data-doc-status` 分布 |
|---|---|---|
| 第 1 页（PZ-500-0520…0471） | 50 | `open` 50 |
| 第 11 页（PZ-500-0020…0001） | 20 | **`none` 20（全部显示「—」）** |

末页 20 行原文摘录（[`日志/walk110b.log`](日志/walk110b.log)）：

```
[12] none | PZ-500-0008 … 第 8 张凭证（#110 造数）…
[13] none | PZ-500-0007 …
[19] none | PZ-500-0001 …
```

而库里这些凭证**都有单据**，其中 `PZ-500-0001`、`PZ-500-0002` 是 `settled`（未结 0）：

```
('PZ-500-0001', 'doc-18eb87d73eeb6fd0-0', 'settled', 0)
('PZ-500-0002', 'doc-18eb87d73eef81230-3', 'settled', 0)
('PZ-500-0020', 'doc-18eb87d73f4860c8-23', 'open', 100000)
```

截图：[`截图/10-110-第1页.png`](截图/10-110-第1页.png)、[`截图/11-110-第11页.png`](截图/11-110-第11页.png)。

**现象判定**：>500 张单据时，末 20 行状态被静默错标为「—」，title 还写「该凭证还没建单据」——即**多出来的单据在界面上凭空消失**，属「看起来正常、实际上错」的误导，不是崩溃或报错。

**结论：#110 判为「必须 P2 修」**（不是「建议」）。理由：①一旦单据数超过 500 就静默说谎，用户无从察觉；②修法极便宜——`document_list` 现在已支持 `voucherId` 过滤（t25 已还 #102），按当前页凭证 id 取即可，不需要新后端能力；③不修的代价是 P1 引入的「核销状态」列在数据量上来后失真。
当前生产库 368 张凭证、0 张单据，**尚未触发**，所以这条不影响「数据层是否通过」，但应在 P2 收口前修掉（或至少把 `limit:500` 换成按页凭证 id 过滤）。

---

## 5. 结论

| 层 | 结论 | 依据 |
|---|---|---|
| 数据层（A11/A12 + 筛选 + 字典 + categoryLabel） | **全部通过** | §2、§3.1–3.4 |
| 页面契约层（B1 前端键名 / B2 下拉标签 / B3 类型语义标签 / 下钻面板） | **全部通过** | §3.1–3.5 |
| 门禁 14 项（干净树，双口径） | **全 exit 0**，audit FAIL 0｜WARN 6 | §1 |
| #110（>500 单据状态列） | **未修，判「必须 P2 修」**；生产当前未触发 | §4 |
| #99（wps_p2 超时 / 两口径差异） | 本轮非 CI 口径 674 passed / 0 failed，未复现 | §1 |
| #110 之外的遗留 | 无新增；B1 根因（serde 静默忽略错键）仍在后端，前端已不犯 | §2.4 |

**签收与否由用户决定，本文不给签收结论。**

---

## 6. 复跑方法（任何人都能原样再跑一遍）

```bash
# 0) 基线
cd /Users/apple/Downloads/开发/voucher-studio
git status --porcelain && git rev-parse HEAD          # 应为 35868bc + 空输出

# 1) 14 项门禁（脚本见 /tmp/t32/gates.sh，逐条记 exit）
bash /tmp/t32/gates.sh && cat /tmp/t32/logs/门禁汇总.txt

# 2) 探针（A11/A12 + 筛选正反向）
git worktree add --detach /tmp/t32/wt HEAD
cp /tmp/t32/probe.rs /tmp/t32/wt/crates/voucher-api/tests/t32_probe.rs
cd /tmp/t32/wt && CARGO_TARGET_DIR=/tmp/t32-target \
  cargo test -p voucher-api --test t32_probe -- --nocapture

# 3) 走查：造数 → 起临时服务 → playwright
VOUCHER_T32_UI_DIR=/tmp/t32/ui-data CARGO_TARGET_DIR=/tmp/t32-target \
  cargo test -p voucher-api --test t32_seed -- --nocapture
CENTER_DATA_DIR=/tmp/t32/ui-data CENTER_ADDR=127.0.0.1:8823 CENTER_WEB_DIR=$PWD/dist \
  CENTER_PASSWORD=t32-verify-2026 CENTER_SECRETS_FILE=/tmp/t32/secrets.json \
  /tmp/t32-target/debug/center-server &
node ./t32-walk.mjs          # 跑完 pkill -f t32-target/debug/center-server

# 4) #110：520 张凭证 + 520 张单据
VOUCHER_T32_UI_DIR=/tmp/t32/ui-500 CARGO_TARGET_DIR=/tmp/t32-target \
  cargo test -p voucher-api --test t32_seed500 -- --nocapture
# 再起 8824 服务，node ./t32-walk110b.mjs 看末页 data-doc-status
```

纪律：全部用临时数据目录与临时端口；`CENTER_SECRETS_FILE` 指临时文件；跑完 kill；不写生产库、不动 `crates/`、`src/`、`scripts/`。

---

## 7. 提交后复查（`06b4a58` 之后）

证据目录提交后（HEAD `06b4a58`，工作树仅本目录、提交后 0 改动），重跑两个最容易被文档改动影响的环保留档：

```
$ bash scripts/audit.sh --fast
  FAIL 0 ｜ WARN 6          exit=0        # 与提交前一致，无计数漂移
$ bash scripts/guards.sh web
OK：文档防回潮通过（裁剪版优先 / 桌面链与 OpenCV 仅历史叙述 / WPS 9 文件 134 例，口径取自清单1）
OK：门禁脚本自证通过（作用域检查 + 四门 + selftest 入口俱在）
OK：Web 四门 + 文档防回潮全部通过          exit=0
```

原始日志：[`日志/audit-fast-after-commit.txt`](日志/audit-fast-after-commit.txt)、[`日志/guards-web-after-commit.txt`](日志/guards-web-after-commit.txt)。

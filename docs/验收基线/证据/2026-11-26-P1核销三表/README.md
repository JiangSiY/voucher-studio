# P1 核销三表（documents / payments / settlements + v_document_status + 主数据种子）验收取证

> 取证日：2026-11-26｜取证角色：verifier（验收取证与门禁执行）｜被验基线：`main` @ `a2d3366`，工作树干净
> 本文件只记**实跑命令与原始输出**，不代替用户签字；所有结论都可按第六节命令复现。

## 一、总判

**可提交签署（附三条口径待用户确认，见第五节）**。

八条验收逐条通过，十四项门禁命令全部 exit 0。三条保留意见都不是实现缺陷，而是
「用户口述口径 vs 设计文档/种子实况」的差异，以及「多收待处理」状态的达成路径问题，
需要用户拍板或知悉，不需要改代码。

## 二、环境与纪律

| 项 | 值 |
| --- | --- |
| 仓库 | `/Users/apple/Downloads/开发/voucher-studio`，`main` @ `a2d3366` |
| 取证前工作树 | 干净（`git status --porcelain` 为空） |
| 生产库 | **未触碰**：`~/Library/Application Support/VoucherStudio` 全程只读，先 `sqlite3 .backup` 复制到 `/tmp/t5/prod-copy.db` 再查 |
| 临时实例 | `/tmp/t5/ui-data`（生产副本 + 清空 auth 两张表），端口 8811，`CENTER_SECRETS_FILE=/tmp/t5/secrets.json` |
| 外网 | 零真实发网：WPS 扫描 `P2Gate 保持 Closed`（服务端启动日志原文），未调用任何 DeepSeek/WPS 接口 |
| 钥匙串 | 未使用；凭据后端指向 /tmp 文件 |
| 探针 | `crates/voucher-api/tests/t5_probe.rs`（临时文件，跑完即删，源码存档见 `探针源码.rs.txt`） |

## 三、八条验收逐条

### ① 应收 1000 + 收款 600/400 → 未结 0、已结清 —— 通过

原始输出（`探针输出.txt` 第 47/105/127/128 行）：

```
[①] 建单后 unsettledCents=100000
[①] 核销 600 后状态：{"adjCents":0,"amountCents":100000,"documentId":"doc-18eb7e001b752360-0","settledCents":60000,"status":"未结清","statusCode":"open","unsettledCents":40000}
[①] 两笔核销后 shipped: settledCents=100000 unsettledCents=0 status="已结清" statusCode="settled"
[①] v_document_status: amount=100000 adj=0 settled=100000 unsettled=0 status=已结清 status_code=settled
```

- 服务层 `document_status` 与**独立 SQL 读视图**两路一致；
- 路由经真命令层 `dispatch`（`document_create` / `payment_create` / `settlement_create` / `document_status`），不是直接调 service。

### ② 超额核销 1200 → 拒绝并报可核销余额 —— 通过

```
[②] 被拒：code=invalid message=无效操作: 超额核销：单据 doc-18eb7e001b914680-5 可核销余额 100000 分（1000.00 元），本次 120000 分
[②] 拒绝后该单据的核销行数=0（应为 0）
```

- 报错里**带余额**（100000 分 / 1000.00 元）与本次金额，符合验收要求；
- 拒绝后 `SELECT COUNT(*) FROM settlements WHERE document_id=…` = 0，未留半条脏数据。

### ③ 撤销一笔核销 → 回未结清 —— 通过

```
[③] 撤销前：status="已结清" statusCode="settled" settled=100000 unsettled=0
[③] settlement_delete 返回：{"adjCents":0,"amountCents":100000,"documentId":"doc-18eb7e001b914680-5","settledCents":0,"status":"未结清","statusCode":"open","unsettledCents":100000}
[③] 撤销后视图：unsettled=100000 status=未结清 status_code=open
```

### ④ v_document_status 与手算一致（含调整额、2 元抹零容差）—— 通过

七个用例，每个都同时打印**手算值 / 服务层值 / 视图 SQL 值**并断言三者相等：

```
[④-A adj=0 收 600/1000] 手算 unsettled=40000 | 服务层 unsettled=40000 status="未结清" status_code="open" | 视图 unsettled=40000 status=未结清 status_code=open
[④-B adj=+200 收 0/1000] 手算 unsettled=80000 | 服务层 unsettled=80000 status="未结清" status_code="open" | 视图 unsettled=80000 status=未结清 status_code=open
[④-C adj=-200 收 0/1000] 手算 unsettled=120000 | 服务层 unsettled=120000 status="未结清" status_code="open" | 视图 unsettled=120000 status=未结清 status_code=open
[④-D 差 200 分（2 元）→ 抹零] 手算 unsettled=200 | 服务层 unsettled=200 status="待抹零" status_code="rounding" | 视图 unsettled=200 status=待抹零 status_code=rounding
[④-E 差 201 分 → 不抹零] 手算 unsettled=201 | 服务层 unsettled=201 status="未结清" status_code="open" | 视图 unsettled=201 status=未结清 status_code=open
[④-F 差 1 分 → 已结清] 手算 unsettled=1 | 服务层 unsettled=1 status="已结清" status_code="settled" | 视图 unsettled=1 status=已结清 status_code=settled
[④-G 全额核销后调增 adj 200 → 多收待处理] 手算 unsettled=0 | 服务层 unsettled=0 status="已结清" status_code="settled" | 视图 unsettled=0 status=已结清 status_code=settled
```

口径边界（**必须知悉**）：`settled` 用 `ABS(unsettled)<=1`、`rounding` 用 `0<unsettled<=200`，
即「差 1 分算结清」「差 200 分（2 元）算待抹零」「差 201 分仍未结清」，与设计一致。

`overpaid`（多收待处理）分支的证据与限制：

```
[④-G2a] 被拒：code=invalid message=无效操作: 改后上限（金额 100000 分 − 调整 20000 分）低于已核销 100000 分，请先反核销
[④-G2b] 视图：amount=100000 adj=0 settled=120000 unsettled=-20000 status=多收待处理 status_code=overpaid
[④-G2b] 服务层 document_status：{"adjCents":0,"amountCents":100000,"documentId":"doc-18eb7e001bfe2d68-1c","settledCents":120000,"status":"多收待处理","statusCode":"overpaid","unsettledCents":-20000}
```

服务层**两侧都挡住了通向多收的路径**：`settle` 上限 `(amount−adj−settled).max(0)` 挡住超额（②），
`update` 挡住「把上限调到已核销以下」。因此 `overpaid` 只可能由**数据层直写**（历史迁移、手工修数）
产生——本文件用一条直写的 120000 分核销行证明视图与服务层都能正确判出 `overpaid` 且两路一致。
这不是缺陷，但意味着**正常界面操作永远不会看到「多收待处理」**，与 t4 徽标文案的预期读者不同，见第五节 R2。

### ⑤ parties=74、projects=63；抽查两条种子 —— 通过，但有一条口径需用户确认

```
[⑤] party_list 条数=74
[⑤] project_master_list 条数=63
[⑤] SELECT COUNT(*) FROM parties = 74
[⑤] SELECT COUNT(*) FROM projects = 63
[⑤] 08-001 = 08-001 | 蒋永辉
[⑤] GY-2026-001 = GY-2026-001 | 安国市津桓商贸有限公司
[⑤] GY-2024-001 = GY-2024-001 | 蠡县纤丝美针织毛巾厂
```

生产副本（`生产副本计数.txt`）独立复核同一组数字：

```
SELECT COUNT(*) FROM vouchers -> 368
SELECT COUNT(*) FROM documents -> 0
SELECT COUNT(*) FROM payments -> 0
SELECT COUNT(*) FROM settlements -> 0
SELECT COUNT(*) FROM parties -> 74
SELECT COUNT(*) FROM projects -> 63
SELECT COUNT(*) FROM vouchers v WHERE NOT EXISTS (SELECT 1 FROM documents d WHERE d.voucher_id=v.id) -> 368
SELECT COUNT(*) FROM projects WHERE code IS NOT NULL -> 63
SELECT code,name FROM parties WHERE code='08-001' -> ('08-001', '蒋永辉')
SELECT code,name FROM projects WHERE code='GY-2026-001' -> ('GY-2026-001', '安国市津桓商贸有限公司')
SELECT code,name FROM projects WHERE code='GY-2024-001' -> ('GY-2024-001', '蠡县纤丝美针织毛巾厂')
SELECT COUNT(*) FROM sqlite_master WHERE name='v_document_status' -> 1
SELECT COUNT(*) FROM v_document_status -> 0
```

⚠️ 用户原话抽查的是「GY-2026-001=**蠡丝美**针织毛巾厂」，实测：
`GY-2024-001 = 蠡县纤丝美针织毛巾厂`（名称近似、年份不同），`GY-2026-001 = 安国市津桓商贸有限公司`。
按设计附录 B 与种子数据一致，年份口径请用户确认一笔（详情见 R1）。

### ⑥ 新增实体取下一序号、同类型同年份连续、不复用空号 —— 通过

```
[⑥] party_next_code 01 预览：{"code":"01-022"}
[⑥] party_create 落号："01-022"
[⑥] 建后下一次预览（应继续 +1，不复用）："01-023"
[⑥] GY-2026 种子里的最大序号：GY-2026-037
[⑥] 新建 GY 2026 → "GY-2026-038"
[⑥] 再建 GY 2026 → "GY-2026-039"（连续，不复用）
[⑥] 新建 GY 2027 → "GY-2027-001"（新年份从 001 起）
```

- 往来单位：预览 → 落号一致，落号后再预览**不重号**；
- 项目：种子末号 GY-2026-037 → 新建得 038 → 再建得 039（同类型同年份 MAX+1 连续），跨年从 001 起。

### ⑦ 存量 368 张列表状态显示「—」不报错 —— 通过（真机 + 单测 + 库内计数三路）

1）**真机**（`/tmp/t5/ui-data` 生产副本，`center-server` + `dist`，浏览器实测，截图 `数据页-单据状态-368张.png`）：

| 检查 | 实测 |
| --- | --- |
| 表头 | `选择/编号/日期/客户/摘要/类别/金额/凭证/状态/单据状态/入账`——「单据状态」在「状态」之后 |
| 分页总数 | `共 368 条`（与生产库 368 张存量凭证一致） |
| 逐页单元格 | 第 1–7 页各 50 行、第 8 页 18 行，合计 **368 个** `.doc-status`，`data-doc-status` 全部 `none`，文本全部 `—` |
| 单元格文案/提示 | `title="该凭证还没建单据（P1 核销台账），暂无单据状态"`，class `doc-status doc-status-none` |
| 列表本身 | 摘要/金额/客户等列正常渲染，无整页错误、无「未结清」占位 |

2）**接口**：`POST /api/cmd/document_list {limit:500}` → `200`，返回 `[]`（长度 0）；`payment_list` → `200 []`。

3）**单测**（`前端-docStatus-vitest.txt`，7/7 passed）：

```
✓ 有单据的行按后端 statusCode 渲染四态徽标
✓ 多收待处理用危险色
✓ 待抹零用警示色
✓ 存量凭证没有单据 → 「—」，不报错也不占位成「未结清」
✓ 单据属于别的凭证（voucherId 不匹配）时不串行
✓ document_list 失败只让这一列显示「—」，列表照常可用
✓ 一页只发一次 document_list（不是逐行取）
```

诚实备注：该页面的 24 条（翻页后累计 200 条）console error **全部是附件缩略图 404**，原因是我只把
`voucher.db` 复制到 `/tmp/t5/ui-data`、没有复制 `attachments/` 目录；与「单据状态」列无关（该列无任何报错）。

### ⑧ 硬删/改历史凭证不因新表缺行而失败 —— 通过

```
[⑧] 建存量凭证 id=1 no="2026-11-20-01" 
[⑧] 该凭证在 documents 的行数=0（历史凭证没有 P1 单据行）
[⑧] update_voucher 成功：description="t5-验收-存量凭证（已改）"
[⑧] delete_vouchers 成功：1
[⑧] 删后 vouchers 行数=0（应为 0）
```

- 改：`documents` 无对应行的凭证 `update_voucher` 成功；
- 删：`delete_vouchers` 后再查 `vouchers` 行数 0，未触发外键错误（`voucher_id ... ON DELETE SET NULL` 有效）。

## 四、门禁（14 项命令，全部 exit 0）

原始输出全部在 `日志/`，汇总 `门禁汇总.txt`：

| # | 命令 | exit | 关键输出 |
| --- | --- | --- | --- |
| 1 | `cargo fmt --all --check` | 0 | 无输出（格式干净） |
| 2 | `cargo clippy --workspace --all-targets -- -D warnings` | 0 | 独立 target 目录全新编译 37.34s，`Finished`，仅 upstream `proc-macro-error2` future-incompat 提示（`日志/clippy-fresh.txt`） |
| 3 | `cargo test --workspace --no-fail-fast` | 0 | **38 组 625 passed / 0 failed / 2 ignored** |
| 4 | `cargo test --workspace --no-fail-fast -- --include-ignored`（CI 口径） | 0 | **38 组 627 passed / 0 failed / 0 ignored**（含 `#[ignore]` 真跑，无偶发超时） |
| 5 | `bash scripts/guards.sh --selftest` | 0 | `自测通过：越层 7 命中 + 3 放行；平台 3 命中 + 2 放行；作用域 1 通过 + 1 拒绝；Web 四门 6 注入拒绝 + 6 撤销通过（备份调度 3+3）；文档三面 1 注入拒绝 + 1 撤销通过` |
| 6 | `bash scripts/guards.sh layering` | 0 | `OK：越层门禁通过（命令层无 db:: / Database / rusqlite / 裸 with_conn(tx)）；已豁免 1 文件 / 12 行` |
| 7 | `bash scripts/guards.sh platform` | 0 | `OK：平台范围门禁通过（无 Windows cfg / 平台配置 / .ps1）` |
| 8 | `bash scripts/guards.sh web` | 0 | 6 条 OK：越权回归 / 密钥后端 / 备份调度 / 文档防回潮 / 门禁自证 / 「Web 四门 + 文档防回潮全部通过」 |
| 9 | `bash scripts/audit.sh --fast` | 0 | `FAIL 0 ｜ WARN 6`（明细：跳过门禁、panic 2 处、unwrap_or_default 39 处、SQL format! 22 处、静默 catch 29 处、「待补/未实装」11 处） |
| 10 | `npm run typecheck` | 0 | `vue-tsc --noEmit` 无输出 |
| 11 | `npm run lint` | 0 | `eslint src --ext .vue,.ts` 无输出 |
| 12 | `npm run format:check` | 0 | `All matched files use Prettier code style!` |
| 13 | `npm run test` | 0 | **56 files / 329 tests passed** |
| 14 | `npm run build` | 0 | `✓ built in 1.03s` |

补充（按 P1 范围单跑，`日志/targeted-tests.txt`）：

```
cargo test -p voucher-core --test settlement_flow  → 15 passed; 0 failed; 0 ignored
cargo test -p voucher-api  --test p1_commands      →  4 passed; 0 failed; 0 ignored
```

## 五、保留意见（都是口径/预期问题，不是实现缺陷）

**R1（需用户拍板）项目种子名与用户口述不一致。**
抽查项 ⑤ 用户原话是「GY-2026-001 = 蠡丝美针织毛巾厂」。实测 `GY-2024-001 = 蠡县纤丝美针织毛巾厂`，
`GY-2026-001 = 安国市津桓商贸有限公司`；设计 v2 附录 B 与种子数据两者一致（GY-2026 段 37 行，
001 是安国市津桓）。若用户的真实意图是「蠡县纤丝美」应有 2026 年项目，那是**数据缺失**而非命名错，
需用户定：补一条 2026 项目，还是确认引用年份口误。

**R2（需用户知悉）「多收待处理」在正常界面路径下永不可达。**
`settle` 与 `update` 两侧都堵住了 unsettled<0 的达成路径（见 ④），该状态只在数据直写/历史迁移时出现。
若用户预期「收了 1200 对 1000 的单」应显示「多收待处理」，则当前行为是**拒绝收款核销**（报可核销余额 1000），
不是记多收 200。这与 ② 的要求一致，但与徽标文案的直觉不同——请确认这就是你要的口径。

**R3（已知，不影响签署）文档计数待同步。**
本轮实测 Rust 625 非 CI / 627 CI（38 组）、`settlement_flow` 15 例、前端 56 文件 329 例。
按团队分工，`README.md` / `清单1` / `开发日志` 三处计数由 t9 统一核，本文件**未改**这三处。
另 `scripts/audit.sh --fast` 本轮报 `WARN 6`（任务书写「仅既有 7 条」），WARN 数下降是好事，记录在案以便对账。

**R4（证据边界）探针是一次性文件。**
`t5_probe.rs` 跑完即删（避免把验收脚手架留在仓库里），源码原样存档为 `探针源码.rs.txt`
（440 行，含全部断言与打印）。任何人可用第六节命令在 1 分钟内复跑。

## 六、复现

```bash
cd /Users/apple/Downloads/开发/voucher-studio
. "$HOME/.cargo/env"

# 1) 八条验收（需把 探针源码.rs.txt 复制回 tests/ 并去掉 .txt 后缀）
cp docs/验收基线/证据/2026-11-26-P1核销三表/探针源码.rs.txt crates/voucher-api/tests/t5_probe.rs
cargo test -p voucher-api --test t5_probe -- --nocapture

# 2) 门禁（逐条，与第四节一致）
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace --no-fail-fast
cargo test --workspace --no-fail-fast -- --include-ignored
bash scripts/guards.sh --selftest && bash scripts/guards.sh layering \
  && bash scripts/guards.sh platform && bash scripts/guards.sh web
bash scripts/audit.sh --fast
npm run typecheck && npm run lint && npm run format:check && npm run test && npm run build

# 3) ⑦ 真机（生产库只读副本，勿指向真实数据目录）
sqlite3 "$HOME/Library/Application Support/VoucherStudio/voucher.db" ".backup /tmp/t5/prod-copy.db"
mkdir -p /tmp/t5/ui-data && cp /tmp/t5/prod-copy.db /tmp/t5/ui-data/voucher.db
CENTER_DATA_DIR=/tmp/t5/ui-data CENTER_ADDR=127.0.0.1:8811 CENTER_WEB_DIR=$PWD/dist \
CENTER_SECRETS_FILE=/tmp/t5/secrets.json ./target/debug/center-server
# 浏览器打开 http://127.0.0.1:8811/#/data → 登录 → 检查「单据状态」列
```

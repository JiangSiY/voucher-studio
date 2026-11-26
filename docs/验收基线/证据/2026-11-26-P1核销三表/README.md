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

## 七、签收（2026-11-26）

> **用户签收原话（2026-11-26 13:14 CST）**：「**乙；纤丝美以 GY-2024-001 为准；签收**」
>
> 三句话分别对应：①第五节 R1 的选择项「乙」——不改 2026 年项目名，纤丝美仍以 2024 年那条码为准；
> ②纤丝美项目的正式编码是 `GY-2024-001`（`蠡县纤丝美针织毛巾厂`），t12 曾改判 2025（`GY-2025-006`）、
> t17 已回滚；③P1 核销三表验收通过、签收。
>
> **签收时基线（基线已前移）**：`main` @ `56b4b5d`（`docs: 纤丝美以 GY-2024-001 为准——v2/交接文档恢复与第一百六十五笔（#104 关闭）》）。
> 本文件前六节记录的是首轮取证基线 `a2d3366`／提交 `1d262ae`；签收后按新 HEAD **重新跑了一遍八条**，
> 原始输出在 `签收复跑/` 目录（第八节），不复用首轮输出。

### 7.1 八条验收（基线 `56b4b5d` 复跑结论）

| # | 验收项 | 结论 | 证据（`签收复跑/` 内，除注明外） |
| --- | --- | --- | --- |
| ① | 应收 1000 + 收款 600/400 → 未结 0、已结清 | **passed** | `八条-复跑.txt` 第 1 节；原始 stdout `探针输出-复跑.txt`（`[①]` 四行、视图同值） |
| ② | 超额核销 1200 → 拒绝并报可核销余额 | **passed** | `八条-复跑.txt` 第 2 节；拒绝串「可核销余额 100000 分（1000.00 元），本次 120000 分」，拒绝后 `settlements` 行数 0 |
| ③ | 撤销一笔核销 → 回未结清 | **passed** | `八条-复跑.txt` 第 3 节；`settlement_delete` 返回 `open`/`unsettledCents=100000`，视图同值 |
| ④ | `v_document_status` 与手算一致（含调整额、2 元抹零容差） | **passed** | `八条-复跑.txt` 第 4 节 7 例（40000/80000/120000/200→rounding/201→open/1→settled/直写 120000→−20000 overpaid），逐例「手算＝服务层＝视图」 |
| ⑤ | `parties=74`、`projects=63`，08-001=蒋永辉、GY-2026-001=安国市津桓；纤丝美=GY-2024-001 | **passed** | `八条-复跑.txt` 第 5 节 + `生产副本计数-复跑.txt`；含回滚三项：GY-2024 段 3 条、GY-2024-001=蠡县纤丝美针织毛巾厂、GY-2025-006=0 |
| ⑥ | 新增实体取下一序号、同类型同年份连续、不复用空号 | **passed** | `八条-复跑.txt` 第 6 节；01-022 预览＝落号、再预览 01-023；GY-2026 末号 037→038→039；GY-2027→001 |
| ⑦ | 存量 368 张列表状态显示「—」不报错 | **passed** | `⑦数据页-368张-复跑.txt` + `数据页-单据状态-368张-复跑.png`（真机页面 8 页共 368 格全 `data-doc-status=none`）；`生产副本计数-复跑.txt`（vouchers 368 / documents 0） |
| ⑧ | 硬删/改历史凭证不因新表缺行而失败 | **passed** | `八条-复跑.txt` 第 8 节；无 documents 行的存量凭证 `update_voucher` / `delete_vouchers` 均成功，删后行数 0 |

门禁（同基线复跑，14 项全 exit 0，逐条命令与原始日志见 `签收复跑/门禁汇总-复跑.txt` 与 `签收复跑/日志/`）：
`cargo fmt --all --check`；`cargo clippy --workspace --all-targets -- -D warnings`；
`cargo test --workspace --no-fail-fast` → 39 组 **629 passed / 0 failed / 2 ignored**；
CI 口径 `-- --include-ignored` → 39 组 **631 passed / 0 failed / 0 ignored**；
`guards.sh --selftest/layering/platform/web` 四门；`audit.sh --fast` → **FAIL 0 ｜ WARN 7**；
前端 `typecheck / lint / format:check / test（56 文件 335 例）/ build` 五门。
（`audit --fast` 比首轮多 1 条 WARN：复跑在无 `node_modules` 的 worktree 里进行，审计脚本报「vitest 实测不可用，前端用例数退回静态计数」；其余 6 条与首轮同。）

### 7.2 签收时一并说明的三条附注

1. **本轮真实 WPS 只读扫描未成功（不影响 P1 结论）**：一次性授权单 `A2-LEDGER-20261126-01`
   （窗口 `2026-11-26T05:00:00Z`–`05:10:00Z`，签批与第 14 格构建锁定见 `docs/授权-真实台账只读-20261126.md` §9）
   在 `2026-11-26T05:00:05Z` 被消费后，执行返回 `P2_E_MALFORMED`，**原因待查**。
   授权已消费、不可重放；按用户选择走「乙」，改用 **2026-11-25 已签的长期只读单**（`5edc9bc`，`P2Gate=Open`）验证。
   本轮未读 P2 状态库（`~/Library/Application Support/VoucherStudio/config/p2_scan_state.db`，读取被 auto review 拒绝），
   该条以授权单 §9 与当轮执行记录为准；与八条验收无关（P1 全程零发网）。
2. **纤丝美以回滚后的码为准**：`GY-2024-001`＝`蠡县纤丝美针织毛巾厂`；`GY-2025-006` 不存在；
   GY-2024 段仍是 3 条。首轮 README 第五节 R1 的「2026 年名称与口述不符」按此结案（用户选「乙」）。
3. **P1 命令尚未装到生产二进制**：本轮验收跑的是 worktree 构建（`/tmp/t19-wt/target/debug/center-server`，版本 0.25.0），
   生产 `launchd` 实例（`~/Library/Application Support/Center/bin/center-server`）仍是旧构建；上线需重装：
   `cargo build -p center-server --release` 后替换二进制并重启服务（生产数据目录 / 数据库本轮全程未写）。

## 八、签收后复跑（`签收复跑/` 目录清单）

| 文件 | 内容 |
| --- | --- |
| `八条-复跑.txt` | 八条验收在 `56b4b5d` 上的逐条原文输出摘要（从 `探针输出-复跑.txt` 摘取） |
| `探针输出-复跑.txt` | 探针全量原始 stdout（`cargo test -p voucher-api --test t5_probe -- --nocapture`，exit 0） |
| `探针源码-复跑.rs.txt` | 本轮探针源码（比首轮多 4 条回滚断言；跑完已删，复现时复制回 `crates/voucher-api/tests/` 去掉 `.txt`） |
| `生产副本计数-复跑.txt` | 生产库 `.backup` 只读副本的行数与关键行（vouchers 368 / documents 0 / parties 74 / projects 63 / GY-2024 段 3 条 / GY-2025-006 0） |
| `门禁汇总-复跑.txt` | 14 项门禁命令、exit 码、关键输出与日志文件名 |
| `日志/` | 16 份原始日志（fmt、clippy、test 非 CI/CI、guards×4、audit --fast、前端五门、定向 vitest、center-server 构建） |
| `⑦数据页-368张-复跑.txt`、`数据页-单据状态-368张-复跑.png` | 验收⑦真机页面：表头顺序、8 页 368 格全「—」、console 仅附件 404 |

复跑环境与隔离：`git worktree add --detach /tmp/t19-wt 56b4b5d`（主工作树当时含他人未提交改动，不复用）；
`CARGO_TARGET_DIR=/tmp/t19-target`；⑦用 `/tmp/t19/ui-data`（生产副本 + 清空 `auth_users`/`auth_sessions`）与端口 8812。

### 7.3 提交落点复查（HEAD `adf1467`）——3 项红来自他人 P2 提交，与 P1 八条无关

签收文档提交 `adf1467` 的父提交是 `48ba417 feat(core): P2 扫描/只读失败也落盘打码原始响应，错误带出证据路径`
（并行的 P2 工作，非本任务），它在 `56b4b5d` 之上新增了 +3 个 `voucher-core` 用例、+2 个 `wps_p2` 用例，
但**没有同步**三处计数与 `scripts/guards.sh:290` 的硬编码口径。于是在提交落点复查时（`/tmp/t19-head`，worktree --detach `adf1467`）：

| 门 | `56b4b5d`（签字基线） | `adf1467`（提交落点） | 差异原因 |
| --- | --- | --- | --- |
| `cargo fmt --all --check` | exit 0 | exit 0 | — |
| `cargo clippy --workspace --all-targets -- -D warnings` | exit 0 | exit 0 | — |
| `cargo test --workspace --no-fail-fast` | 629 passed / 0 failed / 2 ignored | **632 passed / 0 failed / 2 ignored** | `48ba417` 新增 3 例 |
| `guards.sh layering` / `platform` | exit 0 | exit 0 | — |
| `guards.sh web` | exit 0 | **exit 1**：`文档防回潮：WPS 用例实测 133，口径应为 131（9 文件）` | `48ba417` 新增 2 例 WPS 用例，`guards.sh` 的 131 与三处文档未同步 |
| `guards.sh --selftest` | exit 0 | **exit 1**：`[FAIL] 文档防回潮：撤销后仍报错` | 同一根因（自测注入后仍红） |
| `audit.sh --fast` | FAIL 0 ｜ WARN 7 | **FAIL 2 ｜ WARN 10** | 两条 FAIL = 上述两门；3 条 WARN = README/清单1/开发日志写 `voucher-core 511`、实测 **514** |

处置：**verifier 未改 `crates/`、未改 `scripts/guards.sh`、未改三处计数**（属 P2 收口人）。
结论口径因此写成两句、不合并：**P1 八条验收与 14 项门禁在签字基线 `56b4b5d` 上全绿（本文件主证据）；
提交落点 `adf1467` 上 3 项门红，全部由 `48ba417` 的计数漂移引起，P1 代码自 `56b4b5d` 未变**。
P2 收口把 131→133、511→514 同步（或改门禁从实测取数）后，`guards web` / `--selftest` / `audit --fast` 应回绿；
届时按 `签收复跑/门禁汇总-复跑.txt` 的命令复跑一次即可，不需要重跑八条。
原始日志：`签收复跑/日志/test-after-commit.txt`、`clippy-after-commit.txt`、`fmt-after-commit.txt`、
`guards-after-selftest.txt`、`guards-after-layering.txt`、`guards-after-platform.txt`、`guards-after-web.txt`、`audit-after-commit.txt`。

**t20 回绿：HEAD `51fd8d2`，guards 四门 exit 0、audit FAIL 0｜WARN 6。**
`48ba417` 的计数漂移已由 t20 修掉（`14d9761` WPS 131→134、`51fd8d2` voucher-core 519/40 组 641-643 三处同步）。
在当前 HEAD 重跑：`guards.sh --selftest && layering && platform && web` → exit 0（文档防回潮「WPS 9 文件 134 例」通过）；
`audit.sh --fast` → **FAIL 0 ｜ WARN 6**；`cargo fmt --all --check` → exit 0；
`cargo clippy --workspace --all-targets -- -D warnings` → exit 0（仅 proc-macro-error2 future-incompat 提示）；
`cargo test -p voucher-api --test p1_commands` → 4 passed / 0 failed。
原始日志：`签收复跑/日志/guards-four-after-t20.txt`、`audit-fast-after-t20.txt`、`fmt-after-t20.txt`、`clippy-after-t20.txt`、`p1-commands-after-t20.txt`。
至此 §7.3 的三项红全部闭合：**签字基线 `56b4b5d` 与当前 `51fd8d2` 均为全绿**，P1 结论不变。

#### 7.3.1 生产重装独立复核（2026-11-26 14:0x，verifier 自跑，不采信转述）

原始输出：`签收复跑/生产重装-独立复核-after-t20.txt`。六项逐条（全部由本机命令直接读出，未使用他人结论）：

| # | 检查 | 实测 |
| --- | --- | --- |
| 1 | `ls -l` 生产二进制 | `/Users/apple/Library/Application Support/Center/bin/center-server`，**Nov 26 13:58**，10,598,192 bytes |
| 2 | `codesign -v` | exit 0；`codesign -dv`：Mach-O thin (arm64)、`flags=0x2(adhoc)`、`Signature=adhoc` |
| 3 | `curl -s -o /dev/null -w '%{http_code}' http://127.0.0.1:8787/api/health` | **200**；body `{"ok":true,"version":"0.25.0"}` |
| 4 | `pgrep -fl 'Center/bin/center-server'` | **30646** `/Users/apple/Library/Application Support/Center/bin/center-server` |
| 5 | `tail -8 …/VoucherStudio/logs/center-server.err.log` | `P2Gate 已按签署授权 Open：signed_by=用户本人（长期只读授权确认单 v0.1，2026-11-25） signed_at=2026-11-25T22:27:00+00:00 tables=[3, 4] daily=22:00`、`WPS 扫描调度：下一次 22:00（28867 秒后）`、`Center 服务端已监听 http://127.0.0.1:8787`；**13:58:50 有一条「退出前备份完成：voucher-snapshot-20261126-135850.zip」**（换二进制前自动备份） |
| 6 | 生产库 `sqlite3 -readonly` 计数 | **vouchers=368、parties=74、projects=63、documents=0、payments=0、settlements=0**（P1 三表已建、无单据行，与首轮副本一致；**生产库全程只读，未写**） |

补充两条独立证据（本轮新增、比「装没装」更硬）：

- **二进制确实构建于 P1 代码之后**：二进制 mtime `2026-11-26T13:58:50` 晚于 `48ba417`（13:25:19，P2 代码）与 `51fd8d2`（13:52:05，仅文档）；且 `48ba417` 新增的字面量 `_raw_text` / `_http_status` / `captured_at` / `<unserializable>` 在二进制中各出现 1 次，说明不是旧产物换名。
- **生产前端也是当前构建**：`~/Library/Application Support/VoucherStudio/web/assets/DataPage-bx9cHlCM.js` 与本仓库 `dist/assets/DataPage-bx9cHlCM.js` **同名（内容哈希一致）**，且该文件内含「单据状态」字样 → P1 的「单据状态」列已随本次重装上线（真机目视仍按挂账等次日 UI 复核）。

**判据坑（务必记住，避免下次重复踩）**：**不要用 `strings` 判「P1 命令是否在二进制里」**。实测
`strings -a <bin> | grep -c` 对 `document_create` / `document_list` / `settlement_create` **均为 0**，
对**旧有、确定已在生产跑过的** `counterparty_list` 同样为 0——命令名与函数名在构建产物里不是可 grep 的字符串字面量。
可用的判据是：① `crates/voucher-api/tests/p1_commands.rs` 在当前 HEAD 全绿（本轮实跑 4 passed）；
② 二进制构建时间戳与来源提交的时间关系；③ 源文件路径字面量存在（`documents.rs`=2、`services/documents`=1）。
另外注意 `nm` 对内部符号也不可见（`nm <bin> | grep -ci documents` = 0），同样不能作否定判据。

**未做**：未对生产 `/api/cmd` 发起任何调用（需要生产访问密码，且写类命令会改生产数据；读类命令亦需登录态）——
「命令在真实入口可用」仍以 `p1_commands` 集成测试 + 构建时间戳 + 模块路径字面量为判据，待 22:00 WPS 轮次与次日 UI 复核一并确认。

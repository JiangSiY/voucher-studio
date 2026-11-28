# P5 生产库副本整验（2026-11-27，t92）

- **执行人**：verifier（独立取证，不采信实现方自述）
- **代码基线**：`git rev-parse HEAD` = **`37f603d`**（feat(web): 台账模板改「勾选行才导」…），工作树开工时 **0 行**
- **被测二进制**：`cargo build -p voucher-cli` / `-p center-server`，均由 `37f603d` 现场编译（`target/debug/voucher-cli` 22,780,112 B @ 19:02）
- **数据来源**：`sqlite3 "file:$HOME/Library/Application Support/VoucherStudio/voucher.db?mode=ro" ".backup …"` 取生产库副本；全程临时目录 `/tmp/t92/<时间戳>/`，`CENTER_SECRETS_FILE` 指向临时文件，未碰钥匙串、未调 WPS/DeepSeek、未装生产、未占 8787（临时服务用 **8861**，用完关停）
- **原始日志**：本目录 `日志/`（31 份，编号即执行顺序）、`源码/`（造数与查询 SQL）

## 结论

**副本整验通过（7 项必查全通过）。另记 1 处边界违规（由我造成，见 §8，已单独报 captain）——迁移本身的数据安全性不受影响。**

| # | 必查项 | 结果 | 证据 |
|---|--------|------|------|
| 1 | 迁移前基线（368/74/63、新表 0 行、`user_version=4`） | 通过 | `日志/01-pre-migration.txt` |
| 2 | 两遍迁移幂等、`SCHEMA_VERSION` 未 bump、`user_version` 仍 4 | 通过（schema 哈希逐字节相同） | `日志/02`、`03`、`04`、`05`、`06`、`07` |
| 3 | 迁移后 368/74/63 与各表行数不变 | 通过（含 `documents` 7 行的旧库样本） | `日志/03`、`07`、`16`、`17`、`21` |
| 4 | 21 值 CHECK 落地、`v_biz_type_role` 21 行、旧 8 值改名映射可查且行数不变 | 通过（逐个值实测） | `日志/08`、`09`、`13`、`14`、`16`、`17` |
| 5 | `payments.original_no` 列存在 | 通过 | `日志/10` |
| 6 | 新代码跑 `paste_render({"table":"documents"})` 与 `biz_type_list` | 通过（17 列/7 行；21+5+21+7） | `日志/24`、`25`、`26`、`27` |
| 7 | 六视图与索引齐全 | 通过（6 视图、documents 5 索引、payments 4、settlements 2） | `日志/11`、`12`、`29`、`30` |

## 0. 方法（为什么用两种副本）

| 副本 | 取得方式 | 用途 |
|------|----------|------|
| `migrate/voucher.db` | 19:01 的 `.backup` 副本（**迁移前的旧格式**：8 值 CHECK、`v_biz_type_role` 8 行、无 `original_no`） | 「旧库升级」主样本：跑两遍迁移，验幂等与数据保全 |
| `legacy-data/voucher.db` | 同上副本 + 我插入 7 行旧值单据（工程款/施工/业务/运输/材料/电费/并网款）+ 1 笔收款 + 1 条核销 | 21 值重建的**改名映射**与「行数不变」实测（生产副本本身 `documents` 0 行，无法验改名） |
| `/tmp/t92/freshcheck/` | 19:06 `cp voucher.db{,-wal,-shm}`（**迁移后**的生产现状） | §8 生产现状核对（`.backup` 不包含 WAL 中已提交的帧，见 §8） |

生产库只读核对一律 `sqlite3 "file://<abs>?mode=ro"` 或 `cp` 后读副本；`voucher-cli` 调用全部显式 `--data-dir /tmp/t92/…`（§8 的教训即来自这条没做到位的一次调用）。

## 1. 必查 1：迁移前基线（生产副本）

```
$ sqlite3 "file://…/prod-copy.db?mode=ro" < 源码/pre-counts.sql.txt
4
vouchers|368
parties|74
projects|63
documents|0
payments|0
settlements|0
meters|0
meter_readings|0
distinct_biz_type|
tables|50
views|v_document_status,v_biz_type_role,v_counterparty_arap,v_project_pl,v_station_cash,v_meter_period
v_biz_type_role_rows|8        ← 旧 8 值词典
```

`distinct_biz_type` 为空 = `documents` 表 0 行（生产从未建过单据）。全量见 `日志/01-pre-migration.txt`。

## 2. 必查 2：两遍迁移、幂等、版本未 bump

```
$ ./target/debug/voucher-cli list-pending --data-dir /tmp/t92/<ts>/migrate
没有待归档凭证。                       ← 第 1 遍 exit 0（日志/02-migrate-run1.txt）
$ …  < 源码/post-counts.sql.txt
4
vouchers|368 … documents|0 … v_biz_type_role|21     ← 迁移已生效（日志/03-after-run1-counts.txt）

$ sqlite3 … "select sql from sqlite_master order by name" | shasum -a 256   ← 第 2 遍之前
04c9b36ec190b912091738a1c13f3a07135a8faa0e75694bcab53b9a373bc1dd
$ ./target/debug/voucher-cli list-pending --data-dir /tmp/t92/<ts>/migrate
没有待归档凭证。                       ← 第 2 遍 exit 0（日志/05-migrate-run2.txt）
$ sqlite3 … "select sql from sqlite_master order by name" | shasum -a 256   ← 第 2 遍之后
04c9b36ec190b912091738a1c13f3a07135a8faa0e75694bcab53b9a373bc1dd   ← 逐字节相同
```

- 两遍之后 `user_version` 仍是 **4**，`SCHEMA_VERSION` 未 bump（`日志/03`、`07`）。
- 幂等判据用**整库 schema 哈希**（`sqlite_master` 全量 `sql` 排序后 sha256）：第二遍没有重建表、没有重建视图、没有重复插行。
- 副本里无 `documents__biz_type_new` 残留（`日志/07` 追加查询：`leftover_migrate|0`）。

## 3. 必查 3：行数不变

| 表 | 迁移前 | 迁移后（第 1 遍） | 迁移后（第 2 遍） |
|----|--------|------------------|------------------|
| vouchers | 368 | 368 | 368 |
| parties | 74 | 74 | 74 |
| projects | 63 | 63 | 63 |
| documents | 0 | 0 | 0 |
| payments / settlements | 0 / 0 | 0 / 0 | 0 / 0 |
| tables | 50 | 50 | 50 |

旧库样本（`legacy-data`，7 行单据）迁移后：`documents 7 / payments 1 / settlements 1`，`foreign_key_check=0`，`user_version=4`（`日志/17`、`21`）。

## 4. 必查 4：21 分类词表 + 旧 8 值改名

**（a）`documents` 的 CHECK 已换成 21 值**（`日志/08-documents-ddl.txt` 原文节选）：

```sql
CREATE TABLE "documents" (
    id                TEXT PRIMARY KEY,
    direction         TEXT NOT NULL CHECK (direction IN ('receivable','payable','stock')),
    biz_type          TEXT NOT NULL CHECK (biz_type IN ('工商业安装款','并网款','运维服务','材料','施工外包','上料','业务费','运费','合作方分成','自持电站建设','并网费用','电站运维成本','电站租金','职工薪酬','业务招待','车辆费用','施工意外险','其他报销','电费','往来款','未分类')),
    sub_type          TEXT CHECK (sub_type IS NULL OR sub_type IN
                          ('领用出库','采购入库','退货入库','盘亏','盘盈')),
```

`grep -o "biz_type IN ([^)]*)" | tr ',' '\n' | wc -l` = **21**。

**（b）`v_biz_type_role` 21 行**（`日志/09-v-biz-type-role.txt`）：

```
  biz_type        role
------------  ------------
上料          cost          业务费        cost          合作方分成    cost
施工外包      cost          材料          cost          运费          cost
电费          electricity   业务招待      expense       其他报销      expense
并网费用      expense       施工意外险    expense       电站租金      expense
电站运维成本  expense       职工薪酬      expense       车辆费用      expense
自持电站建设  investment    工商业安装款  revenue       并网款        revenue
运维服务      revenue       往来款        transfer      未分类        unclassified
```

角色分布：revenue 3 / cost 6 / investment 1 / expense 8 / electricity 1 / transfer 1 / unclassified 1 = **21**。

**（c）旧 8 值 → 新值映射（逐行实测）**——造数见 `源码/legacy-seed.sql.txt`，迁移前（`日志/14`）：

```
lg-业务|业务|20000    lg-工程款|工程款|100000   lg-并网款|并网款|40000
lg-施工|施工|60000    lg-材料|材料|30000       lg-电费|电费|8600     lg-运输|运输|5000
docs=7 pays=1 sets=1 bizrole_rows=8
```

迁移后（`日志/16`）：

```
lg-业务|业务费|20000       lg-工程款|工商业安装款|100000   lg-并网款|并网款|40000
lg-施工|施工外包|60000     lg-材料|材料|30000             lg-电费|电费|8600   lg-运输|运费|5000
```

- 四个旧值**全部改名**（工程款→工商业安装款、施工→施工外包、业务→业务费、运输→运费），同名四值（材料/并网款/电费）与本次新增值原样不动。
- **行数不变**：7 行 → 7 行；金额、日期、往来、项目、备注列逐行对照未变（`日志/14` vs `日志/16`）。
- **不静默丢行**：`documents d JOIN v_biz_type_role b ON b.biz_type=d.biz_type` = **7**（若有漏映射会 <7）；`settlements` 1 行仍指向 `lg-工程款`，`pragma_foreign_key_check` = **0**（`日志/17`）。
- 旧库样本同样跑了两遍：第二遍前后 schema 哈希一致、`documents` 仍 7 行、字典 21 行（`日志/18`–`21`）。

## 5. 必查 5：`payments.original_no`

```
$ sqlite3 … "pragma table_info(payments);"        （日志/10-payments-table-info.txt）
0|id|TEXT|1||1
1|direction|TEXT|1||0
2|pay_date|TEXT|1||0
3|account|TEXT|1||0
4|amount_cents|INTEGER|1||0
5|party_code|TEXT|1||0
6|project_code|TEXT|1||0
7|voucher_id|INTEGER|0||0
8|note|TEXT|1||0
9|created_at|TEXT|1||0
10|updated_at|TEXT|1||0
11|original_no|TEXT|1||0        ← 新列，NOT NULL DEFAULT ''
```

## 6. 必查 6：新代码上的 `paste_render` 与 `biz_type_list`

临时服务：`CENTER_DATA_DIR=/tmp/t92/<ts>/legacy-data`（迁移后的旧库样本，7 张单据）、`CENTER_ADDR=127.0.0.1:8861`、`CENTER_WEB_DIR=<repo>/dist`、`CENTER_PASSWORD=t92-verify-2026`、`CENTER_SECRETS_FILE` 临时文件；`POST /api/auth/login` 后逐条 `POST /api/cmd/<命令>`（用完关停，`日志/22-health.txt`、`23-login.json`）。

**（a）`paste_render {"table":"documents"}`** → HTTP 200，`{header, rows, rowCount, tsv}`：

```
rowCount: 7   header 列数: 17   rows: 7   problems: None
header: ['日期','类型','分类','去向','单据金额','摘要','物料名称','数量','单位','票据类型',
         '发票号','开票日期','调整额','调整原因','记账状态','凭证号','备注']
first row: ['2026/05/07','应收','并网款','公司费用','400.00','','','','','','','','0.00','','未记账','','']
tsv 首行: 2026/05/07\t应收\t并网款\t公司费用\t400.00\t…\t0.00\t\t未记账\t
```

导出里出现的「分类」取值集合（`日志/27`）：`['业务费','工商业安装款','并网款','施工外包','材料','电费','运费']` —— 全是 21 值成员，旧值零残留。

**（b）`paste_render {"table":"payments"}`** → 200，8 列 / 1 行，**首列就是「原单号」**（`original_no` 已接进模板）：

```
header: ['原单号','日期','方向','金额','账户','备注','记账状态','凭证号']   rowCount: 1
```

**（c）`biz_type_list`** → 200，四个键：

```
bizTypes: 21   ['工商业安装款','并网款','运维服务','材料','施工外包','上料','业务费','运费','合作方分成',
               '自持电站建设','并网费用','电站运维成本','电站租金','职工薪酬','业务招待','车辆费用',
               '施工意外险','其他报销','电费','往来款','未分类']
stockSubTypes: 5 ['领用出库','采购入库','退货入库','盘亏','盘盈']
bizTypeRoles: 21  {'工商业安装款':'revenue', … ,'未分类':'unclassified'}
roleLabels: 7    {'revenue':'收入','cost':'项目成本','investment':'投资','expense':'期间费用',
                  'electricity':'电费','transfer':'不进损益','unclassified':'未分类'}
```

→ 「21 + 5 + 21 + 7」四项与 `schema.rs` 的 `BIZ_TYPES` / `STOCK_SUB_TYPES` / `BIZ_TYPE_ROLES`、`paste.rs` 的 `ROLE_LABELS` 同源同数。

## 7. 必查 7：视图与索引

```
$ sqlite3 … "select name from sqlite_master where type='view' order by name;"     （日志/11）
v_biz_type_role
v_counterparty_arap
v_document_status
v_meter_period
v_project_pl
v_station_cash
```

索引（`日志/12`、`30`，按表）：

- `documents` 5 个：`idx_documents_biz_type` / `idx_documents_date` / `idx_documents_party` / `idx_documents_project` / `idx_documents_voucher`（部分唯一，重建后按原名恢复）
- `payments` 4 个：`idx_payments_date` / `idx_payments_party` / `idx_payments_project` / `idx_payments_voucher`
- `settlements` 2 个：`idx_settlements_document` / `idx_settlements_payment`
- 全库无 `documents__biz_type_new` 残留（`leftover|0`）

## 8. 边界违规记录（我造成，已单独报 captain）

**事实**：19:02 我执行 `./target/debug/voucher-cli list-pending --help`（想查帮助）——`--help` 不被识别，命令按**默认数据目录**（`~/Library/Application Support/VoucherStudio`）真跑了一次 `list-pending`，其 `CoreContext::init` 对**生产库**执行了 P5 迁移。这是我今天唯一一次写生产，超出「只在副本上整验」的边界。

**影响范围（只读核对）**：

- 生产目录 19:00–19:10 只有 `voucher.db-wal` 变化（mtime 19:02，383,192 B），`voucher.db` 主文件 mtime 仍 08:12 → 迁移落在 WAL，未 checkpoint。
- 生产库现状（读 `db+wal+shm` 副本，`日志/29`）：`quick_check=ok`、`user_version=4`、vouchers **368**、parties **74**、projects **63**、documents/payments/settlements/meters/meter_readings 全 **0**、`v_biz_type_role` **21** 行、`original_no` 存在、6 视图、`documents` 5 索引、`foreign_key_check=0`、无临时表残留。
- **业务数据零变化**：`documents` 本来就是 0 行，重建无行可迁；`vouchers/parties/projects` 计数与 19:01 副本一致。

**当前风险（需运维决策，已报 captain）**：生产 8787 仍跑 08:12 的旧二进制（pid 31348 未重启），其按旧 8 值 CHECK 写 `documents`；磁盘 schema 已是 21 值 → 此刻若在生产新建单据并用旧名（工程款/施工/业务/运输）会被 CHECK 拒绝。装 P5 新二进制并重启即消除。我**未**做回滚/checkpoint 等任何后续写入。

**方法学教训（对后来者有用）**：
1. `voucher-cli` 的 `--help` 不是帮助入口：`list-pending` 一旦缺 `--data-dir` 就会落到生产目录并触发 `CoreContext::init`（也就是迁移）。任何 CLI 调用都要显式 `--data-dir`，或先 `ls` 确认库文件。
2. 对**运行中的 WAL 库**，`sqlite3 … ".backup"` 取到的副本可能**不含 WAL 里已提交的帧**（本机实测：19:01 的 `.backup` 副本是迁移前状态，同刻 `cp db+wal+shm` 的副本含迁移结果）。要「当前真实状态」请 `cp` 三件套；要「迁移前快照」反而可以用 `.backup`——但两者必须分别标注，不能混为一谈。

## 9. 复现命令

```bash
# 0) 取副本（只读；要当前状态就带上 -wal/-shm）
sqlite3 "file:$HOME/Library/Application Support/VoucherStudio/voucher.db?mode=ro" ".backup /tmp/t92/prod-copy.db"
cp "$HOME/Library/Application Support/VoucherStudio/voucher.db"{,-wal,-shm} /tmp/t92/fresh/

# 1) 迁移前基线
sqlite3 "file:///tmp/t92/<ts>/prod-copy.db?mode=ro" < 源码/pre-counts.sql.txt

# 2) 两遍迁移（务必显式 --data-dir）
cp /tmp/t92/prod-copy.db /tmp/t92/<ts>/migrate/voucher.db
CENTER_SECRETS_FILE=/tmp/t92/<ts>/secrets.json ./target/debug/voucher-cli list-pending --data-dir /tmp/t92/<ts>/migrate
sqlite3 /tmp/t92/<ts>/migrate/voucher.db "select sql from sqlite_master order by name" | shasum -a 256
CENTER_SECRETS_FILE=/tmp/t92/<ts>/secrets.json ./target/debug/voucher-cli list-pending --data-dir /tmp/t92/<ts>/migrate
sqlite3 /tmp/t92/<ts>/migrate/voucher.db "select sql from sqlite_master order by name" | shasum -a 256   # 应逐字节相同

# 3) 旧值改名（造数后同样两遍）
cp /tmp/t92/prod-copy.db /tmp/t92/<ts>/legacy-data/voucher.db
sqlite3 /tmp/t92/<ts>/legacy-data/voucher.db < 源码/legacy-seed.sql.txt
CENTER_SECRETS_FILE=/tmp/t92/<ts>/secrets.json ./target/debug/voucher-cli list-pending --data-dir /tmp/t92/<ts>/legacy-data

# 4) 命令层（临时端口，勿用 8787）
CENTER_DATA_DIR=/tmp/t92/<ts>/legacy-data CENTER_ADDR=127.0.0.1:8861 CENTER_WEB_DIR="$PWD/dist" \
  CENTER_PASSWORD=t92-verify-2026 CENTER_SECRETS_FILE=/tmp/t92/<ts>/secrets-server.json ./target/debug/center-server &
curl -c c.txt -H 'content-type: application/json' -d '{"password":"t92-verify-2026"}' http://127.0.0.1:8861/api/auth/login
curl -b c.txt -H 'content-type: application/json' -d '{"table":"documents"}' http://127.0.0.1:8861/api/cmd/paste_render
curl -b c.txt -H 'content-type: application/json' -d '{}' http://127.0.0.1:8861/api/cmd/biz_type_list
```

（`legacy-data` 的 `auth_users`/`auth_sessions` 是生产库带过来的行，直接登录会「密码不正确」；在副本上清空这两张表后再用 `CENTER_PASSWORD` 首次设密即可——只清副本，不碰生产。）

## 10. 未做与限制

- 未在生产上跑 `paste_render` / `biz_type_list`（需生产口令；且生产 `documents` 0 行，导不出内容），只在副本起的临时服务上跑。
- 未验证「生产已有 21 值单据时的重建」（生产 `documents` 0 行；旧库样本已用 4 个旧值 + 3 个同名值覆盖改名与行数保全）。
- 未做 `checkpoint`、未回滚、未重启生产服务；§8 的选项留给 captain / 用户拍板。
- 结论只到「副本整验通过」，不含签收字样（签收由用户本人做）。

---

# 用户签收（2026-11-28）

- **原话**：「签 p4 和 p5」
- **日期**：2026-11-28
- **来源**：**用户本人在会话中直接下达，非 captain 转述**
- **签收基线**：`8cbc72e7e333a87a02b468156cbd411885cf7a21`
  （`docs: P5 终局计数统一——648（348+300）/ 53 段 822·824 / 64 文件 414 例`）
- **记录人**：verifier（只登记用户决定与范围，不代签、不改任何结论）
- **签收依据**：本目录副本整验（7 项必查全通过，见上）＋ 下方装机事实（由 captain 实测）；签收对象是**装到生产的那一版 P5**。

## 签收范围

1. **21 分类七组词表**：收入 3（工商业安装款/并网款/运维服务）、项目成本 6（材料/施工外包/上料/业务费/运费/合作方分成）、投资 1（自持电站建设）、期间费用 8（并网费用/电站运维成本/电站租金/职工薪酬/业务招待/车辆费用/施工意外险/其他报销）、电费 1、往来款 1、未分类 1；含 `documents` 表按 21 值 `CHECK` **重建**（旧 8 值改名映射：工程款→工商业安装款、施工→施工外包、业务→业务费、运输→运费，重建不丢行）。
2. **台账粘贴模板**：T1 单据 17 列、T2 收款/付款 8 列（先校验后生成、坏行整批拒导）。
3. **`payments.original_no` 原单号**：列落地，T2 首列「原单号」。
4. **复制模板「勾选行才导」**：数据页勾选行 → 按选中行导出（此前是整页导出）。

## 装机事实（作为签收前提）

> 以下数值**由 captain 于 2026-11-27 装机后实测**，登记在案供签收对照；不是本轮（2026-11-28）verifier 复测的数字。

| 项 | 实测值 |
|----|--------|
| 生产二进制 | `~/Library/Application Support/Center/bin/center-server`，**10,910,448 B**，**Nov 27 20:13** |
| sha256（前 16） | `dc806a0a75136aad03ce64ce` |
| 进程 | pid **11770** |
| `/api/health` | HTTP **200**，`{"ok":true,"version":"0.25.0"}` |
| 生产库（只读） | `user_version=4`、vouchers **368**、parties **74**、projects **63**、documents/payments/settlements/meters/meter_readings 全 **0**、`quick_check=ok` |
| 前端 | 生产 `web/assets` 与仓库 `dist` **同名同哈希** |

> 注：本目录 §8 记录了我 2026-11-27 一次误写生产（`voucher-cli list-pending --help` 落到默认数据目录，对生产库跑了 P5 迁移）。**该次写入即上述 21 值 schema 的由来**，业务数据零变化（生产 `documents` 0 行）；20:13 这次装机把二进制与 schema 对齐，故签收的是对齐后的状态。

## 已知限制（如实列，不粉饰）

1. **不新增「已粘贴」标记**：同一批数据重复复制会在台账里出现两遍（用户 2026-11-27 拍板：台账不是软件的主录入入口，去重交给人工核对，不为此加状态列/加表）。
2. **单次导出上限 2000 行**（`PASTE_MAX_ROWS`）：超限**报错、不截断**，需缩小筛选/分批导出。
3. **`ids` 挑行在命令层内存完成**：勾选几百行没问题，勾「全选上万行」会把 id 全量取进内存再过滤；大库要改成 SQL 层 `WHERE id IN (…)`（已挂账，见开发日志）。
4. **数据页勾选目前只服务导出**：勾选态与「批量改状态」不是同一套逻辑，勾了再点批量操作不会自动带上这些行。
5. **模板不含关联列与公式列**（用户 2026-11-27 拍板）：T1/T2 是「台账能直接粘贴的纯值表」，关联（往来/项目编码→名称）与公式列由台账侧自己算，软件不代填。

## 不在本次签收范围

- P4 主数据九字段与 OCR 校验（见 `docs/验收基线/证据/2026-11-27-P4/README.md` 的签收节）。
- P2 聚合视图、P3 电表电费（各自独立签收）。
- 台账侧「粘贴后核对」的人工流程（属用户操作口径，不在软件验收范围）。

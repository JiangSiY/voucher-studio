# voucher-studio 架构与 UX/UI 重设计（v1，用于评审与排期）

日期：2026-11-26
输入：用户 9 条功能要求 + 7 项功能范围 + 台账 V5 字段设计
现状依据：`docs/评审-架构现状与电费链缺口.md`（`aab5939`）、`docs/调研-台账V5-替代可行性.md`（`f66d279`）、`docs/方案-主数据与台账字段对齐及粘贴模板.md`（`7d1af14`）

## 0. 边界与假设

- **已核实**：技术栈 Rust 2021（`voucher-core`/`voucher-api`/`voucher-cli`/`center-server`）+ SQLite（`schema.rs` 997 行 / 40+ 表 / `SCHEMA_VERSION=4`）+ Vue 3 + TS + Vite + Pinia；桌面壳已于批一删除，现为纯 Web（launchd + tailscale serve）。
- **已核实**：台账 V5 现网 10 表 / 143 字段 / 973 行（2026-11-26 一次 `get_schema` 只读）。
- **已确认（2026-11-26 用户补充）**：金蝶 = **KIS 迷你版 14.0，无导入功能，只能手工录入** → 汇总凭证的交付物是"抄单纸"，不是导入文件。
- **已确认**：打印 = **A4 单面**，第一页汇总表格，其后「图片 / PDF 缩略图 + 附件名」；不考虑双面（无自动双面，且对纸质备份双面有安全顾虑）。
- **已确认（指标口径）**：OCR 精度目标见 §7.1；基线需真实样本，标注 **(待补充：以某月 100 张真实凭证测基线准确率)**。
- 用户输入中的术语冲突见 §1.2，不擅自取舍。

## 1. 现状架构对照

### 1.1 逐条对照（9 条要求）

| # | 功能要求 | 现状承载 | 结论 | 原因 |
|---|---|---|---|---|
| 1 | 凭证账单 → 单据表，分类应收/应付，类型含工程款/并网款/材料/施工/业务/运输/上料 | `vouchers`+`voucher_ext.doc_type`(7 值)/`category`(21 值) | **部分** | `工程款…上料` 在台账里是「分类」，不是「类型」（类型只有 应收/应付/仓库）；软件把两者都存成字符串，但**没有"类型↔分类"的约束**，录错不报错 |
| 2 | 电费单 → 单据表，分类应收、类型电费 | `doc_type` 含「电费」；`meter_no`/`meter_month` 两列 | **部分** | 只有命名输入，无读数/倍率/电价 → 电量与分成算不出（评审 B2） |
| 3 | 出库单 → 单据表，分类 领用出库/采购入库/退货入库/盘亏/盘盈 | 无 | **不能** | 台账无这 5 个分类值；软件 `category` 白名单来自台账 21 值，同样没有；也没有"出入库数量"的独立行模型 |
| 4 | 收付凭证 → 资金流水表，收/付，与应收应付**核销** | `flow_dir` 两值有；核销关系无 | **不能** | 评审 B1：无 `settlements`，`voucher_links` 只有 explains/detail |
| 5 | 无账期直接收付也必须**先录单据再核销** | 无 | **不能** | 没有核销模型，也就没有"必须先有单据"的校验点 |
| 6 | 客户/供应商/员工 → 往来对象表 | `counterparties.kind` 只有 customer/supplier | **部分** | 台账 7 值（客户/供应商/施工队/业务/运输/上料/员工），软件缺 5 值 |
| 7 | 合同 → 项目信息入项目表 | `projects`（9 列）+ 合同名 H-1′ | **部分** | 缺 合同编号/付款条件/地址/投资比例/并网日期/业务员/施工队/归档三件套 |
| 8 | 单据关联往来对象与项目，核算：①往来对象应收应付/已收已付/未收未付 ②项目收入/成本/毛利 ③独资合资电站电费应收未收与投资现金回流 | key 字段有；聚合层无 | **不能** | ①缺结算模型 ②无按项目聚合服务（评审 I3）③无电站口径定义 |
| 9 | 电表/电费表辅助核算期间电费，方便填电费单 | 无 `meters` | **不能** | 评审 B2：19 只电表的电价/倍率只在台账 |

### 1.2 输入内部的口径冲突（如实标出）

| # | 冲突 | 影响 |
|---|---|---|
| R-1 | 要求 1 说"类型包含工程款、并网款、材料、施工、业务、运输、上料"，但台账「3 单据.类型」只有 应收/应付/仓库，上述 7 个是**分类**的值 | 若按字面把"类型"扩成 7 值，会与台账类型三值、与 requirement 2 的"类型电费"三套并存；本文按"类型=应收/应付/仓库(出库)"、那 7 个归**分类**实现（与台账一致），需确认 |
| R-2 | 要求 2 说电费单"类型为电费"，但台账类型三值无电费 | 同上：电费在台账是**分类**=电费；软件 `doc_type` 有「电费」是历史遗留的第三种轴 |
| R-3 | 要求 3 出库单 5 个分类在台账不存在 | 需新增枚举域；台账粘贴时这 5 类无对应值，只能不进单据表或映射到「去向」 |
| R-4 | 要求 1/3 都是"入单据表"，但要求 1 分类只给应收/应付 | 单据表需第三类 `stock`（出入库），否则出库单无处安放 |

## 2. 差距与问题清单（按影响排序）

| 序 | 差距 | 影响要求 | 现状证据 | 量级 |
|---|---|---|---|---|
| D1 | 无核销模型（单据↔收付款） | 4/5/8 | 评审 B1 | 3–5 人日 |
| D2 | 无派生聚合层（按往来对象/项目/电站） | 8 | 评审 I3 | 2 人日（依赖 D1） |
| D3 | 无 `meters` 与读数 | 2/9 | 评审 B2 | 1.5–2 人日 |
| D4 | 出库/入库单据模型缺失 | 3 | `category` 无这 5 值 | 2 人日 |
| D5 | 历史 368 张无类型 | 1/2/3/7/8 的派生面 | `voucher_ext` 0 行 | 1.5 人日（决策后） |
| D6 | 主数据只有 2 类、且与凭证文本双源 | 6/8 | `counterparties.kind` 2 值；`vouchers.counterparty` 文本 | 1 人日 |
| D7 | 项目缺 8 字段 | 7 | 方案 §4.1 | 0.5 人日 |
| D8 | 台账粘贴模板无 | 功能范围 2 | 方案 §5 | 2 人日 |
| D9 | 双向对比对账只有 `ledger_check`（主键比对，六类差异） | 功能范围 3 | `ledger_check.rs` | 1 人日增强 |
| D10 | 金蝶汇总凭证只出 KIS CSV 平铺 | 功能范围 4 | `accounting.rs:822` | 0.5 人日（格式待定） |
| D11 | 打印模板仅 PDF 日报 | 功能范围 5 | `pdf.rs` | 1 人日（版式待定） |
| D12 | OCR 只填字段、无"核销建议" | 功能范围 6 | `ocr_*` | 1 人日 |
| D13 | 备份恢复已有（每日/关前/手动 + 启动恢复） | 功能范围 7 | 批一已迁 center-server | 0（已达标） |

## 3. 目标架构

### 3.1 数据模型（新增/改造）

**新增 5 表**（不改 `vouchers` 主表，不 bump `SCHEMA_VERSION`，全部走幂等 `ADD COLUMN` / `CREATE TABLE IF NOT EXISTS`）：

```
counterparties 扩 kind 到 7 值，加 company_id/company_name
  kind: customer | supplier | employee | crew | business | transport | loading

projects 扩 8 列：contract_no, pay_terms, address, invest_ratio, grid_date,
                   salesman_id, crew_id, archive_status/date/location(3 列)

meters(id TEXT PK, meter_no TEXT UNIQUE, price REAL, ratio REAL,
       project_id TEXT, read_cycle TEXT, status TEXT)

meter_readings(id TEXT PK, meter_id TEXT, period TEXT,          -- YYYY-MM
       prev_reading REAL, curr_reading REAL,
       qty REAL, amount_cents INTEGER, share_ratio REAL, share_cents INTEGER,
       voucher_id INTEGER, created_at TEXT)

documents(id TEXT PK, kind TEXT{receivable|payable|stock},
       sub_kind TEXT,                                            -- 领用出库/采购入库/退货入库/盘亏/盘盈
       category TEXT, dest TEXT, doc_date TEXT, due_date TEXT,
       counterparty_id TEXT, project_id TEXT,
       amount_cents INTEGER, adj_cents INTEGER, adj_reason TEXT,
       invoice_no TEXT, invoice_date TEXT, ticket_type TEXT,
       quantity REAL, unit TEXT, material_name TEXT,             -- 出入库用
       gl_voucher_no TEXT, archive_status/date/location TEXT,
       voucher_id INTEGER, source_doc_ref TEXT,                  -- 台账行键
       note TEXT, created_at/updated_at)

payments(id TEXT PK, direction TEXT{in|out}, pay_date TEXT, account TEXT,
       amount_cents INTEGER, counterparty_id TEXT, project_id TEXT,
       voucher_id INTEGER, note TEXT, created_at)

settlements(id TEXT PK, document_id TEXT, payment_id TEXT,
       amount_cents INTEGER, settled_at TEXT, note TEXT,
       UNIQUE(document_id, payment_id))
```

关系：
- `vouchers` 1–0..1 `documents`（应收/应付/出入库单各一张凭证）
- `vouchers` 1–0..1 `payments`（收付款凭证）
- `documents` 1–N `settlements` N–1 `payments`（多对多核销，带金额）
- `documents.counterparty_id` → `counterparties.id`；`documents.project_id` → `projects.id`
- `meter_readings.voucher_id` → `vouchers.id`；`meter_readings.meter_id` → `meters.id`
- 保留 `voucher_ext`（OCR/命名/发票等凭证级字段），但**不再作为核销与类型的唯一来源**：`doc_type/category/project_key` 迁到 `documents`，`voucher_ext` 只留 `archive_name/gl_*/meter_no/meter_month`（过渡期双写）

**只读视图（派生口径的实现载体，不落表）**：

| 视图 | 口径 | 对应要求 |
|---|---|---|
| `v_document_status` | `recv = SUM(settlements.amount)`；`unsettled = amount - adj - recv`；状态：≤0 或 |unsettled|≤0.01 → 已结清；<0 → 多收待处理；≤2 → 待抹零；否则 未结清 | 1/4/5 |
| `v_counterparty_arap` | 按 `counterparty_id` 分组：应收 `SUM(kind=receivable).amount`、已收 `SUM(settlements on receivable)`、未收 = 差；应付同理 | 8① |
| `v_project_pl` | 收入 = `SUM(kind=receivable AND biz_domain=项目收入)`；成本 = `SUM(kind=payable AND biz_domain IN (项目成本,运维))`；毛利 = 收入−成本 | 8② |
| `v_station_cash` | 电费应收 = `SUM(documents where category=电费 AND project=Y)`；电费已收 = 结算额；**投资现金回流** = `SUM(payments in where project=Y AND category IN (电费回款,投资回流))`，回本率 = 回流 ÷ 项目成本（仅全资/合资） | 8③ |
| `v_meter_period` | 电量 = `(curr−prev)×ratio`；电费 = `qty×price`；分成 = `电费×share_ratio` | 2/9 |

> 派生**不落列**：全部用视图 + 只读聚合服务（`services/aggregate.rs`）计算，与台账"公式列"对齐但不复制公式。列表页如需性能，可加物化缓存表 `agg_cache(key, payload, version, built_at)`，由写操作失效，不属于业务数据。

### 3.2 模块划分

| 层 | 模块 | 职责 |
|---|---|---|
| domain | `documents.rs` | 单据增删改、状态机（草稿/已核销/部分核销）、`sub_kind` 白名单 |
| domain | `payments.rs` | 收付款录入、强制"必须有单据才能核销"的校验 |
| domain | `settlements.rs` | 核销、反核销、超额校验（`SUM ≤ amount + adj`）、幂等 |
| domain | `meters.rs` | 电表主数据 + 抄表读数 + 三公式计算 + 与凭证金额比对 |
| domain | `parties.rs` | 往来对象 7 类、同名备注规则、员工/施工队 |
| domain | `projects.rs` | 项目 8 字段、合同编号序列、归档三件套 |
| derive | `aggregate.rs` | 四类视图的读取封装，供 API 与 UI 共用（唯一计算入口） |
| ingest | `ocr_*` / `ingestion.rs` | 识别 → 预填 → 归类建议 |
| bridge | `paste.rs`（新） | 台账粘贴模板生成（T1/T2/T3）、行级校验 |
| bridge | `ledger_check.rs` | 双向比对（已有，增强"按 source_doc_ref 定位差异行"） |
| gl | `accounting.rs` | 汇总凭证 + KIS CSV |
| print | `pdf.rs` / `table.rs` | 日报/汇总凭证打印 |
| ops | `backup` / `restore` / `jobs` | 备份、恢复、巡检、只读扫描（已有） |

依赖方向：`domain → derive` 单向；`bridge/gl/print` 只读 domain 与 derive，不写。

### 3.3 关键数据流

**主流程（入账）**
1. 拖入凭证图 → `ocr` 识别 → 预填（金额/日期/对方/摘要）
2. 系统判类型：金额正负 + 对方 + 摘要 → 建议 `kind`（应收/应付/收/付）；用户确认
3. 若为收付款 → 进 `payments`，弹出**核销台**：按对方+项目+金额排序候选单据，默认按金额精确匹配
4. 若无候选单据 → **强制引导"先建单据"**（向导：在本表单内联建一张应收/应付，落两条记录后回到核销），满足要求 5
5. 若为应收/应付 → 进 `documents`；出库/入库 → `documents.kind=stock` + `sub_kind`
6. 填项目/往来对象（下拉来自主数据，未命中可直接新建，回来继续）
7. 生成归档名（`naming`）→ 重命名附件（需授权）
8. 状态：待补附件 → 待入账 → 已入账

**派生与输出**
- 任意时点：`derive` 视图实时算 往来对象/项目/电站 三类核算，无需重算任务
- 月度：`paste.rs` 按筛选生成 T1（单据）/T2（流水）/T3（电费）→ 粘进台账
- 月度：`ledger_check` 拉台账 → 与软件按 `source_doc_ref` 比对 → 差异清单（六类）
- 月结：`accounting` 汇总 → KIS CSV → 手抄/导入金蝶
- 打印：日报/汇总凭证 PDF

### 3.4 派生口径（可直接实现）

```
应收合计(对象) = Σ documents.amount_cents WHERE kind='receivable' AND counterparty_id=?
已收(对象)     = Σ settlements.amount_cents WHERE document.counterparty_id=? AND document.kind='receivable'
未收(对象)     = 应收合计 − 已收 − Σ adj_cents
应付/已付/未付  同上，kind='payable'，settlements 来自 direction='out'

项目收入 = Σ receivable.amount WHERE project_id=? AND biz_domain='项目收入'
项目成本 = Σ payable.amount   WHERE project_id=? AND biz_domain IN ('项目成本','运维')
项目毛利 = 收入 − 成本

电站电费应收 = Σ documents WHERE category='电费' AND project_id=? AND kind='receivable'
电站电费已收 = 对应 settlements 之和
电站现金流回 = Σ payments.amount WHERE project_id=? AND direction='in'
             AND category IN ('电费回款','投资回流')
回本率       = 现金流回 ÷ 项目成本   （仅 业务类型 IN ('全资电站','合资电站')，否则空）
```

存放方式：**不存列**；实现为 `CREATE VIEW`（SQLite 原生）+ `aggregate.rs` 包装；导出/打印时现算。

## 4. UX 方案

### 4.1 角色与高频任务

| 角色 | 高频任务 | 现状痛点 | 设计后 |
|---|---|---|---|
| 本人（数据与财务中枢） | 批量整理凭证、核对台账、月结 | 一张凭证要跳 3 个页面、录两遍 | 单页流水线 + 核销台 |
| 出纳 | 录收付款 | 无单据可核销、只能备注 | 核销台 + 未核销提醒 |
| 仓管 | 出入库 | 无入口 | 出入库单（stock 单据） |
| 施工/业务 | 报项目进度 | 无 | 只读项目视图（暂不开放编辑） |

### 4.2 三条主流程

**流程 A：一张凭证落两个世界（最省事）**
1. 拖图 → 识别 → 左侧原图 + 右侧表单（一屏，不分步）
2. 顶部一个三选一：「应收/应付」「收/付」「出入库」——点一下确定走向，表单字段随之切换
3. 若选「收/付」：右栏底部出现**核销台**（本次实收金额 + 推荐单据前 3 条 + 余额）
4. 保存时一次写：voucher + document/payment (+ settlements)
5. 保存后停留在列表，右下角浮出「下一条」，支持连续录入

**流程 B：无账期直接收付（要求 5 的落点）**
1. 录收款 → 核销台无候选 → 显示黄色条「这笔钱还没有对应单据」
2. 两个按钮：「先建一张应收」（内联向导，只填 对方/项目/分类/金额/日期，其余继承当前凭证）/「挂账为预收」（`payments.unallocated`，进待核销池）
3. 选「先建」→ 自动建 document 并把本次 payment 核销掉 → 提示「已建单据 D-0007 并核销」
4. 不允许"直接保存一条无单据的收款"——这就是要求的硬约束落点

**流程 C：月度台账粘贴与对账**
1. 「导出」页选模板 T1/T2/T3 → 预览表格（列序即台账列序）→ 复制
2. 打开台账 → 粘贴 → 回软件点「已粘贴」记批次
3. 月末「对账」页：拉台账 → 逐行对比 → 差异四色（一致/仅软件/仅台账/字段不符）→ 点击差异行定位到软件凭证/台账行
4. 对账结果可导出为差异报告

### 4.3 减少重复录入的具体手段

| 手段 | 省什么 |
|---|---|
| 单据字段来自凭证（22/35 已有） | 不再二次录入 |
| 核销台默认按金额精确匹配 | 不再手工找单据 |
| 主数据下拉 + 就地新建 | 不再回主数据页再回来 |
| 归档名实时预览（已做） | 不再事后改名 |
| 粘贴模板一次生成三张 | 不再手工对齐列 |
| 电表读数带出电价/倍率（新） | 不再回台账查 |

### 4.4 自动化识别介入点（三处）

1. **录入时**：OCR 预填金额/日期/对方/摘要，低置信度标黄；用户只改标黄项
2. **核销时**：按对方+金额+日期给 3 条候选并标「金额完全匹配」，点一下即核销
3. **粘贴前**：模板行级校验（枚举值、日期格式、金额、必填），错误行标红并给出修正建议，避免粘进台账才报错

## 5. UI 方案

统一信息架构：左侧一级导航（工作台 / 凭证 / 单据·流水 / 台账对账 / 核算 / 主数据 / 设置），列表页统一「筛选条 + 表格 + 右侧详情抽屉」，录入统一「左图右单 + 底部动作条」。

| 界面 | 布局与层级 | 关键交互 |
|---|---|---|
| 凭证录入 | 左 55% 原图（滚轮缩放/拖移），右 45% 表单分区（基础 / 类型相关 / 归档名 / OCR 提示）；底部动作条：保存并下一条 / 保存 / 放弃 | 三选一类型开关；字段标黄=低置信度；归档名常显 |
| 单据表 | 顶部 chip（应收/应付/出入库）+ 筛选条；表格列按类型切换；行内显示 未结 与 状态徽标 | 点击行展开详情抽屉（右侧），含核销历史列表 |
| 资金流水与核销 | 上半：流水列表（收/付分色）；下半：选中后核销台（左：本次金额；中：候选单据列表带余额；右：已核销明细） | 「自动匹配」按钮；「新建单据并核销」按钮；超额即红 |
| 往来对象/项目核算 | 左：对象/项目列表（带 未收/毛利 列）；右：明细 + 时间线（应收→收款→核销） | 点击金额下钻到单据；「发催收」生成文本 |
| 电表与电费 | 表格式主从：上电表档案（19 行），下选中表的按月读数与计算列 | 录读数时实时算电量/电费，与凭证金额不符时红字提示 |
| 模板粘贴 | 三步：选模板 → 预览（列头=台账列头）→ 复制/下载 | 预览里错误行标红；「复制到剪贴板」一键 |
| 汇总凭证与打印 | 左：期间 + 汇总口径选择；右：凭证预览（借贷合计/张数）；底部：导出 KIS CSV / 打印 PDF | 借贷不等时禁止导出 |
| 备份恢复 | 列表（时间/大小/类型）+ 立即备份 + 恢复（二次确认 + 校验和） | 恢复后提示「需重启服务」 |

## 6. 实施建议

| 阶段 | 内容 | 依赖 | 产出 |
|---|---|---|---|
| P0（决策） | 确认 §1.2 的 R-1–R-4 术语口径；确认历史 368 张是否回填 | — | 口径表 |
| P1 | `documents`/`payments`/`settlements` 三表 + 核销台 + 强制先建单据 | P0 | 要求 4/5 通 |
| P2 | `aggregate.rs` 四类视图 + 核算页 | P1 | 要求 8 通 |
| P3 | `meters`/`meter_readings` + 电费录入带出 + 验算 | P0 | 要求 2/9 通 |
| P4 | 项目 8 字段 + 往来对象 7 类 + 出库/入库单据 | P1 | 要求 3/6/7 通 |
| P5 | `paste.rs` T1/T2/T3 + 模板页 | P1–P4 | 功能范围 2 通 |
| P6 | `ledger_check` 双向对账增强 | P5 | 功能范围 3 通 |
| P7 | 抄单纸（供 KIS 手录）+ A4 打印模板 + OCR 核销建议 | P2 | 功能范围 4/5/6 通 |
| P8 | 历史回填（若 P0 选回填） | P4 | 派生面有数 |

依赖要点：**P1 必须早于 P5**（否则模板里的已收/未结为空）；P2 依赖 P1；P8 依赖 P4。

---

以上架构对 9 条要求与 7 项范围的落点见 §1.1 与 §6；三类核算口径见 §3.4；"无账期也必须先录单据"的约束落在 §4.2 流程 B 与 P1 的校验。

## 7. 补充确认（2026-11-26）

### 7.1 OCR 精度：建议指标

| 层级 | 指标 | 门槛 | 检查方式 |
|---|---|---|---|
| 字段 | 金额（分） | **零错误**（差 1 分即算错） | 每批全量比对，错 1 张即登记 |
| 字段 | 日期 | ≥ 99% | 抽检按「同一批 30 张」计 |
| 字段 | 发票号（20 位纯数字） | ≥ 99%，且非 20 位全数字必须标黄 | 长度/字符集可自动判 |
| 字段 | 对方 / 摘要（字符级） | ≥ 95% | 抽检按字符比对（允许别名，如"刘计周/刘继周"记 0 分） |
| 单据 | 金额 + 日期同时正确 | ≥ 98% | 每批统计 |
| 单据 | **未标黄却错误的占比** | ≤ 1% | 这是"可信度"的核心指标 |
| 效率 | 需人工改动字段数 / 张 | ≤ 2 个 | 每批统计 |

落进 P7 验收：以「金额零错误 + 日期与发票号 99% + 未标黄错误 ≤1%」为通过线；首月用 100 张真实凭证做基线，**(待补充：基线实测值)**。

### 7.2 A4 打印版式（单面）

版面基准沿用现有 `pdf.rs`：页边距 10mm、页眉 16mm、页脚 8mm，可用区 **190 × 253mm**。

**第 1 页起：汇总表**（列宽合计 190mm）

| 列 | 宽 | 说明 |
|---|---|---|
| 序号 | 10 | 与附件页顺序一致 |
| 日期 | 20 | `2026-11-06` |
| 凭证号 | 26 | `20261106-002` |
| 摘要 | 56 | 单行超长截断，全名见附录页 |
| 对方 | 28 | |
| 金额 | 26 | 右对齐，千分位 |
| 附件数 | 12 | 1 / 2 / PDF |
| 分类 | 12 | 应收/应付/收/付（可省） |

行高 8mm → **每页约 26 行**；首页留 12mm 标题 + 10mm 合计行；超出续页，页脚 `第 n / N 页`。

**其后：附件页**（按汇总表序号顺序）

| 版式 | 单格尺寸 | 每页 | 适用 |
|---|---|---|---|
| 竖版 3×3 | 61 × 82mm | **9 张** | 微信/支付宝截图（现有最多） |
| 横版 2×2 | 93 × 125mm | 4 张 | 发票、扫描件、单据横版 |
| PDF 缩略图 | 同横版 | 4 张 | 见 §7.3 |

每格：图片等比缩放居中（不裁剪），下方 caption 一行 10pt（`附件名` 或 `凭证号-序号`）；caption 只显示一行，超长截断，全名在附录清单页给出。**368 张凭证按 9 张/页约 41 页附件页；按 4 张/页约 92 页。**

**装订**：单面输出 → 封面（可选）→ 汇总表 → 附件页 → 附录清单（附件全名 / 关系说明）→ 页码连续编号；左侧两孔装订，奇数页背面留白但不插入空白页，避免页数翻倍与错页。

### 7.3 PDF 附件缩略图：当前不可直接实现

现有 `export.rs:373 daily_images_of` 只收 `a.is_image()` 的附件 —— **PDF 附件被排除在图片页之外**；`Cargo.toml` 只有 `printpdf`/`lopdf`/`image`，**没有 PDF 栅格化能力**（lopdf 只解析不渲染）。三选一，需拍板：

| 方案 | 做法 | 代价 | 风险 |
|---|---|---|---|
| A（推荐） | 引入 pdfium（`pdfium-render` + 预编译 dylib） | 1 人日 + 二进制分发 4–6MB | 需 macOS/CI 双平台二进制，签名与公证回归 |
| B | 调系统 `pdftoppm`（Poppler）或 `qlmanage` | 0.3 人日 | 依赖用户机器上有 Poppler；`qlmanage` 无头运行不稳定 |
| C | 不做缩略图：PDF 附件在汇总表标「PDF」并在附录页列出文件名 + 页数 | 0.1 人日 | 纸质备份里看不到 PDF 内容（对"可读性"是硬伤） |

### 7.4 KIS 迷你版 14.0 无导入：对原设计的影响

- 「借贷不等禁止导出」**保留**，但对象改为"允许打印/复制"而不是"允许导出 CSV"。
- 交付物从「KIS 导入文件」改为「**抄单纸**」：按科目+日期排序的分录清单（现有 `table.rs` 抄单纸 xlsx 已具备），屏幕可读 + 可打印。
- 汇总凭证页的验收改为：借贷相等、字号 `记-NNN` 连续、每张凭证 2 行（借/贷）可核、日期 ISO。
- P7 措辞与验收相应调整（见 §6 P7 行）。

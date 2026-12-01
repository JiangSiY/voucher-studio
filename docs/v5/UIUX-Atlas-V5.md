# Atlas V5 · 凭证中心 UI/UX 方案（对齐 V5 重构）

> 版本：v1（2026-11-30）  
> 依据：`V5 开发计划（终稿）`（会话 `Voucher Studio 数据重构`）  
> 定位：本文是 **v5 的 UI/UX 唯一方案**，取代 `design-demo/设计重塑方案.md` 中与 V5 冲突的旧模型部分。  
> 原型：`prototype.html`（独立入口，不接旧路由、不进入正式构建）  
> 审计：`docs/v5/UIUX-Atlas-V5-审计.md`

---

## 0. 一句话结论

**v5 的界面不是“把旧凭证页换个皮”，而是把产品心智改成：**

> 单据是事实，流水是现金，核销是连接，往来/项目是维度，电表/电费是辅助，会计是投影。

因此 UI 只保留 **8 个页面**，全部围绕 `documents` 中心表重建；旧 `vouchers / voucher_ext / WPS 同步 / CSV 对账 / 重复项 / 增强图片` 在界面与路由中**不再出现**。

---

## 1. V5 对 UI/UX 的硬约束

| # | V5 约束 | 对 UI/UX 的影响 |
|---|---|---|
| 1 | Greenfield，不兼容旧库 / 旧 API / 旧路由 | **不做旧路由重定向、不做别名、不做双写**；旧页面不保留 |
| 2 | 单据 `documents` 是唯一中心表 | 「凭证」一级导航改为「单据」；详情、附件、归档、作废、冲销都围绕单据 |
| 3 | 四个分类轴：`doc_kind / direction / biz_type / dest` | 筛选器、表格列、详情分组必须四轴并存，不能互相替代 |
| 4 | 单据状态只有 `draft / reviewed / archived / voided` | 不再有「已导出」状态；导出是批次动作，不是单据状态 |
| 5 | 结算状态由 `settlements` 派生 | 「已结清 / 多收待处理 / 待抹零 / 未结清」只读，不落可编辑列 |
| 6 | 总账关系走 `journal_links` | 单据不再有 `gl_voucher_no / gl_batch / gl_voucher_date`；只显示派生的「已记账 / 凭证号」 |
| 7 | 主数据单源：`party_roles` / `project_parties` / `external_refs` | 往来角色、项目客户/施工队/业务员不在 `parties` / `projects` 表里重复存 |
| 8 | 会计单源：`gl_opening_balances` + `gl_entries` | 期初、分录、试算平衡只认一个来源；不再有 `gl_balances` 双轨 |
| 9 | 不再做 WPS 双向同步、旧台账 CSV 对账、重复项、增强图片 | UI 不提供这些页面；WPS 只保留一次性导入/导出 |
| 10 | 8 个页面：工作台、单据、流水/核销、往来、项目、电表、会计、设置 | 一级导航与路由必须覆盖这 8 页；导入/导出作为全局弹层 |
| 11 | API 契约：camelCase、金额分、日期 ISO、`{items,total,page,pageSize}` | 前端类型与列表状态必须按契约建模，不能在页面里自造口径 |
| 12 | P1 必须先冻结 OpenAPI + fixtures + mock | UI 不能等后端；原型与页面先用 fixtures，再接真实 API |

---

## 2. 产品心智模型

### 2.1 一条主线

```text
主数据（往来 / 项目 / 电表）
        ↓
单据（documents：应收 / 应付 / 仓库 / 费用 / 电费 / 合同 / 发票 / 收据…）
        ↓ 附件 / OCR / 归档
资金流水（payments）──核销（settlements）──> 单据结算状态
        ↓
记账凭证（accounting_vouchers）──分录（gl_entries）──> 试算平衡
```

### 2.2 四个状态，不要混成一个

| 状态 | 来源 | UI 展示 |
|---|---|---|
| 单据状态 | `documents.status` | 草稿 / 已复核 / 已归档 / 已作废 |
| 结算状态 | `v_document_status` 派生 | 未结清 / 已结清 / 多收待处理 / 待抹零 |
| 记账状态 | `journal_links` 派生 | 未记账 / 已记账（附凭证号） |
| 期间状态 | `gl_periods.status` | 开放 / 已关账 |

> 旧版把「草稿/已复核/已导出/已归档」和「入账」混在一列，是本次必须修掉的语义错误。

### 2.3 移动端边界

v5 是桌面优先的财务工具，移动端只做「看 + 复核 + 补附件」：

- 工作台：队列与 KPI。
- 单据：列表 + 详情 + 复核/归档（只读字段为主）。
- 流水：列表 + 未核销池（核销台在移动端只读，避免误分配）。
- 会计：只读试算平衡与凭证列表。
- 移动端不做：核销台分配、凭证编辑器、导入、期间关账。
- 触控区 ≥ 44px；表格在窄屏变卡片；详情变全屏 sheet。

### 2.4 可访问性与键盘

- 正文 15px 起，辅助 13px 起；金额、编号不截断；表格行高 ≥ 44。
- 对比度：正文 ≥ 7:1，按钮文字 ≥ 4.5:1；状态不能只靠颜色。
- 焦点环 2px 实色 + 5px 柔和外环；抽屉关闭后焦点归还触发行。
- 键盘：`⌘K` 搜索、`⌘↵` 保存并下一条、`J/K` 上下条、`Esc` 关闭、`?` 帮助。
- `prefers-reduced-motion` / `prefers-contrast` 两档回退；动效 120/180/240ms。

### 2.5 设计原则

1. **单据优先**：打开系统先看「哪些单据要复核、哪些流水没核销、哪些期间没关」。
2. **派生只读**：结算、记账、余额、毛利、回本率全部由后端算；UI 只展示，不二次计算。
3. **单层深度**：全字段表格 + 按需右侧详情抽屉；默认不常驻。
4. **一屏完成核销**：流水在左、候选单据在右，金额、未核销、超额校验同屏。
5. **会计可核对**：试算平衡必须能一眼看出「期初 + 本期 = 期末」，并下钻到分录。
6. **不造第二套口径**：页面里出现的每个数字都能指向一个 API 字段或视图。

---

## 3. 信息架构与路由

### 3.1 一级导航（5 个空间 + 设置）

```text
工作台
单据
资金
  ├─ 资金流水
  ├─ 核销台
  └─ 未核销池
资料
  ├─ 往来
  ├─ 项目
  └─ 电表
会计
  ├─ 试算平衡
  ├─ 记账凭证
  ├─ 科目表
  └─ 期间
──────────
设置
导入 / 导出（全局弹层，不占一级导航）
```

> 8 个页面全部存在：工作台、单据、资金、往来、项目、电表、会计、设置。  
> 资金/资料/会计内部的二级视图用 tab/query 表达，不新开一级页面。

### 3.2 路由（v5 新路由，不保留旧路由）

| 页面 | 路由 | 说明 |
|---|---|---|
| 工作台 | `/workbench` | 首页 |
| 单据 | `/documents` | 列表；`?detail=DOC-2026-0001` 打开详情抽屉 |
| 资金 | `/funds?tab=payments|settle|unallocated` | 流水 / 核销台 / 未核销池 |
| 往来 | `/parties` | `?detail=PTY-01-001` |
| 项目 | `/projects` | `?detail=PRJ-GY-2026-001` |
| 电表 | `/meters` | `?detail=MTR-001` |
| 会计 | `/accounting?tab=trial|journals|accounts|periods` | 试算平衡 / 记账凭证 / 科目 / 期间 |
| 设置 | `/settings?tab=auth|backup|ocr|export|system` | 认证 / 备份 / OCR / 导出默认 / 系统信息 |
| 登录 | `/login` | 首启 `/setup` |

**明确删除**：`/data`、`/vouchers`、`/reconcile`、`/accounting-views`、`/master-data`、`/meters` 旧语义、`/print`、`/exports`、`/duplicates`、`/restore` 以及所有重定向。

### 3.3 全局动作

| 动作 | 位置 | 形态 |
|---|---|---|
| 新建单据 | 单据页 / 工作台 | 右侧表单抽屉或整页新建 |
| 记一笔流水 | 资金页 / 工作台 | 右侧表单抽屉 |
| 导入 | 顶栏「导入」 | 导入中心弹层：主数据 / 期初余额 / 一次性单据 |
| 导出 | 单据 / 资金 / 会计 / 顶栏 | 导出中心弹层：WPS / PDF / Excel + 批次历史 |
| 全局搜索 | 顶栏 `⌘K` | 单据号 / 流水号 / 往来 / 项目 / 科目 |
| 任务中心 | 顶栏 | OCR / 导入 / 导出 / 备份进度 |

---

## 4. 页面规格

### 4.1 工作台 `/workbench`

**目标**：30 秒内知道今天先处理什么。

- 顶栏：问候 + 期间 + 最后同步；右侧「记一笔流水」「新建单据」。
- 「今日焦点」四队列（可点）：
  - 待复核单据：`documents.status=draft`
  - 未核销流水：`payments.unallocated_cents > 0`
  - 未记账单据：`journal_links` 为空且 `status=reviewed/archived`
  - 期间待关账：`gl_periods.status=open` 且已到期末
- KPI：应收未收、应付未付、本月现金流入、本月现金流出。
- 两个小图：
  - 现金流入/流出（近 6 个月）
  - 项目毛利 Top 5
- 「最近单据」：doc_no、日期、对方/项目、金额、状态、结算状态。
- 「最近流水」：payment_no、日期、方向、金额、未核销。
- 不设「新建/导入」以外的业务动作；所有卡片可下钻。

**数据**：`GET /api/views/document-status`、`/unit-arap`、`/cash-flow`、`/project-pl`、`/documents`、`/payments`、`/periods`。

### 4.2 单据 `/documents`

**目标**：所有单据/凭证页都在这里；全字段、可筛选、可行内编辑、按需详情。

- 页面头：单据总数、本月新增、最后同步；导入 / 导出 / 新建单据。
- 阶段 tabs：全部 / 草稿 / 已复核 / 已归档 / 已作废（**没有「已导出」**）。
- 筛选：期间、doc_kind、direction、biz_type、dest、结算状态、记账状态、往来、项目、关键字。
- 全字段表格（默认 30 列，横向滚动，编号列冻结）：
  - 核心：doc_no、doc_date、period、doc_kind、direction、biz_type、dest、party_name、project_name、summary、material_name、quantity、unit、amount、adj、net。
  - 状态：settlement_status、status、gl_status、journal_no（派生）。
  - 票据/归档：ticket_type、invoice_no、archive_name、page_count、attachment_count。
  - 来源：source、import_batch_no、created_at/updated_at。
- 列宽可拖拽；列显隐；行内编辑仅对存储字段开放；派生字段只读并带「计算」标识。
- 行点击 → 右侧记录详情抽屉（默认不常驻，关闭恢复全宽）；`?detail=` 可深链。
- 抽屉分组：
  - 业务：doc_no、doc_date、period、doc_kind、direction、biz_type、dest、party、project、summary、material、quantity、unit、note。
  - 金额/结算：amount、adj、adj_reason、net（派生）、settled（派生）、unsettled（派生）、settlement_status（派生）。
  - 票据/归档：ticket_type、invoice_no、invoice_date、archive_name（只读 + 重算）、named_at、page_count。
  - 附件/OCR：附件列表、OCR 状态/置信度、主图。
  - 来源/审计：source、import_batch_no、created_at/updated_at、external_refs（只读）、journal_links（只读）、操作记录（audit_events 时间线）。
- 动作：保存、复核、归档、作废、冲销、重算归档名、查看记账凭证。
- 状态动作只走 API：`/archive`、`/void`、`/reversal`；不做本地状态猜测。
- 空/错/冲突：期间已锁、归档名重复、附件缺失、并发更新（`conflict`）均给可操作提示。

### 4.3 资金 `/funds`

三个 tab：

#### 资金流水

- 列：payment_no、pay_date、period、direction（收/付）、account、party_name、project_name、amount、settled、unallocated、allocation_status、archive_status、note。
- 行内编辑：日期、账户、金额、对方、项目、备注；核销金额只读。
- 行点击 → 流水详情抽屉：流水字段 + 核销明细（settlement_no、doc_no、金额、期间）+ 「去核销」。
- 动作：作废流水（`/void`）、导出。

#### 核销台

- 左侧：选中流水（金额、已核销、未核销、对方/项目）。
- 右侧：候选单据（同一往来/项目优先；显示 doc_no、日期、净额、未结、结算状态）。
- 每行输入本次核销金额；底部合计 + 剩余未核销；**超过未核销金额时禁止提交**。
- 「自动分配」：按未结金额从早到晚填入，不超额。
- 「创建核销」：`POST /api/settlements`，成功后刷新流水/单据/视图；失败显示 `over_allocated` / `period_locked`。
- 「反核销」：`DELETE /api/settlements/{no}`，写 `voided_at` + 审计事件，不物理删除。

#### 未核销池

- 列：payment_no、日期、方向、对方、项目、金额、未核销、账龄。
- 一键「去核销」带入核销台。
- 目的：让「钱到了但没挂单据」一眼可见。

### 4.4 往来 `/parties`

- 列：party_no、code、name、category、roles、tax_no、contact、phone、应收、已收、未收、应付、已付、未付、净额、状态。
- 筛选：类别、角色、状态、关键字；「只看有余额」。
- 行点击 → 详情抽屉：
  - 基础资料（税号、地址、联系人、银行、备注）。
  - 角色（只读 `party_roles`，多选编辑走 `/api/parties/{no}`）。
  - 应收应付卡片 + 明细时间线（单据/流水/核销）。
  - 关联项目、外部映射（只读 `external_refs`）。
- 不做 `roles` JSON 的本地编辑；不展示旧金蝶码作为主字段。

### 4.5 项目 `/projects`

- 列：project_no、code、name、type、customer（派生自 `project_parties`）、capacity、contract_amount、收入、成本、毛利、毛利率、投资额、回本率、状态。
- 筛选：类型、年份、客户、状态、关键字。
- 行点击 → 详情抽屉：
  - 基础资料、规格明细（`project_specs`）。
  - 项目角色（客户/施工队/业务员，只读 `project_parties`）。
  - 利润、投资回收、现金流三个只读视图。
  - 关联单据/流水。
- `customer_no` 不再作为可编辑主字段；客户从 `project_parties` 派生。

### 4.6 电表 `/meters`

- 列：meter_no、project、price、ratio、最近期间、本期电量、本期电费、分成、与电费单差异、状态。
- 行点击 → 详情抽屉：
  - 电表档案；读数列表（期间、起止、倍率快照、电价快照、分成）。
  - 电量/电费/分成由 `v_meter_billing` 派生；与电费单据金额差异高亮。
- 动作：登记电表、录入读数、停用；不做本地计算。

### 4.7 会计 `/accounting`

四个 tab：

#### 试算平衡

- 列：科目编码、科目名称、期初借、期初贷、本期借、本期贷、期末借、期末贷。
- 顶部：期间选择 + 「期初 + 本期 = 期末」校验 + 借贷合计。
- 只认 `gl_opening_balances + gl_entries` 一个来源；不接受 `gl_balances` 双轨。
- 点科目 → 分录下钻。

#### 记账凭证

- 列：journal_no、voucher_date、period、summary、status、借方合计、贷方合计、来源单据/流水数。
- 行点击 → 凭证详情抽屉：表头 + 分录行（科目、辅助、借、贷、摘要）+ 关联单据/流水（`journal_links`）。
- 新建/编辑凭证：借贷必须平衡；不平衡禁止保存；期间关账后只读。
- 状态以 API 枚举为准；UI 至少展示草稿/已记账/已作废。

#### 科目表

- 树形/缩进列表：科目编码、名称、类型、级次、父级、辅助核算类型、状态。
- 只读为主；新增/停用走设置或权限控制。

#### 期间

- 列：期间、开始、结束、状态、凭证张数、借方合计、贷方合计、勾稽结果。
- 关账动作：`POST /api/periods/{period}/close`；关账前检查未记账单据/未核销流水/借贷平衡，失败逐条说明。
- 关账后所有写操作返回 `period_locked`，UI 显示只读横幅。

### 4.8 设置 `/settings`

- 认证：首启设置密码、登录、退出、会话。
- 备份与恢复：备份状态、最近副本、手动备份、恢复预演、恢复记录；`voucher.db + attachments + cache.db` 一致性说明。
- OCR：Key 状态（不回显）、引擎、最近识别。
- 导出默认：WPS 列序、PDF 模板、Excel 默认期间。
- 系统信息：版本、数据库、缓存库、附件目录、健康检查。
- 导入/导出中心：作为顶栏弹层，也可从设置进入；不新增一级页面。

---

## 5. 单据页详细规格（最高频）

### 5.1 列与编辑规则

| 列组 | 列 | 可编辑 | 说明 |
|---|---|---|---|
| 标识 | doc_no | 否 | 可读主键，服务端生成 |
| 日期 | doc_date / period | 是 / 否 | period 由服务端按日期派生并落列 |
| 四轴 | doc_kind / direction / biz_type / dest | 是 | 来自 `/api/meta` 字典 |
| 维度 | party / project | 是 | 实体选择器，显示名称，存 no |
| 内容 | summary / material_name / quantity / unit | 是 | 数量金额式字段 |
| 金额 | amount / adj / adj_reason | 是 | 分转元显示；净额只读 |
| 结算 | settled / unsettled / settlement_status | 否 | 视图派生 |
| 状态 | status | 动作 | 复核/归档/作废，不做自由下拉 |
| 记账 | gl_status / journal_no | 否 | `journal_links` 派生 |
| 票据 | ticket_type / invoice_no / invoice_date | 是 | 发票信息 |
| 归档 | archive_name / named_at / page_count | 否 / 重算 | 归档名是物化快照 |
| 附件 | attachment_count / ocr_status | 否 | 附件/OCR 汇总 |
| 来源 | source / import_batch_no / created_at / updated_at | 否 | 审计 |

### 5.2 行内编辑

- 单击存储字段进入编辑；`Enter` 保存、`Esc` 取消；失焦保存。
- 新建/编辑单据时四轴联动：先选 `doc_kind`，再按它限制 `direction / biz_type / dest` 的合法组合；非法组合禁用并给理由；后端仍做最终校验。
- 四轴与实体字段用下拉/选择器，不允许自由文本。
- 金额输入以元显示、分存储；非法金额/负数规则由后端校验。
- 派生字段点击不进入编辑，打开详情或显示「由核销/记账派生」说明。
- 保存失败在单元格/抽屉内联报错，不用 toast 顶掉上下文。

### 5.3 抽屉

- 默认收起；点行 / `?detail=` 打开；关闭恢复全宽。
- 顶部：doc_no、状态、上一张/下一张、关闭。
- 底部：保存 / 复核 / 归档 / 作废 / 冲销 / 查看凭证。
- `⌘↵`：保存并下一条；`J/K`：上一张/下一张；`Esc`：关闭。
- 变更未保存离开时二次确认；期间锁定/归档后只读。

### 5.4 状态动作

```text
draft ──复核──> reviewed ──归档──> archived
  │                 │
  └────作废─────────┴──> voided

冲销：新建一张 reversal_of 指向原单的单据（不修改原单状态）
```

- 「归档」要求附件、归档名、期间开放；失败逐条说明。
- 「作废」要求未记账、未核销；否则提示先反核销/反记账。
- 「冲销」生成新单据，原单保持 archived/voided 语义。

---

## 6. 资金/核销页详细规格

### 6.1 核销台布局

```text
┌ 流水选择 ───────────────┬ 候选单据 ─────────────────────────────┐
│ PAY-2026-0001           │ DOC-2026-0001  净额 12,800  未结 5,000 │
│ 收 / 银行转账            │ [本次核销 5,000]                        │
│ 金额 12,800             │ DOC-2026-0007  净额 3,500   未结 3,500 │
│ 已核销 7,800            │ [本次核销 3,500]                        │
│ 未核销 5,000            │ ...                                     │
├─────────────────────────┴────────────────────────────────────────┤
│ 本次合计 8,500 · 剩余 4,300 · [自动分配] [创建核销]              │
└──────────────────────────────────────────────────────────────────┘
```

- 候选排序：同往来 > 同项目 > 日期早 > 未结金额大。
- 不允许超过单据未结金额或流水未核销金额；提交前后端双重校验。
- 支持同一对单据/流水多次部分核销（`settlement_seq`）。
- 成功后：流水 `unallocated` 减少；单据 `settled/unsettled/status` 重算；审计事件写入。
- 失败：`over_allocated`、`period_locked`、`document_voided`、`payment_voided`，逐条说明。

### 6.2 未核销池

- 按账龄排序；显示「钱已到、单未挂」的流水。
- 一键带入核销台，自动选中同往来/同项目候选。

---

## 7. 会计页详细规格

### 7.1 试算平衡

- 期间选择（默认当前开放期间）。
- 表头固定；科目树展开/收起；辅助核算下钻。
- 顶部断言：`期初 + 本期 = 期末`；借贷合计差为 0；不平显示红色横幅 + 差额。
- 导出 Excel/PDF；只导出当前期间与口径。

### 7.2 记账凭证

- 列表 + 详情抽屉；分录行支持增删改；借贷实时合计。
- 不平衡禁止保存；科目必须存在且未停用；辅助核算按科目要求必填。
- 关联单据/流水只读；一张凭证可关联多张单据（`journal_links`）。
- 期间关账后只读；反记账/作废留审计。

### 7.3 期间关账

- 关账检查：未复核单据、未核销流水、未记账单据、试算不平衡。
- 关账后写操作 `period_locked`；UI 全局只读提示。
- 反关账（如 API 支持）必须二次确认并留审计。

---

## 8. 视觉与设计系统

Atlas 视觉方向保留（已确认的形态）：

- 深墨侧栏 `#0B0F19` + 冷白画布 `#F4F5F7` + 钴蓝 `#2E5BFF`。
- 正文 15px 起，数字等宽；表格行高 44；触控 44px。
- 状态色：草稿灰、已复核蓝、已归档紫、已作废红；结算状态用琥珀/绿；记账状态用绿/灰。
- 派生字段：值旁加一个极小的「计算」图标或浅色 `ƒ`，tooltip 说明来源。
- 抽屉：480px，覆盖式，默认收起；关闭恢复全宽。
- 核销台：左右分栏，底部合计条；超额行红色。
- 会计：表格密度略高；试算平衡合计行加粗；不平横幅红色。

组件（v5 新建）：

```text
AppShell / SidebarNav / CommandBar / GlobalSearch
PageHeader / FilterBar / DataTable / ColumnSettings / InlineCellEditor
RecordDrawer / StatusBadge / DerivedValue / MoneyText / PeriodPicker
EntityPicker / AttachmentField / OcrBadge
SettlementDesk / AllocationPanel / UnallocatedPool
JournalEditor / TrialBalanceTable / PeriodClosePanel
ImportCenter / ExportCenter / SettingsLayout
Toast / ConfirmDialog / EmptyState / ErrorState / Skeleton
```

不新建：旧 `DataPage`、`ReconcilePage`、`AccountingPage`、`AccountingViewsPage`、`MeterPage`、`MasterDataPage`、`DuplicateReviewPage`、`CropDialog`、`LedgerFieldsPanel`。

---

## 9. 数据/API 映射

| 页面 | 主要 API | 关键字段/视图 |
|---|---|---|
| 工作台 | `/api/views/*`、`/api/documents`、`/api/payments`、`/api/periods` | 队列计数、ARAP、现金流、项目毛利 |
| 单据 | `/api/documents`、`/api/documents/{no}`、`/api/documents/{no}/archive|void|reversal`、`/api/documents/{no}/attachments` | `documents` + `v_document_status` + `journal_links` |
| 资金 | `/api/payments`、`/api/settlements`、`/api/payments/{no}/allocations` | `payments` + `settlements` + 派生 allocation |
| 往来 | `/api/parties`、`/api/parties/{no}/arap` | `parties` + `party_roles` + `v_unit_arap` |
| 项目 | `/api/projects`、`/api/projects/{no}/pl|investment|cash-flow` | `projects` + `project_parties` + 视图 |
| 电表 | `/api/meters`、`/api/meters/{no}/readings`、`/api/views/meter-billing` | `meters` + `meter_readings` + 视图 |
| 会计 | `/api/accounts`、`/api/periods`、`/api/journals`、`/api/journals/{no}`、`/api/opening-balances`、`/api/trial-balance`、`/api/account-mappings` | 会计 7 表 |
| 设置 | `/api/auth/*`、`/api/backup`、`/api/restore`、`/api/settings` | 认证/备份/OCR/导出 |
| 导入 | `/api/imports/master|opening-balances|documents`、`/api/imports/{batch}` | 批次 + 错误行 |
| 导出 | `/api/exports/wps|pdf|excel`、`/api/exports` | 批次 + 明细 |

**字典**：`GET /api/meta` 返回 `doc_kind / direction / biz_type / dest / status / settlement_status / roles / categories / units / accounts`。UI 不硬编码业务枚举。

**页面状态**：每个列表/详情必须实现 `loading / empty / error / permission / conflict`；冲突码至少 `period_locked / over_allocated / unbalanced / duplicate_number / stale_archive_name`。

---

## 10. 落地映射（v5 新代码）

| 层 | 计划 |
|---|---|
| 表格 | 服务端分页 + 前端虚拟滚动；10,000 单据目标 < 300ms |
| 壳层 | `src/layouts/AppShell.vue` + `SidebarNav.vue` + `CommandBar.vue` |
| 路由 | `/workbench`、`/documents`、`/funds`、`/parties`、`/projects`、`/meters`、`/accounting`、`/settings`；无旧路由 |
| 单据 | `pages/documents/DocumentsPage.vue` + `DocumentTable.vue` + `DocumentDrawer.vue` + `InlineCellEditor.vue` |
| 资金 | `pages/funds/FundsPage.vue` + `PaymentsTable.vue` + `SettlementDesk.vue` + `UnallocatedPool.vue` |
| 主数据 | `pages/parties`、`pages/projects`、`pages/meters` + 通用 `EntityDrawer` |
| 会计 | `pages/accounting` + `TrialBalanceTable.vue` + `JournalEditor.vue` + `PeriodClosePanel.vue` |
| 导入/导出 | `components/imports/ImportCenter.vue`、`components/exports/ExportCenter.vue` |
| API | `src/api/types.ts`（OpenAPI 生成或手写对齐）、`src/api/client.ts` |
| Mock | `docs/v5/fixtures/*.json` + `src/api/mock.ts`（P1 联调前） |
| 测试 | 页面契约 + 核销/试算平衡/期间锁 E2E；不保留旧页面测试 |

**阶段**：P1 先冻结 OpenAPI + fixtures + mock；P2–P5 后端；P7 前端 8 页联调；P8 删旧代码/门禁。

---

## 11. 验收

| 指标 | 目标 |
|---|---|
| 单据列表 10,000 行 | < 300ms |
| 单据详情 | < 200ms |
| 核销台候选 | < 200ms |
| 试算平衡 | < 800ms |
| 视觉回归 | 8 页 × 桌面/移动基线 |
| a11y | 0 严重项；键盘可达 |
| 契约 | 每个页面字段/动作都有 API 来源 |

**E2E**：

1. 新建单据 → 附件 → 复核 → 归档。
2. 记流水 → 核销台部分核销 → 反核销 → 余额恢复。
3. 期初 + 分录 → 试算平衡 → 关账 → 写操作被拒绝。
4. 导入 369 行余额 → 试算平衡与原始 Excel 一致。
5. 单据作废/冲销 → 原单与关联视图正确。

---

## 12. 原型范围

本轮原型覆盖 P1 契约关键路径：

- 工作台
- 单据（全字段表 + 行内编辑 + 按需抽屉 + 状态动作）
- 资金（流水 + 核销台 + 未核销池）
- 会计（试算平衡 + 记账凭证列表 + 期间）
- 往来 / 项目 / 电表（列表 + 详情骨架）
- 设置 / 导入 / 导出（骨架）

不覆盖：真实 OCR、真实导出文件、真实登录、复杂凭证编辑器全部交互、移动端全流程。  
原型使用 fixtures；所有按钮在没有真实 API 时给明确提示，不假装成功。

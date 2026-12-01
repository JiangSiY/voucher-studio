# V5 API 契约（P1 冻结）

> 基础地址：`http://127.0.0.1:8788`  
> 编码：JSON camelCase；金额整数分；日期 `YYYY-MM-DD`；时间 `YYYY-MM-DD HH:mm:ss`  
> 认证：Cookie `vs_session`；`/api/health`、`/api/auth/status` 免登录  
> 列表：`{ items, total, page, pageSize }`  
> 错误：`{ code, message }`

## 1. 健康与认证

### `GET /api/health`

```json
{ "ok": true, "version": "5.0.0-p1", "schemaVersion": 5, "tables": 31, "views": 7 }
```

### `GET /api/auth/status`

```json
{ "needsSetup": false, "authenticated": true, "authRequired": true }
```

### `POST /api/auth/setup`

```json
{ "password": "至少8位" }
```

仅首次可用；成功返回 `Set-Cookie: vs_session=...`。

### `POST /api/auth/login`

```json
{ "password": "..." }
```

- 连续 5 次失败锁定 5 分钟（`config.auth_locked_until`），锁定期间返回 409；成功登录清零。
- PBKDF2 600k；旧迭代次数的哈希在成功登录后自动重哈希。

### `POST /api/auth/password`

```json
{ "current": "...", "next": "..." }
```

- 新密码至少 8 位；成功后清除所有会话，需要重新登录。
- 设置页「认证与会话」提供入口。

### `POST /api/auth/logout`

清除会话。

## 2. 字典与启动聚合

### `GET /api/meta`

返回：

```json
{
  "docKinds": [{ "value": "invoice", "label": "发票" }],
  "directions": [{ "value": "receivable", "label": "应收" }],
  "dests": [{ "value": "company", "label": "公司费用" }],
  "bizTypes": ["工商业安装款", "..."],
  "docStatuses": [{ "value": "draft", "label": "草稿" }],
  "settlementStatuses": ["未结清", "已结清", "多收待处理", "待抹零"],
  "paymentDirections": [{ "value": "in", "label": "收" }],
  "roles": ["客户", "..."],
  "categories": ["工商业客户-企业", "..."],
  "units": ["件", "..."],
  "accounts": [{ "value": "1001", "label": "1001 库存现金" }]
}
```

### `GET /api/bootstrap?period=2026-10`

P1 首屏聚合（BFF）：`meta` + `documents`（首屏最多 200 条，附 `documentTotal` 总数）+ `payments` + `settlements` + `parties` + `projects` + `meters` + `journals` + `trialBalance` + `periods`。

> P7 可拆成多个资源请求；P1 用它减少首屏往返。

## 3. 单据

### `GET /api/documents`

查询参数：

| 参数 | 说明 |
|---|---|
| `q` | 单据号 / 摘要 / 往来名 / 项目名 / 发票号 |
| `status` | `draft/reviewed/archived/voided` |
| `period` | `YYYY-MM` |
| `docKind` | `invoice/contract/receipt/statement/note/split/other` |
| `direction` | `receivable/payable/stock/none` |
| `bizType` | 21 类 |
| `dest` | `out/in/company` |
| `partyNo` / `projectNo` | 实体过滤 |
| `page` / `pageSize` | 默认 1 / 50，最大 200 |

### `POST /api/documents`

```json
{
  "docDate": "2026-10-31",
  "docKind": "invoice",
  "direction": "payable",
  "bizType": "办公",
  "dest": "company",
  "partyNo": "PTY-05-005",
  "projectNo": "",
  "amountCents": 48700,
  "adjCents": 0,
  "summary": "办公用品采购",
  "materialName": "A4 纸",
  "quantity": 7,
  "unit": "件",
  "ticketType": "普票",
  "invoiceNo": "INV-...",
  "note": ""
}
```

`docNo` 服务端生成：`DOC-{year}-{0001}`。

### `GET /api/documents/{docNo}`

返回 `DocumentRow`（见 §7）。

### `PATCH /api/documents/{docNo}`

字段同 POST，均可选；只允许 `draft/reviewed` 且期间未关账。

### 状态动作

```text
POST /api/documents/{docNo}/review
POST /api/documents/{docNo}/archive
POST /api/documents/{docNo}/void
```

- `review`：`draft -> reviewed`
- `archive`：`reviewed -> archived`，要求附件数 > 0
- `void`：要求未核销、未记账；期间开放

冲突返回 `409`，`message` 以 `period_locked:` / `over_allocated:` 等开头。

## 4. 主数据

```text
GET /api/parties            GET /api/parties/{partyNo}
GET /api/projects           GET /api/projects/{projectNo}
GET /api/meters             GET /api/meters/{meterNo}
```

## 5. 资金与核销

### `GET /api/payments`

返回 `PaymentRow[]`（含 `allocatedCents` / `unallocatedCents` / `allocationStatus`）。

### `POST /api/payments`

```json
{
  "direction": "in",
  "payDate": "2026-10-31",
  "account": "银行转账",
  "amountCents": 1280000,
  "partyNo": "PTY-01-001",
  "projectNo": "PRJ-GY-2026-001",
  "note": ""
}
```

`amountCents` 必须 > 0；方向只由 `direction` 表达。

### `GET /api/settlements`

返回 `SettlementRow[]`。

### `POST /api/settlements`

```json
{
  "paymentNo": "PAY-2026-0001",
  "allocations": [
    { "documentNo": "DOC-2026-0002", "amountCents": 500000 }
  ],
  "note": ""
}
```

校验：

- 合计 > 0；
- 合计 ≤ 流水未核销；
- 每行 ≤ 单据未结；
- 单据/流水未作废；
- 期间开放。

失败返回 `409 over_allocated` / `period_locked`。

### `DELETE /api/settlements/{settlementNo}/{seq}`

反核销：写 `voided_at`，不物理删。

## 6. 会计（P1 只读）

```text
GET /api/accounting/trial-balance?period=2026-10
GET /api/accounting/journals?period=2026-10
GET /api/accounting/periods
```

试算平衡口径：`期初 + 本期 = 期末`，逐科目净额；借贷合计相等。

## 7. 关键 DTO

### DocumentRow

```ts
type DocumentRow = {
  id: number; docNo: string; docDate: string; period: string;
  docKind: string; direction: string; bizType: string; dest: string;
  partyNo: string; partyName: string; projectNo: string; projectName: string;
  amountCents: number; adjCents: number; adjReason: string;
  netCents: number; settledCents: number; unsettledCents: number;
  settlementStatus: "未结清" | "已结清" | "多收待处理" | "待抹零";
  summary: string; materialName: string; quantity: number; unit: string;
  ticketType: string; invoiceNo: string; invoiceDate: string;
  status: "draft" | "reviewed" | "archived" | "voided";
  bizDomain: string; archiveName: string; namedAt: string; pageCount: number;
  attachmentCount: number; ocrStatus: "pending" | "running" | "done" | "failed";
  glStatus: "未记账" | "已记账"; journalNo: string;
  source: "manual" | "ocr" | "import"; importBatchNo: string;
  note: string; createdAt: string; updatedAt: string;
};
```

### PaymentRow / SettlementRow

```ts
type PaymentRow = {
  id: number; paymentNo: string; direction: "in" | "out";
  payDate: string; period: string; account: string;
  amountCents: number; allocatedCents: number; unallocatedCents: number;
  allocationStatus: "未核销" | "部分核销" | "已核销";
  partyNo: string; partyName: string; projectNo: string; projectName: string;
  archiveStatus: string; note: string;
};

type SettlementRow = {
  settlementNo: string; seq: number; documentNo: string; paymentNo: string;
  amountCents: number; period: string; voidedAt: string;
};
```

## 8. 错误码

| HTTP | code | 场景 |
|---|---|---|
| 400 | `bad_request` | JSON/字段/枚举非法 |
| 401 | `unauthorized` | 未登录 |
| 404 | `not_found` | 资源不存在 |
| 409 | `conflict` | `period_locked` / `over_allocated` / 状态不允许 |
| 413 | `payload_too_large` | 请求体 > 2MB |
| 500 | `internal` | 数据库/IO |

---

## 9. P2–P6 新增端点

### 9.1 主数据 CRUD

```text
POST  /api/parties                 PATCH /api/parties/{partyNo}
POST  /api/projects                PATCH /api/projects/{projectNo}
POST  /api/meters                  PATCH /api/meters/{meterNo}
GET   /api/parties/{partyNo}/arap
GET   /api/projects/{projectNo}/pl
GET   /api/projects/{projectNo}/investment
GET   /api/projects/{projectNo}/cash-flow
GET   /api/meters/{meterNo}/readings
POST  /api/meters/{meterNo}/readings
```

请求体示例（创建往来）：

```json
{ "code": "99-001", "name": "测试往来", "category": "其他", "roles": ["客户"] }
```

项目：

```json
{ "code": "XM-2026-001", "name": "测试项目", "type": "项目公司", "year": 2026, "contractAmountCents": 100000 }
```

电表读数 `POST`：

```json
{ "period": "2026-11", "prevReading": 12400, "currReading": 13000, "shareRatio": 0.6 }
```

### 9.2 附件

```text
POST   /api/documents/{docNo}/attachments      raw body + x-file-name + content-type
GET    /api/documents/{docNo}/attachments
GET    /api/attachments/{attachmentNo}
GET    /api/attachments/{attachmentNo}/file
DELETE /api/attachments/{attachmentNo}
POST   /api/attachments/{attachmentNo}/primary
POST   /api/attachments/{attachmentNo}/ocr
```

- 上传走 raw bytes（不是 multipart），上限 20MB。
- 文件落 `data/attachments/{docNo}/`，记录 sha256、size、mime。
- OCR：配置 `CENTER_OCR_API_KEY` 后调用 OpenAI 兼容 vision（默认 DeepSeek `deepseek-flash`）；未配置返回 409 `ocr_not_configured`；`CENTER_OCR_STUB=1` 可演练状态流转。
- OCR 响应：`{ attachment, text, fields, confidence }`，并把 `ocr_text` / `ocr_fields_json` 写回附件。

### 9.3 流水/核销补充

```text
GET  /api/payments/{paymentNo}
GET  /api/payments/{paymentNo}/allocations
POST /api/payments/{paymentNo}/void
GET  /api/settlements/candidates?paymentNo=...
```

### 9.4 会计

```text
GET  /api/accounting/accounts
POST /api/accounting/accounts
GET  /api/accounting/journals?period=YYYY-MM
POST /api/accounting/journals
GET  /api/accounting/journals/{journalNo}
POST /api/accounting/journals/{journalNo}/post
POST /api/accounting/journals/{journalNo}/void
POST /api/accounting/opening-balances          { "rows": [...] }
POST /api/accounting/periods/{period}/close
POST /api/accounting/periods/{period}/reopen
```

凭证创建：

```json
{
  "voucherDate": "2026-10-31",
  "period": "2026-10",
  "summary": "凭证摘要",
  "lines": [
    { "accountCode": "1001", "debitCents": 1234, "creditCents": 0 },
    { "accountCode": "6001", "debitCents": 0, "creditCents": 1234 }
  ],
  "links": [{ "type": "document", "no": "DOC-2026-0001" }]
}
```

关账检查：试算平衡、无草稿凭证、无未核销流水、无草稿/已复核单据；失败返回 409。

### 9.5 OCR 设置

```text
GET   /api/settings/ocr
PATCH /api/settings/ocr   { "apiUrl": "...", "model": "...", "apiKey": "..." }
```

- `GET` 不回显 key，只返回 `configured` / `keySet` / `source` / `apiUrl` / `model` / `usage`。
- `usage`：`{ period, calls, inputTokens, outputTokens, estimatedCents, limitCents, state }`；`state` 为 `normal|warning|over`，**只告警不阻断**。
- `POST /api/settings/ocr/usage/reset` `{ "reason": "..." }`：重置本月计数并写审计。
- `POST /api/settings/ocr/limit` `{ "limitCents": 2000, "reason": "..." }`：仅本月临时提额并写审计。
- `PATCH` 中 `apiKey` 为空表示不修改；非空写入 Keychain（无 Keychain 时用 `CENTER_SECRETS_FILE` 的 0600 文件）。
- 环境变量 `CENTER_OCR_API_KEY` / `CENTER_OCR_API_URL` / `CENTER_OCR_MODEL` 优先于页面配置。

### 9.6 导入/导出/备份

```text
GET  /api/imports
POST /api/imports/master              { parties, projects, meters }
POST /api/imports/opening-balances    { rows: [...] }
POST /api/imports/documents           { rows: [...] }
GET  /api/imports/{batchNo}

GET  /api/exports/documents.csv
GET  /api/exports/payments.csv
GET  /api/exports/trial-balance.csv
GET  /api/exports/parties.csv
GET  /api/exports/projects.csv

GET  /api/backup
GET  /api/backup/status
GET  /api/backup/archives
POST /api/backup
POST /api/restore                     { "backup": "20261201-003846" }
POST /api/restore/archive             { "archive": "20261201-003846" }

GET   /api/settings/webdav
PATCH /api/settings/webdav            { "url": "...", "user": "...", "password": "..." }
POST  /api/settings/webdav/test
```

- 备份：`VACUUM INTO` DB + 复制 attachments + manifest + `.tar.gz`；不含 cache.db。
- `POST /api/backup` 先在 DB 锁内做快照，释放锁后再 tar / 外接盘 / WebDAV，避免阻塞页面。
- 保留策略：本地/外接盘最近 `CENTER_BACKUP_DAILY_DAYS`（默认 30）天每日全量，之后每月保留最新一份至 `CENTER_BACKUP_KEEP_DAYS`（默认 3650）；WebDAV 最近 `CENTER_WEBDAV_DAILY_DAYS`（默认 7）天每日，之后每月一份；上传后自动清理远端旧份。
- 真实附件约 130 MB/份时，WebDAV 10 年约 16 GB；每日 10 年不可行。
- 外接盘：`CENTER_BACKUP_EXTERNAL_DIR`；WebDAV：设置页配置或 `CENTER_WEBDAV_URL/USER`，密码取环境变量或 Keychain `webdav_password`，结果写入 `backup-status.json`。
- `GET /api/backup/archives` 列出 `.tar.gz`；`POST /api/restore/archive` 会先校验 tar 条目、`PRAGMA integrity_check` 和 schema，再暂存。
- `POST /api/settings/webdav/test` 用 PROPFIND 探测；密码不回显。
- 恢复：先暂存 `restore.pending`，重启 center-server 时落位；不热替换运行中的 DB。


## 10. 打印 / Excel

```text
GET /api/prints/monthly.pdf?period=YYYY-MM
GET /api/documents/{docNo}/print.pdf
GET /api/accounting/journals/{journalNo}/print.pdf

GET /api/exports/documents.xlsx?period=YYYY-MM
GET /api/exports/monthly.xlsx?period=YYYY-MM
```

- PDF 由本机 Chrome headless 渲染；可用 `CENTER_CHROME` 指定路径。
- 月度汇总是独立报表；单张单据/凭证各自一个 PDF，**不提供合并接口**。

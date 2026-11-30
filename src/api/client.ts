/**
 * 后端 API 封装：一条命令 = `POST /api/cmd/{cmd}`（服务端 `voucher_api::dispatch`，
 * 纯 Web，桌面壳已退役）。
 */
import { errMsg } from "./errors";

// 错误归一工具（结构化 ApiError{code,message} 解析）；独立纯模块便于 node 环境测试
export { asApiError, errMsg, type ApiErrorPayload } from "./errors";

/**
 * 统一 invoke 封装：`POST /api/cmd/{cmd}`。
 * 错误体统一是 `{ error: { code, message, fields? } }`，这里原样抛出对象，
 * 让 `asApiError` / `errMsg` 继续工作，调用方一行都不用改。
 */
async function invoke<T>(cmd: string, args?: Record<string, unknown>): Promise<T> {
  const resp = await fetch(`/api/cmd/${cmd}`, {
    method: "POST",
    headers: { "content-type": "application/json" },
    body: JSON.stringify(args ?? {}),
    credentials: "same-origin",
  }).catch((e: unknown) => {
    throw new Error(`连不上服务器：${errMsg(e)}`);
  });
  return readJson<T>(resp);
}

async function readJson<T>(resp: Response): Promise<T> {
  const text = await resp.text();
  let data: unknown = null;
  if (text) {
    try {
      data = JSON.parse(text);
    } catch {
      /* 非 JSON 响应（例如网关错误页）按纯文本处理 */
    }
  }
  const payload = data as { error?: { code?: string; message?: string; fields?: string[] } } | null;
  if (!resp.ok || payload?.error) {
    if (resp.status === 401) window.dispatchEvent(new CustomEvent("center:unauthorized"));
    const err = payload?.error;
    throw {
      code: err?.code ?? `http_${resp.status}`,
      message: err?.message ?? (text || resp.statusText),
      fields: err?.fields,
    };
  }
  return data as T;
}

/** 网页版可选文件类型（与 Rust 侧 SUPPORTED_EXTS 对齐） */
const IMAGE_ACCEPT = ".jpg,.jpeg,.png,.bmp,.webp,.pdf";

/**
 * 浏览器没有原生文件对话框 API：临时 input 触发选择，取消时靠 window focus 兜底
 * （`input` 只有 change 事件，用户点「取消」不会触发）。
 */
function pickFiles(accept: string, multiple = true): Promise<File[]> {
  return new Promise((resolve) => {
    const input = document.createElement("input");
    input.type = "file";
    input.accept = accept;
    input.multiple = multiple;
    let settled = false;
    let timer: number | null = null;

    const done = (files: File[]) => {
      if (settled) return;
      settled = true;
      if (timer !== null) window.clearTimeout(timer);
      window.removeEventListener("focus", onFocus);
      resolve(files);
    };
    const onFocus = () => {
      timer = window.setTimeout(() => {
        if (!input.files?.length) done([]);
      }, 500);
    };

    input.addEventListener("change", () => done(Array.from(input.files ?? [])));
    // 用户点「取消」不会触发 change：窗口重新聚焦后再等半秒，仍无选择就当作取消
    window.addEventListener("focus", onFocus, { once: true });
    input.click();
  });
}

async function uploadFiles(files: File[], fields: Record<string, string>): Promise<unknown> {
  const fd = new FormData();
  for (const [k, v] of Object.entries(fields)) fd.append(k, v);
  for (const f of files) fd.append("file", f, f.name);
  const resp = await fetch("/api/upload", {
    method: "POST",
    body: fd,
    credentials: "same-origin",
  }).catch((e: unknown) => {
    throw new Error(`上传失败：${errMsg(e)}`);
  });
  return readJson<unknown>(resp);
}

async function webPickAndImport(runOcr: boolean): Promise<ImportSummary | null> {
  const files = await pickFiles(IMAGE_ACCEPT);
  if (!files.length) return null;
  return (await uploadFiles(files, {
    mode: "import",
    runOcr: runOcr ? "true" : "false",
  })) as ImportSummary;
}

async function webPickAndAttachImage(
  voucherId: number,
  runOcr = true,
): Promise<ImportSummary | null> {
  const files = await pickFiles(IMAGE_ACCEPT, false);
  if (!files.length) return null;
  return (await uploadFiles(files, {
    mode: "attach",
    attachTo: String(voucherId),
    runOcr: runOcr ? "true" : "false",
  })) as ImportSummary;
}

async function webPickAndReplaceImage(voucherId: number): Promise<VoucherDetail | null> {
  const files = await pickFiles(IMAGE_ACCEPT, false);
  if (!files.length) return null;
  return (await uploadFiles(files, {
    mode: "replace",
    attachTo: String(voucherId),
  })) as VoucherDetail;
}

/**
 * 网页版拖放导入：浏览器拿到的是 `File` 对象（不是磁盘路径），必须先上传。
 * 桌面版没有对应函数——Tauri 的拖放由原生层直接给路径。
 */
export async function uploadDroppedFiles(files: File[], runOcr = true): Promise<ImportSummary> {
  return (await uploadFiles(files, {
    mode: "import",
    runOcr: runOcr ? "true" : "false",
  })) as ImportSummary;
}

/** 网页版「打开文件」：浏览器只能下载/新窗口预览，不能打开 Finder */
function openInBrowser(path: string): Promise<void> {
  const url = `/api/download?path=${encodeURIComponent(path)}`;
  const win = window.open(url, "_blank");
  if (!win) return Promise.reject(new Error("浏览器拦截了新窗口：请允许本站弹出窗口后重试"));
  return Promise.resolve();
}

/** 台账 CSV：先 stage 到服务端临时目录，再让两侧共用同一个路径做「预演 → 写入」 */
async function webPickLedgerCsv(): Promise<string | null> {
  const files = await pickFiles(".csv", false);
  if (!files.length) return null;
  const out = (await uploadFiles(files, { mode: "stage" })) as { paths?: string[] };
  return out.paths?.[0] ?? null;
}

async function webPickAndReconcile(): Promise<ReconcileReport | null> {
  const files = await pickFiles(".csv", false);
  if (!files.length) return null;
  return (await uploadFiles(files, { mode: "reconcile" })) as ReconcileReport;
}

// ---------- 类型 ----------

export interface Voucher {
  id: number;
  voucherNo: string;
  voucherDate: string;
  description: string;
  /** 对方账户（收款方/商户，OCR 可自动抽取） */
  counterparty: string;
  amountCents: number | null;
  status: VoucherStatus;
  tags: string[];
  note: string;
  createdAt: string;
  updatedAt: string;
}

export type VoucherStatus = "draft" | "reviewed" | "exported" | "archived";

export interface VoucherUpdate {
  voucherNo?: string;
  voucherDate?: string;
  description?: string;
  counterparty?: string;
  amountCents?: number | null;
  clearAmount?: boolean;
  status?: VoucherStatus;
  tags?: string[];
  note?: string;
}

export interface Attachment {
  id: number;
  voucherId: number;
  fileName: string;
  filePath: string;
  fileHash: string;
  fileSize: number;
  mimeType: string;
  ocrStatus: "pending" | "running" | "done" | "failed";
  ocrText: string | null;
  /**
   * 下发给界面的**绝对路径**（由 Rust 侧用平台原生分隔符拼好）。
   * 前端只把它交给 `convertFileSrc`，**不要自行拼接**——前端拼分隔符曾在 macOS
   * 上把路径拼成 `...VoucherStudio\attachments\...`，被 asset protocol 全部拒绝。
   */
  fileAbs?: string | null;
  /** v0.23.1：上一次识别由哪个引擎完成（deepseek / cloud；未识别过为 null） */
  ocrEngine?: string | null;
  createdAt: string;
}

/** 功能深化 2：批量编辑补丁（undefined = 不修改该字段；标签整体替换） */
export interface BatchEditPatch {
  voucherDate?: string;
  note?: string;
  tags?: string[];
}

export interface VoucherSnapshot {
  id: number;
  voucherId: number;
  payload: Record<string, unknown>;
  reason: string;
  createdAt: string;
}

/** v0.27：列表/详情旁挂的行级元数据（不污染 Voucher 模型） */
export interface VoucherRowMeta {
  booked: boolean;
  batchId: number | null;
  attachmentRequired: boolean;
  /**
   * 七类单据（`services::doc_kind` 读时派生）：receivable / payable / utility /
   * contract / invoice / receipt / payment；空串 = 未分类（项目档案、未填、旧「仓库」等）。
   *
   * t31 契约字段（`RowMeta.doc_kind`，由 `voucher_ext.doc_type` 派生）。服务端未升级时
   * 可能缺省——一律按空串兜底，不得据此隐藏行或报错。
   */
  docKind?: string;
}

/**
 * 只提示不阻断的警示（`voucher_get` 读时派生、不落库）。
 *
 * 当前只有「期间已锁」（`code = "period_locked"`）。**界面文案一律用后端的 `message`**，
 * 前端不另拼一套——两处措辞迟早不一致（P4-g 口径）。
 */
export interface FieldWarning {
  /** 出问题的字段名（目前只有 `date`） */
  field: string;
  /** 稳定代码，前端只按它决定样式/分组 */
  code: string;
  /** 中文提示——原文照用，不改写、不加前缀 */
  message: string;
}

export interface VoucherDetail {
  voucher: Voucher;
  attachments: Attachment[];
  snapshots: VoucherSnapshot[];
  rowMeta: VoucherRowMeta;
  /** 后端派生警示；缺省/空数组 = 无警示（界面整块不渲染，不留空白） */
  warnings?: FieldWarning[];
}

export interface VoucherQuery {
  status?: VoucherStatus | null;
  /** v0.22（2026-10-17）：状态**多选**（SQL `IN (...)`）；与 `status` 并存，同时给时以 `statuses` 为准 */
  statuses?: string[] | null;
  keyword?: string | null;
  dateFrom?: string | null;
  dateTo?: string | null;
  /** v0.18：**精确**标签筛选（任一命中）；与 keyword 的模糊匹配区分 */
  tags?: string[];
  /** v0.18：**精确**对方账户（整串相等） */
  counterparty?: string | null;
  /**
   * 七类单据筛选（`services::doc_kind` 的 code 白名单）。
   * 空数组/不传 = 不筛；`[""]` = 只看未分类；非法 code 由服务端报 Invalid。
   * t31 契约字段（`VoucherQuery.doc_kinds`）：筛选与 `total` 都由服务端算，前端不自算。
   */
  docKinds?: string[] | null;
  /** v0.18：金额区间（分） */
  amountFrom?: number | null;
  amountTo?: number | null;
  /** v0.18：只筛"金额为空"（对应"未填金额"待办） */
  amountEmpty?: boolean;
  /** v0.18：只筛"对方账户未填"（对应月度透视里的「(未填)」行） */
  counterpartyEmpty?: boolean;
  /** v0.18：附件 OCR 状态（**支持多值**，逗号分隔，任一命中；如 `pending,failed`） */
  ocrStatus?: string | null;
  /** v0.18：只筛"陈旧"凭证（updated_at 早于 现在−N 天），与收件箱"陈旧草稿"计数同口径 */
  staleDays?: number | null;
  /** v0.18：导出覆盖度 never | any */
  exported?: "never" | "any" | null;
  /** v0.22：未被佐证（既无任何关联、也不属于任何事项组）；false 只看已有佐证的 */
  unlinked?: boolean | null;
  /** v0.22：收支方向「未标」——标签里既没有「收入」也没有「支出」（方向本身走 `tags` 精确匹配） */
  directionNone?: boolean | null;
  /** v0.22.3：只筛**无图凭证**（没有附件）——洞察「数据健康」卡「无图凭证」下钻 */
  noImage?: boolean;
  /**
   * 批三：只筛**至少有一个附件**的凭证（不筛 mime，图片与 PDF 都算），与 `noImage` 互为反面。
   * 「待入账」视图 = `booked:false` + `hasAttachment:true`；「有附件」筛选也走它。
   * 有了服务端条件，前端不许再按 `thumbs` 逐行剔除——那会让显示条数与 `total` 对不上。
   */
  hasAttachment?: boolean;
  /** v0.27：入账标记（ledger_booked_at 非空） */
  booked?: boolean | null;
  /** v0.27：导入批次 */
  batchId?: number | null;
  /** v0.27：凭证必填口径；false 只筛迁移豁免的历史无图条目 */
  attachmentRequired?: boolean | null;
  /** v0.18：排序 date_desc（默认）| date_asc | updated_desc | amount_desc | amount_asc */
  sort?: string | null;
  /**
   * 批三（方案 §4.4 C1-14 B 案）：分组**下推到 SQL**，前端只渲染。
   * 白名单由服务端定：`doc_kind` | `category` | `counterparty` | `status` | `date_month`；
   * 不传 = 不分组。分组时服务端先汇总各组再按组分页，故同组可跨页连续。
   */
  groupBy?: string | null;
  /** 关键词同时匹配附件 OCR 文本（搜索页进入编辑页后翻张与搜索结果同口径） */
  includeOcr?: boolean;
  page: number;
  pageSize: number;
}

export interface VoucherListResult {
  items: Voucher[];
  total: number;
  /** D-1：当前页每张凭证的首附件缩略图信息（key = voucher.id）。无附件时不在 map 中 */
  thumbs: Record<number, VoucherThumb>;
  /** v0.27：行级元数据（key = voucher.id） */
  meta: Record<number, VoucherRowMeta>;
  /**
   * 批三分组（t40 契约）：不分组时为 0 / 空数组 / 空表。
   * `groupTotal` 是**组数**（不是条数），`groups` 是各组的**跨页总条数**，
   * `groupKeys` 是当前页每行的组键——组头与组内条数一律取服务端值，前端不自算。
   */
  groupTotal?: number;
  groups?: VoucherGroupCount[];
  groupKeys?: Record<string, string>;
}

/** 一个分组的键与跨页总条数（`groupKeys` 为空串表示「未分类 / 空值」组） */
export interface VoucherGroupCount {
  key: string;
  count: number;
}

/** v0.9 编辑动线：同筛选/同排序下的相邻凭证与位置（导航条 + 保存并下一张） */
export interface VoucherNeighbor {
  prevId: number | null;
  nextId: number | null;
  /** 当前凭证在筛选结果中的位置（从 1 开始） */
  position: number;
  total: number;
}

/** D-1 列表缩略图：相对路径（保留兼容）+ Rust 侧拼好的绝对路径（界面用这个） */
export interface VoucherThumb {
  filePath: string;
  /** 原图绝对路径（Rust 侧拼好；前端直接用，不要自行拼接） */
  fileAbs?: string | null;
}

export interface VoucherStats {
  total: number;
  draft: number;
  reviewed: number;
  exported: number;
  archived: number;
  attachments: number;
  thisMonth: number;
}

export interface MonthlySummary {
  month: string;
  count: number;
  amountCents: number;
  draft: number;
  reviewed: number;
  exported: number;
  archived: number;
}

/** v0.7 R-1：Top 对方账户行（按金额降序） */
export interface CounterpartyRow {
  name: string;
  count: number;
  amountCents: number;
}

/** 功能深化 3：标签分类统计行（tag 为空串 = 未分类，固定排末尾） */
export interface TagRow {
  tag: string;
  count: number;
  amountCents: number;
}

/** v0.7 S-2：OCR 提取预览（只读，不写库） */
export interface ExtractedFields {
  date: string | null;
  amountCents: number | null;
  counterparty: string | null;
  merchant: string | null;
  /** 金额来源：labeled=标签命中（可信） uniqueonly=全文唯一兜底（低置信） */
  amountSource: "labeled" | "uniqueonly" | null;
  /** v5：字段级置信度（版面几何配对 high / 标签命中 medium / 启发式兜底 low；null=未抽出） */
  confidence: {
    date: "high" | "medium" | "low" | null;
    amount: "high" | "medium" | "low" | null;
    counterparty: "high" | "medium" | "low" | null;
    merchant: "high" | "medium" | "low" | null;
  };
  /** v0.23.1：这次识别由哪个引擎完成（deepseek=云端 DeepSeek 视觉 / cloud=自建接口） */
  engine?: string | null;
  /** v0.23.1：疑似流水/明细列表页 —— 金额与对方被刻意留空，请手动填写 */
  statementList?: boolean;
  /**
   * 不阻断填单的字段警示（批四-F）：OCR 照填，但要让用户看到「这字段要你确认」。
   * 当前只有 `date` / `period_locked`（日期落在已锁期间）；缺省视为空数组。
   */
  warnings?: FieldWarning[];
}

/** 机器可读的字段警示：`code` 稳定可用于分支，`message` 是给用户看的中文原文 */
export interface FieldWarning {
  /** 出问题的字段名（目前只有 `date`） */
  field: string;
  /** 稳定代码（目前只有 `period_locked`），前端按 code 决定提示样式 */
  code: string;
  /** 中文提示，直接展示后端原文（不吞、不改写） */
  message: string;
}

export interface RecoveryReport {
  abnormalExit: boolean;
  lastSession: { startedAt: string; pid: number } | null;
  dbOk: boolean;
  integrityErrors: string[];
  attachmentTotal: number;
  attachmentMissingCount: number;
  attachmentMissing: string[];
  lastBackup: BackupInfo | null;
}

export interface SearchHit {
  voucher: Voucher;
  matchedIn: string[];
}

/** 一次导入产生的一张凭证（一图一凭证：每张图片一张凭证） */
export interface ImportedVoucher {
  voucherId: number;
  voucherNo: string;
  attachment: Attachment;
}

export interface ImportSummary {
  /** 本次导入创建的凭证（每张图片一张） */
  vouchers: ImportedVoucher[];
  skippedDuplicates: string[];
  failed: { fileName: string; reason: string }[];
  /** 台账导入（cli_import_ledger）：已匹配现有凭证数 */
  matched?: number;
  /** 台账导入：新建凭证数 */
  created?: number;
  /** 台账导入：跳过/异常行数（明细见 errors） */
  skipped?: number;
  /** 台账导入：逐行错误（同时落盘 exports/import-errors-*.csv） */
  errors?: ImportError[];
  /** 台账导入：本次落下的批次 id（dry-run 为 null；撤销按这个 id） */
  batchId?: number | null;
}

/** 台账导入的行级错误 */
export interface ImportError {
  /** CSV 中的第几条数据行（不含表头） */
  line: number;
  ledgerRef: string;
  reason: string;
}

/** 台账清单类型：收款 / 付款 / 计提 */
export type LedgerKindName = "shoukuan" | "fukuan" | "jiti";

/** 待归档的台账凭证（有 ledger_ref 但还没附件） */
export interface PendingLedgerItem {
  voucherId: number;
  voucherNo: string;
  voucherDate: string;
  ledgerRef: string;
  ledgerKind: string;
  amountCents: number | null;
  counterparty: string;
  hasAttachment: boolean;
}

// ---- 台账凭证（v13 /ledger 页引入；v0.27 B5 起页面并入数据页视图）：导入批次 · 待补附件 · 待入账 ----

/** 台账凭证条目（待补附件 / 待入账两条列表共用） */
export interface LedgerItem {
  voucherId: number;
  voucherNo: string;
  voucherDate: string;
  ledgerRef: string;
  /** 收款/付款/计提（历史数据可能为空） */
  ledgerKind: string;
  amountCents: number | null;
  counterparty: string;
  description: string;
  hasAttachment: boolean;
  /** 已勾「已入账」 */
  booked: boolean;
  importBatchId: number | null;
}

/** 台账概览计数（与两条列表同口径） */
export interface LedgerCounts {
  unattached: number;
  unbooked: number;
  activeBatches: number;
}

// ---- v0.26 M4：台账对账 ----

/** 一条对账差异 */
export interface CheckIssue {
  /** missing_voucher / missing_ref / amount_mismatch / date_mismatch /
   *  counterparty_mismatch / orphan_voucher / duplicate_ref */
  kind: string;
  ledgerRef: string;
  voucherId: number | null;
  voucherNo: string;
  ledgerDate: string;
  voucherDate: string;
  ledgerAmountCents: number | null;
  voucherAmountCents: number | null;
  message: string;
}

/** 台账对账结果 */
/** 对账域（P6）：凭证域走旧 `ledger_check`，这两个域走 `recon_compare`。 */
export type ReconScope = "document" | "payment";

/**
 * 单据 / 流水对账的一行。`color` 是**唯一**的颜色来源（green / yellow / red / gray），
 * 前端不做任何二次判定——颜色怎么算在 Rust `services/recon.rs`。
 */
export interface ReconItem {
  color: string;
  /** 机器可读原因（matched / amount_gap / ledger_only / missing_ledger_ref / …） */
  reason: string;
  ledgerRef: string | null;
  ledgerDate: string | null;
  ledgerAmountCents: number | null;
  ledgerParty: string | null;
  docId: string | null;
  /** 软件侧存的台账编号（单据号 / 流水序号） */
  docNo: string | null;
  voucherNo: string | null;
  docAmountCents: number | null;
  unsettledCents: number | null;
  /** |台账未结 − 软件未结|；只回显，不参与颜色判定 */
  unsettledGapCents: number | null;
  message: string;
}

/** `recon_compare` 的结果：计数也来自后端，前端只展示与筛选。 */
export interface ReconReport {
  scope: ReconScope;
  csvPath: string;
  checkedAt: string;
  rows: number;
  matched: number;
  green: number;
  yellow: number;
  red: number;
  gray: number;
  toleranceCents: number;
  /** 判定范围原话：**必须原样展示**，否则「红」会被读成「台账漏记」 */
  scopeNote: string;
  items: ReconItem[];
}

/** 补号时的一条冲突（不覆盖，只列给人看） */
export interface ClaimConflict {
  id: string;
  current: string | null;
  target: string;
  holder: string | null;
  /** 给人看的一句话原因 */
  reason: string;
}

/** `recon_claim` 的结果（`dryRun` 只是回滚事务，计数口径相同） */
export interface ClaimOutcome {
  claimed: number;
  skippedExisting: number;
  conflicts: ClaimConflict[];
  noIndex: number;
}

export interface CheckReport {
  csvPath: string;
  checkedAt: string;
  rows: number;
  matched: number;
  missing: number;
  orphans: number;
  mismatched: number;
  malformed: number;
  toleranceCents: number;
  issues: CheckIssue[];
}

// ---- P7a 月册：先算再产（页数/体积一律由后端算，前端只回显） ----

/** 月册四段各要不要（默认全开） */
export interface AlbumSections {
  cover: boolean;
  summary: boolean;
  detail: boolean;
  attachment: boolean;
}

/** 附件图口径：压缩（长边 1600）/ 原图 */
export type AlbumImageQuality = "shrink" | "original";

/** 四段里的一段在整册中的页区间（1 起、闭区间，后端算好） */
export interface AlbumSectionPlan {
  kind: "cover" | "summary" | "detail" | "attachment";
  pageFrom: number;
  pageTo: number;
}

/** 汇总表的一行（按业务类型 / 按往来对象） */
export interface AlbumSubtotal {
  label: string;
  count: number;
  amountCents: number;
}

/** `album_plan` 的结果：只算不产文件 */
export interface AlbumPlan {
  month: string;
  totalPages: number;
  sections: AlbumSectionPlan[];
  byBizType: AlbumSubtotal[];
  byParty: AlbumSubtotal[];
  voucherCount: number;
  attachmentCount: number;
  /** 估算体积（字节，后端算） */
  estimatedBytes: number;
}

/** `album_build` 的入参（缺省项由后端默认：四段全开、每页 4 张、压缩） */
export interface AlbumBuildInput {
  month: string;
  sections?: AlbumSections;
  attachmentPerPage?: 4 | 9;
  imageQuality?: AlbumImageQuality;
}

/** `album_build` 的结果：真产出的那一本 */
export interface AlbumBuilt {
  path: string;
  totalPages: number;
  bytes: number;
  elapsedMs: number;
}

/** 台账两个阶段：待补附件 / 待入账 */
export type LedgerStage = "unattached" | "unbooked";

// ---- v0.26 Center：台账字段 / 会计投影 ----

export type { BizFields } from "../composables/bizFields";
import type { BizFields } from "../composables/bizFields";
export { ACCOUNT_KEYS, DOC_TYPES, EMPTY_BIZ_FIELDS, type DocType } from "../composables/bizFields";

/** 台账字段全貌：字段 + 缺哪些必填 + 归档名预览 */
export interface BizDetail {
  voucherId: number;
  fields: BizFields;
  /**
   * 七类单据 code（`services::doc_kind` 读时派生）；空串 = 项目档案/未填/旧「仓库」等未分类。
   * 与列表的 `VoucherRowMeta.docKind` 同源。
   */
  docKind: string;
  /** 还缺哪些必填项（后端一次报全，含中文字段名，如「电费月度（电费单必填）」） */
  missing: string[];
  archiveName: string;
  archiveError: string;
}

export interface RenamedFile {
  attachmentId: number;
  oldName: string;
  newName: string;
}

/** `biz_fields_batch` 的返回：voucher id（字符串形式）→ 该行的台账字段与必填缺口 */
export type BizDetailMap = Record<string, BizDetail>;

export interface ArchiveApplied {
  voucherId: number;
  archiveName: string;
  files: RenamedFile[];
}

// ---- 批一：七类单据（doc_kind）与主数据 ----

/**
 * 七类单据的**唯一声明源**在 Rust（`services/doc_kind.rs` 的 `SPECS` + `doc_kind_list`
 * 命令）。前端只读这份声明，**不得再抄一份**模板/必填/列清单（方案 §3.3）。
 */
export interface DocKindOption {
  code: string;
  display: string;
}

/** `doc_kind_list` 的四张表：展示名、必填字段、显示列、命名模板（均按 code 索引） */
export interface DocKindList {
  kinds: DocKindOption[];
  requiredFields: { code: string; fields: string[] }[];
  displayColumns: { code: string; columns: string[] }[];
  namingTemplates: { code: string; template: string }[];
}

/** 往来对象主数据（V5「1 往来对象」）：客户与供应商共用一张表，`kind` 区分 */
export interface Counterparty {
  /** 服务端主键（`cp-…`；字符串，不是自增数字） */
  id: string;
  kind: "customer" | "supplier";
  name: string;
  shortName: string;
  taxNo: string;
  contact: string;
  remark: string;
  status: string;
  createdAt: string;
  updatedAt: string;
}

export interface CounterpartyInput {
  kind: "customer" | "supplier";
  name: string;
  shortName?: string;
  taxNo?: string;
  contact?: string;
  remark?: string;
}

/** 项目主数据（V5「2 项目」）：`customerKey` 指向往来对象主键（`cp-…`） */
export interface Project {
  /** 服务端主键（`prj-…`；字符串，不是自增数字） */
  id: string;
  customerKey: string;
  name: string;
  bizType: string;
  capacityKw: number | null;
  moduleSpec: string;
  signDate: string | null;
  remark: string;
  status: string;
  createdAt: string;
  updatedAt: string;
}

export interface ProjectInput {
  customerKey: string;
  name: string;
  bizType?: string;
  capacityKw?: number | null;
  moduleSpec?: string;
  signDate?: string | null;
  remark?: string;
}

/** 一张分录凭证（预演结果） */
export interface EntryLine {
  entryDate: string;
  summary: string;
  accountCode: string;
  accountName: string;
  debitCents: number;
  creditCents: number;
  projectKey: string;
  sourceType: string;
  sourceRef: string;
}

export interface EntryVoucher {
  kind: string;
  entryDate: string;
  summary: string;
  lines: EntryLine[];
  debitCents: number;
  creditCents: number;
}

export interface PeriodPlan {
  period: string;
  /** 本月数据源：单据（当月 documents 有行）或 凭证（兜底） */
  source: string;
  /** 单据口径下同月未纳入的历史凭证张数 */
  excludedVouchers: number;
  receipts: EntryVoucher[];
  payments: EntryVoucher[];
  accruals: EntryVoucher[];
  /** 由 voucher-core 算好的合计；前端只展示，不再 reduce。 */
  totals: {
    vouchers: number;
    debitCents: number;
    creditCents: number;
  };
  issues: string[];
}

export interface PostResult {
  period: string;
  vouchers: number;
  lines: number;
  debitCents: number;
  creditCents: number;
}

export interface GlEntry {
  id: number;
  period: string;
  entryDate: string;
  voucherNo: string;
  summary: string;
  accountCode: string;
  accountName: string;
  debitCents: number;
  creditCents: number;
  projectKey: string;
  sourceType: string;
  sourceRef: string;
  status: string;
}

export interface PackResult {
  path: string;
  kind: string;
  vouchers: number;
  skipped: number;
  pages: number;
}

/** 汇总册类型：图片册 / 发票册 / PDF 合并 */
export type PackKind = "image" | "invoice" | "pdf";

export interface CategoryMap {
  category: string;
  accountCode: string;
  accountName: string;
  direction: string;
  bizDomain: string;
  note: string;
}

export interface AccountMap {
  accountKey: string;
  accountCode: string;
  accountName: string;
  note: string;
}

export interface PeriodRow {
  period: string;
  status: string;
  vouchers: number;
  debitCents: number;
  creditCents: number;
  note: string;
}

/** 一次台账导入的批次（撤销的单位） */
export interface ImportBatch {
  id: number;
  createdAt: string;
  kind: LedgerKindName;
  fileName: string;
  filePath: string;
  rowsTotal: number;
  created: number;
  matched: number;
  skipped: number;
  errorRows: number;
  /** 撤销时间；null = 批次仍有效 */
  undoneAt: string | null;
}

/** 撤销时被保留的凭证与原因 */
export interface KeptVoucher {
  voucherNo: string;
  ledgerRef: string;
  reason: string;
}

export interface UndoBatchResult {
  batchId: number;
  removed: number;
  kept: KeptVoucher[];
}

export interface ExportBatch {
  id: number;
  batchNo: string;
  voucherCount: number;
  pdfPath: string;
  status: "done" | "failed";
  createdAt: string;
  /** v0.10：导出格式 pdf（默认）| xlsx | csv */
  format?: "pdf" | "xlsx" | "csv";
}

/** v0.10：表格式导出格式 */
export type TableFormat = "xlsx" | "csv";

/** v0.10：高频摘要行（编辑页联想） */
export interface DescriptionRow {
  description: string;
  count: number;
}

/** v0.16：置信度分档（只用于排序与提示强弱，不做过滤） */
export type EvidenceLevel = "high" | "medium" | "low";

/** v0.16：一对疑似重复的证据（人工核对用；判定口径仍是同日期同金额） */
export interface PairEvidence {
  /** 两张凭证的首附件内容哈希相同（唯一强证据） */
  sameImage: boolean;
  sameCounterparty: boolean;
  sameDescription: boolean;
  level: EvidenceLevel;
}

/** v0.16：保存后提示项（对端凭证 + 证据） */
export interface DuplicateSuspect {
  voucher: Voucher;
  evidence: PairEvidence;
}

/** v0.16：待核查的一对 */
export interface ReviewPair {
  a: Voucher;
  b: Voucher;
  evidence: PairEvidence;
  decided?: DupDecisionKind | null;
}

/** v0.16：待核查组（同日期同金额；只含还有未判定对的组） */
export interface ReviewGroup {
  voucherDate: string;
  amountCents: number;
  vouchers: Voucher[];
  /** 未判定的对（高置信度在前） */
  pending: ReviewPair[];
  decidedPairs: number;
}

/** v0.16：待处理统计（侧栏徽标 / 仪表盘面板） */
export interface PendingSummary {
  groups: number;
  pairs: number;
}

/** v0.16：处置结论 */
export type DupDecisionKind = "not_duplicate" | "duplicate_removed";

/** v0.16：一条处置记录（`removedPayload` 为被删凭证留痕快照） */
export interface DupDecision {
  id: number;
  aId: number;
  bId: number;
  decision: DupDecisionKind;
  keepId?: number | null;
  removedId?: number | null;
  removedPayload?: {
    /** 被删凭证的完整快照 */
    voucher?: Voucher;
    /** 被删凭证的附件清单（含内容哈希） */
    attachments?: Attachment[];
    /** 保留侧（被删的依据：留的是哪一张） */
    keptVoucherId?: number;
    keptVoucherNo?: string;
  } | null;
  note: string;
  createdAt: string;
}

/** v0.18：工作台窗口内的状态分布（**口径**：始终是窗口内的完整构成，不随顶部状态筛选收窄） */
export interface StatusCount {
  status: string;
  count: number;
  amountCents: number;
}

/**
 * v0.18：工作台概览（**统一窗口口径**）
 *
 * - 窗口由 `dateFrom`/`dateTo`（`YYYY-MM-DD`，含端点）界定，两端口径与列表页筛选一致；
 * - `prevAmountCents`/`prevCount` 仅在两端口都给时给出（上一**等长天数**窗口，供算环比）；
 * - `total`/`attachments`/`thisMonth` 是**全库口径**的固定项，界面须标注"全库"。
 */
export interface DashboardOverview {
  dateFrom: string | null;
  dateTo: string | null;
  status: string | null;
  count: number;
  amountCents: number;
  prevAmountCents: number | null;
  prevCount: number | null;
  byStatus: StatusCount[];
  total: number;
  attachments: number;
  thisMonth: number;
}

/** v0.18：最近一份本地备份（轻量：只看目录里的文件名与时间，不读 manifest） */
export interface BackupLite {
  fileName: string;
  modifiedAt: string;
}

/** v0.18：待办与健康度（数值为 0 时界面可隐藏该项；每项都能点进对应筛选） */
export interface DashboardTodos {
  ocrPending: number;
  amountMissing: number;
  staleDrafts: number;
  staleDraftDays: number;
  unlockedMonths: number;
  latestBackup: BackupLite | null;
  backupStale: boolean;
  dupPairs: number;
  dupHighPairs: number;
  dupGroups: number;
}

/** v0.22.3：数据健康（洞察页卡片；全库口径，三项各有对应筛选） */
export interface DataHealth {
  /** 全库凭证数（三项计数的分母） */
  total: number;
  /** 无图凭证（没有附件）→ 资料库 `noImage=true` */
  noImage: number;
  /** v0.27：凭证必填的新条目里缺图的条数 */
  noImageRequired: number;
  /** v0.27：迁移豁免的历史无图条目数 */
  noImageOptional: number;
  /** 待识别附件（pending + failed）→ 资料库 `ocrStatus=pending,failed` */
  ocrPending: number;
  /** 未被佐证（无关联且不在事项组）→ 资料库 `unlinked=true` */
  unlinked: number;
}

/** v0.18：月度透视行（月份 × 对方/标签；每月只取前 N 个键） */
export interface BreakdownRow {
  month: string;
  key: string;
  count: number;
  amountCents: number;
}

/** v0.18：导出格式分布 */
export interface FormatCount {
  format: string;
  batches: number;
  vouchers: number;
}

/** v0.18：导出覆盖度（口径：`neverExported` 含已归档；界面须标注"含归档"） */
export interface ExportCoverage {
  total: number;
  exported: number;
  neverExported: number;
  byFormat: FormatCount[];
}

/** v0.18：存储占用（原图体积走 SQL） */
/** v0.18：存储占用（原图体积走 SQL） */
export interface StorageUsage {
  originalCount: number;
  originalBytes: number;
  ocrCacheCount: number;
}

/** v0.18：疑似重复轻量计数（徽标 / 待办卡；与核查队列口径一致，第 3 位为高置信度对数） */
export interface DupPendingCount {
  groups: number;
  pairs: number;
  highPairs: number;
}

/** v0.11：会计期间锁（period = YYYY-MM） */
export interface PeriodLock {
  period: string;
  lockedAt: string;
}

/** v0.11：搜索组合筛选（与关键词 AND 组合；金额单位：分） */
export interface SearchFilters {
  dateFrom?: string | null;
  dateTo?: string | null;
  amountFrom?: number | null;
  amountTo?: number | null;
}

/** v0.13：账单记录（微信/支付宝 CSV 解析产物） */
export interface BillRecord {
  date: string;
  amountCents: number;
  direction: string;
  counterparty: string;
  subject: string;
  lineNo: number;
}

/** v0.13：对账匹配（账单 ↔ 凭证） */
export interface ReconcileMatch {
  bill: BillRecord;
  voucher: Voucher;
}

/** v0.13：对账报告（只读匹配；报告 CSV 自动落 exports/） */
export interface ReconcileReport {
  billCount: number;
  matched: ReconcileMatch[];
  billOnly: BillRecord[];
  voucherOnly: Voucher[];
  dateFrom: string;
  dateTo: string;
  reportPath: string | null;
}

export interface ExportOptions {
  title: string;
  includeImages: boolean;
  /**
   * v0.22 批次③：日报是否附带「相关凭证清单」页（按关系类型分类小计）。
   * **用户定的默认是"带"**；后端字段级默认同样为 true（老调用不带这个键＝带）。
   */
  includeLinks?: boolean;
}

export interface AppConfig {
  /** 外观：主题 / 侧栏宽度 / 界面字号倍数（1 = 标准，1.15 / 1.3 为大字号档）/ 侧栏是否收起 */
  appearance: {
    theme: "light" | "dark" | "system";
    sidebarWidth: number;
    uiScale: number;
    /** 收起后侧栏只显示图标（56px 图标栏）；默认 false = 展开 */
    sidebarCollapsed: boolean;
  };
  naming: { template: string };
  /** OCR 引擎策略：`auto` 云端优先；`cloud` 只用云端（失败即报错） */
  ocr: {
    engine: "auto" | "cloud";
    /** 云端协议：deepseek = DeepSeek 视觉（默认）；custom = 自建 {image_base64, model} → {text} */
    provider: "deepseek" | "custom";
    enabled: boolean;
    apiUrl: string;
    model: string;
  };
  backup: {
    autoEnabled: boolean;
    intervalHours: number;
    autoBackupOnClose: boolean;
    keepDaily: number;
    keepWeekly: number;
    keepMonthly: number;
    secondaryDir: string;
    /** v0.13 引入；v0.14-A 起备份文件以 age 信封整文件密封（ChaCha20-Poly1305 AEAD；密码存凭据管理器；本地/异盘/云端全覆盖） */
    encrypted: boolean;
    webdav: {
      enabled: boolean;
      url: string;
      username: string;
      passwordSet: boolean;
      remoteRetention: number;
      /** v0.8：云端每日最多上传一份（流量保护，当日已有则跳过） */
      onceDaily: boolean;
    };
  };
  print: {
    title: string;
    includeImages: boolean;
    /** v0.8 日报模板：compact（省纸）| archive（档案装订） */
    dailyTemplate: "compact" | "archive";
  };
  /** v0.10：凭证录入辅助 */
  voucher: {
    /** 常用摘要模板（编辑页联想 = 模板 + 历史高频摘要合并去重） */
    descriptionTemplates: string[];
  };
}

/** v0.6 文档扫描矫正设置 */
export interface AppInfo {
  version: string;
  dataDir: string;
  dbPath: string;
  attachmentsDir: string;
  backupsDir: string;
  exportsDir: string;
  logsDir: string;
}

export interface SecretStatus {
  alias: string;
  label: string;
  exists: boolean;
}

export interface BackupInfo {
  fileName: string;
  path: string;
  size: number;
  createdAt: string;
  attachmentCount: number;
  /** 非阻断性告警（异盘/WebDAV 副本失败，本地主备份不受影响） */
  warnings: string[];
  /** v0.9：snapshot（快照，附件在共享附件包里）| full（全量单文件，含旧备份） */
  kind?: "snapshot" | "full";
}

export interface RestoreSummary {
  batch: string;
  createdAt: string;
  restoredFiles: string[];
  /** 实际释放的附件数（≠ 备份引用过的附件数：快照只含原图） */
  attachmentCount: number;
  /** 本次备份是否携带附件实体；false 时界面必须如实提示，不得宣称已覆盖附件目录 */
  attachmentsIncluded: boolean;
  checksumsVerified: boolean;
}

export interface DrillReport {
  batch: string;
  createdAt: string;
  dbOk: boolean;
  filesChecked: number;
  attachmentCount: number;
  checksumsVerified: boolean;
}

/** WebDAV 远端备份行（PROPFIND 解析结果） */
export interface WebdavBackupRow {
  fileName: string;
}

/** 最近一次 OCR 的实际引擎与云端失败原因（设置页展示，判断「为什么没走云端」） */
export interface OcrHealth {
  lastEngine: string | null;
  lastCloudError: string | null;
  lastAt: string | null;
}

// ---------- API ----------

/** v0.22 凭证关系类型：explains 附件说明 / detail 明细（都不带金额，不改合计口径） */
export type VoucherLinkKind = "explains" | "detail";

/** 一条两两关联（a_id < b_id 归一化后落库，两向都算） */
export interface VoucherLink {
  id: number;
  aId: number;
  bId: number;
  kind: VoucherLinkKind;
  note: string;
  createdAt: string;
}

/** 右栏「相关凭证」一行：关系 + 对方凭证（用于展示与跳转） */
export interface LinkedVoucher {
  linkId: number;
  kind: VoucherLinkKind;
  note: string;
  createdAt: string;
  other: Voucher;
  isA: boolean;
}

/** 关联审计事件（append-only，独立于凭证生命周期） */
export interface VoucherLinkEvent {
  id: number;
  linkId: number;
  aId: number;
  bId: number;
  kind: string;
  action: string;
  note: string;
  at: string;
}

/** 列表行关系徽标的计数（只算数量；展开「+N」时才取明细） */
export interface VoucherLinkCount {
  voucherId: number;
  explains: number;
  detail: number;
  groups: number;
}

/** 事项组审计事件（append-only，独立于凭证生命周期） */
export interface VoucherGroupEvent {
  id: number;
  groupId: number;
  action: string;
  voucherId: number | null;
  note: string;
  at: string;
}

/** 事项组（组内成员＝「明细」；组内合计只是派生展示值） */
export interface VoucherGroup {
  id: number;
  title: string;
  note: string;
  createdAt: string;
  members: Voucher[];
}

/** v0.22：新建入参（留空字段由后端补默认：编号自动生成、日期取今天） */
export interface NewVoucherInput {
  voucherNo?: string;
  voucherDate?: string;
  description?: string;
  counterparty?: string;
  amountCents?: number | null;
  status?: VoucherStatus | null;
  tags?: string[];
  note?: string;
}

/** 待处理队列的一条：只有码与状态，不含字段值/远端 payload（`wps_status.rs` 同形）。 */
export interface WpsPendingItem {
  sheetId: number;
  idempotencyKey: string;
  /** 稳定错误码，如 `WPS_E_LINK_BACKFILL`。 */
  code: string;
  /** 本地状态：`pending_backfill`（待回填）或 `unknown`（结果不明）。 */
  state: string;
}

/**
 * WPS 同步状态（只读命令 `wps_sync_status`）：最近同步/扫描时刻 + 待处理队列。
 * 后端只查本地 SQLite，不构造 WPS 客户端、不读凭据、零网络。
 */
export interface WpsSyncStatus {
  /** 最近一次 `status='ok'` 的同步运行完成时刻；无记录为 null。时间已按 `…Z` 归一。 */
  lastSyncAt: string | null;
  /** 最近一次完整扫描（`complete=1`）的完成时刻；无记录为 null。 */
  lastScanComplete: string | null;
  /** `wps_links.state='pending_backfill'` 条数（徽标口径，不含结果不明）。 */
  pendingCount: number;
  /** `wps_write_intents.state='unknown'` 条数：需人工核对，不会自动重发。 */
  unknownCount: number;
  /** 两源合并、按更新时间倒序、最多 20 条。 */
  pendingItems: WpsPendingItem[];
}

// ---------------------------------------------------------------------------
// P1：核销三表（documents / payments / settlements）与主数据（parties / projects）
//
// 字段名一律照 Rust 的 `#[serde(rename_all = "camelCase")]`：后端 `dispatch` 的 `get()`
// 先找 camelCase 再找 snake_case，这里统一用 camelCase，别在调用点混着写。
// 状态与未结金额（`status` / `statusCode` / `unsettledCents`）全部由服务层现算，
// 前端只展示，不重算阈值（口径在 `voucher-core::services::documents::classify`）。
// ---------------------------------------------------------------------------

/** 单据方向：应收 / 应付 / 库存 */
export type DocDirection = "receivable" | "payable" | "stock";

/** 一张单据（`documents` 行，26 列） */
export interface DocumentRecord {
  id: string;
  direction: string;
  /** 业务类型（8 值白名单，真源在 Rust `schema::BIZ_TYPES`） */
  bizType: string;
  /** 库存子类型：仅 `direction='stock'` 有值 */
  subType: string | null;
  docDate: string;
  dueDate: string | null;
  partyCode: string;
  projectCode: string;
  amountCents: number;
  adjCents: number;
  adjReason: string;
  invoiceNo: string;
  invoiceDate: string | null;
  ticketType: string;
  quantity: number | null;
  unit: string;
  materialName: string;
  glVoucherNo: string;
  archiveStatus: string;
  archiveDate: string | null;
  archiveLocation: string;
  /** 关联凭证（一张凭证最多挂一张单据；冲突由后端报可读错误） */
  voucherId: number | null;
  sourceDocRef: string;
  note: string;
  createdAt: string;
  updatedAt: string;
}

/** 建单 / 改单入参（改单是整体替换；`id` 与时间戳由服务端管） */
export interface DocumentInput {
  direction: string;
  bizType: string;
  subType?: string | null;
  docDate: string;
  dueDate?: string | null;
  partyCode?: string;
  projectCode?: string;
  amountCents: number;
  adjCents?: number;
  adjReason?: string;
  invoiceNo?: string;
  invoiceDate?: string | null;
  ticketType?: string;
  quantity?: number | null;
  unit?: string;
  materialName?: string;
  glVoucherNo?: string;
  archiveStatus?: string;
  archiveDate?: string | null;
  archiveLocation?: string;
  voucherId?: number | null;
  sourceDocRef?: string;
  note?: string;
}

/**
 * 只改调整额（`document_update_adj`，P4 窄入口）。
 *
 * 三个键就是全部：服务层只写 `adj_cents` / `adj_reason` / `updated_at`，
 * 别的列一律不碰——所以**不需要**（也不许）把整份单据字段抄过来回传。
 * 以前那种「把整份单据字段抄一遍再回传」的写法正是 #105 的成因：后端加列而前端
 * 忘同步，就会把新列静默写空。
 */
export interface DocumentAdjInput {
  id: string;
  adjCents: number;
  adjReason: string;
}

/** 单据 + 派生状态（`document_list` 的返回项） */
export interface DocumentView {
  document: DocumentRecord;
  settledCents: number;
  unsettledCents: number;
  /** 中文状态：已结清 / 多收待处理 / 待抹零 / 未结清 */
  status: string;
  /** 稳定标识：settled / overpaid / rounding / open */
  statusCode: string;
}

/** 一笔核销（`settlements` 行） */
export interface Settlement {
  id: string;
  documentId: string;
  paymentId: string;
  amountCents: number;
  settledAt: string;
  note: string;
}

/** 单据详情（`document_get` / `document_create` / `document_update`）：带核销明细 */
export interface DocumentDetail extends DocumentView {
  settlements: Settlement[];
}

/** `document_status` 的返回：只给状态，比整单详情轻 */
export interface DocumentStatusView {
  documentId: string;
  amountCents: number;
  adjCents: number;
  settledCents: number;
  unsettledCents: number;
  status: string;
  statusCode: string;
}

/**
 * `document_status_bulk` 的返回（#110）：按凭证 id 批量问单据状态。
 *
 * `statuses` 的键是**凭证 id 的字符串形式**（JSON 对象键）；键缺席 = 该凭证没挂单据
 * （列表显示「—」），`missing` 再把它们显式列一遍，前端分得清「无单据」与「没查到」。
 */
export interface DocumentStatusBulk {
  statuses: Record<string, DocumentStatusView>;
  missing: number[];
}

/** `document_list` 的筛选（业务口径的 status 过滤在 Rust 侧做） */
export interface DocumentFilter {
  direction?: string;
  partyCode?: string;
  projectCode?: string;
  /** 按凭证过滤（t33 起支持；按页取状态仍走 `document_status_bulk`，一次问完一页） */
  voucherId?: number;
  /** settled / overpaid / rounding / open */
  statusCode?: string;
  /** 只看未结清（open + rounding） */
  onlyOpen?: boolean;
  limit?: number;
}

/** 一笔收付款（`payments` 行） */
export interface Payment {
  id: string;
  /** `in` 收款（核销应收单）/ `out` 付款（核销应付单） */
  direction: string;
  payDate: string;
  account: string;
  amountCents: number;
  partyCode: string;
  projectCode: string;
  voucherId: number | null;
  note: string;
  createdAt: string;
  updatedAt: string;
}

/** 收付款录入入参 */
export interface PaymentInput {
  direction: string;
  payDate: string;
  account?: string;
  amountCents: number;
  partyCode?: string;
  projectCode?: string;
  voucherId?: number | null;
  note?: string;
}

/** 一笔核销分配（录入收付款时一并核销；合计不得超过收付款金额） */
export interface AllocationInput {
  documentId: string;
  amountCents: number;
  note?: string;
}

/** 收付款 + 已分配 / 可分配余额（`payment_list` 的返回项） */
export interface PaymentView {
  payment: Payment;
  allocatedCents: number;
  availableCents: number;
}

/** 「录一笔收付款并同时核销」的结果 */
export interface PaymentWithSettlements {
  payment: Payment;
  settlements: Settlement[];
}

/** `payment_list` 的筛选 */
export interface PaymentFilter {
  direction?: string;
  partyCode?: string;
  projectCode?: string;
  /** 按凭证过滤（服务层 `payments::list` 的 `?4`；一张凭证最多挂一笔） */
  voucherId?: number;
  limit?: number;
}

/** 往来单位（`parties` 行） */
export interface Party {
  id: string;
  /** `{类别:2}-{序号:3}`，如 `08-001` */
  code: string;
  name: string;
  category: string;
  categoryLabel: string;
  roles: string[];
  legacyKisCode: string | null;
  shortName: string;
  taxNo: string;
  contact: string;
  address: string;
  remark: string;
  status: string;
  createdAt: string;
  updatedAt: string;
}

/** 新建往来单位的入参（`code` 由服务端取号） */
export interface PartyInput {
  name: string;
  category: string;
  roles?: string[] | null;
  legacyKisCode?: string | null;
  shortName?: string;
  taxNo?: string;
  contact?: string;
  address?: string;
  remark?: string;
}

/** 项目主数据（`projects` 行；与批一的 `Project` 不是同一张表） */
export interface ProjectMaster {
  id: string;
  /** `{类型}-{年份:4}-{序号:3}`，如 `GY-2026-001` */
  code: string;
  name: string;
  type: string;
  typeLabel: string;
  year: number;
  parentCode: string | null;
  legacyKisCode: string | null;
  capacityKw: number | null;
  componentSpec: string;
  /** 分成比例（0–1，项目资料维护）；录读数时写入该期的快照，之后改项目不影响历史 */
  shareRatio: number;
  hasStorage: boolean;
  signDate: string | null;
  completeDate: string | null;
  contractAmountCents: number | null;
  address: string;
  contact: string;
  contactPhone: string;
  bizOwner: string;
  customerCode: string;
  /** 合同编号（P4-1 新增九列之一） */
  contractNo: string;
  paymentTerms: string;
  /** 投资比例：**百分比** 0–100（独资默认 100）；不要和 `shareRatio`（0–1 分成）混 */
  investRatio: number;
  /** 并网日期 `YYYY-MM-DD`；null = 未填 */
  gridDate: string | null;
  salesperson: string;
  buildTeam: string;
  /** 归档三件套：1 = 已归档，0 = 未归档 */
  archiveContract: 0 | 1;
  archiveAcceptance: 0 | 1;
  archiveInvoice: 0 | 1;
  remark: string;
  status: string;
  createdAt: string;
  updatedAt: string;
}

/** 新建项目主数据的入参（`code` 由服务端按类型+年份取号） */
export interface ProjectMasterInput {
  name: string;
  type: string;
  year?: number | null;
  signDate?: string | null;
  parentCode?: string | null;
  legacyKisCode?: string | null;
  capacityKw?: number | null;
  componentSpec?: string;
  hasStorage?: boolean;
  contractAmountCents?: number | null;
  address?: string;
  contact?: string;
  contactPhone?: string;
  bizOwner?: string;
  customerCode?: string;
  contractNo?: string;
  paymentTerms?: string;
  /** 百分比 0–100（不是 0–1） */
  investRatio?: number;
  /** `YYYY-MM-DD`；更新时传 `""` 会清成 null */
  gridDate?: string | null;
  salesperson?: string;
  buildTeam?: string;
  archiveContract?: 0 | 1;
  archiveAcceptance?: 0 | 1;
  archiveInvoice?: 0 | 1;
  remark?: string;
}

/**
 * 改项目主数据的入参：`id` 必传，其余字段**不传 = 保留原值**（要清空就传空串）。
 * 封装层不替调用方补空串——否则「只想改一项」会顺手把别的列清掉。
 */
export type ProjectUpdateInput = { id: string } & Partial<ProjectMasterInput>;

/** `party_seed_apply` 的实际新增条数（二跑即 0 / 0，用来验幂等） */
export interface SeedApplyResult {
  parties: number;
  projects: number;
}

// ---- P2 聚合视图（核算）：往来应收应付 / 项目毛利 / 电站电费 ----
// 口径唯一真源在 Rust `services/aggregate.rs` 与四条视图；前端只做展示映射，
// **不得**在前端做金额推导（`amountCents -` 之类）或把电费并入项目收入。

/** 期间窗口：闭开区间 `[from, to)`，ISO 日期或 `YYYY-MM`；null = 不限 */
export interface AggregatePeriod {
  from?: string | null;
  to?: string | null;
}

export interface ArapFilter {
  period?: AggregatePeriod;
  partyCode?: string;
  /** 主数据 11 类之一（01..11） */
  category?: string;
  onlyUnsettled?: boolean;
  limit?: number;
}

/** 往来对象一行（`counterparty_arap_list`）：余额 + 本期发生额，本期列仅在传 period 时非 0 */
export interface ArapRow {
  partyCode: string;
  partyName: string;
  category: string;
  /** 类别名，取自视图 `v_counterparty_arap.category_label`（B2：界面显示用这个，不再自己拼词表） */
  categoryLabel: string;
  receivableCents: number;
  receivableAdjCents: number;
  receivedCents: number;
  receivableUnsettledCents: number;
  receivableDocs: number;
  receivableOpenDocs: number;
  payableCents: number;
  payableAdjCents: number;
  paidCents: number;
  payableUnsettledCents: number;
  payableDocs: number;
  payableOpenDocs: number;
  netUnsettledCents: number;
  periodReceivableCents: number;
  periodReceivedCents: number;
  periodPayableCents: number;
  periodPaidCents: number;
}

export interface PlFilter {
  /**
   * 项目类型 7 类之一（GY/ZC/CQ/DQ/DL/HZ/XM）。
   * 键名就是后端的 `type_code` → `typeCode`（B1：以前写成 `type` 会被静默丢弃，
   * 选 GY 却回 ZC 的行，所以这里不留 alias）。
   */
  typeCode?: string;
  year?: number;
  onlyWithActivity?: boolean;
  limit?: number;
}

/** 项目毛利一行（`project_pl_list`）：收入只含「收入」角色的业务类型，电费不进这里 */
export interface PlRow {
  projectCode: string;
  projectName: string;
  /** JSON 键就是 `type`（Rust 用了 `#[serde(rename = "type")]`） */
  type: string;
  typeLabel: string;
  year: number;
  revenueCents: number;
  revenueAdjCents: number;
  costCents: number;
  costAdjCents: number;
  grossProfitCents: number;
  /** 整数万分比（4000 = 40.00%）；收入为 0 时为 null */
  marginBp: number | null;
  revenueDocs: number;
  costDocs: number;
  contractAmountCents: number | null;
}

export interface StationFilter {
  /** 同上：后端字段是 `type_code` → `typeCode`，不是 `type` */
  typeCode?: string;
  onlyWithActivity?: boolean;
  limit?: number;
}

/** 电站一行（`station_cash_list`）：电费应收/已收/缺口与现金流；paybackBp 在 P2 恒 null */
export interface StationRow {
  projectCode: string;
  projectName: string;
  type: string;
  typeLabel: string;
  capacityKw: number | null;
  electricityReceivableCents: number;
  electricityReceivedCents: number;
  electricityUnsettledCents: number;
  electricityDocs: number;
  cashInCents: number;
  cashOutCents: number;
  projectCostCents: number;
  paybackBp: number | null;
}

/** 口径自检（`aggregate_totals`）：未挂对象/未挂项目的单据张数必须显式暴露 */
export interface AggregateTotals {
  receivableUnsettledCents: number;
  payableUnsettledCents: number;
  netUnsettledCents: number;
  unassignedReceivableDocs: number;
  unassignedPayableDocs: number;
  unassignedProjectDocs: number;
}

/**
 * 业务类型白名单（`biz_type_list`，无入参）。
 * 与后端 `crates/voucher-core/src/db/schema.rs` 的 `BIZ_TYPES` / `STOCK_SUB_TYPES` 同源，
 * 前端不再手抄（挂账 #103 的修法）。
 */
export interface BizTypeList {
  bizTypes: string[];
  stockSubTypes: string[];
  /**
   * 业务类型 → 角色（21 项）。键是业务类型中文名，值是 `revenue` 等角色码。
   * 缺这一项（旧后端）时界面平铺下拉，**不手抄一份分组**。
   */
  bizTypeRoles?: Record<string, string>;
  /**
   * 角色 → 组名（7 项：收入 / 项目成本 / 投资 / 期间费用 / 电费 / 不进损益 / 未分类）。
   * 组头文案的唯一来源；组内成员顺序仍按 `bizTypes` 数组顺序（JSON 键序不可信）。
   */
  roleLabels?: Record<string, string>;
}

/** 台账粘贴模板里的一处问题：行号 **1 基**（1 = 第一条数据）、台账列名、原因 */
export interface PasteProblem {
  row: number;
  column: string;
  message: string;
}

/**
 * `paste_render` 的返回（T1 单据 / T2 流水共用形状）。
 *
 * 两种形态互斥：可复制时给 `header` / `rows` / `rowCount` / `tsv`；
 * 有问题时**不返回 `tsv`**（整批不导出），只给 `problems`——所以判别式是
 * `problems?.length`，不是 `tsv === null`。
 */
export interface PasteRenderResult {
  header: string[];
  rows: string[][];
  rowCount: number;
  /** 制表符分隔、无表头、无尾随换行；有问题时缺省 */
  tsv?: string;
  problems?: PasteProblem[];
}

/**
 * `paste_render` 的入参（P5-i 起支持 `filter`）：**先按 `filter` 取集合，再按 `ids` 挑行**。
 *
 * 前端只用 `partyCode` 这一个筛选项（与 `payment_list` 同形，字段名不在前端另起一套）；
 * 不给 `ids` 也不给 `filter` 就是全量（受后端 2000 行上限约束）——界面不允许走到这条路径。
 */
export interface PasteRenderInput {
  table: "documents" | "payments";
  /** 精确挑行；空数组是非法入参（后端会拒），调用方要么不传要么至少一行 */
  ids?: string[];
  filter?: { partyCode?: string };
}

/**
 * 字典项（`party_category_list` / `project_type_list`）。
 * 标签的全仓唯一来源是 Rust `parties::CATEGORIES` / `projects::TYPES`，
 * 前端只负责显示（B2/B3：删掉手抄的 11 项类别与 7 项类型词表）。
 */
export interface DictOption {
  code: string;
  label: string;
}

/**
 * 电表（P3）：`meter_list` 每行 = 电表字段 + 读数统计
 * （`readingCount` / `lastPeriod` 由服务层一条聚合给出，前端不数）。
 */
export interface Meter {
  id: string;
  meterNo: string;
  projectCode: string;
  /** 电价（元/度）；`null` = 未定价，此时录读数会被后端拒 */
  price: number | null;
  /** 互感器倍率，恒 > 0 */
  ratio: number;
  readCycle: string;
  status: string;
  remark: string;
  createdAt: string;
  updatedAt: string;
}

/** 电表 + 读数统计（列表页显示「已录 N 期 / 最近期间」） */
export interface MeterListItem extends Meter {
  readingCount: number;
  /** 最近一期账期 `YYYY-MM`；没有读数时为 `null` */
  lastPeriod: string | null;
}

export interface MeterListResult {
  meters: MeterListItem[];
}

export interface MeterListFilter {
  projectCode?: string;
  status?: string;
  limit?: number;
}

/** 建电表入参：`ratio` 缺省 1、`status` 缺省 `active`、`readCycle` 缺省 `month`（服务层定） */
export interface MeterInput {
  meterNo: string;
  projectCode: string;
  price?: number;
  ratio?: number;
  readCycle?: string;
  remark?: string;
}

/** 改电表：只给要改的字段，没给的保持原值（命令层负责填旧值，不会把电价清空） */
export interface MeterUpdateInput {
  id: string;
  meterNo?: string;
  projectCode?: string;
  price?: number;
  ratio?: number;
  readCycle?: string;
  status?: string;
  remark?: string;
}

/** 一条读数（含录入时的快照：电价 / 倍率 / 分成比例，之后改电表不影响已录的期） */
export interface MeterReading {
  id: string;
  meterId: string;
  /** 账期 `YYYY-MM` */
  period: string;
  prevReading: number;
  currReading: number;
  priceSnapshot: number;
  ratioSnapshot: number;
  shareRatio: number;
  /** 这条读数自动生成的电费应收单；正常流程下必非空 */
  documentId: string | null;
  voucherId: number | null;
  note: string;
  createdAt: string;
  updatedAt: string;
}

export interface MeterReadingListResult {
  readings: MeterReading[];
}

/**
 * 录 / 改读数的结果：读数 + 视图派生的三个值。
 * `quantity`（电量）、`amountCents`（电费）、`shareCents`（分成）**全是后端
 * `v_meter_period` 的原值**，前端只格式化、不乘电价、不乘倍率、不算分成。
 */
export interface MeterReadingView {
  reading: MeterReading;
  quantity: number;
  amountCents: number;
  shareCents: number;
}

/** 读数列表筛选：四个条件全部在后端 SQL 下推，前端不做内存过滤、不截断 */
export interface MeterReadingFilter {
  meterId?: string;
  meterNo?: string;
  projectCode?: string;
  /** 账期区间起点（**含该月**），`YYYY-MM` */
  from?: string;
  /** 账期区间终点，**含该月**（与 `meter_period_list` 的 `to` 同语义；不要再自己加一个月） */
  to?: string;
  /** 单个账期（`YYYY-MM`，精确） */
  period?: string;
  limit?: number;
}

/**
 * 录 / 改写数入参（同表同月唯一，已存在则改）。
 *
 * **不要带 `price` / `ratio` / `shareRatio`**：三者是录入时的快照，只由电表与电站决定；
 * 后端见到这几个字段会直接报 `invalid_args` 并指路（改价请走 `meterUpdate`）。
 *
 * `prevReading` / `currReading` 自 t48 起**可选**：只改备注时两个都不传，
 * 后端按「不改读数」处理（已核销读数只能走这条路——金额锁死，改读数会被后端拒）。
 */
export interface MeterReadingUpsertInput {
  meterId: string;
  /** 账期 `YYYY-MM` */
  period: string;
  /** 上期读数；不传＝不改（只改备注时不要传） */
  prevReading?: number;
  /** 本期读数；不传＝不改（只改备注时不要传） */
  currReading?: number;
  /** **新建读数时必传**：电费单要挂在具体客户/单位上，服务层不给默认值；改已有读数不用传 */
  partyCode?: string;
  note?: string;
}

/**
 * 电表期间（`v_meter_period`）：电量 / 电费 / 分成三值都是视图原值。
 * P3 起是真数据（`bdfb39d` 前固定 `not_implemented`）。
 */
export interface MeterPeriodFilter {
  meterNo?: string;
  projectCode?: string;
  /** 账期起点（含所在月），`YYYY-MM` 或 `YYYY-MM-DD` */
  from?: string;
  /** 账期终点，**含该月**（`YYYY-MM` 视为整月含）——后端按整月口径收口，前端不再加一个月 */
  to?: string;
  /** 单个账期 `YYYY-MM`（与 from/to 二选一） */
  period?: string;
  limit?: number;
}

export interface MeterPeriodRow {
  meterNo: string;
  projectCode: string;
  period: string;
  prevReading: number;
  currReading: number;
  ratio: number;
  price: number;
  quantity: number;
  amountCents: number;
  shareRatio: number | null;
  shareCents: number;
}

export const api = {
  getAppInfo: () => invoke<AppInfo>("get_app_info"),
  /** 只读：本机同步状态与待处理队列；零网络、不触发任何同步或重试。 */
  wpsSyncStatus: () => invoke<WpsSyncStatus>("wps_sync_status"),
  /** 打开服务端上的文件/目录：网页版只能给出下载/预览地址，由浏览器接管 */
  openPath: (path: string) => openInBrowser(path),

  getConfig: () => invoke<AppConfig>("get_config"),
  saveConfig: (config: AppConfig) => invoke<AppConfig>("save_config", { config }),
  validateNamingTemplate: (template: string) =>
    invoke<string>("validate_naming_template", { template }),
  previewVoucherNo: (date?: string) => invoke<string>("preview_voucher_no", { date: date ?? "" }),

  listSecrets: () => invoke<SecretStatus[]>("list_secrets"),
  setSecret: (alias: string, value: string) => invoke<void>("set_secret", { alias, value }),
  deleteSecret: (alias: string) => invoke<boolean>("delete_secret", { alias }),

  listVouchers: (query: VoucherQuery) => invoke<VoucherListResult>("list_vouchers", { query }),
  getVoucher: (id: number) => invoke<VoucherDetail>("get_voucher", { id }),
  /** v0.9 编辑动线：同筛选/同排序下的相邻凭证与位置（「保存并下一张」用） */
  getVoucherNeighbor: (id: number, query: VoucherQuery) =>
    invoke<VoucherNeighbor>("get_voucher_neighbor", { id, query }),
  updateVoucher: (id: number, update: VoucherUpdate) =>
    invoke<Voucher>("update_voucher", { id, update }),
  /** 批量删除（单事务 + 附件文件清理），返回实际删除数 */
  deleteVouchers: (ids: number[]) => invoke<number>("delete_vouchers", { ids }),
  /** v0.7 B-1：批量状态流转（单事务逐张快照），返回实际变更数 */
  batchUpdateStatus: (ids: number[], status: VoucherStatus) =>
    invoke<number>("batch_update_status", { ids, status }),
  batchEdit: (ids: number[], patch: BatchEditPatch) => invoke<number>("batch_edit", { ids, patch }),
  voucherStats: () => invoke<VoucherStats>("voucher_stats"),

  monthlySummary: (months?: number) => invoke<MonthlySummary[]>("monthly_summary", { months }),

  /** v0.10：高频摘要（编辑页联想；自定义模板在 config.voucher.descriptionTemplates） */
  frequentDescriptions: (limit?: number) =>
    invoke<DescriptionRow[]>("frequent_descriptions", { limit }),
  /**
   * v0.16：单凭证疑似重复（保存后提示用）——同日期同金额、**尚未判定**的对端 + 证据。
   * 已判定（不是重复 / 已确认并删除）的对不再返回，故提示不会反复重现。
   */
  checkVoucherDuplicates: (id: number) =>
    invoke<DuplicateSuspect[]>("check_voucher_duplicates", { id }),

  // ---- v0.16：疑似重复处置闭环 ----
  /** 待核查队列：只含还有未判定对的组，组内对按置信度排序 */
  scanDuplicateReview: () => invoke<ReviewGroup[]>("scan_duplicate_review"),
  /** 待处理统计（侧栏徽标 / 仪表盘面板） */
  duplicatePendingSummary: () => invoke<PendingSummary>("duplicate_pending_summary"),
  /** 处置历史（新 → 旧；含被删凭证留痕） */
  listDuplicateDecisions: (limit?: number) =>
    invoke<DupDecision[]>("list_duplicate_decisions", { limit }),
  /** 判定"不是重复"（不动凭证，故不受封账限制）；返回处置记录 id */
  resolveDuplicatePair: (aId: number, bId: number, note?: string) =>
    invoke<number>("resolve_duplicate_pair", { aId, bId, note }),
  /** 确认重复：保留 keepId、删除 removeId（单事务留痕 + 删除）；返回删除数 */
  removeDuplicateVoucher: (keepId: number, removeId: number, note?: string) =>
    invoke<number>("remove_duplicate_voucher", { keepId, removeId, note }),

  // ---- v0.18：工作台（仪表盘）只读聚合 ----
  /**
   * 工作台概览：**统一窗口口径**（`dateFrom`/`dateTo` 为 `YYYY-MM-DD`，含端点；
   * 两端都给时才附上一等长窗口的金额/张数供算环比）。
   * `byStatus` 始终是窗口内的**完整构成**，不随 `status` 收窄（供堆叠条展示）。
   */
  dashboardOverview: (
    dateFrom?: string | null,
    dateTo?: string | null,
    status?: VoucherStatus | null,
  ) => invoke<DashboardOverview>("dashboard_overview", { dateFrom, dateTo, status }),
  /** 待办与健康度：待识别 / 未填金额 / 陈旧草稿 / 未封账往月 / 备份新鲜度 / 疑似重复 */
  dashboardTodos: () => invoke<DashboardTodos>("dashboard_todos"),
  /** 疑似重复**轻量**计数（徽标 / 待办卡）：不构造队列，口径与核查队列一致 */
  duplicatePendingCount: () => invoke<DupPendingCount>("duplicate_pending_count"),
  /** v0.22.3：数据健康（洞察页卡片）——无图 / 待识别 / 未被佐证，均可下钻资料库同名筛选 */
  dataHealth: () => invoke<DataHealth>("data_health"),
  /** 按当前筛选只取凭证 id（列表页「按筛选全选 N 条」的跨页选择集；顺序同列表） */
  listVoucherIds: (query: VoucherQuery) => invoke<number[]>("list_voucher_ids", { query }),
  /** v0.18：月度透视（dim = counterparty | tag；每月前 perMonth 个键，按金额倒序） */
  monthlyBreakdown: (
    dateFrom?: string | null,
    dateTo?: string | null,
    dim?: "counterparty" | "tag",
    perMonth?: number,
  ) => invoke<BreakdownRow[]>("monthly_breakdown", { dateFrom, dateTo, dim, perMonth }),
  /** v0.18：导出覆盖度（已导出 / 从未导出 + 格式分布） */
  exportCoverage: (dateFrom?: string | null, dateTo?: string | null) =>
    invoke<ExportCoverage>("export_coverage", { dateFrom, dateTo }),
  /** v0.18：存储占用（原图体积走 SQL） */
  storageUsage: () => invoke<StorageUsage>("storage_usage"),
  /** v0.11：会计期间锁（period = YYYY-MM；锁定月凭证禁止增删改） */
  listPeriodLocks: () => invoke<PeriodLock[]>("list_period_locks"),
  lockPeriod: (period: string) => invoke<void>("lock_period", { period }),
  unlockPeriod: (period: string) => invoke<void>("unlock_period", { period }),

  /** v0.11：年度汇总（该自然年 12 个月，空月补零） */
  yearlySummary: (year: number) => invoke<MonthlySummary[]>("yearly_summary", { year }),

  /** v0.7 R-1：Top 对方账户（months=0 全部历史；limit 默认 10）。
      2026-10-16 起可传 `dateFrom`/`dateTo` 日期闭区间（洞察页时间窗）——给了区间就以区间为准 */
  topCounterparties: (
    months?: number,
    limit?: number,
    dateFrom?: string | null,
    dateTo?: string | null,
  ) => invoke<CounterpartyRow[]>("top_counterparties", { months, limit, dateFrom, dateTo }),
  tagStats: (months?: number, limit?: number, dateFrom?: string | null, dateTo?: string | null) =>
    invoke<TagRow[]>("tag_stats", { months, limit, dateFrom, dateTo }),

  getRecoveryReport: () => invoke<RecoveryReport>("get_recovery_report"),

  searchVouchers: (keyword: string, filters?: SearchFilters, limit?: number) =>
    invoke<SearchHit[]>("search_vouchers", { keyword, filters: filters ?? null, limit }),

  /** 浏览器选图并导入（一次上传即入库）。null = 用户取消 */
  pickAndImport: (runOcr: boolean) => webPickAndImport(runOcr),
  /** 浏览器选图更换凭证图片（换图不换卡）。null = 用户取消 */
  pickAndReplaceImage: (voucherId: number) => webPickAndReplaceImage(voucherId),
  /** 附件绝对路径（打开原图用） */
  attachmentAbsPath: (id: number) => invoke<string>("attachment_abs_path", { id }),
  /** v0.12：手动裁剪/旋转（旋转→裁剪→覆盖写增强版；原图不动）。rect 为旋转后图像像素坐标 */
  cropAttachment: (
    attachmentId: number,
    rect: { x: number; y: number; w: number; h: number },
    rotationDeg: number,
  ) => invoke<Attachment>("crop_attachment", { attachmentId, rect, rotationDeg }),
  /** v0.13：选账单 CSV → 对账（只读匹配；报告自动落 exports/）。null = 用户取消 */
  pickAndReconcile: () => webPickAndReconcile(),
  /**
   * 台账清单（收款/付款/计提 CSV）导入为凭证：ledger_ref 幂等，坏行记错误不中断。
   * dryRun 只统计不落库。路径由调用方给出（CLI 侧选文件）。
   */
  importLedgerCsv: (csvPath: string, kind: LedgerKindName, dryRun = false) =>
    invoke<ImportSummary>("cli_import_ledger", { args: { csvPath, kind, dryRun } }),
  /** 待归档的台账凭证（长期挂着缺附件的清单） */
  listPendingLedger: () => invoke<PendingLedgerItem[]>("cli_list_pending"),

  // ---- 台账（数据页「导入批次」视图的「导入台账 CSV」入口）：选 CSV → 预演 → 写入 → 补附件 → 已入账 ----
  /** 选一份台账清单 CSV（浏览器选文件 → stage 到服务端）。null = 用户取消 */
  pickLedgerCsv: () => webPickLedgerCsv(),
  /** 给**已有**凭证挂一张票据（台账凭证补附件）。null = 用户取消 */
  pickAndAttachImage: (voucherId: number, runOcr = true) =>
    webPickAndAttachImage(voucherId, runOcr),
  /** 台账概览：待补附件 / 待入账 / 有效批次 */
  // ---- 批一：七类单据声明 + 主数据（往来对象 / 项目） ----
  /** 七类单据的展示名/必填/显示列/命名模板（唯一真源在 Rust，前端只读） */
  docKindList: () => invoke<DocKindList>("doc_kind_list"),
  counterpartyList: (opts?: { kind?: "customer" | "supplier"; includeInactive?: boolean }) =>
    invoke<Counterparty[]>("counterparty_list", {
      kind: opts?.kind ?? null,
      includeInactive: opts?.includeInactive ?? false,
    }),
  counterpartyCreate: (input: CounterpartyInput) =>
    invoke<Counterparty>("counterparty_create", { ...input }),
  counterpartyUpdate: (id: string, input: CounterpartyInput) =>
    invoke<Counterparty>("counterparty_update", { id, ...input }),
  counterpartyDeactivate: (id: string) => invoke<Counterparty>("counterparty_deactivate", { id }),
  counterpartyActivate: (id: string) => invoke<Counterparty>("counterparty_activate", { id }),
  projectList: (opts?: { includeInactive?: boolean }) =>
    invoke<Project[]>("project_list", { includeInactive: opts?.includeInactive ?? false }),
  projectCreate: (input: ProjectInput) => invoke<Project>("project_create", { ...input }),
  projectUpdate: (id: string, input: ProjectInput) =>
    invoke<Project>("project_update", { id, ...input }),
  projectDeactivate: (id: string) => invoke<Project>("project_deactivate", { id }),
  projectActivate: (id: string) => invoke<Project>("project_activate", { id }),

  // ---- P1：核销三表（单据 / 收付款 / 核销）+ 往来与项目主数据 ----
  /**
   * 单据列表。筛选字段平铺传给 `document_list`（该命令的 args 就是 `DocumentFilter`）。
   * 返回项带现算的 `statusCode` / `unsettledCents`，前端不要自己算阈值。
   */
  documentList: (filter?: DocumentFilter) => invoke<DocumentView[]>("document_list", { ...filter }),
  /** 单据详情：本体 + 状态 + 核销明细（核销台取核销行 id 用） */
  documentGet: (id: string) => invoke<DocumentDetail>("document_get", { id }),
  documentCreate: (input: DocumentInput) => invoke<DocumentDetail>("document_create", { ...input }),
  documentUpdate: (id: string, input: DocumentInput) =>
    invoke<DocumentDetail>("document_update", { id, ...input }),
  /**
   * 只改调整额（窄入口）：只发 `{id, adjCents, adjReason}`，不抄整份字段。
   * 返回与 `document_update` 同样的「详情」形状（单据 + 现算未结 + 状态 + 核销明细）；
   * 同一次操作里不要顺手改别的列（服务层只写 `adj_cents` / `adj_reason` / `updated_at`）。
   */
  documentUpdateAdj: (input: DocumentAdjInput) =>
    invoke<DocumentDetail>("document_update_adj", { ...input }),
  /** 只要状态（比整单详情轻） */
  documentStatus: (id: string) => invoke<DocumentStatusView>("document_status", { id }),
  /**
   * 批量取单据状态（#110）：数据页只问当前页那几十张凭证，不再拉全表 500 条自建索引。
   * 上限 1000 张/次（服务端硬校验，超了报错而不是静默截断）。
   */
  documentStatusBulk: (voucherIds: number[]) =>
    invoke<DocumentStatusBulk>("document_status_bulk", { voucherIds }),
  paymentList: (filter?: PaymentFilter) => invoke<PaymentView[]>("payment_list", { ...filter }),
  /** 录一笔收付款；`allocations` 非空时在同一事务里逐笔核销 */
  paymentCreate: (input: PaymentInput, allocations: AllocationInput[] = []) =>
    invoke<PaymentWithSettlements>("payment_create", { ...input, allocations }),
  /** 核销一笔：把某笔收付款的金额分核到某张单据 */
  settlementCreate: (input: {
    documentId: string;
    paymentId: string;
    amountCents: number;
    note?: string;
  }) => invoke<Settlement>("settlement_create", { ...input }),
  /** 反核销（硬删核销行 + 审计日志），返回单据回到的状态 */
  settlementDelete: (id: string, reason = "") =>
    invoke<DocumentStatusView>("settlement_delete", { id, reason }),
  partyList: (opts?: { category?: string; includeInactive?: boolean }) =>
    invoke<Party[]>("party_list", {
      category: opts?.category ?? null,
      includeInactive: opts?.includeInactive ?? false,
    }),
  partyCreate: (input: PartyInput) => invoke<Party>("party_create", { ...input }),
  /** 预览下一个往来编码（提交时服务层再算一次，以服务层为准） */
  partyNextCode: (category: string) => invoke<{ code: string }>("party_next_code", { category }),
  projectMasterList: (opts?: { type?: string; includeInactive?: boolean }) =>
    invoke<ProjectMaster[]>("project_master_list", {
      type: opts?.type ?? null,
      includeInactive: opts?.includeInactive ?? false,
    }),
  projectMasterCreate: (input: ProjectMasterInput) =>
    invoke<ProjectMaster>("project_master_create", { ...input }),
  /** 改项目主数据（P4-1）：未传的字段保留原值；`""` 表示清空 */
  projectMasterUpdate: (input: ProjectUpdateInput) =>
    invoke<ProjectMaster>("project_master_update", { ...input }),
  /** 幂等导入 137 条种子（parties 74 + projects 63）；二跑返回 0 / 0 */
  partySeedApply: () => invoke<SeedApplyResult>("party_seed_apply"),

  // ---- P2 聚合视图（核算）：四条只读聚合 + 白名单下发 ----
  counterpartyArapList: (filter: ArapFilter = {}) =>
    invoke<ArapRow[]>("counterparty_arap_list", { ...filter }),
  projectPlList: (filter: PlFilter = {}) => invoke<PlRow[]>("project_pl_list", { ...filter }),
  stationCashList: (filter: StationFilter = {}) =>
    invoke<StationRow[]>("station_cash_list", { ...filter }),
  aggregateTotals: () => invoke<AggregateTotals>("aggregate_totals", {}),
  /** 往来类别字典（11 项 `{code,label}`，真源 Rust `parties::CATEGORIES`） */
  partyCategoryList: () => invoke<DictOption[]>("party_category_list", {}),
  /** 项目类型字典（7 项 `{code,label}`，真源 Rust `projects::TYPES`） */
  projectTypeList: () => invoke<DictOption[]>("project_type_list", {}),
  /** 业务类型 / 库存子类型白名单（真源在 Rust `schema.rs`，前端不手抄） */
  bizTypeList: () => invoke<BizTypeList>("biz_type_list", {}),
  /**
   * 台账粘贴模板：`table='documents'` 出 T1（3 单据）、`'payments'` 出 T2（4 资金流水）。
   * 不传 `ids` 取全部（服务端上限 2000 行，超了报错不截断）；传空数组是非法入参。
   * 有问题时整批不导出（返回里没有 `tsv`），界面按 `problems` 逐条提示。
   */
  pasteRender: (input: PasteRenderInput) => invoke<PasteRenderResult>("paste_render", { ...input }),

  // ---- P3：电表与电费读数（电量 / 电费 / 分成只在 `v_meter_period` 里算，前端不重算） ----
  /** 电表列表：`readingCount` / `lastPeriod` 由服务层一条聚合给出（无 N+1） */
  meterList: (filter: MeterListFilter = {}) => invoke<MeterListResult>("meter_list", { ...filter }),
  meterCreate: (input: MeterInput) => invoke<Meter>("meter_create", { ...input }),
  /** 改电表：只传要改的字段（没传的由命令层填旧值，不会把电价/状态清空） */
  meterUpdate: (input: MeterUpdateInput) => invoke<Meter>("meter_update", { ...input }),
  /** 停用：写 `status='inactive'`，不物理删（历史读数与它开的电费单还挂着） */
  meterDeactivate: (id: string) => invoke<Meter>("meter_deactivate", { id }),
  /** 读数列表：电表/电站/账期/区间四个条件全在后端下推，前端不再过滤 */
  meterReadingList: (filter: MeterReadingFilter = {}) =>
    invoke<MeterReadingListResult>("meter_reading_list", { ...filter }),
  /** 录 / 改读数：同一事务里开电费应收单并回填 `documentId`（前端不建单、不拼金额） */
  meterReadingUpsert: (input: MeterReadingUpsertInput) =>
    invoke<MeterReadingView>("meter_reading_upsert", { ...input }),
  /** 删读数：未核销会连它生成的单据一起删；已核销后端拒绝（原文透出，不要自己改文案） */
  meterReadingDelete: (id: string) =>
    invoke<{ deleted: boolean; id: string }>("meter_reading_delete", { id }),
  /** 电表期间（真数据）：一行一期，电量/电费/分成都是 `v_meter_period` 原值 */
  meterPeriodList: (filter: MeterPeriodFilter = {}) =>
    invoke<MeterPeriodRow[]>("meter_period_list", { ...filter }),

  // ---- v0.26 Center：台账字段与会计投影 ----
  getBizFields: (voucherId: number) => invoke<BizDetail>("get_biz_fields", { voucherId }),
  /**
   * 批三：一页一次批量取台账字段（t40 `biz_fields_batch`，上限 500）。
   * 返回 map 的 key 是 voucher id 的**字符串**形式（Rust `HashMap<i64, _>` 序列化如此）。
   */
  bizFieldsBatch: (ids: number[]) => invoke<BizDetailMap>("biz_fields_batch", { ids }),
  saveBizFields: (voucherId: number, fields: BizFields) =>
    invoke<BizDetail>("save_biz_fields", { voucherId, fields }),
  applyArchiveName: (voucherId: number) =>
    invoke<ArchiveApplied>("apply_archive_name", { voucherId }),
  glBuildPeriod: (period: string) => invoke<PeriodPlan>("gl_build_period", { period }),
  glPostPeriod: (period: string) => invoke<PostResult>("gl_post_period", { period }),
  glListEntries: (period: string) => invoke<GlEntry[]>("gl_list_entries", { period }),
  glExportKis: (period: string) => invoke<string>("gl_export_kis", { period }),
  glExportCopySheet: (period: string) => invoke<string>("gl_export_copy_sheet", { period }),
  glExportV5Entries: (period: string) => invoke<string>("gl_export_v5_entries", { period }),
  glListCategoryMaps: () => invoke<CategoryMap[]>("gl_list_category_maps"),
  glUpsertCategoryMap: (map: CategoryMap) =>
    invoke<{ ok: boolean }>("gl_upsert_category_map", { map }),
  glListAccountMaps: () => invoke<AccountMap[]>("gl_list_account_maps"),
  glUpsertAccountMap: (map: AccountMap) =>
    invoke<{ ok: boolean }>("gl_upsert_account_map", { map }),
  glListPeriods: () => invoke<PeriodRow[]>("gl_list_periods"),
  glSetPeriodStatus: (period: string, status: "open" | "closed") =>
    invoke<{ ok: boolean }>("gl_set_period_status", { period, status }),

  ledgerCounts: () => invoke<LedgerCounts>("ledger_counts"),
  /** M4：台账导出 CSV ↔ 凭证库逐条比对（只读） */
  ledgerCheck: (csvPath: string, toleranceCents?: number) =>
    invoke<CheckReport>("ledger_check", { csvPath, toleranceCents }),
  /** P6：单据 / 流水两域对账（颜色、计数、范围说明全部由后端给） */
  reconCompare: (input: { scope: ReconScope; csvPath: string; toleranceCents?: number }) =>
    invoke<ReconReport>("recon_compare", { ...input }),
  /**
   * P6：把 WPS 回读的台账编号认领到单据 / 流水。
   * `dryRun: true` 走同一套判定但回滚事务——预演不写库，界面上「确认认领」必须先预演。
   */
  reconClaim: (input: { scope: ReconScope; dryRun?: boolean }) =>
    invoke<ClaimOutcome>("recon_claim", { ...input }),
  /** 月册：只算页数/体积，不产文件 */
  albumPlan: (input: AlbumBuildInput) => invoke<AlbumPlan>("album_plan", { ...input }),
  /** 月册：真产一本 PDF 到导出目录（同名覆盖，文件名后端按月固定） */
  albumBuild: (input: AlbumBuildInput) => invoke<AlbumBuilt>("album_build", { ...input }),
  /** M4：把差异表导成 CSV，返回落盘路径 */
  ledgerCheckExport: (csvPath: string, toleranceCents?: number) =>
    invoke<string>("ledger_check_export", { csvPath, toleranceCents }),
  /** 台账凭证列表（按阶段） */
  listLedgerItems: (stage: LedgerStage) => invoke<LedgerItem[]>("list_ledger_items", { stage }),
  /** 导入批次列表（新的在前） */
  listImportBatches: (limit?: number) => invoke<ImportBatch[]>("list_import_batches", { limit }),
  /** 撤销一批导入：只删「未补附件、未导出/归档」的凭证，其余保留并说明原因 */
  undoImportBatch: (batchId: number) => invoke<UndoBatchResult>("undo_import_batch", { batchId }),
  /** 勾 / 取消「已入账」（人工确认在金蝶入过账） */
  setLedgerBooked: (voucherId: number, booked: boolean) =>
    invoke<void>("set_ledger_booked", { voucherId, booked }),
  /** 识别附件并自动填单（只填空字段）；附件可能被语义化重命名，返回整份凭证详情供刷新 */
  runOcr: (attachmentId: number) => invoke<VoucherDetail>("run_ocr", { attachmentId }),
  /** v0.7 S-2：OCR 字段提取预览（只读） */
  ocrPreviewFields: (attachmentId: number) =>
    invoke<ExtractedFields>("ocr_preview_fields", { attachmentId }),
  runOcrPending: (limit?: number) => invoke<number>("run_ocr_pending", { limit }),
  /** 最近一次 OCR 的实际引擎 / 云端失败原因 */
  ocrHealth: () => invoke<OcrHealth>("ocr_health"),

  /** v0.10：表格式导出（Excel / CSV；列：凭证号/日期/摘要/对方/金额/状态/标签/备注 + 合计行） */
  packBuild: (voucherIds: number[], kind: PackKind) =>
    invoke<PackResult>("pack_build", { voucherIds, kind }),

  /**
   * 批四-B：导出可选带上筛选（`filter`）。语义由服务端定（t45 `resolve_filtered_ids`）：
   * - `voucherIds` 为空 = 导出**全部**筛选结果；
   * - `voucherIds` 非空 = 只导出「选中 ∩ 筛选」——筛选是安全边界，选中列表绕不过它。
   * 所以「导出条数与列表总数一致」靠的是同一个 filter 同时喂给列表与导出，前端不再自己筛。
   */
  exportTable: (voucherIds: number[], format: TableFormat, filter?: VoucherQuery | null) =>
    invoke<ExportBatch>("export_table", { voucherIds, format, filter: filter ?? null }),
  /** v0.9 导出历史反查：批次包含的凭证（按导出时排序；已删除的跳过） */
  exportBatchVouchers: (batchId: number) => invoke<Voucher[]>("export_batch_vouchers", { batchId }),
  /** v0.8：按天日报 PDF（每天一个批次） */
  /** 批四-B：同 `exportTable` 的 `filter` 口径（按天日报也走服务端筛选） */
  exportPdfDaily: (voucherIds: number[], options?: ExportOptions, filter?: VoucherQuery | null) =>
    invoke<ExportBatch[]>("export_pdf_daily", { voucherIds, options, filter: filter ?? null }),
  listExportBatches: (limit?: number) => invoke<ExportBatch[]>("list_export_batches", { limit }),

  runBackup: () => invoke<BackupInfo>("run_backup"),
  listBackups: () => invoke<BackupInfo[]>("list_backups"),
  inspectBackup: (path: string) => invoke<RestoreSummary>("inspect_backup", { path }),
  /** v0.9 导出完整备份：快照 + 附件包合成单个全量 zip 落入 backups/（供拷走），返回路径 */
  exportFullBackup: (path: string) => invoke<string>("export_full_backup", { path }),
  restoreBackup: (path: string) => invoke<RestoreSummary>("restore_backup", { path }),
  drillBackup: (path?: string) => invoke<DrillReport>("drill_backup", { path: path ?? null }),
  uploadBackup: (path: string) => invoke<void>("upload_backup", { path }),
  testWebdav: () => invoke<number>("test_webdav"),
  listWebdavBackups: () => invoke<WebdavBackupRow[]>("list_webdav_backups"),
  downloadWebdavBackup: (fileName: string) =>
    invoke<string>("download_webdav_backup", { fileName }),

  /**
   * v0.22：新建「说明条目」（**无图凭证**：说明 / 备忘 / 原始凭证分割单）。
   * 导入路径刻意不留空卡，所以"没有图片的凭证"只能由用户从这里显式创建。
   */
  createMemoVoucher: (newVoucher: NewVoucherInput) =>
    invoke<Voucher>("create_memo_voucher", { newVoucher }),

  /**
   * v0.27：建条目 + 必填凭证。网页端先 `uploadStage` 拿服务端路径，再走这一条写路径。
   */
  createRecordWithAttachment: (newVoucher: NewVoucherInput, paths: string[], runOcr = true) =>
    invoke<VoucherDetail>("create_record_with_attachment", { newVoucher, paths, runOcr }),
  /** v0.27：网页端 stage 上传，返回服务端临时路径 */
  uploadStage: async (files: File[]): Promise<string[]> => {
    const out = (await uploadFiles(files, { mode: "stage" })) as { paths?: string[] };
    return out.paths ?? [];
  },

  // ---- v0.22 凭证关联 / 事项组（都不改金额合计口径）----
  linkVouchers: (aId: number, bId: number, kind: VoucherLinkKind, note?: string) =>
    invoke<VoucherLink>("link_vouchers", { aId, bId, kind, note }),
  unlinkVouchers: (aId: number, bId: number, kind: VoucherLinkKind) =>
    invoke<boolean>("unlink_vouchers", { aId, bId, kind }),
  listVoucherLinks: (voucherId: number) =>
    invoke<LinkedVoucher[]>("list_voucher_links", { voucherId }),
  listVoucherLinkEvents: (voucherId: number) =>
    invoke<VoucherLinkEvent[]>("list_voucher_link_events", { voucherId }),
  createVoucherGroup: (title: string, note?: string) =>
    invoke<VoucherGroup>("create_voucher_group", { title, note }),
  addVouchersToGroup: (groupId: number, voucherIds: number[]) =>
    invoke<VoucherGroup>("add_vouchers_to_group", { groupId, voucherIds }),
  removeVoucherFromGroup: (groupId: number, voucherId: number) =>
    invoke<VoucherGroup>("remove_voucher_from_group", { groupId, voucherId }),
  voucherGroupsOf: (voucherId: number) =>
    invoke<VoucherGroup[]>("voucher_groups_of", { voucherId }),
  listVoucherGroups: () => invoke<VoucherGroup[]>("list_voucher_groups"),
  deleteVoucherGroup: (groupId: number) => invoke<boolean>("delete_voucher_group", { groupId }),
  /** 列表徽标：一页凭证的关系计数（explains / detail / 所属组数），一次查询不 N+1 */
  voucherLinkCounts: (voucherIds: number[]) =>
    invoke<VoucherLinkCount[]>("voucher_link_counts", { voucherIds }),
  listVoucherGroupEvents: (groupId: number) =>
    invoke<VoucherGroupEvent[]>("list_voucher_group_events", { groupId }),
};

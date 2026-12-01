export type PageKey =
  | "workbench"
  | "documents"
  | "funds"
  | "parties"
  | "projects"
  | "meters"
  | "accounting"
  | "settings";

export type DocKind = "invoice" | "contract" | "receipt" | "statement" | "note" | "split" | "other";
export type Direction = "receivable" | "payable" | "stock" | "none";
export type DocStatus = "draft" | "reviewed" | "archived" | "voided";
export type SettlementStatus = "未结清" | "已结清" | "多收待处理" | "待抹零";
export type GlStatus = "未记账" | "已记账";
export type PaymentDirection = "in" | "out";
export type AllocationStatus = "未核销" | "部分核销" | "已核销";
export type JournalStatus = "draft" | "posted" | "voided";
export type PeriodStatus = "open" | "closed";

export type DocumentRow = {
  id: number;
  docNo: string;
  docDate: string;
  period: string;
  docKind: DocKind;
  direction: Direction;
  bizType: string;
  dest: "" | "out" | "in" | "company";
  partyNo: string;
  partyName: string;
  projectNo: string;
  projectName: string;
  amountCents: number;
  adjCents: number;
  adjReason: string;
  netCents: number;
  settledCents: number;
  unsettledCents: number;
  settlementStatus: SettlementStatus;
  summary: string;
  materialName: string;
  quantity: number;
  unit: string;
  ticketType: string;
  invoiceNo: string;
  invoiceDate: string;
  status: DocStatus;
  bizDomain: string;
  archiveName: string;
  namedAt: string;
  pageCount: number;
  attachmentCount: number;
  ocrStatus: "pending" | "running" | "done" | "failed";
  glStatus: GlStatus;
  journalNo: string;
  source: "manual" | "ocr" | "import";
  importBatchNo: string;
  note: string;
  createdAt: string;
  updatedAt: string;
};

export type PaymentRow = {
  id: number;
  paymentNo: string;
  direction: PaymentDirection;
  payDate: string;
  period: string;
  account: string;
  amountCents: number;
  allocatedCents: number;
  unallocatedCents: number;
  allocationStatus: AllocationStatus;
  partyNo: string;
  partyName: string;
  projectNo: string;
  projectName: string;
  archiveStatus: "未归档" | "已归档";
  note: string;
};

export type SettlementRow = {
  settlementNo: string;
  seq: number;
  documentNo: string;
  paymentNo: string;
  amountCents: number;
  period: string;
  voidedAt: string;
};

export type PartyRow = {
  partyNo: string;
  code: string;
  name: string;
  category: string;
  roles: string[];
  taxNo: string;
  contact: string;
  phone: string;
  receivableCents: number;
  receivedCents: number;
  payableCents: number;
  paidCents: number;
  netCents: number;
  status: "active" | "inactive";
  projects: number;
};

export type ProjectRow = {
  projectNo: string;
  code: string;
  name: string;
  type: string;
  year: number;
  customer: string;
  capacityKw: number;
  contractAmountCents: number;
  revenueCents: number;
  costCents: number;
  grossCents: number;
  investmentCents: number;
  recoveryRate: number;
  status: "active" | "inactive";
};

export type MeterRow = {
  meterNo: string;
  meterName: string;
  projectNo: string;
  projectName: string;
  price: number;
  ratio: number;
  lastPeriod: string;
  energyKwh: number;
  feeCents: number;
  shareRatio: number;
  varianceCents: number;
  status: "active" | "inactive";
};

export type JournalLine = {
  accountCode: string;
  accountName: string;
  debitCents: number;
  creditCents: number;
  summary: string;
};

export type JournalRow = {
  journalNo: string;
  voucherDate: string;
  period: string;
  summary: string;
  status: JournalStatus;
  lines: JournalLine[];
  links: { type: "document" | "payment"; no: string }[];
};

export type TrialRow = {
  accountCode: string;
  accountName: string;
  openingDebitCents: number;
  openingCreditCents: number;
  debitCents: number;
  creditCents: number;
  closingDebitCents: number;
  closingCreditCents: number;
};

export type PeriodRow = {
  period: string;
  start: string;
  end: string;
  status: PeriodStatus;
  journalCount: number;
  debitCents: number;
  creditCents: number;
  balanced: boolean;
};

export type ColumnKey = keyof DocumentRow;

export type ColumnDef = {
  key: keyof DocumentRow;
  label: string;
  width: number;
  kind:
    | "text"
    | "number"
    | "date"
    | "select"
    | "status"
    | "settlement"
    | "gl"
    | "attachment"
    | "readonly";
  align?: "left" | "right";
  options?: string[];
  fixed?: boolean;
};

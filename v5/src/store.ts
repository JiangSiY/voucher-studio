import { computed, reactive, ref } from "vue";
import {
  BIZ_TYPES,
  DEST_OPTIONS,
  DIRECTION_OPTIONS,
  DOC_KIND_OPTIONS,
  DOC_STATUS_META,
  PAYMENT_STATUS_META,
  SETTLEMENT_META,
} from "./data";
import type {
  AllocationStatus,
  Direction,
  DocKind,
  DocumentRow,
  JournalRow,
  MeterRow,
  PartyRow,
  PaymentRow,
  PeriodRow,
  ProjectRow,
  SettlementRow,
  SettlementStatus,
  TrialRow,
} from "./types";

type BootstrapPayload = {
  documents: DocumentRow[];
  documentTotal?: number;
  payments: PaymentRow[];
  settlements: SettlementRow[];
  parties: PartyRow[];
  projects: ProjectRow[];
  meters: MeterRow[];
  journals: JournalRow[];
  trialBalance: TrialRow[];
  periods: PeriodRow[];
};

export const documents = reactive<DocumentRow[]>([]);
export const payments = reactive<PaymentRow[]>([]);
export const settlements = reactive<SettlementRow[]>([]);
export const parties = reactive<PartyRow[]>([]);
export const projects = reactive<ProjectRow[]>([]);
export const meters = reactive<MeterRow[]>([]);
export const journals = reactive<JournalRow[]>([]);
export const trialBalance = reactive<TrialRow[]>([]);
export const periods = reactive<PeriodRow[]>([]);

export const globalQuery = ref("");
export const fundsTab = ref<"payments" | "settle" | "unallocated">("payments");
export const accountingTab = ref<"trial" | "journals" | "accounts" | "periods">("trial");
export const openDocumentNo = ref<string | null>(null);
export const toast = ref("");
export const loading = ref(true);
export const loadError = ref("");

function currentPeriod(): string {
  const now = new Date();
  return `${now.getFullYear()}-${String(now.getMonth() + 1).padStart(2, "0")}`;
}

export const activePeriod = ref(currentPeriod());
export const periodOptions = computed(() => {
  const values = new Set(periods.map((item) => item.period));
  values.add(activePeriod.value);
  return [...values].sort((a, b) => b.localeCompare(a));
});

let toastTimer: number | undefined;

export function showToast(message: string): void {
  toast.value = message;
  if (toastTimer) window.clearTimeout(toastTimer);
  toastTimer = window.setTimeout(() => {
    toast.value = "";
  }, 2200);
}

async function request<T>(path: string, init?: RequestInit): Promise<T> {
  const response = await fetch(path, {
    credentials: "same-origin",
    headers: { "content-type": "application/json", ...(init?.headers ?? {}) },
    ...init,
  });
  if (!response.ok) {
    let message = `${response.status} ${response.statusText}`;
    try {
      const payload = (await response.json()) as { message?: string; code?: string };
      message = payload.message ?? payload.code ?? message;
    } catch {
      // keep HTTP status
    }
    throw new Error(message);
  }
  return (await response.json()) as T;
}

function replace<T>(target: T[], items: T[]): void {
  target.splice(0, target.length, ...items);
}

export async function loadAll(period = activePeriod.value): Promise<void> {
  activePeriod.value = period;
  loading.value = true;
  loadError.value = "";
  try {
    const data = await request<BootstrapPayload>(
      `/api/bootstrap?period=${encodeURIComponent(period)}`,
    );
    replace(documents, data.documents);
    const total = data.documentTotal ?? data.documents.length;
    let page = 1;
    while (documents.length < total && page < 200) {
      page += 1;
      const next = await request<{ items: DocumentRow[]; total: number }>(
        `/api/documents?page=${page}&pageSize=200`,
      );
      if (!next.items.length) break;
      documents.push(...next.items);
    }
    replace(payments, data.payments);
    replace(settlements, data.settlements);
    replace(parties, data.parties);
    replace(projects, data.projects);
    replace(meters, data.meters);
    replace(journals, data.journals);
    replace(trialBalance, data.trialBalance);
    replace(periods, data.periods);
  } catch (error) {
    loadError.value = error instanceof Error ? error.message : String(error);
    throw error;
  } finally {
    loading.value = false;
  }
}

export async function setPeriod(period: string): Promise<void> {
  if (!/^\d{4}-\d{2}$/.test(period)) return;
  activePeriod.value = period;
  await loadAll(period);
}

export function formatMoney(cents: number): string {
  return `¥${(cents / 100).toLocaleString("zh-CN", {
    minimumFractionDigits: 2,
    maximumFractionDigits: 2,
  })}`;
}

export function formatCompactMoney(cents: number): string {
  if (Math.abs(cents) >= 100000000) return `¥${(cents / 100000000).toFixed(2)} 亿`;
  if (Math.abs(cents) >= 1000000) return `¥${(cents / 1000000).toFixed(1)} 万`;
  return formatMoney(cents);
}

export function docKindLabel(value: DocKind): string {
  return DOC_KIND_OPTIONS.find((item) => item.value === value)?.label ?? value;
}

export function directionLabel(value: Direction): string {
  return DIRECTION_OPTIONS.find((item) => item.value === value)?.label ?? value;
}

export function destLabel(value: DocumentRow["dest"]): string {
  return DEST_OPTIONS.find((item) => item.value === value)?.label ?? "不适用";
}

export function docKindCode(label: string): DocKind {
  return DOC_KIND_OPTIONS.find((item) => item.label === label)?.value ?? "other";
}

export function directionCode(label: string): Direction {
  return DIRECTION_OPTIONS.find((item) => item.label === label)?.value ?? "none";
}

export function destCode(label: string): DocumentRow["dest"] {
  return (DEST_OPTIONS.find((item) => item.label === label)?.value ?? "") as DocumentRow["dest"];
}

export function docStatusMeta(status: DocumentRow["status"]) {
  return DOC_STATUS_META[status];
}

export function settlementMeta(status: SettlementStatus) {
  return SETTLEMENT_META[status] ?? { cls: "is-open" };
}

export function paymentStatusMeta(status: AllocationStatus) {
  return PAYMENT_STATUS_META[status] ?? { cls: "is-open" };
}

export function settlementStatusOf(doc: DocumentRow): SettlementStatus {
  if (doc.direction !== "receivable" && doc.direction !== "payable") return "已结清";
  if (doc.unsettledCents === 0) return "已结清";
  if (doc.unsettledCents < 0) return "多收待处理";
  if (Math.abs(doc.unsettledCents) <= 200) return "待抹零";
  return "未结清";
}

export function recomputeDocument(doc: DocumentRow): void {
  doc.netCents = doc.amountCents - doc.adjCents;
  doc.unsettledCents = doc.netCents - doc.settledCents;
  doc.settlementStatus = settlementStatusOf(doc);
  doc.glStatus = doc.journalNo ? "已记账" : "未记账";
}

export function findDocument(docNo: string): DocumentRow | undefined {
  return documents.find((item) => item.docNo === docNo);
}

export function findPayment(paymentNo: string): PaymentRow | undefined {
  return payments.find((item) => item.paymentNo === paymentNo);
}

export function paymentCandidates(paymentNo: string): DocumentRow[] {
  const payment = findPayment(paymentNo);
  if (!payment) return [];
  const targetDirection = payment.direction === "in" ? "receivable" : "payable";
  return documents
    .filter(
      (doc) =>
        doc.direction === targetDirection && doc.unsettledCents > 0 && doc.status !== "voided",
    )
    .sort((a, b) => {
      const aSame = a.partyNo === payment.partyNo ? 1 : 0;
      const bSame = b.partyNo === payment.partyNo ? 1 : 0;
      if (aSame !== bSame) return bSame - aSame;
      const aProject = a.projectNo === payment.projectNo ? 1 : 0;
      const bProject = b.projectNo === payment.projectNo ? 1 : 0;
      if (aProject !== bProject) return bProject - aProject;
      if (a.docDate !== b.docDate) return a.docDate.localeCompare(b.docDate);
      return b.unsettledCents - a.unsettledCents;
    });
}

export async function createSettlement(
  paymentNo: string,
  allocations: { docNo: string; amountCents: number }[],
): Promise<{ ok: true } | { ok: false; message: string }> {
  const payment = findPayment(paymentNo);
  if (!payment) return { ok: false, message: "流水不存在" };
  if (payment.unallocatedCents <= 0) return { ok: false, message: "该流水已核销完" };
  const total = allocations.reduce((sum, item) => sum + item.amountCents, 0);
  if (total <= 0) return { ok: false, message: "请填写核销金额" };
  if (total > payment.unallocatedCents) {
    return { ok: false, message: `超额核销：最多 ${formatMoney(payment.unallocatedCents)}` };
  }
  for (const allocation of allocations) {
    const doc = findDocument(allocation.docNo);
    if (!doc) return { ok: false, message: `${allocation.docNo} 不存在` };
    if (doc.status === "voided") return { ok: false, message: `${doc.docNo} 已作废` };
    if (allocation.amountCents > doc.unsettledCents) {
      return { ok: false, message: `${doc.docNo} 核销金额超过未结` };
    }
  }

  try {
    await request<unknown>("/api/settlements", {
      method: "POST",
      body: JSON.stringify({
        paymentNo,
        allocations: allocations.map((item) => ({
          documentNo: item.docNo,
          amountCents: item.amountCents,
        })),
      }),
    });
    await loadAll();
    return { ok: true };
  } catch (error) {
    void loadAll();
    return {
      ok: false,
      message: `核销失败：${error instanceof Error ? error.message : String(error)}`,
    };
  }
}

export async function reverseSettlement(settlementNo: string, seq: number): Promise<boolean> {
  try {
    await request<unknown>(`/api/settlements/${encodeURIComponent(settlementNo)}/${seq}`, {
      method: "DELETE",
    });
    await loadAll();
    return true;
  } catch (error) {
    showToast(`反核销失败：${error instanceof Error ? error.message : String(error)}`);
    void loadAll();
    return false;
  }
}

export function createDocument(input: Record<string, unknown>): Promise<DocumentRow> {
  return request<DocumentRow>("/api/documents", {
    method: "POST",
    body: JSON.stringify(input),
  });
}

export function saveDocument(doc: DocumentRow): Promise<void> {
  const party = parties.find((item) => item.name === doc.partyName);
  const project = projects.find((item) => item.name === doc.projectName);
  const payload = {
    docDate: doc.docDate,
    docKind: doc.docKind,
    direction: doc.direction,
    bizType: doc.bizType,
    dest: doc.dest,
    partyNo: party?.partyNo ?? doc.partyNo,
    projectNo: project?.projectNo ?? doc.projectNo,
    amountCents: doc.amountCents,
    adjCents: doc.adjCents,
    adjReason: doc.adjReason,
    summary: doc.summary,
    materialName: doc.materialName,
    quantity: doc.quantity,
    unit: doc.unit,
    ticketType: doc.ticketType,
    invoiceNo: doc.invoiceNo,
    invoiceDate: doc.invoiceDate,
    archiveName: doc.archiveName,
    pageCount: doc.pageCount,
    note: doc.note,
  };
  return request<DocumentRow>(`/api/documents/${encodeURIComponent(doc.docNo)}`, {
    method: "PATCH",
    body: JSON.stringify(payload),
  }).then((updated) => {
    Object.assign(doc, updated);
  });
}

async function updateStatus(doc: DocumentRow, action: string): Promise<boolean> {
  try {
    const updated = await request<DocumentRow>(
      `/api/documents/${encodeURIComponent(doc.docNo)}/${action}`,
      { method: "POST" },
    );
    Object.assign(doc, updated);
    showToast(
      `${doc.docNo} 已${action === "review" ? "复核" : action === "archive" ? "归档" : "作废"}`,
    );
    return true;
  } catch (error) {
    showToast(`${doc.docNo} 操作失败：${error instanceof Error ? error.message : String(error)}`);
    void loadAll();
    return false;
  }
}

export function reviewDocument(doc: DocumentRow): Promise<boolean> {
  if (doc.status !== "draft") return Promise.resolve(false);
  return updateStatus(doc, "review");
}

export function archiveDocument(doc: DocumentRow): Promise<boolean> {
  if (doc.status !== "reviewed") {
    showToast("只有已复核单据才能归档");
    return Promise.resolve(false);
  }
  if (doc.attachmentCount === 0) {
    showToast("归档前必须补附件");
    return Promise.resolve(false);
  }
  return updateStatus(doc, "archive");
}

export function voidDocument(doc: DocumentRow): Promise<boolean> {
  if (doc.glStatus === "已记账") {
    showToast("已记账单据不能直接作废，请先反记账");
    return Promise.resolve(false);
  }
  if (doc.settledCents > 0) {
    showToast("已有核销，请先反核销");
    return Promise.resolve(false);
  }
  return updateStatus(doc, "void");
}

export function closePeriod(period: PeriodRow): void {
  if (period.status === "closed") return;
  void request<{ period: string; status: string }>(
    `/api/accounting/periods/${encodeURIComponent(period.period)}/close`,
    { method: "POST" },
  )
    .then(() => {
      showToast(`${period.period} 已关账`);
      void loadAll();
    })
    .catch((error) => {
      showToast(`关账失败：${error instanceof Error ? error.message : String(error)}`);
    });
}

export function reopenPeriod(period: PeriodRow): void {
  if (period.status !== "closed") return;
  void request<{ period: string; status: string }>(
    `/api/accounting/periods/${encodeURIComponent(period.period)}/reopen`,
    { method: "POST" },
  )
    .then(() => {
      showToast(`${period.period} 已反关账`);
      void loadAll();
    })
    .catch((error) => {
      showToast(`反关账失败：${error instanceof Error ? error.message : String(error)}`);
    });
}

export const documentStatusCounts = computed(() => ({
  all: documents.length,
  draft: documents.filter((doc) => doc.status === "draft").length,
  reviewed: documents.filter((doc) => doc.status === "reviewed").length,
  archived: documents.filter((doc) => doc.status === "archived").length,
  voided: documents.filter((doc) => doc.status === "voided").length,
}));

export const unallocatedPayments = computed(() =>
  payments.filter((payment) => payment.unallocatedCents > 0),
);

export const trialTotals = computed(() => ({
  openingDebit: trialBalance.reduce((sum, row) => sum + row.openingDebitCents, 0),
  openingCredit: trialBalance.reduce((sum, row) => sum + row.openingCreditCents, 0),
  debit: trialBalance.reduce((sum, row) => sum + row.debitCents, 0),
  credit: trialBalance.reduce((sum, row) => sum + row.creditCents, 0),
  closingDebit: trialBalance.reduce((sum, row) => sum + row.closingDebitCents, 0),
  closingCredit: trialBalance.reduce((sum, row) => sum + row.closingCreditCents, 0),
}));

export const bizTypes = [...BIZ_TYPES];

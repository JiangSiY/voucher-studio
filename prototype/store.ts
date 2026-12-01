import { computed, reactive, ref } from "vue";
import {
  BIZ_TYPES,
  DIRECTION_OPTIONS,
  DOC_KIND_OPTIONS,
  DOC_STATUS_META,
  DOCUMENTS,
  DEST_OPTIONS,
  JOURNALS,
  METERS,
  PARTIES,
  PAYMENTS,
  PAYMENT_STATUS_META,
  PERIODS,
  PROJECTS,
  SETTLEMENTS,
  SETTLEMENT_META,
  TRIAL_BALANCE,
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

export const documents = reactive<DocumentRow[]>(DOCUMENTS.map((item) => ({ ...item })));
export const payments = reactive<PaymentRow[]>(PAYMENTS.map((item) => ({ ...item })));
export const settlements = reactive<SettlementRow[]>(SETTLEMENTS.map((item) => ({ ...item })));
export const parties = reactive<PartyRow[]>(PARTIES.map((item) => ({ ...item })));
export const projects = reactive<ProjectRow[]>(PROJECTS.map((item) => ({ ...item })));
export const meters = reactive<MeterRow[]>(METERS.map((item) => ({ ...item })));
export const journals = reactive<JournalRow[]>(JOURNALS.map((item) => ({ ...item })));
export const trialBalance = reactive<TrialRow[]>(TRIAL_BALANCE.map((item) => ({ ...item })));
export const periods = reactive<PeriodRow[]>(PERIODS.map((item) => ({ ...item })));

export const globalQuery = ref("");
export const fundsTab = ref<"payments" | "settle" | "unallocated">("payments");
export const accountingTab = ref<"trial" | "journals" | "accounts" | "periods">("trial");
export const openDocumentNo = ref<string | null>(null);
export const toast = ref("");
let toastTimer: number | undefined;

export function showToast(message: string): void {
  toast.value = message;
  if (toastTimer) window.clearTimeout(toastTimer);
  toastTimer = window.setTimeout(() => {
    toast.value = "";
  }, 2200);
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

export function createSettlement(
  paymentNo: string,
  allocations: { docNo: string; amountCents: number }[],
): { ok: true } | { ok: false; message: string } {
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

  const baseNo = `SET-2026-${String(settlements.length + 1).padStart(4, "0")}`;
  allocations.forEach((allocation, index) => {
    settlements.push({
      settlementNo: baseNo,
      seq: index + 1,
      documentNo: allocation.docNo,
      paymentNo,
      amountCents: allocation.amountCents,
      period: "2026-10",
      voidedAt: "",
    });
    const doc = findDocument(allocation.docNo);
    if (doc) {
      doc.settledCents += allocation.amountCents;
      recomputeDocument(doc);
    }
  });
  payment.allocatedCents += total;
  payment.unallocatedCents = payment.amountCents - payment.allocatedCents;
  payment.allocationStatus =
    payment.unallocatedCents === 0 ? "已核销" : payment.allocatedCents > 0 ? "部分核销" : "未核销";
  return { ok: true };
}

export function reverseSettlement(settlementNo: string, seq: number): void {
  const settlement = settlements.find(
    (item) => item.settlementNo === settlementNo && item.seq === seq && !item.voidedAt,
  );
  if (!settlement) return;
  settlement.voidedAt = "2026-10-31 10:00";
  const doc = findDocument(settlement.documentNo);
  if (doc) {
    doc.settledCents = Math.max(0, doc.settledCents - settlement.amountCents);
    recomputeDocument(doc);
  }
  const payment = findPayment(settlement.paymentNo);
  if (payment) {
    payment.allocatedCents = Math.max(0, payment.allocatedCents - settlement.amountCents);
    payment.unallocatedCents = payment.amountCents - payment.allocatedCents;
    payment.allocationStatus =
      payment.unallocatedCents === 0
        ? "已核销"
        : payment.allocatedCents > 0
          ? "部分核销"
          : "未核销";
  }
}

export function reviewDocument(doc: DocumentRow): void {
  if (doc.status !== "draft") return;
  doc.status = "reviewed";
  doc.updatedAt = "刚刚";
  showToast(`${doc.docNo} 已复核`);
}

export function archiveDocument(doc: DocumentRow): void {
  if (doc.status !== "reviewed") {
    showToast("只有已复核单据才能归档");
    return;
  }
  if (doc.attachmentCount === 0) {
    showToast("归档前必须补附件");
    return;
  }
  doc.status = "archived";
  doc.namedAt = "2026-10-31 10:00";
  doc.updatedAt = "刚刚";
  showToast(`${doc.docNo} 已归档`);
}

export function voidDocument(doc: DocumentRow): void {
  if (doc.glStatus === "已记账") {
    showToast("已记账单据不能直接作废，请先反记账");
    return;
  }
  if (doc.settledCents > 0) {
    showToast("已有核销，请先反核销");
    return;
  }
  doc.status = "voided";
  doc.updatedAt = "刚刚";
  showToast(`${doc.docNo} 已作废`);
}

export function closePeriod(period: PeriodRow): void {
  if (period.status === "closed") return;
  if (!period.balanced) {
    showToast("试算不平衡，不能关账");
    return;
  }
  period.status = "closed";
  showToast(`${period.period} 已关账`);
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

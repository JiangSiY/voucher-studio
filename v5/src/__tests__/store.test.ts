import { describe, expect, it } from "vitest";
import {
  documents,
  formatMoney,
  paymentCandidates,
  payments,
  recomputeDocument,
  settlementStatusOf,
} from "../store";
import type { DocumentRow, PaymentRow } from "../types";

function doc(partial: Partial<DocumentRow>): DocumentRow {
  return {
    id: 1,
    docNo: "DOC-2026-0001",
    docDate: "2026-10-01",
    period: "2026-10",
    docKind: "invoice",
    direction: "receivable",
    bizType: "工商业安装款",
    dest: "",
    partyNo: "PTY-1",
    partyName: "测试往来",
    projectNo: "",
    projectName: "",
    amountCents: 10000,
    adjCents: 0,
    adjReason: "",
    netCents: 10000,
    settledCents: 0,
    unsettledCents: 10000,
    settlementStatus: "未结清",
    summary: "",
    materialName: "",
    quantity: 0,
    unit: "",
    ticketType: "",
    invoiceNo: "",
    invoiceDate: "",
    status: "draft",
    bizDomain: "项目收入",
    archiveName: "",
    namedAt: "",
    pageCount: 0,
    attachmentCount: 0,
    ocrStatus: "pending",
    glStatus: "未记账",
    journalNo: "",
    source: "manual",
    importBatchNo: "",
    note: "",
    createdAt: "",
    updatedAt: "",
    ...partial,
  };
}

function makePayment(partial: Partial<PaymentRow>): PaymentRow {
  return {
    id: 1,
    paymentNo: "PAY-2026-0001",
    direction: "in",
    payDate: "2026-10-01",
    period: "2026-10",
    account: "银行转账",
    amountCents: 10000,
    allocatedCents: 0,
    unallocatedCents: 10000,
    allocationStatus: "未核销",
    partyNo: "PTY-1",
    partyName: "测试往来",
    projectNo: "",
    projectName: "",
    archiveStatus: "未归档",
    note: "",
    ...partial,
  };
}

describe("v5 store derivations", () => {
  it("formats cents as yuan", () => {
    expect(formatMoney(123456)).toBe("¥1,234.56");
  });

  it("derives settlement status in the frozen order", () => {
    const settle = (amountCents: number, settledCents: number) => {
      const row = doc({ amountCents, settledCents });
      recomputeDocument(row);
      return settlementStatusOf(row);
    };
    expect(settle(10000, 10000)).toBe("已结清");
    expect(settle(10000, 10001)).toBe("多收待处理");
    expect(settle(10000, 9900)).toBe("待抹零");
    expect(settle(10000, 0)).toBe("未结清");
  });

  it("recomputes net and unsettled amounts", () => {
    const row = doc({ amountCents: 10000, adjCents: 500, settledCents: 2000 });
    recomputeDocument(row);
    expect(row.netCents).toBe(9500);
    expect(row.unsettledCents).toBe(7500);
  });

  it("sorts candidates by same party, same project, earlier date", () => {
    documents.splice(
      0,
      documents.length,
      doc({ id: 1, docNo: "B", partyNo: "PTY-1", projectNo: "", docDate: "2026-10-02" }),
      doc({ id: 2, docNo: "A", partyNo: "PTY-1", projectNo: "", docDate: "2026-10-01" }),
      doc({ id: 3, docNo: "C", partyNo: "PTY-2", projectNo: "", docDate: "2026-09-01" }),
    );
    const row = makePayment({ partyNo: "PTY-1" });
    documents.push(doc({ id: 4, docNo: "D", partyNo: "PTY-2", direction: "payable" }));
    // paymentCandidates reads the module-level payments array; inject this payment.
    payments.splice(0, payments.length, row);
    expect(paymentCandidates(row.paymentNo).map((item) => item.docNo)).toEqual(["A", "B", "C"]);
  });
});

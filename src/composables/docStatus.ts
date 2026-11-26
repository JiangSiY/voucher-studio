/**
 * 单据核销状态（P1）：**展示层**的四态文案与徽标口径。
 *
 * 判定口径的唯一真源在 Rust：`crates/voucher-core/src/services/documents.rs` 的
 * `classify()`（ABS(未结) ≤ 1 分 → 已结清；< 0 → 多收待处理；≤ 200 分 → 待抹零；
 * 其余 → 未结清）。后端把稳定标识 `statusCode`（settled / overpaid / rounding / open）
 * 与中文 `status` 一起下发，前端**不重算**任何金额阈值——本文件只把 code 翻成界面用的
 * 文案、语气与提示，避免同一个状态在列表、核销台两处各写一套字符串。
 *
 * 存量凭证没有 `documents` 行（P1 之前的数据）：拿到的是 `null`/`undefined`/未知 code，
 * 一律回退「—」，不抛错、不隐藏行。
 */
import { fmtAmount } from "./format";

/** 后端 `DocumentView.statusCode` 的四个稳定值（白名单） */
export type DocStatusCode = "settled" | "overpaid" | "rounding" | "open";

/** 徽标语气：决定颜色，不决定文案（颜色只这一套） */
export type DocStatusTone = "ok" | "danger" | "warn" | "info";

/** 缺省占位：存量/未建单的凭证显示它（而不是「未结清」，那会被误读成有欠款） */
export const DOC_STATUS_EMPTY = "—";

/**
 * 列表里的列名。**不在** `doc_kind_list.displayColumns` 的声明里：它来自 `documents` 表，
 * 与 doc_kind 无关，所以由前端固定插入（位置见 `DataPage.withDocStatus`）。
 */
export const DOC_STATUS_COLUMN = "单据状态";

export interface DocStatusMeta {
  code: DocStatusCode;
  /** 中文徽标文案（与后端 `status` 同字，前端单一口径） */
  label: string;
  tone: DocStatusTone;
  /** 悬浮提示：解释判定口径，省得用户去翻文档 */
  hint: string;
}

/** 四态口径（顺序＝「欠款 → 抹零 → 多收 → 结清」，筛选用） */
export const DOC_STATUS_ORDER: DocStatusCode[] = ["open", "rounding", "overpaid", "settled"];

const STATUS_META: Record<DocStatusCode, DocStatusMeta> = {
  open: {
    code: "open",
    label: "未结清",
    tone: "info",
    hint: "还有未核销余额（超过抹零容差 2 元）",
  },
  rounding: {
    code: "rounding",
    label: "待抹零",
    tone: "warn",
    hint: "未结余额 ≤ 2 元，可直接抹零结清",
  },
  overpaid: {
    code: "overpaid",
    label: "多收待处理",
    tone: "danger",
    hint: "核销金额超过单据金额，需处理多收/多付",
  },
  settled: {
    code: "settled",
    label: "已结清",
    tone: "ok",
    hint: "未结余额 ≤ 0.01 元，视为已结清",
  },
};

const CODES = new Set<string>(DOC_STATUS_ORDER);

/** 是不是后端四态之一（未知值一律当「没有单据状态」，不猜） */
export function isDocStatusCode(value: unknown): value is DocStatusCode {
  return typeof value === "string" && CODES.has(value);
}

/** code → 四态元信息；未知/缺失 → `null`（调用方据此显示「—」） */
export function docStatusMeta(code: string | null | undefined): DocStatusMeta | null {
  return isDocStatusCode(code) ? STATUS_META[code] : null;
}

/** 徽标文案：四态给中文，其余给「—」 */
export function docStatusLabel(code: string | null | undefined): string {
  return docStatusMeta(code)?.label ?? DOC_STATUS_EMPTY;
}

/** 徽标语气（`none` = 没有单据，列表用它把格子渲染成弱化的「—」） */
export function docStatusTone(code: string | null | undefined): DocStatusTone | "none" {
  return docStatusMeta(code)?.tone ?? "none";
}

/** 悬浮提示；存量行给一句能解释「为什么是 —」的文案 */
export function docStatusHint(code: string | null | undefined): string {
  return docStatusMeta(code)?.hint ?? "该凭证还没建单据（P1 核销台账），暂无单据状态";
}

/** 未结金额文案（分 → ¥ 千分位；null/缺失 → 「—」） */
export function docStatusAmount(cents: number | null | undefined): string {
  return cents == null ? DOC_STATUS_EMPTY : `¥${fmtAmount(cents)}`;
}

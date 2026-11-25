/**
 * 七类单据（doc_kind）的**展示层**助手。
 *
 * 为什么不在这里写死「必填字段 / 显示列 / 命名模板」：那三张表的唯一真源是 Rust
 * `services/doc_kind.rs` 的 `SPECS`，由 `doc_kind_list` 命令下发（方案 §3.3）。
 * 前端只决定「某一列怎么渲染」——列名是后端声明的，渲染类型是前端的表现层知识。
 *
 * 本文件不 import `api/client`：常量与纯函数放这里，组件单测 `vi.mock("api/client")`
 * 时不会因为拿不到 api 而抛错（同 `composables/bizFields.ts` 的理由）。
 */
import { fmtAmount } from "./format";

/** 列渲染类型（六种；未知列名一律按 text 渲染，不崩） */
export type ColumnType = "text" | "money" | "date" | "enum" | "bool" | "image";

/** 空 doc_kind 的展示文案：项目档案、未填、旧「仓库」都落这里，不隐藏行 */
export const UNCLASSIFIED_LABEL = "未分类";

/**
 * 列名 → 渲染类型。这张表是**表现层**口径（方案 §4.1 #4：按列声明类型选渲染，不按值猜）。
 * 后端新增一列而这里没登记时，按 text 渲染——宁可少一个徽标，不能整页报错。
 */
const COLUMN_TYPES: Record<string, ColumnType> = {
  编号: "text",
  日期: "date",
  客户: "text",
  对方: "text",
  项目: "text",
  摘要: "text",
  类别: "text",
  金额: "money",
  价税合计: "money",
  税额: "money",
  凭证: "image",
  状态: "enum",
  入账: "bool",
  电表: "text",
  月度: "text",
  合同期限: "text",
  账户: "text",
  方向: "enum",
  票据类型: "enum",
  发票号: "text",
};

/** 取一列的渲染类型；未登记的列名 → text（未知类型不崩） */
export function columnType(name: string): ColumnType {
  return COLUMN_TYPES[name] ?? "text";
}

/**
 * 金额列：复用全仓唯一口径 `fmtAmount`（千分位 + 固定两位小数），只额外补 `¥`。
 * 不在这里另写一套 `toLocaleString`——同一笔钱在两处显示成两个样子是历史 bug（见 moneyDisplayContract）。
 */
/**
 * 必填字段名（后端口径，按「要填什么」命名）→ 列名（列表口径，按「叫什么」命名）。
 * 例：后端必填叫「凭证日期」「单据类型」，列表列叫「日期」「类别」；同一列只标一颗星。
 */
const REQUIRED_ALIAS: Record<string, string> = {
  凭证日期: "日期",
  "签约日期（凭证日期）": "日期",
  开票日期: "日期",
  单据类型: "类别",
  分类: "类别",
  电费月度: "月度",
  电表号: "电表",
  "发票号（专票）": "发票号",
};

/**
 * 把后端下发的必填字段名折算成列表里的列名（去重、保持后端顺序）。
 * 只做「换个叫法」，不放宽任何必填规则——真正的闸门在 `BizDetail.missing`。
 */
export function requiredColumns(required: readonly string[]): string[] {
  const out: string[] = [];
  for (const name of required) {
    const col = REQUIRED_ALIAS[name] ?? name;
    if (!out.includes(col)) out.push(col);
  }
  return out;
}

export function formatMoney(cents: number | null | undefined): string {
  if (cents == null) return "—";
  return `¥${fmtAmount(cents)}`;
}

export function formatDate(value: string | null | undefined): string {
  const raw = (value ?? "").trim();
  if (!raw) return "—";
  const m = /^(\d{4})-(\d{2})-(\d{2})/.exec(raw);
  if (!m) return raw;
  return `${m[1]}年${Number(m[2])}月${Number(m[3])}日`;
}

/** doc_kind code → 展示名（未知 code 回退为「未分类」，不抛错） */
export function docKindLabel(code: string, kinds: { code: string; display: string }[]): string {
  const hit = kinds.find((k) => k.code === code);
  return hit?.display ?? UNCLASSIFIED_LABEL;
}

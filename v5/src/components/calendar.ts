/**
 * 日期工具的纯函数集合：解析、格式化、月历网格。
 * 全部按本地时区处理，避免 `new Date("2026-10-30")` 的 UTC 偏移把日期串到前一天。
 */

export const WEEKDAY_LABELS = ["日", "一", "二", "三", "四", "五", "六"] as const;

export interface CalendarCell {
  /** `YYYY-MM-DD` */
  date: string;
  day: number;
  /** 是否属于当前月份（月历里会显示上月/下月的补位日期） */
  inMonth: boolean;
}

function pad2(value: number): string {
  return value < 10 ? `0${value}` : String(value);
}

/** 本地日期 → `YYYY-MM-DD`。 */
export function toDateString(date: Date): string {
  return `${date.getFullYear()}-${pad2(date.getMonth() + 1)}-${pad2(date.getDate())}`;
}

/** 今天的 `YYYY-MM-DD`。 */
export function todayString(now: Date = new Date()): string {
  return toDateString(now);
}

/** 严格解析 `YYYY-MM-DD`；非法日期（如 2026-02-30）返回 null。 */
export function parseDateString(value: string): Date | null {
  const match = /^(\d{4})-(\d{1,2})-(\d{1,2})$/.exec(value.trim());
  if (!match) return null;
  const year = Number(match[1]);
  const month = Number(match[2]);
  const day = Number(match[3]);
  if (month < 1 || month > 12 || day < 1 || day > 31) return null;
  const date = new Date(year, month - 1, day);
  if (date.getFullYear() !== year || date.getMonth() !== month - 1 || date.getDate() !== day) {
    return null;
  }
  return date;
}

export function isValidDateString(value: string): boolean {
  return parseDateString(value) !== null;
}

/**
 * 手输容错：`2026-1-3`、`2026/01/03`、`20260103` 都归一成 `2026-01-03`；
 * 解析不出来返回 null（调用方回退到上一次合法值，不吞输入）。
 */
export function normalizeDateInput(raw: string): string | null {
  const value = raw.trim();
  if (!value) return "";
  const separated = /^(\d{4})[-/.](\d{1,2})[-/.](\d{1,2})$/.exec(value);
  if (separated) {
    const date = parseDateString(`${separated[1]}-${separated[2]}-${separated[3]}`);
    return date ? toDateString(date) : null;
  }
  const compact = /^(\d{4})(\d{2})(\d{2})$/.exec(value);
  if (compact) {
    const date = parseDateString(`${compact[1]}-${compact[2]}-${compact[3]}`);
    return date ? toDateString(date) : null;
  }
  return null;
}

export interface YearMonth {
  year: number;
  month: number;
}

/** 月份加减，`month` 为 0–11。 */
export function shiftMonth(year: number, month: number, delta: number): YearMonth {
  const date = new Date(year, month + delta, 1);
  return { year: date.getFullYear(), month: date.getMonth() };
}

/**
 * 生成 6×7 的月历网格，周日开头。固定 42 格可以让面板高度稳定，不随月份跳动。
 */
export function monthGrid(year: number, month: number, weekStart = 0): CalendarCell[][] {
  const first = new Date(year, month, 1);
  const offset = (first.getDay() - weekStart + 7) % 7;
  const rows: CalendarCell[][] = [];
  for (let row = 0; row < 6; row += 1) {
    const cells: CalendarCell[] = [];
    for (let column = 0; column < 7; column += 1) {
      const date = new Date(year, month, 1 - offset + row * 7 + column);
      cells.push({
        date: toDateString(date),
        day: date.getDate(),
        inMonth: date.getMonth() === month && date.getFullYear() === year,
      });
    }
    rows.push(cells);
  }
  return rows;
}

/** 星期表头，跟随 `weekStart`（默认周日）。 */
export function weekdayLabels(weekStart = 0): string[] {
  return Array.from({ length: 7 }, (_, index) => WEEKDAY_LABELS[(index + weekStart) % 7]);
}

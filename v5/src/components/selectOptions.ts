/**
 * 下拉选项的规范化与过滤（纯函数，便于单测）。
 *
 * `PSelect` 既要接后端/枚举的下拉（`{ value, label }`），也要接「只有文字」的列表
 * （往来名称、项目名称、期间……），这里统一成 `SelectOption`，省得每个调用点手写 map。
 */

export type SelectOptionValue = string | number;

export interface SelectOption {
  value: SelectOptionValue;
  label: string;
  disabled?: boolean;
}

/** 允许的入参形态：对象数组、字符串数组、数字数组，或混用。 */
export type SelectOptionsInput = ReadonlyArray<SelectOption | string | number>;

/** 把各种形态的选项统一成 `SelectOption[]`；传 `allLabel` 会在最前面补一个空值项。 */
export function normalizeOptions(
  input: SelectOptionsInput | null | undefined,
  allLabel?: string,
): SelectOption[] {
  const list: SelectOption[] = [];
  if (allLabel !== undefined && allLabel !== "") {
    list.push({ value: "", label: allLabel });
  }
  for (const item of input ?? []) {
    if (typeof item === "string" || typeof item === "number") {
      list.push({ value: item, label: String(item) });
      continue;
    }
    if (!item) continue;
    // 已经自带空值项时不再重复插入「全部」
    if (item.value === "" && list.some((option) => option.value === "")) continue;
    list.push({ value: item.value, label: item.label, disabled: item.disabled });
  }
  return list;
}

/** 按标签做包含匹配（忽略大小写与首尾空白）；空查询返回全部。 */
export function filterOptions(options: readonly SelectOption[], query: string): SelectOption[] {
  const needle = query.trim().toLowerCase();
  if (!needle) return [...options];
  return options.filter((option) => option.label.toLowerCase().includes(needle));
}

export interface LabelSegment {
  text: string;
  hit: boolean;
}

/** 把标签切成「命中 / 未命中」片段，供界面高亮，不生成 HTML。 */
export function labelSegments(label: string, query: string): LabelSegment[] {
  const needle = query.trim();
  if (!needle) return [{ text: label, hit: false }];
  const lowerLabel = label.toLowerCase();
  const lowerNeedle = needle.toLowerCase();
  const segments: LabelSegment[] = [];
  let cursor = 0;
  let index = lowerLabel.indexOf(lowerNeedle);
  while (index !== -1) {
    if (index > cursor) segments.push({ text: label.slice(cursor, index), hit: false });
    segments.push({ text: label.slice(index, index + needle.length), hit: true });
    cursor = index + needle.length;
    index = lowerLabel.indexOf(lowerNeedle, cursor);
  }
  if (cursor < label.length) segments.push({ text: label.slice(cursor), hit: false });
  return segments.length ? segments : [{ text: label, hit: false }];
}

/** 值比较：`null` / `undefined` / `""` 视为同一个「空」。 */
export function isSameOptionValue(
  left: SelectOptionValue | null | undefined,
  right: SelectOptionValue | null | undefined,
): boolean {
  const normalize = (value: SelectOptionValue | null | undefined) =>
    value === null || value === undefined || value === "" ? "" : String(value);
  return normalize(left) === normalize(right);
}

/** 在选项里找当前值对应的那一项。 */
export function findOption(
  options: readonly SelectOption[],
  value: SelectOptionValue | null | undefined,
): SelectOption | null {
  return options.find((option) => isSameOptionValue(option.value, value)) ?? null;
}

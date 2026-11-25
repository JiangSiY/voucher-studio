/**
 * 附件图片的候选路径与回退阶梯。
 *
 * 2026-09-23 缺陷后定口径：候选路径一律用**后端下发的绝对路径**（`fileAbs`，
 * Rust 侧按平台原生分隔符拼好）。此前前端是拿相对路径自行拼附件目录、并把 `/`
 * 替换成 Windows 的反斜杠——在 macOS 上拼出的是并不存在的路径 → asset protocol
 * 逐条拒绝 → 缩略图/预览全站空白。**前端不要再把相对路径拼成绝对路径**，
 * 缺字段时按占位处理。
 *
 * 批二起只消费原图绝对路径。
 */

export interface AttachmentLike {
  /** 原图绝对路径（Rust 侧拼好） */
  fileAbs?: string | null;
}

/** 该附件的候选**绝对路径**（去空值；保留 `forceOriginal` 形参兼容既有调用点） */
export function candidatePaths(a: AttachmentLike, forceOriginal = false): string[] {
  void forceOriginal;
  const original = (a.fileAbs ?? "").trim();
  return original === "" ? [] : [original];
}

/** 取第 step 个候选；用尽返回 null（调用方显示占位） */
export function pickCandidate(
  a: AttachmentLike,
  step: number,
  forceOriginal = false,
): string | null {
  const list = candidatePaths(a, forceOriginal);
  if (step < 0 || step >= list.length) return null;
  return list[step];
}

/** 加载失败后的下一步；返回 `candidates.length` 表示已用尽 */
export function nextFallbackStep(current: number, total: number): number {
  return current < total ? current + 1 : total;
}

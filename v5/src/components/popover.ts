/**
 * 浮层定位（纯函数，便于单测）。
 *
 * 表格有 `overflow` 与 sticky 表头，浮层一律 Teleport 到 body 再用 `position: fixed`，
 * 因此只需要「触发器矩形 + 浮层尺寸 + 视口尺寸」就能算出一个不会跑出屏幕的位置。
 */

export interface TriggerRect {
  top: number;
  left: number;
  bottom: number;
  width: number;
  height: number;
}

export interface PanelSize {
  width: number;
  height: number;
}

export interface ViewportSize {
  width: number;
  height: number;
}

export interface PopoverPlacement {
  top: number;
  left: number;
  width: number;
  maxHeight: number;
  side: "top" | "bottom";
}

export interface PlacementOptions {
  /** 触发器与浮层之间的空隙 */
  gap?: number;
  /** 浮层与视口边缘的最小留白 */
  margin?: number;
  /** 浮层最小宽度（内联单元格里比触发器更宽） */
  minWidth?: number;
  /** 浮层最小可视高度，避免算出 0 高 */
  minHeight?: number;
}

export const DEFAULT_GAP = 6;
export const DEFAULT_MARGIN = 8;
export const DEFAULT_MIN_HEIGHT = 96;

function clamp(value: number, min: number, max: number): number {
  return Math.min(Math.max(value, min), Math.max(min, max));
}

/**
 * 计算浮层位置：放得下就往下，放不下就往上，两边都放不下时选空间大的一侧并限高。
 */
export function computePlacement(
  trigger: TriggerRect,
  panel: PanelSize,
  viewport: ViewportSize,
  options: PlacementOptions = {},
): PopoverPlacement {
  const gap = options.gap ?? DEFAULT_GAP;
  const margin = options.margin ?? DEFAULT_MARGIN;
  const minHeight = options.minHeight ?? DEFAULT_MIN_HEIGHT;

  const width = Math.max(trigger.width, options.minWidth ?? 0, panel.width);
  const left = clamp(trigger.left, margin, Math.max(margin, viewport.width - width - margin));

  const spaceBelow = viewport.height - trigger.bottom - gap - margin;
  const spaceAbove = trigger.top - gap - margin;

  let side: "top" | "bottom";
  if (panel.height <= spaceBelow) side = "bottom";
  else if (panel.height <= spaceAbove) side = "top";
  else side = spaceBelow >= spaceAbove ? "bottom" : "top";

  const available = Math.max(0, side === "bottom" ? spaceBelow : spaceAbove);
  const height = Math.min(panel.height, available);
  const top =
    side === "bottom" ? trigger.bottom + gap : Math.max(margin, trigger.top - gap - height);

  return {
    top,
    left,
    width,
    maxHeight: Math.max(minHeight, available),
    side,
  };
}

/** 触发器是否还在视口内（滚出视口时浮层应当关闭）。 */
export function isRectVisible(trigger: TriggerRect, viewport: ViewportSize): boolean {
  return trigger.bottom > 0 && trigger.top < viewport.height && trigger.width > 0;
}

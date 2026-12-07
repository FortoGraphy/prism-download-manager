export const DEFAULT_SIDEBAR_WIDTH = 228;

/** Keep navigation usable while leaving room for the download list and three 8px gutters. */
export function sidebarWidthLimits(viewportWidth: number) {
  const available = Math.max(0, viewportWidth - 24);
  const min = Math.min(180, available);
  const max = Math.min(420, Math.max(min, available - 480));
  return { min, max };
}

export function constrainSidebarWidth(width: number, viewportWidth = Infinity) {
  const { min, max } = sidebarWidthLimits(viewportWidth);
  const requested = typeof width === "number" && Number.isFinite(width) ? width : DEFAULT_SIDEBAR_WIDTH;
  return Math.min(max, Math.max(min, Math.round(requested)));
}

export type ModalBounds = { left: number; top: number; width: number; height: number };
export type ModalViewport = { width: number; height: number };
export type ResizeEdge = "n" | "ne" | "e" | "se" | "s" | "sw" | "w" | "nw";

const clamp = (value: number, min: number, max: number) => Math.min(max, Math.max(min, value));

function axisLimits(size: number, minimum: number) {
  // Preserve the scrim's 24px inset, giving tiny viewports all their available space.
  const margin = size > 48 ? 24 : 0;
  const available = Math.max(0, size - margin * 2);
  return { start: margin, end: size - margin, minimum: Math.min(minimum, available), available };
}

/** Keep the entire panel visible after the app window or interface zoom changes. */
export function constrainModal(bounds: ModalBounds, viewport: ModalViewport): ModalBounds {
  const x = axisLimits(viewport.width, 800);
  const y = axisLimits(viewport.height, 420);
  const width = clamp(bounds.width, x.minimum, x.available);
  const height = clamp(bounds.height, y.minimum, y.available);
  return {
    left: clamp(bounds.left, x.start, x.end - width),
    top: clamp(bounds.top, y.start, y.end - height),
    width,
    height,
  };
}

export function moveModal(bounds: ModalBounds, dx: number, dy: number, viewport: ModalViewport): ModalBounds {
  return constrainModal({ ...bounds, left: bounds.left + dx, top: bounds.top + dy }, viewport);
}

/** Resize only the grabbed axes, keeping their opposite edges fixed. */
export function resizeModal(bounds: ModalBounds, edge: ResizeEdge, dx: number, dy: number, viewport: ModalViewport): ModalBounds {
  const current = constrainModal(bounds, viewport);
  const x = axisLimits(viewport.width, 800);
  const y = axisLimits(viewport.height, 420);
  let { left, top, width, height } = current;
  const right = left + width;
  const bottom = top + height;

  if (edge.includes("w")) {
    left = clamp(left + dx, x.start, right - x.minimum);
    width = right - left;
  } else if (edge.includes("e")) {
    width = clamp(width + dx, x.minimum, x.end - left);
  }
  if (edge.includes("n")) {
    top = clamp(top + dy, y.start, bottom - y.minimum);
    height = bottom - top;
  } else if (edge.includes("s")) {
    height = clamp(height + dy, y.minimum, y.end - top);
  }

  return { left, top, width, height };
}

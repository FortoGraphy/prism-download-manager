import { describe, expect, it } from "vitest";
import { constrainModal, moveModal, resizeModal, type ResizeEdge } from "./modalGeometry";

const viewport = { width: 1600, height: 1000 };
const panel = { left: 200, top: 150, width: 1040, height: 720 };

describe("floating modal geometry", () => {
  it("moves the panel without changing its size", () => {
    expect(moveModal(panel, 70, -30, viewport)).toEqual({ ...panel, left: 270, top: 120 });
  });

  it("keeps the complete panel inside the scrim when dragged beyond any edge", () => {
    expect(moveModal(panel, -10000, -10000, viewport)).toEqual({ ...panel, left: 24, top: 24 });
    expect(moveModal(panel, 10000, 10000, viewport)).toEqual({ ...panel, left: 536, top: 256 });
  });

  it.each<{ edge: ResizeEdge; expected: typeof panel }>([
    { edge: "n", expected: { ...panel, top: 170, height: 700 } },
    { edge: "ne", expected: { ...panel, top: 170, height: 700, width: 1070 } },
    { edge: "e", expected: { ...panel, width: 1070 } },
    { edge: "se", expected: { ...panel, width: 1070, height: 740 } },
    { edge: "s", expected: { ...panel, height: 740 } },
    { edge: "sw", expected: { ...panel, left: 230, width: 1010, height: 740 } },
    { edge: "w", expected: { ...panel, left: 230, width: 1010 } },
    { edge: "nw", expected: { ...panel, left: 230, width: 1010, top: 170, height: 700 } },
  ])("resizes from $edge and anchors the opposite edges", ({ edge, expected }) => {
    expect(resizeModal(panel, edge, 30, 20, viewport)).toEqual(expected);
  });

  it("stops shrinking at the minimum while preserving the opposite corner", () => {
    expect(resizeModal(panel, "nw", 10000, 10000, viewport)).toEqual({ left: 440, top: 450, width: 800, height: 420 });
    expect(resizeModal(panel, "se", -10000, -10000, viewport)).toEqual({ ...panel, width: 800, height: 420 });
  });

  it("stops enlargement at the viewport inset while preserving the opposite corner", () => {
    expect(resizeModal(panel, "nw", -10000, -10000, viewport)).toEqual({ left: 24, top: 24, width: 1216, height: 846 });
    expect(resizeModal(panel, "se", 10000, 10000, viewport)).toEqual({ ...panel, width: 1376, height: 826 });
  });

  it("fits the panel into a smaller app window even below its normal minimum size", () => {
    expect(constrainModal(panel, { width: 600, height: 350 })).toEqual({ left: 24, top: 24, width: 552, height: 302 });
  });

  it("recovers oversized and offscreen bounds, and expands undersized bounds to the minimum", () => {
    expect(constrainModal({ left: -50, top: 10000, width: 10000, height: 10 }, viewport)).toEqual({ left: 24, top: 556, width: 1552, height: 420 });
  });

  it("handles tiny viewports without negative sizes or losing the panel", () => {
    const tiny = { width: 32, height: 20 };
    const expected = { left: 0, top: 0, width: 32, height: 20 };
    expect(constrainModal(panel, tiny)).toEqual(expected);
    expect(moveModal(panel, 10000, -10000, tiny)).toEqual(expected);
    expect(resizeModal(panel, "nw", 10000, -10000, tiny)).toEqual(expected);
    expect(constrainModal(panel, { width: 0, height: 0 })).toEqual({ left: 0, top: 0, width: 0, height: 0 });
  });
});

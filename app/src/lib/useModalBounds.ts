import { type PointerEvent, type RefObject, useLayoutEffect, useRef, useState } from "react";
import { constrainModal, moveModal, resizeModal, type ModalBounds, type ResizeEdge } from "./modalGeometry";

type Gesture = {
  pointerId: number;
  x: number;
  y: number;
  bounds: ModalBounds;
  edge?: ResizeEdge;
};

/** Pointer capture keeps a floating modal attached to the pointer beyond its header/edges. */
export function useModalBounds(open: boolean, enabled: boolean, panel: RefObject<HTMLDivElement | null>) {
  const [bounds, setBounds] = useState<ModalBounds | null>(null);
  const [interaction, setInteraction] = useState<string>();
  const gesture = useRef<Gesture | null>(null);

  useLayoutEffect(() => {
    if (!open || !enabled) return;
    const el = panel.current;
    const scrim = el?.parentElement;
    if (!el || !scrim) return;
    const fit = () => {
      setBounds((previous) => constrainModal(previous ?? {
        left: el.offsetLeft,
        top: el.offsetTop,
        width: el.offsetWidth,
        height: el.offsetHeight,
      }, { width: scrim.clientWidth, height: scrim.clientHeight }));
    };
    fit();
    const observer = new ResizeObserver(fit);
    observer.observe(scrim);
    return () => {
      observer.disconnect();
      const active = gesture.current;
      gesture.current = null;
      if (active && el.hasPointerCapture(active.pointerId)) el.releasePointerCapture(active.pointerId);
      setInteraction(undefined);
    };
  }, [open, enabled, panel]);

  const start = (e: PointerEvent<HTMLElement>, edge?: ResizeEdge) => {
    if (e.button !== 0 || !e.isPrimary || gesture.current || !bounds) return;
    // Header controls keep their normal click/focus behavior.
    if (!edge && (e.target as Element).closest("button, input, select, textarea, a, [role=button], [contenteditable]")) return;
    e.preventDefault();
    panel.current?.setPointerCapture(e.pointerId);
    gesture.current = { pointerId: e.pointerId, x: e.clientX, y: e.clientY, bounds, edge };
    setInteraction(edge ?? "move");
  };

  const onPointerMove = (e: PointerEvent<HTMLDivElement>) => {
    const active = gesture.current;
    const scrim = panel.current?.parentElement;
    if (!active || active.pointerId !== e.pointerId || !scrim) return;
    const viewport = { width: scrim.clientWidth, height: scrim.clientHeight };
    const dx = e.clientX - active.x;
    const dy = e.clientY - active.y;
    setBounds(active.edge
      ? resizeModal(active.bounds, active.edge, dx, dy, viewport)
      : moveModal(active.bounds, dx, dy, viewport));
  };

  const finish = (e: PointerEvent<HTMLDivElement>) => {
    const active = gesture.current;
    if (!active || active.pointerId !== e.pointerId) return;
    gesture.current = null;
    setInteraction(undefined);
    const el = panel.current;
    if (el?.hasPointerCapture(e.pointerId)) el.releasePointerCapture(e.pointerId);
  };

  return {
    bounds: enabled ? bounds : null,
    interaction,
    start,
    onPointerMove,
    onPointerUp: finish,
    onPointerCancel: finish,
    onLostPointerCapture: finish,
  };
}

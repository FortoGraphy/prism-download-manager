import { type KeyboardEvent, type PointerEvent, useCallback, useEffect, useLayoutEffect, useRef, useState } from "react";
import { constrainSidebarWidth, DEFAULT_SIDEBAR_WIDTH, sidebarWidthLimits } from "./sidebarWidth";
import { useUi } from "./ui";

type Gesture = { pointerId: number; startX: number; width: number; direction: number; handle: HTMLDivElement };

/** One width drives both panels; pointer capture keeps the divider attached during a drag. */
export function useSidebarResize(enabled: boolean) {
  const containerRef = useRef<HTMLDivElement>(null);
  const gesture = useRef<Gesture | null>(null);
  const preferredWidth = useUi((s) => s.sidebarWidth);
  const [viewportWidth, setViewportWidth] = useState(() => window.innerWidth);
  const [dragging, setDragging] = useState(false);
  const width = constrainSidebarWidth(preferredWidth, viewportWidth);
  const limits = sidebarWidthLimits(viewportWidth);

  useLayoutEffect(() => {
    const container = containerRef.current;
    if (!enabled || !container) return;
    const fit = () => setViewportWidth(container.clientWidth);
    fit();
    const observer = new ResizeObserver(fit);
    observer.observe(container);
    return () => observer.disconnect();
  }, [enabled]);

  const finish = useCallback(() => {
    const active = gesture.current;
    if (!active) return;
    gesture.current = null;
    setDragging(false);
    document.body.classList.remove("is-resizing");
    if (active.handle.hasPointerCapture(active.pointerId)) active.handle.releasePointerCapture(active.pointerId);
  }, []);

  useEffect(() => {
    if (!enabled) return;
    window.addEventListener("blur", finish);
    return () => {
      window.removeEventListener("blur", finish);
      finish();
    };
  }, [enabled, finish]);

  const setWidth = (next: number) => useUi.getState().setSidebarWidth(constrainSidebarWidth(next, containerRef.current?.clientWidth ?? viewportWidth));

  const onPointerDown = (event: PointerEvent<HTMLDivElement>) => {
    if (event.button !== 0 || !event.isPrimary || gesture.current) return;
    event.preventDefault();
    event.currentTarget.focus();
    event.currentTarget.setPointerCapture(event.pointerId);
    gesture.current = {
      pointerId: event.pointerId, startX: event.clientX, width,
      direction: getComputedStyle(event.currentTarget).direction === "rtl" ? -1 : 1,
      handle: event.currentTarget,
    };
    document.body.classList.add("is-resizing");
    setDragging(true);
  };

  const onPointerMove = (event: PointerEvent<HTMLDivElement>) => {
    const active = gesture.current;
    if (!active || event.pointerId !== active.pointerId) return;
    setWidth(active.width + (event.clientX - active.startX) * active.direction);
  };

  const onPointerEnd = (event: PointerEvent<HTMLDivElement>) => {
    if (event.pointerId === gesture.current?.pointerId) finish();
  };

  const reset = () => setWidth(DEFAULT_SIDEBAR_WIDTH);
  const onKeyDown = (event: KeyboardEvent<HTMLDivElement>) => {
    if (event.altKey || event.ctrlKey || event.metaKey) return;
    const direction = getComputedStyle(event.currentTarget).direction === "rtl" ? -1 : 1;
    const step = event.shiftKey ? 32 : 8;
    if (event.key === "ArrowLeft") setWidth(width - step * direction);
    else if (event.key === "ArrowRight") setWidth(width + step * direction);
    else if (event.key === "Home") setWidth(limits.min);
    else if (event.key === "End") setWidth(limits.max);
    else if (event.key === "Enter") reset();
    else if (event.key === "Escape" && gesture.current) {
      setWidth(gesture.current.width);
      finish();
    } else return;
    event.preventDefault();
    event.stopPropagation();
  };

  return {
    containerRef, width, dragging, limits,
    dividerProps: {
      onPointerDown, onPointerMove, onPointerUp: onPointerEnd, onPointerCancel: onPointerEnd,
      onLostPointerCapture: onPointerEnd, onDoubleClick: reset, onKeyDown,
    },
  };
}

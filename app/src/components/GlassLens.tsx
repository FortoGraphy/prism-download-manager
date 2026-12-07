import { motion } from "motion/react";
import { useEffect } from "react";
import { useApp } from "../lib/store";

const CONTROLS = ".btn, .tb-btn, .side-item, .segmented__item, .menu__item, .input, .pane__tab, .qtab, .row, .switch, .checkbox, .tcard";

/** One shared surface moves between selections; the real labels stay accessible. */
export function GlassSelection({ id }: { id: string }) {
  const liquid = useApp((s) => s.settings?.appearance.glassStyle === "liquid-glass");
  if (!liquid) return null;
  return (
    <motion.span
      aria-hidden="true"
      className="glass-selection"
      layoutId={id}
      transition={{ type: "spring", stiffness: 480, damping: 36, mass: 0.8 }}
    />
  );
}

/** Track only the nearest control, once per frame, without rendering on pointer movement. */
export function useGlassPointer() {
  const enabled = useApp((s) => s.settings?.appearance.glassStyle === "liquid-glass");
  const motion = useApp((s) => s.settings?.appearance.motion);

  useEffect(() => {
    if (!enabled || motion === "reduced") return;
    const reduced = window.matchMedia("(prefers-reduced-motion: reduce)");
    const fine = window.matchMedia("(any-hover: hover) and (any-pointer: fine)");
    let active: HTMLElement | null = null;
    let frame = 0;
    let x = 0;
    let y = 0;

    const reset = () => {
      cancelAnimationFrame(frame);
      frame = 0;
      if (active) {
        active.removeAttribute("data-lens-hover");
        active.style.removeProperty("--lens-x");
        active.style.removeProperty("--lens-y");
      }
      active = null;
    };
    const paint = () => {
      frame = 0;
      if (!active?.isConnected) return reset();
      const r = active.getBoundingClientRect();
      if (!r.width || !r.height) return reset();
      active.style.setProperty("--lens-x", `${Math.max(0, Math.min(100, ((x - r.left) / r.width) * 100)).toFixed(1)}%`);
      active.style.setProperty("--lens-y", `${Math.max(0, Math.min(100, ((y - r.top) / r.height) * 100)).toFixed(1)}%`);
    };
    const move = (e: PointerEvent) => {
      if (e.pointerType === "touch" || !fine.matches || (motion !== "full" && reduced.matches)) return reset();
      const target = e.target instanceof Element ? e.target.closest<HTMLElement>(CONTROLS) : null;
      if (!target || target.matches(":disabled, [aria-disabled=\"true\"], [data-lens=\"off\"]")) return reset();
      if (active !== target) {
        reset();
        active = target;
        active.setAttribute("data-lens-hover", "");
      }
      x = e.clientX;
      y = e.clientY;
      if (!frame) frame = requestAnimationFrame(paint);
    };
    const leave = (e: PointerEvent) => { if (!e.relatedTarget) reset(); };
    document.addEventListener("pointerover", move, { passive: true });
    document.addEventListener("pointermove", move, { passive: true });
    document.addEventListener("pointerout", leave, { passive: true });
    document.addEventListener("pointercancel", reset, { passive: true });
    document.addEventListener("scroll", reset, { capture: true, passive: true });
    window.addEventListener("blur", reset);
    reduced.addEventListener("change", reset);
    fine.addEventListener("change", reset);
    return () => {
      reset();
      document.removeEventListener("pointerover", move);
      document.removeEventListener("pointermove", move);
      document.removeEventListener("pointerout", leave);
      document.removeEventListener("pointercancel", reset);
      document.removeEventListener("scroll", reset, true);
      window.removeEventListener("blur", reset);
      reduced.removeEventListener("change", reset);
      fine.removeEventListener("change", reset);
    };
  }, [enabled, motion]);
}

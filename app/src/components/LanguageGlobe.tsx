import { useEffect, useMemo, useRef, useState } from "react";
import { getLanguage, LANGUAGES, resolveLanguage, t } from "../lib/i18n";
import { globeDots, LANGUAGE_PLACES } from "../lib/land";
import { useApp } from "../lib/store";

/** The dots of the globe, worked out once. */
let dots: ReturnType<typeof globeDots> | null = null;
const getDots = () => (dots ??= globeDots(5200));

const RAD = Math.PI / 180;
const ease = (x: number) => (x < 0.5 ? 4 * x * x * x : 1 - (-2 * x + 2) ** 3 / 2);

interface View {
  lon: number;
  lat: number;
}

/** Where the globe looks for a language: its place, tilted a little towards the equator. */
function viewOf(code: string): View {
  const [lon, lat] = LANGUAGE_PLACES[code] ?? LANGUAGE_PLACES.en;
  return { lon, lat: lat * 0.7 };
}

function reducedMotion() {
  const m = useApp.getState().settings?.appearance.motion;
  return document.documentElement.classList.contains("reduce-motion") || m === "reduced";
}

/**
 * The language picker of the setup guide: a globe of dots with the languages on a dial beside it.
 * Turning the dial (wheel, arrow keys, a click on a name) turns the globe to where the language
 * is spoken, and a pin drops there. `value` is a language code, or "" for the system's language.
 */
export function LanguageGlobe({ value, onChange }: { value: string; onChange: (code: string) => void }) {
  const options = useMemo(() => [{ code: "", name: t("Same as the system") }, ...LANGUAGES.map((l) => ({ code: l.code as string, name: l.name }))], []);
  const index = Math.max(0, options.findIndex((o) => o.code === value));
  const shown = value || resolveLanguage("");
  const rtl = getLanguage() === "ar" || getLanguage() === "fa";
  const canvas = useRef<HTMLCanvasElement>(null);
  const view = useRef<View>(viewOf(shown));
  const anim = useRef<{ from: View; to: View; start: number; dur: number } | null>(null);
  const ripple = useRef(0);
  const frame = useRef(0);
  const wheel = useRef(0);
  const [size] = useState(236);

  // Draws the globe as it is now; keeps going while it turns or the pin's ripple runs.
  useEffect(() => {
    const el = canvas.current;
    if (!el) return;
    const ctx = el.getContext("2d");
    if (!ctx) return;
    const dpr = window.devicePixelRatio || 1;
    el.width = size * dpr;
    el.height = size * dpr;
    const target = viewOf(shown);
    const place = LANGUAGE_PLACES[shown] ?? LANGUAGE_PLACES.en;
    const still = reducedMotion();
    if (still) {
      view.current = target;
      anim.current = null;
    } else {
      // The short way round.
      let dLon = target.lon - view.current.lon;
      if (dLon > 180) dLon -= 360;
      if (dLon < -180) dLon += 360;
      const far = Math.min(1, (Math.abs(dLon) + Math.abs(target.lat - view.current.lat)) / 180);
      anim.current = { from: { ...view.current }, to: { lon: view.current.lon + dLon, lat: target.lat }, start: performance.now(), dur: 500 + far * 700 };
    }
    ripple.current = 0;

    const draw = (now: number) => {
      let moving = false;
      let turning = false;
      const a = anim.current;
      if (a) {
        const k = Math.min(1, (now - a.start) / a.dur);
        const e = ease(k);
        view.current = { lon: a.from.lon + (a.to.lon - a.from.lon) * e, lat: a.from.lat + (a.to.lat - a.from.lat) * e };
        if (k >= 1) {
          anim.current = null;
          ripple.current = now;
          moving = true;
        } else {
          moving = true;
          turning = true;
        }
      } else if (!ripple.current && !still) ripple.current = now;

      const style = getComputedStyle(el);
      const ink = style.color;
      const accent = `rgb(${style.getPropertyValue("--accent-rgb").trim() || "100 97 242"}`;
      const accentA = (alpha: number) => `rgb(${style.getPropertyValue("--accent-rgb").trim() || "100 97 242"} / ${alpha})`;
      const R = size / 2 - 6;
      const c = size / 2;
      const lon0 = view.current.lon * RAD;
      const lat0 = view.current.lat * RAD;
      const sin0 = Math.sin(lat0);
      const cos0 = Math.cos(lat0);
      ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
      ctx.clearRect(0, 0, size, size);

      // The rim and a soft glow behind it.
      const glow = ctx.createRadialGradient(c, c, R * 0.6, c, c, R * 1.08);
      glow.addColorStop(0, accentA(0));
      glow.addColorStop(0.85, accentA(0.06));
      glow.addColorStop(1, accentA(0));
      ctx.fillStyle = glow;
      ctx.beginPath();
      ctx.arc(c, c, R * 1.08, 0, Math.PI * 2);
      ctx.fill();

      const [pLon, pLat] = place;
      const pl = pLon * RAD;
      const pp = pLat * RAD;
      const near = Math.cos(9 * RAD);
      for (const d of getDots()) {
        const lam = d.lon * RAD - lon0;
        const phi = d.lat * RAD;
        const cp = Math.cos(phi);
        const z = sin0 * Math.sin(phi) + cos0 * cp * Math.cos(lam);
        if (z <= 0.02) continue;
        const x = c + R * cp * Math.sin(lam);
        const y = c - R * (cos0 * Math.sin(phi) - sin0 * cp * Math.cos(lam));
        const r = d.land ? 1.15 + z * 0.35 : 0.7;
        if (d.land) {
          // Close to the language's place: accent.
          const dist = Math.sin(pp) * Math.sin(phi) + Math.cos(pp) * cp * Math.cos(d.lon * RAD - pl);
          if (dist > near) {
            ctx.fillStyle = accent;
            ctx.globalAlpha = 0.55 + z * 0.45;
          } else {
            ctx.fillStyle = ink;
            ctx.globalAlpha = 0.22 + z * 0.68;
          }
        } else {
          ctx.fillStyle = ink;
          ctx.globalAlpha = 0.05 + z * 0.06;
        }
        ctx.beginPath();
        ctx.arc(x, y, r, 0, Math.PI * 2);
        ctx.fill();
      }
      ctx.globalAlpha = 1;

      // The pin, once the globe has turned there.
      const lam = pl - lon0;
      const z = sin0 * Math.sin(pp) + cos0 * Math.cos(pp) * Math.cos(lam);
      if (!turning && z > 0) {
        const x = c + R * Math.cos(pp) * Math.sin(lam);
        const y = c - R * (cos0 * Math.sin(pp) - sin0 * Math.cos(pp) * Math.cos(lam));
        if (ripple.current && !still) {
          const tt = (now - ripple.current) / 1400;
          if (tt < 2) {
            const k = tt % 1;
            ctx.strokeStyle = accentA(0.55 * (1 - k));
            ctx.lineWidth = 1.5;
            ctx.beginPath();
            ctx.ellipse(x, y, 4 + k * 30, (4 + k * 30) * Math.max(0.35, z), 0, 0, Math.PI * 2);
            ctx.stroke();
            moving = true;
          }
        }
        ctx.strokeStyle = accent;
        ctx.lineWidth = 1.5;
        ctx.beginPath();
        ctx.moveTo(x, y);
        ctx.lineTo(x, y - 14);
        ctx.stroke();
        ctx.fillStyle = accent;
        ctx.beginPath();
        ctx.arc(x, y - 16, 4, 0, Math.PI * 2);
        ctx.fill();
        ctx.fillStyle = "#fff";
        ctx.beginPath();
        ctx.arc(x, y - 16, 1.5, 0, Math.PI * 2);
        ctx.fill();
      }
      if (moving) frame.current = requestAnimationFrame(draw);
    };
    cancelAnimationFrame(frame.current);
    frame.current = requestAnimationFrame(draw);
    return () => cancelAnimationFrame(frame.current);
  }, [shown, size]);

  const pick = (i: number) => {
    const next = options[Math.max(0, Math.min(options.length - 1, i))];
    if (next && next.code !== value) onChange(next.code);
  };

  const STEP = 11;
  const RD = size / 2 + 26;
  return (
    <div className={`lglobe${rtl ? " is-rtl" : ""}`}>
      <canvas ref={canvas} className="lglobe__canvas" style={{ width: size, height: size }} aria-hidden />
      <div
        className="lglobe__dial"
        role="listbox"
        tabIndex={0}
        aria-label={t("Language")}
        aria-activedescendant={`lglobe-${options[index].code || "system"}`}
        onKeyDown={(e) => {
          if (e.key === "ArrowDown" || e.key === "ArrowRight") pick(index + 1);
          else if (e.key === "ArrowUp" || e.key === "ArrowLeft") pick(index - 1);
          else if (e.key === "Home") pick(0);
          else if (e.key === "End") pick(options.length - 1);
          else return;
          e.preventDefault();
        }}
        onWheel={(e) => {
          wheel.current += e.deltaY;
          if (Math.abs(wheel.current) >= 60) {
            pick(index + Math.sign(wheel.current));
            wheel.current = 0;
          }
        }}
      >
        {options.map((o, i) => {
          const angle = (i - index) * STEP;
          const far = Math.abs(angle);
          // Five on each side: further ones would run into the note under the globe.
          if (far > 50) return null;
          const on = i === index;
          return (
            <button
              key={o.code || "system"}
              id={`lglobe-${o.code || "system"}`}
              type="button"
              role="option"
              aria-selected={on}
              tabIndex={-1}
              className={`lglobe__item${on ? " on" : ""}`}
              lang={o.code || undefined}
              style={{
                left: rtl ? undefined : size / 2,
                right: rtl ? size / 2 : undefined,
                transform: rtl ? `translate(0, -50%) rotate(${-angle}deg) translateX(${-RD}px)` : `translate(0, -50%) rotate(${angle}deg) translateX(${RD}px)`,
                opacity: on ? 1 : Math.max(0.14, 0.8 - far / 80),
              }}
              onClick={() => pick(i)}
            >
              {on && <span className="lglobe__br" aria-hidden>[</span>}
              {o.name}
              {on && !o.code && <span className="lglobe__sys"> · {LANGUAGES.find((l) => l.code === shown)?.name}</span>}
              {on && <span className="lglobe__br" aria-hidden>]</span>}
            </button>
          );
        })}
      </div>
    </div>
  );
}

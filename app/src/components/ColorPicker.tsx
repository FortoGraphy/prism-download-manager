// The custom accent's colour picker: a small popover with a saturation/brightness square, a hue
// bar, the colour code, an eyedropper where the system has one, and "Save colour".

import { useEffect, useRef, useState, type KeyboardEvent, type PointerEvent } from "react";
import { Icon } from "../design/icons";
import { hexToRgb, hsvToRgb, parseHex, rgbToHex, rgbToHsv } from "../lib/color";
import { t } from "../lib/i18n";

interface EyeDropperApi {
  open(): Promise<{ sRGBHex: string }>;
}
const EyeDropperCtor = (globalThis as { EyeDropper?: new () => EyeDropperApi }).EyeDropper;

type Hsv = [number, number, number];

interface Props {
  value: string;
  /** While dragging: show the colour without saving it. */
  onPreview: (hex: string) => void;
  /** A colour chosen (drag ended, code typed, colour picked). */
  onChange: (hex: string) => void;
  /** Whether this colour is among the saved ones already. */
  isSaved: (hex: string) => boolean;
  onSave: (hex: string) => void;
}

/** A pointer drag over an element, as fractions 0–1 of its width and height. */
function useDrag(onMove: (x: number, y: number, done: boolean) => void) {
  const dragging = useRef(false);
  const at = (e: PointerEvent<HTMLElement>, done: boolean) => {
    const r = e.currentTarget.getBoundingClientRect();
    const x = Math.min(1, Math.max(0, (e.clientX - r.left) / r.width));
    const y = Math.min(1, Math.max(0, (e.clientY - r.top) / r.height));
    onMove(x, y, done);
  };
  return {
    dragging,
    handlers: {
      onPointerDown: (e: PointerEvent<HTMLElement>) => {
        dragging.current = true;
        e.currentTarget.setPointerCapture(e.pointerId);
        at(e, false);
      },
      onPointerMove: (e: PointerEvent<HTMLElement>) => dragging.current && at(e, false),
      onPointerUp: (e: PointerEvent<HTMLElement>) => {
        if (!dragging.current) return;
        dragging.current = false;
        at(e, true);
      },
      onPointerCancel: (e: PointerEvent<HTMLElement>) => {
        if (!dragging.current) return;
        dragging.current = false;
        at(e, true);
      },
    },
  };
}

export function ColorPicker({ value, onPreview, onChange, isSaved, onSave }: Props) {
  const [hsv, setHsv] = useState<Hsv>(() => rgbToHsv(hexToRgb(value)));
  const [code, setCode] = useState(value);
  const hex = rgbToHex(hsvToRgb(...hsv));

  const set = (next: Hsv, commit: boolean) => {
    setHsv(next);
    const h = rgbToHex(hsvToRgb(...next));
    setCode(h);
    if (commit) onChange(h);
    else onPreview(h);
  };

  const sv = useDrag((x, y, done) => set([hsv[0], x, 1 - y], done));
  const hue = useDrag((x, _y, done) => set([Math.min(359, x * 360), hsv[1], hsv[2]], done));

  // A colour from outside (a saved one clicked, another window) moves the picker, unless it's
  // the one being dragged.
  useEffect(() => {
    if (sv.dragging.current || hue.dragging.current || value === hex) return;
    setHsv(rgbToHsv(hexToRgb(value)));
    setCode(value);
  }, [value]);

  const keys = (e: KeyboardEvent, map: Record<string, Hsv>) => {
    const n = map[e.key];
    if (n) {
      e.preventDefault();
      set(n, true);
    }
  };
  const step = (e: KeyboardEvent) => (e.shiftKey ? 0.1 : 0.02);

  const commitCode = () => {
    const h = parseHex(code);
    if (h) set(rgbToHsv(hexToRgb(h)), true);
    else setCode(hex);
  };

  const pick = async () => {
    if (!EyeDropperCtor) return;
    try {
      const r = await new EyeDropperCtor().open();
      const h = parseHex(r.sRGBHex);
      if (h) set(rgbToHsv(hexToRgb(h)), true);
    } catch {
      /* closed with Esc */
    }
  };

  const hueColour = rgbToHex(hsvToRgb(hsv[0], 1, 1));
  const saved = isSaved(hex);
  return (
    <div className="cpick" role="dialog" aria-label={t("Custom")}>
      <div
        className="cpick__sv"
        style={{ ["--hue" as string]: hueColour }}
        role="slider"
        tabIndex={0}
        aria-label={t("Saturation and brightness")}
        aria-valuetext={hex}
        onKeyDown={(e) => {
          const d = step(e);
          const [h, s, v] = hsv;
          keys(e, {
            ArrowLeft: [h, Math.max(0, s - d), v],
            ArrowRight: [h, Math.min(1, s + d), v],
            ArrowUp: [h, s, Math.min(1, v + d)],
            ArrowDown: [h, s, Math.max(0, v - d)],
          });
        }}
        {...sv.handlers}
      >
        <span className="cpick__thumb" style={{ left: `${hsv[1] * 100}%`, top: `${(1 - hsv[2]) * 100}%`, background: hex }} />
      </div>
      <div
        className="cpick__hue"
        role="slider"
        tabIndex={0}
        aria-label={t("Hue")}
        aria-valuemin={0}
        aria-valuemax={359}
        aria-valuenow={Math.round(hsv[0])}
        onKeyDown={(e) => {
          const d = e.shiftKey ? 30 : 5;
          const [h, s, v] = hsv;
          keys(e, {
            ArrowLeft: [Math.max(0, h - d), s, v],
            ArrowDown: [Math.max(0, h - d), s, v],
            ArrowRight: [Math.min(359, h + d), s, v],
            ArrowUp: [Math.min(359, h + d), s, v],
          });
        }}
        {...hue.handlers}
      >
        <span className="cpick__thumb" style={{ left: `${(hsv[0] / 359) * 100}%`, top: "50%", background: hueColour }} />
      </div>
      <div className="cpick__row">
        <label className="cpick__code">
          <span className="cpick__dot" style={{ background: hex }} />
          <input
            value={code}
            spellCheck={false}
            maxLength={7}
            aria-label={t("Colour code")}
            onChange={(e) => setCode(e.target.value)}
            onBlur={commitCode}
            onKeyDown={(e) => {
              if (e.key === "Enter") commitCode();
              if (e.key === "Escape") setCode(hex);
            }}
          />
        </label>
        {EyeDropperCtor && (
          <button type="button" className="btn btn--icon btn--sm" title={t("Pick a colour from the screen")} aria-label={t("Pick a colour from the screen")} onClick={() => void pick()}>
            <Icon name="pipette" size={15} />
          </button>
        )}
      </div>
      <button type="button" className="btn btn--sm cpick__save" disabled={saved} onClick={() => onSave(hex)}>
        <Icon name={saved ? "check" : "plus"} size={14} /> {saved ? t("Saved") : t("Save colour")}
      </button>
    </div>
  );
}

import { type ReactNode, useEffect } from "react";
import { Icon } from "../design/icons";
import { inTauri } from "../lib/api";
import { demoHost } from "../lib/demoHost";
import { t } from "../lib/i18n";
import { win } from "../lib/win";

/** Preview sizes mirror `spec()` in src-tauri/src/windows.rs (used only in the browser preview). */
export const WINDOW_SIZES: Record<string, [number, number]> = {
  capture: [600, 440],
  batch: [820, 600],
  video: [680, 640],
  complete: [500, 300],
  details: [760, 600],
  torrent: [680, 600],
  model: [760, 680],
  tools: [640, 600],
  send: [920, 660],
  addurl: [600, 300],
  mini: [360, 220],
  dropzone: [112, 112],
};

interface Props {
  kind: keyof typeof WINDOW_SIZES;
  title?: ReactNode;
  icon?: ReactNode;
  /** Extra header controls (pin, mini…) before the caption buttons. */
  actions?: ReactNode;
  onClose?: () => void;
  /** Enter presses the main button of the footer, as in any dialog. */
  enterConfirms?: boolean;
  minimizable?: boolean;
  children: ReactNode;
  className?: string;
  bare?: boolean;
}

/** Enter that nothing else has a use for: not in a longer text, and not on a button or a list,
 *  which it presses or opens. */
export function isPlainEnter(e: Pick<KeyboardEvent, "key" | "defaultPrevented" | "repeat" | "isComposing" | "ctrlKey" | "altKey" | "metaKey" | "shiftKey" | "target">): boolean {
  if (e.key !== "Enter" || e.defaultPrevented || e.repeat || e.isComposing || e.ctrlKey || e.altKey || e.metaKey || e.shiftKey) return false;
  const on = e.target as Partial<Element> | null;
  return !on?.closest?.("button, a, select, textarea, [contenteditable], [role=button], [role=option], [role=menuitem], [role=listbox], [role=combobox]");
}

/**
 * Frame for undecorated, transparent secondary windows: rounded glass shell, draggable
 * title bar and its own caption buttons. Shows the native window after the first paint.
 * Outside Tauri the window is staged at its real size on a wallpaper for previews.
 */
export function WindowFrame({ kind, title, icon, actions, onClose, enterConfirms, minimizable, children, className, bare }: Props) {
  useEffect(() => {
    // After the first paint; the timer covers webviews that pause animation frames while hidden.
    let shown = false;
    const show = () => {
      if (!shown) {
        shown = true;
        void win.show();
      }
    };
    requestAnimationFrame(() => requestAnimationFrame(show));
    const timer = window.setTimeout(show, 120);
    return () => window.clearTimeout(timer);
  }, []);

  const close = onClose ?? (() => void win.close());
  useEffect(() => {
    const key = (e: KeyboardEvent) => {
      if (e.key === "Escape" && !e.defaultPrevented && !document.querySelector(".modal-scrim, .menu--floating")) close();
    };
    window.addEventListener("keydown", key);
    return () => window.removeEventListener("keydown", key);
  }, [close]);
  useEffect(() => {
    if (!enterConfirms) return;
    const opened = performance.now();
    const key = (e: KeyboardEvent) => {
      // Not an Enter that was meant for whatever was in front a moment ago.
      if (!isPlainEnter(e) || performance.now() - opened < 400 || document.querySelector(".modal-scrim, .menu--floating")) return;
      document.querySelector<HTMLButtonElement>(".wframe .dialog__footer .btn--primary")?.click();
    };
    window.addEventListener("keydown", key);
    return () => window.removeEventListener("keydown", key);
  }, [enterConfirms]);

  const frame = (
    <div className={`wframe glass-strong ${className ?? ""}`}>
      {!bare && (
        <header className={actions ? "wtitle wtitle--actions" : "wtitle"} data-tauri-drag-region>
          {icon}
          <span className="wtitle__text" data-tauri-drag-region>
            {title}
          </span>
          {actions}
          <div className="caption">
            {minimizable && (
              <button type="button" className="caption__btn" aria-label={t("Minimize")} onClick={() => void win.minimize()}>
                <Icon name="minimize" size={16} strokeWidth={1.25} />
              </button>
            )}
            <button type="button" className="caption__btn caption__btn--close" aria-label={t("Close")} onClick={close}>
              <Icon name="close" size={16} strokeWidth={1.4} />
            </button>
          </div>
        </header>
      )}
      {children}
    </div>
  );

  // In the app and on the website's live demo, the window is the frame; elsewhere (dev preview) it sits on a pretend desktop.
  if (inTauri || demoHost()) return frame;
  const [w, h] = WINDOW_SIZES[kind];
  return (
    <div className="preview-desktop">
      <div className="preview-window" style={{ width: w, height: h }}>
        {frame}
      </div>
    </div>
  );
}

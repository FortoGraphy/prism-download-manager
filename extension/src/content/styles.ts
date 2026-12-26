/**
 * Styles for the in-page video button (inside a shadow root). Plain on purpose (#369): solid
 * colours, no backdrop-filter, filter or shadow, and nothing that keeps animating (the spinner
 * turns only while the open menu waits for the qualities). Chromium shows a video through the
 * GPU's overlay (which RTX Video Super Resolution and HDR need) only while nothing above it has
 * to read its pixels; a blurred, see-through button made it composite the video like any page
 * content instead.
 */
export const VIDEO_BUTTON_CSS = `
:host { all: initial; }
* { box-sizing: border-box; }
.wrap {
  position: fixed; top: 0; left: 0;
  font: 500 12.5px/1.2 ui-sans-serif, system-ui, -apple-system, "Segoe UI", Roboto, "Helvetica Neue", Arial, sans-serif;
  color: #f3f5fb;
  opacity: 0; transform: translate(var(--x, 0px), var(--y, 0px));
  transition: opacity .12s ease;
  pointer-events: none;
  -webkit-font-smoothing: antialiased;
}
.wrap.show { opacity: 1; }
.wrap.show .pill, .wrap.show .dismiss, .wrap.show .menu, .wrap.show .grip { pointer-events: auto; }
.controls { display: flex; align-items: center; gap: 4px; }
/* "Let me move the video button" (#366): a grip before the button; the whole button can be dragged. */
.grip { display: none; }
.wrap.movable .grip {
  display: block; flex: none; width: 14px; height: 32px; border-radius: 7px; cursor: grab;
  background-image: radial-gradient(circle, rgba(243,245,251,.6) 1px, transparent 1.5px);
  background-size: 4px 4px; background-position: center; background-repeat: space;
}
.wrap.movable .controls { touch-action: none; user-select: none; -webkit-user-select: none; }
.wrap.dragging, .wrap.dragging * { cursor: grabbing !important; transition: none !important; }
.glass { background: #1c1f29; border: 1px solid rgba(255,255,255,.18); }
.pill {
  display: inline-flex; align-items: center; gap: 7px;
  height: 32px; padding: 0 10px 0 9px; border-radius: 999px;
  cursor: pointer; color: inherit; font: inherit; letter-spacing: .01em;
  outline: none; user-select: none; white-space: nowrap;
  transition: background .15s ease, border-color .15s ease;
}
.dismiss {
  display: inline-grid; place-items: center;
  width: 32px; height: 32px; padding: 0; border-radius: 50%;
  color: inherit; cursor: pointer;
}
.pill:hover, .pill[aria-expanded="true"], .dismiss:hover {
  border-color: rgba(184,195,255,.6);
  background: #282c3a;
}
.pill:focus-visible, .dismiss:focus-visible {
  outline: 2px solid #b8c3ff; outline-offset: 2px;
}
.pill .label { font-weight: 600; }
.pill .chev { opacity: .7; display: inline-flex; transition: transform .15s ease; }
.pill[aria-expanded="true"] .chev { transform: rotate(180deg); }
.pill.done { border-color: rgba(79,224,163,.55); }
.pill.err { border-color: rgba(255,107,139,.6); }
.prism-mark { display: block; }
.menu {
  position: absolute; left: var(--menu-x); top: calc(100% + 6px);
  width: var(--menu-width); max-height: var(--menu-height); overflow: auto;
  border-radius: 14px; padding: 6px;
  display: none;
  scrollbar-width: thin; scrollbar-color: rgba(255,255,255,.25) transparent;
}
.menu.open { display: block; animation: pop .14s ease-out; }
.menu.up { top: auto; bottom: calc(100% + 6px); }
@keyframes pop { from { opacity: 0; transform: translateY(-4px); } to { opacity: 1; transform: none; } }
.head { display: flex; align-items: center; gap: 8px; padding: 6px 8px 8px; border-bottom: 1px solid rgba(255,255,255,.08); margin-bottom: 4px; }
.head .t { flex: 1; min-width: 0; font-weight: 600; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
.head .src { font-size: 10.5px; text-transform: uppercase; letter-spacing: .08em; color: rgba(243,245,251,.5); }
.group { padding: 8px 8px 4px; font-size: 10.5px; text-transform: uppercase; letter-spacing: .08em; color: rgba(243,245,251,.48); }
.item {
  display: flex; align-items: center; gap: 10px; width: 100%;
  padding: 8px; border: 0; border-radius: 9px; background: transparent;
  color: inherit; font: inherit; text-align: start; cursor: pointer;
}
.item:hover, .item:focus-visible { background: rgba(255,255,255,.09); outline: none; }
.item .ic { flex: none; display: inline-flex; color: #a9b6ff; }
.item .tx { flex: 1; min-width: 0; }
.item .l { display: block; font-weight: 600; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
.item .d { display: block; margin-top: 2px; font-size: 11px; color: rgba(243,245,251,.55); white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
.item .go { opacity: 0; color: #cfd6ff; display: inline-flex; transition: opacity .12s; }
.item:hover .go { opacity: 1; }
.note { margin: 4px; padding: 8px 10px; border-radius: 9px; font-size: 11.5px; line-height: 1.4; color: #ffd9a8; background: rgba(255,170,60,.10); border: 1px solid rgba(255,170,60,.18); }
.empty, .loading { padding: 14px 10px; color: rgba(243,245,251,.65); display: flex; align-items: center; gap: 10px; }
.spin { width: 16px; height: 16px; border-radius: 50%; border: 2px solid rgba(255,255,255,.18); border-top-color: #b8c3ff; animation: r .7s linear infinite; }
@keyframes r { to { transform: rotate(360deg); } }
/* Compact (#215): a small round Prism button; its close button shows on hover, as a badge. */
.wrap.compact .controls { position: relative; }
.wrap.compact .pill { width: 34px; height: 34px; padding: 0; gap: 0; justify-content: center; }
.wrap.compact .pill .label, .wrap.compact .pill .chev { display: none; }
.wrap.compact .prism-mark { width: 20px; height: 20px; }
.wrap.compact .grip { display: none; }
.wrap.compact .dismiss {
  position: absolute; top: -6px; left: -6px; width: 18px; height: 18px;
  opacity: 0; transform: scale(.7); transition: opacity .12s ease, transform .12s ease;
}
.wrap.compact .dismiss svg { width: 11px; height: 11px; }
.wrap.compact .controls:hover .dismiss, .wrap.compact .dismiss:focus-visible { opacity: 1; transform: none; }
.wrap.compact .pill.done { outline: 2px solid rgba(79,224,163,.6); outline-offset: 1px; }
.wrap.compact .pill.err { outline: 2px solid rgba(255,107,139,.65); outline-offset: 1px; }
@media (prefers-reduced-motion: reduce) { .wrap, .menu.open { transition: none; animation: none; } }
`;

/**
 * Finished-download toast (Shadow DOM, bottom corner). Same tokens as the extension popup:
 * light/dark by `prefers-color-scheme`, logical placement for RTL.
 */
export const TOAST_CSS = `
:host { all: initial; }
* { box-sizing: border-box; }
.toast {
  --bg: rgba(255, 255, 255, .84);
  --text: #141824;
  --text-2: #586079;
  --text-3: #8a91a8;
  --ok: #18a46b;
  --bad: #e5484d;
  --border: rgba(255, 255, 255, .9);
  --track: rgba(20, 30, 60, .10);
  position: fixed;
  inset-inline-end: 20px;
  bottom: 20px;
  width: 346px;
  max-width: calc(100vw - 32px);
  padding: 12px 14px 13px;
  border-radius: 14px;
  color: var(--text);
  background:
    radial-gradient(120% 120% at 0% 0%, rgba(126, 146, 255, .18), transparent 58%),
    var(--bg);
  border: 1px solid var(--border);
  box-shadow: 0 18px 46px rgba(20, 24, 60, .22), 0 1px 0 rgba(255, 255, 255, .7) inset;
  font: 13px/1.4 ui-sans-serif, system-ui, -apple-system, "Segoe UI Variable Text", "Segoe UI", Roboto, "Helvetica Neue", Arial, sans-serif;
  -webkit-font-smoothing: antialiased;
  opacity: 0;
  transform: translateY(8px);
  transition: opacity .18s ease, transform .18s ease;
  pointer-events: none;
}
.toast.show { opacity: 1; transform: none; pointer-events: auto; }
@media (prefers-color-scheme: dark) {
  .toast {
    --bg: rgba(24, 27, 38, .96);
    --text: #eef1fa;
    --text-2: #a9b0c6;
    --text-3: #727a93;
    --ok: #3ddc97;
    --bad: #ff6b72;
    --border: rgba(255, 255, 255, .12);
    --track: rgba(255, 255, 255, .08);
    background:
      radial-gradient(120% 120% at 0% 0%, rgba(94, 110, 255, .16), transparent 58%),
      var(--bg);
    box-shadow: 0 18px 46px rgba(0, 0, 0, .55), 0 1px 0 rgba(255, 255, 255, .08) inset;
  }
}
.toast.failed { --ok: var(--bad); }
.toast.failed .bar { display: none; }
.head { display: flex; align-items: center; gap: 7px; margin-bottom: 9px; }
.mark { display: block; flex: none; }
.title { font-size: 12px; font-weight: 600; letter-spacing: -.005em; color: var(--text); }
.spacer { flex: 1; }
.x {
  width: 22px; height: 22px; padding: 0; border: 0; border-radius: 7px; display: grid; place-items: center;
  background: transparent; color: var(--text-3); cursor: pointer;
}
.x:hover { background: color-mix(in srgb, var(--text) 8%, transparent); color: var(--text); }
.x:focus-visible, .body:focus-visible { outline: 2px solid var(--ok); outline-offset: 2px; }
.body {
  display: flex; align-items: center; gap: 10px; width: 100%;
  padding: 0; border: 0; background: transparent; color: inherit; font: inherit; text-align: start;
}
.body[role="button"] { cursor: pointer; }
.kind {
  width: 30px; height: 30px; flex: none; border-radius: 9px; display: grid; place-items: center;
  color: var(--ok); background: color-mix(in srgb, var(--ok) 14%, transparent);
}
.tx { flex: 1; min-width: 0; }
.name {
  display: block; font-weight: 600; font-size: 13px; line-height: 1.3;
  white-space: nowrap; overflow: hidden; text-overflow: ellipsis;
}
.meta { display: flex; align-items: baseline; gap: 8px; margin-top: 2px; font-size: 11px; color: var(--text-2); }
.meta .left { min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
.meta .sz { margin-inline-start: auto; color: var(--text-3); font-variant-numeric: tabular-nums; white-space: nowrap; }
.bar { display: block; height: 4px; margin-top: 8px; border-radius: 999px; background: var(--track); overflow: hidden; }
.bar i { display: block; height: 100%; width: 100%; background: color-mix(in srgb, var(--ok) 55%, transparent); }
@media (prefers-reduced-motion: reduce) { .toast { transition: none; } }
`;

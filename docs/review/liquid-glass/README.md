# Liquid Glass review captures

Captured on December 4, 2026 using Playwright with headless Google Chrome
158.0.8127.108, a 1440 × 1000 CSS-pixel viewport, device scale factor 1, and
the English browser demo backend. Fonts were allowed to load and the UI was
allowed to settle before each unmodified PNG capture.

## Source and scenarios

The **before** captures use the actual baseline commit
`fb99f7c25cb600bbb4c263b2f5479573954b4724`, extracted with `git archive` into
a temporary directory. Its app dependencies were junctioned to the existing
local installation. The **after** and **settings** captures use commit
`97a5274670d14cc4df96bfdb042ff14a0655eb39`. Baseline and current Vite servers
ran sequentially on separate temporary localhost ports to avoid a shared
dependency optimization cache conflict. Capture scripts and logs stayed outside
the repository; only the PNGs and this description are included here.

| File | Scenario | Query and route |
| --- | --- | --- |
| `before-dark.png` | Baseline main window, dark theme | `?theme=dark#/` |
| `before-light.png` | Baseline main window, light theme | `?theme=light#/` |
| `after-dark.png` | Current main window, dark Liquid Glass | `?theme=dark&glass=liquid-glass#/` |
| `after-light.png` | Current main window, light Liquid Glass | `?theme=light&glass=liquid-glass#/` |
| `settings-dark.png` | Current Settings → Appearance, dark Liquid Glass | `?theme=dark&glass=liquid-glass&sheet=settings:appearance#/` |
| `settings-light.png` | Current Settings → Appearance, light Liquid Glass | `?theme=light&glass=liquid-glass&sheet=settings:appearance#/` |

The demo simulates live downloads, so progress, speed, and timestamps can vary
between captures. All six captures were visually inspected.

## Focused browser smoke checks

All of the following passed using browser mouse interactions or actual viewport
changes, with DOM geometry and computed styles checked afterward:

- Dragging the Settings header by 55 × 35 pixels moved the panel by that amount.
- Dragging the east resize edge by 65 pixels increased the panel width by 65
  pixels without moving its left edge.
- Dragging the northwest corner by −30 × −25 pixels increased width and height
  while preserving the opposite corner.
- Dragging beyond the top-left viewport boundary stopped the panel at the
  intended 24-pixel inset.
- Resizing the viewport to 700 × 500 kept the panel at `(24, 24)` with dimensions
  `652 × 452`, fully within the intended viewport inset.
- Switching between Classic and Liquid Glass updated the selected surface style.
- Switching between Light and Dark preserved the selected Liquid Glass style.
- Turning Background blur off applied the `no-blur` class and changed the
  Settings content pane's computed `backdrop-filter` to `none`; turning it on
  removed the class.
- No uncaught JavaScript errors occurred during the completed capture/check run.

## Limits

These captures and checks cover Chrome's browser demo, not the native Tauri
application or real download/persistence behavior. They do not verify Windows
Mica, macOS vibrancy, OS-driven reduced transparency, an unsupported WebView,
native interface zoom, touch input, all eight resize handles, or accessibility
with assistive technology. The small-window check verifies panel bounds, not
every Settings control's layout. Rust/native compilation was not part of this
browser pass.

# Liquid Glass review captures

The baseline captures were taken on December 4, 2026. The six Liquid Glass
appearance captures were refreshed on December 7, 2026 after adding the glass
lens effects, restoring the original theme button, and adding the resizable
sidebar and development preview. Both historical runs used Playwright with
headless Google Chrome 158.0.8127.108, a 1440 × 1000 CSS-pixel viewport, device
scale factor 1, and the English browser demo backend. Fonts were allowed to load
and the UI was allowed to settle before
each unmodified PNG capture. The screenshots were not composited or retouched.

## Source and scenarios

The **before** captures retain the actual baseline commit
`fb99f7c25cb600bbb4c263b2f5479573954b4724`, originally extracted with
`git archive` into a temporary directory. They have not been recaptured from the
updated code. All six December 7 appearance captures use application code from
commit `ffa121342f00c0683e5e790aea6b09bd46f322c6` through the local Vite development
server. Each updated scenario used a fresh browser context to avoid carrying
saved sidebar widths or other UI preferences between captures. Capture scripts
and logs stayed outside the repository; only the PNGs and this description are
included here.

| File | Scenario | Query and route |
| --- | --- | --- |
| `before-dark.png` | Baseline main window, dark theme | `?theme=dark#/` |
| `before-light.png` | Baseline main window, light theme | `?theme=light#/` |
| `after-dark.png` | December 7 main window, dark Liquid Glass | `?theme=dark&glass=liquid-glass#/` |
| `after-light.png` | December 7 main window, light Liquid Glass | `?theme=light&glass=liquid-glass#/` |
| `settings-dark.png` | December 7 Settings → Appearance, dark Liquid Glass | `?theme=dark&glass=liquid-glass&sheet=settings:appearance#/` |
| `settings-light.png` | December 7 Settings → Appearance, light Liquid Glass | `?theme=light&glass=liquid-glass&sheet=settings:appearance#/` |
| `hover-selection-dark.png` | Active filter, selected Ubuntu download, Music item hovered | `?theme=dark&glass=liquid-glass#/`, then mouse interactions |
| `sidebar-resized-light.png` | Sidebar widened from 228 to 320 px, divider focused | `?theme=light&glass=liquid-glass#/`, then divider drag |

The demo simulates live downloads, so progress, speed, and timestamps can vary
between captures. All eight historical captures were visually inspected. A still
image shows the lens appearance; use the development preview to review its motion.

## Download progress details review — December 11, 2026

The download-window changes were reviewed in the unmodified live development
preview using its shared simulated backend. Manual and automatic requests now
reuse the same per-download progress window. The separate right-click **Details**
action is removed. Legacy `details/<id>` preview and website-demo links are
normalized to `progress/<id>`, so they reuse that same window. With **More details**
open, **Speed Details** appears between **Fewer details** and **Limit** as a
disclosure button: a right arrow opens the existing speed graph and
Now/Average/Peak statistics, and a left arrow closes
them. The arrow follows the surrounding RTL layout. **Fewer details** hides the
graph and its disclosure button; **More details** restores the expanded view.
The Speed Details preference is remembered when the window is reopened. The
website demo's generated app bundle is refreshed to include the same behavior.

The three December 11 progress-window captures use application commit `2a0ccaa`
on Prism 1.3.3, plus the host's legacy details-route alias added in the accompanying
review commit. They use the live `/preview.html` host in headless Google Chrome
159.0.8154.59, the English simulated backend, a 1440 × 1000 CSS-pixel viewport
and device scale factor 1. The states are selected through the real disclosure
buttons; the screenshots
are not composited or retouched. Progress, speed and timestamps are simulated
and vary between captures. The eight historical appearance captures above retain
their original source commits and dates.

| File | Scenario | Preview query |
| --- | --- | --- |
| `progress-dark.png` | Expanded dark Liquid Glass progress window, speed graph and statistics visible | `?theme=dark&glass=liquid-glass&open=progress/demo0` |
| `progress-light.png` | Expanded light Liquid Glass progress window, speed graph and statistics visible | `?theme=light&glass=liquid-glass&open=progress/demo0` |
| `progress-collapsed-dark.png` | Expanded dark progress window, Speed Details graph hidden and right arrow visible | `?theme=dark&glass=liquid-glass&open=progress/demo0` |

The graph-hidden capture keeps the connections and file map expanded. Only the
Speed Details disclosure is closed.

Final verification of the integrated code on December 11, 2026 passed:

- App tests: 167 tests across 22 files. New coverage verifies that manual and
  automatic download-window requests use the same progress route, and that the
  context menu omits Details while retaining its download controls.
- Extension tests: 73 tests across 10 files.
- Both type checks and production builds, including Chromium and Firefox
  extension packages.
- `node site/tools/build-demo.mjs`, refreshing the website demo bundle.
- `git diff --check`.
- Chrome browser checks: **147 assertions**, comprising all 75 compatibility
  regressions rerun against the integrated code and 72 progress-window and
  built website-demo checks. No uncaught JavaScript errors occurred.

The browser run used the same headless Chrome version, viewport and device scale
factor as the new captures. It covered all four surface-style/theme combinations,
real disclosure clicks, Space/Enter activation, More/Fewer details, speed-limit
control fitting, preferences through reopen/reload, single-popup requests,
context-menu removal, Persian arrows and legacy routes. The built website demo
checks covered its speed graph, popup reuse and close behavior. The 75 rerun
compatibility regressions cover the sidebar, paired column widths, Settings,
Compact view, localization and preview caption controls described in the earlier
1.3.3 compatibility record below.

## Focused browser smoke checks

The December 7 pass completed 34 assertions using actual mouse/keyboard input,
page reloads and viewport changes, with DOM geometry and computed styles checked
afterward. The Arabic layout check changed language through the existing app
settings action before testing pointer and keyboard behavior.

- Dragging the sidebar divider by 92 px changed its width from 228 to 320 px
  and preserved the 8 px gutter. Reloading restored the saved 320 px width.
- Left/Right changed width by 8 px, Shift increased the step to 32 px, and
  Home/End selected the 180/420 px limits. Enter and double-click restored 228 px.
- A 760 px viewport constrained the preferred 320 px width to 256 px; growing
  the viewport restored 320 px. Compact view removed the divider.
- Arabic right-to-left layout widened the sidebar when dragged left and used
  the matching arrow direction.
- Selecting the Active filter moved the glass capsule, and download row
  selection remained functional. Moving across Music changed the highlight
  coordinates from 11.3% to 87.7%; its icon reached a scale of 1.13.
- The original theme button remained 30 × 30 px with one icon, opted out of
  pointer lens tracking, and switched between Light and Dark.
- Dragging Settings by 55 × 35 px moved it by that amount. East-edge and
  northwest-corner resizing preserved the expected opposite edges.
- Dragging Settings beyond the viewport clamped it to the 24 px inset.
  A 700 × 500 viewport kept it at `(24, 24)` with dimensions `652 × 452`.
- Classic removed the glass selection capsules. Changing theme preserved the
  selected Liquid Glass surface style.
- Disabling Background blur gave the lens an opaque fill with computed
  `backdrop-filter: none`. Both the Reduced setting and emulated system reduced
  motion disabled pointer tracking.
- The full development preview opened the existing progress-window speed graph;
  its secondary window could be dragged and closed.
- No uncaught JavaScript errors occurred during the completed run.

## Compatibility with 1.3.2

On December 7, 2026 the PR was merged with upstream `main` at `c44230e`
(Prism 1.3.2). The combined UI preserves the new collapsed icon rail alongside
the adjustable sidebar: the divider disappears while collapsed, both layout
preferences survive reloads, and expanding fits the current viewport while
retaining the preferred width. The new Greek catalog includes the appearance
and divider labels; its plural-form check now handles plain English entries.

Validation of the combined code passed:

- App tests: 155 tests across 21 files, including three new saved-layout
  regression tests for preferences from both versions.
- App type check and production build.
- Extension tests: 73 tests across 10 files, plus type check and both
  Chromium and Firefox builds.
- Chrome browser checks: 96 assertions, including the original 34 scenarios,
  56 icon-rail checks across Classic/Liquid Glass in light/dark, and six Greek
  localization checks. No uncaught JavaScript errors.
- `git diff --check`.

The browser run used the same Chrome version, English locale, 1440 × 1000
viewport and device scale factor as the capture run above. The rail checks
verified its 60 px width and 8 px gutter, navigation, hidden divider, saved
320 px expanded width through collapse/reload/expand, and viewport fitting
after resizing the window while collapsed. The Greek checks changed the
language through the existing settings action. Temporary rail screenshots
and scripts stayed outside the repository; the eight committed captures
above still document application code from `ffa1213`.

## Compatibility with 1.3.3

On December 10, 2026 the PR was merged with upstream `main` at `7a413e5`
(Prism 1.3.3). The UI persistence conflict now keeps upstream's paired column
resizing API alongside the preferred sidebar width and collapsed icon rail.
The demo settings include the new background-only completion-window preference
while retaining the independent theme and surface style.

The new Persian catalog includes the appearance and sidebar-divider labels.
The upstream System title bar and Sidebar sections controls remain available.
System title bar applies native-frame CSS only inside Tauri, so secondary
windows in the browser preview retain working caption controls.

Validation of the combined code passed:

- App tests: 161 tests across 21 files, including a saved-layout regression
  for paired column widths and two caption-control cases covering browser and
  native environment detection.
- App type check and production build.
- Extension tests: 73 tests across 10 files, plus type check and both
  Chromium and Firefox builds.
- Chrome browser checks: 75 assertions across both surface styles and themes,
  with no uncaught JavaScript errors. They cover sidebar pointer/keyboard
  resizing, collapse/reload/expand persistence and viewport fitting, paired
  column resizing, hidden sidebar sections and navigation, Settings movement
  and resizing, Compact view, Persian labels and RTL, and preview caption
  controls with System title bar enabled.
- `git diff --check`.

The December 10 browser pass used headless Chrome 159.0.8154.59, a 1440 × 1000
CSS-pixel viewport and the shared simulated backend. Three temporary screenshots
were visually inspected. The eight committed screenshots retain their original
capture commits and dates. Rust compilation and native application behavior
remain subject to the limitations below.

## Compatibility with 1.3.4

On December 16, 2026 the PR was merged with upstream `main` at `b6cece3`
(Prism 1.3.4). Conflict resolutions retain the preferred sidebar width and
upstream menu identity handling, independent demo theme/surface preferences and
all new download/proxy defaults, and the integrated Speed Details footer with
the upstream fix that starts a per-download limit at the saved Settings rate.

All locale conflicts retain both Speed Details and Choose files translations.
The new Bangla catalog includes the seven appearance, sidebar and Speed Details
labels. Both preview hosts use the native 680 × 560 size for the new torrent
file-selection window. The website demo app was rebuilt from the combined code
instead of retaining either branch’s generated assets.

Validation of the combined code passed:

- App tests: 183 tests across 23 files, including all 44 localization tests.
- App type check and production build.
- Extension tests: 74 tests across 10 files, plus type check and both
  Chromium and Firefox builds.
- `node site/tools/build-demo.mjs`.
- Focused browser checks in the live development preview: Speed Details opens
  the graph and Now/Average/Peak statistics; Fewer/More details hides and restores
  them; enabling Limit uses the saved 5 MB/s rate while the global limiter is off;
  reopening the same download keeps one progress popup; the torrent context menu
  retains Choose files and omits Details; Choose files opens at 680 × 560.
- `git diff --check`.

This focused browser pass does not repeat the historical 147-assertion suite.
The committed screenshots retain their original capture dates and source commits.
Rust tests, Clippy and native application checks remain outstanding because the
local machine has no Rust toolchain.

## Limits

These captures and checks cover Chrome’s simulated browser backend. They do not
establish native Tauri settings persistence after restart, real downloads,
Windows Mica, macOS vibrancy, OS-driven reduced transparency, behavior in a
WebView without backdrop filters, native interface zoom, touch gestures, all
eight Settings resize handles, or accessibility with assistive technology.
Sidebar persistence was verified through browser reloads. The small-window
check verifies panel bounds, not every Settings control’s layout. Rust tests
and Clippy remain unrun locally because Cargo is unavailable.

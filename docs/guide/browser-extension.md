# Installing the Prism browser extension

The extension is what makes Prism feel like magic in the browser:

* clicking a download link opens Prism's **Download File** window instead of the browser's
  download bar (hold **Alt** while clicking to let the browser handle it),
* a **Download video** button appears over video players — choose **MP4 + quality** or
  **MP3**,
* right-click menu: *Download with Prism*, *Download all links / images / videos*,
* the toolbar popup lists every video and audio stream found on the page.

> The Prism **app must be installed first** — the extension talks to it through a small
> helper that the installer registers. Prism → **Settings → Browser integration** shows the
> status of every browser and repairs it with one click.

> **Easiest way:** Prism guides you through this on first start, and any time from
> **Settings → Browser integration**: it opens the store page in the browser you pick and
> turns green when the extension connects.

## Chrome, Edge, Brave, Opera, Vivaldi, Helium (Chrome Web Store)

**[Prism Download Manager in the Chrome Web Store](https://chromewebstore.google.com/detail/prism-download-manager/mmcdeiglkbfbicdjboocmhehodogilfl)**

1. Open the link above in your browser.
2. Click **Add to Chrome** (Brave: *Add to Brave*, Opera: *Add to Opera*), then **Add
   extension**.
3. Pin the Prism icon: click the puzzle icon in the toolbar → pin **Prism**.
4. Click the Prism icon — it should say **Connected**.

The store keeps the extension up to date by itself.

* **Edge:** the first time, Edge asks to *Allow extensions from other stores* at the top of
  the page — click **Allow**, then **Add to Chrome**.
* **Opera:** Opera first offers its free *Install Chrome Extensions* add-on — add it, then come
  back to the store page.

### Added Prism by hand before?

Versions before 1.1.0 loaded the extension with *Developer mode → Load unpacked*. That copy
doesn't update by itself, and the browser won't add the store version while it's installed:
open `chrome://extensions` (`edge://extensions`, `brave://extensions`, …), click **Remove**
under Prism, then add it from the store. Prism keeps working with both, so nothing else
changes.

## Firefox, Zen and Waterfox

Open [Prism in Firefox Add-ons](https://addons.mozilla.org/firefox/addon/prism-download-manager/)
and click **Add to Firefox** (Firefox 140 or later). Zen and Waterfox are built on Firefox: the
same page works there, and the add-on updates itself.

### Prefer to add it by hand?

Firefox keeps an extension added by hand only until it restarts, unless it is a Developer
Edition, Nightly or ESR:

* **Try it now (until restart):** open **`about:debugging#/runtime/this-firefox`** →
  **Load Temporary Add-on…** → pick `manifest.json` inside the **`firefox`** folder. Prism →
  Settings → Browser integration shows the folder (it's also in `prism-firefox.zip` on the
  [latest release](https://github.com/FortoGraphy/prism-download-manager/releases/latest)).
* **Permanent (Firefox Developer Edition / Nightly / ESR):** open `about:config`, set
  `xpinstall.signatures.required` to `false`, then open `about:addons` → gear icon →
  **Install Add-on From File…** → pick `prism-firefox.zip`.

## Already using IDM or another download manager?

Their browser extensions compete for the same downloads. Disable (or remove) the
*IDM Integration Module* or similar extensions in `chrome://extensions`, otherwise they may
grab downloads before Prism sees them.

## Troubleshooting

| Symptom | Fix |
|---|---|
| Popup says **Not connected** / *Prism isn't reachable* | Start Prism (it lives in the tray), then click **Retry** in the popup. Still failing → Prism → Settings → Browser integration → **Repair**, then restart the browser. |
| *Failed to start native messaging host* (Windows) while Prism runs and Browser integration is green | The browser couldn't start Prism's helper. Update Prism: since 1.2.6 the helper no longer needs the Visual C++ Redistributable. Still failing → Windows lacks the `ComSpec` variable, which Chrome needs to start any helper: run `setx ComSpec "%SystemRoot%\system32\cmd.exe"` in a terminal, then quit the browser completely and start it again. Chrome started with `--enable-logging --v=1` writes the reason to its log (search for `launch_context_win`). |
| Downloads still go to the browser | Make sure *Capture downloads* is on in the popup; check the file type is in Settings → File types (e.g. images are not captured by default); `blob:` downloads (some web apps) can't be handed over. |
| No **Download video** button | Hover the video; check *Show video button* in the extension options; reload the page after installing. |
| The store says Prism is already added, but it's the old copy | Remove the copy you added by hand (see *Added Prism by hand before?*), then add it from the store. |
| "Extension ID" mismatch in Browser integration | You loaded a modified copy — use the store version; its ID is `mmcdeiglkbfbicdjboocmhehodogilfl`. |
| Linux Flatpak/Snap browsers | Flatpak browsers can't run native helpers (browser limitation). Snap Firefox asks for permission once. Use a deb/rpm browser for full integration. |

## Adding it by hand instead

Rather not use the store? Download `prism-chromium.zip` from the
[latest release](https://github.com/FortoGraphy/prism-download-manager/releases/latest) (or
build it with `npm run build --prefix extension`), unzip it into a folder that stays, then on
the browser's extensions page turn on **Developer mode** → **Load unpacked** → that folder.
Prism → Settings → Browser integration → *Add it by hand instead* walks you through it with
the folder Prism keeps up to date. A copy added by hand doesn't update by itself (click ↻ next
to Prism after a Prism update), and it has the same ID as the store version, so only one of
them can be installed at a time.

## Media previews in the popup

Under the media list, the popup shows what those streams actually are, so you can pick the right
row before committing a download. Previews are best effort: any failure falls back to the plain
kind icon, and nothing about them changes how capture or downloads work. The number on the toolbar
icon counts the rows you see — one row per stream, so an icon reading 3 means three videos, not
three HTTP responses.

* **Streams keep their row and their Download button.** Progressive video rows gain a full-width 94 px
  strip — the strip is the control, there is no button on top of the poster: hovering plays a silent looping
  preview, clicking it plays with sound on Prism's own bar (the browser's player overlay never opens), clicking
  again takes sound off and keeps the silent loop going. Starting a preview moves focus out of the page, so
  keyboard input goes to the popup, not to the site behind it. Only one preview plays at a time — starting
  another stops the previous one. Audio rows get a play/pause button plus a seek slider, and the button shows a
  pause face while that row owns playback; the slider stays disabled until that file's own response shows
  byte-range support (a partial reply or an `Accept-Ranges` advertisement — Prism never sends its own probe
  request). Closing the popup ends playback (previews live inside the popup).
* **Rows belong to the view you are looking at.** Media lists follow the tab: navigating clears them, and so does
  a single-page app changing views without a navigation (`history.pushState`) — an open popup notices within a
  few seconds, releases any preview from the previous view, and lists only what the new view asked for. Nothing
  from a page you left keeps playing in a strip you are watching now.
* **HLS/DASH rows stay metadata only**: name, quality, size and the poster the page declares
  (**Stream manifest · Download in Prism**). Prism never demuxes a manifest for a preview.
* **One video gets one row, whatever the player fetched.** Players often request the same video several times —
  an HD copy, an SD copy, and addresses whose signature refreshes mid-playback. Those copies share a row, listed
  best quality first, so clicking a player never multiplies the list. The chip at the row's top-left names the copy
  in use; open it for every address the site requested. Choosing an entry switches what the row previews *and* what
  its Download button sends: each address is its own file, sent with its recorded headers, so nothing is hidden away.
  A lone stream shows no chip, because there is nothing to choose.
* **Images band**: a grid of thumbnails under the streams, switched by *Show page images in
  “Media on this page”* in the extension options (on by default). Hovering a tile blurs it and
  shows its name and a download glyph; clicking sends that one image to Prism exactly like *All
  images* does, and the popup says *Sent to Prism*. Tiny avatars and tracking pixels are dropped
  after they decode, duplicates and fragments collapse into one tile, the list caps at 60 tiles per tab, an
  avatar-sized image leaves the grid (the heading count follows), and images whose address is dead disappear
  instead of leaving a broken box.
* **Nothing loads until the popup is open**, at most six requests at a time, and each asset is
  tried once: an expired or signed link that fails gets a glyph, not a retry loop. A heavy page is
  not slowed down by previews. The list tracks the page while you watch it: streams that start after
  the popup opened (infinite scroll, a feed loading more, a player starting late) appear on their own,
  within about a second, without closing and reopening the popup — including extra copies of a video that already
  has a row, which arrive inside that row's quality menu.
* **Privacy**: preview fetches attach **no** cookies collected by Prism and carry no Referrer of their own:
  image tiles ask for none (`referrerpolicy="no-referrer"`), and header-replay rules write an explicit Referer
  where a stream needs one. HTML defines that attribute for links, images, frames and scripts rather than media
  elements, so on engines that ignore it for `<video>`/`<audio>` the fallback is the browser's default — this
  popup's bare origin, never a page address inside it. Previews reuse only the Referrer/Origin the page's own
  player already sent for that stream — replayed for exactly the file address being previewed, never for other
  files on that host. On sites you excluded
  (*Excluded sites* in the options) and on the account-lock sites Prism refuses for video,
  previews do not enumerate, load, inject headers, or accept clicks — the section reads
  **“Prism is off on this site.”**
* Previews need Chromium-family browsers (Chrome, Edge, Brave, Opera, Vivaldi); Firefox ships the
  same markup and header path but degrades more often where autoplay policies block muted loops.

## Privacy

The extension sends a download's address, the page it came from, the browser's user agent
and that site's cookies **only to the Prism app on your own computer** (through native
messaging — no network, no servers, no analytics). This is what lets downloads that need
your login continue in Prism.

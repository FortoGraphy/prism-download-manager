# Prism for iPhone and iPad

SwiftUI over Prism's Rust core (`crates/prism-mobile`). iOS 17 and later, no Swift packages from
others.

## Build

```
python mobile/tools/ipa.py                 core + app + mobile/dist/Prism-<version>.ipa
python mobile/tools/ipa.py --skip-core     only the Swift part, with the core built before
python mobile/ios/tools/sim.py build run   in isim, screenshots in mobile/dist/shots
python mobile/ios/tools/gen.py             colours, icons and texts (both commands above run it)
```

No Mac is needed. On Windows `ipa.py` builds both the core (Rust with the Apple targets, clang, a copy of
Apple's SDK in `~/sdk`) and the app (Swift with an iOS SDK, `rcodesign`, isim) in the WSL distribution
`PrismBuild`. Another one can be chosen with `--core-distro` and `--distro`, or `PRISM_IOS_DISTRO`.

Set `PRISM_IOS_WORK` to a name of your own: then the build folder and the data of the simulator are
yours, and several people can build at once. Only that folder (`~/work/<name>/mobile`) is ever tidied.

### The Linux it is built in

It is Ubuntu with clang and lld, Rust with the Apple targets, Swift with an iOS SDK (as xtool sets it up), and
`rcodesign`; isim too for the simulator. Apple's SDK comes from an Xcode by the owner of a licence.

It doesn't see drive `C:`, on purpose. Under `/mnt/c` there are only the folder `PrismBuild` beside the repository
and the repository itself, **which can't be written from inside**. So what a build makes goes to
`PrismBuild` (`--out`, `--shots`, `PRISM_CORE_OUT`) and is copied into the repository by Windows. When the last `wsl.exe`
ends, the distribution stops with everything that still runs in it: keep a long build in one command.

| Script | Makes |
|---|---|
| `mobile/tools/core-ios.sh` | `Core/`: the static library for `device`, `simulator` or `isim`, and its Swift side |
| `mobile/tools/ios/build.sh` | `Frameworks/` and `Resources/python`: ffmpeg and yt-dlp as libraries |
| `mobile/ios/tools/gen.py` | `Sources/PrismShared/Generated`, `Resources/Texts`, `ExtensionTexts`, `*.lproj` |
| `mobile/tools/ipa.py` | the `.ipa`, and checks it (IDs, App Group, architectures, libraries, icons) |

All of that is ignored by git. `ipa.py` packs the app itself instead of calling `xtool`, because xtool
can't put a framework into the app, copies icons into a subfolder where iOS doesn't find them, and
drops the executable bit. `xtool.yml` is kept for a quick install with xtool; it has the same
IDs, but no video tools.

### Signing

The `.ipa` has an ad hoc signature that carries the entitlements. SideStore, AltStore, Sideloadly or
xtool sign it again for a phone, also with a free Apple ID (three app IDs: app, share extension, widget).
They change the bundle ID and the App Group, so nothing in the code may hold either:

- the group is found at run time: `AppGroup` in `PrismShared`. Without one, or when the tool gave the app and the
  extension two different ones, a link still gets there in the address that opens the app (`SharedLink`) and starts by
  itself; only a file can't,
- background task names are made from the bundle ID. iOS wants the same names in `Info.plist`, and AltStore and
  xtool don't change them there. `ipa.py --team <TEAMID>` adds the names that team would get. Without
  them downloads still go on in the background through the system's own transfers.

## Structure

```
Sources/PrismShared   used by the app and both extensions: look, icons, texts, formats, App Group, inbox
Sources/PrismShare    share extension: saves what was shared, opens Prism, may start the download itself
Sources/PrismWidget   Live Activity (lock screen and Dynamic Island)
Sources/PrismTools    loads ffmpeg and yt-dlp when the core first needs them
Sources/Prism
  App/                start, navigation, shell, what each place shows (Places.swift)
  Core/               the core and the phone around it: store, background, notifications, inbox
  Components/         everything screens are made of
  Features/<name>/    one folder per part of the app
  Samples/            made-up data for tests and the gallery; not in a release build
Config/               Info.plist and entitlements
Tests/PrismTests
```

The core runs off the main thread. `PrismStore` holds what it says and is the only thing screens read:

- `store.items`, `settings`, `activity`… change with events; an item that didn't change stays equal, so its row isn't drawn.
- `store.live(id)` is one download's progress, at most eight times a second. Read it in the smallest view that shows it.
- `try await store.run { $0.someCall() }` calls the core off the main thread. Calls that are already `async` go straight to `store.core`.
- `Actions` does things with downloads (start, pause, delete with undo, add) and says when they fail. Use it instead of calling the core.

Everything shared into Prism, from any place, is answered in `AppModel.answer(_:)`.

### When Prism isn't on the screen

`AppModel.followScreen` listens to UIKit's notifications (`willResignActive`, `didEnterBackground`, `didBecomeActive`).
SwiftUI's `scenePhase` reports nothing at the level of the app in isim and merges changes in a view, so nothing may
depend on it. What happens then (`Core/Background.swift`):

1. Prism takes background time in the same call as the notification, before anything asynchronous.
2. iOS 26 and later: a continued processing task when the user started something. Prism downloads on by itself.
3. Otherwise plain files go to the system (`Core/SystemDownloads.swift`): the missing parts become tasks of a background
   `URLSession`, already at `willResignActive`, because tasks made later may wait for Wi-Fi and a charger. A big part is
   divided when the server names the file's version, so the end doesn't wait for one connection.
4. Finished parts come back through `handoffApply`, also when iOS has ended Prism meanwhile and starts it again for them.
   Back on the screen Prism takes over what has hardly begun; the rest it lets finish. After such a start Prism says it
   is done only when the core had the time to finish the files (`Background.woken`); iOS stops it right then.
5. A download the user pauses, and one iOS ended (swiping Prism away ends all of them), keeps what the system had of it:
   the unfinished file is found through the task's resume data and checked against the answer's headers like a finished one.

### The share extension

It writes an entry into the App Group first (`SharedInbox`), then tries to open Prism with `prism://share?…`. Any app
can open an address of Prism, so nothing starts by an address alone, with this one exception: it carries a proof made
with the profile the copy was signed with, which only the app and its extensions can read. Without a valid proof the
link is only offered. What came both ways is taken once (`Inbox.seen`). If iOS doesn't let it, the system
downloads a direct file (`SharedFetch`) and anything else waits there with a notification. The app deletes an entry only
after the core has it, and that of a torrent only after its question is answered. Only one process at a time can have the
session of `SharedFetch`, so the app joins it only when something runs there. A shared file is a torrent by its
content too: apps and the system like to lose the ending of its name.

Where data lives: list, settings and history in Application Support (they survive an update and another signature),
downloads in Documents (Files app › On My iPhone › Prism, not in the iCloud backup), only what the share
extension saves in the App Group.

## Vzhled a sklo

What every screen gets for nothing from the shared look, and what it has to do itself.

**One switch.** `theme.glass` is false when *Liquid glass* is off in Settings, in Lightweight mode, with Reduce
Transparency and with Increase Contrast. Nobody else decides it and no screen calls `glassEffect` or a `Material` itself.
With it on, iOS 26 and later draw the system's Liquid Glass and older systems a frosted material; with it off
everything keeps its shape and is solid. It changes at once. All of it is in `Components/Look.swift`:

| Modifier | For |
|---|---|
| `.glassPlate(radius: 26)` | a bar or a card that floats over content (selection bar, "found on this page", mini player) |
| `.glassCapsule(.control)`, `.glassCircle(.control)` | something to tap that floats: a chip, a round button |
| `.glass(.control, in: shape)` | the same in a shape of your own |
| `GlassGroup(spacing: 10) { … }` | around glass things that stand next to each other: they are drawn at once and flow into each other |
| `.glassID("name", in: namespace)` | inside a `GlassGroup`: a shape turns into another one when the content changes with an animation |

Kinds: `.bar` (doesn't react), `.control` (reacts to the finger), `.chosen` (a washed accent), `.accent` (filled with the
accent; text in `theme.onSolid`), `.dark` (over a video: dark in both themes, text white).

**Never glass on glass.** `ActionButton`, `IconButton`, `Chip`, `Segments`, `SearchField` find out where they stand: on the page
they are glass, inside a `Card`, a `Panel` or a `.glassPlate` they are plain fills of the same shape. Own surfaces that
hold controls say it with `.surface(.card)`. Nothing else is needed.

**Edges.** Every page has its own `Backdrop` from edge to edge (tabs, pushed screens and covers get it from the shell; a cover
of your own puts `Backdrop()` first in a `ZStack`). Never `.background(theme.…)` on a whole screen.

- First screen of a tab: `Screen { ScreenHeader(t("Files")) { IconButton(…) } } content: { … }`. The header stays at the top, its
  buttons float over the content and the name shrinks when the list goes under it. Content of its own (a `List`, a grid) uses
  `.barSpace()` and then `.pinnedHeader { ScreenHeader(…) }` on the list (`.folded(when:)`, if any, comes before `.pinnedHeader`).
  `.onScrolled { y in … }` tells how far it is scrolled.
- Pushed screen: only `.navigationTitle(…)` and a `Screen { EmptyView() } content: { … }` (or your own scroll view). The large
  title that shrinks into the bar, the way back and the space under them come from the shell. No `ScreenHeader`, no `.toolbarBackground`.
- Something at the bottom that stays: `.floatingFooter { ActionButton(…) }`; it stands over the bottom bar and content scrolls under it.
  What is inside needs `.barSpace()` (a `Screen` has it), so its end can be scrolled out from under the footer.
- `navigationDestination` of your own: `.pushedPage()` on the destination. Places from `App/Places.swift` have it.

**Sizes** (`Look` in `Components/Look.swift`): page margin `room.margin`, `Look.group` 24 between groups, `Look.card` 22 radius of a card,
`Look.inner` 14 radius of a thing inside it, `Look.sheet` 32, rows at least `Look.row` 56, button 50, small one 40 (its touch area is 44),
icon tile 40. Rows of a card are divided by `InsetLine(from: 52)`, which begins where the text begins (52 = after an icon tile, 0 = no icon).

**Surfaces.** `Card { … }` for rows; `.cardPlate(radius:)` gives the same plate to something else. `theme.page` is the page, `theme.well` a neutral
fill on a card (a quiet button, a skeleton), `theme.quiet` the accent's wash there. No `theme.control` plates with a radius of your own.

**Colours of icons.** `IconTile("storage", tint: …)`: `theme.spectrum(n)` for parts of the app, `theme.type("type-video")` for files,
the accent only for what is chosen or can be done.

**The simulator** (isim) draws the glass with iOS 26, but not everything: the glass of sheets, the hidden plate of a bar's own button and
the corners of a sheet differ under `#if ISIM`, and it doesn't shrink large titles. It is also more forgiving than Apple's compiler: `@retroactive`,
isolation and `@Entry` without a value pass there and fail in a build for a phone. `--gallery --isim "-- -page glass"` and `-page panel` show the glass,
`-noglass 1` the same without it.

## Adding a screen

1. Put it into `Features/<name>/`. The first screen of a tab is a `Screen { header } content: { … }`; it keeps
   clear of the bars and has the right margins. A list or scroll view of your own needs `.barSpace()` and `.pinnedHeader { … }`
   (see "Vzhled a sklo").
2. A new place: a case in `Navigation.Route`, `.Sheet` or `.Cover` and a line in `App/Places.swift`. Open it with
   `nav.push(…)`, `nav.sheet = …`, `nav.cover = …`.
3. Sheets are `Panel(title) { … } footer: { … }`: detents on a phone, a centred form on an iPad.
4. Data that has to be loaded: `Loading(id:) { try await … } content: { … }`. It shows a skeleton after 300 ms and a
   problem with its fix.
5. The layout follows `@Environment(\.room)`: `.narrow`, `.medium`, `.wide`, and `.low` for a phone on its side. Never the kind of device.
6. Give it test tags, the same as on Android (`.accessibilityIdentifier`).

Rules that keep it one app:

- Text: `Text(…).type(.body)`, never `.font`. Colours only from `@Environment(\.theme)`. Icons only `Icon("name")`,
  with the names from `app/src/design/icons/svg` and `mobile/icons`.
- Buttons are `ActionButton` and `IconButton`. Their action is `async`; until it ends they don't take another tap.
- Motion: `withAnimation(Moves.change(calm))` with `@Environment(\.calm)`; calm is Reduce Motion, Low Power Mode or the
  lightweight mode. Haptics only through `Haptics`.
- A row or card is one sentence for VoiceOver.
- Code is on the main actor unless it says `nonisolated`.
- `Text`, `Section`, `Group`, `Link` and `Theme` are SwiftUI's and ours; the core's records with these names have aliases in
  `App/Names.swift`.
- Newer systems: `if #available(iOS 26, *)`, and something that works on iOS 17.

## Texts

The English text is the key: `t("Add download")`, `t("{count} downloads", ["count": n])`. A key kept for later is `tk("…")`.
Later files win, but the same key must have the same Czech everywhere:

`app/src/locales/<lang>.json` → `mobile/i18n/<lang>.json` → `mobile/i18n/app/*.<lang>.json` → `mobile/i18n/ios/*.<lang>.json`

Look for the wording on the PC and in `mobile/i18n/app` first. What only iOS says goes into `mobile/i18n/ios/<part>.cs.json`
(and `.en.json` when it has a plural); each part of the app has its own file. `gen.py` fails on a text without Czech, on an
icon that doesn't exist and on an icon the core uses that we don't have.

## Checking it

`sim.py` takes a script for isim: `--script "wait 4; tap 200 400; shot a; quit"`, `--device ipadair11`, `--os 18`. Other data than the
last run's unless `--keep`. `build --gallery` shows every component and the screens with sample data instead of the app
(`--isim "-- -page rows -theme light -scale 140"`, pages in `Samples/Gallery.swift`).

`Walk/Walk.swift` goes through the app like a person (XCUITest) and writes down what is wrong: on a Mac by
`tools/walk.py`, and most of it in isim too, `sim.py build walk`, or one part of it, `sim.py walk --only test6Links`
(three links in a row with the panel open, then the next one 3 s after "Download", a magnet and a video). Run that one
after every change to the sheets.

`Tests/PrismTests/StackTests.swift` measures every view: the main thread of an iPhone has a stack of 1 MB, and views are
values that are copied on it. A new view belongs in its list.

When Prism ended badly, the next start says so in Settings › Diagnostics (`Core/LastRun.swift`): the signal or the
exception, the call stack, and the last places the user went through. Never an address or a name.

isim is not Apple's simulator. It doesn't tell anything about signing, how much background time iOS gives, or speed; those
need a phone. A whole device (`isim boot` with `isim install` of Prism and another app) also has a share sheet, a home
screen, `terminate BUNDLE_ID` and starts Prism again for background transfers. Known faults of isim 0.33:

- With `--os 18` the screen isn't drawn again after a return from the background, though the data is right. Switch tabs
  before a screenshot, or use `--os 26`.
- It sometimes crashes when connections close (`d_kevent`, `isim-runtime` +0xeb596). Run it again.
- The video tools don't start in it, so videos can't be tried there.

A workflow started by hand builds it with Xcode and walks through it in Apple's simulator, on an
iPhone and on an iPad; pictures, the app's log and crash reports are in its artifact.

`NSAllowsLocalNetworking` must stay out of `Info.plist`: with it iOS ignores `NSAllowsArbitraryLoads`, and downloads from
plain `http://` addresses would stop working.

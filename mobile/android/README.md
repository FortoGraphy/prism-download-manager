# Prism for Android

The Android app of Prism: Kotlin and Jetpack Compose over the Rust core in `crates/prism-mobile`.
The app draws and passes taps on; what a link is, what may run and what to say is decided by the
core.

## Build and run

Needed: JDK 21, the Android SDK (platform 36, build-tools 36.1.0; its path in `local.properties`),
and for the core WSL with Rust, clang, cmake and the NDK (`mobile/tools/core-android.sh` lists it).

```powershell
mobile\tools\android-avds.ps1                                # once: phone36, tablet36, fold36, phone29
mobile\tools\android-run.ps1 -Avd phone36 -Port 5554 -Shot C:\tmp\home.png
mobile\tools\android-run.ps1 -Serial emulator-5554 -Core last -Build C:\work\me -Screen files
```

- `-Core last` takes the last good core instead of building it, for work on screens. A newer one is
  taken by the next build by itself. A copy of the tree outside the repo reads
  `PrismBuild/android/core-last` beside that copy, so put the newer one there.
- `-Build <folder>` gives you an own output, so several people can build at once.
- `-Release` builds the small APK (R8). Always try it before you say that something works.

By hand: `gradlew :app:assembleDebug -Pprism.abis=x86_64 -Pprism.core=last`, tests
`gradlew :app:testDebugUnitTest`, on a device `gradlew :app:connectedDebugAndroidTest`. `OutsideTest`
is about what other apps send in and about the service: other unfinished downloads in the list keep
the service busy and make it fail, so clear the app first (`adb shell pm clear app.prism.mobile`).

Both builds are signed with one key outside the repo (`PrismBuild/keys/signing.properties`, or
`-Pprism.signing=<file>`), so one installs over the other and the data stays. Losing the key means
losing the updates: nobody could install a new version over the old one. So a release isn't built
without it, unless `-Pprism.debugkey` says it is only to try. A debug build then takes the debug key.

### Two packages for people

- `gradlew :app:assembleRelease -Pprism.abis=arm64-v8a`: about 47 MB, for nearly every phone.
- `gradlew :app:assembleRelease` (or `-Pprism.abis=arm64-v8a,x86_64`): about 88 MB, for
  x86_64 too (Chromebooks, emulators). A phone with a 32-bit Android takes neither of them.

Both always come from the same sources and have the same `versionCode`, so the phone takes either
one over the other and the data stays. Raise `versionCode` by one for every version that goes out,
also for a repair: an older number is never installed over a newer one. Every
build writes the same `app-release.apk`, so copy it away before the next one.

## Where things are

| Folder | What |
|---|---|
| `core/` | `PrismCore` starts the core and calls it (`PrismNative` first gives it a home and a temporary folder, which an app has not; torrents need them); `PrismStore` is the only state; `Actions` (pause, resume, remove, share); `Folders` (where files go), `Torrents` (files other apps open), `Monitors` (connection, battery), `Asks` (permissions and questions), `Problem` (errors) |
| `core/ffi/` (generated) | The core's interface from UniFFI. Never edited, not in git |
| `i18n/`, `format/` | `t()`, plurals; sizes, speeds, times, states of downloads |
| `theme/`, `icons/` | Colours, type, motion, vibrations; icons by their PC names |
| `components/` | Buttons, rows, fields, sheets, menus, messages: use these, don't make new ones |
| `hero/` | The prism with its beams |
| `nav/` | Navigation, the bar and the rail, two columns, sheets, links into the app |
| `service/`, `share/` | The background service and notifications, `QueueClock` (the system wakes Prism for a queue with a schedule); "Share to Prism" |
| `feature/<name>/` | The screens. One package for one feature |
| `buildSrc/` | Build tasks: merges the texts, turns the SVG icons into Kotlin |

`src/debug` has a gallery of all components:
`adb shell am start -n app.prism.mobile/.gallery.GalleryActivity --es part controls --es theme light`
(`part`: hero, controls, rows, icons).

## Add a screen

1. Write the composable in `feature/<name>/`. It gets no parameters but its route.
2. Register it in that package's `fun Screens.<name>Screens()`:

```kotlin
add("storage", Kind.Page) { route -> StorageScreen(route["at"]) }
```

`Kind.List` is a list whose pages and details stand beside it on a wide window; `Page` is a screen;
`Detail` is a sheet on a phone and the second column on a wide window; `Sheet` is always a sheet;
`Full` covers everything (the player). Give a `List` also `empty = { … }`: what its second column
shows when nothing is chosen. Without it the list takes the whole width.

3. Open it with `LocalNav.current.open("storage", "at" to "music")`. Arguments are only strings.
   Close it with `nav.close(LocalEntry.current)`, turn a sheet into another with `nav.replace(...)`.
4. To open it from a notification or a shortcut, add its name to `Links.ALLOWED`. Other apps can
   open these too, so such a screen only shows; the user decides. What comes in an intent goes through
   `nav.visit(route)`, which ignores a name that isn't registered (`open` throws, it's our mistake).

Routes that are there already: `item` (`id`), `add` (`url`, `share` or `torrent`), `quality` (`id`:
another quality of a video that isn't here yet), `repair` (`id`, `fix`), `settings` (`at`: a section or a setting), `storage`, `player` (`path`, `id` or `url`; more in
`feature/player/README.md`), and for files `file`, `convert`, `shrink`, `moveFiles` and `picture`
(`path`; `moveFiles` also `paths`, one on a line) and `folder` (`path` of a folder of a download).

**The first screen of a tab** never gets arguments, because it is always open. What it was asked
for from elsewhere waits as a wish; `nav.open("browser", "url" to address)` makes one:

```kotlin
val wish = nav.wish(Tab.Browser)
LaunchedEffect(wish) { wish?.get("url")?.let { open(it); nav.granted(Tab.Browser) } }
```

Rules every screen keeps:

- **State** is read from `LocalApp.current.store` with `collectAsStateWithLifecycle()` and never
  copied. The numbers of a running download: `store.progress(id)`, collected in the row.
- **The place in the tree** has to stay when the window changes, or `rememberSaveable` loses what it
  kept: the shell has one `Frame` for all widths, and a screen must not stand in an `if` about the
  width either.
- **What the user taps** and what then goes on without the screen: `app.actions` (`pause`,
  `resume`, `delete`, `share`, or `run { it.something() }`). An error is said at the bottom.
- **What the screen waits for**: `val doing = rememberDoing()`, `doing.run { app.core.call { … } }`,
  the button gets `busy = doing.busy`, and `doing.problem` goes to `ErrorLine`. `app.core.tell` is
  only for what the user didn't ask for: its errors are only logged. News that must come in their
  order wait for each other with `told`. `call` also throws when the core can't start.
- **Errors** are a `Problem` (`Problem.of(e)`): a sentence and a `Fix`. Show them with
  `ErrorState`/`ErrorLine(problem.fixable(item), onFix = rememberFix(item, url) { again() })`; then
  the button always does what it says, or is "Try again".
- **Removing** downloads: `app.actions.delete(items)`. The core says whether it can bring them
  back, and only then Undo shows. Ask with `ConfirmDialog` when `deletesForGood(…)`.
- **Waiting** (`Item.hold`, `Seed.held`) wins over the status: `statusView(item.status, item.hold)`.
- **Names from outside** (files, sites, devices) go through `shown(name)`: a name can hold signs
  that turn the text around. `Item.title` does it. Folders: `Folders.shown(path)`.
- **Own state** that must survive a rotation, folding and the end of the process is in
  `rememberSaveable`. View models live as long as the entry is open and don't survive the process.
  A text people can paste goes there through `Shared.capped`: the system ends an app that keeps
  more than about 0.5 MB with its screen.
- **Space**: give `LocalSpace.current` to `contentPadding` (or use `Page`), then nothing hides
  under the bars and the small player. In sheets it is zero and `SheetBody` does it.
- **Buttons** ignore a second tap by themselves. Slow actions use `rememberDoing()` and `busy`.
  Work that must finish after the screen closes runs in `app.scope`.
- **Settings that mean something outside of a screen** (sounds, the gallery) are carried out by
  `watchSettings` from the start of the app; what the core asks for once (open a finished file, a
  message) by `OnceEvents` in the shell. `EffectsTest` proves them.
- **Undo** instead of a question: `app.messages.undo(text) { … }`. `ConfirmDialog` only for what
  can't be undone.
- **Back** inside a screen (a selection, a search, pages of the browser): `BackHandler(enabled)`.
- **Width**: `LocalWindow.current`, never the device. `width` from 840 dp has two columns, `low` is
  a phone on its side (the prism left of the list, a second column only for what was opened),
  `hinge` is where the display folds (the columns meet there), `book` and `tabletop` are half open.
- **Look:** `body` for the main text (16), `small` for help (13); quiet
  buttons are `colors.quiet`, never `control`, which is grey in the light theme; `Divider(start)`
  begins where the text of the row does and ends before the edge of the card by itself.
- **Movement**: specs from `Prism.motion` (`move()`, `enter()`, `exit()`, `fade()`), so "Reduced
  motion", battery saver and Lightweight mode work. Endless movement only when `Prism.motion.moves`.
- **Test tags**, the same as on the iPhone, by `Modifier.testTag`; uiautomator and adb see
  them as resource ids.

## Texts

The key is the English text: `t("Pause all")`, `t("{count} files", "count" to n)`. The key must be
one plain string in the call, also of a choice: `if (x) t("Hide") else t("Show")`. Texts kept in a
table are marked `tk("…")` and shown with `t(it)`.

The build merges `app/src/locales` → `mobile/i18n` → `mobile/i18n/app/*.json` and **fails when a
used text has no Czech**. Look into the PC catalog first and use its wording. New texts of a feature
go to its own file `mobile/i18n/app/<feature>.cs.json`; the English file `<feature>.en.json` needs
only plurals (`{"one": …, "other": …}`). Shared ones are in `common.cs.json`. The same key with
two different translations in two files is an error too. The iOS app reads the same files.

`Text` from the core is shown with `text.tr()`.

## Icons

`Icon("status-paused", null)` with the names of `app/src/design/icons/svg`; what a phone needs and
the PC doesn't have is in `mobile/icons` (grid 24, line 1.75, round ends; `path`, `circle`,
`ellipse`, `rect`). A new SVG is there after the next build. Icons the system draws (notifications)
are listed in `app/build.gradle.kts`, task `prismIcons`, and are `R.drawable.ic_<name>`.

The launcher icon and the small prism of notifications are drawn by `scripts/launcher.py`, the fonts
are made by `scripts/fonts.py`.

## Links and what was just added

`AnswerSheet(ask, onClose)` shows the core's question about a link with everything that can be picked:
a file, a video or a playlist, a torrent, a list of links (`feature/downloads/add/`); a model opens
the route `model`. Whoever gets an `Ask` from the core shows this and nothing of its own.

`AddedCard(item, onQuality, onCancel, onOpen)` is a download that has just started, live, with
"Change quality" and "Cancel". It needs only `LocalApp`, so it also stands in the sheet of "Share to
Prism"; a button whose action isn't given isn't there, and a finished file is never deleted from it.

## Background

`BackgroundWork` starts `PrismService` (a foreground service, `specialUse`) while something runs or
waits, `Notices` makes every notification, `BootReceiver` goes on after a restart of the phone and
after an update. It holds the processor awake for all work, also conversions and links being read,
but not while downloads only wait. "Share to Prism" starts the service while its sheet is visible,
because Android doesn't allow it later.

`PlaybackService` (a foreground service, `mediaPlayback`) keeps videos and music playing out of sight;
`PrismPlayer` starts and ends it.

Files go to other apps through the `FileProvider` with the authority `<applicationId>.files`; only the
folders in `res/xml/shared_files.xml` can be given away. There is one provider for the whole app.

Files go to the public `Download/Prism`: the app may use real paths there without a permission from
Android 11 on. Android 10 needs the storage permission (`Folders.needsPermission`); until it's given,
files go to the app's own folder. `Asks.storageAllowed` changes it once the public one can really be
written: a yes given outside the app may open it only with its next start.

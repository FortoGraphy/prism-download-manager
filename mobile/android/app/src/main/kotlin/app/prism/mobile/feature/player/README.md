# The player

One engine for the whole app: `context.player` (`PrismPlayer`, main thread only). It plays files and
online videos, goes on without a screen, and does the notification, the lock screen, headset
buttons, calls and picture in picture. Screens only show it; two screens can show it at once.

## Playing

```kotlin
val player = LocalPlayer                    // in a composable, elsewhere context.player

player.play(listOf(fileTrack(path, title, by, seconds)))   // a file; only the path is needed
player.play(videos.map { tubeTrack(app, it) }, at = 3)     // videos of Prism Tube, from the fourth
player.play(tracks, at = 0, from = 95)                     // from 1:35
player.addNext(track); player.add(track)                   // the queue
player.skips(track.id, parts); player.chapters(track.id, chapters)   // any time later
```

`tubeTrack(app, stored, page)` does everything for a `TubeStored`: asks the core (`tubePlay`) for the
addresses, and again with `fresh` when they stop working; saves the position. The quality, sound and
captions the settings ask for come from the core. A track of your own: `Track(id, title,
Source.Online { caps, fresh -> … })`; an address by itself: `addressTrack(url)`. `TrackListener` gets the position and the end and can give the
next video when the queue is over.

`player.state` (`StateFlow<Playing?>`, `null` = nothing plays) has the track, the queue, the phase, the
problem, the qualities, sounds and captions with what is chosen. The position is not in it:
`rememberPosition(player)` in a composable, `player.position` elsewhere.

## Showing

```kotlin
PlayerView(Modifier.fillMaxWidth().aspectRatio(16 / 9f), onLeave = { nav.back() })
```

is the whole player: the picture, gestures, controls, captions, errors, the full screen, picture in
picture. While it is on the screen, the small player hides by itself. When it leaves, the playing goes on
in the small player (`MiniPlayer`, placed by the shell); a tap on it opens `track.page`, or the player's
own page. Swiping the picture down and its arrow call `onLeave`.

Routes: `player` (`Kind.Full`; `path`, `id` of a download or `url`; without arguments it shows what is
playing), `player.options` (a sheet: quality, speed, sound, captions, sleep timer), `player.queue`.

## What it takes care of

- An error 403 or a changed connection: one new question to the core, then playing goes on where it was.
- Without a connection it waits and goes on by itself.
- In the background the picture isn't loaded, only the sound (when the settings allow playing there).
- Requests of at most `part_size` bytes, the core's headers and its proxy (`PartSource`).
- Another quality is loaded beside the running one and changed when it is ready.
- Positions of files are kept in `Positions` (the last 500).

## What it needs in the manifest

`PlaybackService` (`foregroundServiceType="mediaPlayback"`, the intent filter
`androidx.media3.session.MediaSessionService`) and `android:supportsPictureInPicture="true"` of
`MainActivity`. Tests with a server on the phone itself: `androidTest/…/feature/player`.

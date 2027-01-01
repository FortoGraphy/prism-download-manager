# The player

One engine for the whole app: `Player.shared` (main thread). It plays files and the videos of Prism Tube, goes on
without a screen, and does the lock screen, headphones, calls, picture in picture, the sleep timer and expired addresses.
Views only show it.

## Playing

```swift
Player.shared.open(PlayerMedia(path: path))                       // a file
Player.shared.open(list, at: 3, continues: true)                  // a list; goes on by itself
Player.shared.append(media); Player.shared.replace(queue: list)   // the rest of a playlist came
Player.shared.mark(id, chapters: …, skips: …)                     // chapters and sponsored parts, any time later
```

A video of Prism Tube:

```swift
PlayerMedia(
    id: video.id, title: video.title, detail: channel, picture: video.thumbnail, music: false,
    source: .stream { fresh in try await core.tubePlay(video: …, caps: Player.caps, fresh: fresh) },
    heard: { event in /* .position(seconds, of: length) every 5 s, .ended, .failed */ }
)
```

The player calls the closure when it needs the addresses: at the start, 40 s before the video ahead ends for the next
one, and once more with `fresh = true` when they stop working or the network changed. It is never called twice at once.
Quality, sound and captions come from the `Playback`. `start:` begins somewhere else than the core says.

`player.state` (`empty`, `opening`, `playing`, `paused`, `waiting`, `ended`, `failed`), `media`, `queue`, `place`,
`playback`, `quality`, `sounds`, `caption`, `speed`, `sleep` are observable. The time is apart in `player.clock`; read it in
the smallest view that shows it.

## Showing

```swift
PlayerStage(player: .shared, leave: { dismiss() }) { header } below: { description }
```

is the picture with gestures, buttons, captions, errors, options and the full screen; `below` stays under it on a phone.
`PlayerView` alone is only the picture. While one of them is on the screen the small player hides; when it leaves, the
small player (`MiniPlayer`, placed by the shell when `Player.shared.isMini`) goes on. A tap on it opens the page of a file; for a
stream it calls `Player.shared.expand(media)`, which Prism Tube sets at its first use. Picture in picture comes back the same way.

## Inside

`Streams.swift` gives AVPlayer the playlists of the core for `prism-hls:` addresses, `Relay.swift` takes them through the proxy of
the settings, `Positions.swift` remembers where long files stopped, `Subtitles.swift` finds the line for a moment,
`PlayerTouches.swift` are the fingers. Files AVPlayer can't open (MKV, WebM…) are offered for conversion in `TroubleView`.

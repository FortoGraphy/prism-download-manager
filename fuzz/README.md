# Fuzz targets

[cargo-fuzz](https://github.com/rust-fuzz/cargo-fuzz) targets for the parsers that read what a
server sends. They need a nightly toolchain:

```sh
cargo install cargo-fuzz
cargo +nightly fuzz run video_index corpus/video_index seeds/video_index -- -dict=dict/video_index.dict
cargo +nightly fuzz run file_name corpus/file_name -- -dict=dict/file_name.dict
cargo +nightly fuzz run hls_playlist corpus/hls_playlist seeds/hls_playlist -- -dict=dict/hls_playlist.dict
cargo +nightly fuzz run -O dash_manifest corpus/dash_manifest seeds/dash_manifest -- -dict=dict/dash_manifest.dict
cargo +nightly fuzz run dash_template corpus/dash_template -- -dict=dict/dash_template.dict
```

Run them from this directory. `corpus/` collects the inputs the fuzzer finds interesting,
`artifacts/` the ones that crash; both stay out of git.

| Target | What it feeds | What must hold |
|---|---|---|
| `video_index` | the start of a video file to `prism_video::index::parse` | no panic, and a part's span is never empty |
| `file_name` | a `Content-Disposition` header and a URL path to the file-name derivation | the name is never empty, at most 200 bytes, with no `/`, `\`, control character or trailing dot or space |
| `hls_playlist` | a playlist to variant listing, then to variant choice (master) or track building (media) | no panic, the chosen variant exists, and a track's segment URLs fit the URL budget |
| `dash_manifest` | an MPD to variant listing, then to download planning for each kind of selection | no panic, and every track's segment URLs fit the URL budget |
| `dash_template` | a `SegmentTemplate` string and its values to the expansion that builds each segment URL | no panic, and the expansion stays within a fixed number of bytes per template byte |

The HLS and DASH targets reach crate-private parsers through the `fuzzing` feature of
`prism-engine` (`src/fuzzing.rs`), which the app never enables. `dash_manifest` runs with `-O`,
without debug assertions: quick-xml 0.42, under `dash-mpd-core`, trips a `debug_assert_eq!` of its
deserializer on some malformed XML within seconds, where a release build returns an error.

## Seeds and dictionaries

`seeds/video_index` holds the start of small files made with ffmpeg, cut right after their index:

```sh
ffmpeg -f lavfi -i testsrc=d=6:s=64x48:r=10 -c:v libx264 -g 10 \
  -movflags +frag_keyframe+empty_moov+default_base_moof+global_sidx fragmented.mp4
ffmpeg -f lavfi -i testsrc=d=6:s=64x48:r=10 -f lavfi -i sine=d=6 -c:v libx264 -g 10 -c:a aac \
  -shortest -f dash -single_file 1 -seg_duration 1 dash.mpd   # dash-video.mp4, dash-audio.mp4
ffmpeg -f lavfi -i testsrc=d=6:s=64x48:r=10 -c:v libvpx-vp9 -g 10 -deadline realtime \
  -dash 1 -cues_to_front 1 -reserve_index_space 2048 -f webm vp9.webm
ffmpeg -f lavfi -i sine=d=6 -c:a libopus -dash 1 -cues_to_front 1 -reserve_index_space 1024 \
  -f webm opus.webm
```

`seeds/dash_manifest` holds MPDs written by the ffmpeg `dash` muxer, with and without
`-single_file`, and one written by hand, covering the layouts the planner resolves:
`SegmentTemplate` with `@duration` or a `SegmentTimeline`, `SegmentList`, and single files read by
byte range. `seeds/hls_playlist` holds a master playlist and media playlists with byte ranges,
fMP4 init sections and AES-128 keys.

`dict/` lists the box names, EBML IDs, header fragments, playlist tags and MPD elements the fuzzer
would take long to guess.

## A crash

The targets build with debug assertions, so an overflow panics even where a release build would
wrap around silently. To see what a crash does in a release build:

```sh
cargo +nightly fuzz build -O --target-dir target-release
target-release/x86_64-unknown-linux-gnu/release/<target> artifacts/<target>/crash-...
```

A crash in a release build of a parser that reads server data may be a vulnerability: report it
privately, as [SECURITY.md](../SECURITY.md) explains, not in a public issue or pull request.

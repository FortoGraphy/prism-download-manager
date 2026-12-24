# Prism for Android (experimental)

A small Tauri 2 app over Prism's download engine (`crates/prism-core`).

## Features

- Add an HTTP(S) or FTP/FTPS link, then pause, resume or remove it
- Files are saved to `Download/Prism`
- Android 11+ on arm64

Not included yet: video grabbing, torrents, share-to-Prism, background downloads
(keep the app open), RAR extraction, shutdown/sleep actions and the clipboard monitor.

## Build

The **Android APK** workflow (`.github/workflows/android.yml`) builds it. It runs on
pushes to `main` or `android` that touch `mobile/`, `crates/` or the workflow, and can
be started by hand. Download the `Prism-android-arm64` artifact from the run.

Builds are signed with the key in the `ANDROID_KEYSTORE_BASE64` and
`ANDROID_KEYSTORE_PASSWORD` repository secrets (key alias `prism`). Keep a private backup:
without it, users must uninstall before they can update.

## Layout

| Path | What it is |
|---|---|
| `ui/index.html` | The whole interface (HTML, CSS, JS) |
| `src-tauri/src/lib.rs` | Commands the UI calls: `list`, `add`, `start`, `pause`, `remove` |
| `src-tauri/tauri.conf.json` | App id, version, minimum Android version, CSP |
| `android/MainActivity.kt` | Sets up Android's certificate verifier |
| `android/patch.sh` | Applied to the generated Gradle project |

`src-tauri/gen/` is generated on every build: don't edit or commit it.

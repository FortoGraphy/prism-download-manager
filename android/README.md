# Prism for Android (initial implementation)

This directory contains the first native Android application slice for issue #209.

## Current functionality

- Native Jetpack Compose interface for adding direct HTTP(S) downloads.
- Android's system `DownloadManager` owns background transfers and completion notifications.
- Download list is restored from Android's DownloadManager database when the app is reopened.
- Room stores app-owned download metadata (source URL, filename, and creation time) keyed by the system download ID.
- Progress and byte counts refresh automatically while the app is in the foreground.
- Active downloads can be cancelled; completed files can be opened with an installed app.
- Download filenames are made unique when a file with the suggested name already exists, preventing accidental overwrites.
- Failed download records can be removed from the list without retrying them.
- Failed downloads show a readable failure reason and can be retried using their original URL.
- Completed files can be shared with other Android apps through the system share sheet.
- Completed downloads can be deleted with an explicit confirmation; Android removes the downloaded file and its system record.
- HTTP(S) links can be shared from browsers and other apps into Prism, or opened directly with Prism; the URL is prefilled for review before starting.
- Files are saved in the app-specific external Downloads directory; no broad storage permission is requested.

## Requirements and build

- Android Studio Ladybug or newer
- JDK 17
- Android SDK 35
- Minimum supported Android version: Android 8.0 (API 26)

Open this `android/` directory in Android Studio and run the `app` configuration. From a machine with Gradle 8.11.1 installed, the debug APK can also be built with:

```sh
cd android
gradle --no-daemon :app:assembleDebug
```

The repository GitHub Actions workflow builds the debug APK when Android files change and uploads it as an artifact.

## Architecture and known limitations

The Android app is deliberately independent of the Tauri desktop shell. Android's `DownloadManager` owns the transfer lifecycle in this first slice. It keeps transfers running when the UI is closed and delegates connectivity handling and completion notifications to the OS.

This is not yet feature parity with desktop Prism or a replacement for 1DM. In particular:

- Android's system DownloadManager does not expose pause/resume controls to third-party apps.
- This implementation does not yet use Prism's Rust engine or multi-connection acceleration.
- The visible transfer state and progress still come from Android's system DownloadManager; Room currently supplements it with Prism-owned metadata.
- Automatic browser interception, video extraction, torrent support, and queue scheduling remain future work.

The next architectural milestone is a Prism-owned foreground download service with persistent transfer state, resumable HTTP range requests, and a JNI/UniFFI boundary for sharing the Rust engine where its dependencies and platform support permit. The current Android implementation is an initial native slice, not full desktop feature parity.

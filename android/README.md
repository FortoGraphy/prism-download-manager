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

## Prism HTTP engine (beta)

A standalone `HttpDownloadEngine` has been added as the first Prism-owned transfer primitive. It:

- Uses HTTP Range requests when a sibling `.part` file already exists.
- Verifies the server's `Content-Range` start offset before appending.
- Restarts from byte zero if a server ignores Range and returns HTTP 200.
- Keeps incomplete data separate from the final destination and moves it into place only after the response length is verified.
- Exposes progress, total bytes, and a bytes-per-second estimate.
- Provides a thread-safe pause/resume/cancel control gate; cancellation leaves the partial file available for a later resume.

The Compose screen now exposes a separate **Prism Engine (beta)** path. It starts a foreground `dataSync` service, persists transfer metadata/progress in Room, and exposes pause/resume/cancel controls in the app and notification. Completed engine files are opened through AndroidX `FileProvider`. The original Android `DownloadManager` path remains available as the stable option. The engine currently supports one connection per transfer and a persistent FIFO queue with one active transfer at a time. Queue selection is claimed with a conditional database update, so a queued transfer cancelled or paused at the same time cannot be accidentally started by the worker. If a claim loses a race, the worker re-reads the FIFO head and continues scanning instead of exiting while later queued work may remain. Pausing a queued item removes it from the runnable queue; resuming it returns it to the FIFO queue. The current implementation remains serial (one active transfer at a time). If Android recreates the sticky foreground service after process death, interrupted `Downloading` records are returned to the FIFO queue and resumed from their saved `.part` files. When the app returns to the foreground, it also starts the recovery service to reconcile interrupted `Downloading` records and continue persisted `Queued` work; UI refreshes no longer downgrade queued records while the service starts. This does not provide silent recovery immediately after reboot or while the app is force-stopped: the user must open the app. Configurable concurrency, automatic retry/backoff, authentication headers, segmented downloads, and physical-device validation remain outstanding.

## Architecture and known limitations

The Android app is deliberately independent of the Tauri desktop shell. The stable path delegates transfers to Android's `DownloadManager`; the beta path uses Prism's own foreground service and HTTP engine.

This is not yet feature parity with desktop Prism or a replacement for 1DM. In particular:

- Android's system DownloadManager does not expose pause/resume controls to third-party apps.
- This implementation does not yet use Prism's Rust engine or multi-connection acceleration.
- The beta engine's in-memory pause/resume controls do not survive process death. A system-driven sticky-service recreation reconciles interrupted transfers and resumes queued work from partial files; if Android does not recreate the service, stale transfers are marked Paused on next app launch and can be manually resumed.
- Automatic browser interception, video extraction, and torrent support remain future work; the beta queue is FIFO and currently serial (one active transfer).

The next milestones are Android-version-compatible boot scheduling, configurable queue concurrency, retry/backoff, stronger integration tests, and evaluation of a JNI/UniFFI boundary for sharing the Rust engine where its dependencies and platform support permit. This remains an early Android implementation, not full desktop feature parity.

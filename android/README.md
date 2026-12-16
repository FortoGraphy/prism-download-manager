# Prism for Android (initial implementation)

This directory contains the first native Android application slice for issue #209.

## Current functionality

- Native Jetpack Compose interface for adding direct HTTP(S) downloads.
- Android's system `DownloadManager` owns background transfers and completion notifications.
- Android 13+ notification permission is explained and requested after the user's first successful download action, not on app launch; declining never blocks downloads, and users can enable it later from the in-app notification settings row.
- Notification status distinguishes runtime permission, app-wide notification blocking, and independently disabled progress/results channels.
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

The Compose screen exposes a separate **Prism Engine (beta)** path. It starts a foreground `dataSync` service, persists transfer metadata and progress in Room, and exposes pause/resume/cancel controls in the app and notifications. Completed engine files are opened through AndroidX `FileProvider`. The original Android `DownloadManager` path remains available as the stable option.

The engine uses one HTTP connection per transfer and a persistent FIFO queue processed by a bounded worker pool. The concurrency setting supports **1, 2, 3 or 5 simultaneous Prism Engine transfers**; it does not control Android's separate system DownloadManager scheduler. Queue selection is claimed with a conditional database update, so a queued transfer paused or cancelled during a claim cannot be accidentally started. Workers re-check persisted state before opening a connection. Pausing a queued item removes it from the runnable queue; resuming it returns it to the FIFO queue.

Transient network failures and retryable HTTP responses (408, 425, 429 and selected 5xx responses) receive bounded exponential backoff, honoring a valid `Retry-After` value when supplied. Permanent client errors are not retried. Incomplete bytes remain in a sibling `.part` file and can be resumed with HTTP Range requests.

If Android recreates the sticky foreground service after process death, interrupted `Downloading` records are returned to the FIFO queue and resumed from their saved partial files. When the app returns to the foreground, it also starts the recovery service to reconcile interrupted `Downloading` records and continue persisted `Queued` work. On reboot or app replacement, a receiver checks the persisted queue and posts a notification asking the user to open Prism; it deliberately does not start a `dataSync` foreground service from `BOOT_COMPLETED`, which is restricted on Android 15. Opening Prism starts the normal foreground recovery flow. Android 15's six-hour `dataSync` foreground-service timeout is handled by pausing active records and preserving partial files so they can resume on the next app open. Pause/resume control objects are in-memory and do not survive process death; persisted transfer state and partial bytes provide recovery. Force-stop still requires the user to launch Prism manually. Authentication headers, segmented/multi-connection downloads, boot-time scheduling, and physical-device validation remain outstanding.

## Architecture and known limitations

The Android app is deliberately independent of the Tauri desktop shell. The stable path delegates transfers to Android's `DownloadManager`; the beta path uses Prism's own foreground service and HTTP engine. Prism Engine posts an ongoing, low-importance progress notification with a tap-to-open action and state-appropriate Pause/Resume and Cancel controls. Completed and failed transfers move to a separate, user-configurable results notification channel; user-initiated cancellations are silent. Resuming from a notification starts/promotes the service as a `dataSync` foreground service before database or network work. Android 13+ notification permission is requested contextually after the first successful download is queued, following an explanation of progress alerts and notification controls. Declining does not block downloads; the in-app Enable action can retry when Android allows it or direct the user to app notification settings when the system no longer offers the permission dialog. The app reports runtime permission, app-wide blocking, and progress/results channel states separately. Android's system `DownloadManager` owns its own notifications and does not expose third-party pause/resume controls.

This is not yet feature parity with desktop Prism or a replacement for 1DM. In particular:

- Android's system DownloadManager does not expose pause/resume controls to third-party apps.
- This implementation does not yet use Prism's Rust engine or multi-connection acceleration.
- Pause/resume control objects are in-memory and do not survive process death. Persisted transfer state and partial files support service/app recovery, but force-stop and reboot behavior still requires explicit validation.
- Automatic browser interception, video extraction, and torrent support remain future work. The beta queue is FIFO and supports a configurable bounded worker pool, but each transfer still uses a single HTTP connection.

The next milestones are Android-version-compatible boot scheduling, stronger service/recovery and device integration tests, authentication headers, segmented transfers, and evaluation of a JNI/UniFFI boundary for sharing the Rust engine where its dependencies and platform support permit. This remains an early Android implementation, not full desktop feature parity.

# Prism for Android (initial implementation)

This directory contains the first native Android application slice for issue #209.

## Scope

The initial app is intentionally independent of the Tauri desktop shell. It provides:
- A native Jetpack Compose interface for adding HTTP(S) downloads.
- Android's system DownloadManager for durable background transfers and system notifications.
- A local download list with status and progress.
- App-specific external storage, avoiding broad storage permissions.

This is a foundation, not feature parity with desktop Prism. Segmented downloading, browser interception, video extraction, torrent support, queues, and shared Rust-engine integration are follow-up work.

## Requirements

- Android Studio Ladybug or newer
- JDK 17
- Android SDK 35

Open this `android/` directory in Android Studio and run the `app` configuration.

## Design note

Android's DownloadManager owns the transfer lifecycle in this first slice. This keeps downloads alive when the UI is closed and delegates network retry, connectivity handling, and completion notifications to Android. It does not provide Prism's multi-connection acceleration; that requires a dedicated foreground download service and a platform-compatible integration with the Rust engine.

# Prism for phones and tablets

The Android and iPhone apps of Prism. Both are native (Jetpack Compose, SwiftUI) and stand on the
same Rust core, `crates/prism-mobile`, which uses the engine of the desktop app.

| Folder | What |
|---|---|
| `android/` | The Android app, [how to build it](android/README.md). Android 10 and later |
| `ios/` | The iPhone and iPad app, [how to build it](ios/README.md). iOS 17 and later, no Mac needed |
| `i18n/` | Texts: the key is the English text, one file per language and part of the app |
| `icons/` | Icons that the desktop app doesn't have |
| `tools/` | Builds the core, ffmpeg and yt-dlp for both systems, packs the `.ipa`, checks licences |
| `release.json` | The files of the current beta, read by the website and the tools below |

## Texts

`python mobile/tools/i18n.py` compares every language with the Czech one, where no text is missing:
missing and extra texts, `{placeholders}`, plural forms. To add a language, copy the files of
another one, translate the values, add its code to `FORMS` in that script and to the list of
languages in `crates/prism-mobile/src/texts.rs`.

## Where the apps can be installed from

- **GitHub:** a pre-release with the tag from `release.json`. It must never be the latest release:
  the desktop app looks there for its updates.
- **F-Droid:** Prism's own repository, `https://prismdl.site/fdroid/repo`, made by `tools/fdroid.py`.
- **AltStore and SideStore:** the source `https://prismdl.site/altstore.json`, made by `tools/altstore.py`.

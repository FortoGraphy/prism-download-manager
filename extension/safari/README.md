# Safari on macOS

This opt-in build adds a Safari Web Extension to a **copy** of Prism.app. It uses the existing download manager and native messaging host. Safari loads the extension from inside Prism.app, so there is only one application to install.

## Build Prism with Safari in Settings

Use a Mac with Xcode, an Apple Development signing identity, a current stable Rust toolchain and Node.js 24 with npm. Run from the root of this branch in a local folder outside cloud sync. The script builds for the native Mac architecture, installs the locked npm dependencies and signs a new copy. Your installed Prism stays in place.

```sh
out="$(mktemp -d)/safari"
extension/safari/build-app.sh "$out"
extension/safari/test.sh "$out/Prism.app"
```

If you have several signing identities, set `APPLE_SIGNING_IDENTITY` to the identity you want before building. WebKit validation in the last command needs macOS 15.4 or later.

Open **Prism → Settings → Browser integration** after installation. Safari appears first in the browser list and the setup guide. **Safari Settings** opens the extension pane. The row reads the extension state from SafariServices separately from the last contact from any browser. **Ready** means Safari has enabled the extension and Prism has its native helper. Website permissions and automatic capture are separate choices. **Off** means the extension is disabled. **Unknown** means Safari did not confirm its state.

These previews show the settings components with sample browser states.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="screenshots/settings-dark.png">
  <img src="screenshots/settings-light.png" alt="Safari selected in the setup guide and listed first in Browsers with its Ready badge and Safari Settings button" width="740">
</picture>

## Add the extension to an existing release

For just the toolbar button, context menu and link capture, start with a trusted stock Prism.app. This quicker build re-signs a copy and leaves the compiled settings interface unchanged.

```sh
out="$(mktemp -d)/safari"
APPLE_SIGNING_IDENTITY="Apple Development" extension/safari/build.sh /Applications/Prism.app "$out"
extension/safari/test.sh "$out/Prism.app"
```

## Install and try it

1. Quit Prism. Keep a backup of the original application, then move the new Prism.app to `/Applications/Prism.app`. Launch Prism once. The extension sandbox may prevent the helper from running in a user Applications folder or a temporary build directory.
2. Open **Safari → Settings → Extensions**, check **Prism for Safari** and allow access on sites where you want to use it. Safari manages these permissions separately from Prism’s browser registration list.
3. Right-click a download link and choose **Download with Prism**, or open the toolbar button to paste a direct file address.
4. To try automatic capture, enable **Capture file links** in the popup and reload a permitted page. Click a ZIP link and check that only Prism offers to download it. Hold Option to leave a click in Safari. Turn off capture to return to manual handoff.

A stock application update replaces the entire bundle. To keep both the Safari row and the extension, build from an updated checkout containing the Safari changes using `build-app.sh`. To restore just the extension, run `build.sh` on the new stock app. To go back to stock, disable the extension, quit Prism and restore the original app.

This is a local development build. The release workflow, disk images and updater signatures are unchanged. Public distribution would require integrating the extension before signing and notarizing the app and creating update archives. See [Apple’s distribution guide](https://developer.apple.com/documentation/safariservices/distributing-your-safari-web-extension).

## What gets captured

Automatic capture is off by default. On permitted sites, a top-frame content script handles unmodified, same-tab clicks on common archive and installer links or same-origin links with a download attribute. It leaves private windows, scripted clicks, forms, new tabs and blob URLs alone. This cannot intercept every download initiated by Safari.

The native handler checks Prism’s capture switch, excluded sites, key-only mode and extension list for filenames with a suffix. Prism checks its size threshold when it can determine the size. If Prism declines or the request expires, the content script attempts the original link in Safari if the page has not changed. Sign-in protected files may require Safari.

## Native messaging and privacy

Safari sends native messages to the app extension. The sandboxed Swift handler validates the action, rebuilds an allowlisted message and pipes a single length-prefixed request to the bundled `prism-native-host`. The helper handles Prism’s existing challenge and authentication. The handler uses Launch Services to open its containing Prism.app when necessary. There is no new listener, shell command, or URL scheme.

The extension requests outbound networking for the helper’s loopback connection and a read-only sandbox exception for the single connection file `~/Library/Application Support/Prism/ipc.json`. It passes the normal data directory explicitly because the app extension’s home is a sandbox container. Portable or custom data directories are unsupported.

The browser extension stores the capture switch. It sends the file URL, including query parameters, and handoff metadata to Prism. The source page URL is checked locally for exclusions. No cookies, form data, arbitrary headers, browsing history or IPC credentials are forwarded to or from the web page. The popup and context menu work without cookie access.

## Tests and popup previews

`node --test extension/safari/tests/web.mjs` runs the browser tests independently. On macOS, `extension/safari/test.sh` also tests the Swift bridge with mock replies. Pass a built Prism.app to additionally verify its signature and load the extension with WebKit (macOS 15.4+ with a compatible SDK).

The screenshots show the same popup with a sample address and simulated connection status in WebKit.

<img src="screenshots/safari-light.png" alt="Light popup with automatic capture off" width="338">
<img src="screenshots/safari-dark.png" alt="Dark popup with automatic capture on" width="338">

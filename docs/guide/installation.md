# Installing Prism

Download the latest version from the **[Releases page](https://github.com/FortoGraphy/prism-download-manager/releases/latest)**.

| Your system | Download | Notes |
|---|---|---|
| Windows 10 / 11 (64-bit) | `Prism_<version>_x64-setup.exe` | Recommended. Installs for your user account, no admin rights needed. |
| Windows (IT / all users) | `Prism_<version>_x64_en-US.msi` | Installs for all users; needs administrator rights. |
| Windows (no install) | `Prism-<version>-windows-x64-portable.zip` | Unzip anywhere (USB stick works). Settings stay next to `prism.exe`. |
| macOS 11+ — Apple Silicon (M1–M4) | `Prism_<version>_aarch64.dmg` | |
| macOS 11+ — Intel | `Prism_<version>_x64.dmg` | |
| Ubuntu, Debian, Mint, Pop!_OS, elementary | `Prism_<version>_amd64.deb` | ARM64: `Prism_<version>_arm64.deb` |
| Fedora, openSUSE, RHEL | `Prism-<version>-1.x86_64.rpm` | ARM64: `Prism-<version>-1.aarch64.rpm` |
| Any other Linux | `Prism_<version>_amd64.AppImage` | ARM64: `Prism_<version>_aarch64.AppImage` |

Every release also contains `SHA256SUMS.txt`, and from 1.2.8 on each file has a build
provenance attestation: see [Verify a download](../../SECURITY.md#verify-a-download).

The [browser extension](browser-extension.md) is optional. Install it if you want
Prism to capture downloads and videos from your browser.

Launch at login is off for new profiles. You can enable it in Settings → General.

## Before opening the installer

[Verify the download](../../SECURITY.md#verify-a-download) or use the [verification script](verify-release.md). This checks where the build
came from. It cannot establish that the software is safe. If verification fails or
your antivirus flags a file, stop. Leave quarantined files in quarantine and report
the version, operating system and detection name without personal data.

---

## Windows

1. Check that you have the expected installer for your system.
2. Run `Prism_<version>_x64-setup.exe`. The installer is unsigned. If Windows SmartScreen
   warns you about it, cancel the installation and review the warning before proceeding.
3. Prism starts and shows a short welcome tour. It sits in the system tray (bottom-right)
   while it works.

The installer also:
* registers Prism with Chrome, Edge, Brave, Opera, Vivaldi, Chromium and Firefox (so the
  extension can talk to the app),
* opens `magnet:` links and `.torrent` files with Prism,
* adds a Start-menu entry and an uninstaller (Settings → Apps → Prism → Uninstall).

**Portable version:** unzip, run `prism.exe`. Everything (settings, history, tools) stays in
the `data` folder next to it.

## macOS

1. Open the `.dmg` and drag **Prism** into **Applications**.
2. Prism is not notarized by Apple. If macOS blocks the app, stop and review the
   warning. Keep quarantine protection enabled.
3. Optional but recommended for video downloads: `brew install ffmpeg` (Prism can also fetch a
   verified ffmpeg build by itself — Settings → Video & streams → Check tools).

## Linux

**Debian / Ubuntu family**

```bash
sudo apt install ./Prism_<version>_amd64.deb
```

**Fedora / openSUSE**

```bash
sudo dnf install ./Prism-<version>-1.x86_64.rpm      # openSUSE: sudo zypper install ./Prism-*.rpm
```

The package needs any `ffmpeg` (`/usr/bin/ffmpeg`): Fedora's `ffmpeg-free` or the full
`ffmpeg` from RPM Fusion both work, and Prism uses whichever is installed.

**AppImage (any distribution)**

```bash
chmod +x Prism_<version>_amd64.AppImage
./Prism_<version>_amd64.AppImage
```

The deb/rpm packages register Prism with Chrome, Chromium, Edge and Firefox for all users;
the app itself also registers Brave, Vivaldi and Opera for your user on every start.
`ffmpeg` is installed as a dependency of the deb/rpm packages (AppImage users: install
`ffmpeg` from your distribution for video features).

The tray icon needs an AppIndicator-capable desktop (KDE, Cinnamon, XFCE, MATE work out of the
box; on GNOME install the *AppIndicator and KStatusNotifierItem Support* extension).

## Updating

Install the newer version over the old one — your downloads, queues and settings are kept.
yt-dlp (used for video sites) updates itself automatically in the background.

## Uninstalling

* **Windows:** Settings → Apps → Prism → Uninstall (removes the browser registration too).
* **macOS:** drag Prism from Applications to the Trash. Settings live in
  `~/Library/Application Support/Prism` if you want to remove them as well.
* **Linux:** `sudo apt remove prism` / `sudo dnf remove prism`; settings live in
  `~/.local/share/prism`.

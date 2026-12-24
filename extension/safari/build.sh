#!/bin/bash
# Opt-in local build. Do not change the original app, DMG or updater artifacts.
set -euo pipefail

if [[ $# != 2 || -z "${APPLE_SIGNING_IDENTITY:-}" ]]; then
    echo 'Usage: APPLE_SIGNING_IDENTITY="Apple Development" extension/safari/build.sh path/to/Prism.app new-output-directory' >&2
    exit 2
fi
root="$(cd "$(dirname "$0")/../.." && pwd)"
src="$root/extension/safari"
input="$1"
out="$2"
app="$out/Prism.app"
ext="$app/Contents/PlugIns/PrismSafari.appex"
res="$ext/Contents/Resources"
info="$input/Contents/Info.plist"

# Restrict the copy and re-sign operation to a complete, unmodified Prism build.
if [[ "$(plutil -extract CFBundleIdentifier raw "$info")" != dev.prism.manager ||
      ! -x "$input/Contents/MacOS/prism-native-host" || ! -x "$input/Contents/MacOS/prism" ||
      -e "$input/Contents/PlugIns/PrismSafari.appex" ]]; then
    echo 'Supply a stock Prism.app including its native messaging host.' >&2
    exit 1
fi
codesign --verify --deep --strict "$input"
version="$(plutil -extract CFBundleShortVersionString raw "$info")"
build="$(plutil -extract CFBundleVersion raw "$info")"
minimum="$(plutil -extract LSMinimumSystemVersion raw "$info")"
archs="$(xcrun lipo -archs "$input/Contents/MacOS/prism")"
mkdir "$out"  # A fresh directory prevents merging into an existing installation.
ditto "$input" "$app"
mkdir -p "$ext/Contents/MacOS" "$res/icons"
cp "$src/native/Info.plist" "$ext/Contents/"
plutil -replace CFBundleShortVersionString -string "$version" "$ext/Contents/Info.plist"
plutil -replace CFBundleVersion -string "$build" "$ext/Contents/Info.plist"
plutil -replace LSMinimumSystemVersion -string "$minimum" "$ext/Contents/Info.plist"
cp "$src"/web/* "$res/"
plutil -replace version -string "$version" "$res/manifest.json"
plutil -convert json "$res/manifest.json"
cp "$root"/extension/static/icons/*.png "$res/icons/"
cp "$root/assets/brand/logo-mark-mono.svg" "$res/icons/toolbar.svg"
cp "$app/Contents/Resources/icon.icns" "$res/Prism.icns"

# Target the same architecture(s) as Prism, including universal builds.
slices=()
for arch in $archs; do
    case "$arch" in
        arm64|x86_64) ;;
        *) echo "Unsupported architecture: $arch" >&2; exit 1 ;;
    esac
    slice="$out/PrismSafariExtension-$arch"
    xcrun swiftc -swift-version 5 -O -application-extension -parse-as-library \
        -target "$arch-apple-macos$minimum" -module-name PrismSafariExtension \
        -Xlinker -e -Xlinker _NSExtensionMain "$src"/native/*.swift -o "$slice"
    slices+=("$slice")
done
xcrun lipo -create "${slices[@]}" -output "$ext/Contents/MacOS/PrismSafariExtension"
rm "${slices[@]}"

# Only the Safari extension is sandboxed. Keep the app's usual capabilities.
sign=(codesign --force --sign "$APPLE_SIGNING_IDENTITY" --options runtime --timestamp=none)
"${sign[@]}" "$app/Contents/MacOS/prism-native-host"
"${sign[@]}" --entitlements "$src/native/Safari.entitlements" "$ext"
"${sign[@]}" --entitlements "$root/packaging/macos/entitlements.plist" "$app"
codesign --verify --strict --deep "$app"
echo "Open $app and enable Prism for Safari in Safari → Settings → Extensions."

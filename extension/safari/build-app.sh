#!/bin/bash
# Build the desktop UI, native host and web extension together from this checkout.
set -euo pipefail
root="$(cd "$(dirname "$0")/../.." && pwd)"
cd "$root"
: "${APPLE_SIGNING_IDENTITY:=Apple Development}"
identity="$APPLE_SIGNING_IDENTITY"
# Only the final copy should be development-signed.
unset APPLE_SIGNING_IDENTITY
target="$(rustc -vV | awk '/^host: / {print $2}')"
case "$target" in
    aarch64-apple-darwin|x86_64-apple-darwin) ;;
    *) echo 'Use a Mac with Xcode and a native Rust toolchain.' >&2; exit 1 ;;
esac
out="${1:-$(mktemp -d)/safari}"
if [[ -e "$out" ]]; then
    echo 'Choose a new output directory.' >&2
    exit 1
fi
npm ci --prefix app
npm ci --prefix extension
npm run build --prefix extension
node scripts/build-sidecar.mjs --target "$target"
(cd app && npm run tauri -- build --target "$target" --bundles app)
app="target/$target/release/bundle/macos/Prism.app"
APPLE_SIGNING_IDENTITY="$identity" extension/safari/build.sh "$app" "$out"

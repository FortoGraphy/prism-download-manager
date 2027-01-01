#!/bin/bash
set -euo pipefail
src="$(cd "$(dirname "$0")" && pwd)"
node --test "$src/tests/web.mjs"
temp="$(mktemp -d)"
trap 'rm -rf "$temp"' EXIT
xcrun swiftc -swift-version 5 "$src/native/Prism.swift" "$src/tests/BridgeTests.swift" -o "$temp/native"
"$temp/native"
if [[ $# == 1 ]]; then
    app="$(cd "$1" && pwd)"
    codesign --verify --deep --strict "$app"
    xcrun clang -fobjc-arc -fmodules -framework Foundation -framework AppKit -framework WebKit \
        "$src/tests/CheckWebKit.m" -o "$temp/check"
    "$temp/check" "$app/Contents/PlugIns/PrismSafari.appex"
fi

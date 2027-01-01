#!/bin/bash
# Builds Prism's core for iPhones and iPads: a static library, its C header and the Swift side.
#
#   mobile/tools/core-ios.sh [device] [simulator] [isim] [bindings]      (nothing = device bindings)
#
#   device      arm64 iPhone and iPad
#   simulator   arm64 simulator of Xcode
#   isim        x86_64 simulator (isim in WSL)
#   bindings    Core/Swift/prism_mobile.swift and Core/FFI from the library's own description
#
# Works on Linux (WSL) and on macOS. On Linux it needs clang and a copy of Apple's SDK folder
# (`Platforms` and `Toolchains`), found in $PRISM_IOS_SDK, ~/sdk or xtool's Swift SDK.
# Output: mobile/ios/Core/lib/<device|simulator|isim>/libprism_mobile.a (or $PRISM_CORE_OUT).
#
#   PRISM_TARGET_DIR   Rust's build folder (default ~/target-ios): keep it off /mnt/c, that is slow
#   PRISM_JOBS         how many compilers at once (default 8)
#   PRISM_PROFILE      release (default) or dev
set -euo pipefail

here=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
repo=${PRISM_REPO:-$(cd "$here/../.." && pwd)}
out=${PRISM_CORE_OUT:-$repo/mobile/ios/Core}
export CARGO_TARGET_DIR=${PRISM_TARGET_DIR:-$HOME/target-ios}
export CARGO_BUILD_JOBS=${PRISM_JOBS:-8}
export IPHONEOS_DEPLOYMENT_TARGET=17.0
profile=${PRISM_PROFILE:-release}
# Small and quick to link; a crash still says where it was.
export CARGO_PROFILE_RELEASE_DEBUG=${CARGO_PROFILE_RELEASE_DEBUG:-line-tables-only}
export CARGO_PROFILE_RELEASE_STRIP=none
export CARGO_PROFILE_RELEASE_LTO=${CARGO_PROFILE_RELEASE_LTO:-off}
export CARGO_PROFILE_RELEASE_PANIC=unwind
[ $# -gt 0 ] || set -- device bindings

fail() { echo "core-ios: $*" >&2; exit 1; }

# A copy that is whole or isn't there: writing to the Windows disk fails now and then when WSL is
# short of memory.
put() {
  local try
  for try in 1 2 3 4; do
    if dd if="$1" of="$2.new" bs=1M status=none && cmp -s "$1" "$2.new"; then mv "$2.new" "$2"; return; fi
    sleep 3
  done
  fail "$2 couldn't be written, $2.new isn't whole"
}
command -v cargo >/dev/null || fail "cargo isn't here"

if [ "$(uname)" != Darwin ]; then
  for d in "${PRISM_IOS_SDK:-}" "$HOME/sdk" "$HOME/.swiftpm/swift-sdks/darwin.artifactbundle/Developer"; do
    [ -n "$d" ] && [ -d "$d/Platforms/iPhoneOS.platform" ] && sdk=$d && break
  done
  [ -n "${sdk:-}" ] || fail "no copy of Apple's SDK (set PRISM_IOS_SDK)"
  # A new clang for a new SDK: Swift's, the Android NDK's, then the system's.
  for c in "${PRISM_CLANG:-}" /opt/swift/usr/bin/clang /opt/ndk/*/toolchains/llvm/prebuilt/linux-x86_64/bin/clang "$(command -v clang || true)"; do
    [ -n "$c" ] && [ -x "$c" ] || continue
    llvm=$(dirname "$(readlink -f "$c")")
    ar=$(ls "$llvm/llvm-ar" 2>/dev/null || command -v llvm-ar || true)
    [ -n "$ar" ] && clang=$c && break
  done
  [ -n "${clang:-}" ] || fail "no clang with llvm-ar (set PRISM_CLANG)"

  # What Rust's build scripts expect from Xcode, made of clang and the SDK.
  shims=$CARGO_TARGET_DIR/shims
  mkdir -p "$shims"
  root() { ls -d "$sdk/Platforms/$1.platform/Developer/SDKs/$1"[0-9]*.sdk 2>/dev/null | tail -1; }
  cat > "$shims/xcrun" <<X
#!/bin/bash
sdk=iphoneos
while [ \$# -gt 0 ]; do
  case "\$1" in
    --sdk|-sdk) sdk=\$2; shift 2 ;;
    --show-sdk-path) case "\$sdk" in iphonesimulator*) echo "$(root iPhoneSimulator)" ;; *) echo "$(root iPhoneOS)" ;; esac; exit 0 ;;
    --show-sdk-version) echo 27.1; exit 0 ;;
    --find|-f) case "\$2" in clang) echo "$clang" ;; clang++) echo "$clang++" ;; ar|libtool) echo "$ar" ;; *) command -v "\$2" ;; esac; exit 0 ;;
    *) echo "xcrun: \$* isn't known here" >&2; exit 1 ;;
  esac
done
X
  chmod +x "$shims/xcrun"
  # Host programs (build scripts, macros) need a linker too.
  if ! command -v cc >/dev/null; then
    printf '#!/bin/bash\nexec "%s" "$@"\n' "$clang" > "$shims/cc"
    chmod +x "$shims/cc"
  fi
  # A few dependencies are dynamic libraries as well. Cargo makes them although nobody uses them,
  # and linking them would need Apple's linker (LLVM's doesn't know every architecture in the
  # SDK's lists yet). An empty file does; what we want is only the static library.
  cat > "$shims/no-link" <<'X'
#!/bin/bash
while [ $# -gt 0 ]; do
  if [ "$1" = -o ]; then : > "$2"; exit 0; fi
  shift
done
echo "no-link: no output was asked for" >&2
exit 1
X
  chmod +x "$shims/no-link"
  export PATH="$shims:$PATH"
fi

# librqbit-dualstack-sockets 0.7.0 binds to a network interface the way Linux does it on every
# system but macOS, so it doesn't compile for iOS, where it goes as on macOS. Until its authors
# change that (or the workspace carries a patched copy) the two lines are corrected in Cargo's
# unpacked source; for other systems they mean the same as before.
fix_sources() {
  grep -q '^librqbit-dualstack-sockets *=' "$repo/Cargo.toml" && return
  (cd "$repo" && cargo fetch --locked --target aarch64-apple-ios >/dev/null 2>&1) || (cd "$repo" && cargo fetch --locked)
  local f
  for f in "${CARGO_HOME:-$HOME/.cargo}"/registry/src/*/librqbit-dualstack-sockets-0.7.0/src/bind_device.rs; do
    [ -f "$f" ] || fail "librqbit-dualstack-sockets 0.7.0 isn't among the sources; look at fix_sources"
    sed -i.bak 's/target_os = "macos"/target_vendor = "apple"/' "$f"
  done
}

build() { # rust target, folder, clang target, SDK
  local target=$1 to=$2 triple=$3 platform=$4 flags=() key c cxx
  if [ "$(uname)" != Darwin ]; then
    key=${target//-/_}
    local root; root=$(root "$platform")
    # The SDK's own C++ library, not the one of the clang used here.
    c="-target $triple -isysroot $root"
    export "CC_$key=$clang" "CXX_$key=$clang++" "AR_$key=$ar" "CFLAGS_$key=$c" "CXXFLAGS_$key=$c -nostdinc++ -isystem $root/usr/include/c++/v1 -Wno-#warnings"
    export "CARGO_TARGET_$(tr a-z- A-Z_ <<< "$target")_LINKER=$shims/no-link"
    export SDKROOT=$root
  fi
  if [ "$profile" = release ]; then
    flags+=(--release)
  fi
  # Folders of the computer that built it (and its user's name) don't belong into the app. These
  # flags can't hold a space.
  if [ "$profile" = release ] && [[ "$HOME$repo$CARGO_TARGET_DIR${CARGO_HOME:-}" != *" "* ]]; then
    local upper; upper=$(tr a-z- A-Z_ <<< "$target")
    export "CARGO_TARGET_${upper}_RUSTFLAGS=--remap-path-prefix=$HOME=home --remap-path-prefix=${CARGO_HOME:-$HOME/.cargo}=cargo --remap-path-prefix=$CARGO_TARGET_DIR=target --remap-path-prefix=$repo=prism"
    key=${target//-/_}; c=CFLAGS_$key cxx=CXXFLAGS_$key
    local map="-ffile-prefix-map=$HOME=home -ffile-prefix-map=${CARGO_HOME:-$HOME/.cargo}=cargo -ffile-prefix-map=$CARGO_TARGET_DIR=target -ffile-prefix-map=$repo=prism"
    export "$c=${!c:-} $map" "$cxx=${!cxx:-} $map"
  fi
  echo "== $target ($profile)"
  # Only the static library: the dynamic one would need Apple's linker.
  (cd "$repo" && cargo rustc -p prism-mobile --lib --crate-type staticlib --target "$target" --locked "${flags[@]}")
  mkdir -p "$out/lib/$to"
  local lib=$CARGO_TARGET_DIR/$target/$([ "$profile" = release ] && echo release || echo debug)/libprism_mobile.a
  put "$lib" "$out/lib/$to/libprism_mobile.a"
  ls -la "$out/lib/$to/libprism_mobile.a"
}

bindings() {
  echo "== Swift bindings"
  local lib target
  # The description is in every library; the newest is the right one.
  lib=$(ls -t "$out"/lib/*/libprism_mobile.a 2>/dev/null | head -1)
  [ -n "$lib" ] || fail "build a library first"
  # Every time a new one: nothing is deleted.
  local tmp; tmp=$CARGO_TARGET_DIR/bindings-$(date +%Y%m%d-%H%M%S)-$$
  (cd "$repo" && unset SDKROOT && cargo run -p prism-mobile --features bindgen --bin uniffi-bindgen --locked -- \
    generate "$lib" --language swift --no-format --out-dir "$tmp")
  mkdir -p "$out/Swift" "$out/FFI/include"
  cp "$tmp/prism_mobile.swift" "$out/Swift/"
  cp "$tmp/prism_mobileFFI.h" "$out/FFI/include/"
  printf 'module prism_mobileFFI {\n    header "prism_mobileFFI.h"\n    export *\n}\n' > "$out/FFI/include/module.modulemap"
  echo "$out/Swift/prism_mobile.swift: $(wc -l < "$out/Swift/prism_mobile.swift") lines"
}

fix_sources
for what in "$@"; do
  case "$what" in
    device) build aarch64-apple-ios device "arm64-apple-ios$IPHONEOS_DEPLOYMENT_TARGET" iPhoneOS ;;
    simulator) build aarch64-apple-ios-sim simulator "arm64-apple-ios$IPHONEOS_DEPLOYMENT_TARGET-simulator" iPhoneSimulator ;;
    isim) build x86_64-apple-ios isim "x86_64-apple-ios$IPHONEOS_DEPLOYMENT_TARGET-simulator" iPhoneSimulator ;;
    bindings) bindings ;;
    *) fail "unknown: $what (device, simulator, isim, bindings)" ;;
  esac
done

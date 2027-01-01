#!/usr/bin/env bash
# Builds crates/prism-mobile for Android: libprism_mobile.so for each ABI and its Kotlin bindings.
# Runs in Linux (WSL on Windows, see core-android.ps1; on Linux or a Mac it can be called directly):
#
#   core-android.sh <abis: arm64-v8a,x86_64> <folder for lib/<abi>/*.so> <folder for the Kotlin>
#
# Nothing is deleted: Kotlin from before goes into `stare/<time>` beside its folder.
#
# Needs: Rust with the targets aarch64-linux-android and x86_64-linux-android, the Android NDK
# (r28 or newer), clang and cmake (aws-lc).
# Environment: ANDROID_NDK_HOME (else the newest in /opt/ndk), PRISM_TARGET (cargo's folder, else
# /root/target/prism-android), PRISM_JOBS (8), PRISM_PROFILE (release).
set -euo pipefail

abis=${1:?abis} libs=${2:?folder for the libraries} bindings=${3:?folder for the bindings}
repo=$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)
min_sdk=29
# WSL adds the whole PATH of Windows; its cmake and clang must not be found.
PATH=$(echo "$PATH" | tr ':' '\n' | grep -v '^/mnt/' | paste -sd:)
[ -d /root/.cargo/bin ] && export PATH="/root/.cargo/bin:$PATH"
ndk=${ANDROID_NDK_HOME:-$(ls -d /opt/ndk/android-ndk-r* 2>/dev/null | sort -V | tail -1)}
[ -d "$ndk" ] || { echo "The Android NDK isn't here: set ANDROID_NDK_HOME." >&2; exit 2; }
bin=$(echo "$ndk"/toolchains/llvm/prebuilt/*/bin)
export CARGO_TARGET_DIR=${PRISM_TARGET:-/root/target/prism-android}
export ANDROID_NDK_HOME=$ndk ANDROID_NDK_ROOT=$ndk ANDROID_NDK=$ndk
export CARGO_TERM_COLOR=never CARGO_NET_RETRY=10
# The generator of the bindings needs the symbols; only the copy for the app is stripped. The
# whole one stays in cargo's folder, to read crashes with (llvm-symbolizer).
export CARGO_PROFILE_RELEASE_STRIP=none
profile=${PRISM_PROFILE:-release}
jobs=${PRISM_JOBS:-8}
cd "$repo"
# On Android threads are in libc; crates that ask for libpthread get an empty one.
stubs=$CARGO_TARGET_DIR/stubs
mkdir -p "$stubs"
[ -f "$stubs/libpthread.a" ] || "$bin/llvm-ar" crs "$stubs/libpthread.a"

for abi in ${abis//,/ }; do
  case $abi in
    arm64-v8a) triple=aarch64-linux-android ;;
    x86_64) triple=x86_64-linux-android ;;
    *) echo "Prism isn't built for $abi." >&2; exit 2 ;;
  esac
  low=${triple//-/_} up=$(echo "${triple//-/_}" | tr a-z A-Z)
  clang="$bin/$triple$min_sdk-clang"
  export "CC_$low=$clang" "CXX_$low=$clang++" "AR_$low=$bin/llvm-ar" "RANLIB_$low=$bin/llvm-ranlib"
  export "CARGO_TARGET_${up}_LINKER=$clang" "CARGO_TARGET_${up}_AR=$bin/llvm-ar"
  # 16 KB pages: Android 15 and newer have phones where a library with 4 KB ones can't load.
  # The build id tells which mapping belongs to a crash.
  # The RAR library is C++ and doesn't ask for its runtime: it is linked in, the only C++ here.
  # Nothing may stay undefined, or the library would build and then not load in the phone.
  export "CARGO_TARGET_${up}_RUSTFLAGS=-C link-arg=-Wl,-z,max-page-size=16384 -C link-arg=-Wl,--build-id=sha1 -L native=$stubs -C link-arg=-lc++_static -C link-arg=-lc++abi -C link-arg=-Wl,--no-undefined"
  export "BINDGEN_EXTRA_CLANG_ARGS_$low=--sysroot=$ndk/toolchains/llvm/prebuilt/linux-x86_64/sysroot --target=$triple$min_sdk"
  echo "== $abi"
  cargo build --locked -p prism-mobile --lib --target "$triple" --profile "$profile" -j "$jobs"
  dir=$profile; [ "$profile" = dev ] && dir=debug
  so="$CARGO_TARGET_DIR/$triple/$dir/libprism_mobile.so"
  mkdir -p "$libs/$abi"
  "$bin/llvm-strip" --strip-unneeded -o "$libs/$abi/libprism_mobile.so" "$so"
  # Better an error here than an app that doesn't start.
  "$bin/llvm-readelf" -lW "$libs/$abi/libprism_mobile.so" | awk '$1=="LOAD" && $NF!="0x4000" && $NF!="0x10000" {bad=1} END {exit bad}' \
    || { echo "$abi: the library isn't aligned for 16 KB pages." >&2; exit 1; }
  names=$("$bin/llvm-nm" -D --defined-only "$libs/$abi/libprism_mobile.so")
  [[ $names == *Java_app_prism_mobile_PrismNative_init* ]] \
    || { echo "$abi: PrismNative_init is missing in the library." >&2; exit 1; }
done

# The bindings are read from the finished library, so they always fit it. The generator runs here.
echo "== bindings"
# It reads everything from the library, so one is enough for a version of UniFFI: making it means
# building the whole core once more for this computer.
version=$(grep -A1 '^name = "uniffi"$' Cargo.lock | sed -n 's/^version = "\(.*\)"$/\1/p')
generator="$CARGO_TARGET_DIR/uniffi-bindgen-$version"
if [ ! -x "$generator" ]; then
  cargo build --locked -p prism-mobile --features bindgen --bin uniffi-bindgen -j "$jobs"
  cp "$CARGO_TARGET_DIR/debug/uniffi-bindgen" "$generator"
fi
first=${abis%%,*}
mkdir -p "$bindings"
if [ -e "$bindings/app" ]; then
  # Beside the folder, not in it: Gradle compiles everything it finds there.
  aside=$(cd "$bindings/.." && pwd)/stare/$(date +%Y%m%d-%H%M%S)-$$
  mkdir -p "$aside"
  mv "$bindings/app" "$aside/app"
fi
[ "$first" = arm64-v8a ] && triple=aarch64-linux-android || triple=x86_64-linux-android
dir=$profile; [ "$profile" = dev ] && dir=debug
"$generator" generate --language kotlin --no-format \
  --config "$repo/mobile/android/uniffi.toml" --out-dir "$bindings" "$CARGO_TARGET_DIR/$triple/$dir/libprism_mobile.so"
ls -l "$libs"/*/libprism_mobile.so

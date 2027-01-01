#!/usr/bin/env bash
# The tests of run.sh in a simulator, with the frameworks as they go into the app.
#
#   app.sh isim [toolbox arguments]        in isim, a simulator for Linux
#   app.sh simulator [toolbox arguments]   in Apple's simulator, on a Mac
#
# Without arguments: both suites. Needs mobile/ios/Frameworks and mobile/ios/Resources/python from
# build.sh, and for isim ISIM_PYTHON, the file that "build.sh isim" makes. OUT is the work folder.
#
# isim measures waits with the computer's clock, and WSL sets that back by a second or two while the
# computer is busy: there a cancel can now and then take that much longer than the suites allow. An
# iPhone uses a clock that only goes forward.
set -euo pipefail
here=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
ios=$(cd "$here/../../../ios" && pwd)
where=${1:-}; shift || true
case $where in isim|simulator) ;; *) sed -n '2,12p' "$0"; exit 2 ;; esac
out=${OUT:-$(mktemp -d)}
app=$out/Toolbox.app
slice=ios-arm64_x86_64-simulator

# Reading Windows' files from Linux fails now and then while the computer is busy.
copy() { local n; for n in 1 2 3 4 5; do cp -R "$@" && return; sleep 2; done; return 1; }

rm -rf "$app"; mkdir -p "$app/Frameworks" "$out/files" "$out/cache"
copy "$ios"/Frameworks/*.xcframework/$slice/*.framework "$app/Frameworks/"
copy "$ios/Resources/python" "$app/python"
cat > "$app/Info.plist" <<'P'
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
  <key>CFBundleExecutable</key><string>Toolbox</string>
  <key>CFBundleIdentifier</key><string>app.prism.toolbox</string>
  <key>CFBundleName</key><string>Toolbox</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>1.0</string>
  <key>CFBundleVersion</key><string>1</string>
  <key>CFBundleSupportedPlatforms</key><array><string>iPhoneSimulator</string></array>
  <key>MinimumOSVersion</key><string>17.0</string>
  <key>UILaunchScreen</key><dict/>
</dict></plist>
P

# Through the app's own loader: a library that is opened with dlopen() finds less than a linked one.
loader=$ios/Sources/PrismTools
args=(-O1 -I"$here/../include" -I"$loader/include" "$here/toolbox.c" "$loader/tools.c"
  -Wl,-rpath,@executable_path/Frameworks -o "$app/Toolbox")
if [ $where = isim ]; then
  isim=${ISIM:-$HOME/.local/bin/isim} apple=/System/Library/Frameworks
  : "${ISIM_PYTHON:?is not set (build.sh isim makes it)}"
  PATH=$(ls -d /usr/lib/llvm-*/bin | tail -1):$PATH
  export CLANG=${CLANG:-$(command -v clang)} ISIM_MIN_IOS=17.0
  # isim has no VideoToolbox: one that has the names is enough, its encoders then say no.
  mkdir "$app/Frameworks/VideoToolbox.framework"
  llvm-nm -mu -arch x86_64 "$app/Frameworks/PrismTools.framework/PrismTools" |
    sed -n 's/.*external _\(.*\) (from VideoToolbox)/\1/p' |
    sed 's/^k.*/const void *&;/; t; s/.*/int &(void) { return -12903; }/' > "$out/vt.c"
  "$isim" cc -dynamiclib -install_name @rpath/VideoToolbox.framework/VideoToolbox "$out/vt.c" \
    -o "$app/Frameworks/VideoToolbox.framework/VideoToolbox"
  # What its C library lacks.
  "$isim" cc -dynamiclib -fno-builtin -w -install_name @rpath/system.dylib -DREAL "$here/isim.c" \
    -o "$app/Frameworks/system.dylib"
  "$isim" cc -dynamiclib -fno-builtin -w -install_name @rpath/isim.dylib -Wl,-reexport-lSystem \
    "$here/isim.c" "$app/Frameworks/system.dylib" -o "$app/Frameworks/isim.dylib"
  copy "$ISIM_PYTHON" "$app/Frameworks/Python.framework/Python"
  for f in PrismTools Python; do
    # It takes files for one processor only, and its CoreFoundation is a part of Foundation.
    f=$app/Frameworks/$f.framework/$f
    llvm-lipo -info "$f" | grep -q '^Non-fat' ||
      { llvm-lipo "$f" -thin x86_64 -output "$f.x86_64" && mv "$f.x86_64" "$f"; }
    llvm-install-name-tool -change $apple/CoreFoundation.framework/CoreFoundation $apple/Foundation.framework/Foundation \
      -change $apple/VideoToolbox.framework/VideoToolbox @rpath/VideoToolbox.framework/VideoToolbox \
      -change /usr/lib/libSystem.B.dylib @rpath/isim.dylib "$f"
  done
  "$isim" cc -DISIM "${args[@]}" -framework Foundation
else
  sdk=$(xcrun --sdk iphonesimulator --show-sdk-path)
  xcrun clang -target "$(uname -m)-apple-ios17.0-simulator" -isysroot "$sdk" "${args[@]}" -framework CoreFoundation
  codesign --force --sign - "$app"/Frameworks/*.framework
  codesign --force --sign - "$app"
  id=$(xcrun simctl list devices available | sed -n 's/^ *iPhone .*(\([0-9A-F-]\{36\}\)).*/\1/p' | tail -1)
  xcrun simctl boot "$id" 2> /dev/null || true
  xcrun simctl bootstatus "$id" -b > /dev/null
fi

toolbox() { # its arguments; the exit code is its own
  if [ $where = isim ]; then
    # It says how the program ended, but not with its own exit code.
    PRISM_CACHE=$out/cache timeout 900 "$isim" run "$app" --headless --script 'wait 880; quit' "$@" \
      > "$out/log" 2>&1 || true
    grep -v 'SpringBoard\|^isim' "$out/log" || true
    ! grep '^isim.* exited with [1-9]\|^isim: FATAL\|^isim: guest crashed' "$out/log"
  else
    # A program of the simulator like the app's own code, without the screen an app must show.
    SIMCTL_CHILD_PRISM_CACHE=$out/cache SIMCTL_CHILD_PRISM_TEST_SITE=${PRISM_TEST_SITE:-} \
      SIMCTL_CHILD_PRISM_TEST_TLS=${PRISM_TEST_TLS:-} xcrun simctl spawn "$id" "$app/Toolbox" "$@"
  fi
}

if [ $# -gt 0 ]; then
  toolbox "$@"
  exit
fi
failed=0 f=$out/files
toolbox suite ffmpeg "$f" || failed=1
toolbox ffmpeg -v error -y -i "$f/tone.m4a" -t 6 -c copy "$f/part.ts"
. "$here/site.sh"
site "$out" "$f"
toolbox suite yt-dlp "$f" || failed=1
exit $failed

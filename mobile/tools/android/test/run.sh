#!/bin/bash
# run.sh SCRIPT [FILE…]: runs a shell script on a device inside a small app, where Android allows as
# little as in Prism. The script finds the tools in $LIB and the files next to itself. Ends like it.
# Needs the Android SDK, a JDK and build.sh's libraries. SERIAL: the device, ABI: x86_64 or arm64-v8a.
set -euo pipefail
export MSYS_NO_PATHCONV=1
here=$(cd "$(dirname "$0")" && { pwd -W 2>/dev/null || pwd; })
SDK=${ANDROID_HOME:?the Android SDK}
ABI=${ABI:-x86_64}
WORK=${WORK:?a folder for the built app}
# Windows programs want C:/… from Git Bash.
if command -v cygpath >/dev/null; then WORK=$(cygpath -m "$WORK") SDK=$(cygpath -m "$SDK"); fi
libs=${LIBS:-$here/../../../android/app/src/main/jniLibs}
tools=$(ls -d "$SDK"/build-tools/* | tail -1)
android=$(ls -d "$SDK"/platforms/android-3[0-9] | tail -1)/android.jar
adb() { "$SDK/platform-tools/adb" -s "${SERIAL:?the device, see adb devices}" "$@"; }
tool() { if [ -e "$tools/$1.bat" ]; then cmd.exe /c "$(cygpath -w "$tools/$1.bat")" "${@:2}"; else "$tools/$1" "${@:2}"; fi; }

if [ -z "${KEEP:-}" ]; then
  mkdir -p "$WORK/classes" "$WORK/lib/$ABI"
  javac -nowarn -source 17 -target 17 -cp "$android" -d "$WORK/classes" "$here/app/Main.java"
  tool d8 --min-api 29 --lib "$android" --output "$WORK" "$WORK"/classes/tools/test/*.class
  cp "$libs/$ABI"/*.so "$WORK/lib/$ABI/"
  "$tools/aapt2" link -o "$WORK/app.apk" -I "$android" --manifest "$here/app/AndroidManifest.xml" \
    --min-sdk-version 29 --target-sdk-version 36
  (cd "$WORK" && "$(command -v jar)" --update --file app.apk classes.dex "lib/$ABI")
  "$tools/zipalign" -f -P 16 4 "$WORK/app.apk" "$WORK/aligned.apk"
  [ -e "$WORK/key.jks" ] || keytool -genkeypair -keystore "$WORK/key.jks" -storepass testtest \
    -alias test -keyalg RSA -validity 10000 -dname CN=test 2>/dev/null
  tool apksigner sign --ks "$WORK/key.jks" --ks-pass pass:testtest --out "$WORK/test.apk" "$WORK/aligned.apk"
  adb install -r "$WORK/test.apk"
fi
script=$1; shift
inside() { adb shell "run-as tools.test sh -c '$1'"; }
inside 'rm -rf files/*; mkdir -p files'
tr -d '\r' < "$script" > "$WORK/run.sh"
for file in "$WORK/run.sh" "$@"; do
  name=$(basename "$file")
  adb push "$file" "/data/local/tmp/$name" >/dev/null
  inside "cp /data/local/tmp/$name files/$name"
  adb shell rm "/data/local/tmp/$name"
done
adb shell am start -n tools.test/.Main >/dev/null
end=
for _ in $(seq "${LIMIT:-300}"); do
  end=$(inside 'cat files/done.txt 2>/dev/null' | tr -d '\r') || true
  [ -z "$end" ] || break
  sleep 1
done
inside 'cat files/out.txt'
echo "${end:-not finished in ${LIMIT:-300} s}"
[ "$end" = 'exit 0' ]

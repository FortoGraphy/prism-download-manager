#!/usr/bin/env bash
# Builds what the iPhone app needs for videos and puts it into mobile/ios:
#   Frameworks/PrismTools.xcframework  ffmpeg, ffprobe and yt-dlp as functions (prism_tools.h)
#   Frameworks/Python.xcframework      Python with all its C modules in one library
#   Resources/python                   Python's own files, yt-dlp and its packages, compiled
# and beside this script BUILD-INFO.txt and licences/, for the app's page about licences.
#
# Runs in Linux (WSL PrismBuild), no Mac needed:
#   build.sh [fetch|sdk|codecs|ffmpeg|python|crypto|tools|resources|package|info|check]...
# Without a name it does all of them. TARGETS picks from: ios simarm simx86 linux. The target
# linux is the same code as a program for this computer, for test/run.sh. One more part, isim,
# makes the Python that test/app.sh needs for the isim simulator.
#
# Needs clang and lld with Mach-O (the NDK's do), make, nasm, meson, ninja, pkg-config, python3,
# and Apple's SDKs in $SDKROOTS (copied from an Xcode by the owner of a licence).
set -euo pipefail

here=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
app=$(cd "$here/../../ios" && pwd)
android=$(cd "$here/../android" && pwd) # shares its patch and its check for FFmpeg's licence
W=${PRISM_IOS_WORK:-/root/ios-tools}
SDKROOTS=${SDKROOTS:-/root/sdk}
JOBS=${JOBS:-8}
MIN=17.0
TARGETS=${TARGETS:-ios simarm simx86}
export SOURCE_DATE_EPOCH=1767225600 LC_ALL=C TZ=UTC PYTHONHASHSEED=0

# The first clang that can also link Mach-O.
find_llvm() {
  local d
  for d in "${LLVM_BIN:-}" /opt/ndk/toolchains/llvm/prebuilt/linux-x86_64/bin \
           /opt/ndk/android-ndk-*/toolchains/llvm/prebuilt/linux-x86_64/bin \
           /root/android-tools/ndk/android-ndk-*/toolchains/llvm/prebuilt/linux-x86_64/bin \
           /usr/lib/llvm-*/bin; do
    if [ -x "$d/clang" ] && [ -x "$d/ld64.lld" ]; then echo "$d"; return; fi
  done
  echo "no clang with ld64.lld (set LLVM_BIN=...)" >&2
  return 1
}
LLVM=$(find_llvm)

say() { printf '\n== %s\n' "$*"; }
quiet() { # log command...: shows the log only when the command fails
  local log=$1; shift
  "$@" >"$log" 2>&1 || { tail -40 "$log" >&2; echo "failed: $1 (see $log)" >&2; return 1; }
}
unpack() { # archive folder: freshly into the target's build folder
  rm -rf "${B:?}/${2:?}"; mkdir -p "$B/$2"
  tar xf "$W/dl/$1" -C "$B/$2" --strip-components=1 --no-same-owner
}

# ---- sources ---------------------------------------------------------------------------------
fetch() {
  say "sources"
  mkdir -p "$W/dl"
  local name sum url licence from
  while read -r name sum url licence; do
    case $name in ''|'#'*) continue ;; esac
    if [ ! -s "$W/dl/$name" ]; then
      from=/root/android-tools/dl/$name
      if [ -s "$from" ]; then cp "$from" "$W/dl/$name"
      else
        echo "$name"
        curl -4 -sfL --retry 8 --retry-all-errors --connect-timeout 20 -o "$W/dl/$name.part" "$url"
        mv "$W/dl/$name.part" "$W/dl/$name"
      fi
    fi
    echo "$sum  $W/dl/$name" | sha256sum --quiet -c - || { rm -f "$W/dl/$name"; return 1; }
  done < <(tr -d '\r' < "$here/sources.txt")
}

# Apple's newest SDKs name an architecture (arm64e.x1) that lld up to 21 calls a malformed file.
# Nobody builds for it, so it goes out of this copy of the SDK. Safe to run again.
sdk() {
  say "SDK"
  grep -rlZ --include='*.tbd' 'arm64e\.x1' "$SDKROOTS/Platforms" | xargs -0 -r sed -i \
    's/, arm64e\.x1-[a-z-]*//g; s/arm64e\.x1-[a-z-]*, //g; s/arm64e\.x1-/arm64e-/g' || true
  grep -rl --include='*.tbd' 'arm64e\.x1' "$SDKROOTS/Platforms" && return 1
  return 0
}

# ---- one target ---------------------------------------------------------------------------------
wrapper() { # name program arguments...
  { printf '#!/bin/sh\nexec'; printf " '%s'" "${@:2}"; printf ' "$@"\n'; } > "$TC/$1"
  chmod +x "$TC/$1"
}

target() {
  T=$1 B=$W/build/$1 P=$W/prefix/$1 TC=$W/tc/$1
  mkdir -p "$B" "$P/lib/pkgconfig" "$TC"
  APPLE=1 SDK= RT=
  case $T in
    ios)    TRIPLE=arm64-apple-ios$MIN ARCH=arm64 HOST=aarch64-apple-darwin
            SDK=$SDKROOTS/Platforms/iPhoneOS.platform/Developer/SDKs/iPhoneOS.sdk RT=ios DEP=iphoneos.arm64 ;;
    simarm) TRIPLE=arm64-apple-ios$MIN-simulator ARCH=arm64 HOST=aarch64-apple-darwin
            SDK=$SDKROOTS/Platforms/iPhoneSimulator.platform/Developer/SDKs/iPhoneSimulator.sdk RT=iossim DEP=iphonesimulator.arm64 ;;
    simx86) TRIPLE=x86_64-apple-ios$MIN-simulator ARCH=x86_64 HOST=x86_64-apple-darwin
            SDK=$SDKROOTS/Platforms/iPhoneSimulator.platform/Developer/SDKs/iPhoneSimulator.sdk RT=iossim DEP=iphonesimulator.x86_64 ;;
    linux)  TRIPLE=x86_64-linux-gnu ARCH=x86_64 HOST=x86_64-linux-gnu APPLE= ;;
    *) echo "unknown target $T" >&2; return 1 ;;
  esac
  FLAGS="-O2 -fPIC -fstack-protector-strong -ffile-prefix-map=$B=. -ffile-prefix-map=$P=. -ffile-prefix-map=$here=ios-tools"
  if [ "$APPLE" ]; then
    RTLIB=$(ls "$SDKROOTS"/Toolchains/XcodeDefault.xctoolchain/usr/lib/clang/*/lib/darwin/libclang_rt.$RT.a | tail -1)
    # clang looks for the linker beside itself or by --ld-path; Apple's symbols come from the SDK.
    wrapper cc "$LLVM/clang" -target "$TRIPLE" -isysroot "$SDK" --start-no-unused-arguments --ld-path="$LLVM/ld64.lld" --end-no-unused-arguments
    wrapper cxx "$LLVM/clang++" -target "$TRIPLE" -isysroot "$SDK" --start-no-unused-arguments --ld-path="$LLVM/ld64.lld" --end-no-unused-arguments
    sed "s#@TC@#$TC#g; s#@SDK@#$SDK#g; s#@LLVM@#$LLVM#g" > "$TC/xcrun" <<'X'
#!/bin/sh
# Stands in for Apple's xcrun in configure scripts.
while [ $# -gt 0 ]; do
  case $1 in
    --sdk|-sdk) shift 2 ;;
    --show-sdk-path|-show-sdk-path) echo '@SDK@'; exit ;;
    --show-sdk-version|-show-sdk-version) sed -n 's/.*"Version":"\([0-9.]*\)".*/\1/p' '@SDK@/SDKSettings.json'; exit ;;
    --find|-find|-f) find=1; shift ;;
    *) break ;;
  esac
done
tool=$1; shift
case $tool in
  clang|cc|gcc) tool=@TC@/cc ;;
  clang++|c++|g++) tool=@TC@/cxx ;;
  as) tool=@TC@/apple-as ;;
  *) for c in "@TC@/$tool" "@LLVM@/llvm-$tool" "@LLVM@/$tool"; do [ -x "$c" ] && tool=$c && break; done ;;
esac
[ "${find:-}" ] && echo "$tool" && exit
exec "$tool" "$@"
X
    printf '#!/bin/sh\necho "Xcode 27.1"\n' > "$TC/xcodebuild"
    chmod +x "$TC/xcrun" "$TC/xcodebuild"
    wrapper apple-as "$TC/cc" -c -x assembler-with-cpp
    ln -sfn "$LLVM/llvm-objcopy" "$TC/objcopy"
  else
    wrapper cc "${HOST_CC:-clang}"
    wrapper cxx "${HOST_CXX:-clang++}"
  fi
  local t
  for t in ar ranlib nm strip; do ln -sfn "$LLVM/llvm-$t" "$TC/$t"; done
  PATH=$TC:${BASE_PATH:=$PATH}
  export PATH CC=$TC/cc CXX=$TC/cxx AR=$TC/ar RANLIB=$TC/ranlib NM=$TC/nm STRIP=$TC/strip
  export CFLAGS=$FLAGS CXXFLAGS=$FLAGS LDFLAGS=
  export PKG_CONFIG_LIBDIR=$P/lib/pkgconfig PKG_CONFIG_PATH=
}

# The libraries start their threads through us, and a broken assertion ends a run, not the app
# (src/runs.c). configure must not see these names, only make.
HOOKS='-Dpthread_create=prism_pthread_create -Dabort=prism_abort -Dexit=prism_exit
  -D__assert_rtn=prism_assert_rtn -D__assert_fail=prism_assert_fail'
HOOKS=${HOOKS//$'\n'/}

# ---- libraries for FFmpeg, static ------------------------------------------------------------------
codecs() {
  local conf
  say "$T: LAME"
  unpack lame-3.100.tar.gz lame
  # Without LAME's own decoder (mpglib): ffmpeg has one.
  (cd "$B/lame" && quiet ../lame.log sh -c "./configure --host=${HOST/aarch64-apple/arm-apple} --prefix='$P' \
     --disable-shared --enable-static --disable-frontend --disable-decoder --disable-gtktest \
     --disable-dependency-tracking && make -j$JOBS CFLAGS='$FLAGS -O3 $HOOKS' && make install")

  say "$T: Opus"
  unpack opus-1.6.1.tar.gz opus
  (cd "$B/opus" && quiet ../opus.log sh -c "./configure --host=$HOST --prefix='$P' --disable-shared \
     --enable-static --disable-doc --disable-extra-programs --disable-dependency-tracking --with-pic \
     CFLAGS='$FLAGS -O3 -Dabort=prism_abort' && make -j$JOBS && make install")

  say "$T: WebP"
  unpack libwebp-1.6.0.tar.gz webp
  (cd "$B/webp" && quiet ../webp.log sh -c "./configure --host=$HOST --prefix='$P' --disable-shared \
     --enable-static --disable-gl --disable-sdl --disable-png --disable-jpeg --disable-tiff \
     --disable-gif --disable-wic --disable-dependency-tracking --with-pic \
     && for d in sharpyuv src; do make -C \$d -j$JOBS CFLAGS='$FLAGS $HOOKS' install || exit 1; done")

  say "$T: dav1d"
  unpack dav1d-1.5.5.tar.xz dav1d
  conf=()
  if [ "$APPLE" ]; then
    cat > "$B/cross.txt" <<X
[binaries]
c = '$CC'
cpp = '$CXX'
objc = '$CC'
ar = '$AR'
strip = '$STRIP'
nm = '$NM'
[host_machine]
system = 'darwin'
subsystem = 'ios'
kernel = 'xnu'
cpu_family = '${ARCH/arm64/aarch64}'
cpu = '${ARCH/arm64/aarch64}'
endian = 'little'
X
    conf=(--cross-file "$B/cross.txt")
  fi
  (cd "$B/dav1d" && quiet ../dav1d.log env CFLAGS="${FLAGS/-O2/} $HOOKS" meson setup out "${conf[@]}" --prefix="$P" \
      --libdir=lib --buildtype=release -Ddefault_library=static -Denable_tools=false \
      -Denable_tests=false -Denable_examples=false -Db_staticpic=true &&
    quiet ../dav1d-make.log ninja -C out -j"$JOBS" install)

  say "$T: libvpx (VP9 encoder)"
  unpack libvpx-1.17.0.tar.gz vpx
  conf=()
  case $T in
    ios)    conf=(--target=arm64-darwin-gcc) ;;
    simarm) conf=(--target=arm64-darwin-gcc) ;;
    simx86) conf=(--target=x86_64-iphonesimulator-gcc --as=nasm) ;;
    linux)  conf=(--target=x86_64-linux-gcc --as=nasm) ;;
  esac
  # Its configure asks for a minimum iOS version by itself; the compiler already knows the target.
  sed -i 's/^\( *\)add_\(c\|ld\)flags .*\(iphoneos-version-min\|ios_version_min\).*/\1:/' "$B/vpx/build/make/configure.sh"
  (cd "$B/vpx" && LD=$CC quiet ../vpx.log ./configure "${conf[@]}" --prefix="$P" --disable-shared --enable-static \
      --enable-pic --disable-examples --disable-tools --disable-docs --disable-unit-tests \
      --disable-install-docs --disable-install-bins --disable-vp8 --disable-vp9-decoder \
      --enable-vp9-encoder --disable-webm-io --disable-libyuv --enable-runtime-cpu-detect \
      --extra-cflags="$FLAGS" &&
    sed -i 's/cfg = ".*"/cfg = ""/' vpx_config.c && # keeps the folders of this computer
    echo "CFLAGS += $HOOKS" >> "$(ls libs-*-gcc.mk)" &&
    quiet ../vpx-make.log sh -c "make -j$JOBS && make install")
}

# ---- FFmpeg --------------------------------------------------------------------------------------------
# The two programs are compiled with their main() renamed and without global state (the patch),
# see src/runs.c. The objects are linked by tools().
FFTOOLS='cmdutils opt_common ffmpeg ffmpeg_dec ffmpeg_demux ffmpeg_enc ffmpeg_filter ffmpeg_hw
  ffmpeg_mux ffmpeg_mux_init ffmpeg_opt ffmpeg_sched sync_queue thread_queue ffprobe'

source_with() { # archive folder patch...: the sources with our changes
  local archive=$1 folder=$2 patch; shift 2
  rm -rf "$folder"; mkdir -p "$folder"
  tar xf "$W/dl/$archive" -C "$folder" --strip-components=1 --no-same-owner
  for patch in "$@"; do
    tr -d '\r' < "$patch" | patch -s -p1 -d "$folder"
  done
}

ffmpeg() {
  say "$T: FFmpeg"
  source_with ffmpeg-9.1.tar.xz "$B/ffmpeg" "$here"/patches/ffmpeg-*.patch "$android"/patches/ffmpeg-*-lgpl.patch
  local parts os=ios args f kind missing= objects=()
  [ "$APPLE" ] || os=linux
  mapfile -t parts < <(tr -d '\r' < "$here/../ffmpeg-components.txt" |
    awk -v os=$os '{sub(/#.*/,"")} $1=="all"||$1==os {print $2}')
  "$CC" $FLAGS -c "$here/src/hooks_stub.c" -o "$B/hooks_stub.o"
  args=(
    --prefix="$P" --datadir=/usr/share/ffmpeg --arch="$ARCH" --cc="$CC" --cxx="$CXX" --ar="$AR" --ranlib="$RANLIB" --nm="$NM"
    --strip="$STRIP" --pkg-config=pkg-config --pkg-config-flags=--static
    --enable-static --disable-shared --enable-pic
    --disable-stripping # llvm-strip breaks nasm's objects for x86_64; the link strips anyway
    "${parts[@]}"
    --extra-cflags="-I$P/include -ffile-prefix-map=$B=. -ffile-prefix-map=$P=."
    --extra-ldflags="-L$P/lib"
    --extra-libs="$B/hooks_stub.o"
  )
  [ "$APPLE" ] && args+=(--enable-cross-compile --target-os=darwin)
  [ "$ARCH" = x86_64 ] && args+=(--x86asmexe=nasm)
  (cd "$B/ffmpeg" && CFLAGS= CXXFLAGS= quiet ../ffmpeg-configure.log ./configure "${args[@]}") ||
    { tail -20 "$B/ffmpeg/ffbuild/config.log" >&2; return 1; }
  # A name this version doesn't know, or one that lacks another ("WARNING: Disabled ..."), is only
  # a warning there; here it's a missing feature.
  if grep -E "did not match anything|WARNING" "$B/ffmpeg-configure.log"; then
    return 1
  fi
  for f in "${parts[@]}"; do
    case $f in --enable-*=*) ;; *) continue ;; esac
    f=${f#--enable-} kind=${f%%=*} f=${f#*=}
    grep -qx "#define CONFIG_${f^^}_${kind^^} 1" "$B/ffmpeg/config_components.h" || missing+=" $kind=$f"
  done
  [ -z "$missing" ] || { echo "FFmpeg was configured without$missing" >&2; return 1; }
  printf '%s\n' "${args[@]}" | sed "s#$TC/#\$TOOLCHAIN/#g; s#$P#\$PREFIX#g; s#$B#\$BUILD#g" > "$B/ffmpeg-args.txt"
  for f in $FFTOOLS; do objects+=("fftools/$f.o"); done
  for f in "$B"/ffmpeg/fftools/textformat/*.c; do
    f=${f##*/}; objects+=("fftools/textformat/${f%.c}.o")
  done
  # What ffmpeg -version says, without the folders of this computer.
  sed -i "s#$TC/#\$TOOLCHAIN/#g; s#$P#\$PREFIX#g; s#$B#\$BUILD#g" "$B/ffmpeg/config.h"
  (cd "$B/ffmpeg" && quiet ../ffmpeg.log make -j"$JOBS" ECFLAGS="$HOOKS" \
      libavcodec/libavcodec.a libavfilter/libavfilter.a libavformat/libavformat.a \
      libavutil/libavutil.a libswresample/libswresample.a libswscale/libswscale.a "${objects[@]}")
  # Stops when something under the GPL was compiled in, whatever configure says.
  python3 -I "$android/src/notices.py" "$B/ffmpeg" > "$B/ffmpeg-notices.txt"
}

# ---- Python ----------------------------------------------------------------------------------------------
# CPython's own iOS port, with every C module it needs inside of the library. The usual way, one
# framework per module, would give the app some fifty more things to sign, and tools that sign
# an app again (SideStore, AltStore) more to get wrong.
PYV=3.14
PY_PATCH=$here/patches/python-3.14-threads.patch
# No use in the app, or not possible there (sqlite3 only reads the cookies of desktop browsers).
PY_WITHOUT='_bz2 _lzma _zstd _sqlite3 _dbm _gdbm readline _curses _curses_panel _tkinter _uuid
  _lsprof _remote_debugging _interpreters _interpchannels _interpqueues resource syslog termios
  _posixshmem _multiprocessing nis _scproxy xxsubtype _xxtestfuzz _testbuffer
  _testinternalcapi _testcapi _testlimitedcapi _testclinic _testclinic_limited _testimportmultiple
  _testmultiphase _testsinglephase _ctypes_test xxlimited xxlimited_35'

python_configure() { # folder arguments...
  local dir=$1 m without=()
  shift
  for m in $PY_WITHOUT; do without+=("py_cv_module_$m=n/a"); done
  (cd "$dir" && quiet ../python-configure.log env MODULE_BUILDTYPE=static "${without[@]}" \
      ac_cv_file__dev_ptmx=no ac_cv_file__dev_ptc=no \
      ./configure --with-ensurepip=no --disable-test-modules --with-system-libmpdec=no "$@")
}

# The same Python for this computer: it makes the .pyc files, and it is the target linux.
host_python() {
  HOSTPY=$W/host-python/python
  [ "$HOSTPY" -nt "$PY_PATCH" ] && return
  say "Python for this computer"
  source_with Python-3.14.11.tar.xz "$W/host-python" "$PY_PATCH"
  # libffi's headers and static library, from the system or unpacked beside it
  local ffi=$W/host-dev/usr
  (
    unset CC CXX AR RANLIB NM STRIP PKG_CONFIG_LIBDIR
    export PATH=$BASE_PATH CC=clang CXX=clang++ CFLAGS=-fPIC CXXFLAGS=-fPIC LDFLAGS=
    [ -e "$ffi/include/x86_64-linux-gnu/ffi.h" ] &&
      export LIBFFI_CFLAGS="-I$ffi/include/x86_64-linux-gnu" LIBFFI_LIBS="$ffi/lib/x86_64-linux-gnu/libffi.a"
    python_configure "$W/host-python"
    cd "$W/host-python" && quiet ../host-python.log make -j"$JOBS" python
  )
}

python() { # more configure options...
  host_python
  [ "$APPLE" ] || return 0
  say "$T: Python"
  local lib py=$B/python modlibs
  for lib in openssl-3.5.10-1 libffi-3.4.7-2; do
    rm -rf "$B/$lib"; mkdir -p "$B/$lib"
    tar xf "$W/dl/$lib-$DEP.tar.gz" -C "$B/$lib" --no-same-owner
  done
  source_with Python-3.14.11.tar.xz "$py" "$PY_PATCH"
  LIBFFI_CFLAGS="-I$B/libffi-3.4.7-2/include" LIBFFI_LIBS="-L$B/libffi-3.4.7-2/lib -lffi" CPP="$CC -E" \
    IPHONEOS_DEPLOYMENT_TARGET=$MIN \
    python_configure "$py" --host="$TRIPLE" --build=x86_64-pc-linux-gnu --enable-framework \
      --with-build-python="$HOSTPY" --with-openssl="$B/openssl-3.5.10-1" --with-pkg-config=no \
      "$@" py_cv_module__posixsubprocess=n/a # Python itself never asks for it on iOS
  (cd "$py" && quiet ../python.log make -j"$JOBS" libpython$PYV.a)
  printf 'prism-libs:\n\t@echo $(MODLIBS)\n' > "$B/print.mak"
  modlibs=$(make -s -C "$py" -f Makefile -f "$B/print.mak" prism-libs)
  mkdir -p "$B/Python.framework"
  # shellcheck disable=SC2086
  (cd "$py" && "$CC" -dynamiclib -o "$B/Python.framework/Python" -Wl,-force_load,libpython$PYV.a \
    -install_name @rpath/Python.framework/Python -compatibility_version $PYV -current_version $PYV \
    -Wl,-dead_strip -Wl,-x -Wl,-S $modlibs "$RTLIB")
}

# Only for test/app.sh isim: the simulator's Python without mimalloc, which tells threads apart in a
# way that isim doesn't have (the gs register).
isim() {
  target simx86
  B=$W/build/isim
  mkdir -p "$B"
  python --without-mimalloc
  ls -l "$B/Python.framework/Python"
}

python_flags() { # the compiler flags for Python's C interface
  local py=$B/python
  [ "$APPLE" ] || py=$W/host-python
  echo "-I$py/Include -I$py/Include/internal -I$py"
}

# ---- C code of Python packages -----------------------------------------------------------------------------
# pycryptodomex (decrypts pieces of videos) and brotli. The first is no Python module: it looks
# for functions by name, so crypto_table.c is a list of them. It expects one library per module:
# two files have different functions called sub_mod.
CRYPTO='MD2 MD4 MD5 SHA1 SHA224 SHA256 SHA384 SHA512 RIPEMD160 keccak blake2b blake2s ghash_portable
  poly1305 AES ARC2 blowfish blowfish_eks CAST DES DES3 pkcs1_decode raw_ecb
  raw_cbc raw_cfb raw_ofb raw_ctr raw_ocb ARC4 Salsa20 chacha20 scrypt strxor ec_ws mont p256_table
  p384_table p521_table curve25519 curve448 ed25519 ed448 modexp'

crypto() {
  say "$T: pycryptodomex, brotli"
  local m simd=() o=$B/crypto x86=
  rm -rf "$o"; mkdir -p "$o"
  unpack pycryptodomex-3.24.2.tar.gz pycryptodomex
  unpack brotli-1.2.1.tar.gz brotli
  if [ "$ARCH" = x86_64 ]; then
    x86='AESNI ghash_clmul cpuid'
    simd=(-msse2 -maes -mpclmul -mssse3 -DUSE_SSE2 -DHAVE_X86INTRIN_H -DHAVE_WMMINTRIN_H
      -DHAVE_TMMINTRIN_H -DHAVE_CPUID_H)
  fi
  for m in $CRYPTO $x86; do
    (cd "$B/pycryptodomex/src" && "$CC" $FLAGS -w -c -DNDEBUG $HOOKS -DPy_LIMITED_API=0x03070000 -DHAVE_STDINT_H \
      -DHAVE_POSIX_MEMALIGN -DHAVE_UINT128 -DLTC_NO_ASM -DPYCRYPTO_LITTLE_ENDIAN -DSYS_BITS=64 "${simd[@]}" -I. -Ilibtom $(python_flags) \
      $(case $m in curve25519|ed25519) echo "-Dsub_mod=${m}_sub_mod" ;; esac) "$m.c" -o "$o/$m.o")
  done
  { echo '#include <stddef.h>'
    "$NM" --defined-only --extern-only --format=just-symbols "$o"/*.o | sed '/:$/d; /^$/d; s/^_//' |
      grep -v '^PyInit_' | sort -u | tee "$B/crypto-names.txt" | sed 's/.*/extern char &[];/'
    echo 'const struct { const char *name; void *at; } prism_crypto_symbols[] = {'
    sed 's/.*/  { "&", & },/' "$B/crypto-names.txt"
    echo '  { NULL, NULL } };'
  } > "$B/crypto_table.c"
  [ "$APPLE" ] || sed -i 's/^_//' "$B/crypto-names.txt"
  "$CC" $FLAGS -w -c "$B/crypto_table.c" -o "$o/crypto_table.o"
  (cd "$B/brotli" && for m in python/_brotli.c c/common/*.c c/dec/*.c c/enc/*.c; do
    "$CC" $FLAGS -w -c -DNDEBUG $HOOKS -DOS_LINUX -Ic/include $(python_flags) "$m" -o "$o/brotli-$(echo "${m%.c}" | tr / -).o" || exit 1
  done)
}

# ---- PrismTools -----------------------------------------------------------------------------------------------
tools() {
  say "$T: PrismTools"
  local o=$B/tools m ff=$B/ffmpeg f objects=() warn='-DNDEBUG -Wall -Wextra -Wno-unused-parameter'
  rm -rf "$o"; mkdir -p "$o"
  unpack quickjs-0.18.0.tar.gz quickjs
  for m in quickjs dtoa libregexp libunicode; do
    "$CC" $FLAGS -O3 -w -c -D_GNU_SOURCE -DQUICKJS_NG_BUILD -DNDEBUG -funsigned-char \
      $HOOKS "$B/quickjs/$m.c" -o "$o/qjs-$m.o" &
  done
  wait
  "$CC" $FLAGS $warn ${SANITIZE:-} -c -I"$ff" -I"$here/include" "$here/src/runs.c" -o "$o/runs.o"
  "$CC" $FLAGS $warn ${SANITIZE:-} -c -I"$B/quickjs" -I"$here/include" "$here/src/js_quickjs.c" -o "$o/js.o"
  "$CC" $FLAGS $warn ${SANITIZE:-} -c -I"$here/include" $(python_flags) "$here/src/python_host.c" -o "$o/python_host.o"
  for f in $FFTOOLS; do objects+=("$ff/fftools/$f.o"); done
  objects+=("$ff"/fftools/textformat/*.o "$o"/*.o "$B"/crypto/*.o)
  for f in avfilter avformat avcodec swscale swresample avutil; do objects+=("$ff/lib$f/lib$f.a"); done
  for f in mp3lame opus webp sharpyuv dav1d vpx; do objects+=("$P/lib/lib$f.a"); done
  if [ "$APPLE" ]; then
    printf '_%s\n' prism_tools_init prism_tool_run prism_tools_warm > "$B/exports.txt"
    mkdir -p "$B/PrismTools.framework"
    "$CC" -dynamiclib -o "$B/PrismTools.framework/PrismTools" "${objects[@]}" \
      -F"$B" -framework Python "$RTLIB" -lz -lm \
      $(sed -n 's/^EXTRALIBS-[a-z]*=//p' "$ff/ffbuild/config.mak" | grep -o '\-framework [A-Za-z]*' | sort -u) \
      -install_name @rpath/PrismTools.framework/PrismTools -compatibility_version 1 -current_version 1 \
      -Wl,-rpath,@loader_path/.. -Wl,-exported_symbols_list,"$B/exports.txt" -Wl,-dead_strip -Wl,-x -Wl,-S
  else
    # The same code as a program for this computer, see test/run.sh.
    local py=$W/host-python
    printf 'prism-libs:\n\t@echo $(MODLIBS)\n' > "$B/print.mak"
    # shellcheck disable=SC2086
    (cd "$py" && "$CC" $FLAGS $warn ${SANITIZE:-} -I"$here/include" "$here/test/toolbox.c" "${objects[@]}" \
      -rdynamic libpython$PYV.a $(make -s -f Makefile -f "$B/print.mak" prism-libs) -lz -lm -ldl -lpthread \
      -o "$B/toolbox")
  fi
}

# ---- Python's files --------------------------------------------------------------------------------------------
resources() {
  host_python
  say "Python's files, yt-dlp"
  local r=$W/resources app=$W/app-files m
  rm -rf "$r" "$app"; mkdir -p "$r" "$app"
  for m in yt_dlp yt_dlp_ejs certifi requests urllib3 idna charset_normalizer websockets; do
    "$HOSTPY" -I -m zipfile -e "$W/dl/$(sed -n "s/^\($m-[^ ]*\.whl\) .*/\1/p" "$here/sources.txt")" "$app"
  done
  tar xf "$W/dl/pycryptodomex-3.24.2.tar.gz" -C "$app" --strip-components=2 --no-same-owner pycryptodomex-3.24.2/lib/Cryptodome
  tar xf "$W/dl/brotli-1.2.1.tar.gz" -C "$app" --strip-components=2 --no-same-owner brotli-1.2.1/python/brotli.py
  "$HOSTPY" -I "$here/py/pack.py" std "$r/stdlib.zip" "$W/host-python/Lib"
  "$HOSTPY" -I "$here/py/pack.py" app "$r/app.zip" "$app" "$here/py/prism_ytdlp.py"
  cp "$app/certifi/cacert.pem" "$r/cacert.pem"
}

# ---- Frameworks for the app ---------------------------------------------------------------------------------------
plist() { # name version platform
  cat <<END
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
	<key>CFBundleDevelopmentRegion</key><string>en</string>
	<key>CFBundleExecutable</key><string>$1</string>
	<key>CFBundleIdentifier</key><string>app.prism.mobile.framework.$1</string>
	<key>CFBundleInfoDictionaryVersion</key><string>6.0</string>
	<key>CFBundleName</key><string>$1</string>
	<key>CFBundlePackageType</key><string>FMWK</string>
	<key>CFBundleShortVersionString</key><string>$2</string>
	<key>CFBundleVersion</key><string>1</string>
	<key>CFBundleSupportedPlatforms</key><array><string>$3</string></array>
	<key>MinimumOSVersion</key><string>$MIN</string>
</dict>
</plist>
END
}

package() {
  host_python
  local name version part platform variant id out
  say "Frameworks for the app"
  mkdir -p "$app/Frameworks" "$app/Resources/python"
  for name in Python PrismTools; do
    version=1.0; [ $name = Python ] && version=3.14.11
    out=$W/$name.xcframework; rm -rf "$out"; mkdir -p "$out"
    { echo '<?xml version="1.0" encoding="UTF-8"?>'
      echo '<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">'
      echo '<plist version="1.0"><dict>'
      echo '<key>CFBundlePackageType</key><string>XFWK</string>'
      echo '<key>XCFrameworkFormatVersion</key><string>1.0</string>'
      echo '<key>AvailableLibraries</key><array>'
    } > "$out/Info.plist"
    for id in ios-arm64 ios-arm64_x86_64-simulator; do
      platform=iPhoneOS variant=; part=$out/$id/$name.framework; mkdir -p "$part"
      if [ $id = ios-arm64 ]; then
        cp "$W/build/ios/$name.framework/$name" "$part/$name"
      else
        platform=iPhoneSimulator variant='<key>SupportedPlatformVariant</key><string>simulator</string>'
        "$HOSTPY" -I "$here/py/universal.py" "$part/$name" \
          "$W/build/simarm/$name.framework/$name" "$W/build/simx86/$name.framework/$name"
      fi
      plist $name $version $platform > "$part/Info.plist"
      if [ $name = PrismTools ]; then
        mkdir -p "$part/Headers" "$part/Modules"
        cp "$here/include/prism_tools.h" "$part/Headers/"
        printf 'framework module PrismTools {\n  header "prism_tools.h"\n  export *\n}\n' > "$part/Modules/module.modulemap"
      fi
      { echo "<dict><key>LibraryIdentifier</key><string>$id</string>"
        echo "<key>LibraryPath</key><string>$name.framework</string>"
        echo "<key>BinaryPath</key><string>$name.framework/$name</string>"
        echo '<key>SupportedArchitectures</key><array><string>arm64</string>'
        [ "$variant" ] && echo '<string>x86_64</string>'
        echo "</array><key>SupportedPlatform</key><string>ios</string>$variant</dict>"
      } >> "$out/Info.plist"
    done
    echo '</array></dict></plist>' >> "$out/Info.plist"
    rm -rf "${app:?}/Frameworks/$name.xcframework"
    cp -r "$out" "$app/Frameworks/"
  done
  cp "$W"/resources/* "$app/Resources/python/"
  # Made here, not kept in the repository.
  # (Resources/python goes into the app as it is; mobile/ios/.gitignore has it.)
  echo '*' > "$app/Frameworks/.gitignore"
  du -sh "$app/Frameworks"/*.xcframework/ios-arm64 "$app/Resources/python"
}

# ---- Is it what an iPhone takes? ------------------------------------------------------------------------------------
check() {
  say "$T: checks"
  [ "$APPLE" ] || { bash "$here/test/run.sh"; return; }
  local f name headers bad=0 libs lib want test=$B/link-test
  want=2; [ "$T" = ios ] || want=7
  for name in Python PrismTools; do
    f=$B/$name.framework/$name
    headers=$("$LLVM/llvm-objdump" --macho --private-headers "$f")
    grep -A4 LC_BUILD_VERSION <<< "$headers" | grep -Eq "^ *platform ($want|$( [ $want = 2 ] && echo ios || echo iossimulator))\$" ||
      { echo "error: $name is for another platform"; bad=1; }
    grep -A4 LC_BUILD_VERSION <<< "$headers" | grep -Eq "^ *minos $MIN\$" || { echo "error: $name: minimum iOS"; bad=1; }
    libs=$("$LLVM/llvm-objdump" --macho --dylibs-used "$f" | sed '1d; s/^[[:space:]]*//; s/ (.*//')
    [ "$(head -1 <<< "$libs")" = "@rpath/$name.framework/$name" ] || { echo "error: $name: install name"; bad=1; }
    for lib in $libs; do
      case $lib in
        @rpath/$name.framework/$name|@rpath/Python.framework/Python) ;;
        /System/Library/Frameworks/*|/usr/lib/*)
          [ -e "$SDK${lib%.dylib}.tbd" ] || { echo "error: $name: $lib is not in the SDK"; bad=1; } ;;
        *) echo "error: $name uses $lib"; bad=1 ;;
      esac
    done
    # Text that names this computer's folders would be somebody's private path in an app.
    if strings -a "$f" | grep -E "/mnt/c/|/home/|$W/(src|build)" | grep -v '^configuration: \|--prefix=' | head -3 | grep .; then
      echo "error: $name has paths of this computer"; bad=1
    fi
    echo "$name: $(stat -c %s "$f") bytes, uses: $(echo $libs)"
  done
  if strings -a "$B/PrismTools.framework/PrismTools" | grep -E 'license: GPL|version 3 or later|nonfree'; then
    echo "error: FFmpeg isn't under the LGPL 2.1"; bad=1
  fi
  "$LLVM/llvm-nm" --undefined-only --format=just-symbols "$B/PrismTools.framework/PrismTools" |
    grep -xE '_(fork|vfork|execv?p?e?|posix_spawnp?|system|popen|exit|_exit|abort|signal|sigaction|kill|raise)' |
    sed 's/^/note: PrismTools uses /' || true
  mkdir -p "$test"
  cat > "$test/main.c" <<'END'
#include <PrismTools/prism_tools.h>
static void out(void *c, int s, const char *b, size_t n) { (void)c, (void)s, (void)b, (void)n; }
int main(void) {
  const char *args[] = { "-version" };
  prism_tools_warm();
  return prism_tools_init("", "") + prism_tool_run("ffmpeg", 1, args, out, 0, 0);
}
END
  mkdir -p "$test/PrismTools.framework/Headers"
  cp "$B/PrismTools.framework/PrismTools" "$test/PrismTools.framework/"
  cp "$here/include/prism_tools.h" "$test/PrismTools.framework/Headers/"
  "$CC" $FLAGS -F"$test" -F"$B" "$test/main.c" -framework PrismTools "$RTLIB" -Wl,-rpath,@executable_path/Frameworks \
    -Wl,-fatal_warnings -o "$test/test" && echo "a program links against it" || bad=1
  return $bad
}

# ---- What it is made of ------------------------------------------------------------------------------------------------
# Without the folders of this computer.
tidy() { sed "s|-ffile-prefix-map=[^ ']*||g; s|$here|ios-tools|g; s|$W/||g; s|  *| |g" | fold -s -w 98; }

info() {
  say "BUILD-INFO.txt"
  local name sum url licence t
  {
    cat <<END
Prism for iPhone and iPad: the tools for videos
================================================

Made by mobile/tools/ios/build.sh, which can make them again from the sources below. Nothing here
is edited by hand. The changes to FFmpeg are in patches/ffmpeg-9.1-inprocess.patch (its programs as
functions, no giant pictures) and ../android/patches/ffmpeg-2-lgpl.patch (without the parts under
the GPL). The change to Python is in patches/python-3.14-threads.patch: a thread that works for long
in C code lets the others go on, and can be stopped.

  Frameworks/PrismTools.xcframework  FFmpeg with its programs ffmpeg and ffprobe as functions, LAME,
                                     Opus, WebP, libvpx, dav1d, quickjs-ng, the C code of
                                     pycryptodomex and Brotli, and Prism's own code from src/
  Frameworks/Python.xcframework      CPython with OpenSSL and libffi
  Resources/python                   Python's standard library, yt-dlp and its packages (.pyc)

For iOS $MIN and newer: iPhone and iPad (arm64), simulator (arm64 and x86_64).
Compiler: $("$LLVM/clang" --version | head -1)
SDK: iOS $(sed -n 's/.*"Version":"\([0-9.]*\)".*/\1/p' "$SDKROOTS/Platforms/iPhoneOS.platform/Developer/SDKs/iPhoneOS.sdk/SDKSettings.json")

Licences
--------
FFmpeg and LAME are LGPL: they are configured without --enable-gpl, --enable-nonfree and
--enable-version3, and live in a library of their own (PrismTools.framework) that anybody can
build again with build.sh and put into the app in place of this one. Nothing in here is under the
GPL. yt-dlp's optional package mutagen is GPL and is left out on purpose.

Sources (SHA-256 in sources.txt)
--------------------------------
END
    while read -r name sum url licence; do
      case $name in ''|'#'*) continue ;; esac
      printf '%-46s %s\n%-46s %s\n' "$name" "$licence" '' "$url"
    done < "$here/sources.txt"
    printf '\nPython modules left out\n-----------------------\n%s\n' "$(echo $PY_WITHOUT _posixsubprocess | fold -s -w 98)"
    printf '\nCompiler flags for everything\n-----------------------------\n'
    printf '%s\n' '-O2 -fPIC -fstack-protector-strong (LAME and Opus -O3; dav1d as meson sets it for a release)' \
      "The libraries' own files also get: $HOOKS" | tidy
    printf '\nLibraries, as configured for ios (the simulators differ only in the target)\n%s\n' \
      "---------------------------------------------------------------------------"
    for name in lame opus webp python; do
      printf '%s: %s\n' "$name" "$(sed -n 's/^  \$ //p' "$W/build/ios/$name/config.log" | head -1)"
    done | tidy
    printf 'libvpx: %s\n' "$(sed -n '1s/^# //p' "$W/build/ios/vpx/config.log")" | tidy
    printf 'dav1d: %s\n' "meson setup --buildtype=release -Ddefault_library=static -Denable_tools=false -Denable_tests=false -Denable_examples=false -Db_staticpic=true" | tidy
    printf '%s\n' "OpenSSL and libffi: static libraries made for iOS by BeeWare, the maintainers of CPython's iOS support" | tidy
    printf '\nThe codecs, containers and filters of FFmpeg: ../ffmpeg-components.txt ("all" and "ios")\n'
    for t in ios simarm simx86; do
      printf '\nFFmpeg for %s\n------------------\n' "$t"
      grep -v '^--enable-\(encoder\|decoder\|demuxer\|muxer\|parser\|bsf\|filter\)=' "$W/build/$t/ffmpeg-args.txt" | tr '\n' ' ' | tidy; echo
    done
  } | sed 's/ *$//' > "$here/BUILD-INFO.txt"
  if grep -nE "$W|/mnt/|/home/|/Users/" "$here/BUILD-INFO.txt"; then
    echo "BUILD-INFO.txt has paths of this computer" >&2; return 1
  fi
  licences
}

# The texts for the app's page about licences, in licences/, under the names Android's have.
text() { # name file...
  local name=$1 f line=; shift
  for f in "$@"; do
    [ -r "$f" ] || { echo "no licence of $name: $f" >&2; return 1; }
    [ -z "$line" ] || printf '\n%s\n\n' "$line"
    line=----------------------------------------------------------------
    tr -d '\r' < "$f"
  done > "$here/licences/$name.txt"
}

licences() {
  local b=$W/build/ios d=$W/app-files t=$W/licences
  rm -rf "$here/licences" "$t"; mkdir -p "$here/licences" "$t"
  # Stops when one of the builds has something under the GPL in it.
  python3 -I "$android/src/notices.py" "$W"/build/{ios,simarm,simx86}/ffmpeg > "$t/ffmpeg"
  # With the licence of Unicode's data, from which its tables are made.
  sed -n '/^UNICODE LICENSE/,/^\*\//p' "$b/quickjs/libunicode-table.h" | sed '$d' > "$t/unicode"
  { echo 'HACL*'; sed '/^ \*\//q' "$b/python/Modules/_hacl/Hacl_Hash_SHA2.c"; } > "$t/hacl"
  # The licences of the two parsers inside of it stand at the start of the script.
  sed '/^ \*\//q' "$d/yt_dlp_ejs/yt/solver/lib.min.js" > "$t/ejs"
  text ffmpeg "$b/ffmpeg/COPYING.LGPLv2.1" "$t/ffmpeg"
  text lame "$b/lame/COPYING"
  text dav1d "$b/dav1d/COPYING"
  text libvpx "$b/vpx/LICENSE" "$b/vpx/PATENTS"
  text opus "$b/opus/COPYING"
  text libwebp "$b/webp/COPYING" "$b/webp/PATENTS"
  text quickjs-ng "$b/quickjs/LICENSE" "$t/unicode"
  # The second one has OpenSSL, libffi, Expat, mpdecimal and Unicode.
  text python "$b/python/LICENSE" "$b/python/Doc/license.rst" "$t/hacl"
  text yt-dlp "$d"/yt_dlp-*.dist-info/licenses/LICENSE
  text yt-dlp-ejs "$d"/yt_dlp_ejs-*.dist-info/licenses/LICENSE "$t/ejs"
  text certifi "$d"/certifi-*.dist-info/licenses/LICENSE
  text requests "$d"/requests-*.dist-info/licenses/{LICENSE,NOTICE}
  text urllib3 "$d"/urllib3-*.dist-info/licenses/LICENSE.txt
  text idna "$d"/idna-*.dist-info/licenses/LICENSE.md
  text charset-normalizer "$d"/charset_normalizer-*.dist-info/licenses/LICENSE
  text websockets "$d"/websockets-*.dist-info/licenses/LICENSE
  text pycryptodomex "$b/pycryptodomex/LICENSE.rst"
  text brotli "$b/brotli/LICENSE"
}

# In a function, and with exit on the line that calls it: Bash has read it all before it starts, so
# the file can be changed meanwhile.
main() {
  local part t parts=("$@")
  [ ${#parts[@]} -gt 0 ] || parts=(fetch sdk codecs ffmpeg python crypto tools resources package info check)
  for part in "${parts[@]}"; do
    case $part in
      fetch|sdk|resources|package|info|isim) $part ;;
      codecs|ffmpeg|python|crypto|tools|check) for t in $TARGETS; do target "$t"; $part; done ;;
      *) echo "unknown part $part" >&2; exit 1 ;;
    esac
  done
}

main "$@"; exit

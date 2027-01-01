#!/usr/bin/env bash
# Builds everything the Android app needs for videos and puts it into the app's jniLibs:
#   libffmpeg.so libffprobe.so  FFmpeg's programs (LGPL configuration) + libav*.so, libsw*.so
#   libytdlp.so                 Python with yt-dlp + libpython3.14.so, libpy*.so, OpenSSL
#   libqjs.so                   QuickJS, which runs YouTube's scripts for yt-dlp
# Programs are called lib*.so because Android lets an app start only files of its library folder,
# and unpacks only files with such names into it.
#
# Usage, in Linux (WSL PrismBuild):  build.sh [codecs|ffmpeg|qjs|python|info|check]…   (default: all)
# Needs the NDK r29, make, cmake, ninja, meson, nasm, pkg-config and a C compiler for the host's
# Python. Sources come from sources.txt, checked by SHA-256. The same sources give the same files.
set -euo pipefail

here=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
repo=$(cd "$here/../../.." && pwd)
W=${PRISM_TOOLS_WORK:-/root/android-tools}
OUT=${PRISM_TOOLS_OUT:-$repo/mobile/android/app/src/main/jniLibs}
JOBS=${JOBS:-8}
API=29
PY=3.14
ABIS=${ABIS:-arm64-v8a x86_64}

NDK=${NDK:-/opt/ndk}
[ -d "$NDK/toolchains" ] || NDK=$(ls -d "$NDK"/android-ndk-* 2>/dev/null | head -1)
[ -d "$NDK/toolchains" ] || { echo "no NDK (set NDK=…)" >&2; exit 1; }
BIN=$NDK/toolchains/llvm/prebuilt/linux-x86_64/bin
export SOURCE_DATE_EPOCH=1767225600 LC_ALL=C TZ=UTC

dl=$W/dl
say() { printf '\n== %s\n' "$*"; }

# The source `archive` freshly unpacked into the ABI's build folder.
unpack() { # archive folder
  rm -rf "${B:?}/${2:?}"
  mkdir -p "$B/$2"
  tar xf "$dl/$1" -C "$B/$2" --strip-components=1
}

# Applies patches/<source>-*.patch.
patched() { # source folder
  local p
  for p in "$here/patches/$1"-*.patch; do
    [ -e "$p" ] || continue
    tr -d '\r' < "$p" | patch -s -p1 -d "$B/$2"
  done
}

abi() { # arm64-v8a | x86_64: the toolchain's variables
  ABI=$1
  case $ABI in
    arm64-v8a) ARCH=aarch64 ;;
    x86_64) ARCH=x86_64 ;;
    *) echo "unknown ABI $ABI" >&2; exit 1 ;;
  esac
  TRIPLE=$ARCH-linux-android
  B=$W/build/$ABI
  P=$W/prefix/$ABI
  L=$W/out/$ABI
  mkdir -p "$B" "$P" "$L"
  export CC=$BIN/$TRIPLE$API-clang CXX=$BIN/$TRIPLE$API-clang++
  export AR=$BIN/llvm-ar RANLIB=$BIN/llvm-ranlib NM=$BIN/llvm-nm STRIP=$BIN/llvm-strip LD=$CC
  export CFLAGS="-O2 -fPIC -fstack-protector-strong -ffile-prefix-map=$B=. -ffile-prefix-map=$P=."
  export CXXFLAGS=$CFLAGS
  export LDFLAGS="-Wl,-z,max-page-size=16384 -Wl,--build-id=none"
  export PKG_CONFIG_LIBDIR=$P/lib/pkgconfig PKG_CONFIG_PATH=
  # For sed: this computer's folders, which FFmpeg and libvpx would keep in the libraries with their
  # configuration. Without them the files are the same wherever they are built.
  SHORT="s#$NDK#\$NDK#g; s#$P#\$PREFIX#g; s#$B#\$BUILD#g"
}

# For tools of this computer: none of the variables above.
host() {
  env -u CC -u CXX -u AR -u RANLIB -u NM -u STRIP -u LD -u CFLAGS -u CXXFLAGS -u LDFLAGS "$@"
}

put() { # file name-in-the-app
  "$STRIP" --strip-unneeded -o "$L/$2" "$1"
}

# Gives the app the finished files at the end: a build that stops half way changes nothing there,
# and each file appears at once, so none can be cut off.
publish() {
  local f new to=$OUT/$ABI
  mkdir -p "$to"
  for f in "$L"/*.so; do
    new=$to/$(basename "$f")
    cmp -s "$f" "$new" || { cp "$f" "$new.part" && mv -f "$new.part" "$new"; }
  done
  # What isn't made any more, once every part was built.
  for f in ffmpeg ytdlp qjs; do [ -e "$L/lib$f.so" ] || return 0; done
  for f in "$to"/*.so; do
    [ -e "$L/$(basename "$f")" ] || rm "$f"
  done
}

# --- Libraries for FFmpeg, static -----------------------------------------------------------------
codecs() {
  say "$ABI: LAME"
  unpack lame-3.100.tar.gz lame
  # The decoder inside LAME (mpglib) is left out: ffmpeg has its own.
  (cd "$B/lame" && ./configure -q --host=$TRIPLE --prefix="$P" --disable-shared --enable-static \
    --disable-frontend --disable-decoder --disable-gtktest --disable-dependency-tracking \
    && make -s -j"$JOBS" && make -s install)

  say "$ABI: Opus"
  unpack opus-1.6.1.tar.gz opus
  (cd "$B/opus" && ./configure -q --host=$TRIPLE --prefix="$P" --disable-shared --enable-static \
    --disable-doc --disable-extra-programs --disable-dependency-tracking --with-pic \
    && make -s -j"$JOBS" && make -s install)

  say "$ABI: WebP"
  unpack libwebp-1.6.0.tar.gz webp
  (cd "$B/webp" && ./configure -q --host=$TRIPLE --prefix="$P" --disable-shared --enable-static \
    --disable-gl --disable-sdl --disable-png --disable-jpeg --disable-tiff --disable-gif \
    --disable-wic --disable-dependency-tracking --with-pic \
    && make -s -j"$JOBS" && make -s install)

  say "$ABI: dav1d"
  unpack dav1d-1.5.5.tar.xz dav1d
  cat > "$B/cross.txt" <<EOF
[binaries]
c = '$CC'
cpp = '$CXX'
ar = '$AR'
strip = '$STRIP'
nm = '$NM'
[built-in options]
c_args = ['-ffile-prefix-map=$B=.']
c_link_args = ['-Wl,-z,max-page-size=16384']
[host_machine]
system = 'android'
cpu_family = '$ARCH'
cpu = '$ARCH'
endian = 'little'
EOF
  (cd "$B/dav1d" && host meson setup out --cross-file "$B/cross.txt" --prefix="$P" --libdir=lib \
      --buildtype=release -Ddefault_library=static -Denable_tools=false -Denable_tests=false \
      -Denable_examples=false -Db_staticpic=true >"$B/dav1d.log" \
    && host ninja -C out -j"$JOBS" install >>"$B/dav1d.log")

  say "$ABI: libvpx (VP9 encoder)"
  unpack libvpx-1.17.0.tar.gz vpx
  local target=arm64-android-gcc as=()
  [ "$ARCH" = x86_64 ] && target=x86_64-android-gcc && as=(--as=nasm)
  (cd "$B/vpx" && ./configure --target=$target --prefix="$P" "${as[@]}" \
      --disable-shared --enable-static --enable-pic --disable-examples --disable-tools \
      --disable-docs --disable-unit-tests --disable-install-docs --disable-install-bins \
      --disable-vp8 --disable-vp9-decoder --enable-vp9-encoder --disable-webm-io --disable-libyuv \
      --enable-runtime-cpu-detect --extra-cflags="$CFLAGS" >"$B/vpx.log" \
    && sed -i "$SHORT" vpx_config.c \
    && make -s -j"$JOBS" >>"$B/vpx.log" && make -s install >>"$B/vpx.log")
}

# --- FFmpeg -----------------------------------------------------------------------------------------
ffmpeg() {
  say "$ABI: FFmpeg"
  unpack ffmpeg-9.1.tar.xz ffmpeg
  patched ffmpeg ffmpeg
  local f kind parts missing= asm=()
  mapfile -t parts < <(tr -d '\r' < "$here/../ffmpeg-components.txt" |
    awk -v os=android '{sub(/#.*/,"")} $1=="all"||$1==os {print $2}')
  [ "$ARCH" = x86_64 ] && asm=(--x86asmexe=nasm)
  local args=(
    --prefix=/ --target-os=android --arch=$ARCH --enable-cross-compile
    --cc="$CC" --cxx="$CXX" --ar="$AR" --ranlib="$RANLIB" --nm="$NM" --strip="$STRIP"
    --pkg-config=pkg-config --pkg-config-flags=--static
    # libav*.so are shared by both programs (and can be exchanged, as the LGPL asks).
    --enable-shared --disable-static --enable-pic
    "${parts[@]}"
    --enable-encoder=hevc_mediacodec
    "${asm[@]}"
    --extra-cflags="-I$P/include -ffile-prefix-map=$B=. -ffile-prefix-map=$P=."
    --extra-ldflags="-L$P/lib $LDFLAGS"
    # Looks for libav*.so next to itself. (In a file: make, the shell and configure would each
    # take a piece of "$ORIGIN".)
    --extra-ldexeflags="@$B/ffmpeg-origin.txt"
  )
  echo '-Wl,-rpath,$ORIGIN' > "$B/ffmpeg-origin.txt"
  if ! (cd "$B/ffmpeg" && host ./configure "${args[@]}" >"$B/ffmpeg-configure.log" 2>&1); then
    tail -20 "$B/ffmpeg-configure.log" "$B/ffmpeg/ffbuild/config.log" >&2
    return 1
  fi
  # A name this version doesn't know, or one that lacks another ("WARNING: Disabled ..."), is only
  # a warning there; here it's a missing feature.
  if grep -E "did not match anything|WARNING" "$B/ffmpeg-configure.log"; then
    return 1
  fi
  for f in "${args[@]}"; do
    case $f in --enable-*=*) ;; *) continue ;; esac
    f=${f#--enable-} kind=${f%%=*} f=${f#*=}
    grep -qx "#define CONFIG_${f^^}_${kind^^} 1" "$B/ffmpeg/config_components.h" || missing+=" $kind=$f"
  done
  [ -z "$missing" ] || { echo "FFmpeg was configured without$missing" >&2; return 1; }
  printf '%s\n' "${args[@]}" | sed "$SHORT" > "$B/ffmpeg-args.txt"
  sed -i "/^#define FFMPEG_CONFIGURATION /{$SHORT}" "$B/ffmpeg/config.h"
  (cd "$B/ffmpeg" && host make -s -j"$JOBS" >"$B/ffmpeg.log" 2>&1) || { tail -30 "$B/ffmpeg.log" >&2; return 1; }
  # Stops when something under the GPL was compiled in, whatever configure says.
  host python3 -I "$here/src/notices.py" "$B/ffmpeg" >"$B/ffmpeg-notices.txt"
  for f in avcodec avfilter avformat avutil swresample swscale; do
    put "$B/ffmpeg/lib$f/lib$f.so" "lib$f.so"
  done
  put "$B/ffmpeg/ffmpeg" libffmpeg.so
  put "$B/ffmpeg/ffprobe" libffprobe.so
}

# --- QuickJS ----------------------------------------------------------------------------------------
qjs() {
  say "$ABI: QuickJS"
  unpack quickjs-0.18.0.tar.gz qjs
  patched quickjs qjs
  (cd "$B/qjs" && $CC $CFLAGS -O3 -flto -D_GNU_SOURCE -DQUICKJS_NG_BUILD -DNDEBUG -funsigned-char \
    -w $LDFLAGS -pie -o qjs \
    qjs.c quickjs.c quickjs-libc.c dtoa.c libregexp.c libunicode.c gen/repl.c gen/standalone.c -lm -ldl)
  put "$B/qjs/qjs" libqjs.so
}

# --- Python and yt-dlp -------------------------------------------------------------------------------
# A Python of the same version for this computer: it makes the .pyc files.
host_python() {
  HOST_PY=$W/host-python/python
  [ -x "$HOST_PY" ] && return
  say "Python for this computer"
  mkdir -p "$W/host-python"
  tar xf "$dl/Python-3.14.11.tar.xz" -C "$W/host-python" --strip-components=1
  (cd "$W/host-python" && host sh -c "./configure -q >make.log 2>&1 && make -s -j$JOBS >>make.log 2>&1") ||
    { tail -20 "$W/host-python/make.log" >&2; return 1; }
}

carry() { # zip name: the ZIP inside of a library
  "$CC" -shared -nostdlib $LDFLAGS -Wl,-soname,"$2" -DPRISM_FILE="\"$1\"" "$here/src/carry.S" -o "$L/$2"
}

python() {
  host_python
  say "$ABI: Python"
  unpack python-3.14.11-$TRIPLE.tar.gz python
  local py=$B/python/prefix/lib inc=$B/python/prefix/include/python$PY app=$B/app w m
  rm -f "${L:?}"/libpy*.so
  put "$py/libpython$PY.so" libpython$PY.so
  put "$py/libssl_python.so" libssl_python.so
  put "$py/libcrypto_python.so" libcrypto_python.so
  # Its C modules: `_ssl` is libpy-_ssl.so (see src/prism_ytdlp.py).
  for m in "$py/python$PY/lib-dynload"/*.so; do
    w=$(basename "$m"); w=${w%%.*}
    case $w in
      _test*|_xxtest*|xx*|_ctypes_test) continue ;; # Python's own tests
      _curses*|_sqlite3|_dbm|readline|_lsprof|_remote_debugging|_interp*|syslog|resource|_zstd) continue ;; # no use
    esac
    put "$m" "libpy-$w.so"
  done

  say "$ABI: yt-dlp and its packages"
  rm -rf "${B:?}/app"
  mkdir -p "$app"
  for w in yt_dlp-2026.12.12 yt_dlp_ejs-0.9.0 certifi-2026.11.20 requests-2.34.2 urllib3-2.8.0 \
           idna-3.21 charset_normalizer-3.5.3 websockets-17.4; do
    "$HOST_PY" -I -m zipfile -e "$dl/$w-py3-none-any.whl" "$app"
  done
  unpack pycryptodomex-3.24.2.tar.gz pcd
  unpack brotli-1.2.1.tar.gz brotli
  cp -r "$B/pcd/lib/Cryptodome" "$app/"
  cp "$here/src/cryptodome_files.py" "$app/Cryptodome/Util/_file_system.py"
  cp "$B/brotli/python/brotli.py" "$app/"
  # pycryptodomex's C code is loaded by name, it only needs one Python header: one library has all.
  local simd=() x86=()
  if [ "$ARCH" = x86_64 ]; then
    x86=(AESNI ghash_clmul)
    simd=(-maes -mpclmul -mssse3 -DHAVE_WMMINTRIN_H -DHAVE_TMMINTRIN_H -DHAVE_X86INTRIN_H -DUSE_SSE2 -DHAVE_CPUID_H)
  fi
  mkdir "$B/pcd/o"
  for m in MD2 MD4 MD5 SHA1 SHA224 SHA256 SHA384 SHA512 RIPEMD160 keccak blake2b blake2s \
      ghash_portable poly1305 AES "${x86[@]}" ARC2 blowfish blowfish_eks CAST DES DES3 cpuid \
      pkcs1_decode raw_ecb raw_cbc raw_cfb raw_ofb raw_ctr raw_ocb ARC4 Salsa20 chacha20 scrypt \
      strxor ec_ws mont p256_table p384_table p521_table curve25519 curve448 ed25519 ed448 modexp; do
    (cd "$B/pcd/src" && "$CC" $CFLAGS -c -w -DPy_LIMITED_API=0x03070000 -DHAVE_STDINT_H -DHAVE_POSIX_MEMALIGN \
      -DHAVE_UINT128 -DSYS_BITS=64 -DPYCRYPTO_LITTLE_ENDIAN -DLTC_NO_ASM "-Dsub_mod=sub_mod_$m" "${simd[@]}" -I. -Ilibtom -I"$inc" "$m.c" -o "../o/$m.o")
  done
  "$CC" -shared $LDFLAGS -Wl,-soname,libpycrypto.so -Wl,--no-undefined -o "$B/pcd/libpycrypto.so" \
    "$B/pcd/o"/*.o -L"$py" -lpython$PY -lm
  put "$B/pcd/libpycrypto.so" libpycrypto.so
  (cd "$B/brotli" && "$CC" $CFLAGS -shared $LDFLAGS -Wl,-soname,libpy-_brotli.so -w -DOS_LINUX \
    -Ic/include -I"$inc" python/_brotli.c c/common/*.c c/dec/*.c c/enc/*.c \
    -L"$py" -lpython$PY -lm -o libpy-_brotli.so)
  put "$B/brotli/libpy-_brotli.so" libpy-_brotli.so

  say "$ABI: the ZIPs of compiled modules"
  PYTHONHASHSEED=0 "$HOST_PY" "$here/src/pack.py" std "$B/std.zip" "$py/python$PY" --own "$here/src/prism_ytdlp.py"
  PYTHONHASHSEED=0 "$HOST_PY" "$here/src/pack.py" app "$B/app.zip" "$app"
  carry "$B/std.zip" libpystd.so
  carry "$B/app.zip" libpyapp.so

  "$CC" $CFLAGS -I"$inc" "$here/src/ytdlp.c" -pie $LDFLAGS '-Wl,-rpath,$ORIGIN' -Wl,--no-as-needed \
    -L"$py" -lpython$PY -lssl_python -lcrypto_python -o "$B/ytdlp"
  put "$B/ytdlp" libytdlp.so
  # The same Python for test/python.sh: runs a script instead of yt-dlp.
  local run='import sys, prism_ytdlp; sys.meta_path.append(prism_ytdlp.Extensions); sys.argv.pop(0);'
  run+=' exec(compile(open(sys.argv[0]).read(), sys.argv[0], \\"exec\\"))'
  sed "s/import prism_ytdlp; prism_ytdlp.main()/$run/" \
    "$here/src/ytdlp.c" > "$B/pytest.c"
  "$CC" $CFLAGS -I"$inc" "$B/pytest.c" -pie $LDFLAGS '-Wl,-rpath,$ORIGIN' -Wl,--no-as-needed \
    -L"$py" -lpython$PY -lssl_python -lcrypto_python -o "$B/pytest"
}

# --- All ---------------------------------------------------------------------------------------------
# In a function, with the exit in the line that calls it: Bash has read it all before it starts, so
# the file can be changed meanwhile.
main() {
  local part a parts=("$@")
  [ ${#parts[@]} -gt 0 ] || parts=(codecs ffmpeg qjs python info check)
  bash "$here/fetch.sh" "$dl" >/dev/null
  for part in "${parts[@]}"; do
    case $part in
      codecs|ffmpeg|qjs|python) for a in $ABIS; do abi "$a"; $part; done ;;
      info|check) ;;
      *) echo "unknown part $part" >&2; exit 1 ;;
    esac
  done
  for a in $ABIS; do abi "$a"; publish; done
  for part in "${parts[@]}"; do
    case $part in
      info) NDK=$NDK bash "$here/info.sh" "$W" "$OUT" ;;
      check) bash "$here/check.sh" "$OUT" "$BIN" "$W" ;;
    esac
  done
}

main "$@"; exit

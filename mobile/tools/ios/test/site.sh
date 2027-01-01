# For run.sh and app.sh: starts test/site.py for the suite of yt-dlp. It ends with the script.
site() { # work-folder folder-with-the-files
  local t=$1 f=$2
  printf '%s\n' '#EXTM3U' '#EXT-X-TARGETDURATION:6' '#EXTINF:6,' part.ts '#EXTINF:6,' part.ts '#EXT-X-ENDLIST' > "$f/list.m3u8"
  # The same piece, encrypted. The key is in the file "secret".
  printf 0123456789abcdef > "$f/secret"
  openssl enc -aes-128-cbc -in "$f/part.ts" -out "$f/part.enc" -iv 000102030405060708090a0b0c0d0e0f \
    -K "$(od -An -tx1 "$f/secret" | tr -d ' \n')"
  { printf '%s\n' '#EXTM3U' '#EXT-X-TARGETDURATION:6'
    printf '%s\n' '#EXT-X-KEY:METHOD=AES-128,URI="secret",IV=0x000102030405060708090a0b0c0d0e0f'
    printf '%s\n' '#EXTINF:6,' part.enc '#EXTINF:6,' part.enc '#EXT-X-ENDLIST'
  } > "$f/secret.m3u8"
  rm -f "$t/open" "$t/address"; mkfifo "$t/open"
  openssl req -x509 -newkey rsa:2048 -nodes -days 2 -subj /CN=127.0.0.1 -keyout "$t/key" -out "$t/crt" 2> /dev/null
  cat "$t/key" "$t/crt" > "$t/pem"
  "${PYTHON:-python3}" -I "$(dirname "${BASH_SOURCE[0]}")/site.py" "$f" "$t/pem" < "$t/open" > "$t/address" &
  exec 3> "$t/open"
  until [ -s "$t/address" ]; do sleep 0.1; done
  read -r PRISM_TEST_SITE PRISM_TEST_TLS < "$t/address"
  export PRISM_TEST_SITE PRISM_TEST_TLS
}

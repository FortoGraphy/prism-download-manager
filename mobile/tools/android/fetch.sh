#!/usr/bin/env bash
# Downloads every source of sources.txt into $1 and checks its SHA-256. Files already there are
# only checked. A source without a pinned checksum stops the build.
set -euo pipefail
here=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
dl=${1:?folder}
mkdir -p "$dl"

sum_of() { sha256sum "$1" 2>/dev/null | cut -d' ' -f1; }

get() { # name sha url
  local out="$dl/$1" file="$dl/$1" sum
  if [ ! -s "$out" ]; then
    # A run that was stopped goes on where it was.
    file=$out.part
    [ "$(sum_of "$file")" = "$2" ] || curl -4 -fL --retry 20 --retry-all-errors --retry-delay 3 --connect-timeout 20 \
      --speed-limit 500 --speed-time 60 -sS -C - -o "$file" "$3"
  fi
  sum=$(sum_of "$file")
  if [ "$sum" != "$2" ]; then
    # Not kept: the next run would go on with the same bad file.
    rm -f "$file"
    echo "WRONG CHECKSUM $1: $sum, expected $2" >&2
    return 1
  fi
  [ "$file" = "$out" ] || mv "$file" "$out"
  echo "ok $1"
}

pids=()
while read -r name sha url _; do
  case $name in ''|'#'*) continue ;; esac
  get "$name" "$sha" "$url" & pids+=($!)
done < <(tr -d '\r' < "$here/sources.txt")
bad=0
for p in "${pids[@]}"; do wait "$p" || bad=1; done
exit $bad

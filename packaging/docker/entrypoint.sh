#!/bin/sh
# Prism's container starts as root only to hand /config and /downloads to the user it runs as
# (PUID/PGID, 1000 by default: folders Docker creates for a bind mount belong to root), then
# runs Prism as that user. Started as another user already (`--user`), it just runs Prism.
set -e
if [ "$(id -u)" = 0 ]; then
  uid="${PUID:-1000}"
  gid="${PGID:-1000}"
  for dir in "${PRISM_DATA_DIR:-/config}" "${PRISM_DOWNLOAD_DIR:-/downloads}"; do
    mkdir -p "$dir"
    chown "$uid:$gid" "$dir" || echo "prism: could not give $dir to $uid:$gid" >&2
  done
  exec setpriv --reuid="$uid" --regid="$gid" --clear-groups /app/prism-server "$@"
fi
exec /app/prism-server "$@"

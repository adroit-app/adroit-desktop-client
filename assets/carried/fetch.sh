#!/usr/bin/env bash
# Build the programs PINS names, Adroit Server and the Adroit CLI, at the
# revisions it pins, and print the folder holding them, which the app carries
# as its bin/. Kept under the target folder by the revisions, so a second run
# builds nothing.
#
#   assets/carried/fetch.sh
set -euo pipefail

here=$(cd "$(dirname "$0")" && pwd)
root=$(cd "$here/../.." && pwd)
pins=$(grep -v '^#' "$here/PINS")
key=$( (sha256sum 2>/dev/null || shasum -a 256) <<<"$pins")
cache="${CARGO_TARGET_DIR:-$root/target}/carried/${key:0:16}"

while read -r program package repository revision; do
  [ -n "$program" ] || continue
  if [ ! -x "$cache/bin/$program" ]; then
    # Each is built as its own repository builds it: from its lock file.
    cargo install --quiet --locked --force --root "$cache" \
      --git "$repository" --rev "$revision" --bin "$program" "$package" >&2
  fi
done <<<"$pins"
echo "$cache/bin"

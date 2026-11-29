#!/usr/bin/env bash
# Put the Adroit.app bundle.sh assembled into the disk image a GitHub Release
# carries, beside a link to /Applications:
#
#   dmg.sh <version> <dist>
#
# The release runs this with the tag's version; CI runs it with a
# placeholder, so a release is never its first run.
set -euo pipefail
version=$1
dist=$2
root=$(cd "$(dirname "$0")/../.." && pwd)
target="${CARGO_TARGET_DIR:-$root/target}"
app="$target/macos/Adroit.app"

# A build made in the Nix development shell may refer into /nix/store, which
# no machine without that store has; it must not be what a release ships.
for program in "$app/Contents/MacOS/adroit-desktop" "$app/Contents/Resources/bin"/*; do
  linked=$(otool -L "$program")
  if grep -q /nix/store <<<"$linked"; then
    echo "error: $program refers into /nix/store; build it without the Nix shell" >&2
    echo "$linked" >&2
    exit 1
  fi
done

case "$(uname -m)" in
arm64 | aarch64) arch=aarch64 ;;
*) arch=$(uname -m) ;;
esac

stage=$(mktemp -d)
trap 'rm -rf "$stage"' EXIT
mkdir -p "$stage/Adroit" "$dist"
# ditto keeps the signatures and the symbolic links Neovim's folders hold.
ditto "$app" "$stage/Adroit/Adroit.app"
ln -s /Applications "$stage/Adroit/Applications"
hdiutil create -quiet -volname Adroit -srcfolder "$stage/Adroit" -ov \
  -format UDZO "$dist/Adroit_${version}_${arch}.dmg"
echo "$dist/Adroit_${version}_${arch}.dmg"

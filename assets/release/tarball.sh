#!/usr/bin/env bash
# Put the release build into the tarball a GitHub Release carries for Linux,
# in <dist>:
#
#   tarball.sh <version> <dist>
#
# The tarball unpacks into one folder named as it is, holding adroit-desktop,
# the Neovim assets/neovim pins in neovim/, the Adroit Server and Adroit CLI
# assets/carried pins in bin/, and the licences every copy carries. The
# release runs this with the tag's version; CI runs it with a placeholder, so
# a release is never its first run.
set -euo pipefail
version=$1
dist=$2
root=$(cd "$(dirname "$0")/../.." && pwd)
target="${CARGO_TARGET_DIR:-$root/target}"

case "$(uname -s)" in
Linux) system=linux ;;
*) echo "no release tarball for $(uname -s)" >&2 && exit 1 ;;
esac
case "$(uname -m)" in
arm64 | aarch64) arch=aarch64 ;;
*) arch=$(uname -m) ;;
esac

carried=$("$root/assets/carried/fetch.sh")
neovim=$("$root/assets/neovim/fetch.sh")
for program in "$target/release/adroit-desktop" "$carried"/*; do
  if readelf -l "$program" | grep -q /nix/store; then
    echo "error: $program refers into /nix/store; build it without the Nix shell" >&2
    exit 1
  fi
done

name="adroit-desktop_${version}_${arch}-${system}"
stage=$(mktemp -d)
trap 'rm -rf "$stage"' EXIT
folder="$stage/$name"
mkdir -p "$folder/bin" "$folder/neovim" "$folder/licenses/fonts" "$dist"
cp "$target/release/adroit-desktop" "$folder/"
cp "$carried"/* "$folder/bin/"
cp -R "$neovim/bin" "$neovim/lib" "$neovim/share" "$folder/neovim/"
cp "$root/assets/neovim/LICENSE.txt" "$folder/neovim/LICENSE.txt"
# Adroit Server and the Adroit CLI are under the same licence and carry the
# same fonts.
cp "$root/LICENSE" "$folder/licenses/"
cp "$root/assets/fonts/LICENSE" "$root/assets/fonts/OFL.txt" "$folder/licenses/fonts/"
tar -C "$stage" -czf "$dist/$name.tar.gz" "$name"
echo "$dist/$name.tar.gz"

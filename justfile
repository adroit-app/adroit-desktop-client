# Run `nix develop` (or use direnv) first so every tool is on PATH.

set shell := ["bash", "-euo", "pipefail", "-c"]

# List the recipes.
default:
    @just --list

# Format every source.
fmt:
    cargo fmt --all
    nix fmt flake.nix

# Check formatting without changing files.
fmt-check:
    cargo fmt --all --check

# Lint with every warning as an error.
lint:
    cargo clippy --workspace --all-targets --locked -- -D warnings

# Run the tests, in the Neovim `ADROIT_NVIM` names when it is set.
test:
    #!/usr/bin/env bash
    set -euo pipefail
    for task_variable in "${!ADROIT_@}"; do
        # The one the tests are asked to run in, as a Neovim to be shipped is.
        [[ $task_variable == ADROIT_NVIM ]] && continue
        unset "$task_variable"
    done
    task_root=$(mktemp -d "${TMPDIR:-/tmp}/adroit-tests.XXXXXX")
    trap 'rm -rf "$task_root"' EXIT
    XDG_STATE_HOME="$task_root/state" XDG_CONFIG_HOME="$task_root/config" XDG_DATA_HOME="$task_root/data" cargo test --workspace --locked

# Run the tests in the Neovim at `nvim`, as a Neovim release is checked
# before assets/neovim/update.sh pins it for the app to carry.
test-neovim nvim:
    ADROIT_NVIM={{ nvim }} just test

# Everything CI runs, on every OS, the tests in the Neovim the app carries.
ci: fmt-check lint stamp-check
    just test-neovim "$(assets/neovim/fetch.sh)/bin/nvim"

# Fail when the release could not stamp its version over the placeholder.
stamp-check:
    tmp=$(mktemp -d) && trap 'rm -rf "$tmp"' EXIT && cp Cargo.toml Cargo.lock "$tmp" && perl assets/release/stamp-version.pl 0.0.0-ci "$tmp"

# Build Adroit.app for this machine in target/macos/, carrying Neovim, Adroit
# Server and the Adroit CLI.
bundle:
    cargo build --release --locked -p adroit-desktop
    assets/macos/bundle.sh

# Build what a GitHub Release carries for this system in dist/: the disk image
# on macOS, the tarball on Linux. Run outside the Nix shell, as the release
# does, so nothing it ships refers into /nix/store.
package version="0.0.0-ci":
    #!/usr/bin/env bash
    set -euo pipefail
    cargo build --release --locked -p adroit-desktop
    case "$(uname -s)" in
    Darwin) assets/macos/bundle.sh && assets/macos/dmg.sh {{ version }} dist ;;
    *) assets/release/tarball.sh {{ version }} dist ;;
    esac

# Make a new identity to sign the macOS app with, "Adroit Release", into a
# new folder. The one releases are signed with is kept in 1Password; a new
# one makes every user grant the app its permissions again.
[macos]
macos-make-identity folder:
    assets/macos/make-identity.sh {{ folder }}

# Import the identity releases sign with, given as MACOS_SIGNING_P12 and
# MACOS_SIGNING_PASSWORD, into the login keychain, so `just bundle` signs
# with it too.
[macos]
macos-import-identity:
    assets/macos/import-identity.sh

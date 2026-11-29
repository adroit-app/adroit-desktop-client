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
ci: fmt-check lint
    just test-neovim "$(assets/neovim/fetch.sh)/bin/nvim"

# Write the references in docs/spec/reference/ from the code.
references:
    cargo run -q -p adroit-client-core --example references

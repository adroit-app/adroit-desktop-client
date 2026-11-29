# Adroit Desktop

The Adroit window: a Dioxus desktop client of Adroit Server over Adroit Link,
with an embedded Neovim for prompts.

## How it is built

- **Test first.** Red → green → refactor. Write the failing test before the
  code that makes it pass.
- **Each layer holds one thing.** Put a fact in the one layer that owns it,
  and nowhere else.

  | Layer | Holds |
  | --- | --- |
  | `docs/concept.md` | what this is and for whom |
  | `docs/adr/` | one decision and why it was made |
  | `docs/spec/` | the behaviour users and other components can rely on |
  | Tests | the details that pin the behaviour down: rules, boundaries, tables |
  | Code | how it is done |
  | Commits | why a change was made |
  | Comments | why it is not done another way |

  Before writing, fixing or reviewing a record, read `docs/adr/README.md`;
  before writing, fixing or reviewing a spec, read `docs/spec/README.md`.
  Follow their writing order.
- **Dependencies are current.** Before adding or bumping one, look up its
  latest release in the registry. Do not copy a version from memory or from
  another repository.
- **The contract is adroit-link.** What goes on the wire, and the data it
  carries, is defined in `adroit-app/adroit-link`, pinned by revision in
  `Cargo.toml`. When it is wrong or missing something, change it there, never
  with a local copy here.
- **The window's state is `adroit-client-core`.** It holds no UI and runs no
  programs; the rules the window changes by are tested there. It lives in
  `adroit-app/adroit-client-core`, shared with Adroit Web and pinned by
  revision in `Cargo.toml`: change it there, never with a local copy here.
  `window` draws that state and runs its effects.

## Quality gate

Run `just ci` before reporting a change as done. CI runs the same recipe.

## Layout

| Path | What lives there |
| --- | --- |
| `crates/window/` | the Dioxus window, its menu bar and its Settings window |
| `crates/connect/` | the environments the window is linked to, one Adroit Link connection each, and the changes it sent to them |
| `crates/nvim/` | the embedded Neovim prompts are written in |
| `crates/term/` | the terminal host's client: screens, keys and pictures of the terminals a server keeps |
| `crates/sys/` | what differs between operating systems |
| `crates/adroit-desktop/` | the program that opens the window |
| `assets/` | what the window carries: fonts, icons, themes, the Neovim release it bundles, the Adroit Server and CLI revisions it carries, and the scripts that package it |
| `docs/` | concept, ADRs, specs |

## Language

- README, docs and commit messages: English
- Code comments, log and error messages: English

## Commits

Scoped Commits:

```
<scope>: <description>

<why this change is needed>
```

- The scope names where the change is, from the table below. Several scopes
  are joined with `, `; a change across the whole tree uses `treewide`.
- The description starts in lower case, has no trailing period, and stays
  within 72 characters.
- The body explains why. The code shows how; the tests show what.
- A release commit is `release: vX.Y.Z`.
- A breaking change says so in the body and carries a `BREAKING CHANGE:`
  trailer.

| Scope | Covers |
| --- | --- |
| `window` | `crates/window/` |
| `connect` | `crates/connect/` |
| `nvim` | `crates/nvim/` |
| `term` | `crates/term/` |
| `sys` | `crates/sys/` |
| `app` | `crates/adroit-desktop/` |
| `assets` | `assets/` |
| `docs` | `docs/concept.md`, `README.md`, `AGENTS.md` |
| `adr` | `docs/adr/` |
| `spec` | `docs/spec/` |
| `ci` | `.github/` |
| `nix` | `flake.nix`, `flake.lock` |
| `tooling` | `justfile`, `rust-toolchain.toml`, `Cargo.toml`, `clippy.toml`, `.envrc.sample`, `.gitattributes` |
| `deps` | dependency updates |

Add a row when a new area appears.

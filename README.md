# Adroit Desktop

The Adroit window: drive the coding agents an
[Adroit Server](https://github.com/adroit-app/adroit-server) runs, on this
machine and on any other, from one window, with prompts written in Neovim and
every move made from the keys. It reaches each server over
[Adroit Link](https://github.com/adroit-app/adroit-link).

```sh
# On this machine: the window links to its server with no pairing, starting
# the Adroit Server the app carries when none runs.
adroit-desktop

# Another machine: add it from the tree's "Add environment" sheet by its
# address; it shows a code, which you type there.
adroit-server remote pair
```

## Development

Enter the development shell with `nix develop` (or copy `.envrc.sample` to
`.envrc` and `direnv allow`), then:

```sh
just fmt    # format every source
just ci     # everything CI runs: format check, lint, tests in the Neovim the app carries
just bundle # build Adroit.app in target/macos/, carrying Neovim, Adroit Server and the CLI
cargo run -p adroit-desktop
```

The design lives in [docs/concept.md](docs/concept.md), the decisions behind it
in [docs/adr/](docs/adr/), and the behaviour it promises in
[docs/spec/](docs/spec/).

## License

MIT. See [LICENSE](LICENSE). The fonts in `assets/fonts/` are under the SIL
Open Font License; see `assets/fonts/OFL.txt`.

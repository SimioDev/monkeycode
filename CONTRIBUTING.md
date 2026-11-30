# Contributing

Thanks for helping with MonkeyShell. It targets Linux with a Wayland session and nothing else, so changes for other platforms are out of scope.

## Setup

```sh
git clone https://github.com/SimioDev/monkeyshell.git
cd monkeyshell
cargo build
cargo test -p monkeyshell -p monkeyshell_config -p monkeyshell_plugin -p monkeyshell_panel
cargo clippy --workspace --all-targets -- -D warnings
```

The renderer test suite (`cargo test -p monkeyshell_renderer`) talks to a real GPU and takes several minutes.

## Rules

- Tests come with the change, not after it. Bug fixes start with a failing test.
- `cargo clippy --workspace --all-targets -- -D warnings` must be clean.
- `monkeyshell_vt/src/vendored/` is upstream `alacritty_terminal` code and is never edited. Wrap what you need in `monkeyshell_vt/src/lib.rs`.
- Do not add code comments. Explain decisions in the commit message.
- Parsing of config files, escape sequences and plugin archives must never panic on malformed input.
- Commit messages are in English, imperative mood, one logical change per commit.

## Plugins

You can extend MonkeyShell without touching Rust. See [docs/plugins.md](docs/plugins.md) and the examples in `examples/plugins/`.

## Reporting problems

Open an issue with your compositor, GPU and the steps that reproduce it. For security problems read [SECURITY.md](SECURITY.md) first.

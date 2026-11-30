<p align="center">
  <img src="assets/logo.png" alt="MonkeyShell logo" width="180">
</p>

<h1 align="center">MonkeyShell</h1>

GPU-accelerated terminal emulator for Linux/GNOME/Wayland, built in Rust on top of `alacritty_terminal`, `wgpu` and `glyphon`.

## Features

- Tabs and a tree of split panes, each with a Terminator-style title bar (title with agent status dot, close button, double-click to rename, drag to move), draggable dividers, with per-pane zoom, pane zoom toggle and input broadcast groups.
- Mouse selection, PRIMARY and CLIPBOARD paste, large-paste safe, clickable links with a right-click menu.
- Mouse reporting (X10, 1000/1002/1003, SGR), bracketed paste, focus events, synchronized updates, OSC 52, OSC 8, OSC 133 and the kitty keyboard protocol.
- Touch input: tap, drag, long-press as right click, two-finger scroll, pinch to zoom.
- Rename, duplicate, reorder and close tabs from the mouse or the keyboard; confirmation before closing something that is still running.
- Live preferences overlay, scrollback search, TOML config that degrades instead of crashing (a broken file is kept as `.broken` and you are told).
- Ask Claude: send the selection, the last finished command block or the visible screen to the `claude` CLI and read the answer in a panel, without leaving the terminal. Nothing is sent until you ask. The panel header shows model, time, tokens, cost and context use; set `[claude] model = "haiku"` (or pick it in Preferences) to choose the model, and `show_usage = false` to hide the header details. The CLI runs without tools or MCP servers, so terminal text cannot make it execute anything.

## Why MonkeyShell

Measured on the maintainer's own machine (Ubuntu 26.04, GNOME 50.1, 8-core, 32GB RAM), 2026-11-22 — not vendor-claimed numbers. 3 trials each where the app spawns a fresh process per launch; see `docs/2026-11-22-monkeyshell-benchmark-vs-competitors.md` for raw data and methodology.

| | MonkeyShell | Ghostty | Terminator |
|---|---|---|---|
| Cold startup to idle | **~0.3-0.4s** | ~1.26s | ~2.8s |
| Idle RSS (first window) | **~112 MB** | ~149 MB | ~130 MB |
| Idle CPU (1s sample) | **~0-1%** | ~0-1% | **~13-17%** |
| Threads | 9 | 19 | 10 |
| Toolkit | none (wgpu + winit directly) | GTK4 + libadwaita | GTK3 + Python3 + PyGObject |

MonkeyShell starts faster and uses less idle memory than both, and — unlike Terminator — doesn't burn CPU while sitting idle. No GTK/toolkit dependency for the main window is the biggest reason why: it talks to wgpu and winit directly instead of carrying a full desktop toolkit on top of its own renderer.

Beyond raw performance: MonkeyShell is being built as the first open, Linux-native terminal with first-class support for AI coding agents running inside it — OSC 7501 agent-status reporting (the protocol Claude Code already emits, originated by Ghostty's own creator's new terminal "Rex"), OSC 133 shell-integration blocks, and a local control socket for external tooling to read/drive panes programmatically. See `docs/superpowers/plans/2026-11-22-monkeyshell-m2-agent-native.md`.

## Build & run

```sh
cargo build --release -p monkeyshell
./target/release/monkeyshell
```

During development, `cargo run -p monkeyshell` is fine too — the workspace's own crates stay unoptimized for fast incremental builds, while GPU/shaping dependencies always build at full optimization (see `Cargo.toml`).

## Requirements

Linux with a Wayland session (GNOME is the tested target), a Vulkan-capable GPU driver, Rust stable, and a Nerd Font (`JetBrainsMono Nerd Font Mono` is the default; change `font_family` in the config).

## Install

From a release (no Rust needed): download `monkeyshell-<version>-x86_64-linux.tar.gz` from the [Releases page](https://github.com/SimioDev/monkeyshell/releases), check it against the `.sha256` file, then:

```sh
tar xzf monkeyshell-*-x86_64-linux.tar.gz
cd monkeyshell-*-x86_64-linux
./install.sh
```

From source:

```sh
git clone https://github.com/SimioDev/monkeyshell.git
cd monkeyshell
./install.sh
```

`install.sh` installs the binary to `~/.local/bin`, the icons and a desktop entry. Inside a release it installs the bundled binary; in a clone it builds in release mode first (several minutes). Run it again to update.

## Plugins

Plugins add actions to the right-click menu and are managed from Preferences, Plugins: import, enable, disable, remove and export, so they can be shared as a single `.mcplugin` file. Importing never runs anything until you review and trust it. See [docs/plugins.md](docs/plugins.md) and `examples/plugins/`.

## Default keybindings

| Action | Keys |
|---|---|
| Split vertical / horizontal | `Ctrl+Shift+E` / `Ctrl+Shift+O` |
| Close pane | `Ctrl+Shift+W` |
| Move focus | `Alt+Arrows` |
| Resize pane | `Ctrl+Shift+Arrows`, or drag a divider |
| Swap pane with neighbour | `Alt+Shift+Arrows`, or drag a pane title onto another pane |
| Zoom pane (maximize) | `Ctrl+Shift+X` |
| Font zoom in / out / reset | `Ctrl+=` / `Ctrl+-` / `Ctrl+0` |
| New tab | `Ctrl+Shift+T` |
| Next / previous tab | `Ctrl+PageDown` / `Ctrl+PageUp` |
| Go to tab N | `Alt+1` ... `Alt+9` |
| Move tab | `Ctrl+Shift+PageUp` / `Ctrl+Shift+PageDown` |
| Rename tab | `Ctrl+Shift+R` |
| Broadcast / toggle group member | `Ctrl+Shift+G` / `Ctrl+Shift+B` |
| Copy / paste | `Ctrl+Shift+C` / `Ctrl+Shift+V` |
| Select all / clear scrollback | `Ctrl+Shift+A` / `Ctrl+Shift+K` |
| Search | `Ctrl+Shift+F` |
| Ask Claude | `Ctrl+Shift+Y` |
| Git changes (branch, changed files and their diffs) | `Ctrl+Shift+J` |
| Command palette | `Ctrl+Shift+Space` |
| Preferences | `Ctrl+Shift+P` |

All of them are rebindable in Preferences.

## Development

```sh
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
```

The renderer test suite talks to a real GPU and takes several minutes. `monkeyshell_vt/src/vendored/` is upstream code and is never edited.

## Workspace layout

See `AGENTS.md` for the crate breakdown and project conventions, `docs/2026-11-20-monkeyshell-design.md` for the full design spec, and `docs/superpowers/plans/` for the implementation plans this was built from.

## Contributing

See [CONTRIBUTING.md](CONTRIBUTING.md). Changes per version are in [CHANGELOG.md](CHANGELOG.md), security reports go through [SECURITY.md](SECURITY.md).

## License

Licensed under either of

- Apache License, Version 2.0 ([LICENSE-APACHE](LICENSE-APACHE))
- MIT license ([LICENSE-MIT](LICENSE-MIT))

at your option.

`monkeyshell_vt/src/vendored/` contains `alacritty_terminal` 0.25.1, distributed under Apache-2.0 — see `monkeyshell_vt/vendor/LICENSE` and `NOTICE`.

# MonkeyCode

GPU-accelerated terminal emulator for Linux/GNOME/Wayland, built in Rust on top of `alacritty_terminal`, `wgpu` and `glyphon`.

## Status

Under active development. Working today: real shell sessions, mouse selection + clipboard, a right-click context menu, a live preferences overlay, a Ghostty-derived default theme, split panes and tabs, bold/italic/underline/strikeout/dim text attributes, DECSCUSR cursor shapes.

## Why MonkeyCode

Measured on the maintainer's own machine (Ubuntu 26.04, GNOME 50.1, 8-core, 32GB RAM), 2026-11-22 — not vendor-claimed numbers. 3 trials each where the app spawns a fresh process per launch; see `docs/2026-11-22-monkeycode-benchmark-vs-competitors.md` for raw data and methodology.

| | MonkeyCode | Ghostty | Terminator |
|---|---|---|---|
| Cold startup to idle | **~0.3-0.4s** | ~1.26s | ~2.8s |
| Idle RSS (first window) | **~112 MB** | ~149 MB | ~130 MB |
| Idle CPU (1s sample) | **~0-1%** | ~0-1% | **~13-17%** |
| Threads | 9 | 19 | 10 |
| Toolkit | none (wgpu + winit directly) | GTK4 + libadwaita | GTK3 + Python3 + PyGObject |

MonkeyCode starts faster and uses less idle memory than both, and — unlike Terminator — doesn't burn CPU while sitting idle. No GTK/toolkit dependency for the main window is the biggest reason why: it talks to wgpu and winit directly instead of carrying a full desktop toolkit on top of its own renderer.

Beyond raw performance: MonkeyCode is being built as the first open, Linux-native terminal with first-class support for AI coding agents running inside it — OSC 7501 agent-status reporting (the protocol Claude Code already emits, originated by Ghostty's own creator's new terminal "Rex"), OSC 133 shell-integration blocks, and a local control socket for external tooling to read/drive panes programmatically. See `docs/superpowers/plans/2026-11-22-monkeycode-m2-agent-native.md`.

## Build & run

```sh
cargo build --release -p monkeycode
./target/release/monkeycode
```

During development, `cargo run -p monkeycode` is fine too — the workspace's own crates stay unoptimized for fast incremental builds, while GPU/shaping dependencies always build at full optimization (see `Cargo.toml`).

## Install as a desktop app

```sh
mkdir -p ~/.local/share/applications ~/.local/share/icons/hicolor
cp assets/monkeycode.desktop ~/.local/share/applications/
cp -r assets/icons/hicolor/* ~/.local/share/icons/hicolor/
update-desktop-database ~/.local/share/applications
```

Edit the `Exec=` line in `assets/monkeycode.desktop` first if your checkout isn't at the path it currently points to.

## Default keybindings

Terminator's defaults: `Ctrl+Shift+E` split vertical, `Ctrl+Shift+O` split horizontal, `Ctrl+Shift+W` close pane, `Alt+Arrows` move focus, `Ctrl+Shift+X` zoom pane, `Ctrl+Shift+G` broadcast, `Ctrl+Shift+T` new tab, `Ctrl+Shift+P` preferences, `Ctrl+Shift+C`/`V` copy/paste.

## Workspace layout

See `AGENTS.md` for the crate breakdown and project conventions, `docs/2026-11-20-monkeycode-design.md` for the full design spec, and `docs/superpowers/plans/` for the implementation plans this was built from.

## License

Vendors `alacritty_terminal` 0.25.1 under `monkeycode_vt/src/vendored/` (Apache-2.0) — see `monkeycode_vt/vendor/LICENSE` and `NOTICE`.

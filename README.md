# MonkeyCode

GPU-accelerated terminal emulator for Linux/GNOME/Wayland, built in Rust on top of `alacritty_terminal`, `wgpu` and `glyphon`.

## Status

Under active development. Working today: real shell sessions, mouse selection + clipboard, a right-click context menu, a live preferences overlay, a Ghostty-derived default theme, split panes and tabs, bold/italic/underline/strikeout/dim text attributes, DECSCUSR cursor shapes.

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

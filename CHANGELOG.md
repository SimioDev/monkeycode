# Changelog

All notable changes to MonkeyShell are listed here. The project follows semantic versioning while it is below 1.0: minor versions may change behavior.

## Unreleased

- Pane titles are centered in their bar.
- Git changes view, opened from the command palette or its shortcut.
- Ask Claude runs the CLI without tools, MCP servers, slash commands, session files or user settings, so terminal text cannot trigger tool use and a question costs a fraction of before.
- Ask Claude streams the answer and its header shows the model, elapsed time, input and output tokens, cost in USD and context window use.
- New `[claude]` config section (`model`, `show_usage`) with matching controls in Preferences, Features.

## 0.3.0

- Pane title bar on every split pane: terminal or folder title, agent status dot, close button, double-click to rename, drag onto another pane to swap.
- Resize panes with Ctrl+Shift+Arrows or by dragging a divider; swap neighbours with Alt+Shift+Arrows.
- Command palette on Ctrl+Shift+Space: every action and every enabled plugin action, fuzzy filtered.
- Fix: egui overlays no longer panic in debug builds when a frame is skipped.

## 0.2.0

- The project is now called MonkeyShell (formerly MonkeyCode): crates, binary, config directory (`~/.config/monkeyshell`), environment variables (`MONKEYSHELL_*`), desktop entry and repository.
- `install.sh` migrates an existing configuration and removes the old install.

## 0.1.0

- First public release: tabs and splits, mouse and touch input, clipboard and PRIMARY selection, links, scrollback search, live preferences, Claude panel, plugins with import and export, control socket.

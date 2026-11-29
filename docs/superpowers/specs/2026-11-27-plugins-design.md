# MonkeyShell plugins, v1

## Intent

Anyone should be able to add a feature to MonkeyShell, package it, share it, and have someone else import it from inside the terminal, review what it can do, turn it on or off, and export it again. Everything is managed from Preferences, Plugins. Importing and exporting is the point: the plugin ecosystem is how a community grows around the project.

## Goals

- A plugin is a folder with a `plugin.toml` and any scripts it needs. A shared plugin is that folder zipped as a `.mcplugin` file.
- A plugin adds actions. Each action is a command that receives text from the terminal (the selection, the last finished command block, the visible screen, or nothing) and puts its output somewhere (a panel, the clipboard, or typed into the pane).
- Actions show up in the pane context menu, and can have a keyboard shortcut.
- Import, enable, disable, remove and export from the Plugins page. Dropping a `.mcplugin` on the window also imports it.
- Importing shows exactly what the plugin asks for and requires confirmation. Nothing runs before that.

## Non-goals (v1)

- No in-process code loading, no dynamic libraries, no scripting engine inside the terminal.
- No plugin-drawn UI, no reacting to terminal events in the background, no marketplace or auto-update.
- No sandboxing of the commands themselves. Plugins run with the user's own permissions, so the permission list is informed consent, not a security boundary, and the UI says so.

## Anti-goals

- A plugin must never run, read terminal text, or write to a pane without the user having confirmed its permissions first.
- A malformed or hostile archive must never write outside the plugins directory or crash the terminal.

## Approaches considered

1. External commands declared in a manifest (chosen). Cheap, language-agnostic, reuses the existing process runner and context menu, and a plugin is trivially shareable as a folder.
2. Embedded scripting (Lua or WASM). Safer and richer, but a large dependency and a new API to design and keep stable. Can be added later behind the same manifest.
3. Native plugins as dynamic libraries. Fastest, but unstable ABI and unsafe to import from strangers. Rejected.

## Manifest

```toml
id = "explain-error"
name = "Explain error"
version = "1.0.0"
author = "someone"
description = "Asks a local model to explain the last failing command."
permissions = ["read_last_block", "paste_to_pane"]

[[actions]]
id = "explain"
label = "Explain this error"
command = ["./run.sh"]
input = "last_block"
output = "panel"
shortcut = "ctrl+shift+e"
```

- `id`: lowercase letters, digits and `-`, 1 to 40 chars. Unique per installed plugin.
- `permissions`: any of `read_selection`, `read_last_block`, `read_screen`, `write_clipboard`, `paste_to_pane`. An action may only use an input or output its plugin declared.
- `input`: `none`, `selection`, `last_block`, `screen`. `output`: `panel`, `clipboard`, `paste`, `none`.
- `command`: argv, first element resolved relative to the plugin folder, no shell. Working directory is the plugin folder. The input text arrives on stdin and in the env var `MONKEYSHELL_INPUT_KIND`.

## Storage

`~/.config/monkeyshell/plugins/<id>/` holds the plugin. `~/.config/monkeyshell/plugins/state.toml` holds which ones are enabled and which permissions were confirmed (with the manifest hash, so a changed plugin must be reconfirmed).

## Archive format

`.mcplugin` is a zip with `plugin.toml` at the root (or inside a single top-level folder, which is stripped). Extraction rejects absolute paths, `..`, symlinks, more than 200 entries, more than 5 MB per file and 20 MB in total.

## Shape of the code

- New crate `monkeyshell_plugin`: manifest parsing and validation, install from folder or archive, export, remove, enabled and confirmed state. No UI, no process spawning, fully unit tested.
- `monkeyshell_panel` gains a generic command runner (argv, stdin, cwd, env) next to the Claude runner, with the same streaming and cancellation.
- `monkeyshell` wires it: loads plugins at startup, adds enabled actions to the context menu and shortcuts, a confirmation window on import, the Plugins page in Preferences, drag and drop of `.mcplugin` files, and routes an action's output to the panel, clipboard or pane.

## Left to the builder

Exact layout of the Plugins page, the panel title for plugin output, and error wording.

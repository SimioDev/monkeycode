#!/usr/bin/env bash
set -euo pipefail

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
BIN_DIR="$HOME/.local/bin"
DESKTOP_DIR="$HOME/.local/share/applications"
ICON_BASE_DIR="$HOME/.local/share/icons/hicolor"

if [[ "$(uname -s)" != "Linux" ]]; then
    echo "MonkeyShell solo soporta Linux/GNOME/Wayland." >&2
    exit 1
fi

if [[ "${XDG_SESSION_TYPE:-}" != "wayland" ]]; then
    echo "Advertencia: XDG_SESSION_TYPE no es 'wayland' (es '${XDG_SESSION_TYPE:-desconocido}')." >&2
    echo "MonkeyShell apunta a GNOME/Wayland; puede fallar en X11 u otros compositores." >&2
fi

PREBUILT="$REPO_ROOT/monkeyshell"
if [[ ! -f "$PREBUILT" ]] && ! command -v cargo >/dev/null 2>&1; then
    echo "Falta cargo/rustup. Instalalo primero: https://rustup.rs" >&2
    exit 1
fi

if ! fc-list | grep -qi "nerd font"; then
    echo "Advertencia: no se detectó ninguna Nerd Font instalada." >&2
    echo "MonkeyShell usa 'JetBrainsMono Nerd Font Mono' por defecto; instalala o cambiá font_family en la config." >&2
fi

if [[ -f "$PREBUILT" && -x "$PREBUILT" ]]; then
    BINARY="$PREBUILT"
else
    echo "Compilando MonkeyShell en modo release (puede tardar varios minutos)..."
    cd "$REPO_ROOT"
    cargo build --release
    BINARY="$REPO_ROOT/target/release/monkeyshell"
fi

mkdir -p "$BIN_DIR" "$DESKTOP_DIR"
install -m 755 "$BINARY" "$BIN_DIR/monkeyshell"

for size_dir in "$REPO_ROOT"/assets/icons/hicolor/*/apps; do
    size_name="$(basename "$(dirname "$size_dir")")"
    mkdir -p "$ICON_BASE_DIR/$size_name/apps"
    install -m 644 "$size_dir/monkeyshell.png" "$ICON_BASE_DIR/$size_name/apps/monkeyshell.png"
done

cat > "$DESKTOP_DIR/monkeyshell.desktop" <<EOF
[Desktop Entry]
Type=Application
Name=MonkeyShell
Comment=GPU-accelerated terminal emulator
Exec=$BIN_DIR/monkeyshell
Icon=monkeyshell
Terminal=false
Categories=System;TerminalEmulator;
StartupWMClass=monkeyshell
EOF

if command -v update-desktop-database >/dev/null 2>&1; then
    update-desktop-database "$DESKTOP_DIR" 2>/dev/null || true
fi
if command -v gtk-update-icon-cache >/dev/null 2>&1; then
    gtk-update-icon-cache "$HOME/.local/share/icons/hicolor" 2>/dev/null || true
fi

LEGACY_CONFIG="$HOME/.config/monkeycode"
NEW_CONFIG="$HOME/.config/monkeyshell"
if [[ -d "$LEGACY_CONFIG" && ! -e "$NEW_CONFIG" ]]; then
    cp -r "$LEGACY_CONFIG" "$NEW_CONFIG"
    [[ -f "$NEW_CONFIG/monkeycode.toml" ]] && mv "$NEW_CONFIG/monkeycode.toml" "$NEW_CONFIG/monkeyshell.toml"
    echo "Config copiada de $LEGACY_CONFIG a $NEW_CONFIG (la original no se borra)."
fi
rm -f "$BIN_DIR/monkeycode" "$DESKTOP_DIR/monkeycode.desktop" "$ICON_BASE_DIR"/*/apps/monkeycode.png

echo "Listo. Binario en $BIN_DIR/monkeyshell, buscalo en el lanzador de apps como MonkeyShell."
echo "Para actualizar: volvé a correr este script desde la versión nueva."

#!/usr/bin/env bash
set -euo pipefail

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
BIN_DIR="$HOME/.local/bin"
DESKTOP_DIR="$HOME/.local/share/applications"
ICON_BASE_DIR="$HOME/.local/share/icons/hicolor"

if [[ "$(uname -s)" != "Linux" ]]; then
    echo "MonkeyCode solo soporta Linux/GNOME/Wayland." >&2
    exit 1
fi

if [[ "${XDG_SESSION_TYPE:-}" != "wayland" ]]; then
    echo "Advertencia: XDG_SESSION_TYPE no es 'wayland' (es '${XDG_SESSION_TYPE:-desconocido}')." >&2
    echo "MonkeyCode apunta a GNOME/Wayland; puede fallar en X11 u otros compositores." >&2
fi

PREBUILT="$REPO_ROOT/monkeycode"
if [[ ! -x "$PREBUILT" ]] && ! command -v cargo >/dev/null 2>&1; then
    echo "Falta cargo/rustup. Instalalo primero: https://rustup.rs" >&2
    exit 1
fi

if ! fc-list | grep -qi "nerd font"; then
    echo "Advertencia: no se detectó ninguna Nerd Font instalada." >&2
    echo "MonkeyCode usa 'JetBrainsMono Nerd Font Mono' por defecto; instalala o cambiá font_family en la config." >&2
fi

if [[ -x "$PREBUILT" ]]; then
    BINARY="$PREBUILT"
else
    echo "Compilando MonkeyCode en modo release (puede tardar varios minutos)..."
    cd "$REPO_ROOT"
    cargo build --release
    BINARY="$REPO_ROOT/target/release/monkeycode"
fi

mkdir -p "$BIN_DIR" "$DESKTOP_DIR"
install -m 755 "$BINARY" "$BIN_DIR/monkeycode"

for size_dir in "$REPO_ROOT"/assets/icons/hicolor/*/apps; do
    size_name="$(basename "$(dirname "$size_dir")")"
    mkdir -p "$ICON_BASE_DIR/$size_name/apps"
    install -m 644 "$size_dir/monkeycode.png" "$ICON_BASE_DIR/$size_name/apps/monkeycode.png"
done

cat > "$DESKTOP_DIR/monkeycode.desktop" <<EOF
[Desktop Entry]
Type=Application
Name=MonkeyCode
Comment=GPU-accelerated terminal emulator
Exec=$BIN_DIR/monkeycode
Icon=monkeycode
Terminal=false
Categories=System;TerminalEmulator;
StartupWMClass=monkeycode
EOF

if command -v update-desktop-database >/dev/null 2>&1; then
    update-desktop-database "$DESKTOP_DIR" 2>/dev/null || true
fi
if command -v gtk-update-icon-cache >/dev/null 2>&1; then
    gtk-update-icon-cache "$HOME/.local/share/icons/hicolor" 2>/dev/null || true
fi

echo "Listo. Binario en $BIN_DIR/monkeycode, buscalo en el lanzador de apps como MonkeyCode."
echo "Para actualizar después de un 'git pull': volvé a correr este script."

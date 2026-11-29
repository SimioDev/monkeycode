# monkeyshell (M0 — walking skeleton)

Binario que junta el núcleo VT (`monkeyshell_vt`), el PTY (`monkeyshell_pty`), la config (`monkeyshell_config`) y el renderer GPU (`monkeyshell_renderer`) en una ventana real donde corre tu shell (`$SHELL`, normalmente zsh).

No tiene todavía: tabs, splits, Blocks, panel de Claude, quick-terminal. Eso son milestones siguientes.

## Correr

```bash
cargo run -p monkeyshell
```

Config opcional vía TOML en `$MONKEYSHELL_CONFIG`, o si no está seteada, `~/.config/monkeyshell/monkeyshell.toml`. Si no existe ninguno de los dos, usa los defaults (`monospace`, 13pt, tema oscuro básico).

## Verificar a mano

1. `cargo run -p monkeyshell`
2. Debe abrir una ventana y verse el prompt de zsh/starship.
3. Escribir `echo hola ñ` + Enter → debe verse "hola ñ" en el output, sin desalinear el cursor.
4. Redimensionar la ventana → correr `htop` o `vim` → debe redibujar al tamaño nuevo, no al viejo.
5. Escribir `exit` → la ventana no debe crashear (puede cerrarse sola, quedar en blanco, o seguir respondiendo pero sin más shell — pero sin panic en la terminal donde se lanzó `cargo run`).
6. Correr `yes | head -100000` → no debe trabarse ni crecer memoria sin límite.
7. Correr `ls --color=auto` sobre un directorio con archivos y carpetas mezcladas → deben verse en colores distintos (no todo del mismo color) — esto confirma que el color por celda (ANSI) llega bien del shell a la pantalla.

## Verificado por el agente antes de entregar (automatizable sin ver la pantalla)

- `cargo build -p monkeyshell` y `cargo clippy -p monkeyshell --all-targets`: limpio.
- Corrido 8s reales contra la sesión Wayland/GNOME activa (`$WAYLAND_DISPLAY` real, no headless): no panics, sin salida de error, el proceso sigue vivo hasta que lo corta el timeout externo — evidencia de que la ventana y el renderer arrancan de verdad.
- **No verificado por el agente:** que el contenido se vea bien (texto legible, colores correctos, sin artefactos). El entorno de este agente no tiene permiso para tomar capturas de pantalla (el portal de screenshots de GNOME le niega acceso). Los puntos 2-7 de arriba son la verificación visual real y quedan para que los confirmes vos.

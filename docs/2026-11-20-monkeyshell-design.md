# MonkeyShell — diseño

## Intención y por qué

Nestor usa Terminator a diario (Ubuntu 24.04, GNOME, Wayland, zsh+oh-my-zsh+starship). MonkeyShell lo reemplaza como terminal diario: mismo hábito de splits/atajos que ya domina, pero con render GPU moderno, diseño personalizable y una integración directa con Claude Code que ningún terminal actual tiene nativa (Warp la tiene con su propia IA, no con Claude).

Uso: 100% personal, un solo usuario, una sola máquina. No es producto para terceros (si eso cambia más adelante, es una decisión nueva, no asumida aquí).

## Objetivos

- Reemplazar Terminator sin perder: splits en grid anidado, broadcast de input a varios paneles, atajos musculares ya aprendidos.
- Extremadamente rápido: render GPU, sin Electron/webview, sin intérprete pesado en el camino crítico de dibujar texto.
- Diseño moderno: temas con transparencia/blur, tipografía con ligatures, fácil de cambiar sin recompilar.
- Blocks estilo Warp: agrupar cada comando+output como unidad navegable (copiar, saltar entre bloques, limpiar scrollback por bloque).
- Integración nativa con Claude: atajo que toma el bloque actual (comando+salida) y lo manda a Claude Code (`cc`/`claude` ya instalado) — explicar error, sugerir el próximo comando — sin salir del terminal.
- Quick-terminal estilo Ghostty: overlay global con hotkey, para consultas rápidas sin levantar ventana nueva.

## No-objetivos (v1)

- Cross-platform. Solo Linux/Wayland (GNOME), la única plataforma real de Nestor.
- Multiplexor remoto tipo WezTerm (sesiones que sobreviven a cierre de red/SSH persistente). Si hace falta, sigue usando `tmux` por ahora.
- Graphics protocol (imágenes inline tipo Kitty/Sixel). Deseable, pero v2.
- Sistema de plugins WASM tipo Zellij. v1 es código fijo; extensibilidad real queda para cuando el core esté probado en uso diario.
- IA propia. MonkeyShell no habla con ningún modelo directo — invoca el `claude` CLI que ya existe en el equipo.

## Anti-objetivos (que esto fallaría si pasa)

- Que termine más lento o más pesado que Terminator (benchmarks públicos muestran que un GPU terminal mal hecho puede ser más lento que uno sin GPU — Kitty es el ejemplo citado).
- Que rompa flujo real: si un atajo de Terminator no tiene equivalente directo, Nestor vuelve a Terminator y el proyecto muere de abandono.
- Que dependa de una crate que cambie de API cada dos releases sin aviso (riesgo real detectado en `alacritty_terminal`: pasó de 0.10 a 0.25 con cambios de dependencias en cada salto).

## Portabilidad de hardware y uso de recursos (agregado 2026-11-20, pedido explícito de Nestor)

MonkeyShell se usa a diario en tu equipo, pero debe andar razonablemente bien en cualquier máquina Linux/Wayland con GPU, no solo la tuya — no asumir GPU discreta, vendor específico, ni límites/features exóticas de wgpu.

- Selección de adapter/device de wgpu: nunca debe hacer `panic!`/`.expect()` si no encuentra un adapter compatible (VM sin GPU pasada, driver Vulkan roto, hardware viejo) — debe fallar con un mensaje claro o degradar, no crashear sin explicación.
- `wgpu::Limits` por defecto (downlevel-safe) en vez de pedir features exóticas — ya es el comportamiento correcto para no excluir GPUs integradas/viejas.
- `PowerPreference` explícito y documentado como decisión (no dejarlo al default implícito) — para una terminal, preferencia por bajo consumo (`LowPower`) es razonable salvo que el usuario pida lo contrario.
- Medir uso real de recursos (RSS en reposo, CPU% en reposo y bajo carga, tamaño del binario) una vez exista el binario ensamblado — baseline documentado, no solo "se siente rápido".

## Restricciones

- Sin sudo local → todo via `cargo`/`rustup` en user space, nada que pida root para compilar o instalar.
- Wayland nativo (GNOME) — usar `winit` con backend wayland, evitar forzar XWayland.
- MonkeyShell es solo el emulador; el shell y el prompt (zsh+oh-my-zsh+starship) siguen siendo los mismos, sin tocar su comportamiento. **Investigado:** starship no emite OSC 133 por defecto ni tiene opción para activarlo. Hace falta un snippet chico en `.zshrc` (hooks `precmd`/`preexec` vía `add-zsh-hook`, registrado DESPUÉS de `eval "$(starship init zsh)"`, no toca `starship.toml` ni pisa sus hooks). Sin esto, Blocks se degrada a heurística sin exit code fiable. **Pendiente de Nestor:** autorizar esa adición a `.zshrc` (ver "Preguntas abiertas").

## Approaches (ya decidido en conversación)

Se evaluaron 4 caminos:

1. **Elegido** — núcleo VT de `alacritty_terminal` + renderer propio en `wgpu` + UI/chrome propio.
2. Núcleo `rio-vt` + renderer `Sugarloaf` (de Rio) — plan B si (1) da problemas de API.
3. Mismo que (1)/(2) + runtime de plugins WASM tipo Zellij — descartado para v1, demasiado trabajo antes de validar el core.
4. Forkear/skinnear WezTerm o Ghostty y meter la capa de IA/diseño vía su sistema de plugins — descartado: ninguno de los dos deja controlar el pixel para dibujar Blocks propios ni UI de IA embebida.

### Por qué (1) cumple lo pedido por Nestor (100% modificable, reusable, sin líos de licencia, gratis, que valga la pena)

- **Licencia:** `alacritty_terminal` y Alacritty son **Apache-2.0** (no MIT como se dijo en la conversación — corrijo acá). Apache-2.0 es permisiva: se puede modificar, redistribuir, usar en cualquier proyecto propio sin copyleft, sin pagar nada, sin pedir permiso. Única obligación real: mantener el aviso de licencia/autoría de las partes que vienen de Alacritty. Cero fricción legal para uso 100% personal.
- **Modificable al 100%:** es código Rust normal, vendoreado (copiado al repo, no solo linkeado como dependencia externa) para poder tocar lo que haga falta sin esperar upstream.
- **Reusable y que valga la pena:** es el núcleo VT en Rust más maduro que existe — varios terminales nuevos (no solo MonkeyShell) nacieron reusando exactamente esta pieza porque reescribir un parser VT100/xterm correcto desde cero son meses de trabajo solo en corregir casos raros (vim, tmux, htop, unicode, bidi).
- **Riesgo real y cómo se cubre:** la API de la crate cambia fuerte entre versiones (0.10→0.25 con churn de dependencias). Por eso se vendorea una versión fija en vez de depender de crates.io con `^0.x` — así ningún `cargo update` externo rompe el build sin que Nestor decida actualizar.

## Arquitectura (capas, de abajo hacia arriba)

1. **PTY + motor VT** — `monkeyshell_pty` maneja el pseudo-terminal (spawn de shell vía `nix::pty::forkpty`), independiente de `alacritty_terminal`; `alacritty_terminal` vendoreado parsea secuencias de escape, mantiene el grid de celdas y el scrollback.
2. **Capa de shell-integration** — escucha los marcadores OSC 133 que emite el prompt (inicio/fin de comando, exit code) para saber dónde empieza y termina cada "block".
3. **Modelo de blocks** — agrupa (comando, output, exit code, timestamp) como unidad; permite navegar, copiar un block entero, limpiar scrollback por block.
4. **Paneles (tabs + splits)** — una sola ventana. Cada tab (`Ctrl+Shift+T`) es la raíz de un árbol de splits horizontal/vertical anidado (`Ctrl+Shift+E`/`Ctrl+Shift+O`), igual que Terminator hoy. Sin multi-ventana — confirmado por Nestor. Modo broadcast (mandar el mismo input a varios paneles seleccionados); layouts guardados en disco.
5. **Renderer** — `wgpu` (Vulkan en Linux), atlas de glifos para texto, un shader por tema para efectos (transparencia, blur, cursor animado). Librería de texto: a decidir entre `cosmic-text` y `glyphon` (ver "Queda para el builder").
6. **Ventana/eventos** — `winit`, backend Wayland. **Riesgo investigado:** winit en Wayland es funcional (lo usan Alacritty/Rio en producción) pero su punto débil real es teclado/IME — dead keys y layouts no-US (tu caso: acentos/ñ) tienen issues abiertos y vigentes (Zed #9207, winit #1497). Decisión: arrancar con winit para salir rápido, pero la capa de input de teclado se diseña desacoplada desde el día uno, para poder caer a `smithay-client-toolkit`/`wayland-client` directo (como hizo Rio con su fork `rio-window`) si los acentos/ñ fallan en la práctica. No se audita CSD/decoraciones nativas en v1 — las de winit por defecto alcanzan.
7. **Capa Claude** — atajo (`Ctrl+Shift+A` o similar, remapeable) que toma el block activo (o el seleccionado) y lo pasa como contexto a una llamada `claude -p "<prompt>"` con el bloque adjunto; muestra la respuesta en un panel lateral dentro de la misma ventana, no en un panel de SO aparte.
8. **Quick-terminal** — ventana overlay separada (misma engine/binario, estado compartido — ver "Mi llamada" abajo). Hotkey global: doble vía, igual que resuelven Guake/Tilix/el propio Ghostty en GNOME — (a) intento nativo vía portal `GlobalShortcuts` de xdg-desktop-portal (crate `ashpd`, GNOME lo soporta desde 2025); (b) fallback obligatorio: comando `monkeyshell --toggle-quick-terminal` que habla por D-Bus/socket con la instancia ya corriendo, para que lo bindees vos mismo en GNOME Settings → Atajos personalizados si el portal falla o no está disponible en tu sesión.
9. **Config** — TOML con hot-reload (igual de legible que su config actual de zsh/starship), keybindings por defecto calcados de Terminator, temas como archivos TOML separados intercambiables sin recompilar.

## Decisiones cerradas tras investigación (2026-11-20)

- **Texto/renderer:** `glyphon` (capa de texto sobre wgpu, mantenida por el autor de wgpu). Hereda shaping con ligatures (rustybuzz) y emoji a color (swash) de `cosmic-text`, se integra directo en el render pass de wgpu sin pases extra. Se descarta `swash+fontdue` a mano (fontdue no shapea ni da emoji color, sería reimplementar lo que glyphon ya resuelve).
- **Versión de `alacritty_terminal` a vendorear:** 0.25.1 (última estable confirmada, no release-candidate). Patrón de vendoring/fork confirmado como práctica habitual — lo hacen Zed, egui_term, iced_term, Rio. Gotcha conocido en esa serie: `Options::hold` reemplazado por `Options::drain_on_exit` (cambia semántica de PTY al salir el proceso hijo).
- **Obligaciones Apache-2.0 al vendorear** (verificadas, no genéricas): (1) incluir el archivo LICENSE completo, (2) mantener intactos los avisos de copyright/patente/marca ya presentes en los archivos originales, (3) marcar visiblemente dentro de cada archivo modificado que fue modificado, (4) propagar el archivo NOTICE de Alacritty si existe. No obliga a relicenciar MonkeyShell — puede quedar privado o bajo otra licencia.
- **OSC 133 / Blocks:** snippet de `.zshrc` con `add-zsh-hook` (visto arriba, en Restricciones) — A+C+D (prompt_start, command_start, command_finished con exit code) alcanza para agrupar comando+output; el marcador B (fin de prompt) se deja fuera por ahora, depende de cómo arma el PROMPT starship en cada ciclo y no hace falta para el caso de uso.
- **Blur de fondo en GNOME/Wayland:** GNOME no composita blur de ventanas de terceros — se hace "blur falso" (captura del fondo + shader propio), igual que Kitty/Alacritty. Mi llamada, no requiere confirmación.
- **Llamada a Claude:** streaming, no bloqueante — corre en thread/task aparte, manda tokens a la UI por canal, el loop de render de wgpu nunca espera la respuesta completa. Mi llamada.
- **Quick-terminal:** mismo binario, ventana nueva, estado (PTYs) compartido con la instancia principal — no proceso aparte con IPC, para no duplicar complejidad en v1. Mi llamada.
- **Atajos por defecto:** se calcan de los defaults reales de Terminator (confirmé que tu `~/.config/terminator/config` no tiene keybindings custom — usás los de fábrica): `Ctrl+Shift+E` split vertical, `Ctrl+Shift+O` split horizontal, `Ctrl+Shift+W` cerrar, `Alt+flechas` moverse entre paneles, `Ctrl+Shift+X` zoom de pane, `Super+G`/`Ctrl+Shift+G` broadcast (todos/grupo), `Ctrl+Shift+T` tab nueva. Todos remapeables en el TOML.

## Preguntas resueltas por Nestor (2026-11-20)

1. **Snippet en `.zshrc` para OSC 133:** autorizado.
2. **Arquitectura de paneles:** una sola ventana, tabs (`Ctrl+Shift+T`) + splits anidados (`Ctrl+Shift+E`/`Ctrl+Shift+O`) dentro de cada tab, como Terminator. Sin multi-ventana.

## Estructura del workspace Rust (decidida, investigada contra Alacritty/Rio/Zed)

Patrón: núcleo VT vendoreado aislado en su propio crate (mínimos parches vs upstream, para poder diffear contra `alacritty_terminal` 0.25.1 al actualizar), nunca mezclado con renderer ni config — Alacritty ya separa núcleo/config así, Rio lleva el patrón al extremo con ~15 crates.

1. `monkeyshell_vt` — núcleo VT vendoreado de `alacritty_terminal` 0.25.1, parches locales documentados.
2. `monkeyshell_config` — parseo/schema TOML + validación, hot-reload.
3. `monkeyshell_renderer` — wgpu + glyphon, grid→glifos.
4. `monkeyshell_pty` — spawn de shell/PTY.
5. `monkeyshell_panel` — integración panel lateral con Claude Code CLI (proceso externo, streaming).
6. `monkeyshell` (binario) — winit + ensamblado de todo lo anterior, modelo de tabs/splits, quick-terminal, hotkeys.

## Queda para el builder (detalle menor, no cambia el diseño)

- Esquema TOML final (nombres de claves) — mientras sea coherente y documentado.
- Atajo exacto para "mandar block a Claude" — cualquier combinación libre que no choque con las ya usadas por GNOME/zsh sirve.
- Punto exacto de corte para decidir si hace falta caer a `smithay-client-toolkit` por temas de teclado/IME (criterio: si acentos/ñ/dead-keys fallan en pruebas reales con winit).

## Deuda técnica aceptada conscientemente (revisión final #2, post Task 13)

- **Caché interna de glifos de `glyphon`** (no la nuestra, la de la librería): si se reciclara un id de nuestra caché (`GLYPH_CACHE_CAPACITY`, hoy 16384) para un carácter distinto que rasterice al mismo ancho/alto en píxeles, `glyphon` podría servir el bitmap viejo en vez de rasterizar el nuevo (su propia `LruCache` interna indexa por `(id, width, height, bins)`, no por contenido). Con la capacidad subida a 16384 hace falta tener esa cantidad de glifos *distintos* activos a la vez para que el reciclaje de ids siquiera empiece — fuera del alcance de uso diario real (shell, editores, TUIs), solo sería alcanzable con volúmenes sostenidos de Unicode/CJK muy por encima de lo normal. Arreglo completo requeriría invalidar la entrada específica del atlas de `glyphon` al reciclar (API no expuesta en 0.12.0) o evitar reciclar ids del todo (no viable con el tipo `u16` que usa `glyphon`). Aceptado así, no bloqueante.
- **Limpieza de entorno en el hijo del fork** (`monkeyshell_pty`): el cálculo de qué variables borrar ya se hace en el padre antes de `forkpty` (cierra el panic original con `vars()` sobre entorno no-UTF8), pero las llamadas `set_var`/`remove_var` en sí todavía se ejecutan en el hijo después del fork — técnicamente no están garantizadas como async-signal-safe por POSIX, aunque es la misma práctica común a casi cualquier programa que hace fork+exec. Arreglo completo: construir el `envp` entero en el padre y usar `execve` directo, sin tocar el entorno en el hijo. Aceptado así, riesgo real bajo.
- **`wgpu::SurfaceError::Occluded`**: no dispara un redibujado propio al recuperarse (depende de que algún otro trigger externo — resize, output nuevo del pty, scroll — pida el siguiente frame). Aceptable, la ventana no queda nunca permanentemente congelada por esto en uso real.
- **`execvpe` busca el ejecutable por el `PATH` del proceso llamante (el padre), no por el `envp` que se le pasa** (confirmado en `man execvpe`) — hoy es inofensivo porque `PATH` nunca está en la lista de scrub de `monkeyshell_pty` y el `environ` del hijo en el momento del exec sigue siendo el del padre sin tocar. Trampa latente si alguna vez se agrega `PATH` a la lista de scrub/override: la búsqueda del ejecutable seguiría usando el `PATH` viejo del padre mientras el proceso ya exec'd vería el nuevo — divergencia silenciosa. Documentado acá para no redescubrirlo del modo difícil.
- **Cualquier cambio de selección (Task 17) fuerza `Damage::Full`** (redibuja la grilla entera), no solo las filas afectadas — correcto (el motor vendoreado documenta explícitamente que `Selection` NO forma parte de su damage tracking, hay que diferenciarla aparte) pero más caro de lo estrictamente necesario: el propio comentario upstream sugiere trackear los límites viejo/nuevo de la selección en vez de redibujar todo. Mitigado por el coalescing del event loop (como mucho un redraw completo por tick de `about_to_wait`, no uno por pixel de movimiento del mouse durante un drag) — aceptado así, sin medir en una sesión GPU real con grillas grandes.
- **`WindowEvent::ScaleFactorChanged` (Task 15) lee `window.inner_size()` dentro del propio handler** para recalcular la grilla — en Wayland (el entorno real de Nestor, GNOME/Wayland) ese valor ya refleja el tamaño físico correcto en el momento del evento (confirmado leyendo el source real de winit 0.30.13). En X11/Windows no es así: `inner_size()` devuelve ahí el tamaño físico VIEJO (la corrección real llega después, vía un `WindowEvent::Resized` que winit dispara enseguida en el mismo despacho de evento, antes de cualquier render) — así que en esas dos plataformas `handle_resize` se llama dos veces con tamaños distintos (viejo, luego correcto) en el mismo tick, no "dos veces con el mismo tamaño" como decía el mensaje del commit. No hay pérdida de output ni frame visualmente incorrecto (se autocorrige antes de dibujar), pero la explicación original era imprecisa para esas 2 plataformas. No bloqueante, fuera del target real de este proyecto (Linux/Wayland únicamente, ver Approaches) — documentado por si algún día se agrega soporte a otra plataforma.

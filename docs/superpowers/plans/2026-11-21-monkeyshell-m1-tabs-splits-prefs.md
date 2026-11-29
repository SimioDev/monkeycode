# MonkeyShell M1 — Tabs, splits y preferencias — Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Nestor probó M0+Tasks16-19 en vivo (iconos ok, selección ok, menú contextual ok, bold/underline/dim ok) y pidió explícito lo que falta para reemplazar Terminator de verdad: splits horizontal/vertical, tabs (con botón "+" visible arriba a la izquierda, no solo atajo de teclado), un menú contextual que ofrezca esas acciones (no solo copiar/pegar), y un panel de preferencias para personalizar colores. Además pidió que el diseño/paleta de arranque se parezca al de Ghostty (dice que "se ve bastante bonito").

**Hecho ya, fuera de este plan (parches directos, commits previos):**
- Color de selección feo (azul `#3a5fcd`) → ahora inversión real de fg/bg por celda (commit `db8843d`), coincide con el comportamiento documentado de Ghostty ("selection color is just the inverted window background and foreground" — fuente: `src/config/Config.zig`, doc comment de `selection-background`/`selection-foreground`, leído del source real en GitHub).
- Warning de arboard "Clipboard was dropped very quickly after writing" → el `Clipboard` ahora vive en `App` en vez de crearse y dropearse por cada copy/paste (commit `3b5a35b`).

**Paleta/fuente de arranque tipo Ghostty (va en Task 24, no son valores inventados):** leídos del source real de Ghostty (`raw.githubusercontent.com/ghostty-org/ghostty/main/src/config/Config.zig` y `src/terminal/color.zig`, rama `main`, confirmado hoy 2026-11-21 — puede diferir de un release tag):
- Background `#282C34`, foreground `#FFFFFF` (campos `background`/`foreground` de `Config.zig`).
- Cursor y selección: Ghostty NO tiene un hex fijo para esto — su propio doc comment dice "a default will be chosen" (cursor) y que la selección es la inversión de fg/bg (ya adoptado arriba). No hay valor que copiar ahí más allá del algoritmo.
- Paleta ANSI 0-15 (función `Name.default` en `color.zig`): negro `#1D1F21`, rojo `#CC6666`, verde `#B5BD68`, amarillo `#F0C674`, azul `#81A2BE`, magenta `#B294BB`, cian `#8ABEB7`, blanco `#C5C8C6`, y las 8 variantes "bright" (negro `#666666`, rojo `#D54E53`, verde `#B9CA4A`, amarillo `#E7C547`, azul `#7AA6DA`, magenta `#C397D8`, cian `#70C0B1`, blanco `#EAEAEA`).
- Fuente: Ghostty embebe JetBrains Mono como default. Confirmado instalado en esta máquina como Nerd Font ya patcheado (`fc-list`: familia real `"JetBrainsMono Nerd Font Mono"`) — usar ESE nombre exacto de familia como default de `font_family` (no el genérico `"monospace"`), así los íconos de Task 16 resuelven directo sin pasar por el fallback de búsqueda.

**Architecture:** Esto NO es una feature de un archivo — es el cambio arquitectónico más grande del proyecto hasta ahora: pasar de "1 Pty + 1 Vt" a un árbol de splits anidado por tab, cada hoja con su propio Pty+Vt independiente, más un overlay de preferencias que edita `monkeyshell_config::Config` en caliente. El spec (`docs/2026-11-20-monkeyshell-design.md` líneas 68-89) ya fija los atajos exactos calcados de los defaults reales de Terminator de Nestor (confirmado: su `~/.config/terminator/config` no tiene keybindings custom) — no se inventan atajos nuevos.

**Tech Stack:** mismo stack de M0 (wgpu/glyphon/winit/alacritty_terminal vendoreado). Nada nuevo se agrega — el árbol de splits y el estado de preferencias son estructuras Rust puras (testeables sin GPU), igual que `ContextMenu`/`Vt::Selection` en M0.

**Spec:** `/home/gopenux/Desktop/Projects/personal/monkeyshell/docs/2026-11-20-monkeyshell-design.md` (líneas 68, 84, 89)

## Global Constraints

- Mismas de M0: Linux/Wayland únicamente, sin sudo, licencia Apache-2.0 del vendored intacta, sin comentarios nuevos en el diff, sin atribución IA en commits, `monkeyshell_vt/src/vendored/` nunca se toca.
- **Una sola ventana, siempre** — confirmado por Nestor en el spec: no hay multi-ventana. Tabs y splits viven dentro de la misma ventana wgpu.
- Atajos: calcados de Terminator (`Ctrl+Shift+E` split vertical, `Ctrl+Shift+O` split horizontal, `Ctrl+Shift+W` cerrar pane, `Alt+flechas` mover foco, `Ctrl+Shift+X` zoom de pane, `Ctrl+Shift+G` broadcast, `Ctrl+Shift+T` tab nueva) — remapeables en el TOML pero estos son los defaults, no se cambian.
- Preferencias v1: overlay liviano (mismo mecanismo de quads+texto que el menú contextual), NO un editor de texto libre — nada de widgets de input de texto arbitrario todavía (eso es un plan futuro si hace falta). v1 cubre: tamaño de fuente (+/-), opacidad de fondo (+/-), y colores (fg/bg/selección/cursor) por ciclo entre una paleta curada de swatches — suficiente para que el color de selección sea elegible sin recompilar, sin construir un color-picker completo.
- Cada pane es un Pty+Vt independiente — el event loop de winit debe multiplexar N canales de lectura de Pty sin bloquear el render ni perder backpressure (mismo cuidado que M0 Task 3/6, ahora por N panes).

## Review Focus

- **Resize del árbol de splits:** redimensionar la ventana (o hacer zoom de un pane) debe recalcular el rect de CADA pane en el árbol y llamar `Pty::resize` en cada uno — un pane con rect viejo deja su shell dibujando con filas/columnas equivocadas (mismo bug de M0 Task 3, ahora multiplicado por N).
- **Cierre de un pane/tab con proceso hijo vivo:** cerrar un pane (`Ctrl+Shift+W`) debe matar/soltar su Pty sin crashear ni dejar zombies (reusar el fix de `try_wait()` ya hecho en M0 para el pane que se cierra específicamente, no solo el último).
- **Foco y routing de input:** con N panes visibles, teclado y mouse deben ir SOLO al pane con foco (o al pane bajo el cursor para el mouse) — nunca a los N a la vez salvo que `broadcast` esté explícitamente activado.
- **Último pane de un tab se cierra → ¿qué pasa con el tab?** y **último tab se cierra → ¿la app se cierra?** — casos borde que un árbol de splits mal diseñado deja sin definir.
- **Preferencias que no rompen el render en vivo:** cambiar un color en el overlay debe reflejarse inmediatamente en el frame siguiente sin reiniciar la app, y guardar a disco no debe dejar el TOML corrupto si la app crashea a mitad de escritura (write-to-temp + rename, no overwrite directo).

---

### Task 20: Modelo de paneles — árbol de splits + sesión por pane (núcleo, sin GPU)

**Contexto:** Hoy `App` en `monkeyshell/src/main.rs` tiene exactamente un `Pty` y un `Vt`. Este task reemplaza eso por una estructura de árbol: cada `Tab` tiene una raíz `SplitNode` (`Leaf(PaneId)` o `Split{orientation, children: Vec<(SplitNode, ratio)>}`), y cada `PaneId` resuelve a una `Pane` real (su propio `Pty` + `Vt` + estado de scroll/selección — reusar los tipos ya existentes de `monkeyshell_vt`, no duplicarlos). Es lógica pura: construir el árbol, calcular rects de pixel para cada hoja dado un rect de ventana, navegar entre paneles (`Alt+flechas`), es TODO testeable sin ventana real.

**Files:**
- Create: `monkeyshell/src/layout.rs` (árbol `SplitNode`, `split()`/`close()`/`navigate()`/`compute_rects(window_rect) -> HashMap<PaneId, PixelRect>`, zoom de pane — toggle que colapsa el árbol visualmente a 1 pane sin perder el resto)
- Create: `monkeyshell/src/session.rs` (`Pane` = `Pty` + `Vt` + estado por-pane que hoy vive en `App` — scroll, selección, cursor de mouse; `PaneId` newtype; `Tab` = nombre + `SplitNode` root + `Vec<PaneId>`)
- Modify: `monkeyshell/src/main.rs` (reemplazar el `Pty`/`Vt` únicos de `App` por `Vec<Tab>` + `active_tab: usize` + mapa `PaneId -> Pane`; esto toca mucho del archivo — es el core de la task)

**Steps:**
- [ ] Step 1: `SplitNode` enum + `compute_rects` — dado un rect de ventana y el árbol, devuelve el rect exacto de cada hoja (split horizontal = cortar por Y, vertical = cortar por X, ratios configurables, default 50/50). Tests: árbol de 1 hoja (todo el rect), split simple 2 hojas, split anidado 3 hojas (split vertical con un hijo que a su vez es split horizontal), ratios no-50/50.
- [ ] Step 2: `split()` — reemplaza una hoja por un `Split` con 2 hijos (la hoja original + un pane nuevo), el nuevo pane queda con foco. `close()` — quita una hoja del árbol; si el padre queda con 1 solo hijo, el padre se colapsa a ese hijo (no dejar `Split` con 1 hijo colgando). Tests: split de hoja única, split de una hoja ya anidada, close que colapsa correctamente, close del único pane de un tab (el tab queda vacío — decidir y testear qué hace `App` con eso: cierra el tab, y si era el último tab, cierra la app — igual que Terminator).
- [ ] Step 3: `navigate(direction)` — mover el foco al pane vecino más cercano en esa dirección usando los rects ya calculados (comparar centros/bordes de rect, no la estructura del árbol — así "arriba" funciona aunque el vecino esté en otra rama del árbol). Tests: layout en grid 2x2, navegar en las 4 direcciones desde cada pane, incluyendo bordes (no hay vecino, el foco no cambia).
- [ ] Step 4: zoom de pane — toggle que hace que `compute_rects` devuelva el rect completo de la ventana para el pane zoomeado y nada para el resto (sin alterar el árbol real, es puramente de presentación). Test: zoom activo ignora el árbol para el cálculo de rects, zoom off restaura los rects normales.
- [ ] Step 5: `Pane`/`Tab`/`PaneId` en `session.rs` — mover a `Pane` el estado por-sesión que hoy es campo directo de `App` (scroll_accumulator, mouse_button_down, last_click, selección en curso, etc. — leer `main.rs` actual antes de decidir el corte exacto). Spawnear/cerrar un `Pty` real por pane (reusar `monkeyshell_pty::Pty::spawn`).
- [ ] Step 6: cablear `App` para sostener `Vec<Tab>` + mapa de panes, con un solo tab/pane al arrancar (debe verse y comportarse IDÉNTICO a hoy para el caso de 1 tab/1 pane — este task no cambia UX todavía, solo la estructura interna).
- [ ] Step 7: `cargo test --workspace`, `cargo clippy --workspace --all-targets -- -D warnings`, commit(s).

**Nota de secuencia:** foundational — todo lo demás de este plan depende de esto. Se despacha en worktree aislado EN PARALELO con Task 24 (preferencias, no toca paneles ni main.rs layout) — cero solapamiento de archivos entre ambas.

---

### Task 21: Renderer multi-pane + barra de tabs

**Contexto:** `Renderer::render()` hoy asume una sola grilla ocupando toda la superficie. Con Task 20 hecho, necesita dibujar N grillas en N rects distintos (uno por hoja del árbol), una línea divisoria entre paneles adyacentes, y una barra de tabs arriba (nombre de cada tab, resaltado el activo, click-target por tab).

**Files:**
- Modify: `monkeyshell_renderer/src/lib.rs` (generalizar `render()`/`build_row` para aceptar una lista de `(PixelRect, &[Cell], cursor_pos)` en vez de una sola grilla; nueva función de dibujo de línea divisoria entre rects adyacentes — un quad delgado, mismo mecanismo que el subrayado; `TabBarView` análogo a `ContextMenuView` — lista de labels + rect de cada tab + cuál está activo + un rect fijo de botón "+" al extremo izquierdo de la barra, pedido explícito de Nestor — mismo look que el resto de la barra, icono `+` simple vía `CustomGlyph` o un quad en forma de cruz si no hay glifo confiable)
- Modify: `monkeyshell/src/main.rs` (reservar la franja superior de la ventana para la barra de tabs al calcular el rect disponible para `compute_rects` de Task 20)

**Steps:**
- [ ] Step 1: generalizar la firma de render para N paneles — cada uno con su propio `cell_width`/`cell_height` derivados de su rect (el tamaño de fuente es el mismo en todos, pero filas/columnas por pane dependen de su rect — confirmar que esto no rompe el truco de NDC de M0 Task 12, que asumía una sola superficie completa).
- [ ] Step 2: línea divisoria — quad de 1-2px entre dos rects adyacentes, color tomado de un nuevo campo de `Theme` (`divider_color` o similar, default gris sutil).
- [ ] Step 3: `TabBarView` + su dibujo — franja superior, ancho de cada tab proporcional al label (reusar `glyph_id_for_char`/`CustomGlyph` ya existente), tab activo con fondo distinto.
- [ ] Step 4: hit-testing de tab bar (dado un click en pixel (x,y), ¿qué tab index es, o es el botón "+" de la izquierda? — análogo a `resolve_context_menu_action` de Task 18) y de qué pane cae bajo un punto dado (para rutear mouse al pane correcto) — funciones puras, testeables sin GPU.
- [ ] Step 5: tests — N rects no solapados se dibujan cada uno con su propia grilla sin interferir (verificar vía los `QuadInstance`/glyphs emitidos, mismo patrón que los tests existentes de `build_row`/menú), hit-testing de tabs y de panes con casos borde (click en el borde exacto, click fuera de todo).
- [ ] Step 6: `cargo test --workspace`, `cargo clippy --workspace --all-targets -- -D warnings`, commit(s).

**Nota de secuencia:** depende de Task 20 (usa sus tipos de rect/árbol). Va sola, no paralela — es la única task de esta ronda que toca `monkeyshell_renderer/src/lib.rs`.

---

### Task 22: Wiring de atajos, foco y event loop multi-pane

**Contexto:** Con el árbol (Task 20) y el render (Task 21) listos, falta la parte de `main.rs` que realmente usa todo esto: atajos de teclado para split/cerrar/navegar/zoom/tab nueva, mouse ruteado al pane bajo el cursor, y el event loop leyendo de N Ptys sin bloquear.

**Files:**
- Modify: `monkeyshell/src/main.rs` (handler de teclado: `Ctrl+Shift+E`/`Ctrl+Shift+O` split, `Ctrl+Shift+W` cerrar pane/tab, `Alt+flechas` navegar, `Ctrl+Shift+X` zoom, `Ctrl+Shift+T` tab nueva, `Ctrl+Shift+G` toggle broadcast; mouse: click/scroll/selección van al pane bajo el cursor, no al pane con foco de teclado si son distintos — igual que Terminator; lectura de Ptys: una forma de multiplexar N lectores sin un hilo por pane que crezca sin límite — evaluar `mio`/poll manual vs N hilos con un canal compartido, decidir con criterio y documentar la elección, no asumir la primera opción)
- Modify: `monkeyshell_pty/src/lib.rs` SOLO si hace falta exponer algo nuevo para multiplexar (ej. un fd pollable) — no se asume sin confirmar contra el código real de `Pty`.

**Steps:**
- [ ] Step 1: investigar contra el código real de `monkeyshell_pty::Pty` cómo está armada la lectura hoy (hilo propio + canal, según el resumen de M0) y decidir cómo escala a N — confirmar antes de prometer, documentar la decisión igual que se hizo con el overlay de menú en M0 Task 18.
- [ ] Step 2: atajos de split/cerrar/navegar/zoom/tab nueva cableados a las funciones puras de Task 20.
- [ ] Step 3: routing de mouse (click/scroll/drag-selección) al pane bajo el cursor usando el hit-testing de Task 21; click en el botón "+" de la tab bar hace lo mismo que `Ctrl+Shift+T`; click en una tab existente la activa.
- [ ] Step 4: broadcast (`Ctrl+Shift+G`) — toggle que manda el mismo input de teclado a todos los panes del tab activo (o a un grupo seleccionado — v1 puede ser "todos los panes del tab activo", sin selección fina de grupo, documentar el recorte).
- [ ] Step 5: tests donde sea posible sin ventana real (ej. qué pane recibe un evento de teclado dado el estado de foco) — lo que de verdad necesita GPU/ventana queda para verificación manual de Nestor.
- [ ] Step 6: `cargo test --workspace`, `cargo clippy --workspace --all-targets -- -D warnings`, commit(s).
- [ ] Step 7: verificación manual (Nestor, pendiente): split horizontal/vertical, cerrar un pane sin matar los demás, navegar con Alt+flechas, zoom, tab nueva, broadcast.

**Nota de secuencia:** depende de Task 20 y Task 21, en ese orden. No paraleliza con nada más de esta ronda.

---

### Task 23: Menú contextual — agregar split/tabs/preferencias

**Contexto:** El menú contextual de M0 Task 18 hoy solo tiene Copiar/Pegar/Seleccionar todo/Limpiar scrollback. Con Task 22 y Task 24 reales, se agregan los ítems que Nestor pidió explícitamente: Split Horizontal, Split Vertical, Cerrar Pane, Tab Nueva, Preferencias.

**2 bugs reales reportados por Nestor en vivo, confirmados leyendo el código (no hipótesis):**
- **Se abre para cualquier lado sin mirar el borde de la ventana.** `build_context_menu()`/`open_or_reposition_context_menu()` en `monkeyshell/src/main.rs` anclan el menú siempre con la esquina superior-izquierda en el punto del click, sin recibir NUNCA el ancho/alto de la ventana — cerca del borde derecho/inferior el menú queda cortado o se dibuja saliéndose. Arreglo: pasar `surface_width`/`surface_height` (ya los tiene `App` para el render) a `build_context_menu`, y si el menú no entra hacia la derecha/abajo desde el punto de click, anclar la esquina opuesta correspondiente (mismo patrón que usan GTK/los menús de Terminator: flip automático según de qué lado sobra espacio).
- **"Muy simple y feo".** Hoy es un rectángulo gris plano (`MENU_BACKGROUND = #222222`) sin separación visual entre grupos de ítems, sin padding perceptible más allá del alto de fila, sin ningún borde/sombra. Mejorar: separador real entre grupos (ya planeado abajo), padding horizontal visible antes del texto (hoy a confirmar si existe), y considerar un borde sutil de 1px más claro que el fondo para que no se confunda con el contenido de la terminal detrás.

**Files:**
- Modify: `monkeyshell/src/main.rs` (`MenuAction` enum + `context_menu_actions()` — agregar las variantes nuevas con separador visual antes del grupo de paneles, llamar a las funciones reales de Task 22/24, no simular nada; `build_context_menu()`/`open_or_reposition_context_menu()` — agregar bounds-aware flip)
- Modify: `monkeyshell_renderer/src/lib.rs` (`build_context_menu_render`/dibujo del menú — separador, padding, borde sutil)

**Steps:**
- [ ] Step 1: extender `MenuAction` y su resolución a acción real.
- [ ] Step 2: separador visual en el renderer del menú entre el grupo de edición (copiar/pegar/etc.) y el grupo de paneles/preferencias (línea delgada, mismo mecanismo que el divisor de panes de Task 21 si aplica, o un quad simple).
- [ ] Step 3: bounds-aware positioning — flip horizontal/vertical cuando el menú no entra completo desde el punto de click hasta el borde de la ventana; tests puros (dado un rect de ventana y un punto de click cerca de cada borde, el menú resultante queda completamente dentro).
- [ ] Step 4: pulido visual — borde sutil + padding, confirmar que no rompe el hit-testing existente (los tests de `context_menu_hit_test` siguen asumiendo las mismas coordenadas de `item_width`/`item_height`, ajustar si el padding cambia esos números).
- [ ] Step 5: tests de la lista de acciones (qué ítems aparecen y en qué orden, con/sin selección activa — mismo patrón que los tests ya existentes de `context_menu_actions`).
- [ ] Step 6: `cargo test --workspace`, `cargo clippy --workspace --all-targets -- -D warnings`, commit.
- [ ] Step 7: verificación manual (Nestor, pendiente): cada ítem nuevo del menú hace lo que dice, el menú nunca se corta cerca de ningún borde, se ve mejor.

**Nota de secuencia:** depende de Task 22 (acciones de pane) y Task 24 (acción de preferencias) — va al final.

---

### Task 24: Overlay de preferencias — colores, fuente, opacidad, editable en caliente

**Contexto:** Pedido explícito de Nestor tras ver el azul feo del color de selección (ya arreglado a gris neutro como parche, commit `f16c25f`, pero sigue hardcodeado). Esta task da una forma real de cambiarlo sin recompilar: overlay liviano (mismo mecanismo de quads+texto que el menú contextual de Task 18) con una lista de propiedades editables.

**Files:**
- Modify: `monkeyshell_config/src/lib.rs` (extender `Theme` con `selection_background: Rgb`, `cursor_color: Rgb` — hoy el cursor se pinta por swap de inverse, confirmar si necesita color propio o reusa fg/bg antes de prometerlo; agregar `Config::save(&self, path: &Path) -> io::Result<()>` con write-to-temp-then-rename, nunca overwrite directo del archivo real)
- Create: `monkeyshell_renderer/src/lib.rs` → `PreferencesView` + su dibujo (overlay centrado, lista de filas "propiedad: valor actual", fila resaltada bajo el cursor, +/- o ciclo de swatch por fila)
- Modify: `monkeyshell_vt/src/lib.rs` (reemplazar la paleta Tango hardcodeada de `named_color()` por la paleta real de Ghostty citada arriba — mismo mecanismo, solo cambian los 16 valores hex)
- Modify: `monkeyshell_config/src/lib.rs` (defaults de `Theme`/`RawTheme`: background `#282C34`, foreground `#FFFFFF`, `font_family` default `"JetBrainsMono Nerd Font Mono"` en vez de `"monospace"` — confirmar contra `resolve_family` en el renderer que si esa familia exacta no está instalada en otra máquina, sigue cayendo al fallback genérico ya existente, sin romper nada ahí)
- Modify: `monkeyshell/src/main.rs` (estado `preferences_open: Option<PreferencesOverlay>`, atajo para abrir — vía el nuevo ítem del menú contextual de Task 23 y/o un atajo directo — aplicar cambios en vivo al `Config` en memoria de `App` + persistir a disco en cada cambio o al cerrar el overlay, decidir y documentar cuál)

**Steps:**
- [ ] Step 1: extender `Theme`/`RawTheme`/parseo TOML con los campos nuevos, defaults sensatos (selection = el gris ya elegido, cursor = el comportamiento actual si no necesita campo propio).
- [ ] Step 2: `Config::save()` — serializar a TOML (usar el mismo crate `toml` ya en el workspace) y escribir con patrón seguro (archivo temporal + rename atómico) para no corromper el TOML si la app muere a mitad de escritura.
- [ ] Step 3: `PreferencesView` — estructura pura (filas, cuál está resaltada, valor actual de cada una) + su dibujo reusando quads/texto existentes.
- [ ] Step 4: navegación del overlay (flechas arriba/abajo entre filas, flechas izq/der o Enter para ciclar el valor de la fila resaltada, Escape para cerrar) — análogo al hit-testing ya hecho para el menú contextual.
- [ ] Step 5: aplicar en vivo — cambiar un valor debe reflejarse en el frame siguiente sin reiniciar la app (mismo path de invalidación de `resize()`/`reconfigure()` si el cambio afecta layout, ej. tamaño de fuente).
- [ ] Step 6: tests — ciclo de valores por fila, serialización/deserialización TOML redondo (save → load_or_default → mismos valores), `save()` no corrompe un archivo existente si se interrumpe a mitad (simular con un path no escribible, confirmar que no se pierde el archivo original).
- [ ] Step 7: `cargo test --workspace`, `cargo clippy --workspace --all-targets -- -D warnings`, commit(s).
- [ ] Step 8: verificación manual (Nestor, pendiente): abrir preferencias, cambiar color de selección y de fondo, confirmar que persiste al reiniciar la app.

**Nota de secuencia:** independiente de Task 20 en los hechos (no toca paneles/splits ni el árbol de `main.rs` layout) — se despacha en worktree aislado EN PARALELO con Task 20.

---

### Task 25: título de ventana real (OSC 0/1/2)

**Contexto:** Nestor preguntó qué más falta; encontré esto investigando (no pedido explícito, gap real): hoy no hay ningún manejo de OSC 0/1/2 (`\x1b]0;texto\x07` etc.) — el shell/programas que corren adentro (zsh+starship, vim, btop) nunca pueden ponerle título a la ventana, y cuando lleguen las tabs (Task 21) cada una se vería "Tab 1/2/3" sin nombre real, a diferencia de Terminator que muestra cwd/comando corriendo.

**Files:**
- Modify: `monkeyshell_vt/src/lib.rs` (el `Handler` de `vte` ya expone callbacks de OSC — confirmar contra el trait real cuál es (`set_title`/similar) antes de prometerlo; exponer `Vt::title() -> Option<&str>` que devuelve el último título seteado, `None` si nunca se seteó uno)
- Modify: `monkeyshell/src/main.rs` (cuando el título cambia, `Window::set_title()`; con tabs ya en el árbol de Task 20, el título también alimenta el label de esa tab específica — un pane por tab por ahora, Task 21 lo usa)

**Steps:**
- [x] Step 1: confirmar contra el trait `Handler` real de `vte::ansi` qué callback(s) de título existen (pueden ser 1 o 2 según OSC 0 vs 1 vs 2 — icon name vs window title) y qué tan fino vale la pena distinguirlos.
- [x] Step 2: wrapper en `Vt` (mismo patrón que el resto del wrapper — nunca exponer tipos vendoreados).
- [x] Step 3: aplicar a `Window::set_title()` cuando cambia, y al label de la tab del pane que lo originó.
- [x] Step 4: tests — feed de la secuencia OSC real produce el título esperado, sin título seteado da default razonable ("MonkeyShell" o el shell, decidir con criterio).
- [x] Step 5: `cargo test --workspace`, `cargo clippy --workspace --all-targets -- -D warnings`, commit.
- [ ] Step 6: verificación manual (Nestor, pendiente): `cd` a un directorio, confirmar que el título/tab refleja algo real si el shell lo reporta (starship no setea título de ventana por defecto en zsh salvo que esté configurado — puede que el resultado visible dependa de su config, no asumir que se ve solo).

**Nota de secuencia:** depende de Task 20 (ya mergeada) para el concepto de tab; el label visual en pantalla espera a Task 21, pero el wrapper de `Vt`/`Window::set_title()` es independiente y se puede hacer ya.

---

### Task 26: forma del cursor (DECSCUSR)

**Contexto:** gap real encontrado (no pedido explícito): no hay soporte de DECSCUSR — vim y otros programas cambian la forma del cursor por modo (bloque en normal, barra en insert) y hoy no pasa nada, siempre el mismo cursor.

**Files:**
- Modify: `monkeyshell_vt/src/lib.rs` (el motor vendoreado de `alacritty_terminal` ya trackea esto internamente — confirmar el tipo real, ej. `CursorShape`/`CursorStyle` en `term::`, antes de prometer la forma exacta de exponerlo; `Vt::cursor_shape() -> CursorShapeKind` con variantes propias Block/Beam/Underline, nunca el tipo vendoreado)
- Modify: `monkeyshell_renderer/src/lib.rs` (dibujar el cursor según la forma: Block ya existe, Beam = quad angosto a la izquierda de la celda, Underline = quad fino abajo, mismo mecanismo que ya usa el subrayado de Task 19)

**Steps:**
- [x] Step 1: confirmar contra el source vendoreado real qué tipo trackea la forma de cursor y si DECSCUSR ya actualiza ese estado sin cambios (probable, es parsing estándar de `vte`) o si falta cablear algo.
- [x] Step 2: wrapper en `Vt` + pintar las 3 formas en el renderer.
- [x] Step 3: tests — feed de la secuencia DECSCUSR real para cada forma, el renderer dibuja el quad correcto por forma.
- [x] Step 4: `cargo test --workspace`, `cargo clippy --workspace --all-targets -- -D warnings`, commit.
- [ ] Step 5: verificación manual (Nestor, pendiente): abrir `vim`, cambiar entre modo normal/insert, confirmar que el cursor cambia de forma.

**Nota de secuencia:** independiente de todo lo demás de este plan — toca `build_row`/el pintado de cursor, zona de código distinta a la de selección/dim/underline ya existentes. Candidata a correr en paralelo con Task 27/28 (misma familia de cambios chicos en VT+renderer), evaluar colisión de archivo al momento de despachar.

---

### Task 27: itálica y tachado

**Contexto:** gap real encontrado — Task 19 ya cubrió bold/underline/dim/hidden, pero el motor vendoreado también trackea `Flags::ITALIC`, `Flags::BOLD_ITALIC` y `Flags::STRIKEOUT` (confirmado en Task 19, nunca pintados). Itálica se usa en ayuda de comandos/manpages/algunos prompts; tachado en diffs y algunos linters.

**Files:**
- Modify: `monkeyshell_vt/src/lib.rs` (agregar `Cell.italic`/`Cell.strikeout`, mismo patrón que `bold`/`underline`)
- Modify: `monkeyshell_renderer/src/lib.rs` (itálica vía `glyphon::Attrs::style(Style::Italic)` si `cosmic-text`/`fontdb` resuelve una variante itálica real de la familia activa — confirmar antes de prometer, mismo criterio que bold en Task 19, degradar con sentido si no hay variante; tachado = quad fino a media altura de la celda, mismo mecanismo que el subrayado)

**Steps:**
- [ ] Step 1: confirmar que `glyphon::Attrs`/`cosmic-text` resuelven itálica real para la familia default (JetBrainsMono Nerd Font, de Task 24) antes de prometer que se ve distinto del texto normal.
- [ ] Step 2: exponer flags en `Cell`.
- [ ] Step 3: pintar itálica (weight+style combinados con bold si ambos aplican — BOLD_ITALIC existe como flag separado en el motor, confirmar si hay que distinguirlo o alcanza con componer bold+italic por separado).
- [ ] Step 4: pintar tachado.
- [ ] Step 5: tests — mismo patrón que Task 19 (celda con cada flag produce el atributo esperado, compone bien con selección/inverse/cursor).
- [ ] Step 6: `cargo test --workspace`, `cargo clippy --workspace --all-targets -- -D warnings`, commit.
- [ ] Step 7: verificación manual (Nestor, pendiente): algo que use itálica real (ej. `git log --format='%an %ad' --date=relative` no sirve, buscar un ejemplo real — `man` con `less` suele mostrarla en los títulos de sección vía `\x1b[3m`).

**Nota de secuencia:** independiente, misma familia que Task 26 — evaluar colisión de archivo al despachar (ambas tocan `build_row`, posible choque si corren exactamente en paralelo sin coordinación).

---

### Task 28: bell visual

**Contexto:** gap real encontrado — el BEL (`\x07`) se ignora del todo hoy. Terminator/la mayoría de terminales modernos hacen un flash visual breve en vez de sonido (menos molesto, Nestor no pidió sonido).

**Files:**
- Modify: `monkeyshell_vt/src/lib.rs` (`Vt::bell_rung() -> bool` — flag que se prende en el callback de BEL del `Handler` vendoreado y se resetea al leerlo, mismo patrón que `damaged_lines`/`reset_damage` de Task 12)
- Modify: `monkeyshell/src/main.rs`/`monkeyshell_renderer/src/lib.rs` (al detectar el flag, flash breve — invertir brevemente el fondo de toda la ventana por ~100-150ms, mismo mecanismo de quad que ya existe, sin nuevo estado de animación complejo: guardar un `Instant` de cuándo sonó y comparar contra "ahora" en cada frame mientras dibuja)

**Steps:**
- [x] Step 1: confirmar el callback real de BEL en el trait `Handler` de `vte::ansi` (debería ser directo, `vte` ya lo parsea).
- [x] Step 2: wrapper en `Vt`.
- [x] Step 3: flash visual en el renderer/main con un timer simple, sin crear un sistema de animación nuevo para esto.
- [x] Step 4: tests — feed de BEL prende el flag, se resetea al leerlo; lógica pura del timer (dado un `Instant` de inicio y "ahora", ¿sigue activo el flash?) testeable sin GPU.
- [x] Step 5: `cargo test --workspace`, `cargo clippy --workspace --all-targets -- -D warnings`, commit.
- [ ] Step 6: verificación manual (Nestor, pendiente): `echo -e '\a'` o un comando que falle con bell audible configurado en el shell, confirmar el flash.

**Nota de secuencia:** independiente, la más chica de las 4 nuevas — buena candidata para ir sola si hay que evitar sumar más agentes en paralelo sobre el mismo archivo.

**Nota de implementación (desviaciones del texto original del plan, pedidas explícitamente por Nestor en la task):** el flash es por panel (el rect en pantalla de ese pane específico), no de toda la ventana — necesario porque ya existe multi-pane real (Task 20-24) y el plan se escribió antes de confirmar ese detalle. El flag no se engancha al trait `Handler` directo (ese impl vive en `vendored/term/mod.rs`, prohibido tocar); se engancha vía `EventListener` (el canal que el propio `Handler::bell()` vendoreado ya usa para avisar `Event::Bell`), con un `Rc<Cell<bool>>` compartido entre el `Term` y el `Vt` que lo envuelve.

---

### Task 29: suite de benchmarks de rendimiento (pedido explícito de Nestor)

**Contexto:** Nestor pidió medir qué tan optimizado está esto realmente, no solo "se siente rápido". Benchmarks reales con `criterion` (agregar como dev-dependency donde haga falta), sobre el estado actual de `main` (post Task 20+24) como baseline — correrlos de nuevo después de Task 21-23 para ver el costo real de multi-pane.

**Files:**
- Create: `monkeyshell_renderer/benches/render.rs` (tiempo de `build_row` para una fila típica de 80/120/200 columnas, con y sin glyph cache en frío vs caliente, con selección/bold/underline/dim activos vs celda plana)
- Create: `monkeyshell_vt/benches/feed.rs` (throughput de `Vt::feed` — bytes/segundo parseando un dump real grande, ej. salida de `yes`/`cat` de un archivo de varios MB, y un dump con muchos códigos SGR como `git diff --color` para medir el costo real de parsing con atributos)
- Create: `monkeyshell_pty/benches/spawn.rs` o un bench simple de latencia real: tiempo entre escribir un comando al Pty y que su output completo aparezca parseado en el Vt (round-trip real con shell, no sintético)

**Steps:**
- [ ] Step 1: agregar `criterion` como dev-dependency en los crates que lo necesiten.
- [ ] Step 2: bench de `build_row` (renderer) — reportar ns/fila a distintos anchos de columna y con distintas combinaciones de atributos.
- [ ] Step 3: bench de `Vt::feed` (vt) — reportar throughput (MB/s) con texto plano vs con SGR denso.
- [ ] Step 4: bench de latencia real PTY→VT (round-trip con shell real, ya hay precedente de esto en los tests e2e — reusar ese patrón, no inventar uno nuevo).
- [ ] Step 5: correr todos, guardar los números en un reporte (`docs/2026-11-21-monkeyshell-perf-baseline.md` o similar) con metodología (máquina, condiciones) y comparación honesta contra qué sería razonable esperar (ej. Alacritty/Kitty publican sus propios números de referencia en benchmarks públicos — si hay algo comparable citar la fuente, si no, no inventar un número de comparación).
- [ ] Step 6: `cargo test --workspace`, `cargo clippy --workspace --all-targets -- -D warnings` (los benches no deben romper nada existente), commit.

**Nota de secuencia:** independiente de todo lo demás — mide el estado actual de `main`, no bloquea ni depende de Task 21/22/23/25-28. Buena candidata para correr en paralelo con cualquier otra cosa.

### Task 30: indicador visual de foco + tabs que reparten el ancho (pedido explícito, probado en vivo tras Task 22)

**Contexto:** Nestor confirmó en vivo que splits/tabs ya funcionan (Task 22). 2 pedidos de pulido:
- **Sin indicador de qué panel tiene el foco.** Con 2+ paneles reales ahora visibles (gracias a Task 22), no hay forma visual de saber cuál recibe el teclado — confirmado en el código, `render_panel_into_cache`/`PanelView` no llevan ningún flag de "este es el panel con foco" ni el renderer dibuja nada distinto para él.
- **Las tabs no reparten el ancho de la barra.** Confirmado en el código: cada tab mide `label.chars().count() as f32 * cell_width + cell_width` (misma fórmula que `context_menu_width`), nunca considera el ancho total disponible de la barra — con pocas tabs quedan angostas y difíciles de clickear, a diferencia de Terminator (reparte el ancho sobrante entre las tabs existentes).

**Files:**
- Modify: `monkeyshell_renderer/src/lib.rs` (`PanelView` — agregar `focused: bool`; su dibujo — borde de 2px en un color de acento (nuevo campo de `Theme`, ej. `focus_border_color`) en el borde completo del panel cuando `focused`; `TabBarView`/su construcción de anchos — repartir el ancho disponible de la barra (menos el botón "+") entre las N tabs existentes en vez de solo sumar el ancho de cada label; con un mínimo razonable por tab para que un label largo no la deje ilegible, y máximo = el ancho que ya calculaba antes si sobra espacio igual, para no estirar innecesariamente con pocas tabs)
- Modify: `monkeyshell/src/main.rs` (pasar qué pane está enfocado a su `PanelView` al construir la lista de paneles en `redraw()`)
- Modify: `monkeyshell_config/src/lib.rs` (`Theme.focus_border_color`, default razonable — algo con contraste real contra el `divider_color` ya existente de Task 21, para que se note la diferencia entre "borde entre paneles" y "este panel tiene foco")

**Steps:**
- [x] Step 1: `focused: bool` en `PanelView` + borde de foco en el renderer (reusar el mecanismo de quad del divisor de Task 21, 4 quads delgados en los 4 bordes del panel en vez de 1).
- [x] Step 2: reparto de ancho de tabs — función pura `distribute_tab_widths(available_width, label_widths, min_width) -> Vec<f32>` (testeable sin GPU: 1 tab ocupa todo el ancho menos el botón "+", 2 tabs lo reparten mitad y mitad si ambos labels entran, N tabs con un label muy largo no aplastan a las demás por debajo del mínimo).
- [x] Step 3: `Theme.focus_border_color` + default, wireado igual que `divider_color`.
- [x] Step 4: tests — borde de foco solo en el panel correcto quando hay 2+, nunca cuando hay 1 solo panel (no tiene sentido con 1 solo); reparto de ancho con 1/2/3 tabs y con un label desproporcionadamente largo.
- [x] Step 5: `cargo test --workspace`, `cargo clippy --workspace --all-targets -- -D warnings`, commit.
- [ ] Step 6: verificación manual (Nestor, pendiente): split y confirmar que se ve claro cuál panel tiene el foco; abrir 2-3 tabs y confirmar que reparten el espacio como Terminator.

**Nota de secuencia:** independiente en los hechos de Task 23 (menú)/25 (título)/28 (bell) salvo que las 3 tocan zonas de `main.rs`/renderer que pueden solaparse en el merge — despachar después de que esas 3 cierren para no multiplicar conflictos de 4 agentes simultáneos sobre el mismo archivo.

### Task 31: tabs se superponen/ilegibles con muchas tabs abiertas (bug real reportado en vivo)

**Contexto:** Nestor abrió varias tabs y el texto de unas se sobreescribe con el de otras — ilegible. Causa real: `distribute_tab_widths` (Task 30) tiene un piso (`min_tab_width`) pero NADA impide que la suma de pisos de N tabs supere el ancho real de la barra — y ni el cálculo de ancho ni el dibujo de glifos de cada tab clampean el texto a su propio rect. Con pocas tabs nunca se nota (sobra espacio), con muchas sí.

**Files:**
- Modify: `monkeyshell_renderer/src/lib.rs` (dibujo de la barra de tabs — clampear los glifos de cada label a su propio rect asignado, igual mecanismo que ya existe para excluir glifos de terminal debajo del menú contextual (`collect_frame_glyphs`/intersección de rects) — nunca debe pintarse un glifo de la tab N más allá del borde derecho de SU rect, pase lo que pase con el ancho)
- Modify: `monkeyshell/src/main.rs` si `distribute_tab_widths`/`build_tab_bar` necesitan un caso límite nuevo (muchas tabs, ancho total de mínimos > ancho de barra) — con criterio: o se permite que las tabs bajen por debajo del `min_tab_width` como último recurso (mejor que superposición), o se trunca el label visualmente (el clamp de glifos de arriba ya lo resuelve sin tocar el cálculo de ancho)

**Steps:**
- [x] Step 1: confirmar el bug reproduciéndolo con un test real (N tabs suficientes para que la suma de `min_tab_width` supere un ancho de barra razonable, confirmar que hoy el test de glifos muestra overlap).
- [x] Step 2: clamp de glifos por tab — ningún glifo de la label de una tab se dibuja fuera de su propio rect asignado (igual que el menú contextual ya hace con el contenido de la terminal debajo).
- [x] Step 3: test de que con muchas tabs (ej. 15) ningún par de tabs adyacentes tiene glifos que se solapen en X.
- [x] Step 4: `cargo test --workspace`, `cargo clippy --workspace --all-targets -- -D warnings`, commit.
- [ ] Step 5: verificación manual (Nestor, pendiente): abrir muchas tabs, confirmar que ya no se ve ilegible (aunque el label quede cortado, nunca superpuesto).

**Nota de secuencia:** independiente de Task 32, zona de código distinta (tab bar vs preferencias) — se despacha en paralelo.

---

### Task 32: preferencias como panel real interactivo (egui) + arreglo real de opacidad en caliente

**Contexto:** Nestor probó el overlay de preferencias de Task 24 y lo encontró insuficiente — pidió explícito algo "como una TUI"/"UI buena", con color picker real, sliders, y ver los cambios en vivo mientras los arrastra — no ciclar swatches con flechas. También reportó que cambiar `background_opacity` al 70% "no sirvió" — esto es un gap YA DOCUMENTADO por el propio implementador de Task 24: la superficie wgpu fija su `alpha_mode` (opaco vs blend) una sola vez en `Renderer::new()` según el valor de arranque, cambiarlo en caliente necesita reconfigurar el pipeline, cosa que nunca se hizo.

**Decisión de arquitectura (investigada antes de prometer, no asumida):** el mecanismo actual de overlays (quads+texto hechos a mano, mismo que el menú contextual) no da sliders arrastrables ni un color picker real sin reinventar un sistema de widgets completo. La alternativa correcta para este proyecto —consistente con la decisión ya tomada en M0 de NO meter GTK por un menú contextual— es `egui` + `egui-wgpu` + `egui-winit`: 100% Rust, se integra directo sobre la misma superficie `wgpu` que ya existe (no es un toolkit C pesado tipo GTK/Qt), y da sliders/color pickers/widgets reales sin trabajo de UI framework propio. Versiones confirmadas compatibles con lo que ya está pineado en este proyecto (`wgpu = "30.0.2"`, `winit = "0.30.13"`, verificado contra los `Cargo.toml` reales publicados, no asumido): `egui = "0.37.0"`, `egui-wgpu = "0.37.0"`, `egui-winit = "0.37.0"` (las 3 van a la misma versión de release). Requiere Rust 1.95+ (ya instalado, confirmado `rustc 1.99.1`).

**Files:**
- Modify: `monkeyshell_renderer/Cargo.toml` (agregar `egui`, `egui-wgpu`, `egui-winit` con las versiones de arriba)
- Modify: `monkeyshell_renderer/src/lib.rs` (un segundo pase de render con `egui-wgpu::Renderer` sobre la misma superficie/device/queue, solo cuando el panel de preferencias está abierto — no agrega costo cuando está cerrado)
- Modify: `monkeyshell/src/main.rs` (reemplazar el estado a mano de `PreferencesView`/navegación por flechas por un `egui::Context` real; forwardear eventos de winit a `egui-winit::State` SOLO mientras el panel está abierto, el resto del tiempo el input sigue yendo directo a la terminal como hoy — confirmar con criterio cómo evitar que egui "robe" inputs cuando está cerrado)
- Modify: `monkeyshell_renderer/src/lib.rs`/`monkeyshell/src/main.rs` (arreglo real de opacidad: cuando `background_opacity` cambia y cruza el umbral opaco↔transparente respecto al valor con el que se creó la superficie, llamar al mismo mecanismo de `reconfigure()` que ya existe para resize — I4 de M0 — en vez de solo actualizar el color de blend)

**Steps:**
- [x] Step 1: agregar las 3 dependencias, confirmar que el workspace sigue compilando con ellas presentes sin usarlas todavía (sanity check de versiones antes de construir encima).
- [x] Step 2: wiring mínimo de `egui-wgpu::Renderer` + `egui-winit::State` coexistiendo con el pipeline de texto/quads ya existente — un panel de preferencias vacío que abre y cierra con `Ctrl+Shift+P` (mismo atajo de hoy), sin widgets todavía, confirmando que no rompe el render normal de la terminal cuando está cerrado.
- [x] Step 3: widgets reales — `egui::Slider` para tamaño de fuente y opacidad (con el rango ya existente `MIN_FONT_SIZE`/`MAX_FONT_SIZE`/0.0-1.0), `egui::color_picker::color_edit_button_srgb` (o el widget real equivalente de la versión 0.37 — confirmar el nombre exacto en esa versión antes de prometerlo) para foreground/background/selection/divider/focus_border — cada cambio llama EN VIVO a las mismas funciones ya existentes de Task 24 (`apply_colors_change`/`apply_font_size_change`), no se inventa un camino nuevo de aplicar config.
- [x] Step 4: arreglo de opacidad en caliente — reconfigurar la superficie cuando `background_opacity` cruza el umbral opaco/transparente, reusando `reconfigure()`.
- [x] Step 5: `Config::save()` sigue disparando al cerrar el panel (Escape o click fuera), mismo comportamiento de persistencia atómica que ya existe.
- [x] Step 6: tests — los que sean posibles sin GPU real (ej. la lógica de "cuándo hace falta reconfigurar por cambio de opacidad" como función pura, testeable con solo los 2 valores de opacidad de entrada); lo puramente visual/interactivo de egui queda para verificación manual de Nestor.
- [x] Step 7: `cargo test --workspace`, `cargo clippy --workspace --all-targets -- -D warnings`, commit(s).
- [ ] Step 8: verificación manual (Nestor, pendiente): abrir preferencias, arrastrar el slider de opacidad y ver el cambio en vivo, usar el color picker real para cambiar un color y verlo aplicarse al instante, confirmar que persiste al reabrir la app.

**Nota de secuencia:** independiente de Task 31 en los hechos (zona de código distinta) — se despacha en paralelo. Es la task más grande de esta ronda (dependencia nueva + integración de un segundo framework de render sobre la misma superficie) — mayor riesgo de encontrar algo que el plan no anticipó, aceptado.

## Roadmap más allá de M1 (dirección decidida, sin tasks todavía)

Nestor pidió explícito pensar esto "orientado a cómo el agente usa la terminal hoy" — no solo pulir lo humano. Dirección para un M2 (no se empieza hasta que M1 cierre):

- **OSC 133 / shell integration real ("Blocks" estilo Warp):** requiere un pequeño script para sourcear en `.zshrc` (como ya hacen Warp/WezTerm/Ghostty) que emita marcas antes/después de cada prompt y comando. Esto es la feature de mayor apalancamiento real: separa limpiamente dónde empieza/termina cada comando y su exit code — útil para un humano (navegar comandos, un click para copiar todo el output, resaltar en rojo el que falló) Y para un agente que corra adentro (Claude Code u otro) leyendo el estado del terminal sin tener que adivinar parseando texto crudo. Es además la base real de los puntos 7/8 ya anotados en el design doc (capa Claude, quick-terminal).
- **Protocolo de teclado Kitty (`kitty keyboard protocol`):** varios TUIs/REPLs modernos (incluido Claude Code) lo usan para distinguir teclas que un terminal clásico no puede (ej. Shift+Enter vs Enter). Sin esto, ciertas apps que corran adentro de MonkeyShell van a comportarse peor que en una terminal que sí lo soporta.
- **Capa Claude Code integrada** (ya en el design doc, punto 7): tomar el block activo y pasarlo como contexto a `claude -p`, respuesta en panel lateral — tiene mucho más sentido una vez que existan Blocks (ítem anterior) para saber qué es "el comando activo" de forma confiable.
- **Blur de fondo real (pedido explícito de Nestor, BLOQUEADO por su sistema actual, no por falta de código):** quiere no solo transparencia sino blur del contenido detrás de la ventana (estilo macOS/Windows/KDE). Investigado en vivo, no asumido: el protocolo Wayland estándar para esto (`ext-background-effect-v1`, aceptado en wayland-protocols mayo 2025, impulsado por un dev de KDE) recién lo implementó Mutter en la versión **51** (beta agosto 2026) — confirmado contra la máquina real de Nestor (`gnome-shell --version` → **GNOME Shell 50.1**, una versión atrás). Ningún código de MonkeyShell puede producir blur real si el compositor no lo expone, así que esto queda bloqueado hasta que actualice. Camino real disponible HOY sin tocar MonkeyShell: extensión de GNOME **"Blur my Shell"** (blur por ventana a nivel de shell, independiente de si la app lo soporta). Cuando actualice a GNOME 51+: implementar el bind directo del protocolo vía el handle crudo de Wayland de `winit` (confirmar primero si alguna versión de `winit` para entonces ya lo expone con una API segura antes de bindear el protocolo a mano).

## Self-Review

1. **Cobertura:** cubre los 4 pedidos explícitos de Nestor (splits, tabs, menú contextual más completo, preferencias/colores) + 4 gaps reales encontrados por iniciativa propia tras pedirle que yo decida qué falta (título de ventana, forma de cursor, itálica/tachado, bell) — el color de selección puntual ya se arregló aparte (commit `f16c25f`/`db8843d`), este plan lo vuelve configurable de verdad.
2. **Fuera de alcance de M1 a propósito:** quick-terminal + hotkey global, capa de integración con Claude, OSC 133/Blocks, protocolo de teclado Kitty — dirección decidida para M2 (ver sección de roadmap arriba), no se arrancan hasta que M1 cierre.
3. **Riesgo más alto:** Task 22 (multiplexar N Ptys en el event loop sin bloquear) — es el punto donde "funciona con 1 pane" y "funciona con N paneles reales" pueden divergir; por eso tiene su propio step de investigación antes de prometer diseño.
4. **Proporción:** 5 tasks, cada una con límite de archivo claro; las únicas 2 verdaderamente paralelizables desde el día 1 son Task 20 y Task 24 (no comparten ni un archivo); el resto es cadena por dependencia real de tipos, no por archivo compartido.

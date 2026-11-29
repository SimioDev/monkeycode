# MonkeyShell M2 — Modo agente nativo — Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Nestor pidió explícito pensar qué podría hacer de MonkeyShell algo "que todos los de la competencia quisieran tener" orientado a cómo los agentes de IA usan la terminal hoy. Investigación real hecha antes de proponer nada (no inventado): a noviembre 2026, Warp es un producto cerrado completo de "entorno agéntico"; Mitchell Hashimoto (creador de Ghostty) lanzó **Rex**, una terminal nueva hecha para agentes con un protocolo propio **OSC 7501** (estado de programa: idle/working/done/blocked/error) que **Claude Code ya emite** — Rex es Mac-only/cerrada hoy; **cmux** (Mac-only) expone un socket Unix JSON-RPC para que un agente lea pantalla/mande input/controle otros paneles; **kitty** tiene API de control remoto hace años pero sin nada de estado de agente; Microsoft forkeó Windows Terminal usando el **Agent Client Protocol** (JSON-RPC, el mismo que usa Zed). **Ningún proyecto Linux abierto cubre esto hoy** — es el hueco real.

**Dirección aprobada por Nestor:** las 3 piezas, en este orden — OSC 7501 (rápido, bajo riesgo, interop inmediata), Blocks/OSC 133 (ya estaba en el roadmap M1, es la base de las otras dos), socket de control (la pieza más grande y con más superficie de seguridad, al final).

**Architecture:** Ningún protocolo se inventa de cero sin necesidad — OSC 7501 se adopta tal cual lo publicó Rex (interop real con Claude Code hoy mismo). OSC 133 es el estándar de facto que ya usan Warp/WezTerm/Ghostty/Kitty. El socket de control es la única pieza genuinamente nueva de este proyecto, y se diseña con la superficie de seguridad acotada desde el día 1 (mismo UID, permisos 0600, documentado en el security review ya existente).

**Spec:** este plan + `docs/2026-11-20-monkeyshell-design.md` (puntos 7/8) + `docs/2026-11-21-monkeyshell-security-review.md` (reglas de diseño ya dejadas para features que tocan input/output no confiable).

## Global Constraints

- Mismas de M0/M1: Linux/Wayland únicamente, sin sudo, `monkeyshell_vt/src/vendored/` nunca se toca, cero comentarios nuevos, sin atribución IA en commits, `cargo test --workspace`/`cargo clippy --workspace --all-targets -- -D warnings` limpios siempre, TDD.
- **Ninguna secuencia de escape de un programa que corre adentro (confiable o no) puede ejecutar código, abrir un socket, o cambiar configuración sin que el usuario lo haya habilitado explícitamente.** OSC 7501 solo cambia un indicador visual — nunca dispara una acción con efecto (ya aprendido en la auditoría de seguridad: un programa no confiable nunca debe poder, vía escape sequence, hacer algo más que pintar un color).
- **El socket de control (Task 3) es la pieza de mayor riesgo de este plan.** Debe aceptar conexiones SOLO del mismo usuario (socket Unix con permisos `0600`, verificar UID del peer con `SO_PEERCRED`/`getsockopt` antes de procesar cualquier mensaje) — nunca debe ser alcanzable por otro usuario del sistema ni por la red.

## Review Focus

- **OSC 7501 de un programa no confiable no debe poder hacer nada más que cambiar el indicador visual** — nunca ejecutar, nunca escribir a disco, nunca abrir conexiones.
- **El socket de control debe rechazar cualquier peer que no sea el mismo UID** — confirmado con test real (conectar desde el mismo proceso vs. simular un UID distinto si es posible, o al menos confirmar que el check de `SO_PEERCRED` está ahí y es correcto).
- **Un pane cerrado/un tab cerrado debe limpiar su suscripción del socket de control sin dejar conexiones colgadas ni paneles fantasma reportando estado.**

---

### Task 33: OSC 7501 — indicador de estado de agente por pane

**Contexto:** protocolo real publicado por Rex/Superlogical (Mitchell Hashimoto), confirmado que Claude Code ya lo emite. Formato real (confirmado por investigación, no inventado): `ESC ] 7501 ; state=<valor> ST` donde `<valor>` es uno de `idle`/`working`/`done`/`blocked`/`error` (nombres exactos a reconfirmar contra la especificación real si aparece publicada formalmente antes de implementar — las fuentes consultadas no son 100% consistentes entre sí en los nombres exactos, confirmar antes de prometer el parsing exacto).

**Files:**
- Modify: `monkeyshell_vt/src/lib.rs` (parsear la secuencia OSC 7501 — confirmar primero si `vte`/el motor vendoreado ya la reconoce como un OSC genérico pasable al wrapper, o si hay que agregar el número 7501 a algún lado; exponer `Vt::agent_status() -> AgentStatus` enum propio `Idle | Working | Done | Blocked | Error`, default `Idle` si nunca se emitió nada)
- Modify: `monkeyshell_renderer/src/lib.rs` (indicador visual por panel — un punto de color pequeño en la esquina del panel o en el label de su tab, mismo mecanismo de quad que el resto; color por estado, confirmar con criterio una paleta razonable — ej. gris=idle, azul=working, verde=done, amarillo=blocked, rojo=error)
- Modify: `monkeyshell/src/main.rs` (leer `pane.vt.agent_status()` en `redraw()`, pasarlo a `PanelView`/al label de tab)

**Steps:**
- [x] Step 1: investigar el formato EXACTO real de OSC 7501 (buscar si Rex publicó una spec formal, o inspeccionar qué emite Claude Code realmente — `claude` puede estar corriendo ahora mismo y emitiendo esto, confirmar con un trace/strace o revisando su output crudo si es posible) antes de prometer el parsing — no asumir los nombres de estado de las fuentes de blog, son inconsistentes entre sí.
- [x] Step 2: `AgentStatus` en `Vt` + parsing real.
- [x] Step 3: indicador visual en el renderer.
- [x] Step 4: tests — feed de cada secuencia real produce el estado esperado; secuencia malformada no panikea, cae a `Idle` o al estado anterior (decidir con criterio).
- [x] Step 5: `cargo test --workspace`, `cargo clippy --workspace --all-targets -- -D warnings`, commit.
- [ ] Step 6: verificación manual (Nestor, pendiente): correr `claude` (Claude Code) dentro de un pane de MonkeyShell, confirmar que el indicador cambia cuando está pensando/esperando/termina.

**Nota de secuencia:** independiente del resto de M2, bajo riesgo, buena primera pieza.

---

### Task 34: OSC 133 — shell integration real ("Blocks")

**Contexto:** ya estaba en el roadmap de M1 (ver sección de roadmap de ese plan). Marca semántica de dónde empieza/termina el prompt y cada comando, más su exit code — base real tanto para UX humana (navegar comandos, copiar un bloque completo, resaltar el que falló) como para que un agente (o el socket de Task 35) sepa con certeza "cuál es el comando activo" sin adivinar.

**Files:**
- Create: un script pequeño (zsh) que el usuario sourcea en su `.zshrc` (mismo patrón que Warp/WezTerm/Ghostty) emitiendo las marcas OSC 133 (`A` antes del prompt, `B` después del prompt/antes del input, `C` antes de ejecutar, `D;exit_code` después de ejecutar).
- Modify: `monkeyshell_vt/src/lib.rs` (parsear las 4 marcas, trackear límites de bloque + exit code del último comando, exponer `Vt::blocks() -> &[Block]` o similar — estructura liviana: rango de líneas + exit code + si está en curso)
- Modify: `monkeyshell_renderer/src/lib.rs` (línea divisoria sutil entre bloques, color del borde según exit code — éxito/fallo, mismo mecanismo de quad que ya existe para divisores de panel)
- Modify: `monkeyshell/src/main.rs` (atajo para "copiar el bloque completo" / navegar entre bloques — con criterio, no inventar más de lo que el plan pide)

**Steps:**
- [x] Step 1: confirmar el formato real de las 4 marcas OSC 133 (A/B/C/D) contra lo que Warp/WezTerm documentan públicamente — es un cuasi-estándar, no inventarlo.
- [x] Step 2: script de shell integration para zsh (el shell real de Nestor) — probar que no rompe el prompt de starship existente.
- [x] Step 3: parsing en `Vt` + estructura de `Block`.
- [x] Step 4: dibujo de separadores/color por resultado en el renderer.
- [x] Step 5: tests — feed de una sesión completa (prompt→comando→output→exit code) produce los bloques esperados con sus límites y exit code correctos.
- [x] Step 6: `cargo test --workspace`, `cargo clippy --workspace --all-targets -- -D warnings`, commit.
- [ ] Step 7: verificación manual (Nestor, pendiente): sourcear el script, correr varios comandos (algunos que fallen a propósito), confirmar los separadores/colores.

**Nota de secuencia:** depende conceptualmente de nada técnico de Task 33, pero es la base real de Task 35 (el socket necesita saber "qué es un bloque" para poder exponerlo) — va antes del socket.

---

### Task 35: socket de control local (la pieza más grande y sensible)

**Contexto:** inspirado en el socket de `cmux` (confirmado real, Mac-only hoy) y el API de control remoto de `kitty` (confirmado real, multiplataforma) — ninguno de los dos es exactamente esto, se diseña propio pero con el mismo espíritu: un agente externo (ej. Claude Code corriendo en otra sesión, o un script) puede leer el estado de MonkeyShell y actuar sobre él sin parsear bytes crudos de pantalla.

**Protocolo propio, JSON lines sobre un socket Unix** (decisión de diseño, documentarla al implementar, no es un estándar externo a replicar exacto):
- `list_tabs` / `list_panes(tab_id)` → metadata (id, cwd si se puede inferir vía OSC 7, título, `agent_status` de Task 33).
- `read_pane(pane_id, lines?)` → contenido de pantalla/scrollback reciente como texto plano.
- `read_block(pane_id, block_id)` → de Task 34, contenido + exit code de un bloque específico.
- `send_input(pane_id, bytes)` → escribe al pty de ese pane (requiere que el pane exista y sea del mismo usuario, obviamente).
- `subscribe(pane_id)` → stream de eventos (cambios de `agent_status`, nuevo bloque terminado) mientras la conexión esté abierta.

**Files:**
- Create: módulo nuevo en `monkeyshell` (ej. `monkeyshell/src/control_socket.rs`) — servidor de socket Unix en un hilo aparte, comunicándose con el loop principal de winit vía un canal (`std::sync::mpsc` o similar, NUNCA tocando `App`/paneles directo desde el hilo del socket sin pasar por el event loop).
- Modify: `monkeyshell/src/main.rs` (arrancar el servidor al iniciar la app, en una ruta de socket bajo `$XDG_RUNTIME_DIR` o `~/.local/state/monkeyshell/`, nombre único por instancia si hay más de una ventana abierta — decidir con criterio).

**Steps:**
- [x] Step 1: diseño del protocolo JSON-lines exacto (los 5 verbos de arriba, con sus campos reales) — documentarlo en un `docs/2026-11-22-monkeyshell-control-socket-protocol.md` antes de implementar, no improvisarlo sobre la marcha.
- [x] Step 2: servidor de socket Unix en hilo aparte, con el check de seguridad de `SO_PEERCRED`/UID ANTES de procesar cualquier mensaje (rechazar y cerrar la conexión si el UID no coincide con el del proceso de MonkeyShell) — este es el punto más crítico de todo M2, no se negocia.
- [x] Step 3: canal hacia el event loop principal para los verbos de lectura (`list_tabs`/`list_panes`/`read_pane`/`read_block`) — el hilo del socket pide, el loop principal responde con el estado real (nunca estado cacheado/stale sin avisar).
- [x] Step 4: `send_input` — mismo canal, valida que el pane exista antes de escribir.
- [x] Step 5: `subscribe` — stream de eventos reales (cambios de agent_status de Task 33, bloques terminados de Task 34).
- [x] Step 6: tests — protocolo JSON-lines parseable/serializable con tests unitarios puros; el check de UID con un test real (conectar desde el mismo proceso, confirmar que un mensaje bien formado se acepta; si es posible simular un peer con otro UID, confirmar rechazo — si no es posible testear eso sin privilegios especiales, documentarlo honesto en vez de fingir cobertura).
- [x] Step 7: `cargo test --workspace`, `cargo clippy --workspace --all-targets -- -D warnings`, commit(s).
- [ ] Step 8: verificación manual (Nestor, pendiente): un script simple (`socat`/`nc -U` o un cliente de 10 líneas) que se conecte al socket, liste panes, lea uno, mande input, confirme que funciona de punta a punta.

**Nota de secuencia:** depende de Task 33 (agent_status) y Task 34 (blocks) para que `list_panes`/`read_block` tengan datos reales que exponer — va al final. Es la task de mayor riesgo/tamaño de todo M2, candidata a su propia ronda de review dedicada (no solo el ciclo normal implementer→reviewer) dado que es la primera vez que este proyecto abre una superficie de IPC real.

### Task 36: URLs clickeables (pedido explícito de Nestor)

**Contexto:** feature estándar en terminales modernas (Ghostty/Kitty/WezTerm/iTerm2 la tienen) — detectar URLs en el texto de la grilla y permitir abrirlas con click (normalmente Ctrl+click para no interferir con selección normal de texto).

**Riesgo de seguridad real (ya lo advirtió la auditoría — docs/2026-11-21-monkeyshell-security-review.md — para cualquier feature que actúe sobre texto no confiable del PTY):**
- Nunca abrir nada automáticamente — solo ante un click explícito del usuario.
- Restringir esquemas a `http://`/`https://` por defecto (nunca `file://`, `javascript:`, ni esquemas custom que podrían disparar otra app con efectos no deseados) — un programa malicioso corriendo adentro (ej. `cat` de un archivo con contenido armado) no debería poder hacer que un click "inocente" dispare algo más que abrir un navegador a una URL web.
- Abrir con `xdg-open` (el mecanismo estándar de Linux que ya respeta la configuración del usuario de qué navegador usar) en un proceso separado, nunca con `sh -c`/interpolación de shell de la URL cruda (evitar inyección de shell si la URL tiene caracteres raros — usar `std::process::Command` con el argumento como string separado, nunca concatenado a un comando de shell).

**Files:**
- Modify: `monkeyshell_vt/src/lib.rs` (detección de URLs en una fila/rango de celdas — regex o parser simple para `http(s)://` seguido de caracteres válidos de URL hasta el primer whitespace/control char; exponer algo como `Vt::url_at(row, col) -> Option<String>`, función pura sobre el contenido de la grilla, no un escaneo de toda la pantalla en cada frame si se puede evitar con criterio)
- Modify: `monkeyshell/src/main.rs` (Ctrl+click detecta la URL bajo el cursor vía `pixel_to_cell` ya existente + `Vt::url_at`, la abre con `xdg-open` en un proceso separado si el esquema es http/https)
- Modify: `monkeyshell_renderer/src/lib.rs` (opcional, con criterio: subrayado visual de la URL bajo el cursor mientras se mantiene Ctrl — mismo mecanismo de quad que el subrayado de texto ya existente — para que el usuario sepa que ahí hay algo clickeable antes de hacer click)

**Steps:**
- [x] Step 1: función pura de detección de URL en un string (celdas de una fila convertidas a texto) — tests con URLs al principio/medio/final de la línea, con texto antes y después, URLs incompletas/malformadas no deben crashear ni matchear basura.
- [x] Step 2: `Vt::url_at(row, col)` usando esa función sobre el contenido real de la grilla en esa fila.
- [x] Step 3: Ctrl+click en `main.rs` → `xdg-open` del esquema http/https únicamente, vía `std::process::Command::new("xdg-open").arg(url).spawn()` (nunca por shell), ignorando silenciosamente cualquier otro esquema (sin abrir nada, sin crashear).
- [ ] Step 4 (opcional): subrayado visual con Ctrl sostenido sobre una URL — dejado para después, ver reporte de la task: requiere estado de hover nuevo (dirty-flag en `ModifiersChanged`/`CursorMoved` + variante de `url_at` con rango de columnas), desproporcionado para esta task aunque el mecanismo de quad de subrayado ya existente no necesitaría cambios.
- [x] Step 5: tests — detección de URL con casos borde (URL pegada a texto, URL con query string/fragmentos `?`/`#`; cruce de línea NO soportado, decisión documentada en el reporte de la task), Ctrl+click en texto que no es URL no hace nada, esquema no-http/https nunca dispara `xdg-open`.
- [x] Step 6: `cargo test --workspace`, `cargo clippy --workspace --all-targets -- -D warnings`, commit.
- [ ] Step 7: verificación manual (Nestor, pendiente): `echo https://ejemplo.com` en un pane, Ctrl+click, confirmar que abre el navegador.

**Nota de secuencia:** independiente de Task 35 (socket) — zona de código distinta en su mayoría (detección de URL + click handling vs IPC), bajo riesgo de colisión real.

### Task 37: panel de preferencias rediseñado — navegación por secciones + About (pedido explícito de Nestor)

**Contexto:** el panel de preferencias de Task 32 (egui) hoy es una sola pantalla con 5 filas (fuente/opacidad/colores). Nestor pidió explícito una UI "bien diseñada" con secciones: Global, Profiles, Layouts, Keybindings, Plugins, About.

**Aclaración honesta antes de prometer nada (no inventar un sistema que no existe):** MonkeyShell NO tiene ningún sistema de plugins hoy — ni arquitectura, ni API de extensión, nada. Construir eso de verdad es un proyecto propio (sandboxing, API estable, carga dinámica), completamente fuera de alcance de "mejorar el panel de preferencias". Esta task deja un tab "Plugins" con un mensaje honesto de "próximamente" — NUNCA una lista simulada de plugins falsos ni un toggle que no hace nada real.

**Files:**
- Modify: `monkeyshell/src/main.rs` (la construcción de la UI de egui del panel de preferencias — reorganizar a navegación por secciones, ej. `egui::SidePanel` con los nombres de sección a la izquierda y el contenido a la derecha, patrón estándar de egui para esto)
- Create/Modify: lo que haga falta en `monkeyshell_config`/assets para el tab About (versión del Cargo.toml del binario vía `env!("CARGO_PKG_VERSION")`, el ícono ya existente en `assets/icons/`, link al repo)

**Steps:**
- [x] Step 1: armar la navegación por secciones en egui (sidebar o tabs — decidir con criterio cuál da mejor UX, investigar el patrón recomendado real de egui para esto antes de improvisar). Resuelto: en egui 0.37 `SidePanel`/`TopBottomPanel` ya no existen como tipos separados, están unificados en `egui::Panel` (`Panel::left/right/top/bottom`) + `egui::CentralPanel` aparte; se usó `egui::Panel::left("preferences_nav").show(ui, ...)` + `egui::CentralPanel::default().show(ui, ...)` anidados dentro del `Ui` que entrega `egui::Window::show`, con `ui.selectable_value` para la lista de 6 secciones.
- [x] Step 2: mover el contenido actual (fuente/opacidad/colores) al tab "Global", sin perder ninguna funcionalidad ya existente (sliders/color picker/aplicar en vivo).
- [x] Step 3: tab "About" real — nombre, versión (`env!("CARGO_PKG_VERSION")`), ícono (reusar el PNG de `assets/icons/`, confirmar cómo cargar una imagen en egui — `egui_extras`/`include_image!` o el mecanismo que corresponda a esta versión 0.37), descripción corta, link al repo. Resuelto sin `egui_extras`: se reusó el RGBA crudo ya incluido vía `include_bytes!` para el icono de la ventana winit (`assets/icons/monkeyshell-32.rgba`), convertido a `egui::ColorImage::from_rgba_unmultiplied` + `ctx.load_texture(...)`, cacheado en `App.about_icon_texture: Option<egui::TextureHandle>`. El repo no tiene remote configurado todavía (`git remote -v` vacío) — se muestra texto honesto ("local project, not published yet") en vez de inventar una URL de GitHub.
- [x] Step 4: tab "Plugins" — placeholder honesto "Próximamente", nada simulado.
- [x] Step 5: tabs "Profiles"/"Layouts"/"Keybindings" — por ahora placeholders vacíos o con un mensaje claro de "en construcción" (se llenan en Tasks 38/39/40), PERO la navegación entre todos los tabs tiene que funcionar de verdad desde ya.
- [x] Step 6: tests donde aplique (lógica de qué sección está activa, navegación — lo puramente visual de egui queda para verificación manual). `preferences_section_tests`: default es Global, `ALL` tiene las 6 en el orden pedido, labels únicos, y reabrir preferencias conserva la sección previamente seleccionada (no resetea a Global).
- [x] Step 7: `cargo test --workspace`, `cargo clippy --workspace --all-targets -- -D warnings`, commit.

**Nota de secuencia:** foundational para Tasks 38/39/40 — van después de esta, no en paralelo con ella.

---

### Task 38: perfiles de configuración (Profiles)

**Contexto:** varios perfiles de personalización guardados (ej. "trabajo" con un tema, "personal" con otro), poder crear/renombrar/duplicar/borrar/activar uno.

**Files:**
- Modify: `monkeyshell_config/src/lib.rs` (los perfiles viven como archivos separados, ej. `~/.config/monkeyshell/profiles/<nombre>.toml`, con un puntero al perfil activo en el config principal o un archivo de estado aparte — decidir con criterio el diseño exacto, documentarlo)
- Modify: `monkeyshell/src/main.rs` (tab "Profiles" del panel: listar perfiles existentes, crear uno nuevo duplicando el actual, cambiar de perfil aplica en vivo igual que un cambio de color/fuente ya hace)

**Steps:**
- [x] Step 1: diseño del almacenamiento de perfiles (dónde viven en disco, cómo se referencia el activo) — documentarlo antes de implementar. Resuelto: cada perfil es un archivo TOML separado en `profiles/<nombre>.toml` (hermano del config principal, vía `monkeyshell_config::profiles_dir(config_path)`), con el mismo shape que el config principal (font/colors). El puntero al activo vive como un campo nuevo `active_profile: Option<String>` en el propio `Config`/`RawConfig` (no un archivo de estado aparte) — así `Config::save()`/`load_or_default()` ya existentes persisten y resuelven el activo sin tocar el mecanismo de guardado. Activar un perfil copia su font/colors al `Config` principal (misma fuente de verdad que ya lee el renderer), así el main config siempre tiene un snapshot válido aplicado aunque el directorio `profiles/` se borre.
- [x] Step 2: backend — crear/listar/activar/renombrar/borrar perfiles, con el mismo patrón de escritura atómica segura que ya usa `Config::save()`. Resuelto reusando literalmente `Config::save()` para escribir cada perfil (ya hace temp+rename), sin duplicar el patrón. `sanitize_profile_name` rechaza nombres vacíos, `.`/`..` y separadores de ruta antes de tocar el filesystem. `rename_profile` rechaza colisión con un perfil existente (no sobreescribe). `delete_profile` es idempotente (borrar uno que no existe no es error).
- [x] Step 3: UI del tab Profiles. Lista de perfiles con el activo marcado "(active)", botones Activate/Rename/Delete por fila, edición inline del nombre al renombrar, y un campo + botón "Save as new profile" que duplica la config actual bajo el nombre tipeado.
- [x] Step 4: tests — crear perfil, cambiar activo, persistencia tras reiniciar, borrar el perfil activo (con criterio de a cuál cae — nunca dejar la app sin ningún perfil válido). Cubierto en `monkeyshell_config/tests/profiles.rs` (storage: list/load/save/delete/rename, sanitización, colisión de rename, round-trip de `active_profile`) y en `monkeyshell/src/main.rs::profile_tests` (crear activa, activar aplica font/colors en vivo, activar uno inexistente no hace nada, renombrar el activo mueve el puntero, borrar el activo cae a `None` sin crashear, el activo sobrevive un reinicio simulado vía `Config::load_or_default`).
- [x] Step 5: `cargo test --workspace`, `cargo clippy --workspace --all-targets -- -D warnings`, commit. Ambos limpios (519 tests passed, 1 ignored; 0 warnings de clippy).
- [ ] Step 6: verificación manual (Nestor, pendiente).

**Nota de secuencia:** depende de Task 37 (el tab ya tiene que existir). Paralelizable con Tasks 39/40 — toca `monkeyshell_config` en una zona distinta a la de ellas.

---

### Task 39: layouts guardados (tabs + splits)

**Contexto:** guardar/restaurar la estructura de tabs y splits (ya estaba en el diseño original de MonkeyShell, nunca implementado). Alcance realista: se guarda la ESTRUCTURA (árbol de splits, cuántos tabs, el cwd de cada pane) — NO se puede restaurar el estado exacto de un shell (historial, variables, proceso corriendo), eso es imposible y no se promete.

**Files:**
- Modify: `monkeyshell/src/layout.rs`/`session.rs` (serializar `SplitNode`/`Tab` a un formato guardable — cwd de cada pane vía el mecanismo ya existente de OSC7/título si aplica, o lo que exista; cargar un layout guardado = reconstruir el árbol de splits spawneando panes nuevos en los cwd correspondientes)
- Modify: `monkeyshell/src/main.rs` (tab "Layouts": guardar el layout actual con un nombre, listar guardados, cargar uno — reemplaza tabs/splits actuales o abre en un tab nuevo, decidir con criterio)

**Steps:**
- [x] Step 1: confirmar si ya existe tracking de cwd por pane (vía OSC7 u otro mecanismo) antes de prometerlo — si no existe, investigar si hace falta agregarlo (OSC 7 es el estándar real para esto, confirmarlo contra fuente primaria igual que se hizo con OSC 133). Resuelto: no existía ningún tracking de cwd. Confirmado contra la referencia de escape codes de iTerm2 y la guía de shell integration de WezTerm: `ESC ] 7 ; file://<host>/<path> BEL|ST`. Ni el motor vendoreado ni `vte` (su `osc_dispatch` solo cubre 0/2 título y 8 hyperlink) lo reconocen — se agregó un scanner propio en `monkeyshell_vt/src/lib.rs` con el mismo patrón que OSC 7501/133 (`CwdScanner`), que ignora el hostname (terminal de un solo host) y percent-decodea el path. Expuesto como `Vt::cwd()`.
- [x] Step 2: serialización del árbol de splits + cwds a un archivo (TOML o JSON, con criterio). Elegido TOML (mismo crate ya usado en el workspace vía `monkeyshell_config`), en `monkeyshell/src/saved_layouts.rs` nuevo (no en `layout.rs`/`session.rs` directamente, para no mezclar I/O de archivos con las funciones puras de geometría/estado ya testeadas ahí). Un layout = nombre + lista de tabs, cada tab = nombre + árbol `SavedNode` (Leaf con cwd opcional / Split con orientación+hijos con ratio), escritura atómica igual que `Config::save` (tmp file 0600 + rename).
- [x] Step 3: reconstrucción — cargar un layout spawnea panes reales en los cwd guardados con la misma estructura de splits. `saved_layouts::spawn_tab`/`spawn_node` recorren el árbol guardado spawneando panes reales vía `Pane::spawn_in` (nuevo, Task 39 también agregó `Pty::spawn_in_dir` en `monkeyshell_pty`). Cargar un layout abre sus tabs como tabs NUEVOS al final de la ventana actual (no reemplaza los tabs existentes) y enfoca el primero restaurado — decisión de diseño: no destructivo, nunca se pierde una sesión en curso por cargar un layout guardado.
- [x] Step 4: UI del tab Layouts. Reemplazado el placeholder "not implemented yet" en `monkeyshell/src/main.rs`: campo de nombre + botón "Save current layout" (deshabilitado si el nombre está vacío), y debajo la lista de layouts guardados (leída del disco en cada frame) con un botón "Load" por fila.
- [x] Step 5: tests — guardar/cargar un árbol simple y uno anidado, cwd faltante/inválido no rompe la carga (cae al home del usuario con criterio). Cubierto en varios niveles: `monkeyshell_vt/tests/cwd.rs` (parsing OSC 7, 16 casos incl. malformado/CAN/UTF-8 inválido/payload gigante sin terminador), `monkeyshell_pty/tests/spawn_cwd.rs` (spawn real en un dir válido, `None` se comporta como antes, dir inexistente no crashea), `monkeyshell/src/session.rs` (`Pane::spawn_in` real), `monkeyshell/src/saved_layouts.rs` (round-trip TOML de un leaf y de un split anidado, cwd ausente queda `None`, guardar/listar/cargar en disco real, spawn con cwd inválido cae al fallback sin fallar, spawn de un split anidado crea un pane por hoja) y un test de integración a nivel `App` (`save_and_load_layout_round_trips_the_split_structure_as_new_tabs`) que confirma guardar un split real y cargarlo como tab nuevo preserva la orientación y el número de panes.
- [x] Step 6: `cargo test --workspace`, `cargo clippy --workspace --all-targets -- -D warnings`, commit. Limpios: 529 passed, 1 ignored (el flaky conocido de `spawn_echo`, no tocado); clippy sin warnings en todo el workspace.
- [ ] Step 7: verificación manual (Nestor, pendiente).

**Nota de secuencia:** depende de Task 37. Paralelizable con Tasks 38/40.

---

### Task 40: atajos de teclado configurables (Keybindings)

**Contexto:** hoy los atajos (Ctrl+Shift+E/O/W/T/X/G/P, etc.) están hardcodeados como literales en el matching de `main.rs`. Esta task los expone en config y permite remapearlos desde la UI.

**Files:**
- Modify: `monkeyshell_config/src/lib.rs` (estructura `Keybindings` en `Config`, default = los atajos actuales exactos, para que nadie pierda su muscle memory sin tocar nada)
- Modify: `monkeyshell/src/main.rs` (el matching de teclado tiene que consultar la config en vez de comparar literales hardcodeados — refactor real del path de input, no un wrapper cosmético; tab "Keybindings" del panel: lista de acción → atajo actual, click para remapear)

**Steps:**
- [ ] Step 1: confirmar el inventario REAL completo de atajos hoy hardcodeados (grep exhaustivo en `main.rs`, no confiar en la lista del README que puede haber quedado desactualizada) antes de diseñar la estructura de config.
- [ ] Step 2: `Keybindings` en `Config`/TOML, default = exactamente lo que ya existe.
- [ ] Step 3: refactor del matching de teclado para consultar config (cuidado: no cambiar el comportamiento por defecto, solo la fuente de verdad de qué combinación dispara qué acción).
- [ ] Step 4: UI de remapeo — click en una acción, esperar la próxima combinación de teclas, guardarla (con validación básica: no permitir 2 acciones con el mismo atajo, decidir con criterio qué pasa si choca).
- [ ] Step 5: tests — el matching nuevo produce el mismo comportamiento que el viejo con la config default (test de regresión real, no asumido), remapeo cambia el comportamiento real.
- [ ] Step 6: `cargo test --workspace`, `cargo clippy --workspace --all-targets -- -D warnings`, commit.
- [ ] Step 7: verificación manual (Nestor, pendiente).

**Nota de secuencia:** depende de Task 37. Paralelizable con Tasks 38/39 — es la de mayor riesgo de las 3 (toca el path de input existente, más probabilidad de romper algo sutil si no se testea bien el caso default).

### Task 41: protocolo de teclado Kitty (ya estaba en el roadmap M2)

**Contexto:** varios TUIs/REPLs modernos (incluido Claude Code) lo usan para distinguir teclas que un terminal clásico no puede (ej. Shift+Enter vs Enter, releases de tecla). Spec real confirmada leyendo la página oficial (`sw.kovidgoyal.net/kitty/keyboard-protocol/`) completa, no un resumen de blog — citada en detalle en el reporte del subagente que la investigó, usar esa fuente antes de implementar cualquier cosa.

**v1: flags 1, 2, 8. v2 (2026-11-23): agregadas flag 4 (alternate keys) y flag 16 (associated text).** Flag 4: solo el campo `base-layout-key` (vía `PhysicalKey`→codepoint US-QWERTY, confiable e independiente del layout real) — el campo `shifted-key` queda deliberadamente sin implementar porque winit no expone ninguna API para consultar qué produce Shift+tecla en el layout ACTIVO sin tener Shift realmente apretado, y adivinar con una tabla US fija sería directamente incorrecto en layouts no-US, no solo incompleto. Flag 16: usa `KeyEvent::text` de winit directamente, nunca se envía en eventos de Release. El comportamiento LEGACY (sin que ningún programa active el protocolo) sigue BIT A BIT idéntico al actual.

**Resumen de la spec real (para no tener que releerla, los puntos clave):**
- Activación: `CSI = flags ; mode u` (`mode` 1=set, 2=merge-on, 3=merge-off, default 1). Consulta: `CSI ? u` → responde `CSI ? flags u`. Push: `CSI > flags u`. Pop: `CSI < number u`. **Stacks separados para pantalla principal y alternativa** (textual de la spec: "Terminals must maintain separate stacks for the main and alternate screens") — el motor vendoreado ya trackea `TermMode::ALT_SCREEN`, reusar eso para saber cuál stack usar.
- Formato de tecla mejorada: `CSI unicode-key-code:alternate-key-codes ; modifiers:event-type ; text-as-codepoints u`. `unicode-key-code` = codepoint en minúscula sin shift (Ctrl+Shift+A → `97`, no `65`). `modifiers` = `1 + bitmask` (shift=1, alt=2, ctrl=4, super=8, hyper=16, meta=32, caps_lock=64, num_lock=128). `event-type`: 1=press (default), 2=repeat, 3=release.
- Teclas funcionales con codepoints de área privada (57344-63743) cuando no tienen codificación legacy — tabla completa en el reporte de investigación, usarla tal cual, no reinventar los códigos.
- Sin flags activos: comportamiento 100% legacy (press/repeat sin distinguir, texto como UTF-8 plano, mismas secuencias CSI/SS3 de siempre).

**Files:**
- Modify: `monkeyshell_vt/src/lib.rs` (parsear `CSI =/?/>/< ... u` del output del programa — mismo patrón de scanner propio ya usado para OSC 7501/133/7, ya que `vte` no tiene hook para esto; trackear flags activos + el stack, separado para pantalla principal/alternativa; exponer `Vt::kitty_flags() -> u8` o similar)
- Modify: `monkeyshell/src/main.rs` (el path de traducción de evento de teclado de winit a bytes para el PTY — hoy genera las secuencias legacy fijas; si `kitty_flags` del pane activo tiene algún bit prendido, generar la secuencia CSI u mejorada en su lugar, incluyendo el caso de `event-type` para releases si el flag 2 está activo — winit SÍ entrega eventos de release de tecla, confirmar que ya se reciben o hay que empezar a escucharlos)

**Steps:**
- [x] Step 1: scanner de activación/consulta/push/pop en `Vt`, con el stack separado main/alt screen. Resuelto: `KittyScanner` nuevo en `monkeyshell_vt/src/lib.rs`, mismo patrón byte-a-byte que `AgentStatusScanner`/`BlockMarkScanner`/`CwdScanner` pero para CSI en vez de OSC (marcador privado `=`/`?`/`>`/`<` tras `[`, parámetros numéricos hasta el byte final `u`; cualquier otro byte final 0x40-0x7e aborta sin evento, así que un DECSET real como `CSI?25h` nunca se confunde con una consulta kitty pese a compartir el marcador `?` — cubierto por test dedicado). `Vt::feed()` interrumpe el parser vte en el mismo índice de byte en que el scanner completa un evento (igual que ya hacía para los marks de OSC 133), para que `TermMode::ALT_SCREEN` se lea en el instante correcto y el evento se aplique al stack (`kitty_main_stack`/`kitty_alt_stack`) que corresponda.
- [x] Step 2: responder la consulta (`CSI ? u` → `CSI ? flags u`). Mecanismo nuevo: `Vt::pending_writes: Vec<u8>` (misma idea que `bell`/`title`, pero para bytes a devolver al pty) + `Vt::take_pending_writes()` drenado en `App::pump_pty()` justo después de `vt.feed()`, escribiendo a `pane.pty` si no está vacío. No existía antes ningún camino de escritura "Vt → pty" (el `Event::PtyWrite` del motor vendoreado está ignorado desde Task 33); este es el primero.
- [x] Step 3: generación de la secuencia CSI u mejorada en `monkeyshell/src/main.rs`, solo para flags 1/2/8. **Desviación documentada de la "formato uniforme" del resumen de arriba, confirmada contra la fuente primaria releída en esta sesión**: la página real de kitty NO asigna codepoint de área privada con sufijo `u` a flechas/Home/End/PageUp/PageDown/Delete/Insert — esas teclas solo tienen las formas legacy `CSI letra` / `CSI numero~`, extendidas con un parámetro de modificador (`CSI 1;mods<letra>` / `CSI numero;mods~`) cuando hace falta reportar algo; el sufijo `u` con codepoint de área privada es real únicamente para teclas sin ningún CSI legacy (CAPS_LOCK=57358 en adelante, fuera de alcance v1) y, con códigos literales en vez de área privada, para ESCAPE=27/ENTER=13/TAB=9/BACKSPACE=127. Implementado así: `kitty_special_key_code` (Escape/Enter/Tab/Backspace → forma `u` siempre que cualquier flag esté activo) + `kitty_nav_form` (flechas/Home/End/Delete/PageUp/PageDown → forma legacy reutilizada, bytes IDÉNTICOS a `named_key_bytes` cuando no hace falta parámetro) + `kitty_codepoint_without_modifiers`/flag 8 para teclas de texto plano. Reglas de escalamiento documentadas en el reporte de la task (no repetidas acá por espacio).
- [x] Step 4: **test de regresión real**: dado que `winit::event::KeyEvent` no es construible fuera del crate `winit` (campo `platform_specific` es `pub(crate)`), la garantía de bit-identidad para flags=0 se logra por estructura de código en vez de por fixture: el único cambio en el branch de `ElementState::Pressed` es un `if pane.vt.kitty_flags() != 0 { ... } else { key_event_to_bytes(&event) }` — la rama `else` llama la función `key_event_to_bytes` SIN NINGÚN cambio de una sola línea, y `Vt::kitty_flags()` devuelve `0` en cualquier pane que nunca recibió una secuencia kitty (cubierto por test dedicado `kitty_flags_default_to_zero_on_a_fresh_vt` + los tests de que DECSET/cursor-movement normales no la activan). Decisión de diseño discutida con criterio: lo correcto dado el constraint real del crate, documentado explícito en vez de fingir una cobertura que no es posible.
- [x] Step 5: tests del protocolo activado. `monkeyshell_vt/tests/kitty_keyboard_protocol.rs` (26 tests): query/push/pop/set con sus 3 modos, defaults, límite de stack (20, descarta la entrada más vieja), stacks separados main/alt (toggle real vía `CSI?1049h`/`l`), secuencias partidas entre `feed()`, abortadas por CAN, sin terminador, con parámetros no numéricos, mezcladas con output normal, y la salvaguarda de que `CSI?25h` (DECSET real) y movimiento de cursor normal no disparan nada. `monkeyshell/src/main.rs::kitty_keyboard_tests` (14 tests, sobre `kitty_encode_key` — la función pura extraída que no depende de `winit::event::KeyEvent`): fórmula de modificadores, flags=0 nunca escala nada, Escape/Enter/Tab/Backspace siempre en forma `u` con cualquier flag activo, teclas de navegación quedan en bytes legacy exactos sin modificador y ganan parámetro con modificador, flag 2 siempre muestra el campo de evento (press/repeat/release) incluso sin modificadores, flag 2 solo también escala nav/especiales, caracteres planos solo escalan con flag 8 y usan el codepoint sin shift.
- [x] Step 6: `cargo test --workspace` (621 passed, 1 ignored — el flaky conocido de `spawn_echo`, no tocado), `cargo clippy --workspace --all-targets -- -D warnings` (sin warnings), commit.
- [ ] Step 7: verificación manual (Nestor, pendiente): correr algo que use el protocolo (Claude Code mismo, o `kitten query-keyboard-protocol` si kitty está instalado) y confirmar que detecta soporte y las teclas especiales (Shift+Enter, etc) se distinguen de verdad.

**Gaps conocidos para v1 (documentados, no ocultos):** sin flags 4 (alternate keys) ni 16 (associated text), tal como pedido. `ModifiersState` de winit solo expone shift/alt/ctrl/super — hyper/meta/caps_lock/num_lock quedan siempre en 0 en el campo de modificadores codificado (limitación real de la librería, no una omisión arbitraria). El escalamiento de caracteres de texto plano (letras/dígitos/símbolos) a forma `u` está atado únicamente al flag 8; un terminal kitty real también escala combos Ctrl+letra bajo flag 1 solo por ser "ambiguos" — se dejó fuera deliberadamente por la complejidad de la tabla exacta de "qué combinación es ambigua" sin una fuente primaria que la enumere completa, y porque los usos reales (Claude Code, Neovim, Kakoune) piden típicamente los 3 flags juntos. Teclas no manejadas hoy por este terminal (Insert, F1-F12, CapsLock, teclado numérico, etc.) no se agregaron — fuera de alcance, esta task solo extiende el vocabulario de teclas que el terminal ya reconocía.

**Nota de secuencia:** alto riesgo (toca el path de input existente, similar a Task 40) — priorizar no romper nada por sobre avanzar rápido. Independiente de Task 42 en zona de código (distinta parte de `main.rs`/`Vt`), paralelizable con cuidado.

---

### Task 42: buscar en el scrollback (pedido explícito de Nestor)

**Contexto:** feature estándar (Ghostty/Kitty/WezTerm la tienen) — buscar texto en el historial de la terminal, con un atajo (ej. `Ctrl+Shift+F`, confirmar que no choca con nada ya mapeado en `Keybindings` de Task 40) que abre un cuadro de búsqueda, resalta matches, navega entre ellos.

**Files:**
- Modify: `monkeyshell_vt/src/lib.rs` (función de búsqueda sobre el contenido real de la grilla + scrollback del motor vendoreado — confirmar qué API de búsqueda/iteración sobre scrollback ya expone `alacritty_terminal` antes de escribir una desde cero, puede que ya tengan algo reusable igual que pasó con selección en M1)
- Modify: `monkeyshell_renderer/src/lib.rs` (overlay de búsqueda — mismo mecanismo de quads+texto que el menú contextual/preferencias; resaltado de matches en la grilla, mismo mecanismo que el resaltado de selección)
- Modify: `monkeyshell/src/main.rs` (estado del overlay de búsqueda, atajo para abrir/cerrar, Enter/Shift+Enter o flechas para navegar entre matches, auto-scroll al match activo)
- Modify: `monkeyshell_config/src/lib.rs` (nueva `KeyAction::OpenSearch` o similar en `Keybindings` de Task 40, con su default)

**Steps:**
- [x] Step 1: confirmar qué expone el motor vendoreado para iterar/buscar sobre scrollback (ya se usó su mecanismo de `display_iter()`/scrollback para selección en M1 — reusar ese conocimiento).
- [x] Step 2: función de búsqueda pura (dado un patrón y el contenido, devuelve posiciones de match) — case-insensitive por default con criterio, sin regex completo en v1 salvo que sea trivial de agregar.
- [x] Step 3: overlay de búsqueda en el renderer + estado en `main.rs`.
- [x] Step 4: navegación entre matches + auto-scroll (reusar `Vt::scroll`/`Scroll` ya existente de M0 Task 13).
- [x] Step 5: tests — función de búsqueda pura con casos borde (sin matches, un match, varios, mayúsculas/minúsculas, patrón vacío no crashea).
- [x] Step 6: `cargo test --workspace`, `cargo clippy --workspace --all-targets -- -D warnings`, commit.
- [ ] Step 7: verificación manual (Nestor, pendiente).

**Nota de secuencia:** independiente de Task 41 en los hechos — zona de código distinta (overlay de búsqueda vs path de input de teclado). Paralelizable.

### Task 43: fallback de fuentes limitado a Nerd Font — CJK/emoji nunca resuelven (bug real, confirmado en código)

**Contexto:** Nestor pidió probar emojis/CJK. No se pudo tomar screenshot real (GNOME bloquea captura de pantalla vía D-Bus desde este contexto, y el compositor no soporta el protocolo `wlr-screencopy` que usa `grim`), pero se confirmó el bug leyendo el código real: `find_nerd_font_fallback_families()` (`monkeyshell_renderer/src/lib.rs`) busca ÚNICAMENTE familias cuyo nombre contiene "nerd font". Para un carácter CJK (ej. 你) o un emoji (ej. 🚀), la familia principal (JetBrains Mono Nerd Font Mono) no tiene el glifo, y el fallback tampoco lo va a encontrar nunca porque ninguna fuente CJK/emoji real se llama "nerd font". Confirmado que el sistema SÍ tiene las fuentes correctas instaladas y que fontconfig las resuelve bien (`fc-match ":charset=4f60"` → Noto Sans CJK JP, `fc-match ":charset=1f680"` → Noto Color Emoji) — el bug es 100% de MonkeyShell, no del sistema.

**Files:**
- Modify: `monkeyshell_renderer/src/lib.rs` (generalizar el fallback: en vez de buscar solo "nerd font", cuando `rasterize_char` falla con la familia principal, consultar fontconfig/`fontdb` por charset real del carácter — `glyphon::fontdb::Database` expone consulta de qué cara tiene un codepoint dado, usar eso en vez de filtrar por nombre de familia; mantener el camino de Nerd Font como un caso particular de esto, no una lista separada)

**Steps:**
- [x] Step 1: confirmar la API real de `fontdb`/`glyphon` para "qué cara de fuente instalada tiene este codepoint" (debe existir algo tipo `Database::faces().find(|f| f.charset o similar contiene el char)` — confirmar el nombre real del método antes de prometerlo). `fontdb` 0.23 no expone charset directo; la vía real es `Database::with_face_data(id, |data, face_index| ttf_parser::Face::parse(data, face_index))` y `ttf_parser::Face::glyph_index(char) -> Option<GlyphId>` (lee la tabla `cmap` real). `ttf-parser` 0.25.1 ya estaba resuelto transitivamente (fontdb depende de él), se agregó como dependencia directa de `monkeyshell_renderer` sin bump de versión.
- [x] Step 2: generalizar `glyph_id_for_char` para que el fallback busque por charset real en vez de por substring "nerd font" en el nombre — el caso de los íconos de Nerd Font sigue funcionando porque esas fuentes también declaran su charset real (el área privada donde viven los íconos), no hace falta un camino separado. `find_nerd_font_fallback_families` (nombre) reemplazado por `find_fallback_families_for_char` (charset real vía `ttf_parser`); cache `nerd_font_families: Option<Vec<String>>` (una sola lista para siempre) reemplazado por `fallback_families_by_char: HashMap<char, Vec<String>>` (una lista por carácter, porque CJK/emoji/Nerd Font fallback caen en fuentes distintas).
- [x] Step 3: tests — un carácter CJK con una fuente CJK instalada resuelve a un glifo real (no notdef); un emoji con Noto Color Emoji instalado idem; sin ninguna fuente de fallback instalada, degrada igual de bien que hoy (no panic, no glifo invisible silencioso sin más). Tests nuevos en `monkeyshell_renderer/src/lib.rs`: `glyph_id_for_char_falls_back_to_a_cjk_font_for_a_cjk_character`, `glyph_id_for_char_falls_back_to_an_emoji_font_for_an_emoji_character`, `glyph_id_for_char_degrades_gracefully_with_no_cjk_font_installed`, `find_fallback_families_for_char_is_specific_to_the_requested_character`. Tests existentes de Nerd Font actualizados al nuevo campo de cache, mismo comportamiento verificado (incluido el caso de peso bold).
- [x] Step 4: `cargo test --workspace`, `cargo clippy --workspace --all-targets -- -D warnings`, commit. Ambos limpios. Un fallo observado (`monkeyshell/tests/e2e_shell_session.rs::real_shell_roundtrip_lands_in_vt_grid`) resultó flaky por carga de CPU (mismo patrón documentado para `spawn_echo`/`spawn_in_starts_the_pane_in_the_requested_directory`) — pasó en aislamiento, no relacionado con este cambio (zona de código distinta).
- [ ] Step 5: verificación manual (Nestor, pendiente — yo no pude tomar screenshot real): `echo '🚀 你好世界'` en un pane, confirmar que se ve el emoji/los caracteres reales, no cuadros.

**Nota de secuencia:** independiente, bajo riesgo, zona de código acotada (una función).

---

### Task 44: notificación de escritorio cuando un agente cambia de estado

**Contexto:** inspirado en investigar "Orca" (Stably AI) — un IDE real que corre varios agentes de código en paralelo y notifica cuando cada uno termina. MonkeyShell ya trackea el estado de agente por pane (OSC 7501, Task 33) — falta la notificación cuando ese estado cambia a `Done`/`Error`/`Blocked`, para que Nestor no tenga que estar mirando la ventana todo el tiempo mientras un agente trabaja en un pane de fondo.

**Files:**
- Modify: `monkeyshell/src/main.rs` (detectar la transición `Working → Done/Error/Blocked` por pane, disparar una notificación de escritorio estándar vía `notify-send` — mecanismo freedesktop ya presente en cualquier GNOME, sin dependencia nueva — con el nombre/título del pane y el estado nuevo)

**Steps:**
- [ ] Step 1: confirmar que `notify-send` está disponible (estándar en GNOME) y el formato real de sus argumentos (título/cuerpo/urgencia) — no asumir, correrlo.
- [ ] Step 2: trackear el `agent_status` anterior por pane (ya existe el actual, falta guardar el previo para detectar la transición) y disparar `Command::new("notify-send")...spawn()` (nunca por shell, mismo criterio de seguridad que `xdg-open` de Task 36) solo en la transición real, no en cada frame.
- [ ] Step 3: tests — función pura de "¿esta transición de estado amerita notificar?" (ej. Working→Done sí, Idle→Working no, Done→Done no) testeable sin disparar el proceso real.
- [ ] Step 4: `cargo test --workspace`, `cargo clippy --workspace --all-targets -- -D warnings`, commit.
- [ ] Step 5: verificación manual (Nestor, pendiente): correr `claude` en un pane de fondo (otra tab), confirmar que llega la notificación del sistema cuando termina.

**Nota de secuencia:** independiente, bajo riesgo, construye sobre Task 33 ya existente.

---

### Task 45: panes de agente con worktree automático (idea nueva, inspirada en Orca — Stably AI)

**Contexto:** investigación real (no inventada): "Orca" de Stably AI es un IDE que corre varios agentes de código (Claude Code, Codex) en paralelo, cada uno en su propio git worktree aislado automático, con splits de terminal y notificaciones al terminar. Es exactamente el patrón de trabajo que esta misma sesión usó manualmente decenas de veces (worktree por agente, merge al terminar). MonkeyShell ya tiene TODAS las piezas sueltas para una versión nativa de esto, más liviana que un IDE completo: splits (M1), indicador de estado de agente (Task 33), socket de control (Task 35), notificación de estado (Task 44). Falta la pieza que las une: un comando/atajo que automatice "crear un worktree nuevo + abrir un split ahí + opcionalmente lanzar un agente".

**Alcance v1 (acotado, no un IDE completo):**
- Comando (desde el menú contextual, o un atajo nuevo, o un verbo más del socket de control — decidir con criterio cuál tiene más sentido) que: (1) pide un nombre de rama/tarea, (2) corre `git worktree add` en el repo del pane actual con esa rama, (3) abre un split/tab nuevo con el cwd apuntando a ese worktree (reusa el mecanismo de cwd de Task 39), (4) opcionalmente tipea `claude -p "<lo que el usuario puso>"` en ese pane nuevo si se le dio una descripción de tarea.
- Limpieza: un comando compañero para listar/cerrar worktrees de MonkeyShell creados así (no borrar el worktree de git automáticamente al cerrar el pane — eso es destructivo, dejarlo para que el usuario lo limpie con criterio, mismo principio de no-destructivo que ya se usó en Layouts Task 39).

**Files:**
- Create: `monkeyshell/src/agent_worktree.rs` (lógica de crear/listar worktrees vía `git worktree add`/`git worktree list --porcelain`, invocando `git` real vía `std::process::Command`, nunca por shell)
- Modify: `monkeyshell/src/main.rs` (UI/atajo para disparar esto, wiring con `Pane::spawn_in`/split de Task 20/39)

**Steps:**
- [x] Step 1: confirmar que el pane actual está dentro de un repo git real (vía `git rev-parse --show-toplevel` o similar) antes de ofrecer la acción — si no es un repo git, el ítem de menú no debe aparecer o debe fallar con un mensaje claro, nunca crashear.
- [x] Step 2: `git worktree add` real, con el nombre de rama saneado (mismo criterio de `sanitize_profile_name` de Task 38 — nunca permitir path traversal vía el nombre).
- [x] Step 3: abrir el split/tab nuevo en el cwd del worktree recién creado.
- [x] Step 4: opcional — si se dio una descripción de tarea, tipear el comando `claude -p "..."` en el pane nuevo (vía el mismo mecanismo de `send_input` que ya existe para el socket, reusado internamente).
- [x] Step 5: comando de listar worktrees creados así (no borra nada automáticamente).
- [x] Step 6: tests — creación de worktree con nombre válido/inválido/ya existente, el cwd del pane nuevo apunta donde corresponde.
- [x] Step 7: `cargo test --workspace`, `cargo clippy --workspace --all-targets -- -D warnings`, commit.
- [ ] Step 8: verificación manual (Nestor, pendiente): desde MonkeyShell corriendo en un repo git real, crear un pane de agente nuevo, confirmar que el worktree y la rama existen de verdad y el agente arranca ahí.

**Nota de secuencia:** la más grande y nueva de esta ronda — depende conceptualmente de Task 39 (cwd tracking) y Task 44 (notificación), no de código compartido directo. Candidata a su propia ronda de review dedicada dado que ejecuta comandos reales de git con input del usuario (nombre de rama) — sanitización es no negociable.

### Task 46: visibilidad real de qué hace un agente externo adentro de la terminal (pedido explícito de Nestor)

**Contexto:** Nestor pidió explícito "algo que me permita ver cómo manipulás/abrís/escribís la consola" — transparencia real sobre lo que un agente externo (Claude Code corriendo en otra sesión, un script, lo que sea) hace a través del socket de control (Task 35) cuando le manda `send_input`/abre paneles/etc. Hoy eso pasa de forma totalmente invisible: un `send_input` por el socket escribe al pty exactamente igual que si Nestor hubiera tipeado, sin ninguna marca distintiva en pantalla. Esto es además una brecha de confianza real (ya señalada indirectamente en la auditoría de seguridad: el socket exige mismo UID, pero una vez adentro, nada distingue "lo escribió un humano" de "lo escribió un agente").

**Investigación previa (confirmada en este mismo repo, no inventada):** el mecanismo ya existe parcialmente — `Vt::agent_status()` (Task 33) muestra si el PROGRAMA que corre adentro (ej. `claude`) está trabajando, pero no dice nada sobre si ALGUIEN MÁS (vía el socket) le está mandando teclas a esa sesión. Son 2 señales distintas y complementarias: "el programa de adentro está pensando" vs "algo de afuera me está manipulando ahora mismo".

**Alcance v1 — 2 piezas:**
1. **Indicador visual en vivo**: cuando un `send_input` llega por el socket de control (Task 35) a un pane, ese pane muestra un borde/indicador distinto (color propio, ej. violeta, distinto del borde de foco de Task 30 y del punto de agent_status de Task 33) durante una ventana corta de tiempo (mismo mecanismo de timer que el bell flash de Task 28) — así Nestor ve EN VIVO, mirando la ventana, que algo externo está tipeando ahí, sin tener que leer logs.
2. **Log de actividad del socket, consultable**: cada `send_input` real que pasó por el socket queda registrado (timestamp, pane_id, cuántos bytes, nunca el contenido completo si es muy largo — un resumen) en un buffer en memoria acotado (ej. últimas 200 entradas, igual de criterio que `MAX_TRACKED_BLOCKS`), visible desde una fila nueva en el panel de preferencias (sección Global o una nueva, con criterio) o como un verbo nuevo del socket mismo (`op: "activity_log"`) para que un agente externo pueda auditarse a sí mismo también.

**Files:**
- Modify: `monkeyshell/src/control_socket.rs` (cada `send_input` procesado emite también un evento de actividad hacia el canal del event loop, con timestamp+pane_id+byte_count)
- Modify: `monkeyshell/src/session.rs`/`main.rs` (`Pane` gana algo como `external_input_flash_started: Option<Instant>`, mismo patrón que `bell_flash_started` de Task 28; buffer acotado de actividad reciente en `App`)
- Modify: `monkeyshell_renderer/src/lib.rs` (borde/indicador visual distinto para "pane recibiendo input externo ahora", mismo mecanismo de quad que el borde de foco de Task 30 — color distinto, nunca el mismo que foco para no confundir)
- Modify: `monkeyshell/src/main.rs` (fila/sección nueva en preferencias o verbo nuevo del socket para consultar el log)

**Steps:**
- [ ] Step 1: confirmar el punto exacto donde `send_input` ya procesa la escritura real al pty (Task 35) y enganchar ahí el evento de actividad, sin duplicar lógica.
- [ ] Step 2: indicador visual con timer (reusar el patrón exacto de `bell_flash_active`/`BELL_FLASH_DURATION` de Task 28, solo con su propio color y su propio campo de estado — no mezclar con el flash de bell).
- [ ] Step 3: buffer de actividad acotado en `App` + exposición (panel de preferencias y/o verbo del socket — decidir con criterio cuál primero, ídealmente ambos si no cuesta mucho más).
- [ ] Step 4: tests — la función pura de "¿sigue activo el flash de input externo?" (mismo patrón que bell); el buffer de actividad nunca crece sin límite (igual criterio que `MAX_TRACKED_BLOCKS`); un `send_input` real por el socket en un test de integración (ya existe el patrón, Task 35 lo probó así) deja una entrada en el log.
- [ ] Step 5: `cargo test --workspace`, `cargo clippy --workspace --all-targets -- -D warnings`, commit.
- [ ] Step 6: verificación manual (Nestor, pendiente — yo mismo puedo probar esto parcialmente vía el socket como hice con Task 35, igual queda la parte visual para él): mandar un `send_input` por el socket desde un script externo mientras MonkeyShell está abierto, confirmar que el pane se marca visualmente y que la actividad queda en el log.

**Nota de secuencia:** independiente de Task 43/44/45 en zona de código, pero construye sobre el socket de control (Task 35) y el bell flash (Task 28) ya existentes — bajo riesgo, alto valor de confianza/transparencia.

### Task 47: interruptores de funcionalidad en preferencias (pedido explícito de Nestor)

**Contexto:** confirmado leyendo el código real antes de prometer nada: hoy el panel de preferencias solo tiene UN checkbox ("Custom selection color", de Task 24) — ninguna de las features agregadas en M2 (indicador de agente, flash de input externo, notificaciones de escritorio, URLs clickeables, socket de control) tiene forma de desactivarse. Nestor pidió explícito poder prender/apagar funcionalidades desde el panel.

**Qué se vuelve togglable (todas por defecto `true` excepto donde se indica, para no romper comportamiento ya verificado en vivo):**
- Indicador visual de estado de agente (Task 33)
- Flash de input externo (Task 46)
- Bell visual (Task 28)
- Notificaciones de escritorio por cambio de estado de agente (Task 44)
- URLs clickeables (Task 36)
- **Socket de control (Task 35) — caso especial, pensarlo con más criterio:** es la pieza de mayor superficie de seguridad de todo el proyecto (otro proceso puede leer/escribir paneles). Evaluar con criterio si el default debería seguir siendo `true` (como está hoy, local-UID-only) o pasar a `false` por defecto ahora que es opt-out real — documentar la decisión tomada y por qué, no solo implementarla sin más. Si se apaga, el servidor no debe ni siquiera bindear el socket (no solo ignorar mensajes).

**Files:**
- Modify: `monkeyshell_config/src/lib.rs` (nueva estructura de flags en `Config`, ej. `Features { agent_status_indicator: bool, external_input_flash: bool, bell_flash: bool, agent_notifications: bool, clickable_urls: bool, control_socket: bool }` o el nombre que tenga más sentido, defaults según arriba)
- Modify: `monkeyshell/src/main.rs` (sección de preferencias nueva o dentro de Global — con criterio; cada feature gatea su propio código ya existente detrás del flag correspondiente, sin duplicar lógica — apagar un flag debe ser literalmente "no ejecutar ese camino", no un camino paralelo)

**Steps:**
- [ ] Step 1: diseñar la estructura `Features`/dónde vive en `Config`, con el caso especial del socket de control decidido y documentado (default `true` u `false`, con la razón).
- [ ] Step 2: gatear cada feature existente detrás de su flag, en el punto exacto donde ya se ejecuta hoy (no inventar un camino nuevo).
- [ ] Step 3: UI de preferencias — checkboxes por feature, aplicar en vivo donde sea razonable (ej. apagar notificaciones corta inmediatamente; apagar el socket de control probablemente necesita reiniciar la app para cerrarlo limpio — decidir con criterio y documentarlo si no se puede en caliente).
- [ ] Step 4: tests — cada flag en `false` realmente impide que su efecto ocurra (ej. con `agent_notifications=false`, `should_notify_agent_status_transition` nunca se llega a invocar o su resultado se ignora — confirmar el punto exacto donde se gatea); defaults correctos al cargar un config viejo sin estos campos (`#[serde(default)]`, nunca romper un config existente).
- [ ] Step 5: `cargo test --workspace`, `cargo clippy --workspace --all-targets -- -D warnings`, commit.
- [ ] Step 6: verificación manual (Nestor, pendiente).

**Nota de secuencia:** toca muchas zonas ya existentes (una por feature) pero cada gate es chico y aislado — bajo riesgo real pese a tocar varios archivos.

## Self-Review

1. **Cobertura:** las 3 piezas que Nestor aprobó explícitamente, en el orden que pidió.
2. **Nada inventado sin investigar primero:** OSC 7501 y OSC 133 son protocolos reales ya publicados/cuasi-estándar, no inventados por este proyecto — Task 33 y 34 tienen un step explícito de confirmar el formato exacto antes de prometer el parsing.
3. **Riesgo más alto, con nombre:** Task 35 (el socket) — superficie de IPC nueva, con el check de UID como gate no negociable antes de cualquier otra cosa.
4. **Fuera de alcance a propósito:** interoperar DIRECTO con Rex o con el protocolo exacto de `cmux` (son productos cerrados/de otra plataforma) — se adopta el ESTÁNDAR publicado (OSC 7501) pero el socket de control es diseño propio de MonkeyShell, documentado como tal.

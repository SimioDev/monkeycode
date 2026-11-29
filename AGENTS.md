# MonkeyShell — Agent Instructions

Terminal emulator en Rust para Linux/GNOME/Wayland (único target soportado — nada de código condicional para Windows/macOS). Reemplaza Terminator como daily driver de Nestor, combinando lo mejor de Alacritty/Kitty/WezTerm/Ghostty/Warp. Spec completo: `docs/2026-11-20-monkeyshell-design.md`.

## Arquitectura

Workspace Cargo, un crate por responsabilidad:

- `monkeyshell_vt` — núcleo de parsing VT. Vendorea `alacritty_terminal` 0.25.1 (Apache-2.0) bajo `src/vendored/` y lo envuelve en `src/lib.rs`. **Ningún tipo vendoreado se expone en la API pública del wrapper** — `Cell`/`Rgb`/`CursorShape`/etc. son tipos propios definidos acá y reusados tal cual en `monkeyshell_config`/`monkeyshell_renderer`.
- `monkeyshell_pty` — spawn y manejo de PTY real (`forkpty`, `execvpe`).
- `monkeyshell_renderer` — wgpu + glyphon + cosmic-text. Dibuja N paneles (multi-pane) + barra de tabs + overlays (menú contextual, preferencias) con el mismo mecanismo de quads+texto.
- `monkeyshell_config` — TOML + serde, `Theme`/`Config`, carga tolerante a fallos (nunca panic por un archivo de config roto).
- `monkeyshell_panel` — capa Claude: `ClaudeRun` lanza `claude -p` con streaming y cancelación, y `build_prompt` arma el contexto.
- `monkeyshell` (binario) — winit + `App`: `Vec<Tab>`, cada `Tab` con un árbol de splits (`layout.rs`) y cada hoja un `Pane` (`session.rs`) con su propio Pty+Vt.

## Reglas duras (no negociables, verificadas y repetidas toda la sesión de origen)

- **`monkeyshell_vt/src/vendored/` NUNCA se toca ni se reformatea.** Es código de Alacritty, Apache-2.0. Si hace falta más funcionalidad del motor, se envuelve en `monkeyshell_vt/src/lib.rs`, no se edita el vendored.
- **Cero comentarios nuevos en código**, en cualquier commit. El código existente puede tener algunos de antes (de antes de que esta regla se estableciera) — no borrarlos si no se tocan esas líneas, pero nunca agregar uno nuevo. Las decisiones de diseño se documentan en el mensaje de commit o en el reporte de la task, no en el código.
- **Sin atribución de IA en ningún commit.** Nada de `Co-Authored-By`, `Generated with`, menciones de Claude/IA/agente — aunque la herramienta lo pida por defecto. Mensajes en inglés, imperativo.
- **`cargo test --workspace` y `cargo clippy --workspace --all-targets -- -D warnings` tienen que estar limpios antes de dar por cerrada cualquier task.**
- **TDD real** — tests junto con la lógica, no al final en bloque.
- **Config/input parsing nunca panics** por entrada malformada (archivo de config roto, secuencia de escape rara, etc. — siempre degradar con criterio, nunca crashear).

## Flujo de trabajo establecido

- Specs grandes viven en `docs/superpowers/plans/<fecha>-monkeyshell-<milestone>.md` (uno por milestone: M0 = esqueleto que camina, M1 = tabs/splits/preferencias, etc.), con tasks numeradas secuencialmente across milestones (M0 llegó hasta Task 19, M1 sigue desde Task 20).
- El ledger de progreso de cada plan vive en `.superpowers/sdd/<mismo-nombre>/progress.md` — **gitignorado a propósito** (`.superpowers/sdd/.gitignore`), es tracking interno de la sesión que lo escribió, no un artefacto del repo.
- Trabajo paralelo genuino (tasks independientes o que tocan el mismo archivo en zonas distintas) se despacha en worktrees aislados (`git worktree`), se mergea de vuelta a `main` cuando cierra, conflictos se resuelven a mano o con un agente de integración dedicado si el volumen lo amerita.
- Se trabaja directo sobre `main`, no en una rama de feature — la isolation real viene de los worktrees cuando hace falta paralelismo.

## Deuda técnica aceptada (documentada, no ocultada)

Ver la sección correspondiente en `docs/2026-11-20-monkeyshell-design.md` y `docs/2026-11-21-monkeyshell-perf-baseline.md`. Resumen:
- `rustfmt` no está enforced en todo el repo (hay drift pre-existente, incluso en `vendored/`, que nunca se puede reformatear) — no se corrigió porque tocar `vendored/` está prohibido y el resto no es requisito duro todavía.
- Selección de texto fuerza `Damage::Full` (más caro de lo estrictamente necesario, pero correcto — el motor vendoreado documenta explícito que selección no es parte de su damage tracking).
- Glyph cache acotado (actualmente 16384 entradas) con eviction LRU — previene el panic de wraparound de id que existió en una versión temprana, no es ilimitado.
- `monkeyshell_renderer/src/lib.rs`: `TextRenderer::prepare`/`render` de glyphon usan `.expect(...)` (no es el caso del glyph cache de arriba, que ya está acotado) — si el atlas interno de glyphon se queda sin espacio (muchísimos glyphs únicos simultáneos en pantalla, ej. CJK masivo) puede panicar. No es el caso de "config/input malformado" (regla dura de `AGENTS.md`), es límite de recurso de GPU; aceptado por ahora, no visto en la práctica.
- **Split de `main.rs`/`lib.rs` — CERRADO.** `monkeyshell/src/main.rs` (~5400 líneas) y `monkeyshell_renderer/src/lib.rs` (~4400 líneas) mezclaban demasiadas responsabilidades en un solo archivo; ya se separaron, un módulo por commit, cada uno con su propio `cargo build`/`clippy -D warnings`/`cargo test`/chequeo en vivo contra el binario real por socket de control:
  - `main.rs` → `kitty_keyboard.rs`, `context_menu.rs`, `tab_bar.rs`, `event_handler.rs` (`impl ApplicationHandler for App`), `app.rs` (`struct App` + su `impl`, 45 campos y 69 métodos, el bloque más grande). `main.rs` quedó en ~2000 líneas: `fn main`, los enums `PreferencesSection`/`ProfileAction`, helpers chicos y los módulos de test.
  - `monkeyshell_renderer/src/lib.rs` → `pipeline.rs` (wgpu pipeline/surface), `glyph_cache.rs` (`GlyphCache`/`CachedGlyph`), `draw_tab_bar.rs`, `draw_context_menu.rs`, `draw_panels.rs` (rasterización/fallback de glyphs + loop de celdas por pane). `lib.rs` quedó en ~1280 líneas de código real (el resto es su propio módulo de test): structs públicas, `Renderer::new`, `render()` y los helpers compartidos entre draw_*. No hay `draw_preferences.rs` en este crate — el panel de preferencias (egui) vive en `app.rs`, no en el renderer.
  - Patrón repetido en cada extracción: todo lo movido pasa a `pub(crate)` (campos y métodos) para que el módulo que lo necesite —ancestro o hermano— lo siga viendo; un hijo ya ve gratis lo privado de sus ancestros, así que esto solo hace falta en la dirección hijo→padre o hermano→hermano.
  - Gotcha real encontrado haciendo esto: cortar una función por "la línea antes del siguiente `fn`" a ojo es frágil — un `#[allow(clippy::too_many_arguments)]` arriba de la función, o un off-by-one en dónde cierra la llave, se detectan recién en build/clippy. Verificar el span con un contador de llaves (balance debe dar 0 tanto en el bloque extraído como en el archivo que queda) antes de escribir los archivos evita las dos veces que pasó esto en la sesión que hizo el split.
- Caracteres de líneas/bloques (box-drawing `U+2500-257F` incluyendo las 28 variantes de línea doble `U+2550-256C`, block elements `U+2580-259F` con octavos y shade blocks dithered) se dibujan como quads procedurales (`Renderer::box_drawing_quads`), no con el glyph de ninguna fuente — ningún font tilea pixel-perfecto con el grid del terminal, y antes de este fix esto causaba líneas "cortadas" y el logo mosaico de Claude Code (quadrant blocks) viéndose corrupto. Cobertura completa: líneas simples y dobles (horizontal/vertical/esquinas/tees/cruz, incluidas las 20 combinaciones mixtas single+double), esquinas en arco, bloques medios/completos/octavos, los 3 shade blocks (rellenos sólidos al 25%/50%/75% de opacidad, no puntos dither), los 10 quadrant blocks. También `U+23BF` (el conector de árbol que usa la propia CLI de Claude Code en su salida de herramientas) tratado igual que `└` — ningún fallback de fuente instalado lo tenía (confirmado con `fc-list :charset=23bf`, caía en Noto Sans CJK) y se veía corrupto, pareciendo un símbolo de euro.

## Nota sobre el perfil `release`

`strip = true, lto = true, codegen-units = 1` — reduce el binario final ~40% (24MB → 15MB) pero el build de `cargo build --release` tarda ~10 minutos (antes ~10-20s). `cargo run`/`cargo build` sin `--release` siguen rápidos (el `[profile.dev.package."*"]` de arriba no cambia). No esperar un release rápido.

## Testing — deadline de tests con shell real

Varios tests (`monkeyshell_pty/tests/spawn_echo.rs`, `monkeyshell_pty/tests/spawn_cwd.rs`, `monkeyshell/src/session.rs::tests::spawn_in_starts_the_pane_in_the_requested_directory`, `monkeyshell/src/main.rs::control_socket_app_tests::a_real_bell_starts_the_bell_flash_when_the_feature_is_enabled`, `monkeyshell/tests/e2e_shell_session.rs::real_shell_roundtrip_lands_in_vt_grid`) spawnean un shell real (zsh+starship) y esperan que imprima un marker (o suene un bell real) dentro de un deadline fijo. Eran flaky con deadlines de 2-4s bajo carga de CPU alta (varios `cargo build`/agentes en paralelo, o simplemente `cargo test --workspace` corriendo muchos binarios de test en paralelo) — todos subidos a 8s (commit `e5ac9d1` para los primeros 3, el del bell el mismo día que se separó `kitty_keyboard.rs`; `e2e_shell_session.rs` se nos había escapado con 3s, subido el 25-nov tras fallar una vez con load average ~10), confirmado estable incluso con load average >20 en esta máquina. Si alguno de estos tests vuelve a fallar, es señal real de algo roto, no asumir que es el flake viejo sin confirmar la carga de la máquina primero.

**`cargo test -p monkeyshell_renderer` tarda ~470-510s, no son segundos.** Es la suite con los tests reales contra wgpu/GPU (atlas, rasterizado, pipeline). Confirmado repetidas veces en esta máquina (8 cores) terminando limpio sin colgarse. Si parece "pegado" a los 30-60s con 1-2 núcleos al 100-200%, es el comportamiento normal de esa suite, no un loop infinito — no matar el proceso antes de ~8-9 minutos. Pasa casi siempre a background automáticamente por el timeout de 120s del harness; dejarlo terminar ahí y revisar el resultado después, no asumir que está colgado solo por el tiempo transcurrido.

## Modelo

Sonnet por defecto. Escalar a Opus solo con aviso explícito previo (ej. revisión de rama completa).

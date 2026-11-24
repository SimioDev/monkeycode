# MonkeyCode — Agent Instructions

Terminal emulator en Rust para Linux/GNOME/Wayland (único target soportado — nada de código condicional para Windows/macOS). Reemplaza Terminator como daily driver de Nestor, combinando lo mejor de Alacritty/Kitty/WezTerm/Ghostty/Warp. Spec completo: `docs/2026-11-20-monkeycode-design.md`.

## Arquitectura

Workspace Cargo, un crate por responsabilidad:

- `monkeycode_vt` — núcleo de parsing VT. Vendorea `alacritty_terminal` 0.25.1 (Apache-2.0) bajo `src/vendored/` y lo envuelve en `src/lib.rs`. **Ningún tipo vendoreado se expone en la API pública del wrapper** — `Cell`/`Rgb`/`CursorShape`/etc. son tipos propios definidos acá y reusados tal cual en `monkeycode_config`/`monkeycode_renderer`.
- `monkeycode_pty` — spawn y manejo de PTY real (`forkpty`, `execvpe`).
- `monkeycode_renderer` — wgpu + glyphon + cosmic-text. Dibuja N paneles (multi-pane) + barra de tabs + overlays (menú contextual, preferencias) con el mismo mecanismo de quads+texto.
- `monkeycode_config` — TOML + serde, `Theme`/`Config`, carga tolerante a fallos (nunca panic por un archivo de config roto).
- `monkeycode_panel` — stub, integración futura con Claude Code (M2, no empezado).
- `monkeycode` (binario) — winit + `App`: `Vec<Tab>`, cada `Tab` con un árbol de splits (`layout.rs`) y cada hoja un `Pane` (`session.rs`) con su propio Pty+Vt.

## Reglas duras (no negociables, verificadas y repetidas toda la sesión de origen)

- **`monkeycode_vt/src/vendored/` NUNCA se toca ni se reformatea.** Es código de Alacritty, Apache-2.0. Si hace falta más funcionalidad del motor, se envuelve en `monkeycode_vt/src/lib.rs`, no se edita el vendored.
- **Cero comentarios nuevos en código**, en cualquier commit. El código existente puede tener algunos de antes (de antes de que esta regla se estableciera) — no borrarlos si no se tocan esas líneas, pero nunca agregar uno nuevo. Las decisiones de diseño se documentan en el mensaje de commit o en el reporte de la task, no en el código.
- **Sin atribución de IA en ningún commit.** Nada de `Co-Authored-By`, `Generated with`, menciones de Claude/IA/agente — aunque la herramienta lo pida por defecto. Mensajes en inglés, imperativo.
- **`cargo test --workspace` y `cargo clippy --workspace --all-targets -- -D warnings` tienen que estar limpios antes de dar por cerrada cualquier task.**
- **TDD real** — tests junto con la lógica, no al final en bloque.
- **Config/input parsing nunca panics** por entrada malformada (archivo de config roto, secuencia de escape rara, etc. — siempre degradar con criterio, nunca crashear).

## Flujo de trabajo establecido

- Specs grandes viven en `docs/superpowers/plans/<fecha>-monkeycode-<milestone>.md` (uno por milestone: M0 = esqueleto que camina, M1 = tabs/splits/preferencias, etc.), con tasks numeradas secuencialmente across milestones (M0 llegó hasta Task 19, M1 sigue desde Task 20).
- El ledger de progreso de cada plan vive en `.superpowers/sdd/<mismo-nombre>/progress.md` — **gitignorado a propósito** (`.superpowers/sdd/.gitignore`), es tracking interno de la sesión que lo escribió, no un artefacto del repo.
- Trabajo paralelo genuino (tasks independientes o que tocan el mismo archivo en zonas distintas) se despacha en worktrees aislados (`git worktree`), se mergea de vuelta a `main` cuando cierra, conflictos se resuelven a mano o con un agente de integración dedicado si el volumen lo amerita.
- Se trabaja directo sobre `main`, no en una rama de feature — la isolation real viene de los worktrees cuando hace falta paralelismo.

## Deuda técnica aceptada (documentada, no ocultada)

Ver la sección correspondiente en `docs/2026-11-20-monkeycode-design.md` y `docs/2026-11-21-monkeycode-perf-baseline.md`. Resumen:
- `rustfmt` no está enforced en todo el repo (hay drift pre-existente, incluso en `vendored/`, que nunca se puede reformatear) — no se corrigió porque tocar `vendored/` está prohibido y el resto no es requisito duro todavía.
- Selección de texto fuerza `Damage::Full` (más caro de lo estrictamente necesario, pero correcto — el motor vendoreado documenta explícito que selección no es parte de su damage tracking).
- Glyph cache acotado (actualmente 16384 entradas) con eviction LRU — previene el panic de wraparound de id que existió en una versión temprana, no es ilimitado.
- `monkeycode_renderer/src/lib.rs`: `TextRenderer::prepare`/`render` de glyphon usan `.expect(...)` (no es el caso del glyph cache de arriba, que ya está acotado) — si el atlas interno de glyphon se queda sin espacio (muchísimos glyphs únicos simultáneos en pantalla, ej. CJK masivo) puede panicar. No es el caso de "config/input malformado" (regla dura de `AGENTS.md`), es límite de recurso de GPU; aceptado por ahora, no visto en la práctica.
- `monkeycode/src/main.rs` (~5000 líneas) y `monkeycode_renderer/src/lib.rs` (~4400 líneas) mezclan demasiadas responsabilidades en un solo archivo. Split propuesto (no aplicado — mecánicamente seguro por las reglas de privacidad de Rust, un módulo hijo ve los ítems privados de sus ancestros, pero mover ~9000 líneas sin poder verificar render visual en vivo es riesgo real, no bajo):
  - `main.rs` → `kitty_keyboard.rs` (encoding Kitty keyboard protocol), `context_menu.rs` (`MenuAction`/`ContextMenu`/build-position-hit_test-resolve), `tab_bar.rs` (`TabBar`/build/hit_test), `app.rs` (`struct App` + su `impl`, el bloque más grande), `event_handler.rs` (`impl ApplicationHandler for App`). `main.rs` queda con `fn main`, paths de config/layouts y los helpers compartidos chicos (flash timers, agent status, clipboard).
  - `monkeycode_renderer/src/lib.rs` → `pipeline.rs` (wgpu pipeline/surface, `build_quad_pipeline`, `reconfigure_alpha_mode`, resize), `glyph_cache.rs` (`GlyphCache`/`CachedGlyph`/fallback lookup), `draw_panels.rs` (loop de celdas/quads por pane), `draw_tab_bar.rs`, `draw_context_menu.rs`, `draw_preferences.rs` (panel egui). `lib.rs` queda con las structs públicas, `Renderer::new` y la orquestación de `render()`.
  - Hacerlo cuando Nestor pueda confirmar visualmente después del split (riesgo real: romper algo que `cargo test`/`clippy` no detectan, como orden de draw calls o un borrow sutil).
- Caracteres de líneas/bloques (box-drawing `U+2500-257F` incluyendo las 28 variantes de línea doble `U+2550-256C`, block elements `U+2580-259F` con octavos y shade blocks dithered) se dibujan como quads procedurales (`Renderer::box_drawing_quads`), no con el glyph de ninguna fuente — ningún font tilea pixel-perfecto con el grid del terminal, y antes de este fix esto causaba líneas "cortadas" y el logo mosaico de Claude Code (quadrant blocks) viéndose corrupto. Cobertura completa: líneas simples y dobles (horizontal/vertical/esquinas/tees/cruz, incluidas las 20 combinaciones mixtas single+double), esquinas en arco, bloques medios/completos/octavos, los 3 shade blocks (rellenos sólidos al 25%/50%/75% de opacidad, no puntos dither), los 10 quadrant blocks.

## Nota sobre el perfil `release`

`strip = true, lto = true, codegen-units = 1` — reduce el binario final ~40% (24MB → 15MB) pero el build de `cargo build --release` tarda ~10 minutos (antes ~10-20s). `cargo run`/`cargo build` sin `--release` siguen rápidos (el `[profile.dev.package."*"]` de arriba no cambia). No esperar un release rápido.

## Testing — deadline de tests con shell real

Varios tests (`monkeycode_pty/tests/spawn_echo.rs`, `monkeycode_pty/tests/spawn_cwd.rs`, `monkeycode/src/session.rs::tests::spawn_in_starts_the_pane_in_the_requested_directory`, `monkeycode/src/main.rs::control_socket_app_tests::a_real_bell_starts_the_bell_flash_when_the_feature_is_enabled`) spawnean un shell real (zsh+starship) y esperan que imprima un marker (o suene un bell real) dentro de un deadline fijo. Eran flaky con deadlines de 2-4s bajo carga de CPU alta (varios `cargo build`/agentes en paralelo, o simplemente `cargo test --workspace` corriendo muchos binarios de test en paralelo) — todos subidos a 8s (commit `e5ac9d1` para los primeros 3, el del bell el mismo día que se separó `kitty_keyboard.rs`), confirmado estable incluso con load average >20 en esta máquina. Si alguno de estos tests vuelve a fallar, es señal real de algo roto, no asumir que es el flake viejo sin confirmar la carga de la máquina primero.

## Modelo

Sonnet por defecto. Escalar a Opus solo con aviso explícito previo (ej. revisión de rama completa).

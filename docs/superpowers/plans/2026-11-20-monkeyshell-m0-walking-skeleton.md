# MonkeyShell M0 — Esqueleto que camina — Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Una ventana nativa en Linux/GNOME/Wayland, renderizada por GPU, donde corre una sesión real de zsh — tipear, ver el prompt de starship, ejecutar comandos, ver su output — sin tabs, splits, Blocks, panel Claude ni quick-terminal todavía. Es la base sobre la que se construye todo lo demás.

**Architecture:** Workspace Cargo con 6 crates separados por responsabilidad (núcleo VT vendoreado, PTY, renderer wgpu+glyphon, config TOML, panel — stub en M0 —, binario). El binario conecta: PTY produce bytes → núcleo VT los parsea a una grilla de celdas → renderer dibuja la grilla cada frame; el teclado de winit escribe bytes de vuelta al PTY.

**Tech Stack:** Rust (edición 2021+), `alacritty_terminal` 0.25.1 vendoreado (Apache-2.0), `wgpu`, `glyphon`, `winit`, `toml` + `serde`.

**Spec:** `/home/gopenux/Desktop/Projects/personal/monkeyshell/docs/2026-11-20-monkeyshell-design.md`

## Global Constraints

- Linux/Wayland (GNOME) únicamente — nada de código condicional para Windows/macOS en v1.
- Sin sudo local — todo build/instalación vía `cargo`/`rustup` en user space.
- Shell por defecto: `$SHELL` del entorno, fallback `/bin/zsh` si no está seteada.
- Licencia del código vendoreado de Alacritty: **Apache-2.0**. Obligatorio en el repo: archivo `LICENSE` completo de Alacritty, archivo `NOTICE` propagado si Alacritty tiene uno, y cada archivo vendoreado que se modifique debe llevar un comentario visible al inicio indicando que fue modificado respecto al original.
- No tocar `~/.zshrc`/`starship.toml` en este plan (M0 no necesita OSC 133 todavía — eso es un plan posterior, de Blocks).
- Commits frecuentes, uno por step de "Commit" — mensaje en inglés, imperativo, sin firma ni atribución añadida por el agente.

## Review Focus

- **Input no-ASCII (acentos, ñ):** Nestor escribe en español. Si el parser VT o el renderer asumen 1 byte = 1 columna, "ñ"/tildes rompen el grid o el cursor se desalinea. Cubierto en Task 2 (feed de UTF-8 multibyte) y Task 6 (input de teclado con layout ES).
- **Resize de ventana sin avisar al PTY:** si el usuario cambia el tamaño de la ventana y el PTY no recibe `SIGWINCH` con las nuevas filas/columnas, apps como `vim`/`htop` quedan dibujando con el tamaño viejo. Cubierto en Task 3 y Task 6.
- **El shell hijo termina (usuario hace `exit` o mata el proceso):** la app no debe crashear ni quedar colgada esperando un PTY muerto. Cubierto en Task 3.
- **Output del PTY más rápido que el render (`yes`, `cat archivo-grande`):** si no hay backpressure, el canal entre el hilo lector del PTY y el loop de render puede crecer sin límite. Cubierto en Task 3 y Task 6.
- **Vendoring sin cumplir Apache-2.0:** si se copia el código de Alacritty sin LICENSE/NOTICE/marcado de archivos modificados, el repo queda en infracción de licencia desde el primer commit. Cubierto en Task 2.

---

### Task 1: Workspace scaffold

**Files:**
- Create: `Cargo.toml` (workspace root)
- Create: `monkeyshell_vt/Cargo.toml`, `monkeyshell_vt/src/lib.rs` (stub)
- Create: `monkeyshell_pty/Cargo.toml`, `monkeyshell_pty/src/lib.rs` (stub)
- Create: `monkeyshell_renderer/Cargo.toml`, `monkeyshell_renderer/src/lib.rs` (stub)
- Create: `monkeyshell_config/Cargo.toml`, `monkeyshell_config/src/lib.rs` (stub)
- Create: `monkeyshell_panel/Cargo.toml`, `monkeyshell_panel/src/lib.rs` (stub, vacío — se implementa en un plan posterior)
- Create: `monkeyshell/Cargo.toml`, `monkeyshell/src/main.rs` (stub `fn main() {}`)
- Create: `.gitignore` (`/target`, `Cargo.lock` si se decide no versionarlo — versionar sí, es un binario final, así que NO ignorarlo)

**Interfaces:**
- Produces: workspace que compila; cada crate stub expone un `pub fn placeholder() {}` temporal, reemplazado en su propio task.

- [ ] **Step 1: `git init` y commit vacío inicial**

```bash
cd /home/gopenux/Desktop/Projects/personal/monkeyshell
git init
git commit --allow-empty -m "chore: init repository"
```

- [ ] **Step 2: Crear `.gitignore` con `/target`**

- [ ] **Step 3: Crear `Cargo.toml` workspace raíz**

```toml
[workspace]
resolver = "2"
members = ["monkeyshell_vt", "monkeyshell_pty", "monkeyshell_renderer", "monkeyshell_config", "monkeyshell_panel", "monkeyshell"]
```

- [ ] **Step 4: Crear los 6 sub-crates con `cargo new --lib <nombre>` (los 5 libs) y `cargo new --bin monkeyshell`**

- [ ] **Step 5: Verificar que el workspace compila**

Run: `cargo build --workspace`
Expected: compila sin errores (6 crates, todos vacíos/stub).

- [ ] **Step 6: Commit**

```bash
git add -A
git commit -m "chore: scaffold cargo workspace with 6 crates"
```

---

### Task 2: `monkeyshell_vt` — vendorear alacritty_terminal 0.25.1

**Files:**
- Create: `monkeyshell_vt/vendor/LICENSE` (texto completo Apache-2.0 de Alacritty)
- Create: `monkeyshell_vt/vendor/NOTICE` (si Alacritty publica uno; si no existe upstream, documentar en el commit que no aplica)
- Create: `monkeyshell_vt/src/vendored/` (fuente copiada de `alacritty_terminal` 0.25.1: parser, grid, modos, etc.)
- Create: `monkeyshell_vt/src/lib.rs` (API pública envolvente)
- Test: `monkeyshell_vt/tests/feed_basic.rs`

**Interfaces:**
- Produces:
  - `pub struct Vt` — instancia del motor VT.
  - `pub fn Vt::new(rows: u16, cols: u16) -> Vt`
  - `pub fn Vt::feed(&mut self, bytes: &[u8])` — alimenta bytes crudos (incluye UTF-8 multibyte) al parser.
  - `pub fn Vt::cell(&self, row: u16, col: u16) -> Cell` donde `Cell { c: char, fg: Rgb, bg: Rgb }` (tipos mínimos, sin bold/italic todavía — eso lo exige un plan posterior si hace falta).
  - `pub fn Vt::resize(&mut self, rows: u16, cols: u16)`

- [ ] **Step 1: Copiar el código fuente de `alacritty_terminal` 0.25.1 a `monkeyshell_vt/src/vendored/`**

Descargar el tag `v0.25.1` del repo de Alacritty (`alacritty_terminal/src/`), copiar tal cual. Añadir al inicio de cada archivo copiado un comentario: `// Vendored from alacritty_terminal 0.25.1 (Apache-2.0), unmodified unless noted.` En los que sí se toquen (si hace falta algún ajuste de API para esta integración), cambiar el comentario a `..., modified: <qué y por qué>`.

- [ ] **Step 2: Añadir `LICENSE` y `NOTICE` (si aplica) de Alacritty en `monkeyshell_vt/vendor/`**

- [ ] **Step 3: Escribir el test que falla primero**

```rust
// monkeyshell_vt/tests/feed_basic.rs
#[test]
fn feed_ansi_color_and_utf8() {
    let mut vt = monkeyshell_vt::Vt::new(1, 10);
    vt.feed(b"A\x1b[31mB\x1b[0mC\xc3\xb1"); // 'A', 'B' rojo, 'C', 'ñ'
    assert_eq!(vt.cell(0, 0).c, 'A');
    assert_eq!(vt.cell(0, 1).c, 'B');
    assert_eq!(vt.cell(0, 1).fg, monkeyshell_vt::Rgb { r: 0xcc, g: 0x00, b: 0x00 }); // rojo Tango/Terminator
    assert_eq!(vt.cell(0, 2).c, 'C');
    assert_eq!(vt.cell(0, 3).c, 'ñ');
}
```

- [ ] **Step 4: Run test, verificar que falla**

Run: `cargo test -p monkeyshell_vt feed_ansi_color_and_utf8`
Expected: FAIL (API `Vt`/`Rgb`/`feed`/`cell` no existen todavía)

- [ ] **Step 5: Implementar `lib.rs`** envolviendo el `Term`/`Grid` vendoreado para exponer exactamente `Vt::new`, `Vt::feed`, `Vt::cell`, `Vt::resize`, `Rgb`, `Cell` como arriba.

- [ ] **Step 6: Run test, verificar que pasa**

Run: `cargo test -p monkeyshell_vt feed_ansi_color_and_utf8`
Expected: PASS

- [ ] **Step 7: Commit**

```bash
git add monkeyshell_vt
git commit -m "feat(vt): vendor alacritty_terminal 0.25.1 and wrap minimal Vt API"
```

---

### Task 3: `monkeyshell_pty` — spawn de shell real

**Files:**
- Create: `monkeyshell_pty/src/lib.rs`
- Test: `monkeyshell_pty/tests/spawn_echo.rs`

**Interfaces:**
- Consumes: nada de otros crates propios (usa una crate externa de PTY en Unix, p.ej. la que ya trae vendoreada `alacritty_terminal` para esto, o `rustix`/`nix` si el wrapper de Task 2 no la expone — decisión del implementador, documentar cuál se usó).
- Produces:
  - `pub struct Pty` — proceso hijo + file descriptors.
  - `pub fn Pty::spawn(rows: u16, cols: u16) -> io::Result<Pty>` — lanza `$SHELL` (fallback `/bin/zsh`) en un PTY del tamaño dado.
  - `pub fn Pty::read(&mut self, buf: &mut [u8]) -> io::Result<usize>` — lectura no bloqueante u ofrece un canal/hilo propio (decisión del implementador; documentar).
  - `pub fn Pty::write(&mut self, bytes: &[u8]) -> io::Result<()>`
  - `pub fn Pty::resize(&mut self, rows: u16, cols: u16)` — debe emitir `SIGWINCH` al proceso hijo.
  - `pub fn Pty::try_wait(&mut self) -> Option<ExitStatus>` — para detectar que el hijo terminó sin bloquear.

- [ ] **Step 1: Escribir el test que falla primero**

```rust
// monkeyshell_pty/tests/spawn_echo.rs
#[test]
fn spawn_shell_and_run_command() {
    let mut pty = monkeyshell_pty::Pty::spawn(24, 80).unwrap();
    pty.write(b"echo monkeyshell-ok\n").unwrap();
    let mut out = Vec::new();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
    let mut buf = [0u8; 4096];
    while std::time::Instant::now() < deadline && !String::from_utf8_lossy(&out).contains("monkeyshell-ok\n") {
        if let Ok(n) = pty.read(&mut buf) {
            out.extend_from_slice(&buf[..n]);
        }
    }
    assert!(String::from_utf8_lossy(&out).contains("monkeyshell-ok"));
}
```

- [ ] **Step 2: Run test, verificar que falla**

Run: `cargo test -p monkeyshell_pty spawn_shell_and_run_command`
Expected: FAIL (crate `Pty` no existe)

- [ ] **Step 3: Implementar `Pty` con las firmas de arriba.** Resolución de shell: `std::env::var("SHELL").unwrap_or_else(|_| "/bin/zsh".into())`.

- [ ] **Step 4: Run test, verificar que pasa**

Run: `cargo test -p monkeyshell_pty spawn_shell_and_run_command`
Expected: PASS

- [ ] **Step 5: Escribir test de hijo terminado (no debe panicar)**

```rust
#[test]
fn try_wait_after_exit_does_not_panic() {
    let mut pty = monkeyshell_pty::Pty::spawn(24, 80).unwrap();
    pty.write(b"exit\n").unwrap();
    std::thread::sleep(std::time::Duration::from_millis(500));
    let _ = pty.try_wait(); // no debe panicar ni bloquear
}
```

- [ ] **Step 6: Run test, verificar que pasa (o ajustar implementación hasta que pase)**

Run: `cargo test -p monkeyshell_pty try_wait_after_exit_does_not_panic`
Expected: PASS

- [ ] **Step 7: Commit**

```bash
git add monkeyshell_pty
git commit -m "feat(pty): spawn user shell with resize and exit handling"
```

---

### Task 4: `monkeyshell_config` — carga de configuración mínima

**Files:**
- Create: `monkeyshell_config/src/lib.rs`
- Test: `monkeyshell_config/tests/load.rs`
- Test fixture: `monkeyshell_config/tests/fixtures/sample.toml`

**Interfaces:**
- Produces:
  - `pub struct Config { pub font_family: String, pub font_size: f32, pub colors: Theme }`
  - `pub struct Theme { pub background: Rgb, pub foreground: Rgb }` (reusa `monkeyshell_vt::Rgb` o define el suyo — documentar cuál).
  - `pub fn Config::default() -> Config` — valores: `font_family = "monospace"`, `font_size = 13.0`, tema oscuro básico.
  - `pub fn Config::load_or_default(path: &std::path::Path) -> Config` — si el archivo no existe o no parsea, devuelve `Config::default()` sin panicar.

- [ ] **Step 1: Escribir fixture `sample.toml`**

```toml
font_family = "JetBrains Mono"
font_size = 14.0

[colors]
background = "#1e1e2e"
foreground = "#cdd6f4"
```

- [ ] **Step 2: Escribir el test que falla primero**

```rust
#[test]
fn loads_valid_toml() {
    let cfg = monkeyshell_config::Config::load_or_default(std::path::Path::new("tests/fixtures/sample.toml"));
    assert_eq!(cfg.font_family, "JetBrains Mono");
    assert_eq!(cfg.font_size, 14.0);
}

#[test]
fn missing_file_returns_default() {
    let cfg = monkeyshell_config::Config::load_or_default(std::path::Path::new("tests/fixtures/does-not-exist.toml"));
    assert_eq!(cfg.font_family, "monospace");
}
```

- [ ] **Step 3: Run tests, verificar que fallan**

Run: `cargo test -p monkeyshell_config`
Expected: FAIL

- [ ] **Step 4: Implementar `Config`/`Theme` con `serde`+`toml`, parseo de color hex `"#rrggbb"` a `Rgb`.**

- [ ] **Step 5: Run tests, verificar que pasan**

Run: `cargo test -p monkeyshell_config`
Expected: PASS

- [ ] **Step 6: Commit**

```bash
git add monkeyshell_config
git commit -m "feat(config): load font/theme from TOML with safe defaults"
```

---

### Task 5: `monkeyshell_renderer` — atlas de glifos con glyphon

**Files:**
- Create: `monkeyshell_renderer/src/lib.rs`
- Test: `monkeyshell_renderer/tests/atlas.rs`

**Interfaces:**
- Consumes: `monkeyshell_vt::Cell` (Task 2), `monkeyshell_config::Config` (Task 4) para fuente/tamaño/colores.
- Produces:
  - `pub struct Renderer` — wrapper sobre `wgpu::Surface` + `glyphon` (`TextAtlas`, `TextRenderer`, `FontSystem`).
  - `pub fn Renderer::new(window: &winit::window::Window, config: &monkeyshell_config::Config) -> Renderer`
  - `pub fn Renderer::render(&mut self, cells: &[monkeyshell_vt::Cell], rows: u16, cols: u16)` — dibuja un frame.
  - `pub fn Renderer::glyph_count_for_ascii(&self) -> usize` — función auxiliar testeable sin ventana real: construye el atlas para el rango ASCII imprimible (32..127) y devuelve cuántos glifos únicos cachea.

- [ ] **Step 1: Escribir el test que falla primero (parte testeable sin GPU real headless)**

```rust
#[test]
fn ascii_atlas_has_95_printable_glyphs() {
    let r = monkeyshell_renderer::Renderer::glyph_count_for_ascii_standalone("monospace", 13.0);
    assert_eq!(r, 95); // 0x20..=0x7E inclusive
}
```

- [ ] **Step 2: Run test, verificar que falla**

Run: `cargo test -p monkeyshell_renderer`
Expected: FAIL

- [ ] **Step 3: Implementar `glyph_count_for_ascii_standalone` usando `glyphon::FontSystem` sin requerir `wgpu::Surface` (shaping puro).** Luego implementar `Renderer::new`/`Renderer::render` (estos dos no llevan test automatizado — requieren ventana real; se verifican manualmente en Task 6).

- [ ] **Step 4: Run test, verificar que pasa**

Run: `cargo test -p monkeyshell_renderer`
Expected: PASS

- [ ] **Step 5: Commit**

```bash
git add monkeyshell_renderer
git commit -m "feat(renderer): wgpu+glyphon surface setup and glyph atlas"
```

---

### Task 6: `monkeyshell` binario — ensamblado + verificación manual

**Files:**
- Modify: `monkeyshell/src/main.rs`
- Create: `monkeyshell/README.md` (cómo correrlo y qué verificar a mano)

**Interfaces:**
- Consumes: `monkeyshell_vt::Vt` (Task 2), `monkeyshell_pty::Pty` (Task 3), `monkeyshell_config::Config` (Task 4), `monkeyshell_renderer::Renderer` (Task 5).

- [ ] **Step 1: Implementar `main()`:** crea ventana `winit`, carga `Config::load_or_default`, crea `Pty::spawn`, crea `Vt::new` del tamaño inicial de la ventana en celdas, crea `Renderer::new`. `Pty::read` es no bloqueante y se llama directo desde el loop principal (sin hilo/canal aparte), con un tope de lecturas por tick para backpressure (ver Review Focus, cubierto en Task 9). En el loop de eventos de winit: evento de teclado → bytes a `Pty::write`; evento de resize → recalcular filas/columnas → `Vt::resize` + `Pty::resize`; cada frame → drenar el PTY (hasta el tope) → `Vt::feed` → `Renderer::render`.

- [ ] **Step 2: Escribir `README.md` con la verificación manual:**

```markdown
## Verificar M0 a mano
1. `cargo run -p monkeyshell`
2. Debe abrir una ventana y verse el prompt de zsh/starship.
3. Escribir `echo hola ñ` + Enter → debe verse "hola ñ" en el output, sin desalinear el cursor.
4. Redimensionar la ventana → correr `htop` o `vim` → debe redibujar al tamaño nuevo, no al viejo.
5. Escribir `exit` → la ventana no debe crashear (puede cerrarse o quedar en blanco, pero sin panic en la terminal donde se lanzó `cargo run`).
6. Correr `yes | head -100000` → no debe trabarse ni crecer memoria sin límite.
```

- [ ] **Step 3: Ejecutar la verificación manual completa (los 6 puntos de arriba) y confirmar cada uno.**

- [ ] **Step 4: Commit**

```bash
git add monkeyshell
git commit -m "feat: wire vt, pty, config and renderer into a working terminal window"
```

---

---

### Task 7: Test E2E del pipeline real (sin ventana gráfica)

**Files:**
- Create: `monkeyshell/tests/e2e_shell_session.rs`

**Interfaces:**
- Consumes: `monkeyshell_pty::Pty` (Task 3), `monkeyshell_vt::Vt` (Task 2), `monkeyshell_config::Config` (Task 4). No consume `monkeyshell_renderer` — esta prueba valida el pipeline de datos (shell real → PTY → parser VT → grid con el contenido correcto), no el dibujo en pantalla (eso lo cubre la verificación manual de Task 6).

- [ ] **Step 1: Escribir el test que falla primero**

```rust
// monkeyshell/tests/e2e_shell_session.rs
#[test]
fn real_shell_roundtrip_lands_in_vt_grid() {
    let mut pty = monkeyshell_pty::Pty::spawn(24, 80).unwrap();
    let mut vt = monkeyshell_vt::Vt::new(24, 80);

    pty.write(b"echo MONKEYSHELL_E2E_OK\n").unwrap();

    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
    let mut buf = [0u8; 4096];
    let mut seen = false;
    while std::time::Instant::now() < deadline && !seen {
        if let Ok(n) = pty.read(&mut buf) {
            vt.feed(&buf[..n]);
        }
        // Buscar la palabra en cualquier celda de la grilla, no asumir fila exacta
        // (el prompt de starship puede ocupar más de una línea antes del output).
        seen = (0..24).any(|row| {
            let line: String = (0..80).map(|col| vt.cell(row, col).c).collect();
            line.contains("MONKEYSHELL_E2E_OK")
        });
    }
    assert!(seen, "el output del shell real nunca llegó al grid del VT");
}

#[test]
fn resize_mid_session_reflects_in_vt_and_pty() {
    let mut pty = monkeyshell_pty::Pty::spawn(24, 80).unwrap();
    let mut vt = monkeyshell_vt::Vt::new(24, 80);
    pty.resize(40, 120);
    vt.resize(40, 120);
    // No debe panicar al leer/escribir después del resize.
    pty.write(b"echo resized\n").unwrap();
    let mut buf = [0u8; 4096];
    let _ = pty.read(&mut buf);
    vt.feed(&buf);
}
```

- [ ] **Step 2: Run test, verificar que falla (si `monkeyshell_pty`/`monkeyshell_vt` ya existen de Tasks 2/3, puede que falle solo en tiempo de ejecución la primera vez por timing — confirmar que el fallo es real, no un bug del test, antes de seguir)**

Run: `cargo test -p monkeyshell --test e2e_shell_session`

- [ ] **Step 3: Si falla por algo que no sea "todavía no implementado" (p. ej. deadlock, pánico), es una señal real de bug de integración entre Task 2 y Task 3 — repórtalo, no lo parches silenciosamente aquí.**

- [ ] **Step 4: Run test, verificar que pasa de forma estable (correrlo 3 veces seguidas, no solo una, por ser un test con timing real)**

Run: `cargo test -p monkeyshell --test e2e_shell_session -- --test-threads=1` (x3)
Expected: PASS las 3 veces.

- [ ] **Step 5: Commit**

```bash
git add monkeyshell/tests/e2e_shell_session.rs
git commit -m "test: add end-to-end real-shell roundtrip through pty and vt"
```

---

### Task 8: Grilla monoespaciada real (fix de alineación para TUIs como btop)

**Contexto (bug real reportado por Nestor usando la app):** apps TUI complejas (`btop`, bordes Unicode, caracteres de bloque) se ven desorganizadas/desalineadas en MonkeyShell aunque se vean perfectas en Terminator. Causa raíz diagnosticada:

1. `Renderer::render` usa `glyphon::Shaping::Advanced` sobre todo el contenido de la grilla — ese modo aplica shaping contextual tipo prosa (kerning, ligaduras), pensado para texto natural, no para una grilla de celdas de ancho fijo. Un terminal real nunca debe dejar que el shaper "ajuste" el espaciado entre caracteres.
2. `glyphon::Family::Name(&config.font_family)` con `font_family = "monospace"` (el default) busca literalmente una fuente llamada "monospace", que no existe como nombre real de fuente — debería pedir la familia genérica `glyphon::Family::Monospace` para que fontconfig resuelva la monoespaciada real del sistema.
3. `size_to_grid` (en `monkeyshell/src/main.rs`) calcula filas/columnas con una heurística (`font_size * 0.6` de ancho, `* 1.25` de alto) en vez de la métrica real de ancho de carácter de la fuente cargada — así que el grid lógico (filas/columnas) y el grid que realmente dibuja el renderer no necesariamente coinciden.

**Files:**
- Modify: `monkeyshell_renderer/src/lib.rs`
- Modify: `monkeyshell/src/main.rs`
- Modify: `monkeyshell_config/src/lib.rs` (si hace falta cambiar el default de `font_family`)

**Interfaces:**
- Produce: `Renderer` expone cómo consultar su métrica real de celda (ancho/alto en píxeles del monoespaciado cargado) — nombre y forma exacta quedan al criterio del implementador, pero `main.rs` debe usar esa métrica real para `size_to_grid` en vez de la heurística actual.

- [ ] **Step 1: Investigar la API real de glyphon/cosmic-text para esto** — cómo pedir `Family::Monospace` vs `Family::Name`, cómo forzar `Shaping::Basic` (o el modo correcto para grillas de ancho fijo) sin perder color por celda, y cómo obtener el ancho de avance real de un carácter ASCII en la fuente ya cargada (p. ej. shapeando un carácter de referencia y leyendo su `glyph.w`/advance).
- [ ] **Step 2: Cambiar el modo de shaping usado en `render()`** de `Advanced` a lo que corresponda para grillas monoespaciadas, verificando que el color por celda (ya arreglado en Task 5) se mantenga intacto.
- [ ] **Step 3: Resolver la familia de fuente correctamente** — `Family::Monospace` cuando `config.font_family` es el valor por defecto, `Family::Name` cuando el usuario puso un nombre real.
- [ ] **Step 4: Exponer/calcular la métrica real de celda y usarla en `size_to_grid`** en vez de la heurística `* 0.6` / `* 1.25`.
- [ ] **Step 5: Test automatizado de lo que sea verificable sin ventana real** (p. ej., que el ancho de avance medido para distintos caracteres ASCII de la fuente monoespaciada resuelta sea idéntico entre sí — eso es precisamente "es monoespaciada de verdad").
- [ ] **Step 6: `cargo test --workspace`, `cargo clippy`, `cargo fmt`, commit.**
- [ ] **Step 7: Verificación manual (para Nestor): correr `btop` dentro de MonkeyShell y confirmar que los bordes/tablas se ven alineados como en Terminator.**

---

### Task 9: Dirty-tracking + no busy-loop (fix de lentitud persistente)

**Contexto (bug real reportado por Nestor, persiste después del fix de `opt-level`):** `App::about_to_wait` llama `pump_pty()` + rebuild completo de texto + `render()` en cada iteración del loop, con `ControlFlow::Poll` (el modo más agresivo, sin esperar nada) — así que la app re-shapea las ~filas×columnas celdas y vuelve a dibujar 60 veces por segundo **aunque no haya cambiado absolutamente nada en pantalla** (parado en el prompt). Eso es CPU desperdiciada compitiendo justo con la respuesta a lo que el usuario tipea.

**Files:**
- Modify: `monkeyshell/src/main.rs`

- [ ] **Step 1:** Cambiar `event_loop.set_control_flow(ControlFlow::Poll)` por `ControlFlow::WaitUntil(Instant::now() + Duration::from_millis(8..16))` en `about_to_wait` — sigue consultando el PTY seguido (sigue sin haber mecanismo de wakeup basado en epoll/evento para M0) pero sin busy-loop real: el hilo duerme entre chequeos en vez de spinear.
- [ ] **Step 2:** Agregar seguimiento de "hubo cambios reales" — `pump_pty` ya sabe si leyó bytes nuevos (`Ok(n) if n > 0`) o si hubo un resize; solo si alguna de esas dos cosas pasó se reconstruye el texto/se re-shapea/se llama `renderer.render()` y se pide `request_redraw()`. Si no hubo cambios, no se hace nada ese tick (el compositor sigue mostrando el último frame ya presentado, que es el comportamiento correcto de winit).
- [ ] **Step 3:** `cargo test --workspace`, `cargo clippy`, `cargo fmt`, commit.
- [ ] **Step 4:** Verificación manual (Nestor): confirmar que tipear se siente fluido y que la app no consume una CPU entera parada sin hacer nada (`top`/`btop` sobre el proceso `monkeyshell` en reposo).

---

### Task 10: Transparencia configurable (alpha de fondo)

**Contexto (pedido explícito de Nestor):** quiere poder configurar transparencia como en Terminator. Transparencia simple (ver el escritorio detrás de la ventana) es alcanzable ya — GNOME/Mutter sí composita alpha de ventanas de terceros vía Wayland. **Blur** (desenfocar lo de atrás) NO — Mutter no lo soporta para apps que no son del propio shell, quedaría para un "blur falso" con shader propio en un milestone futuro, no acá.

**Files:**
- Modify: `monkeyshell_config/src/lib.rs` (agregar `alpha`/`opacity` al `Theme`, 0.0–1.0, default 1.0 = opaco, sin romper configs existentes)
- Modify: `monkeyshell_renderer/src/lib.rs` (`clear_color.a` usa ese valor en vez de `1.0` fijo)
- Modify: `monkeyshell/src/main.rs` (la ventana de winit debe pedirse con soporte de transparencia — `Window::default_attributes().with_transparent(true)` — si no, el canal alpha se ignora aunque el shader lo mande)

- [ ] **Step 1:** Agregar `background_opacity: f32` (o nombre equivalente) a `Theme`/TOML, default `1.0`, clamped a `[0.0, 1.0]` al parsear (nunca panicar con un valor fuera de rango — mismo criterio que el resto de `monkeyshell_config`).
- [ ] **Step 2:** Test: TOML con `background_opacity = 0.85` carga ese valor; TOML sin la clave usa `1.0`; valor fuera de rango (`1.5`, `-0.2`) se clampea, no panica.
- [ ] **Step 3:** Pasar ese valor al canal alpha del `clear_color` del renderer y a `with_transparent(true)` en la creación de ventana.
- [ ] **Step 4:** `cargo test --workspace`, `cargo clippy`, `cargo fmt`, commit.
- [ ] **Step 5:** Verificación manual (Nestor): bajar `background_opacity` en el TOML y confirmar que se ve el escritorio detrás.

---

### Task 11: Exponer damage tracking por línea del motor vendoreado

**Contexto (investigación post-revisión-final, confirmada contra el código real de Alacritty):** `alacritty_terminal`'s `Term` YA trackea internamente qué líneas cambiaron desde el último frame (`TermDamageState`: un flag de "todo dañado" + rangos `(left, right)` de columnas por línea, vía `damage()`/`reset_damage()`) — lo vendoreamos en Task 2, pero el wrapper mínimo de `Vt` (`new`/`feed`/`cell`/`resize`) lo descarta por completo. Hoy, Task 9 solo sabe "¿cambió algo en el grid, sí/no?" (binario, todo-o-nada); con esto puede saber "¿qué filas exactas cambiaron?" — gratis, ya calculado por el motor. Esto hace falta ANTES de Task 12 (ahí el redibujado por celda es más caro que el `set_rich_text` actual, y redibujar solo las filas dañadas es lo que lo mantiene barato).

**Files:**
- Modify: `monkeyshell_vt/src/lib.rs`

- [ ] **Step 1:** Exponer un método en `Vt` (p. ej. `Vt::damaged_lines(&self) -> impl Iterator<Item = (u16, u16, u16)>` — fila, columna izquierda, columna derecha — o la forma que mejor encaje con la API real de `TermDamageState`) que delegue en `self.term.damage()` del motor vendoreado.
- [ ] **Step 2:** Exponer cómo limpiar el estado de daño tras consumirlo (`Vt::reset_damage(&mut self)`, delegando en `self.term.reset_damage()`), para que quien lo consuma (Task 12) sepa cuándo ya leyó los cambios.
- [ ] **Step 3:** Test: alimentar un `Vt` con contenido inicial, llamar `reset_damage`, alimentar un cambio en una sola fila, confirmar que `damaged_lines()` reporta exactamente esa fila (y ninguna otra).
- [ ] **Step 4:** `cargo test --workspace`, `cargo clippy`, `cargo fmt`, commit.

---

### Task 12: Renderer v2 — posicionamiento fijo por celda, fondo, video inverso, cursor

**Contexto (encontrado en la revisión final de toda la rama con Opus, investigación posterior confirmó el cómo):** el renderer actual maqueta toda la pantalla como un único bloque de texto que fluye (`glyphon::Buffer::set_rich_text` sobre todo el contenido), confiando en que cada glifo avance exactamente el ancho de una celda. Eso funciona para ASCII puro en la fuente monoespaciada resuelta (Task 8 lo arregló para ese caso), pero se rompe en cuanto aparece cualquier glifo que caiga a una fuente de fallback: iconos Nerd Font del prompt de starship, emoji, CJK, o cualquier carácter de box-drawing que falte en la fuente principal — cada uno de esos desalinea el resto de la línea. Es la próxima fuente real de quejas tipo "btop desalineado", ahora en otros programas. Además: `Cell.bg` nunca se dibuja (solo existe el clear global de fondo), no hay flag `INVERSE` aplicado, y no hay cursor visible — barras de estado de vim/less/htop, selección de btop, y saber dónde estás escribiendo, todos dependen de esto.

Investigación confirmó el camino concreto: `glyphon` (0.11/0.12) expone `TextRenderer::prepare_with_custom` + `glyphon::CustomGlyph` — toma un closure que rasteriza/posiciona un glifo en un rect de píxeles explícito (`left`, `top`, `width`, `height`), sin pasar por el layout de línea de `cosmic-text`. Es el reemplazo directo de `set_rich_text` para esto: caché propio de glifos (char + fuente resuelta + estilo → glifo rasterizado), un `CustomGlyph` por celda visible en `x = col*cell_w, y = row*cell_h`, saltando celdas `WIDE_CHAR_SPACER`. Mismo patrón que usan Alacritty/Kitty/WezTerm/Ghostty/Rio (atlas de glifos pre-shapeados + posición fija de grilla, nunca layout de párrafo). No cambia de stack (sigue siendo wgpu+glyphon+cosmic-text).

**Files:**
- Modify: `monkeyshell_renderer/src/lib.rs`
- Modify: `monkeyshell_vt/src/lib.rs` (si hace falta exponer el flag INVERSE de la celda y la posición del cursor — confirmar si `Cell`/`Vt` ya lo exponen o hay que agregarlo)

- [ ] **Step 1:** Investigar/exponer `INVERSE` y posición de cursor desde el motor vendoreado (`Term` ya los trackea; confirmar si el wrapper actual los descarta).
- [ ] **Step 2:** Reemplazar `set_rich_text` por `prepare_with_custom`/`CustomGlyph`: caché de glifos propio, un `CustomGlyph` por celda en posición fija (`x = col*cell_w, y = row*cell_h`), saltando `WIDE_CHAR_SPACER`.
- [ ] **Step 3:** Consumir `Vt::damaged_lines()` (Task 11) para reconstruir/redibujar solo las filas dañadas en vez de la grilla entera en cada frame sucio — no es obligatorio para que Task 12 funcione, pero es gratis tenerlo ahí y es lo que mantiene esto barato a medida que el render por celda se vuelve más caro que el `set_rich_text` actual.
- [ ] **Step 4:** Dibujar el fondo por celda (`Cell.bg`) como quads/rects instanciados — una malla de quad compartida + buffer de instancias (posición+color) reconstruido desde el grid en cada frame sucio. Orden de dibujado: fondo → texto → cursor (el cursor SIEMPRE al final, o un cursor de barra/subrayado queda tapado por el texto).
- [ ] **Step 5:** Aplicar `INVERSE` (intercambiar fg/bg al dibujar esa celda).
- [ ] **Step 6:** Dibujar el cursor (posición expuesta por `Term`) — bloque sólido por defecto, criterio del implementador para bar/underline. Si se agrega parpadeo: NO reiniciar la fase de parpadeo en cada redraw disparado por output del PTY (bug real confirmado en Ghostty y WezTerm — el parpadeo se vuelve errático o se queda fijo) — reiniciar la fase SOLO con input real de teclado. El deadline de parpadeo se mete en el mismo `ControlFlow::WaitUntil` que ya calcula Task 9 (`min(próximo-chequeo-pty, próximo-toggle-de-parpadeo)`), para no romper el ahorro de CPU en reposo.
- [ ] **Step 7:** `cargo test --workspace`, `cargo clippy`, `cargo fmt`, commit(s).
- [ ] **Step 8:** Verificación manual (Nestor): `vim`, `less`, `btop` — barra de estado visible, selección visible, cursor visible, emoji/iconos nerd font no desalinean el resto de la línea. Si se implementó parpadeo: confirmar que no queda errático ni fijo con output continuo (`yes`, `htop`).

**Gotcha a vigilar una vez este redraw esté en vivo (no bloquea la task, solo monitorear):** un issue real de wgpu+winit 0.30+Wayland reporta que `pre_present_notify` puede dejar los redraws trabados indefinidamente si el compositor nunca entrega el callback de frame — se vería igual que el bug de lentitud que ya arreglamos en Task 9 pero por otra causa. Si vuelve a sentirse lento específicamente después de esta task, mirar ahí primero.

---

### Task 13: exponer scrollback (mouse wheel + atajos de teclado)

**Contexto:** `alacritty_terminal`'s `Grid` ya trackea scrollback completo (`history_size()`, `display_offset`, `max_scroll_limit`, `Scroll::{Delta,PageUp,PageDown,Top,Bottom}` en `monkeyshell_vt/src/vendored/grid/mod.rs`), con `Config::scrolling_history` default de 10000 líneas (`vendored/term/mod.rs:366`) — el historial ya se acumula hoy, solo no hay forma de verlo. `Term::scroll_display(scroll)` ya ajusta el viewport y marca damage correctamente (`vendored/term/mod.rs:396-413`). Esta task es mayormente plumbing, no motor nuevo.

**Decisión de UI (delegada, criterio propio — convención estándar Alacritty/Kitty/WezTerm/Ghostty, no inventar algo nuevo):**
- Rueda del mouse: cada "notch"/línea de scroll → `Scroll::Delta(±3)` (3 líneas por notch, estándar de facto).
- Teclado: `Shift+PageUp`/`Shift+PageDown` → `Scroll::PageUp`/`PageDown`. `Shift+Home`/`Shift+End` → `Scroll::Top`/`Bottom`.
- Reset a `Scroll::Bottom` SOLO con input real de teclado que se envía al pty (misma regla que el parpadeo de cursor de Task 12 — nunca por output nuevo del pty mientras el usuario está scrolleado hacia atrás, para no pelearse con el usuario leyendo historial mientras algo imprime en background).
- Sin barra de scroll visual en esta task (fuera de scope, es solo mecánica de navegación) — indicador visual (ej. línea de estado "scrolled: N/history") queda para una task futura si Nestor lo pide.

**Files:**
- Modify: `monkeyshell_vt/src/lib.rs` — exponer `Vt::scroll(&mut self, delta: i32)` o un enum propio que mapee a `vendored::grid::Scroll` (no reexportar el tipo vendoreado directo: mismo patrón que `Damage`/`Cell` ya usan, capa pública propia). Exponer `Vt::is_scrolled_back(&self) -> bool` (display_offset > 0) para que `main.rs` sepa si debe resetear en vez de tener que leer el offset crudo.
- Modify: `monkeyshell/src/main.rs` — manejar `WindowEvent::MouseWheel` (notch → líneas), nuevos atajos de teclado, resetear scroll en el envío de teclado real al pty (no en cada tick de pump_pty).
- Modify: `monkeyshell_vt/tests/feed_basic.rs` (o archivo nuevo) — tests: scroll-up revela contenido viejo vía `Vt::cell`, scroll-to-bottom vuelve al estado actual, scroll no puede pasar de `history_size()` (clamp), scroll-up seguido de más `feed()` no pierde el `display_offset` hasta que se resetea explícito.

**Steps:**
- [ ] Step 1: `Vt::scroll`/`Vt::is_scrolled_back`, delegando a `self.term.scroll_display(...)`.
- [ ] Step 2: wiring en `main.rs` — mouse wheel, atajos, reset-on-keyboard-input.
- [ ] Step 3: `cargo test --workspace`, `cargo clippy --workspace --all-targets -- -D warnings`, commit(s).
- [ ] Step 4: verificación manual (Nestor): generar output largo (`seq 1 500` o similar), scrollear con rueda y con `Shift+PageUp/PageDown/Home/End`, confirmar que no se resetea mientras algo imprime en background, y que vuelve a fondo al tipear.

**Gotcha a vigilar:** el renderer (Task 12) lee celdas vía `Vt::cell(row,col)` sobre `grid[point]` con `Point::new(Line(row),...)` — hay que confirmar que el índice de `Grid` ya resuelve `display_offset` internamente (así es en upstream alacritty, vía su impl de `Index<Point>` para `Grid`) y que no hace falta tocar `Vt::cell` para que el renderer "simplemente funcione" una vez el display_offset cambia. Si no fuera así, sería un hallazgo real a documentar, no asumir.

### Task 14: endurecer el entorno del proceso hijo del PTY (execve con envp del padre)

**Contexto (hallazgo de la revisión final #2):** `monkeyshell_pty::Pty::spawn` ya calcula qué variables de entorno scrubear en el PADRE (`terminator_env_keys()`, antes del `forkpty`, usando `vars_os()` que nunca panica con UTF-8 inválido), pero `reset_child_env()` todavía ejecuta `std::env::set_var`/`remove_var` en el HIJO después del fork — esas llamadas envuelven `setenv`/`unsetenv` de glibc, que no son async-signal-safe por POSIX (asignan memoria para el array `environ`). Es un riesgo teórico, no un bug observado, pero el arreglo completo es mecánico: no mutar el entorno en el hijo en absoluto. La revisión también encontró que el filtro de scrub de hoy (`TERMINATOR_*`, `VTE_VERSION`) deja pasar otras variables que delatan al terminal anfitrión o confunden a programas TUI: `TERM_PROGRAM`, `KITTY_*`, `WEZTERM_*`, `ALACRITTY_*`, `WINDOWID`, `COLORFGBG`.

**Files:**
- Modify: `monkeyshell_pty/src/lib.rs`

**Steps:**
- [ ] Step 1: construir el `envp` completo en el padre, antes de `forkpty` — partir de `std::env::vars_os()`, filtrar las claves a scrubear (ampliar el filtro: prefijos `TERMINATOR_`, `KITTY_`, `WEZTERM_`, `ALACRITTY_`, más las claves exactas `VTE_VERSION`, `TERM_PROGRAM`, `WINDOWID`, `COLORFGBG`), y sobreescribir/agregar `TERM=xterm-256color`, `COLORTERM=truecolor`.
- [ ] Step 2: en el hijo, reemplazar `execvp` + `reset_child_env()` por una variante que reciba el `envp` ya armado (`nix::unistd::execvpe` si existe en la versión de `nix` vendoreada en este workspace — confirmarlo antes de asumir; si no existe, resolver el path del shell contra `$PATH` en el padre y usar `execve` con el path absoluto, documentando la decisión en el report). El hijo no debe llamar nada que toque `std::env` después del fork.
- [ ] Step 3: tests — extender `terminator_keys_from`-style (o la función que haga el filtro ahora) para cubrir los nuevos prefijos/claves exactas, sin romper los 2 tests existentes (`terminator_keys_from_filters_by_prefix`, `terminator_keys_from_never_panics_on_non_utf8_keys`). El spawn real ya se verifica end-to-end vía `monkeyshell_pty/tests/spawn_echo.rs` y `monkeyshell/tests/e2e_shell_session.rs` (no hace falta GPU/ventana) — correrlos y confirmar que el shell real sigue arrancando con el nuevo mecanismo.
- [ ] Step 4: `cargo test --workspace`, `cargo clippy --workspace --all-targets -- -D warnings`, commit(s).

### Task 15: soporte HiDPI (respetar `scale_factor` de la ventana)

**Contexto (I9 de la revisión final #2, no detectado por ninguna revisión por-task anterior):** `monkeyshell_renderer` trata `font_size` como píxeles físicos directos y `monkeyshell/src/main.rs` nunca lee `window.scale_factor()` ni maneja `WindowEvent::ScaleFactorChanged`. En una pantalla con escala fraccional (portátiles modernos, monitores 4K a 150%/200%) el texto sale proporcionalmente más chico que en una pantalla a escala 1.0, porque winit entrega tamaños lógicos pero el renderer asume que `font_size` ya está en píxeles físicos reales de la superficie.

**Files:**
- Modify: `monkeyshell_renderer/src/lib.rs` (medición de celda, tamaño de fuente efectivo)
- Modify: `monkeyshell/src/main.rs` (leer `scale_factor` inicial y en `WindowEvent::ScaleFactorChanged`, recalcular grilla)

**Steps:**
- [ ] Step 1: investigar el patrón real usado por Alacritty/Kitty/WezTerm para esto (multiplicar `font_size` configurado por `scale_factor` antes de pasarlo a cosmic-text/glyphon, manteniendo el tamaño *lógico* configurado por el usuario constante) — no asumir, confirmar contra su código o documentación antes de implementar.
- [ ] Step 2: `Renderer` necesita conocer el `scale_factor` actual (constructor o método `set_scale_factor`) y recalcular el tamaño de fuente efectivo/medidas de celda cuando cambia — mismo mecanismo de invalidación de caché que ya existe para resize (Task 12/13 lo dejaron con un `row_cache` invalidable).
- [ ] Step 3: `main.rs` — leer `window.scale_factor()` al crear la ventana, pasarlo al `Renderer`; manejar `WindowEvent::ScaleFactorChanged` (recibe el nuevo factor, recalcula grilla `rows`/`cols` igual que un resize, y marca dirty).
- [ ] Step 4: tests — función pura que calcule "tamaño de fuente efectivo en píxeles físicos dado `font_size` lógico + `scale_factor`" (p.ej. `1.0`, `1.5`, `2.0`, un factor fraccional atípico) con aserciones concretas; si existe una medida real de celda (`measure_cell_size`/`measured_glyph_widths` de Task 8), confirmar que también escala.
- [ ] Step 5: `cargo test --workspace`, `cargo clippy --workspace --all-targets -- -D warnings`, commit(s).
- [ ] Step 6: verificación manual (Nestor, pendiente — no se puede confirmar sin ventana real): en una pantalla/monitor con escala ≠100%, el texto debe verse del mismo tamaño físico percibido que a escala 100%, no más chico.

### Task 16: fallback de fuente para iconos nerd-font (bug real encontrado en vivo por Nestor)

**Contexto (causa raíz ya confirmada en vivo, no hipótesis):** Nestor probó la terminal por primera vez — mucho más fluida, pero los iconos nerd-font de su prompt (starship, etc.) no se ven. Sin `monkeyshell.toml`, `font_family` usa el default `"monospace"` (genérico), que fontconfig resuelve a `DejaVu Sans Mono` (`fc-match monospace` confirmado en la máquina real) — esa fuente no tiene los iconos. El sistema SÍ tiene instalado el fallback correcto a nivel fontconfig (`/etc/fonts/conf.d/10-nerd-font-symbols.conf` hace que "Symbols Nerd Font Mono" sea fallback de cualquier monospace — por eso Terminator/GNOME Terminal, que usan Pango y sí respetan esas reglas `<match>`, muestran los iconos bien). El problema real es que `cosmic-text` (la librería de shaping que usa `monkeyshell_renderer`) NO consulta las reglas de fontconfig para fallback — tiene su propia tabla interna basada en "script" Unicode, y los iconos nerd-font viven en el rango Private Use Area, que no tiene script asignado, así que su fallback nunca los encuentra. El código ya hecho a prueba de esto (fix C1, revisión final #2) simplemente no dibuja el glifo cuando no lo encuentra, en vez de crashear — por eso el síntoma es "invisible", no "se ve mal" ni crash.

**Files:**
- Modify: `monkeyshell_renderer/src/lib.rs` (el punto donde se rasteriza/cachea un glifo por celda — la ruta de `CustomGlyph`/glyph cache de Task 12)

**Steps:**
- [ ] Step 1: confirmar con un test real (no asumir) que shapear un codepoint real de icono nerd-font (buscar uno real en el cmap de la fuente instalada `Symbols Nerd Font Mono` — no inventar un codepoint al azar) con la familia `"monospace"` genérica no produce un glifo usable hoy.
- [ ] Step 2: cuando el shaping con la familia primaria no produce un glifo real (outline vacío/notdef) para un char, reintentar buscando en `font_system.db()` (`fontdb::Database`, confirmar la API real de la versión vendoreada, no asumir de memoria) cualquier fuente instalada cuyo nombre de familia contenga `"Nerd Font"` (case-insensitive) — en orden determinístico (p.ej. alfabético), probando cada una hasta encontrar una con el glifo real. Esto generaliza a cualquier variante de Nerd Font instalada en cualquier máquina, no solo la de Nestor (requisito de portabilidad de hardware del proyecto).
- [ ] Step 3: si ninguna fuente (ni la primaria ni ningún fallback "Nerd Font") tiene el glifo, mantener el comportamiento actual (no dibujar nada, nunca panic) — no regresar el fix de C1.
- [ ] Step 4: test con el codepoint real confirmado en Step 1: antes del fix no resuelve glifo, después sí. Sin ventana/GPU real — esto es shaping puro de `cosmic-text`, ya se prueba así en el resto del proyecto (`measure_cell_size`, etc.).
- [ ] Step 5: `cargo test --workspace`, `cargo clippy --workspace --all-targets -- -D warnings`, commit(s).
- [ ] Step 6: verificación manual (Nestor, pendiente): abrir un prompt con iconos (starship, eza, etc.) y confirmar que se ven.

### Task 17: selección de texto con mouse + copiar/pegar al portapapeles del sistema (feature nueva, encontrada en vivo por Nestor)

**Contexto:** Nestor probó la terminal y no puede seleccionar texto con el mouse ni copiarlo — nunca se implementó, fuera del scope de M0. El motor vendoreado (`alacritty_terminal`) ya trae TODO lo necesario sin tocar `vendored/`: `monkeyshell_vt/src/vendored/selection.rs` expone `Selection`/`SelectionRange`/`SelectionType` (`Simple`=drag normal carácter a carácter, `Semantic`=doble-click expande a límites de palabra, `Lines`=triple-click selecciona la línea completa, `Block`=selección rectangular con Alt+drag — mismas convenciones que Alacritty/Kitty/WezTerm/Terminator), y `Term::selection_to_string(&self) -> Option<String>` (vendored/term/mod.rs:536) ya extrae el texto seleccionado resuelto correctamente (maneja scroll y resize). `SelectionRange::contains_cell` permite saber si una celda dada está dentro de la selección actual, para pintar el highlight.

**Decisión de UI (delegada, criterio propio — convención estándar de todos los terminales modernos):**
- Click + arrastre con botón izquierdo: selección `Simple` (carácter a carácter).
- Doble-click + arrastre: `Semantic` (por palabra).
- Triple-click + arrastre: `Lines` (por línea completa).
- Alt + click/arrastre: `Block` (selección rectangular).
- Shift+click extiende la selección actual al punto clickeado (igual que shift+flechas en editores).
- Copiar: automático al soltar el mouse con selección activa (convención X11/xterm clásica, "copy on select") Y también `Ctrl+Shift+C` explícito (convención GNOME/Terminator moderna) — las dos, no una sola, porque Nestor viene de Terminator que usa la segunda pero el copy-on-select es gratis de dar y lo esperan muchos flujos de trabajo de terminal clásicos.
- Pegar: `Ctrl+Shift+V` (igual que Terminator) y click central del mouse (convención X11 "primary selection paste" — opcional, usar criterio si el crate de portapapeles elegido soporta selección primaria en Wayland sin complicarse; si no, omitir y documentar como no soportado, no bloquea nada).
- Click simple sin arrastre: limpia la selección activa (comportamiento estándar).
- Crate de portapapeles: `arboard` (soporte real de Wayland vía `wl-clipboard-rs`, activamente mantenido, es la elección natural para el entorno real de Nestor — GNOME/Wayland).

**Files:**
- Modify: `monkeyshell_vt/src/lib.rs` (exponer un wrapper mínimo sobre `Selection`/`SelectionRange` — empezar/actualizar/limpiar selección, consultar si una celda está seleccionada, extraer el texto seleccionado vía `Term::selection_to_string`)
- Modify: `monkeyshell_renderer/src/lib.rs` (pintar highlight de fondo en las celdas seleccionadas — mismo mecanismo de quads de fondo que ya existe para `Cell.bg`/cursor/inverse)
- Modify: `monkeyshell/src/main.rs` (eventos de mouse: `WindowEvent::MouseInput`/`CursorMoved` para press/drag/release, detectar doble/triple click por tiempo+posición, `Ctrl+Shift+C`/`Ctrl+Shift+V`, llamar a `arboard` para portapapeles del sistema)
- Modify: `Cargo.toml` (workspace) y `monkeyshell/Cargo.toml` — agregar dependencia `arboard`

**Steps:**
- [ ] Step 1: wrapper de selección en `Vt` — API mínima (nombres a criterio del implementador, consistente con el resto del wrapper: nunca exponer tipos vendoreados directo, mismo patrón que `Damage`/`Cell`).
- [ ] Step 2: wiring de mouse en `main.rs` — conversión de posición de píxel a `(row, col)`/`Point` (reusar la lógica de medición de celda ya existente, y tener en cuenta `display_offset` si está scrolleado, mismo cuidado que Task 13 tuvo con `Vt::cell`), detección de doble/triple click (umbral de tiempo+distancia estándar, p.ej. 500ms), máquina de estados simple de press→drag→release.
- [ ] Step 3: highlight visual en el renderer — reusar el mecanismo de quads de fondo existente, con un color de selección razonable (no necesariamente configurable todavía, puede quedar fijo o derivado del tema).
- [ ] Step 4: copiar — al soltar con selección no vacía Y en `Ctrl+Shift+C`, llamar `Term::selection_to_string()` y escribirlo al portapapeles del sistema vía `arboard`.
- [ ] Step 5: pegar — `Ctrl+Shift+V` lee del portapapeles del sistema y lo escribe al pty como si fuera input de teclado (cuidado: si el texto pegado tiene bytes especiales/control, no hace falta escapar nada raro, se manda tal cual al pty como bytes UTF-8, igual que cualquier otro input).
- [ ] Step 6: tests — selección simple/semantic/lines produce el texto esperado vía `selection_to_string` sobre un `Vt` real con contenido conocido; conversión pixel→celda correcta con y sin scroll; no panics con selección fuera de rango o grid vacío.
- [ ] Step 7: `cargo test --workspace`, `cargo clippy --workspace --all-targets -- -D warnings`, commit(s).
- [ ] Step 8: verificación manual (Nestor, pendiente): seleccionar texto con click-drag, doble-click, triple-click, copiar y pegar en otra app, Alt+drag para selección de bloque.

**Nota de secuencia:** Task 16 y Task 17 ambas tocan `monkeyshell_renderer/src/lib.rs` — se despachan EN SECUENCIA (no en paralelo), sin worktree, para no pisarse.

### Task 18: menú contextual con click derecho (pedido explícito de Nestor, estilo Terminator)

**Investigación hecha antes de diseñar esto (no asumido):** `winit` 0.30 no implementa `xdg_popup` en su backend de Wayland — cualquier intento de abrir una ventana "hija"/popup posicionada cae a un `xdg_toplevel` normal, mal posicionado (confirmado por el propio código del crate `saudade`, que documenta este hueco exacto y por eso bypassa `winit` en Wayland usando `smithay-client-toolkit` directo). La alternativa obvia, el crate `muda` (menús nativos), en Linux depende de GTK completo (`show_context_menu_for_gtk_window`) — meter GTK entero solo para un menú contextual contradice el espíritu del proyecto (liviano, sin frameworks pesados tipo Electron/GTK, elegido así desde el inicio al vendorear `alacritty_terminal` en vez de usar un toolkit completo).

**Decisión (delegada, criterio propio):** menú contextual dibujado por la propia aplicación, como un overlay más dentro de la misma ventana wgpu — mismo mecanismo de quads de fondo + texto que ya existe (Task 12/17), sin crear ninguna ventana/popup nueva del sistema. Esto evita el bug de Wayland del todo (no hay superficie nueva que posicionar, son solo píxeles dentro de la ventana que ya tenemos) y no agrega ninguna dependencia pesada.

**Alcance v1 (lo que de verdad hay hoy para ofrecer — no inventar funciones que no existen):**
- Copiar (si hay selección activa — Task 17)
- Pegar
- Seleccionar todo (si es razonable de implementar sobre `Selection`/`SelectionType` vendoreado — confirmar antes de prometerlo)
- Limpiar scrollback / limpiar pantalla (si hay una forma razonable de pedírselo al motor vendoreado — investigar, no asumir que existe)

Nada de splits/tabs/preferencias en el menú todavía — no existen esas features, no se inventan ítems de menú para cosas que no hacen nada.

**Files:**
- Modify: `monkeyshell_renderer/src/lib.rs` (dibujar el overlay del menú: fondo + lista de ítems + resaltado del ítem bajo el cursor)
- Modify: `monkeyshell/src/main.rs` (abrir con click derecho en la posición del cursor, cerrar con click fuera/Escape/al ejecutar una acción, hit-testing de qué ítem está bajo el mouse)

**Steps:**
- [ ] Step 1: confirmar contra el motor vendoreado qué acciones de "Seleccionar todo"/"Limpiar" son realmente posibles hoy sin tocar `vendored/`, y recortar la lista de ítems de v1 a lo que es real.
- [ ] Step 2: estado del menú en `main.rs` (abierto/cerrado, posición, ítem bajo el cursor) y su dibujado en el renderer.
- [ ] Step 3: click derecho abre el menú en la posición del cursor; click fuera, Escape, o click en un ítem lo cierra y ejecuta la acción si corresponde.
- [ ] Step 4: tests de la lógica pura (hit-testing de qué ítem cae bajo una posición dada, por ejemplo) — lo visual queda para Nestor.
- [ ] Step 5: `cargo test --workspace`, `cargo clippy --workspace --all-targets -- -D warnings`, commit(s).
- [ ] Step 6: verificación manual (Nestor, pendiente): click derecho abre el menú, cada ítem hace lo que dice, se cierra bien.

**Nota de secuencia:** depende de Task 17 (usa su selección/copiar/pegar) — va después, mismo archivo, sin paralelo.

### Task 19: atributos de texto — negrita, subrayado, dim (gap real, pesa para uso diario)

**Contexto (hallazgo de la revisión final #2, Minor, no agendado hasta ahora):** `monkeyshell_vt::Cell` no expone negrita/subrayado/dim, así que `monkeyshell_renderer` nunca los pinta. Páginas de `man` pierden todo el énfasis (títulos en negrita, términos subrayados), y cualquier programa que use esos atributos para resaltar (muchos: `git diff` coloreado ya funciona por color, pero negrita de headers no; linters, ayuda de comandos, etc.) se ve plano. El motor vendoreado ya trackea estos flags por celda (`Flags::BOLD`, `Flags::ITALIC`, `Flags::UNDERLINE`, `Flags::DIM`, etc. en `monkeyshell_vt/src/vendored/term/cell.rs` — confirmar el set exacto antes de prometerlo) — es exponer y pintar, no inventar tracking nuevo.

**Files:**
- Modify: `monkeyshell_vt/src/lib.rs` (agregar los flags relevantes a `Cell`)
- Modify: `monkeyshell_renderer/src/lib.rs` (pintar: negrita — variante de fuente si está disponible vía `fontdb`/`cosmic-text`, si no hay variante bold instalada considerar oscurecer o fallback razonable, no fallar; subrayado — línea extra por debajo de la celda, mismo mecanismo de quad que fondo/selección/cursor; dim — atenuar el color fg, no una fuente distinta)

**Steps:**
- [ ] Step 1: confirmar el set real de flags vendoreados relevantes (bold/italic/underline/dim/strikethrough si existe) y cuáles vale la pena pintar en esta task vs dejar para después (criterio: lo que realmente aparece en uso diario — man pages, git, linters — no inventar soporte para algo que nunca se usa).
- [ ] Step 2: exponer en `Cell` (mismo patrón que `inverse`/`wide_spacer`).
- [ ] Step 3: pintar negrita — investigar si `cosmic-text`/`fontdb` resuelve una variante bold de la familia activa (`Attrs::weight`) de forma real antes de prometerlo; si no hay variante bold instalada, degradar con criterio (nunca crashear, nunca texto invisible).
- [ ] Step 4: pintar subrayado — quad delgado en la parte inferior de la celda, mismo color que el fg resuelto de esa celda.
- [ ] Step 5: pintar dim — atenuar fg (mismo mecanismo de color que ya existe, no una ruta nueva).
- [ ] Step 6: tests — celda con cada flag produce el atributo esperado en `build_row` (color atenuado, quad de subrayado presente, weight correcto si bold resuelve), sin romper inverse/selección/cursor que ya componen sobre la misma celda.
- [ ] Step 7: `cargo test --workspace`, `cargo clippy --workspace --all-targets -- -D warnings`, commit(s).
- [ ] Step 8: verificación manual (Nestor, pendiente): `man ls` o similar, confirmar que títulos/términos destacados se ven con negrita/subrayado reales.

**Nota de secuencia:** independiente de Task 18 en los hechos (ambas tocan renderer pero en zonas distintas: Task 18 dibuja un overlay de menú aparte, Task 19 toca la composición de color/atributo por celda dentro de `build_row`) — se despachan EN PARALELO vía worktree aislado para no pisarse en el working tree principal.

## Self-Review

1. **Cobertura del spec (solo la parte de M0):** núcleo VT vendoreado (Task 2) ✓, PTY con shell real (Task 3) ✓, config TOML (Task 4) ✓, renderer wgpu+glyphon (Task 5) ✓, ventana winit ensamblando todo (Task 6) ✓. Blocks/OSC133, tabs/splits, panel Claude, quick-terminal y hotkey global quedan fuera de M0 a propósito — son planes siguientes.
2. **Steps:** cada step de test/código tiene firma o aserciones concretas; ningún step dice "manejar casos borde" sin especificar cuáles.
3. **Consistencia de tipos:** `Cell`/`Rgb` se definen en `monkeyshell_vt` (Task 2) y se reusan tal cual en `monkeyshell_config` (Task 4, Theme) y `monkeyshell_renderer` (Task 5) — mismo nombre en los tres.
4. **Review Focus:** los 5 puntos (UTF-8/ñ, resize+SIGWINCH, hijo terminado, backpressure, licencia Apache-2.0) tienen test o step dedicado: Task 2 Step 3 (ñ), Task 3 Steps 1 y 5 (resize vía Pty::resize — verificado en Task 6 Step 3.4; hijo terminado), Task 6 Step 1 (lectura no bloqueante con tope por tick = backpressure, verificado a mano en Task 6 Step 3.6, reforzado en Task 9), Task 2 Step 2 (LICENSE/NOTICE).
5. **Proporción:** plan acotado a un milestone (6 tasks), no a todo el spec — el spec completo se cubre en planes futuros, uno por subsistema restante.

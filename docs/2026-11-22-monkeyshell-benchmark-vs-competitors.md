# MonkeyShell vs Ghostty vs Terminator — benchmark real, 2026-11-22

Medido en la máquina real del dueño del proyecto (no estimado, no vendor-claimed). Objetivo: responder "¿por qué elegir MonkeyShell sobre lo que ya tengo instalado?" con números verificables, repetibles por cualquiera con el mismo hardware.

## Máquina

- Ubuntu 26.04.1 LTS (Resolute Raccoon), GNOME Shell 50.1, Wayland.
- 8 cores, 32GB RAM.
- MonkeyShell: build `release` del commit `099c1cc` (M1 completo + fix de fuentes egui).
- Ghostty: `/usr/bin/ghostty`, instalado del repo de Ubuntu.
- Terminator: `/usr/bin/terminator`, Python3 + PyGObject + GTK3, instalado del repo de Ubuntu.

## Metodología

- 3 lanzamientos por app. Para MonkeyShell y Ghostty cada lanzamiento es un proceso nuevo real. **Terminator no lo es** — hallazgo propio durante la medición: Terminator está activado vía D-Bus single-instance, así que lanzar `terminator` repetidas veces abre una ventana nueva en el MISMO proceso, no un proceso fresco. Por eso solo el trial 1 de Terminator es un arranque en frío real; los trials 2-3 miden "RSS después de abrir otra ventana en el proceso ya vivo", no startups independientes — reportado honesto, no promediado como si fueran comparables.
- "Arranque hasta reposo": se midió el tiempo desde `fork()` hasta que el uso de CPU del proceso (ticks de `utime+stime` en `/proc/<pid>/stat`) deja de cambiar entre muestras de 100ms — proxy razonable de "terminó de inicializar y renderizar el primer frame", no una medición de "ventana visible" exacta (no había `xdotool`/`wmctrl` instalados para detectar el evento real de mapeo de ventana, y no se instaló nada nuevo vía sudo para no romper la regla de "sin sudo local" del proyecto).
- RSS medido vía `VmRSS` de `/proc/<pid>/status`, 2 veces (a los ~2s y a los ~22s del lanzamiento) para detectar deriva de memoria (leak-ish behavior) en reposo, sin ninguna interacción del usuario.
- CPU en reposo: delta de ticks de CPU (`utime+stime`) en una ventana de 1 segundo, sin ninguna interacción.
- Limitación reconocida: no se pudo automatizar un benchmark de throughput de renderizado (ej. `cat` de un archivo grande DENTRO de cada terminal) porque eso requiere inyectar teclas en la ventana real, y no había herramienta de automatización de GUI (`xdotool`) instalada — instalarla requería `sudo apt install`, que se evitó a propósito. Si se quiere ese número específico, hace falta correrlo a mano.

## Resultados crudos

### MonkeyShell

```
trial 1 startup_settle_s=.418853401  cpu_ticks_1s=0  rss_after_2s_kb=112424 rss_after_22s_kb=112556 drift_kb=132   threads=9
trial 2 startup_settle_s=.315374447  cpu_ticks_1s=1  rss_after_2s_kb=112572 rss_after_22s_kb=112572 drift_kb=0     threads=9
trial 3 startup_settle_s=.428160883  cpu_ticks_1s=1  rss_after_2s_kb=112500 rss_after_22s_kb=112500 drift_kb=0     threads=9
```

### Ghostty

```
trial 1 startup_settle_s=1.257530814 cpu_ticks_1s=0  rss_after_2s_kb=148620 rss_after_22s_kb=148512 drift_kb=-108  threads=19
trial 2 startup_settle_s=1.258953104 cpu_ticks_1s=1  rss_after_2s_kb=149020 rss_after_22s_kb=148904 drift_kb=-116  threads=19
trial 3 startup_settle_s=1.262332841 cpu_ticks_1s=0  rss_after_2s_kb=149356 rss_after_22s_kb=149248 drift_kb=-108  threads=19
```

### Terminator (trial 1 = arranque en frío real; trials 2-3 = ventana nueva en el mismo proceso ya vivo, ver metodología)

```
trial 1 (cold)       startup_settle_s=2.811565527 cpu_ticks_1s=17 rss_after_2s_kb=130412 rss_after_22s_kb=130412 drift_kb=0  threads=10
trial 2 (misma inst) startup_settle_s=2.165314454 cpu_ticks_1s=17 rss_after_2s_kb=137056 rss_after_22s_kb=137056 drift_kb=0  threads=10
trial 3 (misma inst) startup_settle_s=1.759378552 cpu_ticks_1s=13 rss_after_2s_kb=144000 rss_after_22s_kb=144000 drift_kb=0  threads=10
```

## Tamaño en disco

```
24M   target/release/monkeyshell     (binario Rust nativo, sin strip todavía — margen real de reducción pendiente)
27M   /usr/bin/ghostty               (binario Zig nativo, stripped)
5.6K  /usr/bin/terminator            (script Python; el peso real es el intérprete + GTK3 + VTE ya instalados en el sistema, no está en este número)
```

## Lectura honesta

- **Arranque**: MonkeyShell ~0.3-0.4s, Ghostty ~1.26s (consistente en las 3 corridas), Terminator ~2.8s en frío real. MonkeyShell arranca claramente más rápido en esta máquina.
- **Memoria en reposo**: MonkeyShell (~112.5MB) < Terminator (~130-144MB, creciendo por ventana) < Ghostty (~149MB). Ninguno de los 3 mostró una fuga de memoria real en 20s de reposo (toda la deriva está dentro del ruido normal del allocator).
- **CPU en reposo — la diferencia más marcada**: MonkeyShell y Ghostty están prácticamente en 0% sin interacción. **Terminator consume 13-17% de un core constantemente, incluso sin hacer nada** — confirmado en las 3 corridas, no es ruido. Causa probable (no confirmada a nivel de código, es Python/GTK3 cerrado a nuestra inspección): loop de eventos de GTK3/VTE con polling, típico de stacks interpretados.
- **Hilos**: Ghostty usa más del doble que MonkeyShell (19 vs 9) pese a estar también escrito en un lenguaje nativo — explicado por cargar GTK4+libadwaita completo encima de su propio renderer, mientras MonkeyShell habla directo con `wgpu`/`winit` sin toolkit de por medio.

## Micro-benchmarks internos (criterion, solo MonkeyShell)

No comparan contra Ghostty/Terminator (son internos al motor), pero sirven de baseline de regresión y para ver costo real de cada pieza.

### `monkeyshell_renderer::build_row` — construir una fila de glyphs para dibujar

Corrido con `cargo bench -p monkeyshell_renderer -- build_row` a `uptime` load average 1.71 (máquina en reposo, sin builds paralelos). "warm cache" = glyphs ya en el `GlyphCache` (caso normal de frame estable); "cold cache" = primera vez que se ve cada glyph (rasterizar+cachear).

| variante | cols | tiempo |
|---|---|---|
| plain, warm cache | 80 | 3.04 µs |
| plain, warm cache | 120 | 4.02 µs |
| plain, warm cache | 200 | 6.45 µs |
| plain, cold cache | 80 | 604.89 µs |
| plain, cold cache | 120 | 625.09 µs |
| plain, cold cache | 200 | 646.56 µs |
| mixed attrs (SGR variado), warm cache | 80 | 3.34 µs |
| mixed attrs, warm cache | 120 | 4.93 µs |
| mixed attrs, warm cache | 200 | 8.40 µs |
| mixed attrs, cold cache | 80 | 909.48 µs |
| mixed attrs, cold cache | 120 | 935.94 µs |
| mixed attrs, cold cache | 200 | 890.75 µs |

Lectura: en régimen estable (warm cache, el caso normal frame a frame) construir una fila de 200 columnas cuesta ~6-8 µs — a 60fps con muchas filas visibles esto nunca es el cuello de botella. El costo real está en el primer frame que ve un glyph nuevo (~0.6-0.9ms), que es rasterización de fuente vía `fontdb`/`cosmic-text`, no algo que MonkeyShell controle directamente; se paga una sola vez por glyph único gracias al cache LRU de 16384 entradas.

### `monkeyshell_vt::Vt::feed` — parsear bytes VT100/ANSI

Corrido con `cargo bench -p monkeyshell_vt` en reposo real (`uptime` load average 1.21, sin agentes concurrentes):

| caso | tiempo (10000 iteraciones del patrón) | throughput |
|---|---|---|
| `plain_text` | 53.4-53.8 ms | 37.2-37.4 MiB/s |
| `dense_sgr_git_diff` (muchos códigos de color, como un `git diff`) | 66.4-67.5 ms | 29.6-30.1 MiB/s |

Esto más que duplica el throughput de la primera medición de la sesión (~17-18 MiB/s) después de activar `lto = true, codegen-units = 1` en el perfil `release`. Una medición anterior tomada con 2 agentes de auditoría corriendo en paralelo (load average 16-30) había dado números ligeramente más optimistas (~40/~29 MiB/s) por ruido de contención — esta tabla es la limpia, de referencia.

## Qué falta para un benchmark más completo

- Throughput de renderizado bajo carga real (`cat`/`yes` de un archivo grande dentro de cada terminal) — requiere automatización de teclado (`xdotool`), no instalado a propósito (hubiera necesitado `sudo apt install`).
- Latencia de input→pixel (frame time real bajo tipeo) — mismo bloqueo de herramienta.
- Comparación bajo GPU discreta vs integrada (esta máquina no se identificó explícitamente la GPU usada por cada app).

Si Nestor quiere esos números, puede correr una sesión con `xdotool` instalado explícitamente (con su propio OK para el `sudo apt install`, por su propia regla de no usar sudo sin confirmar) o medirlo a mano con un cronómetro.

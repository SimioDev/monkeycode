# MonkeyShell Performance Baseline — 2026-11-21

Real measured numbers from `criterion` benchmarks, not estimates. This is a
baseline for *this* commit only. Task 21-23 (multiplexing N real PTYs for
splits) is being built in parallel in other worktrees and is expected to
change `monkeyshell_renderer` and `monkeyshell_vt` cost — rerun these benches
after that work lands and diff against this file, don't assume these numbers
still hold.

## Reference point

- Commit: `f5969ea9bfc6376c6557f7a6d5e2194230d5697c` (2026-11-21), `main` after
  Task 20 (pane tree) + Task 24 (preferences overlay), before Task 21-23.
- Repo state: clean worktree, no uncommitted changes besides this task's own
  benches when the numbers below were captured.

## Machine

- `uname -a`: `Linux gx-lt-pc2k42ft 7.0.0-44-generic #44-Ubuntu SMP PREEMPT_DYNAMIC Fri Nov 6 02:38:04 UTC 2026 x86_64 GNU/Linux`
- CPU: Intel(R) Core(TM) i7-1185G7 @ 3.00GHz (11th Gen), `nproc` = 8
- Toolchain: `rustc 1.99.1`, `cargo 1.99.1`
- `criterion = "0.5.1"`, `cargo bench` (release/optimized profile, gnuplot not
  installed so criterion fell back to its plotters backend — doesn't affect
  the numbers, only the HTML report)

## Conditions / caveats

- This is a laptop, not a dedicated bench box: no CPU governor pinning, no
  isolated core, background processes (editor, browser, etc.) were present.
  Treat the numbers as directionally real, not lab-grade precise — a second
  run moved `vt_feed` throughput by roughly 1 MiB/s between samples.
- Two pre-existing, unrelated real-shell e2e tests
  (`monkeyshell/tests/e2e_shell_session.rs`,
  `monkeyshell_pty/tests/spawn_echo.rs`) flaked once while a `cargo build`
  was running concurrently in the background (shell startup exceeded their
  2-3s deadline under CPU contention), then passed cleanly on every rerun
  with nothing else competing for CPU. Same root cause as the
  `pty_vt_round_trip` latency number below being as high as it is: this
  machine's interactive shell (zsh + a multi-line prompt, the tests'
  comments mention starship) has real, non-trivial startup/render cost that
  shows up directly in anything timing a real shell round trip.
- No comparison against Alacritty/Kitty is included. I looked for a public,
  independently-run benchmark with a comparable methodology (same corpus,
  same metric, same class of hardware) and didn't find one: Alacritty's
  `vtebench` measures PTY-read throughput, not parser throughput in
  isolation, and the only MB/s table I found (a `CuTTY` project doc) is
  self-published by a competing terminal project on its own hardware, not
  an independent source — not something I'll cite as a comparison. These
  numbers stand on their own as *this machine's* baseline.

## 1. `build_row` (monkeyshell_renderer) — ns/row

`Renderer::build_row` builds the background quads + glyph list for one grid
row. Benchmarked at 80/120/200 columns, glyph cache cold (fresh, pays
rasterization) vs warm (pre-populated, steady-state), plain cells vs cells
with a selection/bold/underline/dim mix every 4th cell. Median of 100
samples (criterion's point estimate), `cargo bench -p monkeyshell_renderer
--bench render`:

| cols | cache | attrs  | time (median) |
|-----:|-------|--------|---------------:|
| 80   | warm  | plain  | 3.42 µs |
| 80   | warm  | mixed  | 3.88 µs |
| 80   | cold  | plain  | 1.02 ms |
| 80   | cold  | mixed  | 1.99 ms |
| 120  | warm  | plain  | 4.11 µs |
| 120  | warm  | mixed  | 4.89 µs |
| 120  | cold  | plain  | 1.04 ms |
| 120  | cold  | mixed  | 1.97 ms |
| 200  | warm  | plain  | 6.99 µs |
| 200  | warm  | mixed  | 8.28 µs |
| 200  | cold  | plain  | 0.95 ms |
| 200  | cold  | mixed  | 1.37 ms |

Full ranges (criterion's [low, median, high] confidence interval) are in
`cargo bench` output, not repeated here for brevity.

Reading these:

- **Warm cache scales with columns, as expected**: plain goes 3.42 → 4.11 →
  6.99 µs from 80 to 200 cols, roughly linear with the number of cells drawn.
  Mixed attributes cost ~15-20% more than plain at the same width (extra
  branch work for selection/dim color swap + an extra underline quad), which
  is cheap relative to the glyph lookup itself.
- **Cold cache cost does *not* scale with columns** — it's ~1-2ms regardless
  of width. That's because the test rows only use 26 distinct letters
  (`a`-`z`) repeating, so the one-time cost is dominated by rasterizing those
  ~26 (plain) or ~52 (plain+bold variant) unique glyphs once via
  `cosmic-text`/`swash`, not by the number of cells. A row with more distinct
  characters (e.g. mixed-width Unicode) would cost more per cold row; this
  benchmark intentionally isolates "cache miss cost per unique glyph" rather
  than "cache miss cost per cell".
- The practical read: **the glyph cache is doing its job** — after the
  first frame, a resize or a scroll that reuses already-seen characters costs
  low-single-digit microseconds per row (well under a frame budget), while
  the first time a new glyph (new font size, new bold variant, a character
  never seen before) appears it costs roughly a millisecond, paid once per
  unique glyph, not per cell.

## 2. `Vt::feed` (monkeyshell_vt) — throughput

`Vt::feed` parses raw PTY bytes into the terminal grid (vendored
`alacritty_terminal` state machine). Benchmarked on a ~2 MiB corpus of
plain text vs a ~2 MiB corpus simulating `git diff --color` output (dense
SGR: `\x1b[31m`/`\x1b[32m`/`\x1b[36m`/`\x1b[1m`/`\x1b[0m` interleaved with
real diff-shaped text, reset after every colored line). Each sample uses a
fresh `Vt` (cost of `Vt::new` excluded from the timing), `cargo bench -p
monkeyshell_vt --bench feed`:

| corpus | size | time (median) | throughput (median) |
|--------|-----:|---------------:|---------------------:|
| plain text | 2,097,186 bytes | 114.05 ms | 17.54 MiB/s |
| dense SGR (`git diff --color`-like) | 2,098,942 bytes | 107.85 ms | 18.56 MiB/s |

Within the noise of this machine, dense SGR did not come out meaningfully
slower than plain text — if anything it measured slightly faster, which is
within the run-to-run variance already noted above (both corpora have wide
criterion confidence intervals: plain is [16.86, 18.21] MiB/s, dense is
[17.40, 19.82] MiB/s, and they overlap). The honest read is: at this corpus
size and this machine, SGR parsing overhead isn't the dominant cost — it's
noise-level relative to everything else `Vt::feed` does per byte (grid
writes, line wrapping, cursor tracking). Re-run this one in particular
after Task 21-23 lands, since that's exactly the kind of number multi-pane
work could move.

## 3. PTY → `Vt` round-trip latency (real shell)

Real latency, not synthetic: spawns one real shell via `monkeyshell_pty::Pty`
(reusing the exact busy-poll pattern already used in
`monkeyshell/tests/e2e_shell_session.rs` and
`monkeyshell_pty/tests/spawn_echo.rs` — no new pattern invented), then times
`echo <marker>` round trips from the write call to the marker appearing
parsed in the `Vt` grid. The marker is produced via shell arithmetic
(`$((offset+n))`) so the typed command's own tty-echo can't accidentally
satisfy the search before the real command output does — same trick the
existing e2e test already uses. 20 samples, `cargo bench -p monkeyshell
--bench pty_vt_latency`:

| | time |
|---|---:|
| median | 55.35 ms |
| range (low–high) | 53.75 ms – 56.77 ms |

This number is dominated by the interactive shell itself (zsh with a
multi-line prompt), not by `monkeyshell_pty` or `monkeyshell_vt` — a bare
`echo` in a minimal shell would be far faster. It's a real, honest
end-to-end number for "type a command in MonkeyShell on this machine, how
long until the result is in the parsed grid," which is the actual thing
Nestor asked to measure; it is not a number that isolates this repo's own
code from shell/prompt overhead.

## How to reproduce

```sh
cargo bench -p monkeyshell_renderer --bench render
cargo bench -p monkeyshell_vt --bench feed
cargo bench -p monkeyshell --bench pty_vt_latency
```

Each run also writes a `target/criterion/<name>/report/index.html` with
plots for the plotters-backend fallback, if useful for visual before/after
diffing later.

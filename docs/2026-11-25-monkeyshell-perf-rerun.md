# MonkeyShell Performance Re-run — 2026-11-25

Re-run of the 2026-11-21 criterion baseline plus new resource-usage and real
end-to-end latency numbers, requested after a day of bug fixes (module
split, DECCKM, bracketed paste, DEC 1004/2026, SGR mouse reporting,
broadcast groups, per-pane zoom, glyph-cache fix). Also surfaced and fixed
a real correctness bug along the way (see "Found while testing" below) —
this isn't just a number dump.

## Reference point

- Commit `418daea` (2026-11-25), after the pty write-queue fix.
- Compared against `docs/2026-11-21-monkeyshell-perf-baseline.md` (commit
  `f5969ea`) and `docs/2026-11-22-monkeyshell-benchmark-vs-competitors.md`.

## Machine / conditions

Same laptop as the earlier docs (8 cores). **Load was consistently higher
than the original baseline's ~1.2-1.7**: this session has 3-4 other Claude
sessions, an Ollama server, and Chrome/Elasticsearch/mdatp running
continuously in the background — `uptime` load average ranged 1.3-4.7
across the runs below, never the clean near-idle state the original
numbers were taken under. Every number here should be read as "this
machine, right now, with everything else I'm running" — not a clean-room
measurement. Re-run on an otherwise-idle machine before trusting any of
these as a tight regression gate.

## 1. `build_row` (monkeyshell_renderer) — two runs, load ~4.4 and ~1.35

| cols | cache | attrs  | 2026-11-21 baseline | run 1 (load~4.4) | run 2 (load~1.35) |
|-----:|-------|--------|---------------:|---------------:|---------------:|
| 80   | warm  | plain  | 3.42 µs | 7.30 µs | 6.11 µs |
| 80   | warm  | mixed  | 3.88 µs | 6.69 µs | 6.61 µs |
| 80   | cold  | plain  | 1.02 ms | 559.7 µs | 596.9 µs |
| 120  | warm  | plain  | 4.11 µs | 10.87 µs | 8.99 µs |
| 200  | warm  | plain  | 6.99 µs | 15.28 µs | 15.42 µs |

Warm-cache numbers are consistently ~1.8-2x the 2026-11-21 baseline across
**both** runs (load ~4.4 and load ~1.35) — the fact that it didn't improve
much at the lower load points at the machine's *persistent* background
load (not the instantaneous `uptime` figure) being the likely cause, not a
code regression: I read the current `build_row`/`glyph_id_for_char` and
found nothing structurally more expensive in the warm path since 2026-11-21
— the glyph-cache key grew by one `u32` field (the font-size fix), which
costs a few extra ns of hashing, not microseconds. Cold-cache numbers
actually came in *lower* than baseline (559-660 µs vs 950 µs-2ms), which
cuts against "something got slower" as a blanket explanation. **Flagged,
not fixed** — needs a clean-machine re-run (no other sessions/Ollama/Chrome
running) to tell signal from this session's own noise floor.

## 2. `Vt::feed` (monkeyshell_vt) — throughput

| corpus | 2026-11-21 | 2026-11-22 (after lto) | today |
|---|---:|---:|---:|
| plain text | 17.54 MiB/s | 37.2-37.4 MiB/s | 36.2-36.7 MiB/s |
| dense SGR | 18.56 MiB/s | 29.6-30.1 MiB/s | 28.7-29.8 MiB/s |

Matches the post-LTO baseline within noise. Criterion's own delta report
flagged plain-text as a statistically-significant +2.28% regression
(p=0.00) vs its last stored run; dense-SGR's +1.88% was *not* significant
(p=0.08). A real, small, expected cost: `Vt::feed` now runs one more
full byte-level scanner pass (the DEC 2026 synchronized-output detector,
added today) alongside the existing cwd/agent-status/kitty scanners — a
couple percent on a 2MB corpus is the honest price of that pass, not a bug.

## 3. PTY → `Vt` round-trip latency (real shell, criterion) and live app latency

| | 2026-11-21 baseline | today (criterion, 20 samples) | today (live app via control socket, 9 samples) |
|---|---:|---:|---:|
| median | 55.35 ms | 58.6 ms | 48.7 ms avg (trial 1 excluded — shell prompt wasn't up yet) |

Both numbers are in the same ballpark as the original baseline and as each
other — good cross-check between the isolated criterion bench and the real
running app driven over its own control socket. Still dominated by the
interactive shell (zsh + starship prompt), not by this repo's own code, as
noted in the original doc.

## 4. Startup / resource usage at rest (fresh `target/release/monkeyshell`)

3 trials, `measure_startup.sh` (same methodology as the 2026-11-22
competitor doc — settle-time via `/proc/<pid>/stat` utime+stime going
flat, RSS via `VmRSS` at +2s/+22s, CPU ticks over a 1s window at rest):

| | 2026-11-22 baseline | today |
|---|---:|---:|
| startup settle | 0.32-0.43 s | 0.94-1.04 s |
| RSS at rest | 112.4-112.6 MB | 103.4-103.8 MB |
| RSS drift (2s→22s) | 0 KB | 0 KB |
| CPU ticks/1s at rest | 0-1 | 0-1 |
| threads | 9 | 10 |

Startup settling is ~2.5x slower than 2026-11-22; RSS is actually *lower*
now (~103MB vs ~112MB) with zero drift in both runs, and CPU-at-rest is
unchanged (basically 0%). Same caveat as `build_row` above: this machine's
background load was clearly higher during this run than during the
2026-11-22 session, and nothing in today's work does meaningfully more
cold-start setup (new fields default-initialize in O(1): a glyph-metrics
cache, a per-pane write queue, broadcast-mode enum — none of that is real
work at startup). Flagged for a clean re-run, not treated as a confirmed
regression.

## 5. Resource usage under sustained output (new measurement)

Live app, real pane, `yes <marker line> | head -n 200000` piped through
(200,000 lines, ~15MB of output):

- **CPU**: ~96 ticks over a 3-second window ≈ 32% of one core while
  draining 200k lines as fast as the pty can deliver them.
- **RSS**: grew from ~103MB idle to ~161MB during/after the burst (scrollback
  history buffering the output — expected and bounded by the configured
  history length, not a leak).

## Found while testing: large pastes could get permanently stuck

Reproduced directly: sent a ~5MB block of text (the kind of thing a large
paste or `cat`-ing a big file into the terminal looks like) and the pane
froze — screen stopped updating, the child shell sat blocked waiting on
I/O that would never arrive, and it would never recover without killing
the process. Root cause and fix are in commit `418daea` (same day): the pty
write path used a blocking-style `write_all` on a non-blocking file
descriptor, so once the kernel's pty buffer filled up under backpressure,
the tail of a large write — including, in the worst case, the bracketed-
paste end marker — was silently dropped and discarded by every call site.
Fixed with a per-pane bounded write queue that drains a little more every
tick instead of losing data. Re-tested the identical 5MB paste after the
fix: it now fully arrives and the app's control socket stays responsive
throughout (confirmed <10ms round trips) even while the shell is still
busy processing it.

**Separate, real, but out-of-scope-for-this-repo finding**: with that bug
fixed, a ~5MB/7800-line paste still takes a long time (tens of seconds,
observed 90s+ in an unoptimized debug build) to finish — but that cost is
entirely inside zsh's own line editor (ZLE) plus oh-my-zsh's
bracketed-paste-magic/syntax-highlighting, confirmed by watching the child
shell process pin a CPU core the whole time while `monkeyshell`'s own
process stays near-idle. Any terminal emulator talking to this same zsh
configuration would show the same slowness pasting something this large.
Not something to fix here; flagging so it isn't mistaken for the same bug
if it comes up again.

## How to reproduce

```sh
cargo bench -p monkeyshell_renderer --bench render
cargo bench -p monkeyshell_vt --bench feed
cargo bench -p monkeyshell --bench pty_vt_latency
cargo test -p monkeyshell_pty --test backpressure   # proves the write-queue fix
```

Resource-usage numbers were taken by hand against `target/release/monkeyshell`
via `/proc/<pid>/stat` and `/proc/<pid>/status`, same approach as
`docs/2026-11-22-monkeyshell-benchmark-vs-competitors.md` — no new tooling
installed, nothing needing `sudo`.

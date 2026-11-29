# MonkeyShell Security Review — 2026-11-21

Full-codebase security and best-practices audit requested ahead of a future
public GitHub release, not a review of the recent diff only. Scope: terminal-
specific attack classes (escape-sequence injection from the program running
inside the PTY, `unsafe` outside the vendored engine, config file handling,
inherited environment/file descriptors, dependency supply chain) plus a
concrete recommendation for the future `curl | sh` installer.

Severity is rated for *this project today*: a single-user desktop terminal
emulator with no network listener and no privilege boundary other than "the
user's own shell." Several findings would be rated higher for a multi-user
server tool or a browser; they are not here, and the rating says so.

## Summary

- 9 findings. 2 fixed now (mechanical, no behavior change for a normal user).
  7 documented, no code change — either blocked on a larger dependency bump,
  or a behavior-visible decision left for Nestor, or purely informational.
- `cargo test --workspace`: 354 passed, 1 ignored, clean.
- `cargo clippy --workspace --all-targets -- -D warnings`: clean.
- Read before publishing anything on GitHub, in this order:
  1. **Finding 1 (cross-pane PTY fd leak)** — the most serious thing found,
     already fixed, but worth understanding *why* it mattered for a
     multi-pane terminal.
  2. **Finding 4 (`lru` unsound advisory via `glyphon`)** — the one real
     dependency CVE-class issue `cargo audit` found, not fixed because the
     fix needs a `glyphon` bump this review didn't attempt.
  3. **Section 6 (installer recommendation)** — the decision that is most
     visible to anyone who installs MonkeyShell from GitHub.

## Methodology

- Read every `unsafe` block outside `monkeyshell_vt/src/vendored/` (5 in
  `monkeyshell_pty`, 2 in `monkeyshell_renderer`).
- Traced how terminal output reaches the UI: `monkeyshell_vt::Vt` feeds raw
  PTY bytes into the vendored `alacritty_terminal` parser and reads back only
  grid cells, cursor state and damage — never alacritty's `Event` stream.
- Read `monkeyshell_config::Config::save()` and its existing test suite.
- Read `monkeyshell_pty`'s env scrub list and `Pty::spawn()` fork/exec path
  end to end.
- Installed `cargo-audit` 0.23.0 to `~/.cargo/bin` (no sudo needed) and ran
  it against the real `Cargo.lock` (341 packages, 335 from crates.io + 6
  workspace-local crates).
- Confirmed every non-local `Cargo.lock` entry's `source` is
  `registry+https://github.com/rust-lang/crates.io-index` — no git/URL
  dependencies anywhere in the tree.
- Web-searched for a public CVE/RUSTSEC advisory against vendored
  `alacritty_terminal` 0.25.1 specifically (it isn't a `Cargo.lock` entry, so
  `cargo audit` can't see it).

## Findings

### Finding 1 — Cross-pane PTY master fd leaked into sibling shells (FIXED)

**Severity: High** for a multi-pane terminal (this project's core design),
despite being a single-user desktop app.

`Pty::spawn()` opens a PTY master/slave pair via `nix::pty::forkpty` (which
wraps glibc's `forkpty(3)`). glibc's own `forkpty()` correctly closes *its
own* master fd in *its own* child before `login_tty`/exec — that part was
already safe for a single pane spawned in isolation.

The bug is about *other, already-open* panes. `fork()` duplicates the entire
file descriptor table of the calling process. `openpty()`/`forkpty()` do not
set `O_CLOEXEC` on the master fd (confirmed by reading
`nix-0.31.4/src/pty.rs`: `libc::openpty`/`libc::forkpty` are called with no
`O_CLOEXEC` flag, and `monkeyshell_pty` previously only called
`set_nonblocking()` on the new master, never touching `FD_CLOEXEC`).

Concretely: with two panes open, pane A's master fd (say fd 7) is still open
in the MonkeyShell process when pane B is spawned. `fork()` for pane B
duplicates fd 7 into pane B's child, and because fd 7 has no `FD_CLOEXEC`,
it **survives `execvpe()` into pane B's shell**. Any program run inside pane
B (a compiled binary, a script, anything that can read `/proc/self/fd/`) now
has an inherited read/write handle to pane A's PTY master — the same
capability MonkeyShell itself has over pane A. That means a program in one
pane could inject keystrokes into a sibling pane as if the user typed them,
or read everything that pane displays. This is the real, documented class of
bug the task asked me to check for (CWE-403, "exposure of file descriptor to
unintended control sphere") — same family as historical pty-leak bugs in
other multiplexers/terminals.

**Fix applied**: `Pty::spawn()` now sets `FD_CLOEXEC` on the master fd right
after creation, alongside the existing `O_NONBLOCK` call
(`monkeyshell_pty/src/lib.rs`, new `set_cloexec()` helper, same `fcntl`
pattern already used for `O_NONBLOCK`). A regression test
(`spawned_pty_master_fd_has_cloexec_set`) spawns a real PTY and asserts the
flag is set via `fcntl(F_GETFD)`.

This closes the leak for every *future* pane spawned after this fix. It does
not retroactively help an already-running single-pane instance — there's
nothing to retroactively help, since the leak only exists once a second pane
exists in the same process.

### Finding 2 — `Config::save()` temp file: predictable name, no `O_EXCL`, relies on umask (FIXED)

**Severity: Low** today (single-user `~/.config/monkeyshell/`, nothing
sensitive stored yet); worth hardening now while it's cheap, per the task's
own framing ("confirm permissions aren't world-writable if config ever holds
something sensitive").

The old code wrote the temp file with `std::fs::write(&tmp_path, ...)`,
which opens with `O_CREAT | O_TRUNC` (no `O_EXCL`) and leaves permissions to
the process umask (typically `0644` — world-readable). The temp filename
itself (`.{file_name}.tmp-{pid}`) is predictable since the PID is visible to
any local process. In this project's actual deployment (single user's own
`~/.config` directory, not a shared/world-writable path) this isn't
practically exploitable by another user, but it's an easy, behavior-neutral
hardening:

**Fix applied**: the temp file is now opened with
`OpenOptions::new().write(true).create_new(true).mode(0o600)`, so (a) a
pre-existing file/symlink at the predictable temp path makes the write fail
closed instead of following it, and (b) the file is `0600` from creation
regardless of umask. `save()`'s existing "never corrupt the real config on a
failed write" test still passes unchanged — the rename only ever happens
after a successful write to the *temp* path, which was already true before.

### Finding 3 — OSC 52 (clipboard), OSC 0/1/2 (title), OSC 8 (hyperlinks): none of these are implemented yet

**Severity: Informational** (nothing to fix — there is no code path to fix).

Checked this carefully because it's the most commonly-cited real
vulnerability class in terminal emulators. Result: `monkeyshell_vt::Vt` wraps
the vendored `alacritty_terminal` engine with `VoidListener`
(`impl EventListener for VoidListener {}` — an empty trait impl). The
vendored engine *does* parse OSC 52/0/1/2/8 correctly (it's upstream
Alacritty code, unmodified), and does emit `Event::ClipboardStore`,
`Event::Title`, etc. — but `VoidListener` silently discards every one of
them. Confirmed by grepping all event handling in `monkeyshell`'s UI code:
clipboard writes (`copy_to_clipboard`/`read_clipboard` in
`monkeyshell/src/main.rs`) are only ever called from explicit user actions
(mouse selection release, the right-click context menu, `Ctrl+Shift+C/V`) —
never from anything the PTY's output stream triggers. Same for window
title: grepping `monkeyshell_vt/src/lib.rs` for `title` (case-insensitive)
returns nothing; `docs/superpowers/plans/2026-11-21-monkeyshell-m1-tabs-
splits-prefs.md` Task 25 ("título de ventana real, OSC 0/1/2") is still
unchecked — it's planned, not built.

**Net result**: today, no program running inside MonkeyShell can write to
the system clipboard, spoof the window title, or register a clickable
hyperlink, no matter what escape sequences it emits. That's a correct,
secure starting state. It also means there is nothing to "fix" here now —
but it's the single most important thing to get right *when* Task 25 (and
any future OSC 52/8 work) is implemented, so leaving these as explicit,
written-down requirements for whoever picks that up:

- **OSC 52 (clipboard write-from-PTY-output)**: if/when implemented, do not
  wire `Event::ClipboardStore` straight to `arboard::Clipboard::set_text()`
  unconditionally. Any program whose output reaches the terminal (`cat` of
  an untrusted file, `curl` of a compromised page, even scrollback a user is
  just reading, not running) could silently exfiltrate-by-clipboard or
  clipboard-inject. Real prior art (iTerm2, tmux) had bugs exactly here.
  Recommend: off by default, or gated behind an explicit confirmation/toast,
  or at minimum restricted to the foreground/focused pane with a visible
  indicator when it fires.
- **OSC 0/1/2 (window/tab title)**: low risk by itself, but sanitize before
  display — strip control characters and cap length before calling
  `Window::set_title()` or writing a tab label, so a hostile program can't
  use control characters for terminal/UI-level trickery or make the title
  unreasonably long. A spoofed title ("sudo password:") is a real social-
  engineering vector other terminals have had to think about; sanitizing
  isn't a defense against spoofing content itself (that's inherent to the
  feature), but it is the mechanical part worth doing when this is built.
- **OSC 8 (hyperlinks)**: if implemented, never let a clicked link open with
  an unvalidated scheme. Allow-list `http://`/`https://` (and maybe
  `mailto:`) at the point of handling a click; never let `file://` or no-
  scheme paths open directly as if they were trusted, and never execute
  anything — only ever hand the URL to the user's configured opener for an
  allow-listed scheme, with no fallback to shell execution.

Grid damage/out-of-bounds: `Vt::cell()` already clamps row/col against
`grid.screen_lines()`/`grid.columns()` and returns a default blank `Cell`
out of range instead of indexing the vendored grid directly — the wrapper
does not reintroduce an out-of-bounds read on top of the vendored engine.

### Finding 4 — `lru` 0.16.4 unsound advisory (RUSTSEC-2026-0253), fix blocked by `glyphon`'s pinned range (NOT fixed — pending decision)

**Severity: Medium** (a real RustSec advisory: "potential use-after-free due
to lack of panic safety in `LruCache::pop()`"), **not applied**.

`cargo audit` found two items, no exploitable CVEs:

```
Crate:     ttf-parser 0.25.1 — unmaintained (RUSTSEC-2026-0192), no fix available
Crate:     lru 0.16.4 — unsound (RUSTSEC-2026-0253), fix: upgrade to >=0.18.2
```

`lru` is a transitive dependency of `glyphon` 0.12.0, which the glyph cache
mentioned in `AGENTS.md`'s accepted-debt section sits on top of.
`glyphon-0.12.0/Cargo.toml` pins `lru = "0.16.2"` (caret range, i.e.
`>=0.16.2, <0.17.0`) — `0.18.2` doesn't satisfy that range, so `cargo
update -p lru` alone cannot pull the fix; it needs a `glyphon` version bump,
which this review didn't do per the task's own rule (minor/patch bumps that
don't change compatibility: apply; anything needing a bump that could
change behavior: document, don't decide). Bumping a core rendering
dependency (text shaping/glyph cache) without being able to visually verify
the GPU-rendered output in this session is exactly that kind of call.

**Pending decision for Nestor**: check whether a newer `glyphon` is
available that bumps its `lru` requirement, and if so, schedule that bump
(with a visual smoke-test pass — scrolling, resizing, unicode/emoji
rendering) separately from this review.

`ttf-parser` unmaintained has no fixed version to move to — informational
only, nothing actionable today.

### Finding 5 — `alacritty_terminal` 0.25.1 vendored: no known CVE (confirmed, no action needed)

Checked explicitly because `cargo audit` cannot see vendored code (it's
copied source under `monkeyshell_vt/src/vendored/`, not a `Cargo.lock`
entry). Web search for a RUSTSEC/CVE advisory against `alacritty_terminal`
0.25.1 specifically found none — only routine distro packaging activity and
an unrelated advisory for a different crate (`tracing-subscriber`,
CVE-2025-58160, not in this dependency tree at all). A newer upstream
0.26.0 exists but nothing suggests it's a security fix. No action taken;
this is a "checked and clean" result, not a gap.

### Finding 6 — Shell-exec path has no injection surface (confirmed, no action needed)

`Pty::spawn()` execs the shell via `nix::unistd::execvpe(&shell_cstring,
&args, &child_envp)` with `args = [shell_cstring.clone()]` — argv is always
exactly one element, the shell path itself, built from `CString::new`, never
from string concatenation or shell parsing of untrusted input. There is no
code path anywhere that builds a shell command line from string
interpolation. This rules out the classic "shell injection via crafted
argv/env" class entirely — worth stating explicitly as a clean result since
it's the most common way terminal-adjacent tools get this wrong.

Fork/exec ordering is also correct for async-signal-safety: everything that
allocates (`CString`s, `build_child_envp()`'s `BTreeMap`) happens *before*
`forkpty()`; the child branch only calls `signal()` (async-signal-safe),
`execvpe()` (async-signal-safe), and `libc::_exit()` on exec failure — no
allocation after fork, before exec. No bug found here.

### Finding 7 — Env scrub list: sufficient for today's purpose, two forward-looking gaps (documented, not changed)

**Severity: Low**, intentionally not changed — both gaps below are
behavior-visible design calls, not obvious bugs.

`SCRUB_ENV_PREFIXES`/`SCRUB_ENV_EXACT` exist to stop the child shell from
inheriting *other terminal emulators'* self-identifying variables
(`TERMINATOR_*`, `KITTY_*`, `VTE_VERSION`, etc.) so programs inside
MonkeyShell don't misdetect which terminal they're running in. Verified
MonkeyShell itself does not currently call `std::env::set_var` anywhere
(confirmed by grep) — there is no MonkeyShell-owned environment variable
being leaked today, so there's nothing to add to the scrub list for that
specific concern yet.

Two things worth tracking, not fixing now:

- `LD_PRELOAD`/`LD_LIBRARY_PATH` are **not** scrubbed. Scrubbing them
  unconditionally would be a real behavior change: if the *user's own*
  shell environment legitimately sets these before launching MonkeyShell
  (e.g. for `valgrind`, a library shim, a dev environment), stripping them
  in every spawned pane would silently break that setup — not a security
  fix a terminal emulator should make unilaterally, since the user's own
  pre-existing environment isn't an attacker-controlled input.
- If the future packaging (point 6 below, or any AppImage-style bundling)
  ever makes the MonkeyShell *binary itself* set `LD_LIBRARY_PATH`/
  `APPDIR`/`APPIMAGE` to find its own bundled shared libraries, **that**
  specific case should be added to the scrub list before shipping, so a
  shell spawned inside MonkeyShell (and everything launched from it) doesn't
  inherit a library search path meant only for MonkeyShell's own process and
  pick up bundled/mismatched libraries instead of the system's. Nothing to
  scrub today because nothing sets these yet — flagging it so it isn't
  forgotten once packaging work starts.

### Finding 8 — Two `unsafe` raw-pointer-to-bytes casts in the renderer lack a safety invariant note (documented, not changed)

**Severity: Low.** `monkeyshell_renderer/src/lib.rs:385` and `:1592` both do
the same thing: reinterpret a `&[T]` (`QUAD_VERTICES: [[f32; 2]; 4]` and
`instances: &[QuadInstance]`, the latter `#[repr(C)]`) as `&[u8]` via
`std::slice::from_raw_parts(ptr as *const u8, size_of_val(...))` to upload
to a GPU buffer. Both are sound as written: `QuadInstance` is `#[repr(C)]`
with no padding-sensitive layout concerns for this use, `QUAD_VERTICES` is a
plain `[f32; 2]` array (no padding at all), sizes are computed correctly,
and the resulting slice is only read immediately within the same function,
never held past the borrow of the source. Neither is a bug.

What's missing, per the task's own criterion, is a written justification —
but this project's hard rule is zero new comments, so I can't add one as a
code comment, and I'm not going to invent a doc-comment workaround that
dodges the letter of that rule. Documenting here instead: these two blocks
are the standard "POD struct to GPU-buffer bytes" pattern seen in most wgpu
renderers, and the safe, drop-in way to remove the `unsafe` entirely is
`bytemuck::cast_slice` (deriving `bytemuck::Pod`/`Zeroable` on
`QuadInstance` and the vertex type) — a well-established crate for exactly
this. Left undone here because it's a rendering-path change I can't visually
verify in this session (no display), and the task's own rule is not to make
behavior-adjacent calls unilaterally without being able to confirm nothing
broke. Recommend as a follow-up task with a manual visual smoke-test step.

### Finding 9 — Supply chain: all dependencies confirmed from crates.io (confirmed, no action needed)

341 `Cargo.lock` packages total: 335 carry
`source = "registry+https://github.com/rust-lang/crates.io-index"`; the
remaining 6 are this workspace's own local crates (no `source` line, as
expected for path dependencies). Zero git/URL dependencies anywhere in the
tree — the entire build is sourced from the official registry. Good
starting posture for a public release: nobody installing MonkeyShell from
source is pulling code from an unverified git fork.

## 6. Installer recommendation (`curl | sh`) — not implemented, write-up only as requested

This is the single most consequential security decision for anyone who
installs MonkeyShell after it's public, so it's worth being blunt: **a blind
`curl https://.../install.sh | bash` with nothing for the user to inspect
first is bad practice, not a style nitpick.** It means nobody actually
verifies what they're running, and a compromise of the hosting
server/CDN/DNS (or just a bug in a "detect latest" step) executes arbitrary
code on the installer's machine with zero gate in between. This is
well-documented, broadly-criticized behavior across the industry, not a
MonkeyShell-specific concern, but "everyone does it" doesn't make it the
better default for a security-conscious release.

Concrete, ranked recommendation:

1. **Best**: publish signed release binaries with SHA256 checksums
   (GitHub Releases supports this natively), and if a `curl | sh` entry
   point is still wanted for convenience, make that script's *only* job be:
   detect OS/arch, download the matching release asset, download and verify
   its checksum (and GPG/minisign signature if feasible) **before**
   executing or installing anything, then stop — never silently fall back
   to "build from main" or skip verification on any failure.
2. **Also good, and the lowest-effort one**: `cargo install --git
   https://github.com/<org>/monkeyshell --tag vX.Y.Z` (or once published,
   `cargo install monkeyshell` from crates.io). The user is already trusting
   `cargo`/crates.io for every other Rust tool they use; Rust compiles from
   source, which is inherently more auditable than running an opaque
   installer script, at the cost of compile time. Pin a tag/version in the
   documented command, never "whatever `main` currently is."
3. **If `curl | sh` convenience is still wanted over both of the above**:
   keep the script itself tiny, host it at a *versioned, pinned* URL (not
   a path that silently changes meaning over time), and have it do nothing
   more than step 1's detect+verify+fetch — never "always get the latest
   from `main` with no verification," which is the specific pattern most
   criticized in the wild.

No installer script exists in this repo yet (confirmed — `docs/` and the
repo root have nothing named `install*`), so there's nothing to review
today; this section is the documented recommendation for when that work
starts, per the task.

## What was fixed vs. what's pending Nestor's call

**Fixed in this pass** (mechanical, `cargo test --workspace` +
`cargo clippy --workspace --all-targets -- -D warnings` both clean after):

- Finding 1: `FD_CLOEXEC` on every PTY master fd (`monkeyshell_pty/src/lib.rs`).
- Finding 2: `Config::save()` temp file now `create_new` + explicit `0600`
  (`monkeyshell_config/src/lib.rs`).

**Pending, left as documented findings, no code changed:**

- Finding 4: `lru` unsound advisory — needs a `glyphon` version bump first.
- Finding 7: `LD_PRELOAD`/`LD_LIBRARY_PATH` scrub — a design call about user
  environment inheritance, not a bug; revisit once packaging (point 6)
  actually sets process-owned vars that need scrubbing.
- Finding 8: renderer `unsafe` → `bytemuck::cast_slice` migration — sound as
  written, but a rendering-path change that needs a visual smoke test this
  session can't perform.
- Finding 3: OSC 52/0/1/2/8 — nothing to fix (not implemented), but the
  three design requirements above should be read before anyone builds Task
  25 or any future hyperlink/clipboard-from-PTY feature.
- Section 6: installer recommendation — write-up only, no script written,
  per the task.

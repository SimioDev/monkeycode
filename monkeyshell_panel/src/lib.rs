use std::io::{self, Read, Write};
use std::os::unix::process::CommandExt;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::thread;

pub const MAX_BLOCK_CHARS: usize = 12_000;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ClaudeEvent {
    Chunk(String),
    Finished { success: bool },
    Failed(String),
}

pub struct ClaudeRun {
    events: Receiver<ClaudeEvent>,
    child: Arc<Mutex<Option<Child>>>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CommandSpec {
    pub program: String,
    pub args: Vec<String>,
    pub stdin: Option<String>,
    pub cwd: Option<PathBuf>,
    pub env: Vec<(String, String)>,
}

pub fn build_prompt(block_text: &str, exit_code: Option<i32>) -> String {
    let trimmed = block_text.trim_end();
    let total = trimmed.chars().count();
    let body: String = if total > MAX_BLOCK_CHARS {
        let tail: String = trimmed.chars().skip(total - MAX_BLOCK_CHARS).collect();
        format!("[...output truncated, showing the last {MAX_BLOCK_CHARS} characters...]\n{tail}")
    } else {
        trimmed.to_string()
    };
    let status = match exit_code {
        Some(0) => "It exited successfully (exit code 0).".to_string(),
        Some(code) => format!("It failed with exit code {code}."),
        None => "Its exit status is unknown.".to_string(),
    };
    format!(
        "Below is a command I just ran in my terminal together with its output. {status} \
         Explain briefly what happened. If something went wrong, say why and suggest the single \
         most useful next command to run. Reply concisely in the language I wrote in.\n\n\
         ----- terminal block -----\n{body}\n----- end -----"
    )
}

fn push_valid_utf8(pending: &mut Vec<u8>, tx: &Sender<ClaudeEvent>) {
    match std::str::from_utf8(pending) {
        Ok(text) => {
            if !text.is_empty() {
                let _ = tx.send(ClaudeEvent::Chunk(text.to_string()));
            }
            pending.clear();
        }
        Err(err) => {
            let valid = err.valid_up_to();
            if valid > 0 {
                let text = String::from_utf8_lossy(&pending[..valid]).into_owned();
                let _ = tx.send(ClaudeEvent::Chunk(text));
                pending.drain(..valid);
            }
            if err.error_len().is_some() {
                let text = String::from_utf8_lossy(pending).into_owned();
                let _ = tx.send(ClaudeEvent::Chunk(text));
                pending.clear();
            }
        }
    }
}

fn spawn_with_retry(spec: &CommandSpec) -> io::Result<Child> {
    let mut attempt = 0;
    loop {
        let mut command = Command::new(&spec.program);
        command
            .args(&spec.args)
            .stdin(if spec.stdin.is_some() { Stdio::piped() } else { Stdio::null() })
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .process_group(0);
        if let Some(cwd) = &spec.cwd {
            command.current_dir(cwd);
        }
        for (key, value) in &spec.env {
            command.env(key, value);
        }
        match command.spawn() {
            Err(err) if err.kind() == io::ErrorKind::ExecutableFileBusy && attempt < 20 => {
                attempt += 1;
                thread::sleep(std::time::Duration::from_millis(10));
            }
            other => return other,
        }
    }
}

impl ClaudeRun {
    pub fn start(binary: &str, prompt: &str) -> ClaudeRun {
        ClaudeRun::start_command(CommandSpec {
            program: binary.to_string(),
            args: vec!["-p".to_string(), prompt.to_string()],
            ..CommandSpec::default()
        })
    }

    pub fn start_command(spec: CommandSpec) -> ClaudeRun {
        let (tx, rx) = channel();
        let child_slot: Arc<Mutex<Option<Child>>> = Arc::new(Mutex::new(None));

        let spawned = spawn_with_retry(&spec);
        let mut child = match spawned {
            Ok(child) => child,
            Err(err) => {
                let _ = tx.send(ClaudeEvent::Failed(format!("could not start `{}`: {err}", spec.program)));
                return ClaudeRun { events: rx, child: child_slot };
            }
        };
        if let (Some(text), Some(mut pipe)) = (spec.stdin, child.stdin.take()) {
            thread::spawn(move || {
                let _ = pipe.write_all(text.as_bytes());
            });
        }
        let stdout = child.stdout.take();
        let stderr = child.stderr.take();
        if let Ok(mut slot) = child_slot.lock() {
            *slot = Some(child);
        }

        let waiter_slot = Arc::clone(&child_slot);
        thread::spawn(move || {
            let stderr_handle = stderr.map(|mut pipe| {
                thread::spawn(move || {
                    let mut text = String::new();
                    let _ = pipe.read_to_string(&mut text);
                    text
                })
            });
            if let Some(mut pipe) = stdout {
                let mut buf = [0u8; 4096];
                let mut pending: Vec<u8> = Vec::new();
                loop {
                    match pipe.read(&mut buf) {
                        Ok(0) | Err(_) => break,
                        Ok(n) => {
                            pending.extend_from_slice(&buf[..n]);
                            push_valid_utf8(&mut pending, &tx);
                        }
                    }
                }
                if !pending.is_empty() {
                    let _ = tx.send(ClaudeEvent::Chunk(String::from_utf8_lossy(&pending).into_owned()));
                }
            }
            let status = waiter_slot.lock().ok().and_then(|mut slot| slot.take()).and_then(|mut c| c.wait().ok());
            let stderr_text = stderr_handle.and_then(|h| h.join().ok()).unwrap_or_default();
            let success = status.is_some_and(|s| s.success());
            if !success && !stderr_text.trim().is_empty() {
                let _ = tx.send(ClaudeEvent::Failed(stderr_text.trim().to_string()));
            } else {
                let _ = tx.send(ClaudeEvent::Finished { success });
            }
        });

        ClaudeRun { events: rx, child: child_slot }
    }

    pub fn poll(&self) -> Vec<ClaudeEvent> {
        self.events.try_iter().collect()
    }

    pub fn cancel(&self) {
        if let Ok(mut slot) = self.child.lock()
            && let Some(child) = slot.as_mut()
        {
            let group = child.id() as libc::pid_t;
            unsafe {
                libc::killpg(group, libc::SIGKILL);
            }
            let _ = child.kill();
        }
    }
}

impl Drop for ClaudeRun {
    fn drop(&mut self) {
        self.cancel();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;
    use std::time::{Duration, Instant};

    fn fake_binary(tag: &str, script_body: &str) -> String {
        let dir = std::env::temp_dir().join(format!("monkeyshell_panel_{tag}_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("fake-claude.sh");
        std::fs::write(&path, format!("#!/bin/sh\n{script_body}\n")).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        path.to_string_lossy().into_owned()
    }

    fn collect_until_done(run: &ClaudeRun) -> Vec<ClaudeEvent> {
        let deadline = Instant::now() + Duration::from_secs(8);
        let mut all = Vec::new();
        while Instant::now() < deadline {
            let batch = run.poll();
            let done = batch.iter().any(|e| matches!(e, ClaudeEvent::Finished { .. } | ClaudeEvent::Failed(_)));
            all.extend(batch);
            if done {
                return all;
            }
            thread::sleep(Duration::from_millis(20));
        }
        panic!("run never finished: {all:?}");
    }

    fn joined_text(events: &[ClaudeEvent]) -> String {
        events
            .iter()
            .filter_map(|e| if let ClaudeEvent::Chunk(t) = e { Some(t.as_str()) } else { None })
            .collect()
    }

    #[test]
    fn streams_stdout_and_reports_success() {
        let bin = fake_binary("ok", "echo \"hello from claude\"");
        let run = ClaudeRun::start(&bin, "ignored");
        let events = collect_until_done(&run);
        assert_eq!(joined_text(&events).trim(), "hello from claude");
        assert_eq!(events.last(), Some(&ClaudeEvent::Finished { success: true }));
    }

    #[test]
    fn passes_the_prompt_as_a_single_dash_p_argument_without_shell_interpretation() {
        let bin = fake_binary("args", "echo \"$1|$2|$#\"");
        let run = ClaudeRun::start(&bin, "a b; $(touch /tmp/should_never_exist_mc)");
        let events = collect_until_done(&run);
        assert_eq!(joined_text(&events).trim(), "-p|a b; $(touch /tmp/should_never_exist_mc)|2");
        assert!(!std::path::Path::new("/tmp/should_never_exist_mc").exists());
    }

    #[test]
    fn a_failing_command_reports_stderr_as_the_failure() {
        let bin = fake_binary("fail", "echo \"not logged in\" >&2\nexit 1");
        let run = ClaudeRun::start(&bin, "x");
        let events = collect_until_done(&run);
        assert_eq!(events.last(), Some(&ClaudeEvent::Failed("not logged in".to_string())));
    }

    #[test]
    fn a_failing_command_without_stderr_is_finished_unsuccessfully() {
        let bin = fake_binary("silent_fail", "exit 3");
        let run = ClaudeRun::start(&bin, "x");
        let events = collect_until_done(&run);
        assert_eq!(events.last(), Some(&ClaudeEvent::Finished { success: false }));
    }

    #[test]
    fn a_missing_binary_fails_cleanly_instead_of_panicking() {
        let run = ClaudeRun::start("/nonexistent/definitely-not-claude", "x");
        let events = collect_until_done(&run);
        match events.last() {
            Some(ClaudeEvent::Failed(message)) => assert!(message.contains("could not start"), "{message}"),
            other => panic!("expected a Failed event, got {other:?}"),
        }
    }

    #[test]
    fn cancel_kills_a_long_running_process() {
        let bin = fake_binary("slow", "echo started\nsleep 30\necho never");
        let run = ClaudeRun::start(&bin, "x");
        let deadline = Instant::now() + Duration::from_secs(5);
        let mut seen = String::new();
        while Instant::now() < deadline && !seen.contains("started") {
            seen.push_str(&joined_text(&run.poll()));
            thread::sleep(Duration::from_millis(20));
        }
        assert!(seen.contains("started"));

        let cancelled_at = Instant::now();
        run.cancel();
        let events = collect_until_done(&run);
        assert!(cancelled_at.elapsed() < Duration::from_secs(5), "cancel should end the run promptly");
        assert!(!joined_text(&events).contains("never"));
    }

    #[test]
    fn multibyte_characters_split_across_reads_are_not_corrupted() {
        let bin = fake_binary("utf8", "printf 'caf\\303'\nsleep 0.2\nprintf '\\251 ok'");
        let run = ClaudeRun::start(&bin, "x");
        let events = collect_until_done(&run);
        assert_eq!(joined_text(&events), "café ok");
    }

    #[test]
    fn prompt_includes_the_block_and_the_exit_status() {
        let prompt = build_prompt("$ ls /nope\nls: cannot access '/nope'\n", Some(2));
        assert!(prompt.contains("$ ls /nope"));
        assert!(prompt.contains("exit code 2"));
        let ok = build_prompt("$ true\n", Some(0));
        assert!(ok.contains("exited successfully"));
        let unknown = build_prompt("$ x\n", None);
        assert!(unknown.contains("unknown"));
    }

    #[test]
    fn a_huge_block_is_truncated_to_its_tail() {
        let big = format!("{}END", "x".repeat(MAX_BLOCK_CHARS * 3));
        let prompt = build_prompt(&big, Some(1));
        assert!(prompt.contains("truncated"));
        assert!(prompt.contains("END"));
        assert!(prompt.chars().count() < MAX_BLOCK_CHARS + 1_000);
    }

    #[test]
    fn a_command_receives_stdin_runs_in_its_cwd_and_sees_its_env() {
        let dir = std::env::temp_dir().join(format!("monkeyshell_panel_spec_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let script = dir.join("run.sh");
        std::fs::write(&script, "#!/bin/sh\necho \"kind=$MC_KIND\"\necho \"cwd=$(pwd)\"\ncat\n").unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();

        let run = ClaudeRun::start_command(CommandSpec {
            program: "./run.sh".to_string(),
            stdin: Some("hello from the terminal".to_string()),
            cwd: Some(dir.clone()),
            env: vec![("MC_KIND".to_string(), "selection".to_string())],
            ..CommandSpec::default()
        });
        let text = joined_text(&collect_until_done(&run));

        assert!(text.contains("kind=selection"), "{text}");
        assert!(text.contains(&format!("cwd={}", dir.to_string_lossy())), "{text}");
        assert!(text.contains("hello from the terminal"), "{text}");
    }

    #[test]
    fn a_command_that_ignores_a_large_stdin_does_not_deadlock() {
        let binary = fake_binary("ignorestdin", "echo done");
        let run = ClaudeRun::start_command(CommandSpec {
            program: binary,
            stdin: Some("x".repeat(2_000_000)),
            ..CommandSpec::default()
        });
        let text = joined_text(&collect_until_done(&run));
        assert!(text.contains("done"), "{text}");
    }

    #[test]
    fn a_missing_command_is_reported_as_a_failure() {
        let run = ClaudeRun::start_command(CommandSpec {
            program: "/nonexistent/plugin-command".to_string(),
            ..CommandSpec::default()
        });
        let events = collect_until_done(&run);
        assert!(events.iter().any(|e| matches!(e, ClaudeEvent::Failed(m) if m.contains("could not start"))));
    }
}

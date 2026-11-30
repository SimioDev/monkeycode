use std::io::{self, Read, Write};
use std::os::unix::process::CommandExt;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::thread;

pub const MAX_BLOCK_CHARS: usize = 12_000;

#[derive(Debug, Clone, PartialEq)]
pub enum ClaudeEvent {
    Chunk(String),
    Model(String),
    Usage(ClaudeUsage),
    Finished { success: bool },
    Failed(String),
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct ClaudeUsage {
    pub model: Option<String>,
    pub input_tokens: Option<u64>,
    pub output_tokens: Option<u64>,
    pub cost_usd: Option<f64>,
    pub duration_ms: Option<u64>,
    pub context_window: Option<u64>,
    pub is_error: bool,
}

impl ClaudeUsage {
    pub fn context_percent(&self) -> Option<f64> {
        let used = self.input_tokens?;
        let window = self.context_window.filter(|w| *w > 0)?;
        Some(used as f64 * 100.0 / window as f64)
    }
}

pub fn format_cost(cost_usd: f64) -> String {
    if !cost_usd.is_finite() || cost_usd < 0.0 {
        return String::new();
    }
    if cost_usd > 0.0 && cost_usd < 0.01 {
        format!("${cost_usd:.4}")
    } else {
        format!("${cost_usd:.2}")
    }
}

pub fn format_tokens(count: u64) -> String {
    if count >= 1_000_000 {
        format!("{:.1}M", count as f64 / 1_000_000.0)
    } else if count >= 10_000 {
        format!("{}k", count / 1_000)
    } else if count >= 1_000 {
        format!("{:.1}k", count as f64 / 1_000.0)
    } else {
        count.to_string()
    }
}

pub fn format_elapsed_ms(ms: u64) -> String {
    if ms < 10_000 {
        format!("{:.1}s", ms as f64 / 1_000.0)
    } else if ms < 60_000 {
        format!("{}s", ms / 1_000)
    } else {
        format!("{}m{:02}s", ms / 60_000, (ms % 60_000) / 1_000)
    }
}

#[derive(Debug, Default)]
pub struct StreamParser {
    buffer: Vec<u8>,
    partial_seen: bool,
    text_emitted: bool,
    model_announced: bool,
}

impl StreamParser {
    pub fn new() -> StreamParser {
        StreamParser::default()
    }

    pub fn feed(&mut self, bytes: &[u8]) -> Vec<ClaudeEvent> {
        self.buffer.extend_from_slice(bytes);
        let mut events = Vec::new();
        while let Some(newline) = self.buffer.iter().position(|b| *b == b'\n') {
            let line: Vec<u8> = self.buffer.drain(..=newline).collect();
            self.handle_line(&String::from_utf8_lossy(&line), &mut events);
        }
        events
    }

    pub fn finish(&mut self) -> Vec<ClaudeEvent> {
        let rest = std::mem::take(&mut self.buffer);
        let mut events = Vec::new();
        if !rest.is_empty() {
            self.handle_line(&String::from_utf8_lossy(&rest), &mut events);
        }
        events
    }

    fn push_text(&mut self, text: String, events: &mut Vec<ClaudeEvent>) {
        if !text.is_empty() {
            self.text_emitted = true;
            events.push(ClaudeEvent::Chunk(text));
        }
    }

    fn announce_model(&mut self, model: Option<&str>, events: &mut Vec<ClaudeEvent>) {
        if self.model_announced {
            return;
        }
        if let Some(model) = model.filter(|m| !m.is_empty()) {
            self.model_announced = true;
            events.push(ClaudeEvent::Model(model.to_string()));
        }
    }

    fn handle_line(&mut self, raw: &str, events: &mut Vec<ClaudeEvent>) {
        let line = raw.trim_end_matches(['\n', '\r']);
        if line.trim().is_empty() {
            return;
        }
        let value = match serde_json::from_str::<serde_json::Value>(line) {
            Ok(value) if value.is_object() => value,
            _ => {
                self.push_text(format!("{line}\n"), events);
                return;
            }
        };
        match value.get("type").and_then(|t| t.as_str()) {
            Some("system") => {
                if value.get("subtype").and_then(|t| t.as_str()) == Some("init") {
                    self.announce_model(value.get("model").and_then(|m| m.as_str()), events);
                }
            }
            Some("stream_event") => {
                let Some(event) = value.get("event") else {
                    return;
                };
                match event.get("type").and_then(|t| t.as_str()) {
                    Some("message_start") => {
                        let model = event.pointer("/message/model").and_then(|m| m.as_str());
                        self.announce_model(model, events);
                    }
                    Some("content_block_delta")
                        if event.pointer("/delta/type").and_then(|t| t.as_str()) == Some("text_delta") =>
                    {
                        if let Some(text) = event.pointer("/delta/text").and_then(|t| t.as_str()) {
                            self.partial_seen = true;
                            self.push_text(text.to_string(), events);
                        }
                    }
                    _ => {}
                }
            }
            Some("assistant") => {
                if self.partial_seen {
                    self.partial_seen = false;
                    return;
                }
                let model = value.pointer("/message/model").and_then(|m| m.as_str());
                self.announce_model(model, events);
                if let Some(blocks) = value.pointer("/message/content").and_then(|c| c.as_array()) {
                    let text: String = blocks
                        .iter()
                        .filter(|b| b.get("type").and_then(|t| t.as_str()) == Some("text"))
                        .filter_map(|b| b.get("text").and_then(|t| t.as_str()))
                        .collect();
                    self.push_text(text, events);
                }
            }
            Some("result") => self.handle_result(&value, events),
            _ => {}
        }
    }

    fn handle_result(&mut self, value: &serde_json::Value, events: &mut Vec<ClaudeEvent>) {
        let is_error = value.get("is_error").and_then(|v| v.as_bool()).unwrap_or(false)
            || value.get("subtype").and_then(|v| v.as_str()).is_some_and(|s| s.starts_with("error"));
        let result_text = value.get("result").and_then(|r| r.as_str()).unwrap_or("").to_string();

        let best_model = value.get("modelUsage").and_then(|m| m.as_object()).and_then(|models| {
            models.iter().max_by(|a, b| {
                let cost = |v: &serde_json::Value| v.get("costUSD").and_then(|c| c.as_f64()).unwrap_or(0.0);
                cost(a.1).partial_cmp(&cost(b.1)).unwrap_or(std::cmp::Ordering::Equal)
            })
        });
        let number = |v: Option<&serde_json::Value>| v.and_then(|n| n.as_u64());
        let usage = value.get("usage");
        let field = |name: &str| number(usage.and_then(|u| u.get(name)));
        let input = match (field("input_tokens"), field("cache_creation_input_tokens"), field("cache_read_input_tokens")) {
            (None, None, None) => None,
            (a, b, c) => Some(a.unwrap_or(0) + b.unwrap_or(0) + c.unwrap_or(0)),
        };
        let info = ClaudeUsage {
            model: best_model.map(|(name, _)| name.clone()),
            input_tokens: input,
            output_tokens: field("output_tokens"),
            cost_usd: value.get("total_cost_usd").and_then(|c| c.as_f64()).filter(|c| c.is_finite()),
            duration_ms: number(value.get("duration_ms")),
            context_window: best_model.and_then(|(_, m)| number(m.get("contextWindow"))),
            is_error,
        };
        if !self.text_emitted && !is_error {
            self.push_text(result_text.clone(), events);
        }
        events.push(ClaudeEvent::Usage(info));
        if is_error {
            let message = if result_text.trim().is_empty() {
                "Claude reported an error.".to_string()
            } else {
                result_text.trim().to_string()
            };
            events.push(ClaudeEvent::Failed(message));
        }
    }
}

pub fn ask_args(prompt: &str, model: Option<&str>) -> Vec<String> {
    let mut args: Vec<String> = [
        "-p",
        prompt,
        "--output-format",
        "stream-json",
        "--verbose",
        "--include-partial-messages",
        "--tools",
        "",
        "--strict-mcp-config",
        "--no-session-persistence",
        "--disable-slash-commands",
        "--setting-sources",
        "",
    ]
    .iter()
    .map(|a| a.to_string())
    .collect();
    if let Some(model) = model.map(str::trim).filter(|m| !m.is_empty()) {
        args.push("--model".to_string());
        args.push(model.to_string());
    }
    args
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
    pub fn start(binary: &str, prompt: &str, model: Option<&str>) -> ClaudeRun {
        ClaudeRun::launch(
            CommandSpec {
                program: binary.to_string(),
                args: ask_args(prompt, model),
                ..CommandSpec::default()
            },
            true,
        )
    }

    pub fn start_command(spec: CommandSpec) -> ClaudeRun {
        ClaudeRun::launch(spec, false)
    }

    fn launch(spec: CommandSpec, stream_json: bool) -> ClaudeRun {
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
                let mut parser = StreamParser::new();
                loop {
                    match pipe.read(&mut buf) {
                        Ok(0) | Err(_) => break,
                        Ok(n) if stream_json => {
                            for event in parser.feed(&buf[..n]) {
                                let _ = tx.send(event);
                            }
                        }
                        Ok(n) => {
                            pending.extend_from_slice(&buf[..n]);
                            push_valid_utf8(&mut pending, &tx);
                        }
                    }
                }
                if stream_json {
                    for event in parser.finish() {
                        let _ = tx.send(event);
                    }
                } else if !pending.is_empty() {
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

    const STREAM_OK: &str = "echo '{\"type\":\"system\",\"subtype\":\"init\",\"model\":\"claude-sonnet-5-5\"}'\n\
echo '{\"type\":\"stream_event\",\"event\":{\"type\":\"content_block_delta\",\"delta\":{\"type\":\"text_delta\",\"text\":\"hello \"}}}'\n\
echo '{\"type\":\"stream_event\",\"event\":{\"type\":\"content_block_delta\",\"delta\":{\"type\":\"text_delta\",\"text\":\"from claude\"}}}'\n\
echo '{\"type\":\"result\",\"is_error\":false,\"result\":\"hello from claude\",\"duration_ms\":900,\"total_cost_usd\":0.0026,\"usage\":{\"input_tokens\":2,\"cache_creation_input_tokens\":571,\"cache_read_input_tokens\":2350,\"output_tokens\":11},\"modelUsage\":{\"claude-sonnet-5-5\":{\"costUSD\":0.0026,\"contextWindow\":1000000}}}'";

    #[test]
    fn streams_stream_json_and_reports_text_model_and_usage() {
        let bin = fake_binary("ok", STREAM_OK);
        let run = ClaudeRun::start(&bin, "ignored", None);
        let events = collect_until_done(&run);
        assert_eq!(joined_text(&events), "hello from claude");
        assert!(events.contains(&ClaudeEvent::Model("claude-sonnet-5-5".to_string())));
        let usage = events
            .iter()
            .find_map(|e| if let ClaudeEvent::Usage(u) = e { Some(u.clone()) } else { None })
            .expect("a usage event");
        assert_eq!(usage.input_tokens, Some(2923));
        assert_eq!(usage.output_tokens, Some(11));
        assert_eq!(usage.context_window, Some(1_000_000));
        assert_eq!(usage.duration_ms, Some(900));
        assert_eq!(usage.model.as_deref(), Some("claude-sonnet-5-5"));
        assert_eq!(events.last(), Some(&ClaudeEvent::Finished { success: true }));
    }

    #[test]
    fn passes_the_prompt_and_the_hardening_flags_without_shell_interpretation() {
        let bin = fake_binary("args", "for a in \"$@\"; do printf '%s\\n' \"$a\"; done");
        let run = ClaudeRun::start(&bin, "a b; $(touch /tmp/should_never_exist_mc)", Some("haiku"));
        let events = collect_until_done(&run);
        let text = joined_text(&events);
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines[0], "-p");
        assert_eq!(lines[1], "a b; $(touch /tmp/should_never_exist_mc)");
        assert!(lines.contains(&"stream-json"));
        assert_eq!(&lines[lines.len() - 2..], ["--model", "haiku"]);
        assert!(!std::path::Path::new("/tmp/should_never_exist_mc").exists());
    }

    #[test]
    fn ask_args_disable_tools_mcp_persistence_and_settings_and_skip_a_blank_model() {
        let args = ask_args("p", Some("  "));
        let pos = |flag: &str| args.iter().position(|a| a == flag).unwrap_or_else(|| panic!("{flag} missing"));
        assert_eq!(args[pos("--tools") + 1], "");
        assert_eq!(args[pos("--setting-sources") + 1], "");
        assert_eq!(args[pos("--output-format") + 1], "stream-json");
        for flag in ["--verbose", "--include-partial-messages", "--strict-mcp-config", "--no-session-persistence", "--disable-slash-commands"] {
            pos(flag);
        }
        assert!(!args.iter().any(|a| a == "--model"));
        assert!(ask_args("p", Some("opus")).ends_with(&["--model".to_string(), "opus".to_string()]));
        assert!(!ask_args("p", None).iter().any(|a| a == "--model"));
    }

    #[test]
    fn a_stream_with_an_error_result_fails_with_its_message() {
        let bin = fake_binary(
            "errresult",
            "echo '{\"type\":\"result\",\"is_error\":true,\"result\":\"Not logged in\"}'\nexit 1",
        );
        let run = ClaudeRun::start(&bin, "x", None);
        let events = collect_until_done(&run);
        assert!(events.iter().any(|e| matches!(e, ClaudeEvent::Usage(u) if u.is_error)));
        assert!(events.contains(&ClaudeEvent::Failed("Not logged in".to_string())));
    }

    #[test]
    fn a_failing_command_reports_stderr_as_the_failure() {
        let bin = fake_binary("fail", "echo \"not logged in\" >&2\nexit 1");
        let run = ClaudeRun::start(&bin, "x", None);
        let events = collect_until_done(&run);
        assert_eq!(events.last(), Some(&ClaudeEvent::Failed("not logged in".to_string())));
    }

    #[test]
    fn a_failing_command_without_stderr_is_finished_unsuccessfully() {
        let bin = fake_binary("silent_fail", "exit 3");
        let run = ClaudeRun::start(&bin, "x", None);
        let events = collect_until_done(&run);
        assert_eq!(events.last(), Some(&ClaudeEvent::Finished { success: false }));
    }

    #[test]
    fn a_missing_binary_fails_cleanly_instead_of_panicking() {
        let run = ClaudeRun::start("/nonexistent/definitely-not-claude", "x", None);
        let events = collect_until_done(&run);
        match events.last() {
            Some(ClaudeEvent::Failed(message)) => assert!(message.contains("could not start"), "{message}"),
            other => panic!("expected a Failed event, got {other:?}"),
        }
    }

    #[test]
    fn cancel_kills_a_long_running_process() {
        let bin = fake_binary("slow", "echo started\nsleep 30\necho never");
        let run = ClaudeRun::start(&bin, "x", None);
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
    fn multibyte_characters_split_across_reads_are_not_corrupted_in_plain_commands() {
        let bin = fake_binary("utf8", "printf 'caf\\303'\nsleep 0.2\nprintf '\\251 ok'");
        let run = ClaudeRun::start_command(CommandSpec { program: bin, ..CommandSpec::default() });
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

    fn delta(text: &str) -> String {
        serde_json::json!({"type":"stream_event","event":{"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":text}}}).to_string()
    }

    fn feed_all(parser: &mut StreamParser, text: &str) -> Vec<ClaudeEvent> {
        let mut events = parser.feed(text.as_bytes());
        events.extend(parser.finish());
        events
    }

    #[test]
    fn partial_text_deltas_become_chunks_and_the_final_assistant_message_is_not_duplicated() {
        let mut parser = StreamParser::new();
        let assistant = serde_json::json!({"type":"assistant","message":{"model":"m","content":[{"type":"text","text":"ab"}]}});
        let input = format!("{}\n{}\n{}\n", delta("a"), delta("b"), assistant);
        let events = feed_all(&mut parser, &input);
        assert_eq!(joined_text(&events), "ab");
        assert!(!events.iter().any(|e| matches!(e, ClaudeEvent::Model(_))));
    }

    #[test]
    fn without_partial_messages_the_assistant_message_supplies_the_text() {
        let mut parser = StreamParser::new();
        let assistant = serde_json::json!({"type":"assistant","message":{"model":"claude-x","content":[{"type":"thinking","thinking":"hmm"},{"type":"text","text":"answer"}]}});
        let events = feed_all(&mut parser, &format!("{assistant}\n"));
        assert_eq!(joined_text(&events), "answer");
        assert!(events.contains(&ClaudeEvent::Model("claude-x".to_string())));
    }

    #[test]
    fn the_result_event_reports_usage_with_the_priciest_model_and_its_window() {
        let mut parser = StreamParser::new();
        let result = serde_json::json!({
            "type":"result","subtype":"success","is_error":false,"result":"ok","duration_ms":1234,"total_cost_usd":0.5,
            "usage":{"input_tokens":10,"cache_creation_input_tokens":20,"cache_read_input_tokens":30,"output_tokens":7},
            "modelUsage":{"cheap":{"costUSD":0.01,"contextWindow":200000},"big":{"costUSD":0.49,"contextWindow":1000000}}
        });
        let events = feed_all(&mut parser, &format!("{result}\n"));
        let usage = events.iter().find_map(|e| if let ClaudeEvent::Usage(u) = e { Some(u.clone()) } else { None }).unwrap();
        assert_eq!(usage.model.as_deref(), Some("big"));
        assert_eq!(usage.input_tokens, Some(60));
        assert_eq!(usage.output_tokens, Some(7));
        assert_eq!(usage.cost_usd, Some(0.5));
        assert_eq!(usage.duration_ms, Some(1234));
        assert_eq!(usage.context_window, Some(1_000_000));
        assert!(!usage.is_error);
        assert_eq!(joined_text(&events), "ok");
        assert!(!events.iter().any(|e| matches!(e, ClaudeEvent::Failed(_))));
    }

    #[test]
    fn a_result_without_usage_fields_leaves_them_unknown_instead_of_zero() {
        let mut parser = StreamParser::new();
        let events = feed_all(&mut parser, "{\"type\":\"result\",\"result\":\"x\"}\n");
        let usage = events.iter().find_map(|e| if let ClaudeEvent::Usage(u) = e { Some(u.clone()) } else { None }).unwrap();
        assert_eq!(usage, ClaudeUsage::default());
        assert_eq!(usage.context_percent(), None);
    }

    #[test]
    fn an_error_result_emits_usage_then_failed() {
        let mut parser = StreamParser::new();
        let events = feed_all(&mut parser, "{\"type\":\"result\",\"subtype\":\"error_during_execution\",\"is_error\":true,\"result\":\"boom\"}\n");
        assert!(matches!(&events[0], ClaudeEvent::Usage(u) if u.is_error));
        assert_eq!(events[1], ClaudeEvent::Failed("boom".to_string()));
        let mut parser = StreamParser::new();
        let events = feed_all(&mut parser, "{\"type\":\"result\",\"is_error\":true}\n");
        assert_eq!(events.last(), Some(&ClaudeEvent::Failed("Claude reported an error.".to_string())));
    }

    #[test]
    fn garbage_lines_degrade_to_text_and_unknown_events_are_ignored() {
        let mut parser = StreamParser::new();
        let input = format!(
            "not json at all\n{{\"type\":\"mystery\",\"x\":1}}\n42\n[1,2]\n{{\"no_type\":true}}\n\n{{broken\n{}\n{{\"type\":\"stream_event\"}}\n{{\"type\":\"stream_event\",\"event\":{{\"type\":\"content_block_delta\",\"delta\":{{\"type\":\"input_json_delta\"}}}}}}\n",
            delta("fine")
        );
        let events = feed_all(&mut parser, &input);
        assert_eq!(joined_text(&events), "not json at all\n42\n[1,2]\n{broken\nfine");
    }

    #[test]
    fn a_line_cut_between_chunks_is_reassembled() {
        let mut parser = StreamParser::new();
        let line = format!("{}\n", delta("hello"));
        let (a, b) = line.as_bytes().split_at(17);
        assert!(parser.feed(a).is_empty());
        let events = parser.feed(b);
        assert_eq!(joined_text(&events), "hello");
    }

    #[test]
    fn unicode_split_inside_a_multibyte_character_survives() {
        let mut parser = StreamParser::new();
        let line = format!("{}\n", delta("caf\u{e9} \u{1f412} \u{4e2d}\u{6587}"));
        let bytes = line.as_bytes();
        let mut events = Vec::new();
        for chunk in bytes.chunks(1) {
            events.extend(parser.feed(chunk));
        }
        events.extend(parser.finish());
        assert_eq!(joined_text(&events), "caf\u{e9} \u{1f412} \u{4e2d}\u{6587}");
    }

    #[test]
    fn a_final_line_without_a_newline_is_flushed_on_finish() {
        let mut parser = StreamParser::new();
        assert!(parser.feed(delta("tail").as_bytes()).is_empty());
        assert_eq!(joined_text(&parser.finish()), "tail");
    }

    #[test]
    fn invalid_utf8_bytes_never_panic() {
        let mut parser = StreamParser::new();
        let events = parser.feed(&[0xff, 0xfe, b'\n']);
        assert!(joined_text(&events).contains('\u{fffd}'));
    }

    #[test]
    fn formatting_helpers_are_readable() {
        assert_eq!(format_cost(0.0263), "$0.03");
        assert_eq!(format_cost(0.0026), "$0.0026");
        assert_eq!(format_cost(0.0), "$0.00");
        assert_eq!(format_cost(f64::NAN), "");
        assert_eq!(format_tokens(950), "950");
        assert_eq!(format_tokens(2923), "2.9k");
        assert_eq!(format_tokens(46_000), "46k");
        assert_eq!(format_tokens(1_500_000), "1.5M");
        assert_eq!(format_elapsed_ms(900), "0.9s");
        assert_eq!(format_elapsed_ms(12_000), "12s");
        assert_eq!(format_elapsed_ms(125_000), "2m05s");
        let usage = ClaudeUsage { input_tokens: Some(50_000), context_window: Some(200_000), ..ClaudeUsage::default() };
        assert_eq!(usage.context_percent(), Some(25.0));
        let zero = ClaudeUsage { input_tokens: Some(5), context_window: Some(0), ..ClaudeUsage::default() };
        assert_eq!(zero.context_percent(), None);
    }
}

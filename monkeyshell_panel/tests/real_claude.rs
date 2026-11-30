use std::time::{Duration, Instant};

use monkeyshell_panel::{ClaudeEvent, ClaudeRun};

#[test]
#[ignore = "calls the real claude CLI and costs a few cents"]
fn the_real_claude_cli_answers_through_the_hardened_streaming_path() {
    let run = ClaudeRun::start("claude", "Reply with exactly the single word: pong", None);
    let deadline = Instant::now() + Duration::from_secs(90);
    let mut text = String::new();
    let mut usage = None;
    let mut model = None;
    let mut finished = false;
    let mut failure = None;
    while Instant::now() < deadline && !finished && failure.is_none() {
        for event in run.poll() {
            match event {
                ClaudeEvent::Chunk(chunk) => text.push_str(&chunk),
                ClaudeEvent::Model(name) => model = Some(name),
                ClaudeEvent::Usage(found) => usage = Some(found),
                ClaudeEvent::Finished { success } => finished = success,
                ClaudeEvent::Failed(message) => failure = Some(message),
            }
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    assert!(failure.is_none(), "{failure:?}");
    assert!(finished, "the run never finished; text so far: {text:?}");
    assert!(text.to_lowercase().contains("pong"), "{text:?}");
    assert!(model.is_some(), "no model reported");
    let usage = usage.expect("no usage reported");
    println!("model={model:?} usage={usage:?} text={text:?}");
}

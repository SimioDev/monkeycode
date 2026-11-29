use std::time::{Duration, Instant};

fn wait_until(mut condition: impl FnMut() -> bool) -> bool {
    let deadline = Instant::now() + Duration::from_secs(8);
    while Instant::now() < deadline {
        if condition() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    false
}

#[test]
fn an_idle_shell_has_no_foreground_job_but_a_running_command_does() {
    let mut pty = monkeyshell_pty::Pty::spawn(24, 80).unwrap();
    let mut buf = [0u8; 4096];

    assert!(
        wait_until(|| {
            let _ = pty.read(&mut buf);
            !pty.has_foreground_job()
        }),
        "an idle shell should not report a foreground job"
    );

    pty.write(b"sleep 30\n").unwrap();
    assert!(
        wait_until(|| {
            let _ = pty.read(&mut buf);
            pty.has_foreground_job()
        }),
        "a running `sleep` should count as a foreground job"
    );

    pty.write(b"\x03").unwrap();
    assert!(
        wait_until(|| {
            let _ = pty.read(&mut buf);
            !pty.has_foreground_job()
        }),
        "after Ctrl+C the shell is back to idle"
    );
}

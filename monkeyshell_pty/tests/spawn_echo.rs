#[test]
fn spawn_shell_and_run_command() {
    let mut pty = monkeyshell_pty::Pty::spawn(24, 80).unwrap();
    pty.write(b"echo monkeyshell-ok-$((1+1))\n").unwrap();
    let mut out = Vec::new();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(8);
    let mut buf = [0u8; 4096];
    while std::time::Instant::now() < deadline
        && !String::from_utf8_lossy(&out).contains("monkeyshell-ok-2")
    {
        if let Ok(n) = pty.read(&mut buf) {
            out.extend_from_slice(&buf[..n]);
        }
    }
    assert!(String::from_utf8_lossy(&out).contains("monkeyshell-ok-2"));
}

#[test]
fn try_wait_after_exit_does_not_panic() {
    let mut pty = monkeyshell_pty::Pty::spawn(24, 80).unwrap();
    pty.write(b"exit\n").unwrap();
    std::thread::sleep(std::time::Duration::from_millis(500));
    let _ = pty.try_wait();
}

fn read_until(pty: &mut monkeycode_pty::Pty, marker: &str, timeout: std::time::Duration) -> String {
    let deadline = std::time::Instant::now() + timeout;
    let mut out = Vec::new();
    let mut buf = [0u8; 4096];
    while std::time::Instant::now() < deadline
        && !String::from_utf8_lossy(&out).contains(marker)
    {
        if let Ok(n) = pty.read(&mut buf) {
            out.extend_from_slice(&buf[..n]);
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[test]
fn spawn_in_dir_starts_the_shell_in_the_given_directory() {
    let dir = std::env::temp_dir();
    let canonical = std::fs::canonicalize(&dir).unwrap_or_else(|_| dir.clone());
    let marker = format!("monkeycode-cwd-marker-{}", canonical.display());
    let mut pty = monkeycode_pty::Pty::spawn_in_dir(24, 80, Some(dir.as_path())).unwrap();
    pty.write(b"echo monkeycode-cwd-marker-$(pwd)\n").unwrap();
    let out = read_until(&mut pty, &marker, std::time::Duration::from_secs(8));
    assert!(
        out.contains(&marker),
        "expected shell cwd to be {canonical:?}, got output: {out}"
    );
}

#[test]
fn spawn_in_dir_with_none_behaves_like_plain_spawn() {
    let mut pty = monkeycode_pty::Pty::spawn_in_dir(24, 80, None).unwrap();
    pty.write(b"echo monkeycode-none-cwd-ok-$((1+1))\n").unwrap();
    let out = read_until(&mut pty, "monkeycode-none-cwd-ok-2", std::time::Duration::from_secs(8));
    assert!(out.contains("monkeycode-none-cwd-ok-2"));
}

#[test]
fn spawn_in_dir_with_a_missing_directory_falls_back_without_crashing() {
    let bogus = std::path::PathBuf::from("/this/path/does/not/exist/monkeycode-test");
    let mut pty = monkeycode_pty::Pty::spawn_in_dir(24, 80, Some(bogus.as_path())).unwrap();
    pty.write(b"echo monkeycode-fallback-ok-$((1+1))\n").unwrap();
    let out = read_until(&mut pty, "monkeycode-fallback-ok-2", std::time::Duration::from_secs(8));
    assert!(out.contains("monkeycode-fallback-ok-2"));
}

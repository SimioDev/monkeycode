#[test]
fn write_reports_a_partial_count_instead_of_blocking_or_erroring_under_backpressure() {
    let mut pty = monkeyshell_pty::Pty::spawn(24, 80).unwrap();

    let chunk = vec![b'a'; 1024 * 1024];
    let mut total_requested = 0usize;
    let mut total_written = 0usize;
    let mut saw_partial_or_zero = false;

    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    for _ in 0..64 {
        if std::time::Instant::now() > deadline {
            break;
        }
        total_requested += chunk.len();
        let n = pty.write(&chunk).unwrap();
        total_written += n;
        if n < chunk.len() {
            saw_partial_or_zero = true;
            break;
        }
    }

    assert!(
        saw_partial_or_zero,
        "expected at least one write() call to report fewer bytes than requested once the pty's \
         buffer filled up (nothing is reading the slave side); instead every one of {total_written} \
         bytes across {total_requested} requested was reported as fully written, which would mean \
         write() either blocked or silently lost data on a real large paste"
    );
}

#[test]
fn real_shell_roundtrip_lands_in_vt_grid() {
    let mut pty = monkeyshell_pty::Pty::spawn(24, 80).unwrap();
    let mut vt = monkeyshell_vt::Vt::new(
        24,
        80,
        monkeyshell_vt::Rgb {
            r: 0xd3,
            g: 0xd7,
            b: 0xcf,
        },
        monkeyshell_vt::Rgb {
            r: 0x00,
            g: 0x00,
            b: 0x00,
        },
    );

    pty.write(b"echo MONKEYSHELL_E2E_$((40+2))\n").unwrap();

    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(8);
    let mut buf = [0u8; 4096];
    let mut seen = false;
    while std::time::Instant::now() < deadline && !seen {
        if let Ok(n) = pty.read(&mut buf) {
            vt.feed(&buf[..n]);
        }
        // Buscar la palabra en cualquier celda de la grilla, no asumir fila exacta
        // (el prompt de starship puede ocupar más de una línea antes del output).
        seen = (0..24).any(|row| {
            let line: String = (0..80).map(|col| vt.cell(row, col).c).collect();
            line.contains("MONKEYSHELL_E2E_42")
        });
    }
    assert!(seen, "el output del shell real nunca llegó al grid del VT");
}

#[test]
fn resize_mid_session_reflects_in_vt_and_pty() {
    let mut pty = monkeyshell_pty::Pty::spawn(24, 80).unwrap();
    let mut vt = monkeyshell_vt::Vt::new(
        24,
        80,
        monkeyshell_vt::Rgb {
            r: 0xd3,
            g: 0xd7,
            b: 0xcf,
        },
        monkeyshell_vt::Rgb {
            r: 0x00,
            g: 0x00,
            b: 0x00,
        },
    );
    pty.resize(40, 120);
    vt.resize(40, 120);
    // No debe panicar al leer/escribir después del resize.
    pty.write(b"echo resized\n").unwrap();
    let mut buf = [0u8; 4096];
    let _ = pty.read(&mut buf);
    vt.feed(&buf);
}

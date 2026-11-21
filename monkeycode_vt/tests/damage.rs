fn tango_default_fg() -> monkeycode_vt::Rgb {
    monkeycode_vt::Rgb {
        r: 0xd3,
        g: 0xd7,
        b: 0xcf,
    }
}

fn tango_default_bg() -> monkeycode_vt::Rgb {
    monkeycode_vt::Rgb {
        r: 0x00,
        g: 0x00,
        b: 0x00,
    }
}

#[test]
fn damaged_lines_reports_only_the_single_row_that_changed() {
    let mut vt = monkeycode_vt::Vt::new(3, 10, tango_default_fg(), tango_default_bg());
    vt.feed(b"row0\r\nrow1\r\nrow2");
    // Consume the initial full damage so the engine's cursor tracking is
    // primed, then clear state before the edit under test.
    let _ = vt.damaged_lines();
    vt.reset_damage();

    // Move onto row 2 (where the cursor already was) and overwrite part of
    // it; rows 0 and 1 are untouched.
    vt.feed(b"\x1b[3;1HXYZ");

    match vt.damaged_lines() {
        monkeycode_vt::Damage::Full => panic!("expected partial damage for a single-row edit"),
        monkeycode_vt::Damage::Partial(lines) => {
            let damaged_rows: Vec<u16> = lines.iter().map(|(line, _, _)| *line).collect();
            assert_eq!(damaged_rows, vec![2]);

            let (line, left, right) = lines[0];
            assert_eq!(line, 2);
            assert_eq!(left, 0);
            assert!(right >= 2);
        }
    }
}

#[test]
fn reset_damage_clears_state_so_next_read_sees_only_the_cursor_line() {
    // The engine always re-damages the cursor's own row on every read (so a
    // blinking/moving cursor keeps getting redrawn); `reset_damage` clears
    // everything else, so a read with no feed in between reports only that
    // one row, not the whole grid.
    let mut vt = monkeycode_vt::Vt::new(2, 10, tango_default_fg(), tango_default_bg());
    vt.feed(b"hello");
    let _ = vt.damaged_lines();
    vt.reset_damage();

    match vt.damaged_lines() {
        monkeycode_vt::Damage::Full => panic!("expected partial damage, not full"),
        monkeycode_vt::Damage::Partial(lines) => {
            assert_eq!(lines, vec![(0, 5, 5)]);
        }
    }
}

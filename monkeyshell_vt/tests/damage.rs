fn tango_default_fg() -> monkeyshell_vt::Rgb {
    monkeyshell_vt::Rgb {
        r: 0xd3,
        g: 0xd7,
        b: 0xcf,
    }
}

fn tango_default_bg() -> monkeyshell_vt::Rgb {
    monkeyshell_vt::Rgb {
        r: 0x00,
        g: 0x00,
        b: 0x00,
    }
}

#[test]
fn damaged_lines_reports_only_the_single_row_that_changed() {
    let mut vt = monkeyshell_vt::Vt::new(3, 10, tango_default_fg(), tango_default_bg());
    vt.feed(b"row0\r\nrow1\r\nrow2");
    let _ = vt.damaged_lines();
    vt.reset_damage();

    vt.feed(b"\x1b[3;1HXYZ");

    match vt.damaged_lines() {
        monkeyshell_vt::Damage::Full => panic!("expected partial damage for a single-row edit"),
        monkeyshell_vt::Damage::Partial(lines) => {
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
    let mut vt = monkeyshell_vt::Vt::new(2, 10, tango_default_fg(), tango_default_bg());
    vt.feed(b"hello");
    let _ = vt.damaged_lines();
    vt.reset_damage();

    match vt.damaged_lines() {
        monkeyshell_vt::Damage::Full => panic!("expected partial damage, not full"),
        monkeyshell_vt::Damage::Partial(lines) => {
            assert_eq!(lines, vec![(0, 5, 5)]);
        }
    }
}

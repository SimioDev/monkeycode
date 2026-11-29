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
fn cursor_is_visible_by_default_and_tracks_dectcem() {
    let mut vt = monkeyshell_vt::Vt::new(5, 10, tango_default_fg(), tango_default_bg());
    assert!(vt.cursor_visible());

    vt.feed(b"\x1b[?25l");
    assert!(!vt.cursor_visible());

    vt.feed(b"\x1b[?25h");
    assert!(vt.cursor_visible());
}

#[test]
fn cursor_shape_defaults_to_block() {
    let vt = monkeyshell_vt::Vt::new(5, 10, tango_default_fg(), tango_default_bg());
    assert_eq!(vt.cursor_shape(), monkeyshell_vt::CursorShape::Block);
}

#[test]
fn decscusr_switches_cursor_shape_to_block_underline_and_beam() {
    let mut vt = monkeyshell_vt::Vt::new(5, 10, tango_default_fg(), tango_default_bg());

    vt.feed(b"\x1b[3 q");
    assert_eq!(vt.cursor_shape(), monkeyshell_vt::CursorShape::Underline);

    vt.feed(b"\x1b[4 q");
    assert_eq!(vt.cursor_shape(), monkeyshell_vt::CursorShape::Underline);

    vt.feed(b"\x1b[5 q");
    assert_eq!(vt.cursor_shape(), monkeyshell_vt::CursorShape::Beam);

    vt.feed(b"\x1b[6 q");
    assert_eq!(vt.cursor_shape(), monkeyshell_vt::CursorShape::Beam);

    vt.feed(b"\x1b[1 q");
    assert_eq!(vt.cursor_shape(), monkeyshell_vt::CursorShape::Block);

    vt.feed(b"\x1b[2 q");
    assert_eq!(vt.cursor_shape(), monkeyshell_vt::CursorShape::Block);
}

#[test]
fn decscusr_zero_resets_cursor_shape_to_the_default() {
    let mut vt = monkeyshell_vt::Vt::new(5, 10, tango_default_fg(), tango_default_bg());

    vt.feed(b"\x1b[5 q");
    assert_eq!(vt.cursor_shape(), monkeyshell_vt::CursorShape::Beam);

    vt.feed(b"\x1b[0 q");
    assert_eq!(vt.cursor_shape(), monkeyshell_vt::CursorShape::Block);
}

#[test]
fn alt_screen_is_inactive_by_default_and_tracks_the_1049_toggle() {
    let mut vt = monkeyshell_vt::Vt::new(5, 10, tango_default_fg(), tango_default_bg());
    assert!(!vt.alt_screen_active());

    vt.feed(b"\x1b[?1049h");
    assert!(vt.alt_screen_active());

    vt.feed(b"\x1b[?1049l");
    assert!(!vt.alt_screen_active());
}

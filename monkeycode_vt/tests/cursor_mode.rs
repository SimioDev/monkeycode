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
fn cursor_is_visible_by_default_and_tracks_dectcem() {
    let mut vt = monkeycode_vt::Vt::new(5, 10, tango_default_fg(), tango_default_bg());
    assert!(vt.cursor_visible());

    vt.feed(b"\x1b[?25l");
    assert!(!vt.cursor_visible());

    vt.feed(b"\x1b[?25h");
    assert!(vt.cursor_visible());
}

#[test]
fn alt_screen_is_inactive_by_default_and_tracks_the_1049_toggle() {
    let mut vt = monkeycode_vt::Vt::new(5, 10, tango_default_fg(), tango_default_bg());
    assert!(!vt.alt_screen_active());

    vt.feed(b"\x1b[?1049h");
    assert!(vt.alt_screen_active());

    vt.feed(b"\x1b[?1049l");
    assert!(!vt.alt_screen_active());
}

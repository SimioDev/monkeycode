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
fn bell_rung_is_false_before_any_bel_byte_is_fed() {
    let mut vt = monkeyshell_vt::Vt::new(2, 10, tango_default_fg(), tango_default_bg());
    vt.feed(b"hello");
    assert!(!vt.bell_rung());
}

#[test]
fn bell_rung_turns_true_after_a_bel_byte_and_resets_on_read() {
    let mut vt = monkeyshell_vt::Vt::new(2, 10, tango_default_fg(), tango_default_bg());
    vt.feed(b"\x07");
    assert!(vt.bell_rung());
    assert!(!vt.bell_rung());
}

#[test]
fn bell_rung_turns_true_for_a_bel_byte_mixed_into_other_output() {
    let mut vt = monkeyshell_vt::Vt::new(2, 10, tango_default_fg(), tango_default_bg());
    vt.feed(b"before\x07after");
    assert!(vt.bell_rung());
}

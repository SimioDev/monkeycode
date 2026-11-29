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
fn title_is_none_before_any_osc_title_sequence() {
    let vt = monkeyshell_vt::Vt::new(5, 10, tango_default_fg(), tango_default_bg());
    assert_eq!(vt.title(), None);
}

#[test]
fn osc_0_sets_the_window_title() {
    let mut vt = monkeyshell_vt::Vt::new(5, 10, tango_default_fg(), tango_default_bg());
    vt.feed(b"\x1b]0;hello world\x07");
    assert_eq!(vt.title(), Some("hello world"));
}

#[test]
fn osc_2_sets_the_window_title() {
    let mut vt = monkeyshell_vt::Vt::new(5, 10, tango_default_fg(), tango_default_bg());
    vt.feed(b"\x1b]2;zsh: ~/monkeyshell\x07");
    assert_eq!(vt.title(), Some("zsh: ~/monkeyshell"));
}

#[test]
fn osc_title_terminated_with_st_also_works() {
    let mut vt = monkeyshell_vt::Vt::new(5, 10, tango_default_fg(), tango_default_bg());
    vt.feed(b"\x1b]0;st terminated\x1b\\");
    assert_eq!(vt.title(), Some("st terminated"));
}

#[test]
fn a_later_osc_title_replaces_the_earlier_one() {
    let mut vt = monkeyshell_vt::Vt::new(5, 10, tango_default_fg(), tango_default_bg());
    vt.feed(b"\x1b]0;first\x07");
    assert_eq!(vt.title(), Some("first"));

    vt.feed(b"\x1b]0;second\x07");
    assert_eq!(vt.title(), Some("second"));
}

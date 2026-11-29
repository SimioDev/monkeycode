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

fn row_text(vt: &monkeyshell_vt::Vt, row: u16, cols: u16) -> String {
    (0..cols).map(|c| vt.cell(row, c).c).collect()
}

fn feed_numbered_lines(vt: &mut monkeyshell_vt::Vt, range: std::ops::Range<u32>) {
    for i in range {
        vt.feed(format!("line{i}\r\n").as_bytes());
    }
}

#[test]
fn select_all_selects_everything_currently_on_screen() {
    let mut vt = monkeyshell_vt::Vt::new(2, 20, tango_default_fg(), tango_default_bg());
    vt.feed(b"hello\r\nworld");

    vt.select_all();

    assert!(vt.has_selection());
    let text = vt.selected_text().expect("select_all should produce text");
    assert!(text.contains("hello"));
    assert!(text.contains("world"));
}

#[test]
fn select_all_reaches_into_scrollback_history_too() {
    let mut vt = monkeyshell_vt::Vt::new(2, 20, tango_default_fg(), tango_default_bg());
    feed_numbered_lines(&mut vt, 0..8);
    assert!(!vt.is_scrolled_back());

    vt.select_all();

    let text = vt.selected_text().expect("select_all should produce text");
    assert!(text.contains("line0"));
    assert!(text.contains("line7"));
}

#[test]
fn select_all_never_panics_on_an_empty_grid() {
    let mut vt = monkeyshell_vt::Vt::new(0, 0, tango_default_fg(), tango_default_bg());
    vt.select_all();
    let _ = vt.selected_text();
}

#[test]
fn clear_scrollback_drops_history_but_keeps_the_visible_screen() {
    let mut vt = monkeyshell_vt::Vt::new(2, 20, tango_default_fg(), tango_default_bg());
    feed_numbered_lines(&mut vt, 0..8);

    let visible_before: Vec<String> = (0..2).map(|row| row_text(&vt, row, 20)).collect();

    vt.clear_scrollback();

    let visible_after: Vec<String> = (0..2).map(|row| row_text(&vt, row, 20)).collect();
    assert_eq!(visible_before, visible_after);

    vt.scroll(monkeyshell_vt::Scroll::Top);
    assert!(!vt.is_scrolled_back());
}

#[test]
fn clear_scrollback_on_a_fresh_terminal_with_no_history_does_not_panic() {
    let mut vt = monkeyshell_vt::Vt::new(2, 20, tango_default_fg(), tango_default_bg());
    vt.feed(b"hello");

    vt.clear_scrollback();

    assert!(!vt.is_scrolled_back());
    assert_eq!(row_text(&vt, 0, 5), "hello");
}

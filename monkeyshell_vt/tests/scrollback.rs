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

fn viewport_contains(vt: &monkeyshell_vt::Vt, rows: u16, cols: u16, needle: &str) -> bool {
    (0..rows).any(|row| row_text(vt, row, cols).contains(needle))
}

fn feed_numbered_lines(vt: &mut monkeyshell_vt::Vt, range: std::ops::Range<u32>) {
    for i in range {
        vt.feed(format!("line{i}\r\n").as_bytes());
    }
}

#[test]
fn scroll_up_reveals_old_content_via_cell() {
    let mut vt = monkeyshell_vt::Vt::new(2, 20, tango_default_fg(), tango_default_bg());
    feed_numbered_lines(&mut vt, 0..8);

    assert!(!vt.is_scrolled_back());
    assert!(!viewport_contains(&vt, 2, 20, "line0"));

    vt.scroll(monkeyshell_vt::Scroll::Top);

    assert!(vt.is_scrolled_back());
    assert!(viewport_contains(&vt, 2, 20, "line0"));
}

#[test]
fn scroll_to_bottom_restores_current_state() {
    let mut vt = monkeyshell_vt::Vt::new(2, 20, tango_default_fg(), tango_default_bg());
    feed_numbered_lines(&mut vt, 0..8);

    let before: Vec<String> = (0..2).map(|row| row_text(&vt, row, 20)).collect();

    vt.scroll(monkeyshell_vt::Scroll::Top);
    assert!(vt.is_scrolled_back());

    vt.scroll(monkeyshell_vt::Scroll::Bottom);
    assert!(!vt.is_scrolled_back());

    let after: Vec<String> = (0..2).map(|row| row_text(&vt, row, 20)).collect();
    assert_eq!(before, after);
}

#[test]
fn scroll_clamps_at_history_size_without_panicking() {
    let mut vt = monkeyshell_vt::Vt::new(2, 20, tango_default_fg(), tango_default_bg());
    feed_numbered_lines(&mut vt, 0..8);

    vt.scroll(monkeyshell_vt::Scroll::Delta(i32::MAX));
    assert!(vt.is_scrolled_back());
    let clamped_at_max: Vec<String> = (0..2).map(|row| row_text(&vt, row, 20)).collect();

    vt.scroll(monkeyshell_vt::Scroll::Top);
    let top: Vec<String> = (0..2).map(|row| row_text(&vt, row, 20)).collect();
    assert_eq!(clamped_at_max, top);

    vt.scroll(monkeyshell_vt::Scroll::Delta(i32::MIN));
    assert!(!vt.is_scrolled_back());

    vt.scroll(monkeyshell_vt::Scroll::PageUp);
    vt.scroll(monkeyshell_vt::Scroll::PageUp);
    vt.scroll(monkeyshell_vt::Scroll::PageUp);
    vt.scroll(monkeyshell_vt::Scroll::PageUp);
    vt.scroll(monkeyshell_vt::Scroll::PageUp);
    let after_many_page_ups: Vec<String> = (0..2).map(|row| row_text(&vt, row, 20)).collect();
    assert_eq!(top, after_many_page_ups);
}

#[test]
fn scroll_delta_max_from_nonzero_offset_clamps_without_overflow() {
    let mut vt = monkeyshell_vt::Vt::new(2, 20, tango_default_fg(), tango_default_bg());
    feed_numbered_lines(&mut vt, 0..8);

    vt.scroll(monkeyshell_vt::Scroll::PageUp);
    assert!(vt.is_scrolled_back());

    vt.scroll(monkeyshell_vt::Scroll::Delta(i32::MAX));
    assert!(vt.is_scrolled_back());

    let after_delta_max: Vec<String> = (0..2).map(|row| row_text(&vt, row, 20)).collect();
    vt.scroll(monkeyshell_vt::Scroll::Top);
    let top: Vec<String> = (0..2).map(|row| row_text(&vt, row, 20)).collect();
    assert_eq!(after_delta_max, top);
}

#[test]
fn scroll_delta_min_from_nonzero_offset_clamps_without_overflow() {
    let mut vt = monkeyshell_vt::Vt::new(2, 20, tango_default_fg(), tango_default_bg());
    feed_numbered_lines(&mut vt, 0..8);

    vt.scroll(monkeyshell_vt::Scroll::PageUp);
    assert!(vt.is_scrolled_back());

    vt.scroll(monkeyshell_vt::Scroll::Delta(i32::MIN));
    assert!(!vt.is_scrolled_back());
    assert!(viewport_contains(&vt, 2, 20, "line7"));
}

#[test]
fn scrolled_back_state_survives_feed_until_reset() {
    let mut vt = monkeyshell_vt::Vt::new(2, 20, tango_default_fg(), tango_default_bg());
    feed_numbered_lines(&mut vt, 0..8);

    vt.scroll(monkeyshell_vt::Scroll::Top);
    assert!(vt.is_scrolled_back());
    assert!(viewport_contains(&vt, 2, 20, "line0"));

    feed_numbered_lines(&mut vt, 8..12);

    assert!(vt.is_scrolled_back());
    assert!(viewport_contains(&vt, 2, 20, "line0"));
    assert!(!viewport_contains(&vt, 2, 20, "line11"));

    vt.scroll(monkeyshell_vt::Scroll::Bottom);

    assert!(!vt.is_scrolled_back());
    assert!(viewport_contains(&vt, 2, 20, "line11"));
}

#[test]
fn cursor_scrolls_off_screen_into_history_and_back() {
    let mut vt = monkeyshell_vt::Vt::new(2, 20, tango_default_fg(), tango_default_bg());
    feed_numbered_lines(&mut vt, 0..8);
    let bottom_position = vt.cursor_position();
    assert!(bottom_position.is_some());

    vt.scroll(monkeyshell_vt::Scroll::Top);
    assert!(vt.is_scrolled_back());
    assert_eq!(vt.cursor_position(), None);

    vt.scroll(monkeyshell_vt::Scroll::Bottom);
    assert!(!vt.is_scrolled_back());
    assert_eq!(vt.cursor_position(), bottom_position);
}

#[test]
fn cell_out_of_range_still_returns_default_while_scrolled_back() {
    let mut vt = monkeyshell_vt::Vt::new(2, 2, tango_default_fg(), tango_default_bg());
    feed_numbered_lines(&mut vt, 0..8);

    vt.scroll(monkeyshell_vt::Scroll::Top);

    let cell = vt.cell(100, 100);
    assert_eq!(cell, monkeyshell_vt::Cell::default());
}

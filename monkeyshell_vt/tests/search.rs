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

fn feed_numbered_lines(vt: &mut monkeyshell_vt::Vt, range: std::ops::Range<u32>) {
    for i in range {
        vt.feed(format!("line{i}\r\n").as_bytes());
    }
}

#[test]
fn an_empty_pattern_clears_matches_without_panicking() {
    let mut vt = monkeyshell_vt::Vt::new(3, 20, tango_default_fg(), tango_default_bg());
    vt.feed(b"hello world");

    assert_eq!(vt.set_search_query(""), None);
    assert_eq!(vt.search_match_count(), 0);
}

#[test]
fn no_matches_leaves_count_at_zero_and_no_active_index() {
    let mut vt = monkeyshell_vt::Vt::new(3, 20, tango_default_fg(), tango_default_bg());
    vt.feed(b"hello world");

    assert_eq!(vt.set_search_query("needle"), None);
    assert_eq!(vt.search_match_count(), 0);
    assert_eq!(vt.search_active_index(), None);
}

#[test]
fn a_single_match_becomes_the_active_match() {
    let mut vt = monkeyshell_vt::Vt::new(3, 20, tango_default_fg(), tango_default_bg());
    vt.feed(b"hello world");

    let found = vt.set_search_query("world").expect("should find a match");
    assert_eq!(vt.search_match_count(), 1);
    assert_eq!(vt.search_active_index(), Some(0));
    assert_eq!(found.start_col, 6);
    assert_eq!(found.end_col, 11);
}

#[test]
fn matching_is_case_insensitive() {
    let mut vt = monkeyshell_vt::Vt::new(1, 20, tango_default_fg(), tango_default_bg());
    vt.feed(b"Hello WORLD");

    vt.set_search_query("world");
    assert_eq!(vt.search_match_count(), 1);
}

#[test]
fn several_matches_are_found_across_rows() {
    let mut vt = monkeyshell_vt::Vt::new(3, 20, tango_default_fg(), tango_default_bg());
    vt.feed(b"foo\r\nbar\r\nfoo");

    vt.set_search_query("foo");
    assert_eq!(vt.search_match_count(), 2);
}

#[test]
fn a_pattern_that_spans_scrollback_and_the_visible_screen_finds_every_occurrence() {
    let mut vt = monkeyshell_vt::Vt::new(2, 20, tango_default_fg(), tango_default_bg());
    vt.feed(b"needle in history\r\n");
    feed_numbered_lines(&mut vt, 0..20);
    vt.feed(b"needle on screen");

    vt.set_search_query("needle");
    assert_eq!(vt.search_match_count(), 2);
    assert!(vt.active_search_match().is_some());
}

#[test]
fn search_next_and_prev_wrap_around() {
    let mut vt = monkeyshell_vt::Vt::new(5, 20, tango_default_fg(), tango_default_bg());
    vt.feed(b"foo\r\nbar\r\nfoo\r\nbar\r\nfoo");

    vt.set_search_query("foo");
    assert_eq!(vt.search_match_count(), 3);
    assert_eq!(vt.search_active_index(), Some(0));

    vt.search_next_match();
    assert_eq!(vt.search_active_index(), Some(1));
    vt.search_next_match();
    assert_eq!(vt.search_active_index(), Some(2));
    vt.search_next_match();
    assert_eq!(vt.search_active_index(), Some(0), "next from the last match should wrap to the first");

    vt.search_prev_match();
    assert_eq!(vt.search_active_index(), Some(2), "prev from the first match should wrap to the last");
}

#[test]
fn navigating_with_no_matches_never_panics() {
    let mut vt = monkeyshell_vt::Vt::new(3, 20, tango_default_fg(), tango_default_bg());
    vt.feed(b"hello world");

    vt.set_search_query("needle");
    assert_eq!(vt.search_next_match(), None);
    assert_eq!(vt.search_prev_match(), None);
}

#[test]
fn clear_search_removes_all_matches_and_the_active_index() {
    let mut vt = monkeyshell_vt::Vt::new(3, 20, tango_default_fg(), tango_default_bg());
    vt.feed(b"hello world");

    vt.set_search_query("world");
    assert_eq!(vt.search_match_count(), 1);

    vt.clear_search();
    assert_eq!(vt.search_match_count(), 0);
    assert_eq!(vt.search_active_index(), None);
    assert!(!vt.cell(0, 6).search_match);
}

#[test]
fn matched_cells_are_flagged_as_search_match_and_the_active_one_is_distinguished() {
    let mut vt = monkeyshell_vt::Vt::new(1, 20, tango_default_fg(), tango_default_bg());
    vt.feed(b"foo bar foo");

    vt.set_search_query("foo");
    assert_eq!(vt.search_match_count(), 2);

    assert!(vt.cell(0, 0).search_match);
    assert!(vt.cell(0, 0).search_active_match);
    assert!(vt.cell(0, 8).search_match);
    assert!(!vt.cell(0, 8).search_active_match);
    assert!(!vt.cell(0, 4).search_match);

    vt.search_next_match();
    assert!(!vt.cell(0, 0).search_active_match);
    assert!(vt.cell(0, 8).search_active_match);
}

#[test]
fn reveal_absolute_line_scrolls_a_history_match_into_view() {
    let mut vt = monkeyshell_vt::Vt::new(2, 20, tango_default_fg(), tango_default_bg());
    vt.feed(b"needle in history\r\n");
    feed_numbered_lines(&mut vt, 0..20);

    assert!(!vt.is_scrolled_back());

    vt.set_search_query("needle");
    let m = vt.active_search_match().expect("the needle line should match");
    vt.reveal_absolute_line(m.absolute_line);

    assert!(vt.is_scrolled_back());
    let visible = (0..2)
        .map(|row| (0..20).map(|col| vt.cell(row, col).c).collect::<String>())
        .collect::<Vec<_>>()
        .join("\n");
    assert!(visible.contains("needle in history"));
}

#[test]
fn reveal_absolute_line_is_a_no_op_when_the_match_is_already_visible() {
    let mut vt = monkeyshell_vt::Vt::new(3, 20, tango_default_fg(), tango_default_bg());
    vt.feed(b"hello world");

    vt.set_search_query("world");
    let m = vt.active_search_match().unwrap();
    vt.reveal_absolute_line(m.absolute_line);

    assert!(!vt.is_scrolled_back());
}

#[test]
fn search_api_never_panics_on_an_empty_grid() {
    let mut vt = monkeyshell_vt::Vt::new(0, 0, tango_default_fg(), tango_default_bg());

    assert_eq!(vt.set_search_query("needle"), None);
    assert_eq!(vt.search_next_match(), None);
    assert_eq!(vt.search_prev_match(), None);
    vt.reveal_absolute_line(0);
    vt.reveal_absolute_line(-1000);
    vt.clear_search();
}

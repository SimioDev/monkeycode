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

fn new_vt(rows: u16, cols: u16) -> monkeyshell_vt::Vt {
    monkeyshell_vt::Vt::new(rows, cols, tango_default_fg(), tango_default_bg())
}

fn prompt_cycle(command: &str, output: &str, exit_code: i32) -> String {
    format!(
        "\x1b]133;A\x07$ \x1b]133;B\x07{command}\r\n\x1b]133;C\x07{output}\x1b]133;D;{exit_code}\x07\r\n"
    )
}

#[test]
fn recent_text_with_no_limit_returns_exactly_the_current_screen_row_count() {
    let mut vt = new_vt(3, 20);
    vt.feed(b"aaa\r\nbbb\r\nccc\r\n");
    let text = vt.recent_text(None);
    let lines: Vec<&str> = text.split('\n').collect();
    assert_eq!(lines.len(), 3);
    assert_eq!(lines[0], "bbb");
    assert_eq!(lines[1], "ccc");
    assert_eq!(lines[2], "");
}

#[test]
fn recent_text_trims_trailing_whitespace_per_row() {
    let mut vt = new_vt(1, 20);
    vt.feed(b"hello");
    let text = vt.recent_text(Some(1));
    assert_eq!(text, "hello");
}

#[test]
fn recent_text_respects_a_max_lines_cap_smaller_than_the_screen() {
    let mut vt = new_vt(5, 20);
    for i in 0..5 {
        vt.feed(format!("line{i}\r\n").as_bytes());
    }
    let text = vt.recent_text(Some(2));
    let lines: Vec<&str> = text.split('\n').collect();
    assert_eq!(lines.len(), 2);
}

#[test]
fn recent_text_reaches_into_scrollback_independent_of_the_vts_own_scroll_position() {
    let mut vt = new_vt(2, 20);
    for i in 0..10 {
        vt.feed(format!("line{i}\r\n").as_bytes());
    }
    assert!(!vt.is_scrolled_back());
    let text = vt.recent_text(Some(4));
    assert!(text.contains("line9"));
    assert!(text.contains("line7"));
    assert!(!text.contains("line5"));
    assert!(!vt.is_scrolled_back());
}

#[test]
fn recent_text_with_zero_lines_returns_an_empty_string() {
    let mut vt = new_vt(2, 20);
    vt.feed(b"hello\r\n");
    assert_eq!(vt.recent_text(Some(0)), "");
}

#[test]
fn recent_text_never_panics_when_asked_for_more_lines_than_the_grid_holds() {
    let mut vt = new_vt(2, 20);
    vt.feed(b"hello\r\n");
    let text = vt.recent_text(Some(usize::MAX));
    assert!(text.contains("hello"));
}

#[test]
fn block_text_returns_none_for_an_unknown_block_id() {
    let vt = new_vt(24, 80);
    assert_eq!(vt.block_text(999), None);
}

#[test]
fn block_text_returns_the_commands_own_output_for_a_finished_block() {
    let mut vt = new_vt(24, 80);
    vt.feed(prompt_cycle("echo hi", "hi\r\n", 0).as_bytes());
    let block_id = vt.blocks()[0].start_line;
    let text = vt.block_text(block_id).expect("block should exist");
    assert!(text.contains("echo hi"));
    assert!(text.contains("hi"));
}

#[test]
fn block_text_does_not_leak_the_next_blocks_prompt_row() {
    let mut vt = new_vt(24, 80);
    vt.feed(prompt_cycle("echo one", "one\r\n", 0).as_bytes());
    vt.feed(prompt_cycle("echo two", "two\r\n", 0).as_bytes());

    let first_block_id = vt.blocks()[0].start_line;
    let text = vt.block_text(first_block_id).expect("block should exist");
    assert!(text.contains("one"));
    assert!(!text.contains("two"));
}

#[test]
fn block_text_for_an_in_progress_block_reads_through_to_the_current_bottom() {
    let mut vt = new_vt(24, 80);
    vt.feed(b"\x1b]133;A\x07$ \x1b]133;B\x07sleep 10\r\n\x1b]133;C\x07");
    vt.feed(b"still running\r\n");

    let block_id = vt.blocks()[0].start_line;
    assert!(vt.blocks()[0].in_progress);
    let text = vt.block_text(block_id).expect("block should exist");
    assert!(text.contains("still running"));
}

#[test]
fn block_text_never_panics_when_scrollback_has_evicted_the_blocks_start() {
    let mut vt = new_vt(2, 20);
    vt.feed(prompt_cycle("echo one", "one\r\n", 0).as_bytes());
    let block_id = vt.blocks()[0].start_line;

    for i in 0..2000 {
        vt.feed(format!("line{i}\r\n").as_bytes());
    }

    let _ = vt.block_text(block_id);
}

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
        "\x1b]133;A\x07$ \x1b]133;B\x07{command}\r\n\x1b]133;C\x07{output}\x1b]133;D;{exit_code}\x07"
    )
}

#[test]
fn no_blocks_before_any_osc_133_sequence() {
    let vt = new_vt(24, 80);
    assert!(vt.blocks().is_empty());
}

#[test]
fn prompt_start_opens_an_in_progress_block() {
    let mut vt = new_vt(24, 80);
    vt.feed(b"\x1b]133;A\x07");
    let blocks = vt.blocks();
    assert_eq!(blocks.len(), 1);
    assert!(blocks[0].in_progress);
    assert_eq!(blocks[0].end_line, None);
    assert_eq!(blocks[0].exit_code, None);
}

#[test]
fn command_finished_closes_the_block_with_its_exit_code() {
    let mut vt = new_vt(24, 80);
    vt.feed(prompt_cycle("echo hi", "hi\r\n", 0).as_bytes());
    let blocks = vt.blocks();
    assert_eq!(blocks.len(), 1);
    assert!(!blocks[0].in_progress);
    assert_eq!(blocks[0].exit_code, Some(0));
    assert!(blocks[0].end_line.is_some());
}

#[test]
fn failed_command_records_nonzero_exit_code() {
    let mut vt = new_vt(24, 80);
    vt.feed(prompt_cycle("false", "", 1).as_bytes());
    let blocks = vt.blocks();
    assert_eq!(blocks.len(), 1);
    assert_eq!(blocks[0].exit_code, Some(1));
    assert!(!blocks[0].in_progress);
}

#[test]
fn command_finished_without_exit_code_leaves_it_none() {
    let mut vt = new_vt(24, 80);
    vt.feed(b"\x1b]133;A\x07$ \x1b]133;B\x07cmd\r\n\x1b]133;C\x07\x1b]133;D\x07");
    let blocks = vt.blocks();
    assert_eq!(blocks.len(), 1);
    assert_eq!(blocks[0].exit_code, None);
    assert!(!blocks[0].in_progress);
}

#[test]
fn a_full_session_with_several_commands_produces_one_block_per_command() {
    let mut vt = new_vt(24, 80);
    vt.feed(prompt_cycle("echo one", "one\r\n", 0).as_bytes());
    vt.feed(prompt_cycle("false", "", 1).as_bytes());
    vt.feed(prompt_cycle("echo two", "two\r\n", 0).as_bytes());

    let blocks = vt.blocks();
    assert_eq!(blocks.len(), 3);
    assert_eq!(blocks[0].exit_code, Some(0));
    assert_eq!(blocks[1].exit_code, Some(1));
    assert_eq!(blocks[2].exit_code, Some(0));
    for block in blocks {
        assert!(!block.in_progress);
    }

    assert!(blocks[0].start_line < blocks[1].start_line);
    assert!(blocks[1].start_line < blocks[2].start_line);
    assert_eq!(blocks[0].end_line, Some(blocks[1].start_line));
    assert_eq!(blocks[1].end_line, Some(blocks[2].start_line));
}

#[test]
fn a_new_prompt_start_closes_a_still_in_progress_previous_block() {
    let mut vt = new_vt(24, 80);
    vt.feed(b"\x1b]133;A\x07$ \x1b]133;B\x07");
    vt.feed(b"\x1b]133;A\x07");

    let blocks = vt.blocks();
    assert_eq!(blocks.len(), 2);
    assert!(!blocks[0].in_progress);
    assert_eq!(blocks[0].exit_code, None);
    assert!(blocks[1].in_progress);
}

#[test]
fn block_mark_sequence_split_across_multiple_feed_calls_still_parses() {
    let mut vt = new_vt(24, 80);
    vt.feed(b"\x1b]13");
    vt.feed(b"3;A");
    vt.feed(b"\x07$ ");
    vt.feed(b"\x1b]133;D;");
    vt.feed(b"7\x07");

    let blocks = vt.blocks();
    assert_eq!(blocks.len(), 1);
    assert_eq!(blocks[0].exit_code, Some(7));
}

#[test]
fn block_mark_terminated_with_st_also_works() {
    let mut vt = new_vt(24, 80);
    vt.feed(b"\x1b]133;A\x1b\\$ \x1b]133;D;3\x1b\\");
    let blocks = vt.blocks();
    assert_eq!(blocks.len(), 1);
    assert_eq!(blocks[0].exit_code, Some(3));
}

#[test]
fn block_marks_mixed_into_other_shell_output_still_parse() {
    let mut vt = new_vt(24, 80);
    vt.feed(b"some banner\r\n\x1b]133;A\x07$ \x1b]133;D;0\x07more text\r\n");
    let blocks = vt.blocks();
    assert_eq!(blocks.len(), 1);
    assert_eq!(blocks[0].exit_code, Some(0));
}

#[test]
fn other_osc_codes_do_not_create_blocks() {
    let mut vt = new_vt(24, 80);
    vt.feed(b"\x1b]0;some window title\x07");
    vt.feed(b"\x1b]7501;state=working:app=claude-code\x07");
    assert!(vt.blocks().is_empty());
}

#[test]
fn malformed_osc_133_without_a_terminator_does_not_panic_and_creates_no_block() {
    let mut vt = new_vt(24, 80);
    vt.feed(b"\x1b]133;A");
    assert!(vt.blocks().is_empty());
}

#[test]
fn an_oversized_unterminated_osc_133_payload_is_abandoned_without_panicking() {
    let mut vt = new_vt(24, 80);
    let huge_garbage = vec![b'x'; 1 << 16];
    vt.feed(b"\x1b]133;");
    vt.feed(&huge_garbage);

    vt.feed(b"\x1b]133;A\x07");
    assert_eq!(vt.blocks().len(), 1);
}

#[test]
fn invalid_utf8_inside_the_osc_133_payload_does_not_panic() {
    let mut vt = new_vt(24, 80);
    let mut bytes = b"\x1b]133;".to_vec();
    bytes.extend_from_slice(&[0xff, 0xfe]);
    bytes.push(0x07);
    vt.feed(&bytes);
    assert!(vt.blocks().is_empty());
}

#[test]
fn unknown_mark_letter_is_ignored_without_panicking() {
    let mut vt = new_vt(24, 80);
    vt.feed(b"\x1b]133;Z\x07");
    assert!(vt.blocks().is_empty());
}

#[test]
fn non_numeric_exit_code_is_treated_as_none_without_panicking() {
    let mut vt = new_vt(24, 80);
    vt.feed(b"\x1b]133;A\x07$ \x1b]133;D;not-a-number\x07");
    let blocks = vt.blocks();
    assert_eq!(blocks.len(), 1);
    assert_eq!(blocks[0].exit_code, None);
}

#[test]
fn block_divider_rows_reports_a_row_per_boundary_colored_by_the_previous_exit_code() {
    let mut vt = new_vt(24, 80);
    vt.feed(prompt_cycle("echo one", "one\r\n", 0).as_bytes());
    vt.feed(prompt_cycle("false", "", 1).as_bytes());

    let dividers = vt.block_divider_rows();
    assert_eq!(dividers.len(), 1);
    assert_eq!(dividers[0].1, Some(0));
}

#[test]
fn absolute_block_lines_stay_stable_as_the_viewport_scrolls_further_content_in() {
    let mut vt = new_vt(2, 20);
    vt.feed(b"\x1b]133;A\x07");
    let first_start = vt.blocks()[0].start_line;
    assert_eq!(vt.block_viewport_line(first_start), Some(0));

    for i in 0..20 {
        vt.feed(format!("line{i}\r\n").as_bytes());
    }

    assert_eq!(vt.block_viewport_line(first_start), None);
}

#[test]
fn clearing_scrollback_resets_tracked_blocks() {
    let mut vt = new_vt(24, 80);
    vt.feed(prompt_cycle("echo one", "one\r\n", 0).as_bytes());
    assert_eq!(vt.blocks().len(), 1);

    vt.clear_scrollback();
    assert!(vt.blocks().is_empty());
}

#[test]
fn many_commands_do_not_grow_the_block_list_without_bound() {
    let mut vt = new_vt(24, 80);
    for _ in 0..10_050 {
        vt.feed(prompt_cycle("echo x", "x\r\n", 0).as_bytes());
    }
    assert!(vt.blocks().len() <= 10_000);
}

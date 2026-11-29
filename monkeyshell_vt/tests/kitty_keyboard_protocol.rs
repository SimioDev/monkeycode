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

fn new_vt() -> monkeyshell_vt::Vt {
    monkeyshell_vt::Vt::new(5, 10, tango_default_fg(), tango_default_bg())
}

#[test]
fn kitty_flags_default_to_zero_on_a_fresh_vt() {
    let vt = new_vt();
    assert_eq!(vt.kitty_flags(), 0);
}

#[test]
fn query_with_no_flags_set_responds_with_zero() {
    let mut vt = new_vt();
    vt.feed(b"\x1b[?u");
    assert_eq!(vt.take_pending_writes(), b"\x1b[?0u".to_vec());
}

#[test]
fn push_sets_the_current_flags() {
    let mut vt = new_vt();
    vt.feed(b"\x1b[>5u");
    assert_eq!(vt.kitty_flags(), 5);
}

#[test]
fn push_without_flags_defaults_to_zero() {
    let mut vt = new_vt();
    vt.feed(b"\x1b[>5u");
    vt.feed(b"\x1b[>u");
    assert_eq!(vt.kitty_flags(), 0);
}

#[test]
fn pop_without_a_number_removes_exactly_one_entry() {
    let mut vt = new_vt();
    vt.feed(b"\x1b[>1u");
    vt.feed(b"\x1b[>3u");
    vt.feed(b"\x1b[<u");
    assert_eq!(vt.kitty_flags(), 1);
}

#[test]
fn pop_with_a_number_removes_that_many_entries() {
    let mut vt = new_vt();
    vt.feed(b"\x1b[>1u");
    vt.feed(b"\x1b[>3u");
    vt.feed(b"\x1b[>5u");
    vt.feed(b"\x1b[<2u");
    assert_eq!(vt.kitty_flags(), 1);
}

#[test]
fn popping_more_entries_than_exist_empties_the_stack_without_panicking() {
    let mut vt = new_vt();
    vt.feed(b"\x1b[>1u");
    vt.feed(b"\x1b[<99u");
    assert_eq!(vt.kitty_flags(), 0);
    vt.feed(b"\x1b[<5u");
    assert_eq!(vt.kitty_flags(), 0);
}

#[test]
fn set_mode_1_replaces_the_flags_exactly() {
    let mut vt = new_vt();
    vt.feed(b"\x1b[>7u");
    vt.feed(b"\x1b[=3;1u");
    assert_eq!(vt.kitty_flags(), 3);
}

#[test]
fn set_with_no_mode_defaults_to_mode_1() {
    let mut vt = new_vt();
    vt.feed(b"\x1b[>7u");
    vt.feed(b"\x1b[=3u");
    assert_eq!(vt.kitty_flags(), 3);
}

#[test]
fn set_mode_2_merges_bits_on() {
    let mut vt = new_vt();
    vt.feed(b"\x1b[=1;1u");
    vt.feed(b"\x1b[=2;2u");
    assert_eq!(vt.kitty_flags(), 3);
}

#[test]
fn set_mode_3_merges_bits_off() {
    let mut vt = new_vt();
    vt.feed(b"\x1b[=3;1u");
    vt.feed(b"\x1b[=1;3u");
    assert_eq!(vt.kitty_flags(), 2);
}

#[test]
fn set_with_an_empty_stack_creates_an_entry() {
    let mut vt = new_vt();
    vt.feed(b"\x1b[=1;2u");
    assert_eq!(vt.kitty_flags(), 1);
}

#[test]
fn query_responds_with_the_current_top_of_stack_flags() {
    let mut vt = new_vt();
    vt.feed(b"\x1b[>9u");
    vt.feed(b"\x1b[?u");
    assert_eq!(vt.take_pending_writes(), b"\x1b[?9u".to_vec());
}

#[test]
fn pending_writes_are_empty_for_non_query_events() {
    let mut vt = new_vt();
    vt.feed(b"\x1b[>9u");
    vt.feed(b"\x1b[=3u");
    vt.feed(b"\x1b[<u");
    assert_eq!(vt.take_pending_writes(), Vec::<u8>::new());
}

#[test]
fn take_pending_writes_drains_and_resets() {
    let mut vt = new_vt();
    vt.feed(b"\x1b[?u");
    assert_eq!(vt.take_pending_writes(), b"\x1b[?0u".to_vec());
    assert_eq!(vt.take_pending_writes(), Vec::<u8>::new());
}

#[test]
fn pushing_past_the_stack_limit_drops_the_oldest_entry() {
    let mut vt = new_vt();
    for value in 1..=25u8 {
        vt.feed(format!("\x1b[>{value}u").as_bytes());
    }
    assert_eq!(vt.kitty_flags(), 25);
    for _ in 0..19 {
        vt.feed(b"\x1b[<u");
    }
    assert_eq!(vt.kitty_flags(), 6);
    vt.feed(b"\x1b[<u");
    assert_eq!(vt.kitty_flags(), 0);
}

#[test]
fn main_and_alt_screen_maintain_separate_stacks() {
    let mut vt = new_vt();
    vt.feed(b"\x1b[>9u");
    assert_eq!(vt.kitty_flags(), 9);

    vt.feed(b"\x1b[?1049h");
    assert!(vt.alt_screen_active());
    assert_eq!(vt.kitty_flags(), 0);

    vt.feed(b"\x1b[>3u");
    assert_eq!(vt.kitty_flags(), 3);

    vt.feed(b"\x1b[?1049l");
    assert!(!vt.alt_screen_active());
    assert_eq!(vt.kitty_flags(), 9);
}

#[test]
fn a_real_decset_query_mark_sequence_does_not_trigger_kitty_parsing() {
    let mut vt = new_vt();
    vt.feed(b"\x1b[?25h");
    assert_eq!(vt.kitty_flags(), 0);
    assert_eq!(vt.take_pending_writes(), Vec::<u8>::new());
}

#[test]
fn ordinary_cursor_movement_sequences_do_not_affect_kitty_state() {
    let mut vt = new_vt();
    vt.feed(b"\x1b[>5u");
    vt.feed(b"\x1b[3A\x1b[2;4H");
    assert_eq!(vt.kitty_flags(), 5);
}

#[test]
fn malformed_sequence_with_non_numeric_params_does_not_panic_or_change_flags() {
    let mut vt = new_vt();
    vt.feed(b"\x1b[>5u");
    vt.feed(b"\x1b[=abc;defu");
    assert_eq!(vt.kitty_flags(), 5);
}

#[test]
fn malformed_sequence_with_non_numeric_but_bounded_params_falls_back_to_defaults() {
    let mut vt = new_vt();
    vt.feed(b"\x1b[=9;1u");
    vt.feed(b"\x1b[>;u");
    assert_eq!(vt.kitty_flags(), 0);
}

#[test]
fn sequence_split_across_multiple_feed_calls_still_parses() {
    let mut vt = new_vt();
    vt.feed(b"\x1b[>");
    vt.feed(b"12");
    vt.feed(b"u");
    assert_eq!(vt.kitty_flags(), 12);
}

#[test]
fn unterminated_sequence_does_not_change_flags() {
    let mut vt = new_vt();
    vt.feed(b"\x1b[>5");
    assert_eq!(vt.kitty_flags(), 0);
}

#[test]
fn sequence_aborted_by_can_byte_is_discarded_without_panicking() {
    let mut vt = new_vt();
    vt.feed(b"\x1b[>5\x18");
    assert_eq!(vt.kitty_flags(), 0);
    vt.feed(b"\x1b[>7u");
    assert_eq!(vt.kitty_flags(), 7);
}

#[test]
fn kitty_sequences_mixed_into_normal_shell_output_still_parse() {
    let mut vt = new_vt();
    vt.feed(b"some normal output\r\n\x1b[>5u more output\r\n");
    assert_eq!(vt.kitty_flags(), 5);
}

#[test]
fn oversized_param_buffer_does_not_panic() {
    let mut vt = new_vt();
    let huge_garbage = vec![b'1'; 1 << 16];
    vt.feed(b"\x1b[>");
    vt.feed(&huge_garbage);
    vt.feed(b"\x1b[>7u");
    assert_eq!(vt.kitty_flags(), 7);
}

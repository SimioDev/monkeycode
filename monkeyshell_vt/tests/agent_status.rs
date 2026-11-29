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
fn agent_status_is_idle_before_any_osc_7501_sequence() {
    let vt = new_vt();
    assert_eq!(vt.agent_status(), monkeyshell_vt::AgentStatus::Idle);
}

#[test]
fn osc_7501_working_sets_working_status() {
    let mut vt = new_vt();
    vt.feed(b"\x1b]7501;state=working:app=claude-code\x07");
    assert_eq!(vt.agent_status(), monkeyshell_vt::AgentStatus::Working);
}

#[test]
fn osc_7501_done_sets_done_status() {
    let mut vt = new_vt();
    vt.feed(b"\x1b]7501;state=done:app=claude-code\x07");
    assert_eq!(vt.agent_status(), monkeyshell_vt::AgentStatus::Done);
}

#[test]
fn osc_7501_blocked_sets_blocked_status() {
    let mut vt = new_vt();
    vt.feed(b"\x1b]7501;state=blocked:app=claude-code:kind=permission\x07");
    assert_eq!(vt.agent_status(), monkeyshell_vt::AgentStatus::Blocked);
}

#[test]
fn osc_7501_error_sets_error_status() {
    let mut vt = new_vt();
    vt.feed(b"\x1b]7501;state=error:app=claude-code\x07");
    assert_eq!(vt.agent_status(), monkeyshell_vt::AgentStatus::Error);
}

#[test]
fn osc_7501_idle_sets_idle_status_explicitly() {
    let mut vt = new_vt();
    vt.feed(b"\x1b]7501;state=working:app=claude-code\x07");
    vt.feed(b"\x1b]7501;state=idle:app=claude-code\x07");
    assert_eq!(vt.agent_status(), monkeyshell_vt::AgentStatus::Idle);
}

#[test]
fn osc_7501_state_clear_resets_to_idle() {
    let mut vt = new_vt();
    vt.feed(b"\x1b]7501;state=working:app=claude-code\x07");
    vt.feed(b"\x1b]7501;state=clear\x07");
    assert_eq!(vt.agent_status(), monkeyshell_vt::AgentStatus::Idle);
}

#[test]
fn osc_7501_terminated_with_st_also_works() {
    let mut vt = new_vt();
    vt.feed(b"\x1b]7501;state=working:app=claude-code\x1b\\");
    assert_eq!(vt.agent_status(), monkeyshell_vt::AgentStatus::Working);
}

#[test]
fn osc_7501_sequence_split_across_multiple_feed_calls_still_parses() {
    let mut vt = new_vt();
    vt.feed(b"\x1b]75");
    vt.feed(b"01;state=wor");
    vt.feed(b"king:app=claude-code\x07");
    assert_eq!(vt.agent_status(), monkeyshell_vt::AgentStatus::Working);
}

#[test]
fn osc_7501_mixed_into_other_shell_output_still_parses() {
    let mut vt = new_vt();
    vt.feed(b"some normal output\r\n\x1b]7501;state=done:app=claude-code\x07more output\r\n");
    assert_eq!(vt.agent_status(), monkeyshell_vt::AgentStatus::Done);
}

#[test]
fn osc_7501_with_unrecognized_state_value_leaves_status_unchanged() {
    let mut vt = new_vt();
    vt.feed(b"\x1b]7501;state=working:app=claude-code\x07");
    vt.feed(b"\x1b]7501;state=totally-unknown-future-state:app=claude-code\x07");
    assert_eq!(vt.agent_status(), monkeyshell_vt::AgentStatus::Working);
}

#[test]
fn osc_7501_subagent_entry_with_id_does_not_affect_the_pane_level_status() {
    let mut vt = new_vt();
    vt.feed(b"\x1b]7501;state=working:app=claude-code\x07");
    vt.feed(b"\x1b]7501;state=blocked:app=claude-code:id=sub-1:kind=permission\x07");
    assert_eq!(vt.agent_status(), monkeyshell_vt::AgentStatus::Working);
}

#[test]
fn other_osc_codes_do_not_affect_agent_status() {
    let mut vt = new_vt();
    vt.feed(b"\x1b]7501;state=blocked:app=claude-code\x07");
    vt.feed(b"\x1b]0;some window title\x07");
    assert_eq!(vt.agent_status(), monkeyshell_vt::AgentStatus::Blocked);
}

#[test]
fn malformed_osc_7501_without_a_terminator_does_not_panic_and_does_not_change_status() {
    let mut vt = new_vt();
    vt.feed(b"\x1b]7501;state=working:app=claude-code");
    assert_eq!(vt.agent_status(), monkeyshell_vt::AgentStatus::Idle);
}

#[test]
fn an_oversized_unterminated_osc_7501_payload_is_abandoned_without_panicking() {
    let mut vt = new_vt();
    let huge_garbage = vec![b'x'; 1 << 16];
    vt.feed(b"\x1b]7501;");
    vt.feed(&huge_garbage);

    vt.feed(b"\x1b]7501;state=working:app=claude-code\x07");
    assert_eq!(vt.agent_status(), monkeyshell_vt::AgentStatus::Working);
}

#[test]
fn osc_7501_aborted_by_can_byte_is_discarded_without_panicking() {
    let mut vt = new_vt();
    vt.feed(b"\x1b]7501;state=working:app=claude-code\x18");
    assert_eq!(vt.agent_status(), monkeyshell_vt::AgentStatus::Idle);

    vt.feed(b"\x1b]7501;state=done:app=claude-code\x07");
    assert_eq!(vt.agent_status(), monkeyshell_vt::AgentStatus::Done);
}

#[test]
fn invalid_utf8_inside_the_osc_7501_payload_does_not_panic() {
    let mut vt = new_vt();
    let mut bytes = b"\x1b]7501;state=".to_vec();
    bytes.extend_from_slice(&[0xff, 0xfe]);
    bytes.push(0x07);
    vt.feed(&bytes);
    assert_eq!(vt.agent_status(), monkeyshell_vt::AgentStatus::Idle);
}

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
fn cwd_is_none_before_any_osc_7_sequence() {
    let vt = new_vt();
    assert_eq!(vt.cwd(), None);
}

#[test]
fn osc_7_with_file_url_sets_cwd_to_the_path() {
    let mut vt = new_vt();
    vt.feed(b"\x1b]7;file://myhost/home/nestor/project\x07");
    assert_eq!(vt.cwd(), Some("/home/nestor/project"));
}

#[test]
fn osc_7_with_empty_hostname_sets_cwd() {
    let mut vt = new_vt();
    vt.feed(b"\x1b]7;file:///home/nestor\x07");
    assert_eq!(vt.cwd(), Some("/home/nestor"));
}

#[test]
fn osc_7_percent_decodes_the_path() {
    let mut vt = new_vt();
    vt.feed(b"\x1b]7;file://host/home/nestor/my%20project\x07");
    assert_eq!(vt.cwd(), Some("/home/nestor/my project"));
}

#[test]
fn osc_7_terminated_with_st_also_works() {
    let mut vt = new_vt();
    vt.feed(b"\x1b]7;file://host/tmp\x1b\\");
    assert_eq!(vt.cwd(), Some("/tmp"));
}

#[test]
fn osc_7_sequence_split_across_multiple_feed_calls_still_parses() {
    let mut vt = new_vt();
    vt.feed(b"\x1b]7;file://");
    vt.feed(b"host/home/ne");
    vt.feed(b"stor\x07");
    assert_eq!(vt.cwd(), Some("/home/nestor"));
}

#[test]
fn osc_7_mixed_into_other_shell_output_still_parses() {
    let mut vt = new_vt();
    vt.feed(b"some normal output\r\n\x1b]7;file://host/var/log\x07more output\r\n");
    assert_eq!(vt.cwd(), Some("/var/log"));
}

#[test]
fn osc_7_with_a_non_file_scheme_is_ignored() {
    let mut vt = new_vt();
    vt.feed(b"\x1b]7;file://host/tmp\x07");
    vt.feed(b"\x1b]7;http://example.com/path\x07");
    assert_eq!(vt.cwd(), Some("/tmp"));
}

#[test]
fn osc_7_updates_overwrite_the_previous_cwd() {
    let mut vt = new_vt();
    vt.feed(b"\x1b]7;file://host/tmp\x07");
    vt.feed(b"\x1b]7;file://host/home/nestor\x07");
    assert_eq!(vt.cwd(), Some("/home/nestor"));
}

#[test]
fn other_osc_codes_do_not_affect_cwd() {
    let mut vt = new_vt();
    vt.feed(b"\x1b]7;file://host/tmp\x07");
    vt.feed(b"\x1b]0;some window title\x07");
    assert_eq!(vt.cwd(), Some("/tmp"));
}

#[test]
fn osc_7501_does_not_affect_cwd() {
    let mut vt = new_vt();
    vt.feed(b"\x1b]7;file://host/tmp\x07");
    vt.feed(b"\x1b]7501;state=working:app=claude-code\x07");
    assert_eq!(vt.cwd(), Some("/tmp"));
}

#[test]
fn malformed_osc_7_without_a_terminator_does_not_change_cwd() {
    let mut vt = new_vt();
    vt.feed(b"\x1b]7;file://host/tmp");
    assert_eq!(vt.cwd(), None);
}

#[test]
fn an_oversized_unterminated_osc_7_payload_is_abandoned_without_panicking() {
    let mut vt = new_vt();
    let huge_garbage = vec![b'x'; 1 << 16];
    vt.feed(b"\x1b]7;");
    vt.feed(&huge_garbage);

    vt.feed(b"\x1b]7;file://host/tmp\x07");
    assert_eq!(vt.cwd(), Some("/tmp"));
}

#[test]
fn osc_7_aborted_by_can_byte_is_discarded_without_panicking() {
    let mut vt = new_vt();
    vt.feed(b"\x1b]7;file://host/tmp\x18");
    assert_eq!(vt.cwd(), None);

    vt.feed(b"\x1b]7;file://host/var\x07");
    assert_eq!(vt.cwd(), Some("/var"));
}

#[test]
fn invalid_utf8_inside_the_osc_7_payload_does_not_panic() {
    let mut vt = new_vt();
    let mut bytes = b"\x1b]7;file://host/".to_vec();
    bytes.extend_from_slice(&[0xff, 0xfe]);
    bytes.push(0x07);
    vt.feed(&bytes);
    assert_eq!(vt.cwd(), None);
}

#[test]
fn osc_7_with_no_path_after_the_host_is_ignored() {
    let mut vt = new_vt();
    vt.feed(b"\x1b]7;file://justahost\x07");
    assert_eq!(vt.cwd(), None);
}

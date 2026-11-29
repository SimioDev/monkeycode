use monkeyshell_vt::Vt;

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
fn url_at_finds_a_url_on_the_requested_row() {
    let mut vt = Vt::new(1, 40, tango_default_fg(), tango_default_bg());
    vt.feed(b"visit https://example.com now");

    assert_eq!(vt.url_at(0, 6), Some("https://example.com".to_string()));
}

#[test]
fn url_at_returns_none_for_a_column_outside_the_url() {
    let mut vt = Vt::new(1, 40, tango_default_fg(), tango_default_bg());
    vt.feed(b"visit https://example.com now");

    assert_eq!(vt.url_at(0, 0), None);
    assert_eq!(vt.url_at(0, 39), None);
}

#[test]
fn url_at_matches_only_the_row_it_is_on() {
    let mut vt = Vt::new(2, 40, tango_default_fg(), tango_default_bg());
    vt.feed(b"https://row-zero.example\r\nplain text row");

    assert_eq!(vt.url_at(0, 0), Some("https://row-zero.example".to_string()));
    assert_eq!(vt.url_at(1, 0), None);
}

#[test]
fn url_at_rejects_non_http_schemes() {
    let mut vt = Vt::new(1, 40, tango_default_fg(), tango_default_bg());
    vt.feed(b"open file:///etc/passwd please");

    assert_eq!(vt.url_at(0, 5), None);
}

#[test]
fn url_at_never_panics_on_out_of_range_coordinates() {
    let mut vt = Vt::new(1, 10, tango_default_fg(), tango_default_bg());
    vt.feed(b"hello");

    assert_eq!(vt.url_at(50, 50), None);
    assert_eq!(vt.url_at(0, 1000), None);
}

#[test]
fn url_at_never_panics_on_an_empty_grid() {
    let vt = Vt::new(0, 0, tango_default_fg(), tango_default_bg());
    assert_eq!(vt.url_at(0, 0), None);
}

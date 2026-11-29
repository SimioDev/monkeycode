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
fn feed_ansi_color_and_utf8() {
    let mut vt = monkeyshell_vt::Vt::new(1, 10, tango_default_fg(), tango_default_bg());
    vt.feed(b"A\x1b[31mB\x1b[0mC\xc3\xb1"); // 'A', 'B' rojo, 'C', 'ñ'
    assert_eq!(vt.cell(0, 0).c, 'A');
    assert_eq!(vt.cell(0, 1).c, 'B');
    // Ghostty default palette red, not a harsh 255/0/0.
    assert_eq!(
        vt.cell(0, 1).fg,
        monkeyshell_vt::Rgb {
            r: 0xcc,
            g: 0x66,
            b: 0x66
        }
    );
    assert_eq!(vt.cell(0, 2).c, 'C');
    assert_eq!(vt.cell(0, 3).c, 'ñ');
}

#[test]
fn cell_out_of_range_returns_blank_default_instead_of_panicking() {
    let vt = monkeyshell_vt::Vt::new(2, 2, tango_default_fg(), tango_default_bg());
    let cell = vt.cell(100, 100);
    assert_eq!(cell.c, ' ');
    assert_eq!(cell, monkeyshell_vt::Cell::default());
}

#[test]
fn plain_text_resolves_to_the_configured_theme_colors() {
    let custom_fg = monkeyshell_vt::Rgb {
        r: 0x11,
        g: 0x22,
        b: 0x33,
    };
    let custom_bg = monkeyshell_vt::Rgb {
        r: 0xaa,
        g: 0xbb,
        b: 0xcc,
    };
    let mut vt = monkeyshell_vt::Vt::new(1, 5, custom_fg, custom_bg);
    vt.feed(b"hi");
    assert_eq!(vt.cell(0, 0).c, 'h');
    assert_eq!(vt.cell(0, 0).fg, custom_fg);
    assert_eq!(vt.cell(0, 0).bg, custom_bg);
    assert_eq!(vt.cell(0, 1).fg, custom_fg);
    assert_eq!(vt.cell(0, 1).bg, custom_bg);
}

#[test]
fn inverse_sgr_sets_the_inverse_flag_only_on_affected_cells() {
    let mut vt = monkeyshell_vt::Vt::new(1, 10, tango_default_fg(), tango_default_bg());
    vt.feed(b"\x1b[7mX\x1b[0mY");
    assert!(vt.cell(0, 0).inverse);
    assert!(!vt.cell(0, 1).inverse);
}

#[test]
fn bold_sgr_sets_the_bold_flag_only_on_affected_cells() {
    let mut vt = monkeyshell_vt::Vt::new(1, 10, tango_default_fg(), tango_default_bg());
    vt.feed(b"\x1b[1mX\x1b[0mY");
    assert!(vt.cell(0, 0).bold);
    assert!(!vt.cell(0, 1).bold);
}

#[test]
fn underline_sgr_sets_the_underline_flag_only_on_affected_cells() {
    let mut vt = monkeyshell_vt::Vt::new(1, 10, tango_default_fg(), tango_default_bg());
    vt.feed(b"\x1b[4mX\x1b[0mY");
    assert!(vt.cell(0, 0).underline);
    assert!(!vt.cell(0, 1).underline);
}

#[test]
fn dim_sgr_sets_the_dim_flag_only_on_affected_cells() {
    let mut vt = monkeyshell_vt::Vt::new(1, 10, tango_default_fg(), tango_default_bg());
    vt.feed(b"\x1b[2mX\x1b[0mY");
    assert!(vt.cell(0, 0).dim);
    assert!(!vt.cell(0, 1).dim);
}

#[test]
fn bold_and_dim_sgr_combine_on_the_same_cell() {
    let mut vt = monkeyshell_vt::Vt::new(1, 10, tango_default_fg(), tango_default_bg());
    vt.feed(b"\x1b[1;2mX\x1b[0m");
    assert!(vt.cell(0, 0).bold);
    assert!(vt.cell(0, 0).dim);
}

#[test]
fn italic_sgr_sets_the_italic_flag_only_on_affected_cells() {
    let mut vt = monkeyshell_vt::Vt::new(1, 10, tango_default_fg(), tango_default_bg());
    vt.feed(b"\x1b[3mX\x1b[0mY");
    assert!(vt.cell(0, 0).italic);
    assert!(!vt.cell(0, 1).italic);
}

#[test]
fn strikeout_sgr_sets_the_strikeout_flag_only_on_affected_cells() {
    let mut vt = monkeyshell_vt::Vt::new(1, 10, tango_default_fg(), tango_default_bg());
    vt.feed(b"\x1b[9mX\x1b[0mY");
    assert!(vt.cell(0, 0).strikeout);
    assert!(!vt.cell(0, 1).strikeout);
}

#[test]
fn bold_italic_sgr_combine_on_the_same_cell() {
    let mut vt = monkeyshell_vt::Vt::new(1, 10, tango_default_fg(), tango_default_bg());
    vt.feed(b"\x1b[1;3mX\x1b[0m");
    assert!(vt.cell(0, 0).bold);
    assert!(vt.cell(0, 0).italic);
}

#[test]
fn wide_char_marks_the_following_cell_as_a_spacer() {
    let mut vt = monkeyshell_vt::Vt::new(1, 10, tango_default_fg(), tango_default_bg());
    vt.feed("中A".as_bytes());
    assert_eq!(vt.cell(0, 0).c, '中');
    assert!(!vt.cell(0, 0).wide_spacer);
    assert!(vt.cell(0, 1).wide_spacer);
    assert_eq!(vt.cell(0, 2).c, 'A');
    assert!(!vt.cell(0, 2).wide_spacer);
}

#[test]
fn cursor_position_tracks_feed_and_newlines() {
    let mut vt = monkeyshell_vt::Vt::new(3, 10, tango_default_fg(), tango_default_bg());
    assert_eq!(vt.cursor_position(), Some((0, 0)));
    vt.feed(b"hi");
    assert_eq!(vt.cursor_position(), Some((0, 2)));
    vt.feed(b"\r\nrow1");
    assert_eq!(vt.cursor_position(), Some((1, 4)));
}

#[test]
fn set_default_colors_changes_how_named_fg_and_bg_resolve_on_the_next_cell_read() {
    let first_fg = monkeyshell_vt::Rgb {
        r: 0x11,
        g: 0x22,
        b: 0x33,
    };
    let first_bg = monkeyshell_vt::Rgb {
        r: 0xaa,
        g: 0xbb,
        b: 0xcc,
    };
    let mut vt = monkeyshell_vt::Vt::new(1, 5, first_fg, first_bg);
    vt.feed(b"hi");
    assert_eq!(vt.cell(0, 0).fg, first_fg);
    assert_eq!(vt.cell(0, 0).bg, first_bg);

    let second_fg = monkeyshell_vt::Rgb {
        r: 0xff,
        g: 0xff,
        b: 0xff,
    };
    let second_bg = monkeyshell_vt::Rgb {
        r: 0x28,
        g: 0x2c,
        b: 0x34,
    };
    vt.set_default_colors(second_fg, second_bg);
    assert_eq!(vt.cell(0, 0).fg, second_fg);
    assert_eq!(vt.cell(0, 0).bg, second_bg);
    assert_eq!(vt.cell(0, 1).fg, second_fg);
    assert_eq!(vt.cell(0, 1).bg, second_bg);
}

#[test]
fn resize_changes_grid_dimensions() {
    let mut vt = monkeyshell_vt::Vt::new(1, 2, tango_default_fg(), tango_default_bg());
    vt.feed(b"AB");
    assert_eq!(vt.cell(0, 0).c, 'A');
    vt.resize(3, 5);
    // Resized terminal still readable at the previous content's position.
    assert_eq!(vt.cell(0, 0).c, 'A');
    // And the newly available area doesn't panic and is blank.
    assert_eq!(vt.cell(2, 4).c, ' ');
}

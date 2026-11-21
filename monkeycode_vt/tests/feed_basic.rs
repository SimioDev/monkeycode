#[test]
fn feed_ansi_color_and_utf8() {
    let mut vt = monkeycode_vt::Vt::new(1, 10);
    vt.feed(b"A\x1b[31mB\x1b[0mC\xc3\xb1"); // 'A', 'B' rojo, 'C', 'ñ'
    assert_eq!(vt.cell(0, 0).c, 'A');
    assert_eq!(vt.cell(0, 1).c, 'B');
    // Tango palette red (Terminator/GNOME Terminal default), not a harsh 255/0/0.
    assert_eq!(
        vt.cell(0, 1).fg,
        monkeycode_vt::Rgb {
            r: 0xcc,
            g: 0x00,
            b: 0x00
        }
    );
    assert_eq!(vt.cell(0, 2).c, 'C');
    assert_eq!(vt.cell(0, 3).c, 'ñ');
}

#[test]
fn cell_out_of_range_returns_blank_default_instead_of_panicking() {
    let vt = monkeycode_vt::Vt::new(2, 2);
    let cell = vt.cell(100, 100);
    assert_eq!(cell.c, ' ');
    assert_eq!(cell, monkeycode_vt::Cell::default());
}

#[test]
fn resize_changes_grid_dimensions() {
    let mut vt = monkeycode_vt::Vt::new(1, 2);
    vt.feed(b"AB");
    assert_eq!(vt.cell(0, 0).c, 'A');
    vt.resize(3, 5);
    // Resized terminal still readable at the previous content's position.
    assert_eq!(vt.cell(0, 0).c, 'A');
    // And the newly available area doesn't panic and is blank.
    assert_eq!(vt.cell(2, 4).c, ' ');
}

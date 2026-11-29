use monkeyshell_renderer::Renderer;

#[test]
fn ascii_advance_widths_are_uniform_for_resolved_monospace_font() {
    let text: String = (0x21u8..=0x7Eu8).map(|b| b as char).collect();
    let widths = Renderer::measured_glyph_widths("monospace", 13.0, &text);

    assert_eq!(
        widths.len(),
        text.chars().count(),
        "expected one glyph per ASCII character"
    );

    let first = widths[0];
    assert!(first > 0.0, "advance width must be positive, got {first}");

    for (i, w) in widths.iter().enumerate() {
        assert!(
            (w - first).abs() < 0.01,
            "glyph {i} advance width {w} differs from first glyph's {first}; font is not being treated as monospace"
        );
    }
}

#[test]
fn measure_cell_size_matches_measured_advance_width() {
    let (cell_w, cell_h) = Renderer::measure_cell_size("monospace", 13.0);
    let widths = Renderer::measured_glyph_widths("monospace", 13.0, "M");

    assert_eq!(widths.len(), 1);
    assert!((cell_w - widths[0]).abs() < f32::EPSILON);
    assert_eq!(cell_h, 13.0 * 1.25);
}

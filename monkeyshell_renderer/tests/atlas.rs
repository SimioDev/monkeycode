#[test]
fn ascii_atlas_has_95_printable_glyphs() {
    let r = monkeyshell_renderer::Renderer::glyph_count_for_ascii_standalone("monospace", 13.0);
    assert_eq!(r, 95);
}

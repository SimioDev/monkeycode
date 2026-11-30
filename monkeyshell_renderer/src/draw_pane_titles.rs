use super::*;

pub fn pane_title_bar_height(cell_height: f32) -> f32 {
    (cell_height * 1.3).ceil()
}

pub fn pane_title_close_width(cell_width: f32) -> f32 {
    cell_width * 3.0
}

pub(crate) fn fit_title(text: &str, max_chars: usize) -> String {
    let count = text.chars().count();
    if count <= max_chars {
        return text.to_string();
    }
    match max_chars {
        0 => String::new(),
        1 => "…".to_string(),
        _ => {
            let mut kept: String = text.chars().take(max_chars - 1).collect();
            kept.push('…');
            kept
        }
    }
}

impl<'window> Renderer<'window> {
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn build_pane_titles_render(
        glyph_cache: &mut GlyphCache,
        font_system: &mut glyphon::FontSystem,
        swash_cache: &mut glyphon::SwashCache,
        metrics: glyphon::Metrics,
        attrs: &glyphon::Attrs,
        cell_width: f32,
        cell_height: f32,
        baseline: f32,
        premultiplied_alpha: bool,
        surface_width: f32,
        surface_height: f32,
        default_bg: monkeyshell_vt::Rgb,
        default_fg: monkeyshell_vt::Rgb,
        accent: monkeyshell_vt::Rgb,
        divider: monkeyshell_vt::Rgb,
        titles: &[PaneTitleView<'_>],
    ) -> (Vec<QuadInstance>, Vec<glyphon::CustomGlyph>) {
        let mut bg = Vec::new();
        let mut glyphs = Vec::new();
        let close_width = pane_title_close_width(cell_width);
        let text_padding = cell_width * 0.75;

        for title in titles {
            if title.width <= 0.0 || title.height <= 0.0 {
                continue;
            }
            let idle_background = Self::shade_rgb(default_bg, -8);
            let background = if title.focused {
                Self::blend_rgb(idle_background, accent, 0.35)
            } else {
                idle_background
            };
            let foreground = if title.focused {
                default_fg
            } else {
                Self::blend_rgb(default_fg, background, 0.45)
            };

            let (offset, size) =
                Self::pixel_rect_to_ndc(title.x, title.y, title.width, title.height, surface_width, surface_height);
            bg.push(QuadInstance {
                ndc_offset: offset,
                ndc_size: size,
                color: Self::rgb_to_color(background, 1.0, premultiplied_alpha),
            });
            for (x, y, w, h) in [
                (title.x + title.width - DIVIDER_THICKNESS_PX, title.y, DIVIDER_THICKNESS_PX, title.height),
                (title.x, title.y + title.height - DIVIDER_THICKNESS_PX, title.width, DIVIDER_THICKNESS_PX),
            ] {
                let (offset, size) = Self::pixel_rect_to_ndc(x, y, w, h, surface_width, surface_height);
                bg.push(QuadInstance {
                    ndc_offset: offset,
                    ndc_size: size,
                    color: Self::rgb_to_color(divider, 1.0, premultiplied_alpha),
                });
            }

            let text_top = title.y + (title.height - cell_height).max(0.0) / 2.0;
            let pen_baseline = text_top + baseline;
            let status = title.status.filter(|status| *status != monkeyshell_vt::AgentStatus::Idle);
            let dot = (title.height * 0.4).max(4.0);
            let dot_extent = if status.is_some() { dot + cell_width * 0.5 } else { 0.0 };
            let free = (title.width - text_padding * 2.0 - close_width).max(0.0);
            let fitted = fit_title(title.text, ((free - dot_extent).max(0.0) / cell_width).floor() as usize);
            let group_width = dot_extent + fitted.chars().count() as f32 * cell_width;
            let group_x = title.x + text_padding + ((free - group_width) / 2.0).max(0.0);
            if let Some(status) = status {
                let (offset, size) = Self::pixel_rect_to_ndc(
                    group_x,
                    title.y + (title.height - dot) / 2.0,
                    dot,
                    dot,
                    surface_width,
                    surface_height,
                );
                bg.push(QuadInstance {
                    ndc_offset: offset,
                    ndc_size: size,
                    color: Self::rgb_to_color(agent_status_color(status), 1.0, premultiplied_alpha),
                });
            }
            let label_x = group_x + dot_extent;
            let close_x = title.x + title.width - close_width + (close_width - cell_width) / 2.0;

            let runs = [(fitted.as_str(), label_x), ("×", close_x)];
            for (text, start_x) in runs {
                let mut pen_x = start_x;
                for c in text.chars() {
                    if let Some(id) = Self::glyph_id_for_char(
                        glyph_cache,
                        c,
                        font_system,
                        swash_cache,
                        metrics,
                        attrs,
                        f32::MAX,
                        f32::MAX,
                    ) && let Some(entry) = glyph_cache.entries.get(id as usize).and_then(|e| e.as_ref())
                    {
                        glyphs.push(glyphon::CustomGlyph {
                            id,
                            left: pen_x + entry.left as f32,
                            top: pen_baseline - entry.top as f32,
                            width: entry.width as f32,
                            height: entry.height as f32,
                            color: Some(glyphon::Color::rgb(foreground.r, foreground.g, foreground.b)),
                            snap_to_physical_pixel: true,
                            metadata: 0,
                        });
                    }
                    pen_x += cell_width;
                }
            }
        }

        (bg, glyphs)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn render(titles: &[PaneTitleView<'_>]) -> (Vec<QuadInstance>, Vec<glyphon::CustomGlyph>) {
        let mut font_system = glyphon::FontSystem::new();
        let metrics = glyphon::Metrics::new(16.0, 20.0);
        let attrs = glyphon::Attrs::new().family(Renderer::resolve_family("monospace"));
        let mut swash_cache = glyphon::SwashCache::new();
        let mut glyph_cache = GlyphCache::default();
        Renderer::build_pane_titles_render(
            &mut glyph_cache,
            &mut font_system,
            &mut swash_cache,
            metrics,
            &attrs,
            10.0,
            20.0,
            16.0,
            false,
            800.0,
            600.0,
            monkeyshell_vt::Rgb { r: 0, g: 0, b: 0 },
            monkeyshell_vt::Rgb { r: 255, g: 255, b: 255 },
            monkeyshell_vt::Rgb { r: 128, g: 128, b: 128 },
            monkeyshell_vt::Rgb { r: 60, g: 60, b: 60 },
            titles,
        )
    }

    fn title(text: &str, focused: bool, width: f32) -> PaneTitleView<'_> {
        PaneTitleView { x: 0.0, y: 40.0, width, height: 26.0, text, focused, status: None }
    }

    #[test]
    fn fit_title_keeps_short_text_and_ellipsizes_long_text_to_the_limit() {
        assert_eq!(fit_title("zsh", 10), "zsh");
        assert_eq!(fit_title("abcdefghij", 6), "abcde…");
        assert_eq!(fit_title("abcdefghij", 1), "…");
        assert_eq!(fit_title("abc", 0), "");
        assert_eq!(fit_title("áéíóúñ", 4), "áéí…");
    }

    #[test]
    fn a_title_bar_draws_a_background_two_separators_a_label_and_a_close_glyph() {
        let (bg, glyphs) = render(&[title("zsh", true, 300.0)]);
        assert_eq!(bg.len(), 3);
        assert_eq!(glyphs.len(), 4, "three label glyphs plus the close glyph");
    }

    #[test]
    fn every_title_bar_is_drawn_independently() {
        let (bg, _) = render(&[title("one", true, 300.0), title("two", false, 300.0)]);
        assert_eq!(bg.len(), 6);
    }

    #[test]
    fn the_focused_title_bar_is_visibly_different_from_an_idle_one() {
        let (focused, _) = render(&[title("a", true, 300.0)]);
        let (idle, _) = render(&[title("a", false, 300.0)]);
        assert_ne!(focused[0].color, idle[0].color);
    }

    #[test]
    fn a_long_title_is_truncated_so_it_never_reaches_the_close_button() {
        let long = "x".repeat(200);
        let (_, glyphs) = render(&[title(&long, false, 200.0)]);
        let close_left = 200.0 - pane_title_close_width(10.0);
        let label_glyphs: Vec<_> = glyphs.iter().filter(|glyph| glyph.left < close_left).collect();
        assert!(!label_glyphs.is_empty());
        let rightmost = label_glyphs.iter().map(|glyph| glyph.left + glyph.width).fold(0.0f32, f32::max);
        assert!(rightmost <= close_left + 1.0, "{rightmost} vs {close_left}");
    }

    #[test]
    fn an_agent_status_adds_a_colored_dot_and_pushes_the_label_right() {
        let plain = title("zsh", true, 300.0);
        let with_status = PaneTitleView { status: Some(monkeyshell_vt::AgentStatus::Working), ..title("zsh", true, 300.0) };
        let (plain_bg, plain_glyphs) = render(&[plain]);
        let (status_bg, status_glyphs) = render(&[with_status]);
        assert_eq!(status_bg.len(), plain_bg.len() + 1);
        assert!(status_glyphs[0].left > plain_glyphs[0].left);
        assert_eq!(status_glyphs.len(), plain_glyphs.len());
    }

    #[test]
    fn an_idle_agent_shows_no_dot_so_plain_shells_have_no_stray_square() {
        let idle = PaneTitleView { status: Some(monkeyshell_vt::AgentStatus::Idle), ..title("zsh", true, 300.0) };
        let (idle_bg, idle_glyphs) = render(&[idle]);
        let (plain_bg, plain_glyphs) = render(&[title("zsh", true, 300.0)]);
        assert_eq!(idle_bg.len(), plain_bg.len());
        assert_eq!(idle_glyphs[0].left, plain_glyphs[0].left);
    }

    #[test]
    fn different_agent_statuses_use_different_dot_colors() {
        let working = PaneTitleView { status: Some(monkeyshell_vt::AgentStatus::Working), ..title("a", false, 300.0) };
        let blocked = PaneTitleView { status: Some(monkeyshell_vt::AgentStatus::Blocked), ..title("a", false, 300.0) };
        let (a, _) = render(&[working]);
        let (b, _) = render(&[blocked]);
        assert_ne!(a[3].color, b[3].color);
    }

    #[test]
    fn a_short_title_is_centered_between_the_left_edge_and_the_close_button() {
        let (_, glyphs) = render(&[title("abcd", false, 400.0)]);
        let close_left = 400.0 - pane_title_close_width(10.0);
        let label: Vec<_> = glyphs.iter().filter(|glyph| glyph.left < close_left).collect();
        let first = label.first().unwrap();
        let last = label.last().unwrap();
        let middle = (first.left + last.left + last.width) / 2.0;
        assert!((middle - close_left / 2.0).abs() < 8.0, "{middle} vs {}", close_left / 2.0);
    }

    #[test]
    fn a_dot_and_label_are_centered_together_as_one_group() {
        let with_status = PaneTitleView { status: Some(monkeyshell_vt::AgentStatus::Working), ..title("abcd", false, 400.0) };
        let (bg, glyphs) = render(&[with_status]);
        let close_left = 400.0 - pane_title_close_width(10.0);
        let dot_x = (bg[3].ndc_offset[0] + 1.0) / 2.0 * 800.0;
        let last = glyphs.iter().filter(|glyph| glyph.left < close_left).next_back().unwrap();
        let group_middle = (dot_x + last.left + last.width) / 2.0;
        assert!((group_middle - close_left / 2.0).abs() < 8.0, "{group_middle} vs {}", close_left / 2.0);
    }

    #[test]
    fn an_empty_or_zero_size_title_bar_draws_nothing() {
        let (bg, glyphs) = render(&[title("x", true, 0.0)]);
        assert!(bg.is_empty() && glyphs.is_empty());
    }
}

use super::*;

impl<'window> Renderer<'window> {
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn build_tab_bar_render(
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
        tab_bar: &TabBarView<'_>,
    ) -> (Vec<QuadInstance>, Vec<glyphon::CustomGlyph>) {
        let mut bg = Vec::new();
        let mut glyphs = Vec::new();

        if tab_bar.width <= 0.0 || tab_bar.height <= 0.0 {
            return (bg, glyphs);
        }

        let bar_background = Self::shade_rgb(default_bg, -8);
        let button_background = Self::shade_rgb(default_bg, -16);
        let active_tab_background = Self::blend_rgb(default_bg, accent, 0.3);

        let (strip_offset, strip_size) = Self::pixel_rect_to_ndc(
            tab_bar.x,
            tab_bar.y,
            tab_bar.width,
            tab_bar.height,
            surface_width,
            surface_height,
        );
        bg.push(QuadInstance {
            ndc_offset: strip_offset,
            ndc_size: strip_size,
            color: Self::rgb_to_color(bar_background, 1.0, premultiplied_alpha),
        });

        let button_width = tab_bar.new_tab_button_width.max(0.0);
        if button_width > 0.0 {
            let (button_offset, button_size) = Self::pixel_rect_to_ndc(
                tab_bar.x,
                tab_bar.y,
                button_width,
                tab_bar.height,
                surface_width,
                surface_height,
            );
            bg.push(QuadInstance {
                ndc_offset: button_offset,
                ndc_size: button_size,
                color: Self::rgb_to_color(button_background, 1.0, premultiplied_alpha),
            });

            let text_top = tab_bar.y + (tab_bar.height - cell_height).max(0.0) / 2.0;
            let pen_y_baseline = text_top + baseline;
            let pen_x = tab_bar.x + (button_width - cell_width).max(0.0) / 2.0;
            if let Some(id) = Self::glyph_id_for_char(glyph_cache, '+', font_system, swash_cache, metrics, attrs, f32::MAX, f32::MAX)
                && let Some(entry) = glyph_cache.entries.get(id as usize).and_then(|e| e.as_ref())
            {
                glyphs.push(glyphon::CustomGlyph {
                    id,
                    left: pen_x + entry.left as f32,
                    top: pen_y_baseline - entry.top as f32,
                    width: entry.width as f32,
                    height: entry.height as f32,
                    color: Some(glyphon::Color::rgb(default_fg.r, default_fg.g, default_fg.b)),
                    snap_to_physical_pixel: true,
                    metadata: 0,
                });
            }
        }

        let text_padding = cell_width * 0.5;
        let close_button_width = tab_bar.close_button_width.max(0.0);
        let mut tab_x = tab_bar.x + button_width;

        for (i, label) in tab_bar.labels.iter().enumerate() {
            let tab_width = tab_bar.widths.get(i).copied().unwrap_or(0.0);

            if tab_bar.active == i {
                let (tab_offset, tab_size) = Self::pixel_rect_to_ndc(
                    tab_x,
                    tab_bar.y,
                    tab_width,
                    tab_bar.height,
                    surface_width,
                    surface_height,
                );
                bg.push(QuadInstance {
                    ndc_offset: tab_offset,
                    ndc_size: tab_size,
                    color: Self::rgb_to_color(active_tab_background, 1.0, premultiplied_alpha),
                });
            }

            let text_top = tab_bar.y + (tab_bar.height - cell_height).max(0.0) / 2.0;
            let pen_y_baseline = text_top + baseline;
            let tab_rect = (tab_x, tab_bar.y, tab_width, tab_bar.height);

            let btn_width = close_button_width.min(tab_width);
            let label_area_width = (tab_width - btn_width).max(0.0);
            let label_pixel_width = label.chars().count() as f32 * cell_width;
            let centered_start = tab_x + ((label_area_width - label_pixel_width) / 2.0).max(text_padding);
            let mut pen_x = centered_start;

            for c in label.chars() {
                if let Some(id) = Self::glyph_id_for_char(glyph_cache, c, font_system, swash_cache, metrics, attrs, f32::MAX, f32::MAX)
                    && let Some(entry) = glyph_cache.entries.get(id as usize).and_then(|e| e.as_ref())
                {
                    let glyph = glyphon::CustomGlyph {
                        id,
                        left: pen_x + entry.left as f32,
                        top: pen_y_baseline - entry.top as f32,
                        width: entry.width as f32,
                        height: entry.height as f32,
                        color: Some(glyphon::Color::rgb(default_fg.r, default_fg.g, default_fg.b)),
                        snap_to_physical_pixel: true,
                        metadata: 0,
                    };
                    if Self::rect_fully_within(Self::glyph_pixel_rect(&glyph), tab_rect) {
                        glyphs.push(glyph);
                    }
                }
                pen_x += cell_width;
            }

            if btn_width > 0.0 {
                let btn_x = tab_x + tab_width - btn_width;
                let pen_x = btn_x + (btn_width - cell_width).max(0.0) / 2.0;
                if let Some(id) =
                    Self::glyph_id_for_char(glyph_cache, '×', font_system, swash_cache, metrics, attrs, f32::MAX, f32::MAX)
                    && let Some(entry) = glyph_cache.entries.get(id as usize).and_then(|e| e.as_ref())
                {
                    let glyph = glyphon::CustomGlyph {
                        id,
                        left: pen_x + entry.left as f32,
                        top: pen_y_baseline - entry.top as f32,
                        width: entry.width as f32,
                        height: entry.height as f32,
                        color: Some(glyphon::Color::rgb(default_fg.r, default_fg.g, default_fg.b)),
                        snap_to_physical_pixel: true,
                        metadata: 0,
                    };
                    if Self::rect_fully_within(Self::glyph_pixel_rect(&glyph), tab_rect) {
                        glyphs.push(glyph);
                    }
                }
            }

            tab_x += tab_width;
        }

        (bg, glyphs)
    }
}

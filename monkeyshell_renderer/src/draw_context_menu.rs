use super::*;

impl<'window> Renderer<'window> {
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn build_context_menu_render(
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
        menu: &ContextMenuView<'_>,
    ) -> (Vec<QuadInstance>, Vec<glyphon::CustomGlyph>) {
        let mut bg = Vec::new();
        let mut glyphs = Vec::new();

        if menu.items.is_empty() || menu.item_height <= 0.0 || menu.width <= 0.0 {
            return (bg, glyphs);
        }

        let menu_background = Self::shade_rgb(default_bg, 10);
        let menu_border = Self::shade_rgb(default_bg, -20);
        let highlight_background = Self::blend_rgb(menu_background, accent, 0.3);

        let total_height = menu.item_height * menu.items.len() as f32;
        let (border_offset, border_size) =
            Self::pixel_rect_to_ndc(menu.x, menu.y, menu.width, total_height, surface_width, surface_height);
        bg.push(QuadInstance {
            ndc_offset: border_offset,
            ndc_size: border_size,
            color: Self::rgb_to_color(menu_border, 1.0, premultiplied_alpha),
        });

        let inner_x = menu.x + MENU_BORDER_THICKNESS_PX;
        let inner_y = menu.y + MENU_BORDER_THICKNESS_PX;
        let inner_width = (menu.width - MENU_BORDER_THICKNESS_PX * 2.0).max(0.0);
        let inner_height = (total_height - MENU_BORDER_THICKNESS_PX * 2.0).max(0.0);
        let (menu_offset, menu_size) =
            Self::pixel_rect_to_ndc(inner_x, inner_y, inner_width, inner_height, surface_width, surface_height);
        bg.push(QuadInstance {
            ndc_offset: menu_offset,
            ndc_size: menu_size,
            color: Self::rgb_to_color(menu_background, 1.0, premultiplied_alpha),
        });

        let text_padding = cell_width * 0.75;

        for (i, label) in menu.items.iter().enumerate() {
            let item_y = menu.y + menu.item_height * i as f32;

            if menu.highlighted == Some(i) {
                let (item_offset, item_size) = Self::pixel_rect_to_ndc(
                    menu.x,
                    item_y,
                    menu.width,
                    menu.item_height,
                    surface_width,
                    surface_height,
                );
                bg.push(QuadInstance {
                    ndc_offset: item_offset,
                    ndc_size: item_size,
                    color: Self::rgb_to_color(highlight_background, 1.0, premultiplied_alpha),
                });
            }

            if menu.separator_before == Some(i) && i > 0 {
                let (sep_offset, sep_size) = Self::pixel_rect_to_ndc(
                    menu.x,
                    item_y - DIVIDER_THICKNESS_PX / 2.0,
                    menu.width,
                    DIVIDER_THICKNESS_PX,
                    surface_width,
                    surface_height,
                );
                bg.push(QuadInstance {
                    ndc_offset: sep_offset,
                    ndc_size: sep_size,
                    color: Self::rgb_to_color(menu_border, 1.0, premultiplied_alpha),
                });
            }

            let text_top = item_y + (menu.item_height - cell_height).max(0.0) / 2.0;
            let pen_y_baseline = text_top + baseline;
            let mut pen_x = menu.x + text_padding;

            for c in label.chars() {
                if let Some(id) = Self::glyph_id_for_char(glyph_cache, c, font_system, swash_cache, metrics, attrs, f32::MAX, f32::MAX)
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
                pen_x += cell_width;
            }
        }

        (bg, glyphs)
    }


    pub(crate) fn menu_pixel_rect(menu: &ContextMenuView<'_>) -> Option<(f32, f32, f32, f32)> {
        if menu.items.is_empty() || menu.item_height <= 0.0 || menu.width <= 0.0 {
            return None;
        }
        let total_height = menu.item_height * menu.items.len() as f32;
        Some((menu.x, menu.y, menu.width, total_height))
    }
}

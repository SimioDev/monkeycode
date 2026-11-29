use super::*;

impl<'window> Renderer<'window> {
    pub(crate) fn box_drawing_alpha(c: char) -> f32 {
        match c {
            '\u{2591}' => 0.25,
            '\u{2592}' => 0.5,
            '\u{2593}' => 0.75,
            _ => 1.0,
        }
    }

    pub(crate) fn box_drawing_quads(c: char, cell_width: f32, cell_height: f32) -> Option<Vec<(f32, f32, f32, f32)>> {
        let stroke = (cell_width.min(cell_height) * 0.14).max(1.0);
        let half_stroke = stroke / 2.0;
        let cx = cell_width / 2.0;
        let cy = cell_height / 2.0;

        let h_full = (0.0, cy - half_stroke, cell_width, stroke);
        let v_full = (cx - half_stroke, 0.0, stroke, cell_height);
        let h_right = (cx, cy - half_stroke, cell_width - cx, stroke);
        let h_left = (0.0, cy - half_stroke, cx, stroke);
        let v_down = (cx - half_stroke, cy, stroke, cell_height - cy);
        let v_up = (cx - half_stroke, 0.0, stroke, cy);

        let ul = (0.0, 0.0, cx, cy);
        let ur = (cx, 0.0, cell_width - cx, cy);
        let ll = (0.0, cy, cx, cell_height - cy);
        let lr = (cx, cy, cell_width - cx, cell_height - cy);

        let double_gap = stroke * 1.2;
        let double_thin = (stroke * 0.6).max(1.0);
        let dh_top_y = cy - double_gap / 2.0 - double_thin;
        let dh_bot_y = cy + double_gap / 2.0;
        let dh_full = vec![(0.0, dh_top_y, cell_width, double_thin), (0.0, dh_bot_y, cell_width, double_thin)];
        let dh_left =
            vec![(0.0, dh_top_y, cx, double_thin), (0.0, dh_bot_y, cx, double_thin)];
        let dh_right = vec![
            (cx, dh_top_y, cell_width - cx, double_thin),
            (cx, dh_bot_y, cell_width - cx, double_thin),
        ];
        let dv_left_x = cx - double_gap / 2.0 - double_thin;
        let dv_right_x = cx + double_gap / 2.0;
        let dv_full = vec![
            (dv_left_x, 0.0, double_thin, cell_height),
            (dv_right_x, 0.0, double_thin, cell_height),
        ];
        let dv_up =
            vec![(dv_left_x, 0.0, double_thin, cy), (dv_right_x, 0.0, double_thin, cy)];
        let dv_down = vec![
            (dv_left_x, cy, double_thin, cell_height - cy),
            (dv_right_x, cy, double_thin, cell_height - cy),
        ];

        Some(match c {
            '\u{2500}' | '\u{2501}' => vec![h_full],
            '\u{2502}' | '\u{2503}' => vec![v_full],
            '\u{250C}' | '\u{250F}' | '\u{256D}' => vec![h_right, v_down],
            '\u{2510}' | '\u{2513}' | '\u{256E}' => vec![h_left, v_down],
            '\u{2514}' | '\u{2517}' | '\u{2570}' | '\u{23BF}' => vec![h_right, v_up],
            '\u{2518}' | '\u{251B}' | '\u{256F}' => vec![h_left, v_up],
            '\u{251C}' | '\u{2523}' => vec![v_full, h_right],
            '\u{2524}' | '\u{252B}' => vec![v_full, h_left],
            '\u{252C}' | '\u{2533}' => vec![h_full, v_down],
            '\u{2534}' | '\u{253B}' => vec![h_full, v_up],
            '\u{253C}' | '\u{254B}' => vec![h_full, v_full],
            '\u{2550}' => dh_full,
            '\u{2551}' => dv_full,
            '\u{2552}' => [vec![v_down], dh_right].concat(),
            '\u{2553}' => [vec![h_right], dv_down].concat(),
            '\u{2554}' => [dv_down, dh_right].concat(),
            '\u{2555}' => [vec![v_down], dh_left].concat(),
            '\u{2556}' => [vec![h_left], dv_down].concat(),
            '\u{2557}' => [dv_down, dh_left].concat(),
            '\u{2558}' => [vec![v_up], dh_right].concat(),
            '\u{2559}' => [vec![h_right], dv_up].concat(),
            '\u{255A}' => [dv_up, dh_right].concat(),
            '\u{255B}' => [vec![v_up], dh_left].concat(),
            '\u{255C}' => [vec![h_left], dv_up].concat(),
            '\u{255D}' => [dv_up, dh_left].concat(),
            '\u{255E}' => [vec![v_full], dh_right].concat(),
            '\u{255F}' => [vec![h_right], dv_full].concat(),
            '\u{2560}' => [dv_full, dh_right].concat(),
            '\u{2561}' => [vec![v_full], dh_left].concat(),
            '\u{2562}' => [vec![h_left], dv_full].concat(),
            '\u{2563}' => [dv_full, dh_left].concat(),
            '\u{2564}' => [vec![v_down], dh_full].concat(),
            '\u{2565}' => [vec![h_full], dv_down].concat(),
            '\u{2566}' => [dv_down, dh_full].concat(),
            '\u{2567}' => [vec![v_up], dh_full].concat(),
            '\u{2568}' => [vec![h_full], dv_up].concat(),
            '\u{2569}' => [dv_up, dh_full].concat(),
            '\u{256A}' => [vec![v_full], dh_full].concat(),
            '\u{256B}' => [vec![h_full], dv_full].concat(),
            '\u{256C}' => [dv_full, dh_full].concat(),
            '\u{2580}' => vec![(0.0, 0.0, cell_width, cy)],
            '\u{2581}'..='\u{2588}' => {
                let eighths = (c as u32 - 0x2580) as f32;
                let height = cell_height * eighths / 8.0;
                vec![(0.0, cell_height - height, cell_width, height)]
            }
            '\u{2589}'..='\u{258F}' => {
                let eighths = 8.0 - (c as u32 - 0x2588) as f32;
                vec![(0.0, 0.0, cell_width * eighths / 8.0, cell_height)]
            }
            '\u{2590}' => vec![(cell_width / 2.0, 0.0, cell_width / 2.0, cell_height)],
            '\u{2591}' | '\u{2592}' | '\u{2593}' => vec![(0.0, 0.0, cell_width, cell_height)],
            '\u{2594}' => vec![(0.0, 0.0, cell_width, cell_height / 8.0)],
            '\u{2595}' => vec![(cell_width * 7.0 / 8.0, 0.0, cell_width / 8.0, cell_height)],
            '\u{2596}' => vec![ll],
            '\u{2597}' => vec![lr],
            '\u{2598}' => vec![ul],
            '\u{2599}' => vec![ul, ll, lr],
            '\u{259A}' => vec![ul, lr],
            '\u{259B}' => vec![ul, ur, ll],
            '\u{259C}' => vec![ul, ur, lr],
            '\u{259D}' => vec![ur],
            '\u{259E}' => vec![ur, ll],
            '\u{259F}' => vec![ur, ll, lr],
            _ => return None,
        })
    }

    fn rasterize_char_at(
        c: char,
        font_system: &mut glyphon::FontSystem,
        swash_cache: &mut glyphon::SwashCache,
        metrics: glyphon::Metrics,
        attrs: &glyphon::Attrs,
    ) -> Option<CachedGlyph> {
        let mut buffer = glyphon::Buffer::new(font_system, metrics);
        let mut char_buf = [0u8; 4];
        let text: &str = c.encode_utf8(&mut char_buf);
        buffer.set_text(text, attrs, glyphon::Shaping::Basic, None);
        buffer.shape_until_scroll(font_system, false);

        let cache_key = {
            let run = buffer.layout_runs().next()?;
            let glyph = run.glyphs.first()?;
            if glyph.glyph_id == 0 {
                return None;
            }
            glyph.physical((0.0, 0.0), 1.0).cache_key
        };

        let image = swash_cache.get_image_uncached(font_system, cache_key)?;
        if image.placement.width == 0 || image.placement.height == 0 {
            return None;
        }

        let content_type = match image.content {
            glyphon::SwashContent::Color => glyphon::ContentType::Color,
            glyphon::SwashContent::Mask | glyphon::SwashContent::SubpixelMask => {
                glyphon::ContentType::Mask
            }
        };

        Some(CachedGlyph {
            width: image.placement.width as u16,
            height: image.placement.height as u16,
            left: image.placement.left,
            top: image.placement.top,
            content_type,
            data: image.data,
        })
    }

    const MIN_FALLBACK_FONT_SIZE_PX: f32 = 4.0;

    pub(crate) fn rasterize_char(
        c: char,
        font_system: &mut glyphon::FontSystem,
        swash_cache: &mut glyphon::SwashCache,
        metrics: glyphon::Metrics,
        attrs: &glyphon::Attrs,
        max_width: f32,
        max_height: f32,
    ) -> Option<CachedGlyph> {
        let glyph = Self::rasterize_char_at(c, font_system, swash_cache, metrics, attrs)?;
        if max_width <= 0.0 || max_height <= 0.0 {
            return Some(glyph);
        }
        let natural_width = glyph.width as f32;
        let natural_height = glyph.height as f32;
        if natural_width <= max_width && natural_height <= max_height {
            return Some(glyph);
        }

        let scale = (max_width / natural_width).min(max_height / natural_height);
        let shrunk_font_size = (metrics.font_size * scale).max(Self::MIN_FALLBACK_FONT_SIZE_PX);
        let shrunk_line_height =
            (metrics.line_height * scale).max(Self::MIN_FALLBACK_FONT_SIZE_PX);
        let shrunk_metrics = glyphon::Metrics::new(shrunk_font_size, shrunk_line_height);
        Self::rasterize_char_at(c, font_system, swash_cache, shrunk_metrics, attrs)
            .or(Some(glyph))
    }

    fn face_has_char(db: &glyphon::fontdb::Database, face_id: glyphon::fontdb::ID, c: char) -> bool {
        db.with_face_data(face_id, |data, face_index| {
            ttf_parser::Face::parse(data, face_index)
                .ok()
                .and_then(|face| face.glyph_index(c))
                .is_some()
        })
        .unwrap_or(false)
    }

    pub(crate) fn find_fallback_families_for_char(db: &glyphon::fontdb::Database, c: char) -> Vec<String> {
        let mut names: Vec<String> = db
            .faces()
            .filter(|face| Self::face_has_char(db, face.id, c))
            .filter_map(|face| face.families.first().map(|(name, _)| name.clone()))
            .collect();
        names.sort();
        names.dedup();
        names
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn glyph_id_for_char(
        glyph_cache: &mut GlyphCache,
        c: char,
        font_system: &mut glyphon::FontSystem,
        swash_cache: &mut glyphon::SwashCache,
        metrics: glyphon::Metrics,
        attrs: &glyphon::Attrs,
        max_width: f32,
        max_height: f32,
    ) -> Option<u16> {
        glyph_cache.tick += 1;
        let tick = glyph_cache.tick;
        let key: GlyphCacheKey = (c, attrs.weight, attrs.style, metrics.font_size.to_bits());

        if let Some(&id) = glyph_cache.by_char.get(&key) {
            glyph_cache.last_used[id as usize] = tick;
            return glyph_cache
                .entries
                .get(id as usize)
                .and_then(|entry| entry.as_ref())
                .map(|_| id);
        }

        let mut rasterized =
            Self::rasterize_char(c, font_system, swash_cache, metrics, attrs, max_width, max_height);

        if rasterized.is_none() {
            let families = glyph_cache
                .fallback_families_by_char
                .entry(c)
                .or_insert_with(|| Self::find_fallback_families_for_char(font_system.db(), c))
                .clone();
            for family_name in &families {
                let fallback_attrs = glyphon::Attrs::new()
                    .family(glyphon::Family::Name(family_name.as_str()))
                    .weight(attrs.weight)
                    .style(attrs.style);
                rasterized = Self::rasterize_char(
                    c,
                    font_system,
                    swash_cache,
                    metrics,
                    &fallback_attrs,
                    max_width,
                    max_height,
                );
                if rasterized.is_some() {
                    break;
                }
            }
        }

        let has_glyph = rasterized.is_some();

        let id = if glyph_cache.entries.len() < GLYPH_CACHE_CAPACITY {
            let id = glyph_cache.entries.len() as u16;
            glyph_cache.entries.push(rasterized);
            glyph_cache.entry_chars.push(key);
            glyph_cache.last_used.push(tick);
            id
        } else {
            let evict_id = glyph_cache
                .last_used
                .iter()
                .enumerate()
                .min_by_key(|&(_, &used)| used)
                .map(|(idx, _)| idx as u16)
                .unwrap_or(0);
            if let Some(evicted_key) = glyph_cache.entry_chars.get(evict_id as usize).copied() {
                glyph_cache.by_char.remove(&evicted_key);
            }
            glyph_cache.entries[evict_id as usize] = rasterized;
            glyph_cache.entry_chars[evict_id as usize] = key;
            glyph_cache.last_used[evict_id as usize] = tick;
            glyph_cache.evicted_this_pass = true;
            evict_id
        };

        glyph_cache.by_char.insert(key, id);
        has_glyph.then_some(id)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn build_row(
        glyph_cache: &mut GlyphCache,
        font_system: &mut glyphon::FontSystem,
        swash_cache: &mut glyphon::SwashCache,
        metrics: glyphon::Metrics,
        attrs: &glyphon::Attrs,
        cells: &[monkeyshell_vt::Cell],
        row: usize,
        cols: usize,
        cell_width: f32,
        cell_height: f32,
        baseline: f32,
        default_bg: monkeyshell_vt::Rgb,
        background_opacity: f32,
        premultiplied_alpha: bool,
        surface_width: f32,
        surface_height: f32,
        cursor: Option<(usize, monkeyshell_vt::CursorShape)>,
        origin_x: f32,
        origin_y: f32,
    ) -> RowRender {
        let mut row_render = RowRender::default();

        for col in 0..cols {
            let idx = row * cols + col;
            let cell = cells.get(idx).copied().unwrap_or_default();
            let cursor_shape_here = cursor.and_then(|(c, shape)| (c == col).then_some(shape));
            let is_block_cursor = cursor_shape_here == Some(monkeyshell_vt::CursorShape::Block);
            let source_fg = if cell.dim { Self::dim_color(cell.fg) } else { cell.fg };
            let (fg, bg) = if cell.inverse != is_block_cursor {
                (cell.bg, cell.fg)
            } else {
                (cell.fg, cell.bg)
            };
            let fg = if cell.dim { Self::dim_color(fg) } else { fg };
            let (fg, bg) = if cell.selected && !is_block_cursor {
                (bg, fg)
            } else {
                (fg, bg)
            };

            let x = origin_x + col as f32 * cell_width;
            let y = origin_y + row as f32 * cell_height;

            if is_block_cursor || cell.selected || bg != default_bg {
                let (ndc_offset, ndc_size) = Self::pixel_rect_to_ndc(
                    x,
                    y,
                    cell_width,
                    cell_height,
                    surface_width,
                    surface_height,
                );
                row_render.bg.push(QuadInstance {
                    ndc_offset,
                    ndc_size,
                    color: Self::rgb_to_color(bg, background_opacity, premultiplied_alpha),
                });
            }

            if cell.underline && !cell.hidden {
                let underline_thickness = (cell_height / 14.0).max(1.0).min(cell_height);
                let underline_y = y + cell_height - underline_thickness;
                let (ndc_offset, ndc_size) = Self::pixel_rect_to_ndc(
                    x,
                    underline_y,
                    cell_width,
                    underline_thickness,
                    surface_width,
                    surface_height,
                );
                row_render.bg.push(QuadInstance {
                    ndc_offset,
                    ndc_size,
                    color: Self::rgb_to_color(fg, 1.0, premultiplied_alpha),
                });
            }

            if cell.strikeout && !cell.hidden {
                let strikeout_thickness = (cell_height / 14.0).max(1.0).min(cell_height);
                let strikeout_y = y + (cell_height - strikeout_thickness) / 2.0;
                let (ndc_offset, ndc_size) = Self::pixel_rect_to_ndc(
                    x,
                    strikeout_y,
                    cell_width,
                    strikeout_thickness,
                    surface_width,
                    surface_height,
                );
                row_render.bg.push(QuadInstance {
                    ndc_offset,
                    ndc_size,
                    color: Self::rgb_to_color(fg, 1.0, premultiplied_alpha),
                });
            }

            match cursor_shape_here {
                Some(monkeyshell_vt::CursorShape::Beam) => {
                    let beam_width = (cell_width / 8.0).max(1.0).min(cell_width);
                    let (ndc_offset, ndc_size) = Self::pixel_rect_to_ndc(
                        x,
                        y,
                        beam_width,
                        cell_height,
                        surface_width,
                        surface_height,
                    );
                    row_render.bg.push(QuadInstance {
                        ndc_offset,
                        ndc_size,
                        color: Self::rgb_to_color(source_fg, 1.0, premultiplied_alpha),
                    });
                }
                Some(monkeyshell_vt::CursorShape::Underline) => {
                    let cursor_thickness = (cell_height / 14.0).max(1.0).min(cell_height);
                    let cursor_y = y + cell_height - cursor_thickness;
                    let (ndc_offset, ndc_size) = Self::pixel_rect_to_ndc(
                        x,
                        cursor_y,
                        cell_width,
                        cursor_thickness,
                        surface_width,
                        surface_height,
                    );
                    row_render.bg.push(QuadInstance {
                        ndc_offset,
                        ndc_size,
                        color: Self::rgb_to_color(source_fg, 1.0, premultiplied_alpha),
                    });
                }
                Some(monkeyshell_vt::CursorShape::HollowBlock) => {
                    let h_thickness = (cell_height / 14.0).max(1.0).min(cell_height);
                    let v_thickness = (cell_width / 14.0).max(1.0).min(cell_width);
                    let border_rects = [
                        (x, y, cell_width, h_thickness),
                        (x, y + cell_height - h_thickness, cell_width, h_thickness),
                        (x, y, v_thickness, cell_height),
                        (x + cell_width - v_thickness, y, v_thickness, cell_height),
                    ];
                    for (rx, ry, rw, rh) in border_rects {
                        let (ndc_offset, ndc_size) =
                            Self::pixel_rect_to_ndc(rx, ry, rw, rh, surface_width, surface_height);
                        row_render.bg.push(QuadInstance {
                            ndc_offset,
                            ndc_size,
                            color: Self::rgb_to_color(source_fg, 1.0, premultiplied_alpha),
                        });
                    }
                }
                Some(monkeyshell_vt::CursorShape::Block) | None => {}
            }

            if cell.wide_spacer || cell.hidden || cell.c == ' ' {
                continue;
            }

            let styled_attrs;
            let cell_attrs: &glyphon::Attrs = if cell.bold || cell.italic {
                let mut built = attrs.clone();
                if cell.bold {
                    built = built.weight(glyphon::Weight::BOLD);
                }
                if cell.italic {
                    built = built.style(glyphon::Style::Italic);
                }
                styled_attrs = built;
                &styled_attrs
            } else {
                attrs
            };

            if let Some(quads) = Self::box_drawing_quads(cell.c, cell_width, cell_height) {
                let alpha = Self::box_drawing_alpha(cell.c);
                for (qx, qy, qw, qh) in quads {
                    let (ndc_offset, ndc_size) = Self::pixel_rect_to_ndc(
                        x + qx,
                        y + qy,
                        qw,
                        qh,
                        surface_width,
                        surface_height,
                    );
                    row_render.bg.push(QuadInstance {
                        ndc_offset,
                        ndc_size,
                        color: Self::rgb_to_color(fg, alpha, premultiplied_alpha),
                    });
                }
                continue;
            }

            let available_width = if cells.get(idx + 1).is_some_and(|next| next.wide_spacer) {
                cell_width * 2.0
            } else {
                cell_width
            };

            if let Some(id) = Self::glyph_id_for_char(
                glyph_cache,
                cell.c,
                font_system,
                swash_cache,
                metrics,
                cell_attrs,
                available_width,
                cell_height,
            ) && let Some(entry) = glyph_cache.entries.get(id as usize).and_then(|e| e.as_ref())
            {
                let pen_x = x;
                let pen_y_baseline = y + baseline;
                row_render.glyphs.push(glyphon::CustomGlyph {
                    id,
                    left: pen_x + entry.left as f32,
                    top: pen_y_baseline - entry.top as f32,
                    width: entry.width as f32,
                    height: entry.height as f32,
                    color: Some(glyphon::Color::rgb(fg.r, fg.g, fg.b)),
                    snap_to_physical_pixel: true,
                    metadata: 0,
                });
            }
        }

        row_render
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn render_panel_into_cache(
        panel: &PanelView<'_>,
        cache: &mut PanelCache,
        surface_resized: bool,
        glyph_cache: &mut GlyphCache,
        font_system: &mut glyphon::FontSystem,
        swash_cache: &mut glyphon::SwashCache,
        metrics: glyphon::Metrics,
        attrs: &glyphon::Attrs,
        cell_width: f32,
        cell_height: f32,
        baseline: f32,
        default_bg: monkeyshell_vt::Rgb,
        background_opacity: f32,
        premultiplied_alpha: bool,
        surface_width: f32,
        surface_height: f32,
    ) {
        let rows_usize = panel.rows as usize;
        let cols_usize = panel.cols as usize;
        let cursor = panel
            .cursor
            .filter(|&(r, c, _)| (r as usize) < rows_usize && (c as usize) < cols_usize);
        let rect = (panel.x, panel.y, panel.width, panel.height);

        let panel_resized = surface_resized
            || cache.grid_size != (panel.rows, panel.cols)
            || cache.rect != rect
            || cache.pane_id != Some(panel.pane_id);
        if panel_resized {
            cache.rows = vec![RowRender::default(); rows_usize];
            cache.grid_size = (panel.rows, panel.cols);
            cache.rect = rect;
            cache.prev_cursor = None;
            cache.pane_id = Some(panel.pane_id);
        }

        let mut dirty_rows = vec![panel_resized; rows_usize];
        match &panel.damage {
            monkeyshell_vt::Damage::Full => {
                for dirty in dirty_rows.iter_mut() {
                    *dirty = true;
                }
            }
            monkeyshell_vt::Damage::Partial(ranges) => {
                for (row, _, _) in ranges {
                    if let Some(dirty) = dirty_rows.get_mut(*row as usize) {
                        *dirty = true;
                    }
                }
            }
        }

        if cursor != cache.prev_cursor {
            if let Some((row, _, _)) = cache.prev_cursor
                && let Some(dirty) = dirty_rows.get_mut(row as usize)
            {
                *dirty = true;
            }
            if let Some((row, _, _)) = cursor
                && let Some(dirty) = dirty_rows.get_mut(row as usize)
            {
                *dirty = true;
            }
        }
        cache.prev_cursor = cursor;

        let cursor_pos = cursor.map(|(row, col, _)| (row, col));
        let cursor_shape = cursor
            .map(|(_, _, shape)| shape)
            .unwrap_or(monkeyshell_vt::CursorShape::Block);

        Self::build_dirty_rows(
            &mut cache.rows,
            &dirty_rows,
            glyph_cache,
            font_system,
            swash_cache,
            metrics,
            attrs,
            panel.cells,
            cols_usize,
            cell_width,
            cell_height,
            baseline,
            default_bg,
            background_opacity,
            premultiplied_alpha,
            surface_width,
            surface_height,
            cursor_pos,
            cursor_shape,
            panel.x + CONTENT_PADDING_PX,
            panel.y + CONTENT_PADDING_PX,
        );
    }
}

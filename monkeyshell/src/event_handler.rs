use super::*;

impl ApplicationHandler for App {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.window.is_some() {
            return;
        }

        let window_attrs = Window::default_attributes()
            .with_title(DEFAULT_WINDOW_TITLE)
            .with_transparent(true)
            .with_window_icon(app_icon())
            .with_name("monkeyshell", "monkeyshell");
        let window = event_loop
            .create_window(window_attrs)
            .expect("failed to create window");

        self.scale_factor = window.scale_factor();
        self.cell_size = Renderer::measure_cell_size(
            &self.config.font_family,
            Renderer::physical_font_size(self.config.font_size, self.scale_factor),
        );
        self.chrome_cell_size = Renderer::measure_cell_size(
            &self.config.font_family,
            Renderer::physical_font_size(self.chrome_font_size, self.scale_factor),
        );
        for pane in self.panes.values_mut() {
            pane.font_size = self.config.font_size;
            pane.cell_size = self.cell_size;
        }

        let size = window.inner_size();
        self.handle_resize(size.width, size.height);

        // `Renderer` borrows the window for its wgpu surface. This process
        // creates exactly one window and keeps it for the whole program
        // lifetime (it exits via `event_loop.exit()`, never by dropping
        // the window early), so leaking it into a `&'static Window` is a
        // bounded, one-time trade: it turns the self-referential
        // Window+Renderer pair into two plain fields instead of needing
        // `Pin`/unsafe self-reference plumbing, at the cost of never
        // freeing this one allocation (reclaimed by the OS on exit anyway).
        let window: &'static Window = Box::leak(Box::new(window));

        match Renderer::new(window, &self.config, self.scale_factor) {
            Ok(renderer) => {
                self.renderer = Some(renderer);
                self.window = Some(window);
            }
            Err(err) => {
                eprintln!("monkeyshell: could not start the GPU renderer: {err}");
                eprintln!(
                    "monkeyshell: this usually means no compatible GPU/Vulkan driver was found."
                );
                event_loop.exit();
            }
        }
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, _id: WindowId, event: WindowEvent) {
        if self.preferences_open {
            let mut consumed = false;
            if let Some(window) = self.window
                && let Some(renderer) = self.renderer.as_mut()
            {
                consumed = renderer.egui_on_window_event(window, &event);
            }
            self.preferences_dirty = true;
            if !consumed && matches!(event, WindowEvent::MouseInput { state: ElementState::Pressed, .. }) {
                self.close_preferences();
            }
            match event {
                WindowEvent::CloseRequested
                | WindowEvent::Resized(_)
                | WindowEvent::RedrawRequested
                | WindowEvent::ScaleFactorChanged { .. }
                | WindowEvent::ModifiersChanged(_) => {}
                _ => return,
            }
        }
        if self.search_open {
            if let Some(window) = self.window
                && let Some(renderer) = self.renderer.as_mut()
            {
                renderer.egui_on_window_event(window, &event);
            }
            self.search_dirty = true;
            match event {
                WindowEvent::CloseRequested
                | WindowEvent::Resized(_)
                | WindowEvent::RedrawRequested
                | WindowEvent::ScaleFactorChanged { .. }
                | WindowEvent::ModifiersChanged(_) => {}
                _ => return,
            }
        }
        if self.pending_close.is_some() {
            if let Some(window) = self.window
                && let Some(renderer) = self.renderer.as_mut()
            {
                renderer.egui_on_window_event(window, &event);
            }
            self.pending_close_dirty = true;
            match event {
                WindowEvent::CloseRequested
                | WindowEvent::Resized(_)
                | WindowEvent::RedrawRequested
                | WindowEvent::ScaleFactorChanged { .. }
                | WindowEvent::ModifiersChanged(_) => {}
                _ => return,
            }
        }
        if self.claude_open {
            let mut consumed = false;
            if let Some(window) = self.window
                && let Some(renderer) = self.renderer.as_mut()
            {
                consumed = renderer.egui_on_window_event(window, &event);
            }
            self.claude_dirty = true;
            if let WindowEvent::KeyboardInput { event: key_event, .. } = &event
                && key_event.state == ElementState::Pressed
                && matches!(key_event.logical_key, Key::Named(NamedKey::Escape))
            {
                self.close_claude_panel();
                return;
            }
            if consumed {
                return;
            }
        }
        if self.tab_rename_open {
            if let Some(window) = self.window
                && let Some(renderer) = self.renderer.as_mut()
            {
                renderer.egui_on_window_event(window, &event);
            }
            self.tab_rename_dirty = true;
            match event {
                WindowEvent::CloseRequested
                | WindowEvent::Resized(_)
                | WindowEvent::RedrawRequested
                | WindowEvent::ScaleFactorChanged { .. }
                | WindowEvent::ModifiersChanged(_) => {}
                _ => return,
            }
        }
        match event {
            WindowEvent::CloseRequested => self.request_quit(),
            WindowEvent::DroppedFile(path) => self.import_plugin(&path),
            WindowEvent::Resized(size) => self.handle_resize(size.width, size.height),
            WindowEvent::RedrawRequested => self.redraw(),
            WindowEvent::ModifiersChanged(modifiers) => {
                self.modifiers = modifiers.state();
                let (x, y) = self.mouse_pos;
                self.update_hovered_url(x, y);
            }
            WindowEvent::ScaleFactorChanged { scale_factor, .. } => {
                self.scale_factor = scale_factor;
                if let Some(renderer) = self.renderer.as_mut() {
                    renderer.set_scale_factor(self.scale_factor);
                }
                self.cell_size = Renderer::measure_cell_size(
                    &self.config.font_family,
                    Renderer::physical_font_size(self.config.font_size, self.scale_factor),
                );
                self.chrome_cell_size = Renderer::measure_cell_size(
                    &self.config.font_family,
                    Renderer::physical_font_size(self.chrome_font_size, self.scale_factor),
                );
                if let Some(window) = self.window.as_ref() {
                    let size = window.inner_size();
                    self.handle_resize(size.width, size.height);
                }
            }
            WindowEvent::Focused(focused) => {
                self.window_focused = focused;
                if let Some(pane_id) = self.tabs.get(self.active_tab).map(|tab| tab.focused)
                    && let Some(pane) = self.panes.get_mut(&pane_id)
                    && pane.vt.focus_reporting_active()
                {
                    let bytes: &[u8] = if focused { b"\x1b[I" } else { b"\x1b[O" };
                    pane.queue_write(bytes);
                }
                if let Some(window) = self.window.as_ref() {
                    window.request_redraw();
                }
            }
            WindowEvent::MouseWheel { delta, .. } => {
                let (x, y) = self.mouse_pos;
                let Some(pane_id) = self.pane_id_under_or_focused(x, y) else {
                    return;
                };
                if self.modifiers.control_key() {
                    self.zoom_pane_font_with_wheel(pane_id, delta);
                    return;
                }
                let content_origin = self.window.as_ref().and_then(|w| {
                    let size = w.inner_size();
                    self.pane_content_origin(pane_id, size.width as f32, size.height as f32)
                });
                let modifiers = self.modifiers;
                let Some(pane) = self.panes.get_mut(&pane_id) else {
                    return;
                };
                let cell_size = pane.cell_size;
                let lines = accumulate_scroll_lines(&mut pane.scroll_accumulator, delta, cell_size.1);
                if lines == 0 {
                    return;
                }
                if !modifiers.shift_key()
                    && pane.vt.mouse_reporting_active()
                    && let Some((origin_x, origin_y)) = content_origin
                {
                    let (row, col, _) =
                        pixel_to_cell(x - origin_x, y - origin_y, cell_size, pane.rows, pane.cols);
                    if let Some(bytes) =
                        wheel_report_bytes(pane.vt.sgr_mouse_mode_active(), lines > 0, col, row, modifiers)
                    {
                        for _ in 0..lines.unsigned_abs() {
                            pane.queue_write(&bytes);
                        }
                    }
                    return;
                }
                if pane.vt.alt_screen_active() {
                    let bytes: &[u8] = if lines > 0 { b"\x1b[A" } else { b"\x1b[B" };
                    for _ in 0..lines.unsigned_abs() {
                        pane.queue_write(bytes);
                    }
                } else {
                    pane.vt.scroll(Scroll::Delta(lines));
                    self.scroll_dirty = true;
                }
            }
            WindowEvent::CursorMoved { position, .. } => {
                self.mouse_pos = (position.x, position.y);
                self.update_hovered_url(position.x, position.y);
                self.update_divider_cursor(position.x, position.y);
                if self.divider_drag.is_some() {
                    self.drag_divider(position.x, position.y);
                } else if let Some(dragging_index) = self.dragging_tab {
                    self.handle_tab_drag(dragging_index, position.x, position.y);
                } else if let Some(menu) = self.context_menu.as_mut() {
                    let hovered = context_menu_hit_test(
                        menu.x,
                        menu.y,
                        menu.item_width,
                        menu.item_height,
                        menu.actions.len(),
                        position.x,
                        position.y,
                    );
                    if hovered != menu.hovered {
                        menu.hovered = hovered;
                        self.context_menu_dirty = true;
                    }
                } else if let Some(window_size) = self.window.as_ref().map(|w| w.inner_size())
                    && let Some(pane_id) = self.tabs.get(self.active_tab).map(|tab| tab.focused)
                    && let Some((origin_x, origin_y)) =
                        self.pane_content_origin(pane_id, window_size.width as f32, window_size.height as f32)
                    && let Some(pane) = self.panes.get_mut(&pane_id)
                    && (pane.mouse_button_down
                        || pane.reporting_mouse_button.is_some()
                        || pane.vt.mouse_any_motion_active())
                {
                    let (row, col, edge) = pixel_to_cell(
                        position.x - origin_x,
                        position.y - origin_y,
                        pane.cell_size,
                        pane.rows,
                        pane.cols,
                    );
                    let motion_button = pane
                        .reporting_mouse_button
                        .filter(|_| pane.vt.mouse_drag_reporting_active())
                        .or_else(|| pane.vt.mouse_any_motion_active().then_some(3));
                    if let Some(button_code) = motion_button {
                        if pane.last_reported_mouse_cell != Some((row, col)) {
                            pane.last_reported_mouse_cell = Some((row, col));
                            if let Some(bytes) = mouse_report_bytes(
                                pane.vt.sgr_mouse_mode_active(),
                                button_code,
                                MouseReportKind::Motion,
                                col,
                                row,
                                self.modifiers,
                            ) {
                                pane.queue_write(&bytes);
                            }
                        }
                    } else if pane.mouse_button_down {
                        pane.vt.update_selection(row, col, edge);
                        self.selection_dirty = true;
                    }
                }
            }
            WindowEvent::MouseInput { state, button, .. } => {
                let (x, y) = self.mouse_pos;
                let over_chrome =
                    self.context_menu.is_some() || y < tab_bar_height(self.chrome_cell_size.1) as f64;
                if button == MouseButton::Left {
                    if state == ElementState::Released && self.finish_title_drag(x, y) {
                        return;
                    }
                    if state == ElementState::Pressed
                        && !over_chrome
                        && let Some(hit) = self.pane_title_hit(x, y)
                    {
                        self.press_pane_title(event_loop, hit);
                        return;
                    }
                    if state == ElementState::Released && self.end_divider_drag() {
                        return;
                    }
                    if state == ElementState::Pressed && !over_chrome && self.begin_divider_drag(x, y) {
                        return;
                    }
                }
                if !over_chrome {
                    let pressed = state == ElementState::Pressed;
                    if pressed {
                        self.focus_pane_at(x, y);
                    }
                    if !self.modifiers.shift_key()
                        && !self.modifiers.control_key()
                        && let Some(button_code) = mouse_report_button_code(button)
                        && let Some(pane_id) = if pressed {
                            self.tabs.get(self.active_tab).map(|tab| tab.focused)
                        } else {
                            self.pane_with_mouse_button_held(button_code)
                                .or_else(|| self.tabs.get(self.active_tab).map(|tab| tab.focused))
                        }
                        && self.send_mouse_button_report(pane_id, button_code, pressed)
                    {
                        return;
                    }
                }
                match button {
                MouseButton::Left => {
                    if state == ElementState::Released {
                        self.dragging_tab = None;
                    }
                    if self.context_menu.is_some() {
                        if state == ElementState::Pressed {
                            let (x, y) = self.mouse_pos;
                            self.handle_context_menu_click(event_loop, x, y);
                        }
                        return;
                    }
                    let (x, y) = self.mouse_pos;
                    if state == ElementState::Pressed && y < tab_bar_height(self.chrome_cell_size.1) as f64 {
                        self.handle_tab_bar_click(x, y);
                        return;
                    }
                    let Some(window_size) = self.window.as_ref().map(|w| w.inner_size()) else {
                        return;
                    };
                    let Some(pane_id) = (if state == ElementState::Pressed {
                        self.tabs.get(self.active_tab).map(|tab| tab.focused)
                    } else {
                        self.pane_with_local_selection_held()
                            .or_else(|| self.tabs.get(self.active_tab).map(|tab| tab.focused))
                    }) else {
                        return;
                    };
                    let Some((origin_x, origin_y)) =
                        self.pane_content_origin(pane_id, window_size.width as f32, window_size.height as f32)
                    else {
                        return;
                    };
                    let Some(pane) = self.panes.get_mut(&pane_id) else {
                        return;
                    };
                    match state {
                        ElementState::Pressed => {
                            let (row, col, edge) = pixel_to_cell(
                                x - origin_x,
                                y - origin_y,
                                pane.cell_size,
                                pane.rows,
                                pane.cols,
                            );
                            if self.modifiers.control_key() {
                                if let Some(url) =
                                    ctrl_click_url_to_open(self.config.features.clickable_urls, pane.vt.url_at(row, col))
                                {
                                    open_url_in_browser(&url);
                                }
                                return;
                            }
                            if self.modifiers.shift_key() && pane.vt.has_selection() {
                                pane.vt.update_selection(row, col, edge);
                            } else {
                                let now = Instant::now();
                                let count = next_click_count(pane.last_click, now, x, y);
                                pane.last_click = Some((now, x, y, count));
                                let kind = selection_kind_for_click(count, self.modifiers.alt_key());
                                pane.vt.start_selection(kind, row, col, edge);
                            }
                            pane.mouse_button_down = true;
                            self.selection_dirty = true;
                        }
                        ElementState::Released => {
                            if !pane.mouse_button_down {
                                return;
                            }
                            pane.mouse_button_down = false;
                            match pane.vt.selected_text() {
                                Some(text) if !text.is_empty() => {
                                    copy_to_clipboard(&mut self.clipboard, &text);
                                    copy_to_primary(&mut self.clipboard, &text);
                                }
                                _ => pane.vt.clear_selection(),
                            }
                            self.selection_dirty = true;
                        }
                    }
                }
                MouseButton::Middle if state == ElementState::Pressed => {
                    if self.mouse_pos.1 < tab_bar_height(self.chrome_cell_size.1) as f64 {
                        let (x, y) = self.mouse_pos;
                        self.close_tab_at(x, y);
                        return;
                    }
                    self.paste_primary_into_focused();
                }
                MouseButton::Right if state == ElementState::Pressed => {
                    if self.mouse_pos.1 < tab_bar_height(self.chrome_cell_size.1) as f64 {
                        let (x, y) = self.mouse_pos;
                        self.open_tab_context_menu_at(x, y);
                        return;
                    }
                    let Some(pane_id) = self.tabs.get(self.active_tab).map(|tab| tab.focused) else {
                        return;
                    };
                    let Some(pane) = self.panes.get_mut(&pane_id) else {
                        return;
                    };
                    if pane.mouse_button_down {
                        pane.mouse_button_down = false;
                        pane.vt.clear_selection();
                        pane.last_click = None;
                        self.selection_dirty = true;
                    }
                    let has_selection = pane.vt.has_selection();
                    let (x, y) = self.mouse_pos;
                    let (window_width, window_height) = self
                        .window
                        .as_ref()
                        .map(|window| {
                            let size = window.inner_size();
                            (size.width as f32, size.height as f32)
                        })
                        .unwrap_or((f32::MAX, f32::MAX));
                    open_or_reposition_context_menu(
                        &mut self.context_menu,
                        x,
                        y,
                        has_selection,
                        self.chrome_cell_size.0,
                        self.chrome_cell_size.1,
                        window_width,
                        window_height,
                    );
                    if let Some(link) = self.link_at(x, y)
                        && let Some(menu) = self.context_menu.as_mut()
                    {
                        attach_link_to_menu(
                            menu,
                            link,
                            x,
                            y,
                            self.chrome_cell_size.0,
                            self.chrome_cell_size.1,
                            window_width,
                            window_height,
                        );
                    }
                    let plugin_entries = self.plugin_menu_entries();
                    if let Some(menu) = self.context_menu.as_mut() {
                        attach_plugin_actions(
                            menu,
                            plugin_entries,
                            x,
                            y,
                            self.chrome_cell_size.0,
                            self.chrome_cell_size.1,
                            window_width,
                            window_height,
                        );
                    }
                    self.context_menu_dirty = true;
                }
                _ => {}
                }
            }
            WindowEvent::Touch(touch) => {
                self.mouse_pos = (touch.location.x, touch.location.y);
                self.touch_device_id = Some(touch.device_id);
                let device_id = touch.device_id;
                match touch.phase {
                    TouchPhase::Started => {
                        self.touch_tracker.begin(touch.id, (touch.location.x, touch.location.y), Instant::now());
                        if self.touch_tracker.finger_count() >= 2 {
                            if self.touch_pressed {
                                self.touch_pressed = false;
                                self.window_event(
                                    event_loop,
                                    _id,
                                    WindowEvent::MouseInput {
                                        device_id,
                                        state: ElementState::Released,
                                        button: MouseButton::Left,
                                    },
                                );
                            }
                            self.touch_scrolling = true;
                        } else {
                            self.touch_pressed = true;
                            self.window_event(
                                event_loop,
                                _id,
                                WindowEvent::MouseInput {
                                    device_id,
                                    state: ElementState::Pressed,
                                    button: MouseButton::Left,
                                },
                            );
                        }
                    }
                    TouchPhase::Moved => {
                        let dy = self.touch_tracker.moved(touch.id, (touch.location.x, touch.location.y));
                        if self.touch_scrolling {
                            let pinch = self.touch_tracker.pinch_distance_delta();
                            if pinch.abs() >= 1.0 && pinch.abs() > dy.abs() * 1.5 {
                                if let Some(midpoint) = self.touch_tracker.midpoint() {
                                    self.apply_pinch(pinch, midpoint);
                                }
                            } else if dy != 0.0 {
                                self.window_event(
                                    event_loop,
                                    _id,
                                    WindowEvent::MouseWheel {
                                        device_id,
                                        delta: MouseScrollDelta::PixelDelta(winit::dpi::PhysicalPosition::new(0.0, dy)),
                                        phase: TouchPhase::Moved,
                                    },
                                );
                            }
                        } else if self.touch_pressed {
                            self.window_event(
                                event_loop,
                                _id,
                                WindowEvent::CursorMoved { device_id, position: touch.location },
                            );
                        }
                    }
                    TouchPhase::Ended | TouchPhase::Cancelled => {
                        self.touch_tracker.end(touch.id);
                        if self.touch_tracker.finger_count() == 0 {
                            self.touch_scrolling = false;
                            self.touch_pinch_accumulator = 0.0;
                        }
                        if self.touch_pressed {
                            self.touch_pressed = false;
                            self.window_event(
                                event_loop,
                                _id,
                                WindowEvent::MouseInput {
                                    device_id,
                                    state: ElementState::Released,
                                    button: MouseButton::Left,
                                },
                            );
                        }
                    }
                }
            }
            WindowEvent::KeyboardInput { event, .. } => {
                if event.state != ElementState::Pressed {
                    self.handle_key_release(&event);
                    return;
                }
                if self.context_menu.is_some() {
                    if let Key::Named(NamedKey::Escape) = event.logical_key {
                        self.context_menu = None;
                        self.context_menu_dirty = true;
                    }
                    return;
                }
                let Some(pane_id) = self.tabs.get(self.active_tab).map(|tab| tab.focused) else {
                    return;
                };
                let Some(pane) = self.panes.get_mut(&pane_id) else {
                    return;
                };
                if let Some(combo) = key_combo_from_event(self.modifiers, &event.logical_key)
                    && let Some(action) = self.config.keybindings.action_for(&combo)
                {
                    match action {
                        KeyAction::CopySelection => {
                            if let Some(text) = pane.vt.selected_text().filter(|t| !t.is_empty()) {
                                copy_to_clipboard(&mut self.clipboard, &text);
                            }
                        }
                        KeyAction::PasteClipboard => {
                            if let Some(text) = read_clipboard(&mut self.clipboard) {
                                if pane.vt.has_selection() {
                                    pane.vt.clear_selection();
                                    self.selection_dirty = true;
                                }
                                if pane.vt.is_scrolled_back() {
                                    pane.vt.scroll(Scroll::Bottom);
                                    self.scroll_dirty = true;
                                }
                                let payload = paste_payload(pane.vt.bracketed_paste_active(), &text);
                                pane.queue_write(&payload);
                            }
                        }
                        KeyAction::ClosePane => self.request_close_focused_pane(event_loop),
                        KeyAction::OpenPreferences => self.open_preferences(),
                        KeyAction::SplitVertical => self.split_focused(layout::Orientation::Vertical),
                        KeyAction::SplitHorizontal => {
                            self.split_focused(layout::Orientation::Horizontal)
                        }
                        KeyAction::ToggleZoom => self.toggle_zoom_focused(),
                        KeyAction::NewTab => self.new_tab(),
                        KeyAction::ToggleBroadcast => self.cycle_broadcast_mode(),
                        KeyAction::ToggleBroadcastGroupMember => {
                            self.toggle_broadcast_group_member(pane_id)
                        }
                        KeyAction::OpenSearch => self.open_search(),
                        KeyAction::NextTab => self.switch_tab_relative(1),
                        KeyAction::PrevTab => self.switch_tab_relative(-1),
                        KeyAction::RenameTab => self.rename_active_tab(),
                        KeyAction::MoveTabLeft => self.move_active_tab(-1),
                        KeyAction::MoveTabRight => self.move_active_tab(1),
                        KeyAction::ClearScrollback => self.clear_focused_scrollback(),
                        KeyAction::SelectAll => self.select_all_in_focused(),
                        KeyAction::ZoomIn => {
                            self.zoom_focused_pane_by(1.0);
                        }
                        KeyAction::ZoomOut => {
                            self.zoom_focused_pane_by(-1.0);
                        }
                        KeyAction::ZoomReset => {
                            self.reset_focused_pane_zoom();
                        }
                        KeyAction::AskClaude => self.ask_claude(),
                    }
                    return;
                }
                if self.modifiers.alt_key()
                    && !self.modifiers.control_key()
                    && !self.modifiers.shift_key()
                    && let Key::Character(text) = &event.logical_key
                    && let Some(number) = text.chars().next().and_then(|c| c.to_digit(10))
                    && (1..=9).contains(&number)
                {
                    self.switch_to_tab_number(number as usize);
                    return;
                }
                if self.modifiers.alt_key()
                    && !self.modifiers.control_key()
                    && !self.modifiers.shift_key()
                    && let Key::Named(named) = &event.logical_key
                    && let Some(direction) = alt_arrow_direction(named)
                {
                    self.navigate_focus(direction);
                    return;
                }
                if self.modifiers.control_key()
                    && self.modifiers.shift_key()
                    && !self.modifiers.alt_key()
                    && let Key::Named(named) = &event.logical_key
                    && let Some(direction) = alt_arrow_direction(named)
                {
                    self.resize_focused_pane(direction);
                    return;
                }
                if self.modifiers.alt_key()
                    && self.modifiers.shift_key()
                    && !self.modifiers.control_key()
                    && let Key::Named(named) = &event.logical_key
                    && let Some(direction) = alt_arrow_direction(named)
                {
                    self.swap_focused_pane(direction);
                    return;
                }
                if self.modifiers.shift_key()
                    && let Key::Named(named) = &event.logical_key
                    && let Some(scroll) = shift_scroll_shortcut(named)
                {
                    pane.vt.scroll(scroll);
                    self.scroll_dirty = true;
                    return;
                }
                let kitty_flags = pane.vt.kitty_flags();
                let app_cursor_keys = pane.vt.application_cursor_keys_active();
                let bytes = if kitty_flags != 0 {
                    let event_type = if event.repeat {
                        KittyEventType::Repeat
                    } else {
                        KittyEventType::Press
                    };
                    kitty_key_event_to_bytes(&event, self.modifiers, kitty_flags, event_type)
                        .or_else(|| key_event_to_bytes(&event, app_cursor_keys))
                } else {
                    key_event_to_bytes(&event, app_cursor_keys)
                };
                if let Some(bytes) = bytes {
                    if pane.vt.has_selection() {
                        pane.vt.clear_selection();
                        self.selection_dirty = true;
                    }
                    if pane.vt.is_scrolled_back() {
                        pane.vt.scroll(Scroll::Bottom);
                        self.scroll_dirty = true;
                    }
                    if self.broadcast_mode != BroadcastMode::Off {
                        self.write_to_tab_panes(&bytes);
                    } else {
                        pane.queue_write(&bytes);
                    }
                }
            }
            _ => {}
        }
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        self.drain_control_requests();
        if self.quit_requested {
            event_loop.exit();
            return;
        }
        // Pump the PTY even when no window event arrived this tick, so
        // shell output shows up continuously rather than only on input.
        let pty_dirty = self.pump_pty();
        self.reap_exited_panes();
        self.broadcast_control_events();
        if self.tabs.is_empty() {
            event_loop.exit();
            return;
        }
        if let Some((x, y)) = self.touch_tracker.take_long_press(Instant::now())
            && let Some(device_id) = self.touch_device_id
            && let Some(window_id) = self.window.map(|w| w.id())
        {
            self.mouse_pos = (x, y);
            if self.touch_pressed {
                self.touch_pressed = false;
                self.window_event(
                    event_loop,
                    window_id,
                    WindowEvent::MouseInput { device_id, state: ElementState::Released, button: MouseButton::Left },
                );
            }
            for state in [ElementState::Pressed, ElementState::Released] {
                self.window_event(
                    event_loop,
                    window_id,
                    WindowEvent::MouseInput { device_id, state, button: MouseButton::Right },
                );
            }
        }
        let autoscrolled = self.tick_selection_autoscroll();
        let resize_dirty = std::mem::take(&mut self.resize_dirty);
        let scroll_dirty = std::mem::take(&mut self.scroll_dirty);
        let selection_dirty = std::mem::take(&mut self.selection_dirty) || autoscrolled;
        let context_menu_dirty = std::mem::take(&mut self.context_menu_dirty);
        let preferences_dirty = std::mem::take(&mut self.preferences_dirty);
        let search_dirty = std::mem::take(&mut self.search_dirty);
        let tab_rename_dirty = std::mem::take(&mut self.tab_rename_dirty);
        let pending_close_dirty = std::mem::take(&mut self.pending_close_dirty);
        let claude_polled = self.poll_claude();
        let claude_dirty = std::mem::take(&mut self.claude_dirty) || claude_polled;
        let layout_dirty = std::mem::take(&mut self.layout_dirty);
        let now = Instant::now();
        let bell_flash_pending = self
            .panes
            .values()
            .any(|pane| pane.bell_flash_started.is_some_and(|started| bell_flash_active(started, now)));
        if (pty_dirty
            || resize_dirty
            || scroll_dirty
            || selection_dirty
            || context_menu_dirty
            || preferences_dirty
            || search_dirty
            || tab_rename_dirty
            || pending_close_dirty
            || claude_dirty
            || layout_dirty
            || bell_flash_pending)
            && let Some(window) = self.window.as_ref()
        {
            window.request_redraw();
        }
        event_loop.set_control_flow(ControlFlow::WaitUntil(
            Instant::now() + Duration::from_millis(WAIT_MS),
        ));
    }
}

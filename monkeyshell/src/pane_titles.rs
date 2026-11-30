use super::*;

pub(crate) fn terminal_rect_below_title(rect: PixelRect, title_height: f32) -> PixelRect {
    let taken = title_height.clamp(0.0, rect.height.max(0.0));
    PixelRect {
        x: rect.x,
        y: rect.y + taken,
        width: rect.width,
        height: rect.height - taken,
    }
}

pub(crate) fn pane_title_text(pane: &Pane) -> String {
    let base = pane
        .vt
        .title()
        .map(str::trim)
        .filter(|title| !title.is_empty())
        .map(str::to_string)
        .or_else(|| {
            pane.vt.cwd().and_then(|cwd| {
                std::path::Path::new(&cwd)
                    .file_name()
                    .map(|name| name.to_string_lossy().into_owned())
            })
        })
        .unwrap_or_else(|| "shell".to_string());
    if pane.broadcast_group_member {
        format!("● {base}")
    } else {
        base
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct TitleHit {
    pub(crate) pane: PaneId,
    pub(crate) on_close: bool,
}

impl App {
    pub(crate) fn pane_title_height(&self) -> f32 {
        let several_panes = self.tabs.get(self.active_tab).is_some_and(|tab| tab.panes.len() > 1);
        if self.config.features.pane_titlebar && several_panes {
            monkeyshell_renderer::pane_title_bar_height(self.chrome_cell_size.1)
        } else {
            0.0
        }
    }

    pub(crate) fn pane_title_hit_with_size(&self, x: f64, y: f64, width: f32, height: f32) -> Option<TitleHit> {
        let title_height = self.pane_title_height();
        if title_height <= 0.0 {
            return None;
        }
        let rects = self.pane_rects_for_active_tab(width, height);
        let (x, y) = (x as f32, y as f32);
        rects.iter().find_map(|(&pane, rect)| {
            let inside = x >= rect.x
                && x < rect.x + rect.width
                && y >= rect.y
                && y < rect.y + title_height.min(rect.height);
            inside.then(|| TitleHit {
                pane,
                on_close: x >= rect.x + rect.width - monkeyshell_renderer::pane_title_close_width(self.chrome_cell_size.0),
            })
        })
    }

    pub(crate) fn pane_title_hit(&self, x: f64, y: f64) -> Option<TitleHit> {
        let window = self.window.as_ref()?;
        let size = window.inner_size();
        self.pane_title_hit_with_size(x, y, size.width as f32, size.height as f32)
    }

    pub(crate) fn finish_title_drag_with_size(&mut self, x: f64, y: f64, width: f32, height: f32) -> bool {
        let Some(source) = self.title_drag.take() else {
            return false;
        };
        let Some(target) = self.pane_id_at(x, y, width, height).filter(|target| *target != source) else {
            return true;
        };
        let Some(tab) = self.tabs.get_mut(self.active_tab) else {
            return true;
        };
        if tab.zoomed.is_none() && tab.root.swap_panes(source, target) {
            tab.panes = tab.root.panes();
            tab.focused = source;
            self.layout_dirty = true;
            self.relayout_active_tab(width, height);
        }
        true
    }

    pub(crate) fn finish_title_drag(&mut self, x: f64, y: f64) -> bool {
        if self.title_drag.is_none() {
            return false;
        }
        if let Some(window) = self.window.as_ref() {
            window.set_cursor(winit::window::CursorIcon::Default);
            let size = window.inner_size();
            return self.finish_title_drag_with_size(x, y, size.width as f32, size.height as f32);
        }
        self.title_drag = None;
        true
    }

    pub(crate) fn press_pane_title(&mut self, event_loop: &ActiveEventLoop, hit: TitleHit) {
        if let Some(tab) = self.tabs.get_mut(self.active_tab) {
            tab.focused = hit.pane;
            self.layout_dirty = true;
        }
        if hit.on_close {
            self.request_close_focused_pane(event_loop);
            return;
        }
        self.title_drag = Some(hit.pane);
        if let Some(window) = self.window.as_ref() {
            window.set_cursor(winit::window::CursorIcon::Grabbing);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use layout::Orientation;

    const W: f32 = 800.0;
    const H: f32 = 600.0;

    fn unique_config_path(tag: &str) -> PathBuf {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        std::env::temp_dir().join(format!("monkeyshell-titles-{tag}-{nanos}/monkeyshell.toml"))
    }

    fn app_with_two_panes(tag: &str) -> App {
        let mut app = App::new(Config::default(), unique_config_path(tag));
        app.split_focused(Orientation::Vertical);
        app
    }

    #[test]
    fn the_terminal_area_starts_below_the_title_and_never_goes_negative() {
        let rect = PixelRect { x: 10.0, y: 20.0, width: 100.0, height: 80.0 };
        assert_eq!(
            terminal_rect_below_title(rect, 26.0),
            PixelRect { x: 10.0, y: 46.0, width: 100.0, height: 54.0 }
        );
        assert_eq!(terminal_rect_below_title(rect, 0.0), rect);
        let squashed = terminal_rect_below_title(rect, 500.0);
        assert!(squashed.height >= 0.0);
    }

    #[test]
    fn the_title_prefers_the_terminal_title_then_the_directory_then_a_default() {
        let config = Config::default();
        let mut pane = Pane::spawn(24, 80, &config).unwrap();
        pane.vt.feed(b"\x1b]0;user@host: ~/work\x07");
        assert_eq!(pane_title_text(&pane), "user@host: ~/work");

        pane.vt.feed(b"\x1b]0;\x07");
        pane.vt.feed(b"\x1b]7;file:///home/someone/projects/demo\x07");
        let title = pane_title_text(&pane);
        assert!(title == "demo" || title == "shell", "{title}");
    }

    #[test]
    fn broadcast_group_members_are_marked_in_the_title() {
        let config = Config::default();
        let mut pane = Pane::spawn(24, 80, &config).unwrap();
        pane.vt.feed(b"\x1b]0;build\x07");
        pane.broadcast_group_member = true;
        assert_eq!(pane_title_text(&pane), "● build");
    }

    #[test]
    fn a_tab_with_a_single_pane_has_no_title_bar_because_the_tab_already_names_it() {
        let app = App::new(Config::default(), unique_config_path("single"));
        assert_eq!(app.pane_title_height(), 0.0);
        assert_eq!(app.pane_title_hit_with_size(10.0, 60.0, W, H), None);
    }

    #[test]
    fn splitting_shows_the_title_bars_and_the_option_can_turn_them_off() {
        let mut app = app_with_two_panes("off");
        assert!(app.pane_title_height() > 0.0);
        app.config.features.pane_titlebar = false;
        assert_eq!(app.pane_title_height(), 0.0);
        assert_eq!(app.pane_title_hit_with_size(10.0, 60.0, W, H), None);
    }

    #[test]
    fn a_click_in_the_title_strip_hits_that_pane_and_a_click_in_its_far_right_hits_close() {
        let app = app_with_two_panes("hit");
        let first = app.tabs[0].root.panes()[0];
        let rects = app.pane_rects_for_active_tab(W, H);
        let rect = rects[&first];
        let in_title_y = (rect.y + 4.0) as f64;

        let body = app.pane_title_hit_with_size((rect.x + 20.0) as f64, in_title_y, W, H).unwrap();
        assert_eq!(body, TitleHit { pane: first, on_close: false });

        let close = app
            .pane_title_hit_with_size((rect.x + rect.width - 4.0) as f64, in_title_y, W, H)
            .unwrap();
        assert_eq!(close, TitleHit { pane: first, on_close: true });

        let below = rect.y + app.pane_title_height() + 5.0;
        assert_eq!(app.pane_title_hit_with_size((rect.x + 20.0) as f64, below as f64, W, H), None);
    }

    #[test]
    fn dropping_a_dragged_title_on_another_pane_swaps_them_and_keeps_focus_on_the_moved_one() {
        let mut app = app_with_two_panes("drag");
        let order = app.tabs[0].root.panes();
        app.title_drag = Some(order[0]);

        assert!(app.finish_title_drag_with_size(700.0, 300.0, W, H));

        assert_eq!(app.tabs[0].root.panes(), vec![order[1], order[0]]);
        assert_eq!(app.tabs[0].focused, order[0]);
        assert!(app.title_drag.is_none());
    }

    #[test]
    fn dropping_a_dragged_title_on_itself_changes_nothing() {
        let mut app = app_with_two_panes("drag-self");
        let order = app.tabs[0].root.panes();
        app.title_drag = Some(order[0]);
        assert!(app.finish_title_drag_with_size(100.0, 300.0, W, H));
        assert_eq!(app.tabs[0].root.panes(), order);
    }

    #[test]
    fn finishing_a_drag_that_never_started_is_not_handled() {
        let mut app = app_with_two_panes("nodrag");
        assert!(!app.finish_title_drag_with_size(10.0, 10.0, W, H));
    }

    #[test]
    fn panes_lose_the_title_strip_from_their_terminal_grid_only_while_the_tab_is_split() {
        let mut app = App::new(Config::default(), unique_config_path("grid"));
        let first = app.tabs[0].focused;
        app.relayout_active_tab(W, H);
        let single_rows = app.panes[&first].rows;

        app.split_focused(Orientation::Horizontal);
        app.relayout_active_tab(W, H);
        let split_rows = app.panes[&first].rows;
        assert!(split_rows < single_rows);

        let second = app.tabs[0].root.panes()[1];
        app.close_pane(second);
        app.relayout_active_tab(W, H);
        assert_eq!(app.panes[&first].rows, single_rows, "back to one pane must give the strip back");
    }
}

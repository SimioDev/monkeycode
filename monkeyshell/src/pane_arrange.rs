use super::*;
use layout::{Boundary, Direction, Orientation, boundary_at};

const KEY_RESIZE_STEP: f32 = 0.05;
const DIVIDER_GRAB_PX: f32 = 5.0;

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct DividerDrag {
    path: Vec<usize>,
    index: usize,
}

impl App {
    fn pane_area(&self, width: f32, height: f32) -> PixelRect {
        window_rect_below_tab_bar(self.chrome_cell_size.1, width, height)
    }

    fn current_window_size(&self) -> Option<(f32, f32)> {
        self.window.as_ref().map(|window| {
            let size = window.inner_size();
            (size.width as f32, size.height as f32)
        })
    }

    pub(crate) fn resize_focused_pane_with_size(&mut self, direction: Direction, width: f32, height: f32) {
        let Some(tab) = self.tabs.get_mut(self.active_tab) else {
            return;
        };
        if tab.zoomed.is_some() {
            return;
        }
        let focused = tab.focused;
        if tab.root.resize(focused, direction, KEY_RESIZE_STEP) {
            self.layout_dirty = true;
            self.relayout_active_tab(width, height);
        }
    }

    pub(crate) fn resize_focused_pane(&mut self, direction: Direction) {
        if let Some((width, height)) = self.current_window_size() {
            self.resize_focused_pane_with_size(direction, width, height);
        }
    }

    pub(crate) fn swap_focused_pane_with_size(&mut self, direction: Direction, width: f32, height: f32) {
        let rects = self.pane_rects_for_active_tab(width, height);
        let Some(tab) = self.tabs.get_mut(self.active_tab) else {
            return;
        };
        if tab.zoomed.is_some() {
            return;
        }
        let focused = tab.focused;
        let Some(neighbour) = layout::navigate(&rects, focused, direction) else {
            return;
        };
        if tab.root.swap_panes(focused, neighbour) {
            tab.panes = tab.root.panes();
            self.layout_dirty = true;
            self.relayout_active_tab(width, height);
        }
    }

    pub(crate) fn swap_focused_pane(&mut self, direction: Direction) {
        if let Some((width, height)) = self.current_window_size() {
            self.swap_focused_pane_with_size(direction, width, height);
        }
    }

    fn boundary_under(&self, x: f64, y: f64, width: f32, height: f32) -> Option<Boundary> {
        let tab = self.tabs.get(self.active_tab)?;
        if tab.zoomed.is_some() {
            return None;
        }
        let boundaries = tab.root.boundaries(self.pane_area(width, height));
        boundary_at(&boundaries, x as f32, y as f32, DIVIDER_GRAB_PX).cloned()
    }

    pub(crate) fn begin_divider_drag_with_size(&mut self, x: f64, y: f64, width: f32, height: f32) -> bool {
        let Some(boundary) = self.boundary_under(x, y, width, height) else {
            return false;
        };
        self.divider_drag = Some(DividerDrag {
            path: boundary.path,
            index: boundary.index,
        });
        true
    }

    pub(crate) fn begin_divider_drag(&mut self, x: f64, y: f64) -> bool {
        match self.current_window_size() {
            Some((width, height)) => self.begin_divider_drag_with_size(x, y, width, height),
            None => false,
        }
    }

    pub(crate) fn drag_divider_with_size(&mut self, x: f64, y: f64, width: f32, height: f32) {
        let Some(drag) = self.divider_drag.clone() else {
            return;
        };
        let area = self.pane_area(width, height);
        let Some(tab) = self.tabs.get_mut(self.active_tab) else {
            return;
        };
        let Some(boundary) = tab
            .root
            .boundaries(area)
            .into_iter()
            .find(|candidate| candidate.path == drag.path && candidate.index == drag.index)
        else {
            self.divider_drag = None;
            return;
        };
        let position = match boundary.orientation {
            Orientation::Vertical => x as f32,
            Orientation::Horizontal => y as f32,
        };
        tab.root.drag_boundary(&boundary, position);
        self.layout_dirty = true;
        self.relayout_active_tab(width, height);
    }

    pub(crate) fn drag_divider(&mut self, x: f64, y: f64) {
        if let Some((width, height)) = self.current_window_size() {
            self.drag_divider_with_size(x, y, width, height);
        }
    }

    pub(crate) fn end_divider_drag(&mut self) -> bool {
        self.divider_drag.take().is_some()
    }

    pub(crate) fn update_divider_cursor(&mut self, x: f64, y: f64) {
        let Some((width, height)) = self.current_window_size() else {
            return;
        };
        let hover = if self.context_menu.is_some() {
            None
        } else {
            self.boundary_under(x, y, width, height).map(|boundary| boundary.orientation)
        };
        if hover == self.divider_hover {
            return;
        }
        self.divider_hover = hover;
        if let Some(window) = self.window.as_ref() {
            let icon = match hover {
                Some(Orientation::Vertical) => winit::window::CursorIcon::ColResize,
                Some(Orientation::Horizontal) => winit::window::CursorIcon::RowResize,
                None if self.hovered_url.is_some() => winit::window::CursorIcon::Pointer,
                None => winit::window::CursorIcon::Default,
            };
            window.set_cursor(icon);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const W: f32 = 800.0;
    const H: f32 = 600.0;

    fn unique_config_path(tag: &str) -> PathBuf {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        std::env::temp_dir().join(format!("monkeyshell-arrange-{tag}-{nanos}/monkeyshell.toml"))
    }

    fn app_with_two_panes(tag: &str) -> App {
        let mut app = App::new(Config::default(), unique_config_path(tag));
        app.split_focused(Orientation::Vertical);
        app
    }

    fn first_ratio(app: &App) -> f32 {
        match &app.tabs[0].root {
            layout::SplitNode::Split { children, .. } => children[0].1,
            layout::SplitNode::Leaf(_) => panic!("expected a split"),
        }
    }

    fn pane_widths(app: &App) -> Vec<f32> {
        let rects = app.pane_rects_for_active_tab(W, H);
        app.tabs[0].root.panes().iter().map(|id| rects[id].width).collect()
    }

    #[test]
    fn resizing_the_focused_pane_changes_the_split_and_the_pane_pixel_widths() {
        let mut app = app_with_two_panes("keys");
        let first = app.tabs[0].root.panes()[0];
        app.tabs[0].focused = first;
        let before = pane_widths(&app);

        app.resize_focused_pane_with_size(Direction::Right, W, H);

        let after = pane_widths(&app);
        assert!(after[0] > before[0] && after[1] < before[1], "{before:?} -> {after:?}");
        assert!((first_ratio(&app) - 0.55).abs() < 1e-4);
    }

    #[test]
    fn resizing_while_zoomed_is_ignored() {
        let mut app = app_with_two_panes("zoomed");
        let first = app.tabs[0].root.panes()[0];
        app.tabs[0].focused = first;
        app.tabs[0].zoomed = Some(first);
        app.resize_focused_pane_with_size(Direction::Right, W, H);
        assert!((first_ratio(&app) - 0.5).abs() < 1e-6);
    }

    #[test]
    fn swapping_the_focused_pane_moves_it_to_the_other_side_and_keeps_focus_on_it() {
        let mut app = app_with_two_panes("swap");
        let order = app.tabs[0].root.panes();
        app.tabs[0].focused = order[0];

        app.swap_focused_pane_with_size(Direction::Right, W, H);

        assert_eq!(app.tabs[0].root.panes(), vec![order[1], order[0]]);
        assert_eq!(app.tabs[0].focused, order[0]);
        assert_eq!(app.tabs[0].panes, vec![order[1], order[0]]);
    }

    #[test]
    fn swapping_towards_an_edge_with_no_neighbour_does_nothing() {
        let mut app = app_with_two_panes("swap-edge");
        let order = app.tabs[0].root.panes();
        app.tabs[0].focused = order[0];
        app.swap_focused_pane_with_size(Direction::Left, W, H);
        assert_eq!(app.tabs[0].root.panes(), order);
    }

    #[test]
    fn dragging_the_divider_follows_the_pointer() {
        let mut app = app_with_two_panes("drag");
        let divider_x = (W / 2.0) as f64;
        let y = (H / 2.0) as f64;

        assert!(app.begin_divider_drag_with_size(divider_x + 2.0, y, W, H));
        app.drag_divider_with_size(600.0, y, W, H);
        assert!((first_ratio(&app) - 0.75).abs() < 1e-3, "{}", first_ratio(&app));

        app.drag_divider_with_size(200.0, y, W, H);
        assert!((first_ratio(&app) - 0.25).abs() < 1e-3, "{}", first_ratio(&app));
        assert!(app.end_divider_drag());
        assert!(!app.end_divider_drag());
    }

    #[test]
    fn pressing_away_from_every_divider_does_not_start_a_drag() {
        let mut app = app_with_two_panes("nodrag");
        assert!(!app.begin_divider_drag_with_size(100.0, 300.0, W, H));
        assert!(app.divider_drag.is_none());
    }

    #[test]
    fn dragging_never_squeezes_a_pane_below_the_minimum() {
        let mut app = app_with_two_panes("min");
        let y = (H / 2.0) as f64;
        assert!(app.begin_divider_drag_with_size((W / 2.0) as f64, y, W, H));
        app.drag_divider_with_size(f64::from(W) * 10.0, y, W, H);
        assert!(first_ratio(&app) <= 0.9 + 1e-4);
        app.drag_divider_with_size(-500.0, y, W, H);
        assert!(first_ratio(&app) >= 0.1 - 1e-4);
    }

    #[test]
    fn resizing_updates_each_pane_terminal_grid() {
        let mut app = app_with_two_panes("grid");
        let first = app.tabs[0].root.panes()[0];
        app.tabs[0].focused = first;
        app.relayout_active_tab(W, H);
        let cols_before = app.panes[&first].cols;
        for _ in 0..4 {
            app.resize_focused_pane_with_size(Direction::Right, W, H);
        }
        assert!(app.panes[&first].cols > cols_before, "{} vs {}", app.panes[&first].cols, cols_before);
    }
}

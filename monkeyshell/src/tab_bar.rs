use std::collections::HashMap;

use monkeyshell_renderer::distribute_tab_widths;

use crate::layout::PaneId;
use crate::session::{Pane, Tab};

const TAB_HEIGHT_SCALE: f32 = 1.8;
const NEW_TAB_BUTTON_WIDTH_SCALE: f32 = 2.0;
const MIN_TAB_WIDTH_SCALE: f32 = 6.0;
const CLOSE_BUTTON_WIDTH_SCALE: f32 = 1.8;

pub(crate) fn tab_bar_height(cell_height: f32) -> f32 {
    cell_height * TAB_HEIGHT_SCALE
}

fn new_tab_button_width(cell_width: f32) -> f32 {
    cell_width * NEW_TAB_BUTTON_WIDTH_SCALE
}

pub(crate) fn close_button_width(cell_width: f32) -> f32 {
    cell_width * CLOSE_BUTTON_WIDTH_SCALE
}

fn tab_label_width(cell_width: f32, label: &str) -> f32 {
    label.chars().count() as f32 * cell_width + cell_width + close_button_width(cell_width)
}

fn min_tab_width(cell_width: f32) -> f32 {
    cell_width * MIN_TAB_WIDTH_SCALE
}

pub(crate) struct TabBar {
    pub(crate) x: f32,
    pub(crate) y: f32,
    pub(crate) width: f32,
    pub(crate) height: f32,
    pub(crate) new_tab_button_width: f32,
    pub(crate) labels: Vec<String>,
    pub(crate) widths: Vec<f32>,
}

pub(crate) fn tab_label<'a>(tab: &'a Tab, panes: &'a HashMap<PaneId, Pane>) -> &'a str {
    if tab.custom_name {
        return tab.name.as_str();
    }
    panes
        .get(&tab.focused)
        .and_then(|pane| pane.vt.title())
        .unwrap_or(tab.name.as_str())
}

pub(crate) fn build_tab_bar(
    tabs: &[Tab],
    panes: &HashMap<PaneId, Pane>,
    window_width: f32,
    cell_width: f32,
    cell_height: f32,
) -> TabBar {
    let labels: Vec<String> = tabs.iter().map(|tab| tab_label(tab, panes).to_string()).collect();
    let button_width = new_tab_button_width(cell_width);
    let available_width = (window_width - button_width).max(0.0);
    let natural_widths: Vec<f32> = labels.iter().map(|label| tab_label_width(cell_width, label)).collect();
    let widths = distribute_tab_widths(available_width, &natural_widths, min_tab_width(cell_width));
    TabBar {
        x: 0.0,
        y: 0.0,
        width: window_width,
        height: tab_bar_height(cell_height),
        new_tab_button_width: button_width,
        labels,
        widths,
    }
}

pub(crate) fn tab_bar_new_tab_button_hit_test(bar: &TabBar, mouse_x: f64, mouse_y: f64) -> bool {
    let mx = mouse_x as f32;
    let my = mouse_y as f32;
    if !mx.is_finite() || !my.is_finite() {
        return false;
    }
    mx >= bar.x
        && mx < bar.x + bar.new_tab_button_width
        && my >= bar.y
        && my < bar.y + bar.height
}

pub(crate) fn tab_bar_tab_hit_test(bar: &TabBar, mouse_x: f64, mouse_y: f64) -> Option<usize> {
    let mx = mouse_x as f32;
    let my = mouse_y as f32;
    if !mx.is_finite() || !my.is_finite() {
        return None;
    }
    if my < bar.y || my >= bar.y + bar.height {
        return None;
    }
    let mut cursor = bar.x + bar.new_tab_button_width;
    for (index, width) in bar.widths.iter().enumerate() {
        if mx >= cursor && mx < cursor + width {
            return Some(index);
        }
        cursor += width;
    }
    None
}

pub(crate) fn tab_bar_close_button_hit_test(bar: &TabBar, cell_width: f32, mouse_x: f64, mouse_y: f64) -> Option<usize> {
    let index = tab_bar_tab_hit_test(bar, mouse_x, mouse_y)?;
    let tab_width = bar.widths[index];
    let btn_width = close_button_width(cell_width).min(tab_width);
    let mut cursor = bar.x + bar.new_tab_button_width;
    for width in &bar.widths[..index] {
        cursor += width;
    }
    let btn_x = cursor + tab_width - btn_width;
    (mouse_x as f32 >= btn_x).then_some(index)
}

#[cfg(test)]
mod tab_bar_tests {
    use super::*;

    fn sample_tab_bar() -> TabBar {
        TabBar {
            x: 0.0,
            y: 0.0,
            width: 400.0,
            height: 20.0,
            new_tab_button_width: 20.0,
            labels: vec!["1".to_string(), "2".to_string()],
            widths: vec![150.0, 150.0],
        }
    }

    #[test]
    fn build_tab_bar_derives_geometry_from_cell_size_and_tab_names() {
        let pane_id = PaneId::new(0);
        let tabs = vec![Tab::single_pane("1", pane_id), Tab::single_pane("2", pane_id)];
        let panes = HashMap::new();
        let bar = build_tab_bar(&tabs, &panes, 400.0, 10.0, 10.0);
        assert_eq!(bar.width, 400.0);
        assert_eq!(bar.height, tab_bar_height(10.0));
        assert_eq!(bar.new_tab_button_width, new_tab_button_width(10.0));
        assert_eq!(bar.labels, vec!["1".to_string(), "2".to_string()]);
        assert_eq!(bar.widths.len(), bar.labels.len());
        assert!(bar.widths.iter().sum::<f32>() <= bar.width - bar.new_tab_button_width + 0.01);
    }

    #[test]
    fn build_tab_bar_splits_the_available_width_evenly_between_two_comfortable_tabs() {
        let pane_id = PaneId::new(0);
        let long_label = "c".repeat(19);
        let tabs =
            vec![Tab::single_pane(long_label.as_str(), pane_id), Tab::single_pane(long_label.as_str(), pane_id)];
        let panes = HashMap::new();
        let bar = build_tab_bar(&tabs, &panes, 400.0, 10.0, 10.0);
        assert_eq!(bar.widths.len(), 2);
        assert_eq!(bar.widths[0], bar.widths[1]);
        assert_eq!(bar.widths[0], (bar.width - bar.new_tab_button_width) / 2.0);
    }

    #[test]
    fn build_tab_bar_stretches_tabs_with_short_labels_to_fill_the_whole_bar() {
        let pane_id = PaneId::new(0);
        let label = "a".repeat(10);
        let tabs = vec![Tab::single_pane(label.as_str(), pane_id), Tab::single_pane(label.as_str(), pane_id)];
        let panes = HashMap::new();
        let bar = build_tab_bar(&tabs, &panes, 4000.0, 10.0, 10.0);
        let natural = tab_label_width(10.0, &label);
        assert!(bar.widths[0] > natural);
        assert_eq!(bar.widths[0], bar.widths[1]);
        assert!((bar.widths.iter().sum::<f32>() - (4000.0 - bar.new_tab_button_width)).abs() < 0.01);
    }

    #[test]
    fn new_tab_button_hit_test_finds_clicks_inside_its_rect_only() {
        let bar = sample_tab_bar();
        assert!(tab_bar_new_tab_button_hit_test(&bar, 5.0, 5.0));
        assert!(!tab_bar_new_tab_button_hit_test(&bar, 25.0, 5.0));
        assert!(!tab_bar_new_tab_button_hit_test(&bar, 5.0, 25.0));
    }

    #[test]
    fn new_tab_button_hit_test_never_panics_on_non_finite_input() {
        let bar = sample_tab_bar();
        assert!(!tab_bar_new_tab_button_hit_test(&bar, f64::NAN, f64::NAN));
    }

    #[test]
    fn tab_bar_tab_hit_test_finds_the_tab_after_the_new_tab_button() {
        let bar = sample_tab_bar();
        let first_tab_width = bar.widths[0] as f64;
        assert_eq!(tab_bar_tab_hit_test(&bar, bar.new_tab_button_width as f64 + 1.0, 5.0), Some(0));
        assert_eq!(
            tab_bar_tab_hit_test(&bar, bar.new_tab_button_width as f64 + first_tab_width + 1.0, 5.0),
            Some(1)
        );
    }

    #[test]
    fn tab_bar_tab_hit_test_returns_none_outside_the_bar_or_past_the_last_tab() {
        let bar = sample_tab_bar();
        assert_eq!(tab_bar_tab_hit_test(&bar, 5.0, 100.0), None);
        assert_eq!(tab_bar_tab_hit_test(&bar, 390.0, 5.0), None);
    }

    #[test]
    fn close_button_hit_test_finds_the_right_edge_of_the_tab_it_belongs_to() {
        let bar = sample_tab_bar();
        let cell_width = 10.0;
        let btn_width = close_button_width(cell_width);
        let first_tab_right = bar.new_tab_button_width as f64 + bar.widths[0] as f64;
        assert_eq!(
            tab_bar_close_button_hit_test(&bar, cell_width, first_tab_right - btn_width as f64 + 1.0, 5.0),
            Some(0)
        );
        assert_eq!(tab_bar_close_button_hit_test(&bar, cell_width, first_tab_right - 1.0, 5.0), Some(0));
    }

    #[test]
    fn close_button_hit_test_returns_none_outside_the_close_button_region() {
        let bar = sample_tab_bar();
        let cell_width = 10.0;
        assert_eq!(
            tab_bar_close_button_hit_test(&bar, cell_width, bar.new_tab_button_width as f64 + 1.0, 5.0),
            None
        );
        assert_eq!(tab_bar_close_button_hit_test(&bar, cell_width, 5.0, 100.0), None);
    }
}

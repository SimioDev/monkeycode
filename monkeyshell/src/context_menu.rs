const MENU_ITEM_HEIGHT_SCALE: f32 = 1.6;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum MenuAction {
    Copy,
    Paste,
    SelectAll,
    ClearScrollback,
    SplitHorizontal,
    SplitVertical,
    ClosePane,
    NewTab,
    NewAgentWorktree,
    AskClaude,
    Preferences,
    ToggleBroadcastGroupMember,
    RenameTab,
    DuplicateTab,
    CloseTab,
    CloseOtherTabs,
    OpenLink,
    CopyLink,
    PluginAction(usize),
}

impl MenuAction {
    pub(crate) fn label(self) -> &'static str {
        match self {
            MenuAction::Copy => "Copy",
            MenuAction::Paste => "Paste",
            MenuAction::SelectAll => "Select All",
            MenuAction::ClearScrollback => "Clear Scrollback",
            MenuAction::SplitHorizontal => "Split Horizontal",
            MenuAction::SplitVertical => "Split Vertical",
            MenuAction::ClosePane => "Close Pane",
            MenuAction::NewTab => "New Tab",
            MenuAction::NewAgentWorktree => "New Agent Worktree…",
            MenuAction::AskClaude => "Ask Claude",
            MenuAction::Preferences => "Preferences",
            MenuAction::ToggleBroadcastGroupMember => "Toggle Broadcast Group Membership",
            MenuAction::RenameTab => "Rename Tab",
            MenuAction::DuplicateTab => "Duplicate Tab",
            MenuAction::CloseTab => "Close Tab",
            MenuAction::CloseOtherTabs => "Close Other Tabs",
            MenuAction::OpenLink => "Open Link",
            MenuAction::CopyLink => "Copy Link",
            MenuAction::PluginAction(_) => "Plugin",
        }
    }

    fn is_edit_group(self) -> bool {
        matches!(
            self,
            MenuAction::Copy | MenuAction::Paste | MenuAction::SelectAll | MenuAction::ClearScrollback
        )
    }
}

pub(crate) fn context_menu_actions(has_selection: bool) -> Vec<MenuAction> {
    let mut actions = Vec::with_capacity(10);
    if has_selection {
        actions.push(MenuAction::Copy);
    }
    actions.push(MenuAction::Paste);
    actions.push(MenuAction::SelectAll);
    actions.push(MenuAction::ClearScrollback);
    actions.push(MenuAction::ToggleBroadcastGroupMember);
    actions.push(MenuAction::SplitHorizontal);
    actions.push(MenuAction::SplitVertical);
    actions.push(MenuAction::ClosePane);
    actions.push(MenuAction::NewTab);
    actions.push(MenuAction::NewAgentWorktree);
    actions.push(MenuAction::AskClaude);
    actions.push(MenuAction::Preferences);
    actions
}

pub(crate) fn tab_context_menu_actions() -> Vec<MenuAction> {
    vec![
        MenuAction::RenameTab,
        MenuAction::DuplicateTab,
        MenuAction::NewTab,
        MenuAction::CloseTab,
        MenuAction::CloseOtherTabs,
    ]
}

pub(crate) fn context_menu_separator_index(actions: &[MenuAction]) -> Option<usize> {
    let last_edit = actions.iter().rposition(|action| action.is_edit_group())?;
    let candidate = last_edit + 1;
    (candidate < actions.len()).then_some(candidate)
}

pub(crate) fn context_menu_width(cell_width: f32, actions: &[MenuAction]) -> f32 {
    let max_chars = actions
        .iter()
        .map(|action| action.label().chars().count())
        .max()
        .unwrap_or(0);
    max_chars as f32 * cell_width + cell_width
}

pub(crate) struct ContextMenu {
    pub(crate) x: f32,
    pub(crate) y: f32,
    pub(crate) item_width: f32,
    pub(crate) item_height: f32,
    pub(crate) actions: Vec<MenuAction>,
    pub(crate) hovered: Option<usize>,
    pub(crate) target_tab: Option<usize>,
    pub(crate) link: Option<String>,
    pub(crate) plugin_entries: Vec<PluginEntry>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PluginEntry {
    pub(crate) label: String,
    pub(crate) plugin_id: String,
    pub(crate) action_id: String,
}

impl ContextMenu {
    pub(crate) fn label_of(&self, action: MenuAction) -> &str {
        match action {
            MenuAction::PluginAction(index) => self.plugin_entries.get(index).map_or("Plugin", |entry| entry.label.as_str()),
            other => other.label(),
        }
    }
}

pub(crate) fn position_menu_within_bounds(
    click_x: f32,
    click_y: f32,
    menu_width: f32,
    menu_height: f32,
    window_width: f32,
    window_height: f32,
) -> (f32, f32) {
    let x = if click_x + menu_width <= window_width {
        click_x
    } else {
        (click_x - menu_width).max(0.0)
    };
    let y = if click_y + menu_height <= window_height {
        click_y
    } else {
        (click_y - menu_height).max(0.0)
    };
    (x, y)
}

pub(crate) fn build_context_menu(
    x: f64,
    y: f64,
    has_selection: bool,
    cell_width: f32,
    cell_height: f32,
    window_width: f32,
    window_height: f32,
) -> ContextMenu {
    let actions = context_menu_actions(has_selection);
    let item_width = context_menu_width(cell_width, &actions);
    let item_height = cell_height * MENU_ITEM_HEIGHT_SCALE;
    let total_height = item_height * actions.len() as f32;
    let (menu_x, menu_y) =
        position_menu_within_bounds(x as f32, y as f32, item_width, total_height, window_width, window_height);
    ContextMenu {
        x: menu_x,
        y: menu_y,
        item_width,
        item_height,
        actions,
        hovered: None,
        target_tab: None,
        link: None,
        plugin_entries: Vec::new(),
    }
}

pub(crate) fn build_tab_context_menu(
    x: f64,
    y: f64,
    tab_index: usize,
    cell_width: f32,
    cell_height: f32,
    window_width: f32,
    window_height: f32,
) -> ContextMenu {
    let actions = tab_context_menu_actions();
    let item_width = context_menu_width(cell_width, &actions);
    let item_height = cell_height * MENU_ITEM_HEIGHT_SCALE;
    let total_height = item_height * actions.len() as f32;
    let (menu_x, menu_y) =
        position_menu_within_bounds(x as f32, y as f32, item_width, total_height, window_width, window_height);
    ContextMenu {
        x: menu_x,
        y: menu_y,
        item_width,
        item_height,
        actions,
        hovered: None,
        target_tab: Some(tab_index),
        link: None,
        plugin_entries: Vec::new(),
    }
}

pub(crate) fn context_menu_hit_test(
    menu_x: f32,
    menu_y: f32,
    item_width: f32,
    item_height: f32,
    item_count: usize,
    mouse_x: f64,
    mouse_y: f64,
) -> Option<usize> {
    if item_count == 0 || item_width <= 0.0 || item_height <= 0.0 {
        return None;
    }
    let mx = mouse_x as f32;
    let my = mouse_y as f32;
    if !mx.is_finite() || !my.is_finite() {
        return None;
    }
    if mx < menu_x || mx >= menu_x + item_width {
        return None;
    }
    if my < menu_y {
        return None;
    }
    let total_height = item_height * item_count as f32;
    if my >= menu_y + total_height {
        return None;
    }
    let index = ((my - menu_y) / item_height) as usize;
    if index >= item_count { None } else { Some(index) }
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn attach_link_to_menu(
    menu: &mut ContextMenu,
    link: String,
    click_x: f64,
    click_y: f64,
    cell_width: f32,
    cell_height: f32,
    window_width: f32,
    window_height: f32,
) {
    menu.actions.insert(0, MenuAction::CopyLink);
    menu.actions.insert(0, MenuAction::OpenLink);
    menu.link = Some(link);
    menu.item_width = context_menu_width(cell_width, &menu.actions);
    menu.item_height = cell_height * MENU_ITEM_HEIGHT_SCALE;
    let total_height = menu.item_height * menu.actions.len() as f32;
    let (x, y) = position_menu_within_bounds(
        click_x as f32,
        click_y as f32,
        menu.item_width,
        total_height,
        window_width,
        window_height,
    );
    menu.x = x;
    menu.y = y;
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn attach_plugin_actions(
    menu: &mut ContextMenu,
    entries: Vec<PluginEntry>,
    click_x: f64,
    click_y: f64,
    cell_width: f32,
    cell_height: f32,
    window_width: f32,
    window_height: f32,
) {
    if entries.is_empty() {
        return;
    }
    let insert_at = menu
        .actions
        .iter()
        .position(|action| *action == MenuAction::Preferences)
        .unwrap_or(menu.actions.len());
    for index in 0..entries.len() {
        menu.actions.insert(insert_at + index, MenuAction::PluginAction(index));
    }
    menu.plugin_entries = entries;
    let widest = menu
        .actions
        .iter()
        .map(|action| menu.label_of(*action).chars().count())
        .max()
        .unwrap_or(0);
    menu.item_width = widest as f32 * cell_width + cell_width;
    menu.item_height = cell_height * MENU_ITEM_HEIGHT_SCALE;
    let total_height = menu.item_height * menu.actions.len() as f32;
    let (x, y) = position_menu_within_bounds(
        click_x as f32,
        click_y as f32,
        menu.item_width,
        total_height,
        window_width,
        window_height,
    );
    menu.x = x;
    menu.y = y;
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn open_or_reposition_context_menu(
    slot: &mut Option<ContextMenu>,
    x: f64,
    y: f64,
    has_selection: bool,
    cell_width: f32,
    cell_height: f32,
    window_width: f32,
    window_height: f32,
) {
    *slot = Some(build_context_menu(
        x,
        y,
        has_selection,
        cell_width,
        cell_height,
        window_width,
        window_height,
    ));
}

pub(crate) fn resolve_context_menu_action(menu: &ContextMenu, mouse_x: f64, mouse_y: f64) -> Option<MenuAction> {
    let index = context_menu_hit_test(
        menu.x,
        menu.y,
        menu.item_width,
        menu.item_height,
        menu.actions.len(),
        mouse_x,
        mouse_y,
    )?;
    menu.actions.get(index).copied()
}

#[cfg(test)]
mod context_menu_tests {
    use super::*;

    #[test]
    fn attaching_a_link_puts_open_and_copy_first_and_remembers_the_url() {
        let mut menu = build_context_menu(10.0, 10.0, false, 8.0, 16.0, 800.0, 600.0);
        let before = menu.actions.len();

        attach_link_to_menu(&mut menu, "https://example.com".to_string(), 10.0, 10.0, 8.0, 16.0, 800.0, 600.0);

        assert_eq!(menu.actions[0], MenuAction::OpenLink);
        assert_eq!(menu.actions[1], MenuAction::CopyLink);
        assert_eq!(menu.actions.len(), before + 2);
        assert_eq!(menu.link.as_deref(), Some("https://example.com"));
    }

    fn entry(label: &str) -> PluginEntry {
        PluginEntry {
            label: label.to_string(),
            plugin_id: "demo".to_string(),
            action_id: "go".to_string(),
        }
    }

    #[test]
    fn plugin_actions_slot_in_before_preferences_and_resolve_to_their_labels() {
        let mut menu = build_context_menu(10.0, 10.0, false, 8.0, 16.0, 800.0, 600.0);
        let before = menu.actions.len();
        attach_plugin_actions(&mut menu, vec![entry("Explain"), entry("Translate")], 10.0, 10.0, 8.0, 16.0, 800.0, 600.0);

        assert_eq!(menu.actions.len(), before + 2);
        let last = menu.actions.len() - 1;
        assert_eq!(menu.actions[last], MenuAction::Preferences);
        assert_eq!(menu.actions[last - 2], MenuAction::PluginAction(0));
        assert_eq!(menu.actions[last - 1], MenuAction::PluginAction(1));
        assert_eq!(menu.label_of(MenuAction::PluginAction(1)), "Translate");
        assert_eq!(menu.label_of(MenuAction::Paste), "Paste");
    }

    #[test]
    fn a_long_plugin_label_widens_the_menu() {
        let mut menu = build_context_menu(10.0, 10.0, false, 8.0, 16.0, 2000.0, 600.0);
        let before = menu.item_width;
        attach_plugin_actions(
            &mut menu,
            vec![entry("A very long plugin action label that exceeds every builtin one")],
            10.0, 10.0, 8.0, 16.0, 2000.0, 600.0,
        );
        assert!(menu.item_width > before);
    }

    #[test]
    fn attaching_no_plugin_actions_changes_nothing() {
        let mut menu = build_context_menu(10.0, 10.0, false, 8.0, 16.0, 800.0, 600.0);
        let before = menu.actions.clone();
        attach_plugin_actions(&mut menu, Vec::new(), 10.0, 10.0, 8.0, 16.0, 800.0, 600.0);
        assert_eq!(menu.actions, before);
    }

    #[test]
    fn a_menu_without_a_link_has_none() {
        let menu = build_context_menu(10.0, 10.0, false, 8.0, 16.0, 800.0, 600.0);
        assert_eq!(menu.link, None);
    }

    #[test]
    fn tab_context_menu_actions_offer_rename_duplicate_new_and_close() {
        assert_eq!(
            tab_context_menu_actions(),
            vec![
                MenuAction::RenameTab,
                MenuAction::DuplicateTab,
                MenuAction::NewTab,
                MenuAction::CloseTab,
                MenuAction::CloseOtherTabs
            ]
        );
    }

    #[test]
    fn build_tab_context_menu_remembers_which_tab_it_targets() {
        let menu = build_tab_context_menu(10.0, 5.0, 2, 8.0, 16.0, 800.0, 600.0);
        assert_eq!(menu.target_tab, Some(2));
        assert_eq!(menu.actions, tab_context_menu_actions());
    }

    #[test]
    fn build_context_menu_for_a_pane_has_no_target_tab() {
        let menu = build_context_menu(10.0, 5.0, false, 8.0, 16.0, 800.0, 600.0);
        assert_eq!(menu.target_tab, None);
    }

    #[test]
    fn context_menu_actions_include_copy_only_when_a_selection_is_active() {
        assert!(context_menu_actions(true).contains(&MenuAction::Copy));
        assert!(!context_menu_actions(false).contains(&MenuAction::Copy));
    }

    #[test]
    fn context_menu_hit_test_finds_the_item_under_the_cursor() {
        let item_count = 3;
        assert_eq!(context_menu_hit_test(10.0, 20.0, 100.0, 10.0, item_count, 50.0, 25.0), Some(0));
        assert_eq!(context_menu_hit_test(10.0, 20.0, 100.0, 10.0, item_count, 50.0, 35.0), Some(1));
        assert_eq!(context_menu_hit_test(10.0, 20.0, 100.0, 10.0, item_count, 50.0, 45.0), Some(2));
    }

    #[test]
    fn context_menu_hit_test_returns_none_outside_the_menu_bounds() {
        let item_count = 2;
        assert_eq!(context_menu_hit_test(10.0, 20.0, 100.0, 10.0, item_count, 5.0, 25.0), None);
        assert_eq!(context_menu_hit_test(10.0, 20.0, 100.0, 10.0, item_count, 200.0, 25.0), None);
        assert_eq!(context_menu_hit_test(10.0, 20.0, 100.0, 10.0, item_count, 50.0, 5.0), None);
        assert_eq!(context_menu_hit_test(10.0, 20.0, 100.0, 10.0, item_count, 50.0, 100.0), None);
    }

    #[test]
    fn context_menu_hit_test_boundaries_belong_to_the_item_that_starts_there() {
        assert_eq!(context_menu_hit_test(0.0, 0.0, 50.0, 10.0, 2, 0.0, 10.0), Some(1));
        assert_eq!(context_menu_hit_test(0.0, 0.0, 50.0, 10.0, 2, 49.999, 9.999), Some(0));
        assert_eq!(context_menu_hit_test(0.0, 0.0, 50.0, 10.0, 2, 50.0, 9.999), None);
    }

    #[test]
    fn context_menu_hit_test_never_panics_with_zero_items_or_at_window_corners() {
        assert_eq!(context_menu_hit_test(0.0, 0.0, 0.0, 0.0, 0, 0.0, 0.0), None);
        assert_eq!(context_menu_hit_test(0.0, 0.0, 100.0, 10.0, 3, 0.0, 0.0), Some(0));
        assert_eq!(context_menu_hit_test(0.0, 0.0, 100.0, 10.0, 3, f64::MAX, f64::MAX), None);
        assert_eq!(context_menu_hit_test(0.0, 0.0, 100.0, 10.0, 3, f64::NAN, f64::NAN), None);
        assert_eq!(context_menu_hit_test(0.0, 0.0, 100.0, -10.0, 3, 5.0, 5.0), None);
    }

    #[test]
    fn resolve_context_menu_action_maps_the_hit_index_back_to_the_action() {
        let menu = build_context_menu(10.0, 20.0, true, 10.0, 10.0, 1000.0, 1000.0);
        assert_eq!(menu.actions[0], MenuAction::Copy);
        let item_y = (menu.y + menu.item_height * 0.5) as f64;
        assert_eq!(
            resolve_context_menu_action(&menu, (menu.x + 1.0) as f64, item_y),
            Some(MenuAction::Copy)
        );
        assert_eq!(resolve_context_menu_action(&menu, 0.0, 0.0), None);
    }

    #[test]
    fn reopening_context_menu_at_a_new_position_replaces_rather_than_stacks() {
        let mut slot: Option<ContextMenu> = None;
        open_or_reposition_context_menu(&mut slot, 10.0, 10.0, false, 10.0, 20.0, 1000.0, 1000.0);
        open_or_reposition_context_menu(&mut slot, 80.0, 90.0, false, 10.0, 20.0, 1000.0, 1000.0);

        let menu = slot.expect("menu should be open");
        assert_eq!((menu.x, menu.y), (80.0, 90.0));
    }

    #[test]
    fn context_menu_width_scales_with_the_longest_label() {
        let actions = vec![MenuAction::Paste, MenuAction::ClearScrollback];
        let width = context_menu_width(10.0, &actions);
        let expected_chars = MenuAction::ClearScrollback.label().chars().count() as f32;
        assert_eq!(width, expected_chars * 10.0 + 10.0);
    }

    #[test]
    fn context_menu_width_never_panics_with_no_actions() {
        assert_eq!(context_menu_width(10.0, &[]), 10.0);
    }

    #[test]
    fn context_menu_actions_includes_the_pane_group_after_the_edit_group() {
        let actions = context_menu_actions(true);
        assert_eq!(
            actions,
            vec![
                MenuAction::Copy,
                MenuAction::Paste,
                MenuAction::SelectAll,
                MenuAction::ClearScrollback,
                MenuAction::ToggleBroadcastGroupMember,
                MenuAction::SplitHorizontal,
                MenuAction::SplitVertical,
                MenuAction::ClosePane,
                MenuAction::NewTab,
                MenuAction::NewAgentWorktree,
                MenuAction::AskClaude,
                MenuAction::Preferences,
            ]
        );

        let actions_without_selection = context_menu_actions(false);
        assert_eq!(
            actions_without_selection,
            vec![
                MenuAction::Paste,
                MenuAction::SelectAll,
                MenuAction::ClearScrollback,
                MenuAction::ToggleBroadcastGroupMember,
                MenuAction::SplitHorizontal,
                MenuAction::SplitVertical,
                MenuAction::ClosePane,
                MenuAction::NewTab,
                MenuAction::NewAgentWorktree,
                MenuAction::AskClaude,
                MenuAction::Preferences,
            ]
        );
    }

    #[test]
    fn context_menu_separator_index_sits_right_after_the_edit_group() {
        let with_selection = context_menu_actions(true);
        assert_eq!(context_menu_separator_index(&with_selection), Some(4));

        let without_selection = context_menu_actions(false);
        assert_eq!(context_menu_separator_index(&without_selection), Some(3));
    }

    #[test]
    fn context_menu_separator_index_is_none_without_an_edit_group_or_a_pane_group() {
        assert_eq!(context_menu_separator_index(&[]), None);
        assert_eq!(context_menu_separator_index(&[MenuAction::Copy]), None);
        assert_eq!(context_menu_separator_index(&[MenuAction::SplitHorizontal]), None);
    }

    #[test]
    fn position_menu_within_bounds_anchors_at_the_click_point_when_it_fits() {
        assert_eq!(
            position_menu_within_bounds(10.0, 10.0, 100.0, 50.0, 800.0, 600.0),
            (10.0, 10.0)
        );
    }

    #[test]
    fn position_menu_within_bounds_flips_horizontally_near_the_right_edge() {
        assert_eq!(
            position_menu_within_bounds(750.0, 10.0, 100.0, 50.0, 800.0, 600.0),
            (650.0, 10.0)
        );
    }

    #[test]
    fn position_menu_within_bounds_flips_vertically_near_the_bottom_edge() {
        assert_eq!(
            position_menu_within_bounds(10.0, 580.0, 100.0, 50.0, 800.0, 600.0),
            (10.0, 530.0)
        );
    }

    #[test]
    fn position_menu_within_bounds_flips_both_axes_near_the_bottom_right_corner() {
        assert_eq!(
            position_menu_within_bounds(750.0, 580.0, 100.0, 50.0, 800.0, 600.0),
            (650.0, 530.0)
        );
    }

    #[test]
    fn position_menu_within_bounds_stays_at_the_top_left_corner() {
        assert_eq!(
            position_menu_within_bounds(0.0, 0.0, 100.0, 50.0, 800.0, 600.0),
            (0.0, 0.0)
        );
    }

    #[test]
    fn position_menu_within_bounds_clamps_to_zero_when_the_menu_is_wider_than_the_window() {
        assert_eq!(
            position_menu_within_bounds(500.0, 500.0, 900.0, 700.0, 800.0, 600.0),
            (0.0, 0.0)
        );
    }

    #[test]
    fn build_context_menu_flips_into_the_window_near_an_edge() {
        let menu = build_context_menu(750.0, 10.0, false, 10.0, 20.0, 800.0, 600.0);
        assert!(menu.x + menu.item_width <= 800.0);
        assert!(menu.x >= 0.0);
    }
}

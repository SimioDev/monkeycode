mod agent_worktree;
mod control_socket;
mod layout;
mod saved_layouts;
mod session;

use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;
use std::sync::mpsc::Sender;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde_json::{Value, json};
use winit::application::ApplicationHandler;
use winit::event::{ElementState, MouseButton, MouseScrollDelta, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::keyboard::{Key, KeyCode, ModifiersState, NamedKey, PhysicalKey};
use winit::platform::modifier_supplement::KeyEventExtModifierSupplement;
use winit::platform::wayland::WindowAttributesExtWayland;
use winit::window::{Icon, Window, WindowId};

use monkeycode_config::{Config, KeyAction, KeyCombo};
use monkeycode_renderer::{PanelView, Renderer, TabBarView, distribute_tab_widths};
use monkeycode_vt::{
    AgentStatus, Block, Cell, CellEdge, Scroll, SelectionKind, KITTY_FLAG_REPORT_ALL_KEYS,
    KITTY_FLAG_REPORT_ALTERNATE_KEYS, KITTY_FLAG_REPORT_ASSOCIATED_TEXT, KITTY_FLAG_REPORT_EVENT_TYPES,
};

use control_socket::{ControlRequest, ControlSocketServer};
use layout::{PaneId, PixelRect, compute_rects, inset_rect};
use session::{Pane, Tab};

struct ControlSubscription {
    pane_id: PaneId,
    events: Sender<Value>,
    last_status: AgentStatus,
    last_finished_block_count: usize,
}

struct ActivityLogEntry {
    timestamp_ms: u128,
    pane_id: u64,
    byte_count: usize,
}

fn agent_status_label(status: AgentStatus) -> &'static str {
    match status {
        AgentStatus::Idle => "idle",
        AgentStatus::Working => "working",
        AgentStatus::Done => "done",
        AgentStatus::Blocked => "blocked",
        AgentStatus::Error => "error",
    }
}

fn finished_block_count(blocks: &[Block]) -> usize {
    if blocks.last().is_some_and(|block| block.in_progress) {
        blocks.len() - 1
    } else {
        blocks.len()
    }
}

/// Caps how many PTY read chunks we drain per frame tick. `Pty::read` is
/// non-blocking, so without a cap a command that floods output (`yes`,
/// `cat` on a huge file) would pin this thread reading forever before a
/// frame ever gets a chance to render — this bounds that without needing
/// a channel/thread at all (see the M0 plan's backpressure Review Focus
/// item).
const DEFAULT_WINDOW_TITLE: &str = "MonkeyCode";
const MAX_PTY_READS_PER_TICK: usize = 64;
const PTY_READ_CHUNK_SIZE: usize = 4096;
const WAIT_MS: u64 = 10;
const SEARCH_MATCH_BACKGROUND: monkeycode_vt::Rgb = monkeycode_vt::Rgb { r: 0x8a, g: 0x6d, b: 0x00 };
const SEARCH_ACTIVE_MATCH_BACKGROUND: monkeycode_vt::Rgb =
    monkeycode_vt::Rgb { r: 0xe6, g: 0x9a, b: 0x00 };

fn size_to_grid(width: u32, height: u32, cell_size: (f32, f32)) -> (u16, u16) {
    let (cell_w, cell_h) = cell_size;
    let cols = ((width as f32 / cell_w).floor() as u16).max(1);
    let rows = ((height as f32 / cell_h).floor() as u16).max(1);
    (rows, cols)
}

const LINES_PER_WHEEL_NOTCH: f64 = 3.0;

fn accumulate_scroll_lines(accumulator: &mut f64, delta: MouseScrollDelta, cell_height: f32) -> i32 {
    let raw_lines = match delta {
        MouseScrollDelta::LineDelta(_, y) => y as f64 * LINES_PER_WHEEL_NOTCH,
        MouseScrollDelta::PixelDelta(position) if cell_height > 0.0 => {
            position.y / cell_height as f64
        }
        MouseScrollDelta::PixelDelta(_) => 0.0,
    };
    *accumulator += raw_lines;
    let whole_lines = accumulator.trunc();
    *accumulator -= whole_lines;
    whole_lines as i32
}

const MULTI_CLICK_WINDOW: Duration = Duration::from_millis(500);
const MULTI_CLICK_DISTANCE_PX: f64 = 4.0;
const BELL_FLASH_DURATION: Duration = Duration::from_millis(130);
const EXTERNAL_INPUT_FLASH_DURATION: Duration = Duration::from_millis(130);
const ACTIVITY_LOG_LIMIT: usize = 200;

fn flash_active(started: Instant, now: Instant, duration: Duration) -> bool {
    now.saturating_duration_since(started) < duration
}

fn bell_flash_active(started: Instant, now: Instant) -> bool {
    flash_active(started, now, BELL_FLASH_DURATION)
}

fn should_notify_agent_status_transition(previous: AgentStatus, current: AgentStatus) -> bool {
    previous == AgentStatus::Working
        && matches!(current, AgentStatus::Done | AgentStatus::Blocked | AgentStatus::Error)
}

fn should_fire_agent_status_notification(
    notifications_enabled: bool,
    previous: AgentStatus,
    current: AgentStatus,
) -> bool {
    notifications_enabled && should_notify_agent_status_transition(previous, current)
}

fn agent_status_for_panel(indicator_enabled: bool, status: AgentStatus) -> Option<AgentStatus> {
    indicator_enabled.then_some(status)
}

fn ctrl_click_url_to_open(clickable_urls_enabled: bool, url_at_point: Option<String>) -> Option<String> {
    if clickable_urls_enabled { url_at_point } else { None }
}

fn col_in_any_span(col: u16, spans: &[(u16, u16)]) -> bool {
    spans.iter().any(|&(start, end)| col >= start && col < end)
}

fn notify_agent_status_change(pane_title: Option<&str>, status: AgentStatus) {
    let title = pane_title.unwrap_or("Pane");
    let body = format!("{title} is now {}", agent_status_label(status));
    let _ = std::process::Command::new("notify-send")
        .arg("-a")
        .arg("MonkeyCode")
        .arg("--")
        .arg("Agent status changed")
        .arg(body)
        .spawn();
}

fn external_input_flash_active(started: Instant, now: Instant) -> bool {
    flash_active(started, now, EXTERNAL_INPUT_FLASH_DURATION)
}

fn pixel_to_cell(x: f64, y: f64, cell_size: (f32, f32), rows: u16, cols: u16) -> (u16, u16, CellEdge) {
    let (cell_w, cell_h) = cell_size;
    let col_f = if cell_w > 0.0 {
        (x / cell_w as f64).max(0.0)
    } else {
        0.0
    };
    let row_f = if cell_h > 0.0 {
        (y / cell_h as f64).max(0.0)
    } else {
        0.0
    };
    let col_floor = col_f.floor();
    let row = (row_f.floor() as u16).min(rows.saturating_sub(1));
    let col = (col_floor as u16).min(cols.saturating_sub(1));
    let edge = if col_f - col_floor >= 0.5 {
        CellEdge::Right
    } else {
        CellEdge::Left
    };
    (row, col, edge)
}

fn next_click_count(previous: Option<(Instant, f64, f64, u8)>, now: Instant, x: f64, y: f64) -> u8 {
    match previous {
        Some((previous_time, previous_x, previous_y, previous_count)) => {
            let within_time = now.saturating_duration_since(previous_time) <= MULTI_CLICK_WINDOW;
            let distance = ((x - previous_x).powi(2) + (y - previous_y).powi(2)).sqrt();
            if within_time && distance <= MULTI_CLICK_DISTANCE_PX {
                if previous_count >= 3 { 1 } else { previous_count + 1 }
            } else {
                1
            }
        }
        None => 1,
    }
}

fn selection_kind_for_click(click_count: u8, alt_held: bool) -> SelectionKind {
    if alt_held {
        return SelectionKind::Block;
    }
    match click_count {
        1 => SelectionKind::Simple,
        2 => SelectionKind::Semantic,
        _ => SelectionKind::Lines,
    }
}

const APP_ICON_RGBA: &[u8] = include_bytes!("../../assets/icons/monkeycode-32.rgba");

fn app_icon() -> Option<Icon> {
    Icon::from_rgba(APP_ICON_RGBA.to_vec(), 32, 32).ok()
}

fn clipboard_handle(clipboard: &mut Option<arboard::Clipboard>) -> Option<&mut arboard::Clipboard> {
    if clipboard.is_none() {
        *clipboard = arboard::Clipboard::new().ok();
    }
    clipboard.as_mut()
}

fn copy_to_clipboard(clipboard: &mut Option<arboard::Clipboard>, text: &str) {
    if let Some(cb) = clipboard_handle(clipboard) {
        let _ = cb.set_text(text.to_owned());
    }
}

fn read_clipboard(clipboard: &mut Option<arboard::Clipboard>) -> Option<String> {
    clipboard_handle(clipboard)?.get_text().ok()
}

fn is_openable_url(url: &str) -> bool {
    url.starts_with("https://") || url.starts_with("http://")
}

fn open_url_in_browser(url: &str) {
    if !is_openable_url(url) {
        return;
    }
    let _ = std::process::Command::new("xdg-open").arg(url).spawn();
}

const MENU_ITEM_HEIGHT_SCALE: f32 = 1.6;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum MenuAction {
    Copy,
    Paste,
    SelectAll,
    ClearScrollback,
    SplitHorizontal,
    SplitVertical,
    ClosePane,
    NewTab,
    NewAgentWorktree,
    Preferences,
}

impl MenuAction {
    fn label(self) -> &'static str {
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
            MenuAction::Preferences => "Preferences",
        }
    }

    fn is_edit_group(self) -> bool {
        matches!(
            self,
            MenuAction::Copy | MenuAction::Paste | MenuAction::SelectAll | MenuAction::ClearScrollback
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum PreferencesSection {
    #[default]
    Global,
    Features,
    Profiles,
    Layouts,
    Agents,
    Keybindings,
    Plugins,
    About,
}

impl PreferencesSection {
    const ALL: [PreferencesSection; 8] = [
        PreferencesSection::Global,
        PreferencesSection::Features,
        PreferencesSection::Profiles,
        PreferencesSection::Layouts,
        PreferencesSection::Agents,
        PreferencesSection::Keybindings,
        PreferencesSection::Plugins,
        PreferencesSection::About,
    ];

    fn label(self) -> &'static str {
        match self {
            PreferencesSection::Global => "Global",
            PreferencesSection::Features => "Features",
            PreferencesSection::Profiles => "Profiles",
            PreferencesSection::Layouts => "Layouts",
            PreferencesSection::Agents => "Agents",
            PreferencesSection::Keybindings => "Keybindings",
            PreferencesSection::Plugins => "Plugins",
            PreferencesSection::About => "About",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum ProfileAction {
    Create(String),
    Activate(String),
    Rename { from: String, to: String },
    Delete(String),
}

#[cfg(test)]
mod preferences_section_tests {
    use super::*;

    #[test]
    fn default_section_is_global() {
        assert_eq!(PreferencesSection::default(), PreferencesSection::Global);
    }

    #[test]
    fn all_lists_every_section_in_the_order_nestor_asked_for() {
        assert_eq!(
            PreferencesSection::ALL,
            [
                PreferencesSection::Global,
                PreferencesSection::Features,
                PreferencesSection::Profiles,
                PreferencesSection::Layouts,
                PreferencesSection::Agents,
                PreferencesSection::Keybindings,
                PreferencesSection::Plugins,
                PreferencesSection::About,
            ]
        );
    }

    #[test]
    fn every_section_has_a_distinct_human_readable_label() {
        let labels: Vec<&str> = PreferencesSection::ALL.iter().map(|section| section.label()).collect();
        let mut unique = labels.clone();
        unique.sort_unstable();
        unique.dedup();
        assert_eq!(labels.len(), unique.len());
    }

    #[test]
    fn opening_preferences_again_keeps_the_previously_selected_section() {
        let mut app = App::new(Config::default(), std::env::temp_dir().join("monkeycode-test-prefs-section.toml"));
        app.preferences_section = PreferencesSection::About;
        app.close_preferences();
        app.open_preferences();
        assert_eq!(app.preferences_section, PreferencesSection::About);
    }
}

#[cfg(test)]
mod profile_tests {
    use super::*;

    fn unique_config_path(tag: &str) -> PathBuf {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        std::env::temp_dir().join(format!("monkeycode-test-profiles-{tag}-{nanos}/monkeycode.toml"))
    }

    #[test]
    fn create_profile_saves_it_to_disk_and_marks_it_active() {
        let config_path = unique_config_path("create");
        let mut app = App::new(Config::default(), config_path);

        app.create_profile("trabajo".to_string());

        assert_eq!(app.config.active_profile, Some("trabajo".to_string()));
        assert_eq!(monkeycode_config::list_profiles(&app.profiles_dir), vec!["trabajo".to_string()]);
    }

    #[test]
    fn activate_profile_applies_its_font_and_colors_live() {
        let config_path = unique_config_path("activate");
        let mut app = App::new(Config::default(), config_path);

        let personal = Config {
            font_size: 24.0,
            colors: monkeycode_config::Theme {
                foreground: monkeycode_vt::Rgb { r: 1, g: 2, b: 3 },
                ..Config::default().colors
            },
            ..Config::default()
        };
        monkeycode_config::save_profile(&app.profiles_dir, "personal", &personal).unwrap();

        app.activate_profile("personal");

        assert_eq!(app.config.font_size, 24.0);
        assert_eq!(app.config.colors.foreground, monkeycode_vt::Rgb { r: 1, g: 2, b: 3 });
        assert_eq!(app.config.active_profile, Some("personal".to_string()));
    }

    #[test]
    fn activating_a_profile_that_does_not_exist_does_nothing() {
        let config_path = unique_config_path("activate_missing");
        let mut app = App::new(Config::default(), config_path);
        let before = app.config.clone();

        app.activate_profile("ghost");

        assert_eq!(app.config, before);
    }

    #[test]
    fn renaming_the_active_profile_keeps_the_active_pointer_pointing_at_the_new_name() {
        let config_path = unique_config_path("rename_active");
        let mut app = App::new(Config::default(), config_path);
        app.create_profile("trabajo".to_string());

        app.rename_profile("trabajo", "work");

        assert_eq!(app.config.active_profile, Some("work".to_string()));
        assert_eq!(monkeycode_config::list_profiles(&app.profiles_dir), vec!["work".to_string()]);
    }

    #[test]
    fn deleting_the_active_profile_falls_back_to_no_active_profile_without_crashing() {
        let config_path = unique_config_path("delete_active");
        let mut app = App::new(Config::default(), config_path);
        app.create_profile("trabajo".to_string());
        assert_eq!(app.config.active_profile, Some("trabajo".to_string()));

        app.delete_profile("trabajo");

        assert_eq!(app.config.active_profile, None);
        assert!(monkeycode_config::list_profiles(&app.profiles_dir).is_empty());
    }

    #[test]
    fn the_active_profile_survives_a_simulated_restart() {
        let config_path = unique_config_path("restart");
        let mut app = App::new(Config::default(), config_path.clone());
        app.create_profile("trabajo".to_string());
        app.close_preferences();

        let reloaded = Config::load_or_default(&config_path);

        assert_eq!(reloaded.active_profile, Some("trabajo".to_string()));
    }
}

fn context_menu_actions(has_selection: bool) -> Vec<MenuAction> {
    let mut actions = Vec::with_capacity(10);
    if has_selection {
        actions.push(MenuAction::Copy);
    }
    actions.push(MenuAction::Paste);
    actions.push(MenuAction::SelectAll);
    actions.push(MenuAction::ClearScrollback);
    actions.push(MenuAction::SplitHorizontal);
    actions.push(MenuAction::SplitVertical);
    actions.push(MenuAction::ClosePane);
    actions.push(MenuAction::NewTab);
    actions.push(MenuAction::NewAgentWorktree);
    actions.push(MenuAction::Preferences);
    actions
}

fn context_menu_separator_index(actions: &[MenuAction]) -> Option<usize> {
    let last_edit = actions.iter().rposition(|action| action.is_edit_group())?;
    let candidate = last_edit + 1;
    (candidate < actions.len()).then_some(candidate)
}

fn context_menu_width(cell_width: f32, actions: &[MenuAction]) -> f32 {
    let max_chars = actions
        .iter()
        .map(|action| action.label().chars().count())
        .max()
        .unwrap_or(0);
    max_chars as f32 * cell_width + cell_width
}

struct ContextMenu {
    x: f32,
    y: f32,
    item_width: f32,
    item_height: f32,
    actions: Vec<MenuAction>,
    hovered: Option<usize>,
}

fn position_menu_within_bounds(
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

fn build_context_menu(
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
    }
}

fn context_menu_hit_test(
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
fn open_or_reposition_context_menu(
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

fn resolve_context_menu_action(menu: &ContextMenu, mouse_x: f64, mouse_y: f64) -> Option<MenuAction> {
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

const TAB_HEIGHT_SCALE: f32 = 1.8;
const NEW_TAB_BUTTON_WIDTH_SCALE: f32 = 2.0;

fn tab_bar_height(cell_height: f32) -> f32 {
    cell_height * TAB_HEIGHT_SCALE
}

fn new_tab_button_width(cell_width: f32) -> f32 {
    cell_width * NEW_TAB_BUTTON_WIDTH_SCALE
}

fn tab_label_width(cell_width: f32, label: &str) -> f32 {
    label.chars().count() as f32 * cell_width + cell_width
}

const MIN_TAB_WIDTH_SCALE: f32 = 6.0;

fn min_tab_width(cell_width: f32) -> f32 {
    cell_width * MIN_TAB_WIDTH_SCALE
}

struct TabBar {
    x: f32,
    y: f32,
    width: f32,
    height: f32,
    new_tab_button_width: f32,
    labels: Vec<String>,
    widths: Vec<f32>,
}

fn tab_label<'a>(tab: &'a Tab, panes: &'a HashMap<PaneId, Pane>) -> &'a str {
    panes
        .get(&tab.focused)
        .and_then(|pane| pane.vt.title())
        .unwrap_or(tab.name.as_str())
}

fn build_tab_bar(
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

fn tab_bar_new_tab_button_hit_test(bar: &TabBar, mouse_x: f64, mouse_y: f64) -> bool {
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

fn tab_bar_tab_hit_test(bar: &TabBar, mouse_x: f64, mouse_y: f64) -> Option<usize> {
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

fn key_combo_from_event(modifiers: ModifiersState, key: &Key) -> Option<KeyCombo> {
    let key_token = match key {
        Key::Character(s) => s.to_lowercase(),
        Key::Named(named) => format!("{named:?}").to_lowercase(),
        _ => return None,
    };
    Some(KeyCombo::new(modifiers.control_key(), modifiers.shift_key(), key_token))
}

fn key_combo_from_egui_key(key: egui::Key, modifiers: egui::Modifiers) -> Option<KeyCombo> {
    if key == egui::Key::Escape || (!modifiers.ctrl && !modifiers.shift) {
        return None;
    }
    let name = key.name();
    if name.chars().count() != 1 {
        return None;
    }
    Some(KeyCombo::new(modifiers.ctrl, modifiers.shift, name))
}

fn shift_scroll_shortcut(named: &NamedKey) -> Option<Scroll> {
    match named {
        NamedKey::PageUp => Some(Scroll::PageUp),
        NamedKey::PageDown => Some(Scroll::PageDown),
        NamedKey::Home => Some(Scroll::Top),
        NamedKey::End => Some(Scroll::Bottom),
        _ => None,
    }
}

fn named_key_bytes(key: &NamedKey) -> Option<&'static [u8]> {
    match key {
        NamedKey::Enter => Some(b"\r"),
        NamedKey::Backspace => Some(&[0x7f]),
        NamedKey::Tab => Some(b"\t"),
        NamedKey::ArrowUp => Some(b"\x1b[A"),
        NamedKey::ArrowDown => Some(b"\x1b[B"),
        NamedKey::ArrowRight => Some(b"\x1b[C"),
        NamedKey::ArrowLeft => Some(b"\x1b[D"),
        NamedKey::Home => Some(b"\x1b[H"),
        NamedKey::End => Some(b"\x1b[F"),
        NamedKey::Delete => Some(b"\x1b[3~"),
        NamedKey::PageUp => Some(b"\x1b[5~"),
        NamedKey::PageDown => Some(b"\x1b[6~"),
        _ => None,
    }
}

fn key_event_to_bytes(event: &winit::event::KeyEvent) -> Option<Vec<u8>> {
    if let Key::Named(named) = &event.logical_key
        && let Some(bytes) = named_key_bytes(named)
    {
        return Some(bytes.to_vec());
    }
    event
        .text_with_all_modifiers()
        .map(|text| text.as_bytes().to_vec())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum KittyEventType {
    Press,
    Repeat,
    Release,
}

impl KittyEventType {
    fn code(self) -> u8 {
        match self {
            KittyEventType::Press => 1,
            KittyEventType::Repeat => 2,
            KittyEventType::Release => 3,
        }
    }
}

enum KittyNavForm {
    Letter(u8),
    Tilde(u16),
}

fn kitty_special_key_code(named: &NamedKey) -> Option<u32> {
    match named {
        NamedKey::Escape => Some(27),
        NamedKey::Enter => Some(13),
        NamedKey::Tab => Some(9),
        NamedKey::Backspace => Some(127),
        _ => None,
    }
}

fn kitty_nav_form(named: &NamedKey) -> Option<KittyNavForm> {
    match named {
        NamedKey::ArrowUp => Some(KittyNavForm::Letter(b'A')),
        NamedKey::ArrowDown => Some(KittyNavForm::Letter(b'B')),
        NamedKey::ArrowRight => Some(KittyNavForm::Letter(b'C')),
        NamedKey::ArrowLeft => Some(KittyNavForm::Letter(b'D')),
        NamedKey::Home => Some(KittyNavForm::Letter(b'H')),
        NamedKey::End => Some(KittyNavForm::Letter(b'F')),
        NamedKey::Delete => Some(KittyNavForm::Tilde(3)),
        NamedKey::PageUp => Some(KittyNavForm::Tilde(5)),
        NamedKey::PageDown => Some(KittyNavForm::Tilde(6)),
        _ => None,
    }
}

fn kitty_modifier_value(modifiers: ModifiersState) -> u16 {
    let mut bits: u16 = 0;
    if modifiers.shift_key() {
        bits |= 1;
    }
    if modifiers.alt_key() {
        bits |= 2;
    }
    if modifiers.control_key() {
        bits |= 4;
    }
    if modifiers.super_key() {
        bits |= 8;
    }
    1 + bits
}

fn kitty_codepoint_without_modifiers(event: &winit::event::KeyEvent) -> Option<u32> {
    match event.key_without_modifiers() {
        Key::Character(s) => s.chars().next().map(|c| c as u32),
        _ => None,
    }
}

// Maps a physical key to the codepoint it produces on a reference US/ANSI
// QWERTY layout, independent of the keyboard's actual active layout. This is
// the "base layout key" the kitty keyboard protocol's alternate-key reporting
// (flag 4) asks for. The protocol's other alternate field, the layout's
// actual shifted-key, is deliberately left unset: winit exposes no API to
// query what the *active* layout produces for Shift+<physical key> without
// that modifier currently held, and guessing via a hardcoded US-layout shift
// table would be actively wrong on non-US layouts, not just incomplete.
fn kitty_base_layout_codepoint(physical_key: PhysicalKey) -> Option<u32> {
    let PhysicalKey::Code(code) = physical_key else {
        return None;
    };
    let c = match code {
        KeyCode::KeyA => 'a',
        KeyCode::KeyB => 'b',
        KeyCode::KeyC => 'c',
        KeyCode::KeyD => 'd',
        KeyCode::KeyE => 'e',
        KeyCode::KeyF => 'f',
        KeyCode::KeyG => 'g',
        KeyCode::KeyH => 'h',
        KeyCode::KeyI => 'i',
        KeyCode::KeyJ => 'j',
        KeyCode::KeyK => 'k',
        KeyCode::KeyL => 'l',
        KeyCode::KeyM => 'm',
        KeyCode::KeyN => 'n',
        KeyCode::KeyO => 'o',
        KeyCode::KeyP => 'p',
        KeyCode::KeyQ => 'q',
        KeyCode::KeyR => 'r',
        KeyCode::KeyS => 's',
        KeyCode::KeyT => 't',
        KeyCode::KeyU => 'u',
        KeyCode::KeyV => 'v',
        KeyCode::KeyW => 'w',
        KeyCode::KeyX => 'x',
        KeyCode::KeyY => 'y',
        KeyCode::KeyZ => 'z',
        KeyCode::Digit0 => '0',
        KeyCode::Digit1 => '1',
        KeyCode::Digit2 => '2',
        KeyCode::Digit3 => '3',
        KeyCode::Digit4 => '4',
        KeyCode::Digit5 => '5',
        KeyCode::Digit6 => '6',
        KeyCode::Digit7 => '7',
        KeyCode::Digit8 => '8',
        KeyCode::Digit9 => '9',
        KeyCode::Backquote => '`',
        KeyCode::Minus => '-',
        KeyCode::Equal => '=',
        KeyCode::BracketLeft => '[',
        KeyCode::BracketRight => ']',
        KeyCode::Backslash => '\\',
        KeyCode::Semicolon => ';',
        KeyCode::Quote => '\'',
        KeyCode::Comma => ',',
        KeyCode::Period => '.',
        KeyCode::Slash => '/',
        _ => return None,
    };
    Some(c as u32)
}

fn kitty_text_codepoints_param(text: &str) -> String {
    text.chars().map(|c| (c as u32).to_string()).collect::<Vec<_>>().join(":")
}

#[allow(clippy::too_many_arguments)]
fn kitty_u_sequence(
    code: u32,
    base_layout_code: Option<u32>,
    mods_value: u16,
    report_events: bool,
    event_type: KittyEventType,
    needs_params: bool,
    associated_text: Option<&str>,
) -> Vec<u8> {
    let code_param = match base_layout_code {
        Some(base) => format!("{code}::{base}"),
        None => code.to_string(),
    };
    let text_param = associated_text
        .filter(|t| !t.is_empty())
        .map(|t| format!(";{}", kitty_text_codepoints_param(t)))
        .unwrap_or_default();

    if !needs_params && text_param.is_empty() {
        return format!("\x1b[{code_param}u").into_bytes();
    }
    if report_events {
        format!("\x1b[{code_param};{mods_value}:{}{text_param}u", event_type.code()).into_bytes()
    } else {
        format!("\x1b[{code_param};{mods_value}{text_param}u").into_bytes()
    }
}

fn kitty_nav_sequence(
    form: KittyNavForm,
    mods_value: u16,
    report_events: bool,
    event_type: KittyEventType,
    needs_params: bool,
) -> Vec<u8> {
    match form {
        KittyNavForm::Letter(final_byte) => {
            if !needs_params {
                return vec![0x1b, b'[', final_byte];
            }
            let params = if report_events {
                format!("1;{mods_value}:{}", event_type.code())
            } else {
                format!("1;{mods_value}")
            };
            format!("\x1b[{params}{}", final_byte as char).into_bytes()
        }
        KittyNavForm::Tilde(number) => {
            if !needs_params {
                return format!("\x1b[{number}~").into_bytes();
            }
            let params = if report_events {
                format!("{number};{mods_value}:{}", event_type.code())
            } else {
                format!("{number};{mods_value}")
            };
            format!("\x1b[{params}~").into_bytes()
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn kitty_encode_key(
    key: &Key,
    physical_key: PhysicalKey,
    codepoint_without_modifiers: Option<u32>,
    text: Option<&str>,
    modifiers: ModifiersState,
    flags: u8,
    event_type: KittyEventType,
) -> Option<Vec<u8>> {
    let report_events = flags & KITTY_FLAG_REPORT_EVENT_TYPES != 0;
    let escalate_special = flags != 0;
    let mods_value = kitty_modifier_value(modifiers);
    let needs_params = mods_value != 1 || report_events;

    if let Key::Named(named) = key {
        if let Some(code) = kitty_special_key_code(named) {
            if !escalate_special {
                return None;
            }
            return Some(kitty_u_sequence(code, None, mods_value, report_events, event_type, needs_params, None));
        }
        if let Some(form) = kitty_nav_form(named) {
            if !escalate_special {
                return None;
            }
            return Some(kitty_nav_sequence(form, mods_value, report_events, event_type, needs_params));
        }
    }

    if flags & KITTY_FLAG_REPORT_ALL_KEYS == 0 {
        return None;
    }
    let codepoint = codepoint_without_modifiers?;
    let base_layout_code = (flags & KITTY_FLAG_REPORT_ALTERNATE_KEYS != 0)
        .then(|| kitty_base_layout_codepoint(physical_key))
        .flatten()
        .filter(|&base| base != codepoint);
    let associated_text = (flags & KITTY_FLAG_REPORT_ASSOCIATED_TEXT != 0
        && event_type != KittyEventType::Release)
        .then_some(text)
        .flatten();
    Some(kitty_u_sequence(
        codepoint,
        base_layout_code,
        mods_value,
        report_events,
        event_type,
        needs_params,
        associated_text,
    ))
}

fn kitty_key_event_to_bytes(
    event: &winit::event::KeyEvent,
    modifiers: ModifiersState,
    flags: u8,
    event_type: KittyEventType,
) -> Option<Vec<u8>> {
    kitty_encode_key(
        &event.logical_key,
        event.physical_key,
        kitty_codepoint_without_modifiers(event),
        event.text.as_deref(),
        modifiers,
        flags,
        event_type,
    )
}

fn window_rect_below_tab_bar(cell_height: f32, width: f32, height: f32) -> PixelRect {
    let bar_height = tab_bar_height(cell_height);
    PixelRect {
        x: 0.0,
        y: bar_height,
        width,
        height: (height - bar_height).max(0.0),
    }
}

fn alt_arrow_direction(named: &NamedKey) -> Option<layout::Direction> {
    match named {
        NamedKey::ArrowUp => Some(layout::Direction::Up),
        NamedKey::ArrowDown => Some(layout::Direction::Down),
        NamedKey::ArrowLeft => Some(layout::Direction::Left),
        NamedKey::ArrowRight => Some(layout::Direction::Right),
        _ => None,
    }
}

type PanelRenderData = (
    u64,
    PixelRect,
    Vec<Cell>,
    u16,
    u16,
    Option<(u16, u16, monkeycode_vt::CursorShape)>,
    monkeycode_vt::Damage,
    bool,
    bool,
    bool,
    Option<monkeycode_vt::AgentStatus>,
);

struct App {
    config: Config,
    config_path: PathBuf,
    profiles_dir: PathBuf,
    profile_new_name: String,
    profile_rename_target: Option<String>,
    profile_rename_name: String,
    window: Option<&'static Window>,
    renderer: Option<Renderer<'static>>,
    tabs: Vec<Tab>,
    active_tab: usize,
    panes: HashMap<PaneId, Pane>,
    next_pane_id: u64,
    next_tab_number: u64,
    broadcast_input: bool,
    cell_size: (f32, f32),
    resize_dirty: bool,
    scroll_dirty: bool,
    selection_dirty: bool,
    layout_dirty: bool,
    modifiers: ModifiersState,
    scale_factor: f64,
    mouse_pos: (f64, f64),
    hovered_url: Option<(PaneId, u16, u16, u16)>,
    context_menu: Option<ContextMenu>,
    context_menu_dirty: bool,
    preferences_open: bool,
    preferences_dirty: bool,
    preferences_section: PreferencesSection,
    search_open: bool,
    search_dirty: bool,
    search_query: String,
    search_request_focus: bool,
    keybinding_capture: Option<KeyAction>,
    keybinding_last_swap: Option<(KeyAction, KeyAction)>,
    layout_name_input: String,
    agent_branch_input: String,
    agent_task_input: String,
    agent_worktree_error: Option<String>,
    about_icon_texture: Option<egui::TextureHandle>,
    clipboard: Option<arboard::Clipboard>,
    window_title: String,
    control_socket: Option<ControlSocketServer>,
    control_subscriptions: Vec<ControlSubscription>,
    activity_log: VecDeque<ActivityLogEntry>,
}

impl App {
    fn new(config: Config, config_path: PathBuf) -> App {
        let profiles_dir = monkeycode_config::profiles_dir(&config_path);
        let cell_size = Renderer::measure_cell_size(&config.font_family, config.font_size);
        let control_socket_enabled = config.features.control_socket;

        // Default starting grid before we have a real window size; the
        // first Resized event (always delivered before first draw on
        // winit/Wayland) corrects this to the window's actual size.
        let (rows, cols) = (24u16, 80u16);
        let pane_id = PaneId::new(0);
        let pane = Pane::spawn(rows, cols, &config).expect("failed to spawn shell in pty");
        let mut panes = HashMap::new();
        panes.insert(pane_id, pane);
        let tab = Tab::single_pane("1", pane_id);

        App {
            config,
            config_path,
            profiles_dir,
            profile_new_name: String::new(),
            profile_rename_target: None,
            profile_rename_name: String::new(),
            window: None,
            renderer: None,
            tabs: vec![tab],
            active_tab: 0,
            panes,
            next_pane_id: 0,
            next_tab_number: 1,
            broadcast_input: false,
            cell_size,
            resize_dirty: false,
            scroll_dirty: false,
            selection_dirty: false,
            layout_dirty: false,
            modifiers: ModifiersState::empty(),
            scale_factor: 1.0,
            mouse_pos: (0.0, 0.0),
            hovered_url: None,
            context_menu: None,
            context_menu_dirty: false,
            preferences_open: false,
            preferences_dirty: false,
            preferences_section: PreferencesSection::default(),
            search_open: false,
            search_dirty: false,
            search_query: String::new(),
            search_request_focus: false,
            keybinding_capture: None,
            keybinding_last_swap: None,
            layout_name_input: String::new(),
            agent_branch_input: String::new(),
            agent_task_input: String::new(),
            agent_worktree_error: None,
            about_icon_texture: None,
            clipboard: None,
            window_title: DEFAULT_WINDOW_TITLE.to_string(),
            control_socket: control_socket_enabled.then(ControlSocketServer::spawn).and_then(|result| {
                result
                    .inspect_err(|err| eprintln!("monkeycode: control socket disabled: {err}"))
                    .ok()
            }),
            control_subscriptions: Vec::new(),
            activity_log: VecDeque::new(),
        }
    }

    fn handle_context_menu_click(&mut self, event_loop: &ActiveEventLoop, x: f64, y: f64) {
        let Some(menu) = self.context_menu.take() else {
            return;
        };
        self.context_menu_dirty = true;
        let Some(action) = resolve_context_menu_action(&menu, x, y) else {
            return;
        };
        match action {
            MenuAction::SplitHorizontal => {
                self.split_focused(layout::Orientation::Horizontal);
                return;
            }
            MenuAction::SplitVertical => {
                self.split_focused(layout::Orientation::Vertical);
                return;
            }
            MenuAction::ClosePane => {
                self.close_focused_pane(event_loop);
                return;
            }
            MenuAction::NewTab => {
                self.new_tab();
                return;
            }
            MenuAction::NewAgentWorktree => {
                self.open_agent_worktrees();
                return;
            }
            MenuAction::Preferences => {
                self.open_preferences();
                return;
            }
            MenuAction::Copy | MenuAction::Paste | MenuAction::SelectAll | MenuAction::ClearScrollback => {}
        }
        let Some(pane_id) = self.tabs.get(self.active_tab).map(|tab| tab.focused) else {
            return;
        };
        let Some(pane) = self.panes.get_mut(&pane_id) else {
            return;
        };
        match action {
            MenuAction::Copy => {
                if let Some(text) = pane.vt.selected_text().filter(|t| !t.is_empty()) {
                    copy_to_clipboard(&mut self.clipboard, &text);
                }
            }
            MenuAction::Paste => {
                if let Some(text) = read_clipboard(&mut self.clipboard) {
                    if pane.vt.has_selection() {
                        pane.vt.clear_selection();
                        self.selection_dirty = true;
                    }
                    if pane.vt.is_scrolled_back() {
                        pane.vt.scroll(Scroll::Bottom);
                        self.scroll_dirty = true;
                    }
                    let _ = pane.pty.write(text.as_bytes());
                }
            }
            MenuAction::SelectAll => {
                pane.vt.select_all();
                self.selection_dirty = true;
            }
            MenuAction::ClearScrollback => {
                pane.vt.clear_scrollback();
                self.scroll_dirty = true;
            }
            MenuAction::SplitHorizontal
            | MenuAction::SplitVertical
            | MenuAction::ClosePane
            | MenuAction::NewTab
            | MenuAction::NewAgentWorktree
            | MenuAction::Preferences => unreachable!(),
        }
    }

    fn open_preferences(&mut self) {
        self.context_menu = None;
        self.context_menu_dirty = true;
        self.preferences_open = true;
        self.preferences_dirty = true;
    }

    fn close_preferences(&mut self) {
        self.preferences_open = false;
        self.preferences_dirty = true;
        self.keybinding_capture = None;
        self.keybinding_last_swap = None;
        let _ = self.config.save(&self.config_path);
    }

    fn open_search(&mut self) {
        self.context_menu = None;
        self.context_menu_dirty = true;
        self.search_open = true;
        self.search_request_focus = true;
        self.search_dirty = true;
        if !self.search_query.is_empty()
            && let Some(pane_id) = self.tabs.get(self.active_tab).map(|tab| tab.focused)
            && let Some(pane) = self.panes.get_mut(&pane_id)
        {
            let query = self.search_query.clone();
            if let Some(m) = pane.vt.set_search_query(&query) {
                pane.vt.reveal_absolute_line(m.absolute_line);
                self.scroll_dirty = true;
            }
        }
    }

    fn close_search(&mut self) {
        self.search_open = false;
        self.search_dirty = true;
        if let Some(pane_id) = self.tabs.get(self.active_tab).map(|tab| tab.focused)
            && let Some(pane) = self.panes.get_mut(&pane_id)
        {
            pane.vt.clear_search();
        }
    }

    fn search_next(&mut self) {
        if let Some(pane_id) = self.tabs.get(self.active_tab).map(|tab| tab.focused)
            && let Some(pane) = self.panes.get_mut(&pane_id)
            && let Some(m) = pane.vt.search_next_match()
        {
            pane.vt.reveal_absolute_line(m.absolute_line);
            self.scroll_dirty = true;
        }
        self.search_dirty = true;
    }

    fn search_prev(&mut self) {
        if let Some(pane_id) = self.tabs.get(self.active_tab).map(|tab| tab.focused)
            && let Some(pane) = self.panes.get_mut(&pane_id)
            && let Some(m) = pane.vt.search_prev_match()
        {
            pane.vt.reveal_absolute_line(m.absolute_line);
            self.scroll_dirty = true;
        }
        self.search_dirty = true;
    }

    fn update_preferences_panel(&mut self) -> Option<egui::FullOutput> {
        if !self.preferences_open {
            return None;
        }
        let window = self.window?;
        let renderer = self.renderer.as_mut()?;

        let raw_input = renderer.egui_take_input(window);
        let ctx = renderer.egui_context();

        let mut keybindings_draft = self.config.keybindings.clone();
        let mut keybinding_capture = self.keybinding_capture;
        let mut keybinding_last_swap = self.keybinding_last_swap;
        let was_capturing_keybinding = keybinding_capture.is_some();

        let mut font_size = self.config.font_size;
        let mut opacity = self.config.colors.background_opacity;
        let mut foreground = [
            self.config.colors.foreground.r,
            self.config.colors.foreground.g,
            self.config.colors.foreground.b,
        ];
        let mut background = [
            self.config.colors.background.r,
            self.config.colors.background.g,
            self.config.colors.background.b,
        ];
        let mut divider = [
            self.config.colors.divider_color.r,
            self.config.colors.divider_color.g,
            self.config.colors.divider_color.b,
        ];
        let mut focus_border = [
            self.config.colors.focus_border_color.r,
            self.config.colors.focus_border_color.g,
            self.config.colors.focus_border_color.b,
        ];
        let mut selection_enabled = self.config.colors.selection_background.is_some();
        let fallback_selection = self.config.colors.selection_background.unwrap_or(self.config.colors.foreground);
        let mut selection = [fallback_selection.r, fallback_selection.g, fallback_selection.b];
        let mut features = self.config.features;
        let mut should_close = false;
        let mut section = self.preferences_section;
        let mut layout_name_input = self.layout_name_input.clone();
        let layouts_dir = layouts_dir_for(&self.config_path);
        let saved_layout_names = saved_layouts::list_layout_names(&layouts_dir);
        let mut save_layout_requested = false;
        let mut load_layout_requested: Option<String> = None;

        let mut agent_branch_input = self.agent_branch_input.clone();
        let mut agent_task_input = self.agent_task_input.clone();
        let agent_worktree_error = self.agent_worktree_error.clone();
        let focused_pane_cwd_for_agents = self
            .tabs
            .get(self.active_tab)
            .map(|tab| tab.focused)
            .and_then(|id| self.panes.get(&id))
            .and_then(|pane| pane.vt.cwd())
            .map(PathBuf::from)
            .or_else(|| std::env::current_dir().ok())
            .unwrap_or_else(|| PathBuf::from("."));
        let agent_repo_root = (section == PreferencesSection::Agents)
            .then(|| agent_worktree::repo_toplevel(&focused_pane_cwd_for_agents))
            .flatten();
        let agent_worktrees = agent_repo_root
            .as_deref()
            .map(agent_worktree::list_agent_worktrees)
            .unwrap_or_default();
        let mut agent_create_requested = false;
        let mut agent_open_requested: Option<PathBuf> = None;

        let profiles = monkeycode_config::list_profiles(&self.profiles_dir);
        let active_profile = self.config.active_profile.clone();
        let mut profile_new_name = self.profile_new_name.clone();
        let mut profile_rename_target = self.profile_rename_target.clone();
        let mut profile_rename_name = self.profile_rename_name.clone();
        let mut profile_action: Option<ProfileAction> = None;

        let about_icon_texture = self.about_icon_texture.get_or_insert_with(|| {
            ctx.load_texture(
                "monkeycode-about-icon",
                egui::ColorImage::from_rgba_unmultiplied([32, 32], APP_ICON_RGBA),
                egui::TextureOptions::default(),
            )
        });
        let about_icon_id = about_icon_texture.id();
        let about_icon_size = about_icon_texture.size_vec2();

        let full_output = ctx.run_pass(raw_input, |ctx| {
            egui::Window::new("Preferences")
                .collapsible(false)
                .resizable(false)
                .default_size([560.0, 420.0])
                .show(ctx, |ui| {
                    egui::Panel::left("preferences_nav")
                        .resizable(false)
                        .exact_size(140.0)
                        .show(ui, |ui| {
                            for candidate in PreferencesSection::ALL {
                                ui.selectable_value(&mut section, candidate, candidate.label());
                            }
                        });
                    egui::CentralPanel::default().show(ui, |ui| {
                        match section {
                            PreferencesSection::Global => {
                                ui.heading("Global");
                                ui.label("Font, transparency, and the colors MonkeyCode draws with.");
                                ui.add_space(8.0);

                                ui.label(egui::RichText::new("Font").strong());
                                ui.add(
                                    egui::Slider::new(
                                        &mut font_size,
                                        monkeycode_config::MIN_FONT_SIZE
                                            ..=monkeycode_config::MAX_FONT_SIZE,
                                    )
                                    .text("Font size"),
                                );
                                ui.add(
                                    egui::Slider::new(&mut opacity, 0.0..=1.0)
                                        .text("Background opacity"),
                                );

                                ui.add_space(10.0);
                                ui.separator();
                                ui.add_space(6.0);
                                ui.label(egui::RichText::new("Colors").strong());
                                ui.horizontal(|ui| {
                                    ui.label("Foreground");
                                    ui.color_edit_button_srgb(&mut foreground);
                                });
                                ui.horizontal(|ui| {
                                    ui.label("Background");
                                    ui.color_edit_button_srgb(&mut background);
                                });
                                ui.horizontal(|ui| {
                                    ui.label("Divider");
                                    ui.color_edit_button_srgb(&mut divider);
                                });
                                ui.horizontal(|ui| {
                                    ui.label("Focus border");
                                    ui.color_edit_button_srgb(&mut focus_border);
                                });
                                ui.horizontal(|ui| {
                                    ui.checkbox(&mut selection_enabled, "Custom selection color");
                                    if selection_enabled {
                                        ui.color_edit_button_srgb(&mut selection);
                                    }
                                });
                            }
                            PreferencesSection::Features => {
                                ui.heading("Features");
                                ui.checkbox(
                                    &mut features.agent_status_indicator,
                                    "Agent status indicator",
                                );
                                ui.checkbox(&mut features.external_input_flash, "External input flash");
                                ui.checkbox(&mut features.bell_flash, "Bell flash");
                                ui.checkbox(
                                    &mut features.agent_notifications,
                                    "Desktop notifications on agent status change",
                                );
                                ui.checkbox(&mut features.clickable_urls, "Clickable URLs (Ctrl+click)");
                                ui.add_space(8.0);
                                ui.separator();
                                ui.checkbox(&mut features.control_socket, "Control socket");
                                ui.label(
                                    "Lets other processes running as you read/write panes over \
                                     a local Unix socket (same-user only). Takes effect on the \
                                     next restart.",
                                );
                            }
                            PreferencesSection::Profiles => {
                                ui.heading("Profiles");
                                ui.label(
                                    "Save the current font/color setup under a name and \
                                     switch between saved setups any time.",
                                );
                                ui.add_space(8.0);

                                if profiles.is_empty() {
                                    ui.label("No saved profiles yet.");
                                }
                                for name in &profiles {
                                    let is_active = active_profile.as_deref() == Some(name.as_str());
                                    let is_renaming = profile_rename_target.as_deref() == Some(name.as_str());
                                    ui.horizontal(|ui| {
                                        if is_renaming {
                                            ui.text_edit_singleline(&mut profile_rename_name);
                                            if ui.button("Save").clicked() {
                                                profile_action = Some(ProfileAction::Rename {
                                                    from: name.clone(),
                                                    to: profile_rename_name.clone(),
                                                });
                                                profile_rename_target = None;
                                            }
                                            if ui.button("Cancel").clicked() {
                                                profile_rename_target = None;
                                            }
                                        } else {
                                            let label = if is_active {
                                                format!("{name} (active)")
                                            } else {
                                                name.clone()
                                            };
                                            ui.label(label);
                                            if !is_active && ui.button("Activate").clicked() {
                                                profile_action = Some(ProfileAction::Activate(name.clone()));
                                            }
                                            if ui.button("Rename").clicked() {
                                                profile_rename_target = Some(name.clone());
                                                profile_rename_name = name.clone();
                                            }
                                            if ui.button("Delete").clicked() {
                                                profile_action = Some(ProfileAction::Delete(name.clone()));
                                            }
                                        }
                                    });
                                }

                                ui.add_space(8.0);
                                ui.separator();
                                ui.horizontal(|ui| {
                                    ui.text_edit_singleline(&mut profile_new_name);
                                    let can_create = !profile_new_name.trim().is_empty();
                                    if ui.add_enabled(can_create, egui::Button::new("Save as new profile")).clicked()
                                    {
                                        profile_action = Some(ProfileAction::Create(profile_new_name.clone()));
                                        profile_new_name.clear();
                                    }
                                });
                            }
                            PreferencesSection::Layouts => {
                                ui.heading("Layouts");
                                ui.label(
                                    "Saves the structure of your tabs and splits, and each \
                                     pane's working directory. Loading a layout opens it as \
                                     new tabs - it cannot restore shell history or a running \
                                     program, only where things were and what was divided \
                                     how.",
                                );
                                ui.horizontal(|ui| {
                                    ui.label("Name");
                                    ui.text_edit_singleline(&mut layout_name_input);
                                    let can_save = !layout_name_input.trim().is_empty();
                                    if ui
                                        .add_enabled(can_save, egui::Button::new("Save current layout"))
                                        .clicked()
                                    {
                                        save_layout_requested = true;
                                    }
                                });
                                ui.separator();
                                if saved_layout_names.is_empty() {
                                    ui.label("No saved layouts yet.");
                                } else {
                                    for name in &saved_layout_names {
                                        ui.horizontal(|ui| {
                                            ui.label(name);
                                            if ui.button("Load").clicked() {
                                                load_layout_requested = Some(name.clone());
                                            }
                                        });
                                    }
                                }
                            }
                            PreferencesSection::Agents => {
                                ui.heading("Agents");
                                ui.label(
                                    "Creates a git worktree for a new branch, then opens a new \
                                     tab in it. With a task description, types (but does not \
                                     run) `claude -p \"...\"` in that tab so you can review it \
                                     before pressing Enter.",
                                );
                                ui.add_space(8.0);
                                ui.horizontal(|ui| {
                                    ui.label("Branch");
                                    ui.text_edit_singleline(&mut agent_branch_input);
                                });
                                ui.horizontal(|ui| {
                                    ui.label("Task (optional)");
                                    ui.text_edit_singleline(&mut agent_task_input);
                                });
                                let can_create = !agent_branch_input.trim().is_empty();
                                if ui
                                    .add_enabled(can_create, egui::Button::new("Create worktree + pane"))
                                    .clicked()
                                {
                                    agent_create_requested = true;
                                }
                                if let Some(err) = &agent_worktree_error {
                                    ui.label(format!("Error: {err}"));
                                }
                                ui.separator();
                                if agent_repo_root.is_none() {
                                    ui.label("The focused pane is not inside a git repository.");
                                } else if agent_worktrees.is_empty() {
                                    ui.label("No agent worktrees created yet.");
                                } else {
                                    for entry in &agent_worktrees {
                                        ui.horizontal(|ui| {
                                            let label = match &entry.branch {
                                                Some(branch) => format!("{branch} - {}", entry.path.display()),
                                                None => entry.path.display().to_string(),
                                            };
                                            ui.label(label);
                                            if ui.button("Open pane here").clicked() {
                                                agent_open_requested = Some(entry.path.clone());
                                            }
                                        });
                                    }
                                }
                            }
                            PreferencesSection::Keybindings => {
                                ui.heading("Keybindings");
                                ui.label(
                                    "Click a shortcut, then press the new key combination \
                                     (Ctrl/Shift + a letter or digit).",
                                );
                                ui.add_space(4.0);
                                egui::Grid::new("keybindings_grid")
                                    .num_columns(2)
                                    .striped(true)
                                    .show(ui, |ui| {
                                        for action in KeyAction::ALL {
                                            ui.label(action.label());
                                            let is_capturing = keybinding_capture == Some(action);
                                            let button_label = if is_capturing {
                                                "Press a key…".to_string()
                                            } else {
                                                keybindings_draft.get(action).format()
                                            };
                                            if ui.button(button_label).clicked() {
                                                keybinding_last_swap = None;
                                                keybinding_capture =
                                                    if is_capturing { None } else { Some(action) };
                                            }
                                            ui.end_row();
                                        }
                                    });
                                if let Some(action) = keybinding_capture {
                                    ui.add_space(4.0);
                                    ui.label(format!(
                                        "Waiting for a new shortcut for \"{}\" - Esc cancels.",
                                        action.label()
                                    ));
                                    let events = ctx.input(|input| input.events.clone());
                                    for event in &events {
                                        if let egui::Event::Key {
                                            key: egui::Key::Escape,
                                            pressed: true,
                                            ..
                                        } = event
                                        {
                                            keybinding_capture = None;
                                            break;
                                        }
                                        if let egui::Event::Key {
                                            key,
                                            pressed: true,
                                            repeat: false,
                                            modifiers,
                                            ..
                                        } = event
                                            && let Some(combo) =
                                                key_combo_from_egui_key(*key, *modifiers)
                                        {
                                            let displaced = keybindings_draft.set(action, combo);
                                            keybinding_last_swap =
                                                displaced.map(|other| (action, other));
                                            keybinding_capture = None;
                                            break;
                                        }
                                    }
                                } else if let Some((remapped, displaced)) = keybinding_last_swap {
                                    ui.add_space(4.0);
                                    ui.label(format!(
                                        "Swapped shortcuts: \"{}\" and \"{}\" traded bindings.",
                                        remapped.label(),
                                        displaced.label()
                                    ));
                                }
                            }
                            PreferencesSection::Plugins => {
                                ui.heading("Plugins");
                                ui.label(
                                    "MonkeyCode has no plugin system today - no extension API, \
                                     no sandboxing, no loading mechanism. Coming later, not yet \
                                     designed.",
                                );
                            }
                            PreferencesSection::About => {
                                ui.horizontal(|ui| {
                                    ui.image((about_icon_id, about_icon_size));
                                    ui.vertical(|ui| {
                                        ui.heading("MonkeyCode");
                                        ui.label(format!(
                                            "Version {}",
                                            env!("CARGO_PKG_VERSION")
                                        ));
                                    });
                                });
                                ui.separator();
                                ui.label(
                                    "GPU-accelerated terminal emulator for Linux/GNOME/Wayland, \
                                     built in Rust on top of alacritty_terminal, wgpu and \
                                     glyphon.",
                                );
                                ui.add_space(8.0);
                                ui.label("Repository: local project, not published yet.");
                            }
                        }
                        ui.separator();
                        if ui.button("Close").clicked() {
                            should_close = true;
                        }
                    });
                });
            if !was_capturing_keybinding && ctx.input(|input| input.key_pressed(egui::Key::Escape)) {
                should_close = true;
            }
        });

        self.preferences_section = section;
        self.profile_new_name = profile_new_name;
        self.profile_rename_target = profile_rename_target;
        self.profile_rename_name = profile_rename_name;
        self.keybinding_capture = keybinding_capture;
        self.keybinding_last_swap = keybinding_last_swap;
        if keybindings_draft != self.config.keybindings {
            self.config.keybindings = keybindings_draft;
        }
        if features != self.config.features {
            self.config.features = features;
        }
        self.layout_name_input = layout_name_input;
        self.agent_branch_input = agent_branch_input;
        self.agent_task_input = agent_task_input;

        renderer.egui_handle_platform_output(window, full_output.platform_output.clone());

        if save_layout_requested {
            let name = self.layout_name_input.trim().to_string();
            if !name.is_empty() {
                self.save_current_layout_as(name);
            }
        }
        if let Some(name) = load_layout_requested {
            self.load_saved_layout(&name);
        }
        if agent_create_requested {
            let branch = self.agent_branch_input.trim().to_string();
            let task = self.agent_task_input.trim().to_string();
            self.request_agent_worktree(&branch, &task);
        }
        if let Some(path) = agent_open_requested {
            self.open_pane_for_worktree(path, "");
        }

        let new_font_size = monkeycode_config::clamp_font_size(font_size);
        if new_font_size != self.config.font_size {
            self.apply_font_size_change(new_font_size);
        }

        let new_opacity = monkeycode_config::clamp_opacity(opacity);
        let new_foreground =
            monkeycode_vt::Rgb { r: foreground[0], g: foreground[1], b: foreground[2] };
        let new_background =
            monkeycode_vt::Rgb { r: background[0], g: background[1], b: background[2] };
        let new_divider = monkeycode_vt::Rgb { r: divider[0], g: divider[1], b: divider[2] };
        let new_focus_border =
            monkeycode_vt::Rgb { r: focus_border[0], g: focus_border[1], b: focus_border[2] };
        let new_selection = selection_enabled
            .then(|| monkeycode_vt::Rgb { r: selection[0], g: selection[1], b: selection[2] });

        let colors_changed = new_opacity != self.config.colors.background_opacity
            || new_foreground != self.config.colors.foreground
            || new_background != self.config.colors.background
            || new_divider != self.config.colors.divider_color
            || new_focus_border != self.config.colors.focus_border_color
            || new_selection != self.config.colors.selection_background;
        if colors_changed {
            self.config.colors.background_opacity = new_opacity;
            self.config.colors.foreground = new_foreground;
            self.config.colors.background = new_background;
            self.config.colors.divider_color = new_divider;
            self.config.colors.focus_border_color = new_focus_border;
            self.config.colors.selection_background = new_selection;
            self.apply_colors_change();
        }

        if let Some(action) = profile_action {
            self.handle_profile_action(action);
        }

        if should_close {
            self.close_preferences();
        } else {
            self.preferences_dirty = true;
        }

        Some(full_output)
    }

    fn update_search_panel(&mut self) -> Option<egui::FullOutput> {
        if !self.search_open {
            return None;
        }
        let window = self.window?;
        let renderer = self.renderer.as_mut()?;

        let raw_input = renderer.egui_take_input(window);
        let ctx = renderer.egui_context();

        let mut query = self.search_query.clone();
        let request_focus = self.search_request_focus;
        let pane_id = self.tabs.get(self.active_tab).map(|tab| tab.focused);
        let (match_count, active_index) = pane_id
            .and_then(|id| self.panes.get(&id))
            .map(|pane| (pane.vt.search_match_count(), pane.vt.search_active_index()))
            .unwrap_or((0, None));
        let mut should_close = false;
        let mut next_requested = false;
        let mut prev_requested = false;

        let full_output = ctx.run_pass(raw_input, |ctx| {
            egui::Window::new("monkeycode-search")
                .title_bar(false)
                .collapsible(false)
                .resizable(false)
                .anchor(egui::Align2::RIGHT_TOP, egui::vec2(-16.0, 16.0))
                .show(ctx, |ui| {
                    ui.horizontal(|ui| {
                        ui.label("Find:");
                        let response = ui.text_edit_singleline(&mut query);
                        if request_focus {
                            response.request_focus();
                        }
                        let status = if match_count == 0 {
                            "No matches".to_string()
                        } else {
                            format!("{}/{match_count}", active_index.map(|i| i + 1).unwrap_or(0))
                        };
                        ui.label(status);
                    });
                });
            ctx.input(|input| {
                if input.key_pressed(egui::Key::Escape) {
                    should_close = true;
                }
                if input.key_pressed(egui::Key::Enter) {
                    if input.modifiers.shift {
                        prev_requested = true;
                    } else {
                        next_requested = true;
                    }
                }
                if input.key_pressed(egui::Key::ArrowDown) {
                    next_requested = true;
                }
                if input.key_pressed(egui::Key::ArrowUp) {
                    prev_requested = true;
                }
            });
        });

        renderer.egui_handle_platform_output(window, full_output.platform_output.clone());

        if query != self.search_query {
            self.search_query = query.clone();
            if let Some(id) = pane_id
                && let Some(pane) = self.panes.get_mut(&id)
                && let Some(m) = pane.vt.set_search_query(&query)
            {
                pane.vt.reveal_absolute_line(m.absolute_line);
                self.scroll_dirty = true;
            }
        }
        self.search_request_focus = false;

        if next_requested {
            self.search_next();
        }
        if prev_requested {
            self.search_prev();
        }
        if should_close {
            self.close_search();
        } else {
            self.search_dirty = true;
        }

        Some(full_output)
    }

    fn apply_font_size_change(&mut self, new_size: f32) {
        self.config.font_size = new_size;
        if let Some(renderer) = self.renderer.as_mut() {
            renderer.set_font_size(new_size);
        }
        self.cell_size = Renderer::measure_cell_size(
            &self.config.font_family,
            Renderer::physical_font_size(self.config.font_size, self.scale_factor),
        );
        if let Some(window) = self.window.as_ref() {
            let size = window.inner_size();
            self.handle_resize(size.width, size.height);
        }
    }

    fn apply_colors_change(&mut self) {
        for pane in self.panes.values_mut() {
            pane.vt
                .set_default_colors(self.config.colors.foreground, self.config.colors.background);
        }
        if let Some(renderer) = self.renderer.as_mut() {
            renderer.set_colors(
                self.config.colors.foreground,
                self.config.colors.background,
                self.config.colors.background_opacity,
                self.config.colors.divider_color,
                self.config.colors.focus_border_color,
            );
        }
    }

    fn handle_profile_action(&mut self, action: ProfileAction) {
        match action {
            ProfileAction::Create(name) => self.create_profile(name),
            ProfileAction::Activate(name) => self.activate_profile(&name),
            ProfileAction::Rename { from, to } => self.rename_profile(&from, &to),
            ProfileAction::Delete(name) => self.delete_profile(&name),
        }
    }

    fn create_profile(&mut self, name: String) {
        let Some(trimmed) = monkeycode_config::sanitize_profile_name(&name) else {
            return;
        };
        let mut snapshot = self.config.clone();
        snapshot.active_profile = None;
        if monkeycode_config::save_profile(&self.profiles_dir, &trimmed, &snapshot).is_ok() {
            self.config.active_profile = Some(trimmed);
        }
    }

    fn activate_profile(&mut self, name: &str) {
        let Some(profile) = monkeycode_config::load_profile(&self.profiles_dir, name) else {
            return;
        };
        self.config.font_family = profile.font_family;
        let new_font_size = monkeycode_config::clamp_font_size(profile.font_size);
        self.apply_font_size_change(new_font_size);
        self.config.colors = profile.colors;
        self.apply_colors_change();
        self.config.active_profile = Some(name.to_string());
    }

    fn rename_profile(&mut self, from: &str, to: &str) {
        let Some(to) = monkeycode_config::sanitize_profile_name(to) else {
            return;
        };
        if to == from {
            return;
        }
        if monkeycode_config::rename_profile(&self.profiles_dir, from, &to).is_ok()
            && self.config.active_profile.as_deref() == Some(from)
        {
            self.config.active_profile = Some(to);
        }
    }

    fn delete_profile(&mut self, name: &str) {
        let _ = monkeycode_config::delete_profile(&self.profiles_dir, name);
        if self.config.active_profile.as_deref() == Some(name) {
            self.config.active_profile = None;
        }
        if self.profile_rename_target.as_deref() == Some(name) {
            self.profile_rename_target = None;
        }
    }

    fn alloc_pane_id(&mut self) -> PaneId {
        self.next_pane_id += 1;
        PaneId::new(self.next_pane_id)
    }

    fn next_tab_label(&mut self) -> String {
        self.next_tab_number += 1;
        self.next_tab_number.to_string()
    }

    fn pane_rects_for_active_tab(&self, width: f32, height: f32) -> HashMap<PaneId, PixelRect> {
        let Some(tab) = self.tabs.get(self.active_tab) else {
            return HashMap::new();
        };
        let window_rect = window_rect_below_tab_bar(self.cell_size.1, width, height);
        compute_rects(&tab.root, window_rect, tab.zoomed)
    }

    fn focused_pane_content_origin(&self, width: f32, height: f32) -> Option<(f64, f64)> {
        let pane_id = self.tabs.get(self.active_tab).map(|tab| tab.focused)?;
        let rects = self.pane_rects_for_active_tab(width, height);
        let rect = rects.get(&pane_id)?;
        let content_rect = inset_rect(*rect, monkeycode_renderer::CONTENT_PADDING_PX);
        Some((content_rect.x as f64, content_rect.y as f64))
    }

    fn compute_hovered_url_span(&self, x: f64, y: f64) -> Option<(PaneId, u16, u16, u16)> {
        if !self.modifiers.control_key() || !self.config.features.clickable_urls {
            return None;
        }
        let window = self.window.as_ref()?;
        let size = window.inner_size();
        let (origin_x, origin_y) = self.focused_pane_content_origin(size.width as f32, size.height as f32)?;
        let pane_id = self.tabs.get(self.active_tab).map(|tab| tab.focused)?;
        let pane = self.panes.get(&pane_id)?;
        let (row, col, _) = pixel_to_cell(x - origin_x, y - origin_y, self.cell_size, pane.rows, pane.cols);
        let (start, end) = pane.vt.url_span_at(row, col)?;
        Some((pane_id, row, start, end))
    }

    fn update_hovered_url(&mut self, x: f64, y: f64) {
        let new_hover = self.compute_hovered_url_span(x, y);
        if new_hover != self.hovered_url {
            if let Some(window) = self.window.as_ref() {
                let icon = if new_hover.is_some() {
                    winit::window::CursorIcon::Pointer
                } else {
                    winit::window::CursorIcon::Default
                };
                window.set_cursor(icon);
            }
            self.hovered_url = new_hover;
        }
    }

    fn pane_id_at(&self, x: f64, y: f64, width: f32, height: f32) -> Option<PaneId> {
        let rects = self.pane_rects_for_active_tab(width, height);
        layout::hit_test_pane(&rects, x as f32, y as f32)
            .or_else(|| self.tabs.get(self.active_tab).map(|tab| tab.focused))
    }

    fn pane_id_under_or_focused(&self, x: f64, y: f64) -> Option<PaneId> {
        let Some(window) = self.window.as_ref() else {
            return self.tabs.get(self.active_tab).map(|tab| tab.focused);
        };
        let size = window.inner_size();
        self.pane_id_at(x, y, size.width as f32, size.height as f32)
    }

    fn focus_pane_at_with_size(&mut self, x: f64, y: f64, width: f32, height: f32) {
        let rects = self.pane_rects_for_active_tab(width, height);
        let Some(hit_pane) = layout::hit_test_pane(&rects, x as f32, y as f32) else {
            return;
        };
        if let Some(tab) = self.tabs.get_mut(self.active_tab)
            && tab.focused != hit_pane
        {
            tab.focused = hit_pane;
            self.layout_dirty = true;
        }
    }

    fn focus_pane_at(&mut self, x: f64, y: f64) {
        let Some(window) = self.window.as_ref() else {
            return;
        };
        let size = window.inner_size();
        self.focus_pane_at_with_size(x, y, size.width as f32, size.height as f32);
    }

    fn handle_tab_bar_click_with_width(&mut self, x: f64, y: f64, width: f32) {
        let bar = build_tab_bar(&self.tabs, &self.panes, width, self.cell_size.0, self.cell_size.1);
        if tab_bar_new_tab_button_hit_test(&bar, x, y) {
            self.new_tab();
            return;
        }
        if let Some(index) = tab_bar_tab_hit_test(&bar, x, y)
            && index != self.active_tab
        {
            self.active_tab = index;
            self.layout_dirty = true;
        }
    }

    fn handle_tab_bar_click(&mut self, x: f64, y: f64) {
        let Some(window) = self.window.as_ref() else {
            return;
        };
        let size = window.inner_size();
        self.handle_tab_bar_click_with_width(x, y, size.width as f32);
    }

    fn relayout_active_tab(&mut self, width: f32, height: f32) {
        let rects = self.pane_rects_for_active_tab(width, height);
        for (pane_id, rect) in rects {
            if let Some(pane) = self.panes.get_mut(&pane_id) {
                let content_rect = inset_rect(rect, monkeycode_renderer::CONTENT_PADDING_PX);
                let (rows, cols) =
                    size_to_grid(content_rect.width as u32, content_rect.height as u32, self.cell_size);
                if (rows, cols) != (pane.rows, pane.cols) {
                    pane.rows = rows;
                    pane.cols = cols;
                    pane.vt.resize(rows, cols);
                    pane.pty.resize(rows, cols);
                }
            }
        }
    }

    fn relayout_active_tab_to_window(&mut self) {
        if let Some(window) = self.window.as_ref() {
            let size = window.inner_size();
            self.relayout_active_tab(size.width as f32, size.height as f32);
        }
    }

    fn split_focused(&mut self, orientation: layout::Orientation) {
        let Some(tab) = self.tabs.get(self.active_tab) else {
            return;
        };
        let focused = tab.focused;
        let (rows, cols) = self
            .panes
            .get(&focused)
            .map(|pane| (pane.rows, pane.cols))
            .unwrap_or((24, 80));
        let Ok(new_pane) = Pane::spawn(rows, cols, &self.config) else {
            return;
        };
        let new_id = self.alloc_pane_id();
        self.panes.insert(new_id, new_pane);
        let Some(tab) = self.tabs.get_mut(self.active_tab) else {
            self.panes.remove(&new_id);
            return;
        };
        if !tab.root.split(focused, orientation, new_id) {
            self.panes.remove(&new_id);
            return;
        }
        tab.panes = tab.root.panes();
        tab.focused = new_id;
        self.layout_dirty = true;
        self.relayout_active_tab_to_window();
    }

    fn close_focused_pane(&mut self, event_loop: &ActiveEventLoop) {
        let Some(tab) = self.tabs.get(self.active_tab) else {
            return;
        };
        let focused = tab.focused;
        self.close_pane(focused);
        if self.tabs.is_empty() {
            event_loop.exit();
            return;
        }
        self.layout_dirty = true;
        self.relayout_active_tab_to_window();
    }

    fn toggle_zoom_focused(&mut self) {
        let Some(tab) = self.tabs.get_mut(self.active_tab) else {
            return;
        };
        let focused = tab.focused;
        tab.zoomed = layout::toggle_zoom(tab.zoomed, focused);
        self.layout_dirty = true;
        self.relayout_active_tab_to_window();
    }

    fn navigate_focus_with_size(&mut self, direction: layout::Direction, width: f32, height: f32) {
        let rects = self.pane_rects_for_active_tab(width, height);
        let Some(tab) = self.tabs.get(self.active_tab) else {
            return;
        };
        let focused = tab.focused;
        let Some(next) = layout::navigate(&rects, focused, direction) else {
            return;
        };
        let Some(tab) = self.tabs.get_mut(self.active_tab) else {
            return;
        };
        tab.focused = next;
        self.layout_dirty = true;
    }

    fn navigate_focus(&mut self, direction: layout::Direction) {
        let Some(window) = self.window.as_ref() else {
            return;
        };
        let size = window.inner_size();
        self.navigate_focus_with_size(direction, size.width as f32, size.height as f32);
    }

    fn new_tab(&mut self) {
        let current_pane = self.tabs.get(self.active_tab).map(|tab| tab.focused);
        let (rows, cols) = current_pane
            .and_then(|id| self.panes.get(&id))
            .map(|pane| (pane.rows, pane.cols))
            .unwrap_or((24, 80));
        let Ok(new_pane) = Pane::spawn(rows, cols, &self.config) else {
            return;
        };
        let pane_id = self.alloc_pane_id();
        self.panes.insert(pane_id, new_pane);
        let name = self.next_tab_label();
        self.tabs.push(Tab::single_pane(name, pane_id));
        self.active_tab = self.tabs.len() - 1;
        self.layout_dirty = true;
        self.relayout_active_tab_to_window();
    }

    fn layouts_dir(&self) -> PathBuf {
        layouts_dir_for(&self.config_path)
    }

    fn save_current_layout_as(&mut self, name: String) {
        let layout = saved_layouts::capture_layout(name, &self.tabs, &|id| {
            self.panes.get(&id).and_then(|pane| pane.vt.cwd()).map(str::to_string)
        });
        let _ = saved_layouts::save_layout(&self.layouts_dir(), &layout);
    }

    fn load_saved_layout(&mut self, name: &str) {
        let dir = self.layouts_dir();
        let Ok(saved) = saved_layouts::load_layout(&dir, name) else {
            return;
        };
        let (rows, cols) = self
            .tabs
            .get(self.active_tab)
            .map(|tab| tab.focused)
            .and_then(|id| self.panes.get(&id))
            .map(|pane| (pane.rows, pane.cols))
            .unwrap_or((24, 80));
        let first_new_index = self.tabs.len();
        for saved_tab in &saved.tabs {
            let Ok(tab) = saved_layouts::spawn_tab(
                saved_tab,
                rows,
                cols,
                &self.config,
                &mut self.next_pane_id,
                &mut self.panes,
            ) else {
                break;
            };
            self.tabs.push(tab);
        }
        if self.tabs.len() > first_new_index {
            self.active_tab = first_new_index;
            self.layout_dirty = true;
            self.relayout_active_tab_to_window();
        }
    }

    fn open_agent_worktrees(&mut self) {
        self.preferences_section = PreferencesSection::Agents;
        self.open_preferences();
    }

    fn focused_pane_cwd(&self) -> PathBuf {
        self.tabs
            .get(self.active_tab)
            .map(|tab| tab.focused)
            .and_then(|id| self.panes.get(&id))
            .and_then(|pane| pane.vt.cwd())
            .map(PathBuf::from)
            .or_else(|| std::env::current_dir().ok())
            .unwrap_or_else(|| PathBuf::from("."))
    }

    fn request_agent_worktree(&mut self, branch: &str, task_description: &str) {
        self.agent_worktree_error = None;
        let start_dir = self.focused_pane_cwd();
        match agent_worktree::create_agent_worktree(&start_dir, branch) {
            Ok(entry) => {
                self.open_pane_for_worktree(entry.path, task_description);
                self.agent_branch_input.clear();
                self.agent_task_input.clear();
            }
            Err(err) => {
                self.agent_worktree_error = Some(err.to_string());
            }
        }
    }

    fn open_pane_for_worktree(&mut self, worktree_path: PathBuf, task_description: &str) {
        let (rows, cols) = self
            .tabs
            .get(self.active_tab)
            .map(|tab| tab.focused)
            .and_then(|id| self.panes.get(&id))
            .map(|pane| (pane.rows, pane.cols))
            .unwrap_or((24, 80));
        let Ok(mut new_pane) = Pane::spawn_in(rows, cols, &self.config, Some(worktree_path.as_path())) else {
            self.agent_worktree_error =
                Some(format!("failed to open a pane in {}", worktree_path.display()));
            return;
        };
        if !task_description.is_empty() {
            let keystrokes = agent_worktree::claude_launch_keystrokes(task_description);
            let _ = new_pane.pty.write(&keystrokes);
        }
        let pane_id = self.alloc_pane_id();
        self.panes.insert(pane_id, new_pane);
        let name = self.next_tab_label();
        self.tabs.push(Tab::single_pane(name, pane_id));
        self.active_tab = self.tabs.len() - 1;
        self.layout_dirty = true;
        self.relayout_active_tab_to_window();
    }

    fn toggle_broadcast(&mut self) {
        self.broadcast_input = !self.broadcast_input;
        self.layout_dirty = true;
    }

    fn write_to_tab_panes(&mut self, bytes: &[u8]) {
        let Some(tab) = self.tabs.get(self.active_tab) else {
            return;
        };
        let pane_ids: Vec<PaneId> = tab.panes.clone();
        for id in pane_ids {
            if let Some(pane) = self.panes.get_mut(&id) {
                let _ = pane.pty.write(bytes);
            }
        }
    }

    fn pump_pty(&mut self) -> bool {
        let mut dirty = false;
        for pane in self.panes.values_mut() {
            let mut buf = [0u8; PTY_READ_CHUNK_SIZE];
            for _ in 0..MAX_PTY_READS_PER_TICK {
                match pane.pty.read(&mut buf) {
                    Ok(0) => break, // child exited; nothing more to read right now
                    Ok(n) => {
                        pane.vt.feed(&buf[..n]);
                        if pane.vt.bell_rung() && self.config.features.bell_flash {
                            pane.bell_flash_started = Some(Instant::now());
                        }
                        let pending_writes = pane.vt.take_pending_writes();
                        if !pending_writes.is_empty() {
                            let _ = pane.pty.write(&pending_writes);
                        }
                        dirty = true;
                    }
                    Err(_) => break, // WouldBlock (no data yet) or a real I/O error either way
                }
            }
            let status = pane.vt.agent_status();
            if should_fire_agent_status_notification(
                self.config.features.agent_notifications,
                pane.last_notified_agent_status,
                status,
            ) {
                notify_agent_status_change(pane.vt.title(), status);
            }
            pane.last_notified_agent_status = status;
        }
        dirty
    }

    /// Reaps panes whose child process has already exited: drops their
    /// `Pty`/`Vt`, removes them from their tab's split tree (collapsing the
    /// tree the same way an explicit `Ctrl+Shift+W` close would), and closes
    /// the tab when its last pane is gone. Closing the last tab leaves
    /// `self.tabs` empty, which the caller takes as "exit the app" — same
    /// end-to-end behavior as today's single pty/vt exiting.
    fn reap_exited_panes(&mut self) {
        let exited: Vec<PaneId> = self
            .panes
            .iter_mut()
            .filter_map(|(id, pane)| pane.pty.try_wait().is_some().then_some(*id))
            .collect();
        for pane_id in exited {
            self.close_pane(pane_id);
        }
    }

    fn close_pane(&mut self, pane_id: PaneId) {
        self.panes.remove(&pane_id);
        let Some(tab_index) = self.tabs.iter().position(|tab| tab.panes.contains(&pane_id)) else {
            return;
        };
        let tab = self.tabs.remove(tab_index);
        if let Some(root) = tab.root.close(pane_id) {
            let panes = root.panes();
            let focused = if tab.focused == pane_id {
                panes.first().copied().unwrap_or(pane_id)
            } else {
                tab.focused
            };
            let zoomed = tab.zoomed.filter(|zoomed_id| root.contains(*zoomed_id));
            self.tabs.insert(
                tab_index,
                Tab {
                    name: tab.name,
                    root,
                    panes,
                    focused,
                    zoomed,
                },
            );
        }
        if !self.tabs.is_empty() {
            self.active_tab = self.active_tab.min(self.tabs.len() - 1);
        }
    }

    fn find_pane(&self, pane_id: u64) -> Option<&Pane> {
        self.panes.get(&PaneId::new(pane_id))
    }

    fn find_pane_mut(&mut self, pane_id: u64) -> Option<&mut Pane> {
        self.panes.get_mut(&PaneId::new(pane_id))
    }

    fn control_list_tabs(&self) -> Value {
        let tabs: Vec<Value> = self
            .tabs
            .iter()
            .enumerate()
            .map(|(tab_id, tab)| {
                json!({
                    "tab_id": tab_id,
                    "name": tab.name,
                    "focused_pane_id": tab.focused.raw(),
                })
            })
            .collect();
        json!({ "ok": true, "result": { "tabs": tabs } })
    }

    fn control_list_panes(&self, tab_id: usize) -> Value {
        let Some(tab) = self.tabs.get(tab_id) else {
            return json!({ "ok": false, "error": "tab not found" });
        };
        let panes: Vec<Value> = tab
            .panes
            .iter()
            .filter_map(|pane_id| self.panes.get(pane_id).map(|pane| (pane_id, pane)))
            .map(|(pane_id, pane)| {
                json!({
                    "pane_id": pane_id.raw(),
                    "title": pane.vt.title(),
                    "agent_status": agent_status_label(pane.vt.agent_status()),
                })
            })
            .collect();
        json!({ "ok": true, "result": { "panes": panes } })
    }

    fn control_read_pane(&self, pane_id: u64, lines: Option<usize>) -> Value {
        let Some(pane) = self.find_pane(pane_id) else {
            return json!({ "ok": false, "error": "pane not found" });
        };
        json!({ "ok": true, "result": { "text": pane.vt.recent_text(lines) } })
    }

    fn control_read_block(&self, pane_id: u64, block_id: i64) -> Value {
        let Some(pane) = self.find_pane(pane_id) else {
            return json!({ "ok": false, "error": "pane not found" });
        };
        let Some(block) = pane.vt.blocks().iter().find(|block| block.start_line == block_id).copied()
        else {
            return json!({ "ok": false, "error": "block not found" });
        };
        let text = pane.vt.block_text(block_id).unwrap_or_default();
        json!({ "ok": true, "result": {
            "text": text,
            "exit_code": block.exit_code,
            "in_progress": block.in_progress,
        } })
    }

    fn control_send_input(&mut self, pane_id: u64, bytes: &[u8]) -> Value {
        let external_input_flash_enabled = self.config.features.external_input_flash;
        let Some(pane) = self.find_pane_mut(pane_id) else {
            return json!({ "ok": false, "error": "pane not found" });
        };
        let _ = pane.pty.write(bytes);
        if external_input_flash_enabled {
            pane.external_input_flash_started = Some(Instant::now());
        }
        self.record_external_input_activity(pane_id, bytes.len());
        json!({ "ok": true, "result": {} })
    }

    fn record_external_input_activity(&mut self, pane_id: u64, byte_count: usize) {
        let timestamp_ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|duration| duration.as_millis())
            .unwrap_or(0);
        self.activity_log.push_back(ActivityLogEntry { timestamp_ms, pane_id, byte_count });
        if self.activity_log.len() > ACTIVITY_LOG_LIMIT {
            self.activity_log.pop_front();
        }
    }

    fn control_activity_log(&self) -> Value {
        let entries: Vec<Value> = self
            .activity_log
            .iter()
            .map(|entry| {
                json!({
                    "timestamp_ms": entry.timestamp_ms,
                    "pane_id": entry.pane_id,
                    "byte_count": entry.byte_count,
                })
            })
            .collect();
        json!({ "ok": true, "result": { "entries": entries } })
    }

    fn control_subscribe(&mut self, pane_id: u64, events: Sender<Value>) -> Value {
        let Some(pane) = self.find_pane(pane_id) else {
            return json!({ "ok": false, "error": "pane not found" });
        };
        let last_finished_block_count = finished_block_count(pane.vt.blocks());
        let last_status = pane.vt.agent_status();
        self.control_subscriptions.push(ControlSubscription {
            pane_id: PaneId::new(pane_id),
            events,
            last_status,
            last_finished_block_count,
        });
        json!({ "ok": true, "result": {} })
    }

    fn handle_control_request(&mut self, request: ControlRequest) {
        match request {
            ControlRequest::ListTabs { reply } => {
                let _ = reply.send(self.control_list_tabs());
            }
            ControlRequest::ListPanes { tab_id, reply } => {
                let _ = reply.send(self.control_list_panes(tab_id));
            }
            ControlRequest::ReadPane { pane_id, lines, reply } => {
                let _ = reply.send(self.control_read_pane(pane_id, lines));
            }
            ControlRequest::ReadBlock { pane_id, block_id, reply } => {
                let _ = reply.send(self.control_read_block(pane_id, block_id));
            }
            ControlRequest::SendInput { pane_id, bytes, reply } => {
                let _ = reply.send(self.control_send_input(pane_id, &bytes));
            }
            ControlRequest::Subscribe { pane_id, ack, events } => {
                let response = self.control_subscribe(pane_id, events);
                let _ = ack.send(response);
            }
            ControlRequest::ActivityLog { reply } => {
                let _ = reply.send(self.control_activity_log());
            }
        }
    }

    fn drain_control_requests(&mut self) {
        let Some(server) = self.control_socket.as_ref() else {
            return;
        };
        let mut pending = Vec::new();
        while let Ok(request) = server.requests.try_recv() {
            pending.push(request);
        }
        for request in pending {
            self.handle_control_request(request);
        }
    }

    fn broadcast_control_events(&mut self) {
        if self.control_subscriptions.is_empty() {
            return;
        }
        let panes = &self.panes;
        self.control_subscriptions.retain_mut(|subscription| {
            let Some(pane) = panes.get(&subscription.pane_id) else {
                let _ = subscription.events.send(json!({
                    "event": "pane_closed",
                    "pane_id": subscription.pane_id.raw(),
                }));
                return false;
            };
            let status = pane.vt.agent_status();
            if status != subscription.last_status {
                subscription.last_status = status;
                let sent = subscription.events.send(json!({
                    "event": "agent_status_changed",
                    "pane_id": subscription.pane_id.raw(),
                    "status": agent_status_label(status),
                }));
                if sent.is_err() {
                    return false;
                }
            }
            let blocks = pane.vt.blocks();
            let finished_count = finished_block_count(blocks);
            if finished_count > subscription.last_finished_block_count {
                for block in &blocks[subscription.last_finished_block_count..finished_count] {
                    let sent = subscription.events.send(json!({
                        "event": "block_finished",
                        "pane_id": subscription.pane_id.raw(),
                        "block_id": block.start_line,
                        "exit_code": block.exit_code,
                    }));
                    if sent.is_err() {
                        return false;
                    }
                }
                subscription.last_finished_block_count = finished_count;
            }
            true
        });
    }

    fn desired_window_title(&self) -> &str {
        self.tabs
            .get(self.active_tab)
            .and_then(|tab| self.panes.get(&tab.focused))
            .and_then(|pane| pane.vt.title())
            .unwrap_or(DEFAULT_WINDOW_TITLE)
    }

    fn sync_window_title(&mut self) {
        let desired = self.desired_window_title();
        if desired == self.window_title {
            return;
        }
        let desired = desired.to_string();
        if let Some(window) = self.window.as_ref() {
            window.set_title(&desired);
        }
        self.window_title = desired;
    }

    fn redraw(&mut self) {
        self.pump_pty();
        self.sync_window_title();

        let egui_output = if self.preferences_open {
            self.update_preferences_panel()
        } else if self.search_open {
            self.update_search_panel()
        } else {
            None
        };

        let Some(renderer) = self.renderer.as_mut() else {
            return;
        };
        let Some(window) = self.window.as_ref() else {
            return;
        };
        let Some(tab) = self.tabs.get(self.active_tab) else {
            return;
        };

        let size = window.inner_size();
        let window_rect = window_rect_below_tab_bar(self.cell_size.1, size.width as f32, size.height as f32);
        let rects = compute_rects(&tab.root, window_rect, tab.zoomed);
        let focused_pane_id = tab.focused;
        let mut pane_ids: Vec<PaneId> = rects.keys().copied().collect();
        pane_ids.sort();

        let selection_background = self.config.colors.selection_background;
        let clickable_urls_enabled = self.config.features.clickable_urls;
        let mut panel_cells: Vec<PanelRenderData> = Vec::with_capacity(pane_ids.len());
        for pane_id in &pane_ids {
            let Some(rect) = rects.get(pane_id).copied() else {
                continue;
            };
            let Some(pane) = self.panes.get_mut(pane_id) else {
                continue;
            };

            let damage = pane.vt.damaged_lines();
            let cursor_pos = if pane.vt.cursor_visible() {
                pane.vt.cursor_position()
            } else {
                None
            };
            let cursor = cursor_pos.map(|(row, col)| (row, col, pane.vt.cursor_shape()));

            let now = Instant::now();
            let bell_flash = match pane.bell_flash_started {
                Some(started) if bell_flash_active(started, now) => true,
                Some(_) => {
                    pane.bell_flash_started = None;
                    false
                }
                None => false,
            };
            let external_input_flash = match pane.external_input_flash_started {
                Some(started) if external_input_flash_active(started, now) => true,
                Some(_) => {
                    pane.external_input_flash_started = None;
                    false
                }
                None => false,
            };

            let mut cells: Vec<Cell> = Vec::with_capacity(pane.rows as usize * pane.cols as usize);
            for row in 0..pane.rows {
                let row_url_spans =
                    if clickable_urls_enabled { pane.vt.url_spans_in_row(row) } else { Vec::new() };
                for col in 0..pane.cols {
                    let mut cell = pane.vt.cell(row, col);
                    let is_cursor_cell = cursor_pos == Some((row, col));
                    if cell.selected
                        && !is_cursor_cell
                        && let Some(sel_bg) = selection_background
                    {
                        cell.bg = sel_bg;
                        cell.selected = false;
                    } else if cell.search_match && !is_cursor_cell {
                        cell.bg = if cell.search_active_match {
                            SEARCH_ACTIVE_MATCH_BACKGROUND
                        } else {
                            SEARCH_MATCH_BACKGROUND
                        };
                    }
                    if col_in_any_span(col, &row_url_spans) {
                        cell.underline = true;
                    }
                    cells.push(cell);
                }
            }
            let focused = *pane_id == focused_pane_id;
            let agent_status =
                agent_status_for_panel(self.config.features.agent_status_indicator, pane.vt.agent_status());
            panel_cells.push((
                pane_id.raw(),
                rect,
                cells,
                pane.rows,
                pane.cols,
                cursor,
                damage,
                bell_flash,
                external_input_flash,
                focused,
                agent_status,
            ));
            pane.vt.reset_damage();
        }

        let panels: Vec<PanelView<'_>> = panel_cells
            .iter()
            .map(
                |(
                    pane_id_raw,
                    rect,
                    cells,
                    rows,
                    cols,
                    cursor,
                    damage,
                    bell_flash,
                    external_input_flash,
                    focused,
                    agent_status,
                )| {
                    PanelView {
                        pane_id: *pane_id_raw,
                        x: rect.x,
                        y: rect.y,
                        width: rect.width,
                        height: rect.height,
                        cells: cells.as_slice(),
                        rows: *rows,
                        cols: *cols,
                        cursor: *cursor,
                        damage: damage.clone(),
                        bell_flash: *bell_flash,
                        external_input_flash: *external_input_flash,
                        focused: *focused,
                        agent_status: *agent_status,
                    }
                },
            )
            .collect();

        let tab_bar = build_tab_bar(
            &self.tabs,
            &self.panes,
            size.width as f32,
            self.cell_size.0,
            self.cell_size.1,
        );
        let tab_label_refs: Vec<&str> = tab_bar.labels.iter().map(|label| label.as_str()).collect();
        let tab_bar_view = TabBarView {
            x: tab_bar.x,
            y: tab_bar.y,
            width: tab_bar.width,
            height: tab_bar.height,
            new_tab_button_width: tab_bar.new_tab_button_width,
            labels: &tab_label_refs,
            widths: &tab_bar.widths,
            active: self.active_tab,
        };

        let menu_labels: Vec<&str> = self
            .context_menu
            .as_ref()
            .map(|menu| menu.actions.iter().map(|action| action.label()).collect())
            .unwrap_or_default();
        let context_menu_view = self.context_menu.as_ref().map(|menu| monkeycode_renderer::ContextMenuView {
            x: menu.x,
            y: menu.y,
            width: menu.item_width,
            item_height: menu.item_height,
            items: &menu_labels,
            highlighted: menu.hovered,
            separator_before: context_menu_separator_index(&menu.actions),
        });

        let needs_retry = renderer.render(&panels, Some(tab_bar_view), context_menu_view, egui_output);
        if needs_retry {
            window.request_redraw();
        }
    }

    fn handle_resize(&mut self, width: u32, height: u32) {
        // Must happen on every resize regardless of whether the row/col
        // count changed below — the GPU surface tracks pixels, not cells,
        // and skipping this is what causes the maximize-distorts-the-font
        // bug (surface keeps presenting at the old pixel size).
        if let Some(renderer) = self.renderer.as_mut() {
            renderer.resize(width, height);
        }
        self.resize_dirty = true;
        self.relayout_active_tab(width as f32, height as f32);
    }

    fn handle_key_release(&mut self, event: &winit::event::KeyEvent) {
        if self.context_menu.is_some() {
            return;
        }
        let Some(pane_id) = self.tabs.get(self.active_tab).map(|tab| tab.focused) else {
            return;
        };
        let Some(pane) = self.panes.get_mut(&pane_id) else {
            return;
        };
        let kitty_flags = pane.vt.kitty_flags();
        if kitty_flags & KITTY_FLAG_REPORT_EVENT_TYPES == 0 {
            return;
        }
        let Some(bytes) =
            kitty_key_event_to_bytes(event, self.modifiers, kitty_flags, KittyEventType::Release)
        else {
            return;
        };
        if self.broadcast_input {
            self.write_to_tab_panes(&bytes);
        } else {
            let _ = pane.pty.write(&bytes);
        }
    }
}

impl ApplicationHandler for App {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.window.is_some() {
            return;
        }

        let window_attrs = Window::default_attributes()
            .with_title(DEFAULT_WINDOW_TITLE)
            .with_transparent(true)
            .with_window_icon(app_icon())
            .with_name("monkeycode", "monkeycode");
        let window = event_loop
            .create_window(window_attrs)
            .expect("failed to create window");

        self.scale_factor = window.scale_factor();
        self.cell_size = Renderer::measure_cell_size(
            &self.config.font_family,
            Renderer::physical_font_size(self.config.font_size, self.scale_factor),
        );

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
                eprintln!("monkeycode: could not start the GPU renderer: {err}");
                eprintln!(
                    "monkeycode: this usually means no compatible GPU/Vulkan driver was found."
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
        match event {
            WindowEvent::CloseRequested => event_loop.exit(),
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
                if let Some(window) = self.window.as_ref() {
                    let size = window.inner_size();
                    self.handle_resize(size.width, size.height);
                }
            }
            WindowEvent::MouseWheel { delta, .. } => {
                let (x, y) = self.mouse_pos;
                let Some(pane_id) = self.pane_id_under_or_focused(x, y) else {
                    return;
                };
                let Some(pane) = self.panes.get_mut(&pane_id) else {
                    return;
                };
                let lines =
                    accumulate_scroll_lines(&mut pane.scroll_accumulator, delta, self.cell_size.1);
                if lines != 0 {
                    if pane.vt.alt_screen_active() {
                        let bytes: &[u8] = if lines > 0 { b"\x1b[A" } else { b"\x1b[B" };
                        for _ in 0..lines.unsigned_abs() {
                            let _ = pane.pty.write(bytes);
                        }
                    } else {
                        pane.vt.scroll(Scroll::Delta(lines));
                        self.scroll_dirty = true;
                    }
                }
            }
            WindowEvent::CursorMoved { position, .. } => {
                self.mouse_pos = (position.x, position.y);
                self.update_hovered_url(position.x, position.y);
                if let Some(menu) = self.context_menu.as_mut() {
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
                    && let Some((origin_x, origin_y)) = self
                        .focused_pane_content_origin(window_size.width as f32, window_size.height as f32)
                    && let Some(pane_id) = self.tabs.get(self.active_tab).map(|tab| tab.focused)
                    && let Some(pane) = self.panes.get_mut(&pane_id)
                    && pane.mouse_button_down
                {
                    let (row, col, edge) = pixel_to_cell(
                        position.x - origin_x,
                        position.y - origin_y,
                        self.cell_size,
                        pane.rows,
                        pane.cols,
                    );
                    pane.vt.update_selection(row, col, edge);
                    self.selection_dirty = true;
                }
            }
            WindowEvent::MouseInput { state, button, .. } => match button {
                MouseButton::Left => {
                    if self.context_menu.is_some() {
                        if state == ElementState::Pressed {
                            let (x, y) = self.mouse_pos;
                            self.handle_context_menu_click(event_loop, x, y);
                        }
                        return;
                    }
                    let (x, y) = self.mouse_pos;
                    if state == ElementState::Pressed {
                        if y < tab_bar_height(self.cell_size.1) as f64 {
                            self.handle_tab_bar_click(x, y);
                            return;
                        }
                        self.focus_pane_at(x, y);
                    }
                    let Some(window_size) = self.window.as_ref().map(|w| w.inner_size()) else {
                        return;
                    };
                    let Some((origin_x, origin_y)) = self
                        .focused_pane_content_origin(window_size.width as f32, window_size.height as f32)
                    else {
                        return;
                    };
                    let Some(pane_id) = self.tabs.get(self.active_tab).map(|tab| tab.focused) else {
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
                                self.cell_size,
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
                                    copy_to_clipboard(&mut self.clipboard, &text)
                                }
                                _ => pane.vt.clear_selection(),
                            }
                            self.selection_dirty = true;
                        }
                    }
                }
                MouseButton::Right if state == ElementState::Pressed => {
                    let (click_x, click_y) = self.mouse_pos;
                    self.focus_pane_at(click_x, click_y);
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
                        self.cell_size.0,
                        self.cell_size.1,
                        window_width,
                        window_height,
                    );
                    self.context_menu_dirty = true;
                }
                _ => {}
            },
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
                                let _ = pane.pty.write(text.as_bytes());
                            }
                        }
                        KeyAction::ClosePane => self.close_focused_pane(event_loop),
                        KeyAction::OpenPreferences => self.open_preferences(),
                        KeyAction::SplitVertical => self.split_focused(layout::Orientation::Vertical),
                        KeyAction::SplitHorizontal => {
                            self.split_focused(layout::Orientation::Horizontal)
                        }
                        KeyAction::ToggleZoom => self.toggle_zoom_focused(),
                        KeyAction::NewTab => self.new_tab(),
                        KeyAction::ToggleBroadcast => self.toggle_broadcast(),
                        KeyAction::OpenSearch => self.open_search(),
                    }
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
                if self.modifiers.shift_key()
                    && let Key::Named(named) = &event.logical_key
                    && let Some(scroll) = shift_scroll_shortcut(named)
                {
                    pane.vt.scroll(scroll);
                    self.scroll_dirty = true;
                    return;
                }
                let kitty_flags = pane.vt.kitty_flags();
                let bytes = if kitty_flags != 0 {
                    let event_type = if event.repeat {
                        KittyEventType::Repeat
                    } else {
                        KittyEventType::Press
                    };
                    kitty_key_event_to_bytes(&event, self.modifiers, kitty_flags, event_type)
                        .or_else(|| key_event_to_bytes(&event))
                } else {
                    key_event_to_bytes(&event)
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
                    if self.broadcast_input {
                        self.write_to_tab_panes(&bytes);
                    } else {
                        let _ = pane.pty.write(&bytes);
                    }
                }
            }
            _ => {}
        }
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        self.drain_control_requests();
        // Pump the PTY even when no window event arrived this tick, so
        // shell output shows up continuously rather than only on input.
        let pty_dirty = self.pump_pty();
        self.reap_exited_panes();
        self.broadcast_control_events();
        if self.tabs.is_empty() {
            event_loop.exit();
            return;
        }
        let resize_dirty = std::mem::take(&mut self.resize_dirty);
        let scroll_dirty = std::mem::take(&mut self.scroll_dirty);
        let selection_dirty = std::mem::take(&mut self.selection_dirty);
        let context_menu_dirty = std::mem::take(&mut self.context_menu_dirty);
        let preferences_dirty = std::mem::take(&mut self.preferences_dirty);
        let search_dirty = std::mem::take(&mut self.search_dirty);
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

fn main() {
    let config_path = std::env::var_os("MONKEYCODE_CONFIG")
        .map(PathBuf::from)
        .unwrap_or_else(|| dirs_config_path().unwrap_or_else(|| PathBuf::from("monkeycode.toml")));
    let config = Config::load_or_default(&config_path);

    let event_loop = EventLoop::new().expect("failed to create event loop");
    event_loop.set_control_flow(ControlFlow::WaitUntil(Instant::now()));

    let mut app = App::new(config, config_path);
    event_loop.run_app(&mut app).expect("event loop failed");
}

fn dirs_config_path() -> Option<PathBuf> {
    let home = std::env::var_os("HOME")?;
    Some(PathBuf::from(home).join(".config/monkeycode/monkeycode.toml"))
}

fn layouts_dir_for(config_path: &std::path::Path) -> PathBuf {
    config_path
        .parent()
        .map(|parent| parent.join("layouts"))
        .unwrap_or_else(|| PathBuf::from("layouts"))
}

#[cfg(test)]
mod key_event_tests {
    use super::*;

    #[test]
    fn named_keys_map_to_expected_control_sequences() {
        assert_eq!(named_key_bytes(&NamedKey::Enter), Some(&b"\r"[..]));
        assert_eq!(named_key_bytes(&NamedKey::Backspace), Some(&[0x7f][..]));
        assert_eq!(named_key_bytes(&NamedKey::Tab), Some(&b"\t"[..]));
        assert_eq!(named_key_bytes(&NamedKey::ArrowUp), Some(&b"\x1b[A"[..]));
        assert_eq!(named_key_bytes(&NamedKey::ArrowDown), Some(&b"\x1b[B"[..]));
        assert_eq!(named_key_bytes(&NamedKey::ArrowRight), Some(&b"\x1b[C"[..]));
        assert_eq!(named_key_bytes(&NamedKey::ArrowLeft), Some(&b"\x1b[D"[..]));
        assert_eq!(named_key_bytes(&NamedKey::Home), Some(&b"\x1b[H"[..]));
        assert_eq!(named_key_bytes(&NamedKey::End), Some(&b"\x1b[F"[..]));
        assert_eq!(named_key_bytes(&NamedKey::Delete), Some(&b"\x1b[3~"[..]));
        assert_eq!(named_key_bytes(&NamedKey::PageUp), Some(&b"\x1b[5~"[..]));
        assert_eq!(named_key_bytes(&NamedKey::PageDown), Some(&b"\x1b[6~"[..]));
    }

    #[test]
    fn unmapped_named_keys_return_none() {
        assert_eq!(named_key_bytes(&NamedKey::F1), None);
        assert_eq!(named_key_bytes(&NamedKey::Escape), None);
    }

    #[test]
    fn shift_scroll_shortcut_maps_the_four_navigation_keys() {
        assert_eq!(shift_scroll_shortcut(&NamedKey::PageUp), Some(Scroll::PageUp));
        assert_eq!(shift_scroll_shortcut(&NamedKey::PageDown), Some(Scroll::PageDown));
        assert_eq!(shift_scroll_shortcut(&NamedKey::Home), Some(Scroll::Top));
        assert_eq!(shift_scroll_shortcut(&NamedKey::End), Some(Scroll::Bottom));
        assert_eq!(shift_scroll_shortcut(&NamedKey::ArrowUp), None);
    }

    #[test]
    fn line_delta_scrolls_three_lines_per_notch_in_either_direction() {
        let mut accumulator = 0.0;
        assert_eq!(
            accumulate_scroll_lines(&mut accumulator, MouseScrollDelta::LineDelta(0.0, 1.0), 20.0),
            3
        );
        let mut accumulator = 0.0;
        assert_eq!(
            accumulate_scroll_lines(&mut accumulator, MouseScrollDelta::LineDelta(0.0, -1.0), 20.0),
            -3
        );
    }

    #[test]
    fn pixel_delta_scrolls_proportionally_to_cell_height() {
        let mut accumulator = 0.0;
        assert_eq!(
            accumulate_scroll_lines(
                &mut accumulator,
                MouseScrollDelta::PixelDelta(winit::dpi::PhysicalPosition::new(0.0, 40.0)),
                20.0
            ),
            2
        );
        let mut accumulator = 0.0;
        assert_eq!(
            accumulate_scroll_lines(
                &mut accumulator,
                MouseScrollDelta::PixelDelta(winit::dpi::PhysicalPosition::new(0.0, 40.0)),
                0.0
            ),
            0
        );
    }

    #[test]
    fn fractional_pixel_deltas_accumulate_across_events_into_whole_lines() {
        let mut accumulator = 0.0;
        let mut total_lines = 0;
        for _ in 0..20 {
            total_lines += accumulate_scroll_lines(
                &mut accumulator,
                MouseScrollDelta::PixelDelta(winit::dpi::PhysicalPosition::new(0.0, 2.0)),
                17.0,
            );
        }
        assert!(total_lines > 0);
    }

    #[test]
    fn fractional_line_deltas_accumulate_across_events_into_whole_lines() {
        let mut accumulator = 0.0;
        let mut total_lines = 0;
        for _ in 0..10 {
            total_lines += accumulate_scroll_lines(
                &mut accumulator,
                MouseScrollDelta::LineDelta(0.0, 0.125),
                20.0,
            );
        }
        assert!(total_lines > 0);
    }

    #[test]
    fn pixel_to_cell_maps_the_top_left_pixel_to_row_zero_col_zero_left_edge() {
        let (row, col, edge) = pixel_to_cell(0.0, 0.0, (10.0, 20.0), 24, 80);
        assert_eq!((row, col), (0, 0));
        assert_eq!(edge, CellEdge::Left);
    }

    #[test]
    fn pixel_to_cell_picks_the_right_edge_past_the_cell_midpoint() {
        let (row, col, edge) = pixel_to_cell(7.0, 0.0, (10.0, 20.0), 24, 80);
        assert_eq!((row, col), (0, 0));
        assert_eq!(edge, CellEdge::Right);

        let (row, col, edge) = pixel_to_cell(3.0, 0.0, (10.0, 20.0), 24, 80);
        assert_eq!((row, col), (0, 0));
        assert_eq!(edge, CellEdge::Left);
    }

    #[test]
    fn pixel_to_cell_converts_a_later_row_and_column_correctly() {
        let (row, col, _) = pixel_to_cell(105.0, 61.0, (10.0, 20.0), 24, 80);
        assert_eq!((row, col), (3, 10));
    }

    #[test]
    fn pixel_to_cell_clamps_to_the_grid_instead_of_panicking() {
        let (row, col, _) = pixel_to_cell(100_000.0, 100_000.0, (10.0, 20.0), 24, 80);
        assert_eq!((row, col), (23, 79));

        let (row, col, _) = pixel_to_cell(-50.0, -50.0, (10.0, 20.0), 24, 80);
        assert_eq!((row, col), (0, 0));
    }

    #[test]
    fn pixel_to_cell_never_panics_on_a_zero_sized_grid_or_cell() {
        let _ = pixel_to_cell(50.0, 50.0, (0.0, 0.0), 0, 0);
        let _ = pixel_to_cell(f64::NAN, f64::INFINITY, (10.0, 20.0), 24, 80);
    }

    #[test]
    fn next_click_count_starts_at_one_with_no_previous_click() {
        assert_eq!(next_click_count(None, Instant::now(), 10.0, 10.0), 1);
    }

    #[test]
    fn next_click_count_increments_within_time_and_distance_threshold() {
        let first = Instant::now();
        let second = first + Duration::from_millis(100);
        let third = second + Duration::from_millis(100);

        let count = next_click_count(None, first, 10.0, 10.0);
        assert_eq!(count, 1);
        let count = next_click_count(Some((first, 10.0, 10.0, count)), second, 11.0, 11.0);
        assert_eq!(count, 2);
        let count = next_click_count(Some((second, 11.0, 11.0, count)), third, 10.0, 12.0);
        assert_eq!(count, 3);
    }

    #[test]
    fn next_click_count_wraps_back_to_one_after_a_triple_click() {
        let first = Instant::now();
        let second = first + Duration::from_millis(50);

        let count = next_click_count(Some((first, 0.0, 0.0, 3)), second, 0.0, 0.0);
        assert_eq!(count, 1);
    }

    #[test]
    fn next_click_count_resets_after_the_time_window_elapses() {
        let first = Instant::now();
        let later = first + MULTI_CLICK_WINDOW + Duration::from_millis(1);
        let count = next_click_count(Some((first, 0.0, 0.0, 2)), later, 0.0, 0.0);
        assert_eq!(count, 1);
    }

    #[test]
    fn next_click_count_resets_after_moving_too_far() {
        let first = Instant::now();
        let soon = first + Duration::from_millis(50);
        let count = next_click_count(Some((first, 0.0, 0.0, 1)), soon, 50.0, 50.0);
        assert_eq!(count, 1);
    }

    #[test]
    fn bell_flash_active_is_true_right_after_the_bell_rings() {
        let started = Instant::now();
        assert!(bell_flash_active(started, started));
    }

    #[test]
    fn bell_flash_active_stays_true_partway_through_the_flash_duration() {
        let started = Instant::now();
        let soon = started + Duration::from_millis(50);
        assert!(bell_flash_active(started, soon));
    }

    #[test]
    fn bell_flash_active_turns_false_once_the_flash_duration_elapses() {
        let started = Instant::now();
        let later = started + BELL_FLASH_DURATION;
        assert!(!bell_flash_active(started, later));
    }

    #[test]
    fn bell_flash_active_stays_false_long_after_the_flash_duration() {
        let started = Instant::now();
        let later = started + BELL_FLASH_DURATION + Duration::from_millis(500);
        assert!(!bell_flash_active(started, later));
    }

    #[test]
    fn should_notify_agent_status_transition_fires_on_working_to_done() {
        assert!(should_notify_agent_status_transition(AgentStatus::Working, AgentStatus::Done));
    }

    #[test]
    fn should_notify_agent_status_transition_fires_on_working_to_error() {
        assert!(should_notify_agent_status_transition(AgentStatus::Working, AgentStatus::Error));
    }

    #[test]
    fn should_notify_agent_status_transition_fires_on_working_to_blocked() {
        assert!(should_notify_agent_status_transition(AgentStatus::Working, AgentStatus::Blocked));
    }

    #[test]
    fn should_notify_agent_status_transition_ignores_idle_to_working() {
        assert!(!should_notify_agent_status_transition(AgentStatus::Idle, AgentStatus::Working));
    }

    #[test]
    fn should_notify_agent_status_transition_ignores_done_to_done() {
        assert!(!should_notify_agent_status_transition(AgentStatus::Done, AgentStatus::Done));
    }

    #[test]
    fn should_notify_agent_status_transition_ignores_done_to_working() {
        assert!(!should_notify_agent_status_transition(AgentStatus::Done, AgentStatus::Working));
    }

    #[test]
    fn should_notify_agent_status_transition_ignores_working_to_working() {
        assert!(!should_notify_agent_status_transition(AgentStatus::Working, AgentStatus::Working));
    }

    #[test]
    fn should_notify_agent_status_transition_ignores_idle_to_idle() {
        assert!(!should_notify_agent_status_transition(AgentStatus::Idle, AgentStatus::Idle));
    }

    #[test]
    fn should_notify_agent_status_transition_ignores_error_to_idle() {
        assert!(!should_notify_agent_status_transition(AgentStatus::Error, AgentStatus::Idle));
    }

    #[test]
    fn should_fire_agent_status_notification_matches_the_transition_rule_when_enabled() {
        assert!(should_fire_agent_status_notification(true, AgentStatus::Working, AgentStatus::Done));
        assert!(!should_fire_agent_status_notification(true, AgentStatus::Idle, AgentStatus::Working));
    }

    #[test]
    fn should_fire_agent_status_notification_is_false_when_disabled_even_on_a_real_transition() {
        assert!(!should_fire_agent_status_notification(false, AgentStatus::Working, AgentStatus::Done));
        assert!(!should_fire_agent_status_notification(false, AgentStatus::Working, AgentStatus::Error));
        assert!(!should_fire_agent_status_notification(false, AgentStatus::Working, AgentStatus::Blocked));
    }

    #[test]
    fn agent_status_for_panel_passes_the_real_status_through_when_enabled() {
        assert_eq!(agent_status_for_panel(true, AgentStatus::Working), Some(AgentStatus::Working));
        assert_eq!(agent_status_for_panel(true, AgentStatus::Idle), Some(AgentStatus::Idle));
    }

    #[test]
    fn agent_status_for_panel_is_none_when_disabled_regardless_of_the_real_status() {
        assert_eq!(agent_status_for_panel(false, AgentStatus::Working), None);
        assert_eq!(agent_status_for_panel(false, AgentStatus::Error), None);
    }

    #[test]
    fn ctrl_click_url_to_open_passes_the_url_through_when_enabled() {
        assert_eq!(
            ctrl_click_url_to_open(true, Some("https://example.com".to_string())),
            Some("https://example.com".to_string())
        );
    }

    #[test]
    fn ctrl_click_url_to_open_is_none_when_disabled_even_with_a_real_url() {
        assert_eq!(ctrl_click_url_to_open(false, Some("https://example.com".to_string())), None);
    }

    #[test]
    fn ctrl_click_url_to_open_is_none_when_there_is_no_url_regardless_of_the_feature() {
        assert_eq!(ctrl_click_url_to_open(true, None), None);
        assert_eq!(ctrl_click_url_to_open(false, None), None);
    }

    #[test]
    fn col_in_any_span_is_false_with_no_spans() {
        assert!(!col_in_any_span(5, &[]));
    }

    #[test]
    fn col_in_any_span_matches_columns_inside_any_span() {
        let spans = [(2, 6), (10, 15)];
        assert!(!col_in_any_span(1, &spans));
        assert!(col_in_any_span(2, &spans));
        assert!(col_in_any_span(5, &spans));
        assert!(!col_in_any_span(6, &spans));
        assert!(col_in_any_span(12, &spans));
        assert!(!col_in_any_span(15, &spans));
    }

    #[test]
    fn external_input_flash_active_is_true_right_after_the_input_arrives() {
        let started = Instant::now();
        assert!(external_input_flash_active(started, started));
    }

    #[test]
    fn external_input_flash_active_stays_true_partway_through_the_flash_duration() {
        let started = Instant::now();
        let soon = started + Duration::from_millis(50);
        assert!(external_input_flash_active(started, soon));
    }

    #[test]
    fn external_input_flash_active_turns_false_once_the_flash_duration_elapses() {
        let started = Instant::now();
        let later = started + EXTERNAL_INPUT_FLASH_DURATION;
        assert!(!external_input_flash_active(started, later));
    }

    #[test]
    fn external_input_flash_active_stays_false_long_after_the_flash_duration() {
        let started = Instant::now();
        let later = started + EXTERNAL_INPUT_FLASH_DURATION + Duration::from_millis(500);
        assert!(!external_input_flash_active(started, later));
    }

    #[test]
    fn selection_kind_for_click_cycles_simple_semantic_lines() {
        assert_eq!(selection_kind_for_click(1, false), SelectionKind::Simple);
        assert_eq!(selection_kind_for_click(2, false), SelectionKind::Semantic);
        assert_eq!(selection_kind_for_click(3, false), SelectionKind::Lines);
        assert_eq!(selection_kind_for_click(4, false), SelectionKind::Lines);
    }

    #[test]
    fn selection_kind_for_click_prefers_block_when_alt_is_held() {
        assert_eq!(selection_kind_for_click(1, true), SelectionKind::Block);
        assert_eq!(selection_kind_for_click(2, true), SelectionKind::Block);
        assert_eq!(selection_kind_for_click(3, true), SelectionKind::Block);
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
    fn build_tab_bar_does_not_stretch_tabs_with_short_labels_past_their_natural_width() {
        let pane_id = PaneId::new(0);
        let label = "a".repeat(10);
        let tabs = vec![Tab::single_pane(label.as_str(), pane_id), Tab::single_pane(label.as_str(), pane_id)];
        let panes = HashMap::new();
        let bar = build_tab_bar(&tabs, &panes, 4000.0, 10.0, 10.0);
        let natural = tab_label_width(10.0, &label);
        assert_eq!(bar.widths[0], natural);
        assert_eq!(bar.widths[1], natural);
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
                MenuAction::SplitHorizontal,
                MenuAction::SplitVertical,
                MenuAction::ClosePane,
                MenuAction::NewTab,
                MenuAction::NewAgentWorktree,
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
                MenuAction::SplitHorizontal,
                MenuAction::SplitVertical,
                MenuAction::ClosePane,
                MenuAction::NewTab,
                MenuAction::NewAgentWorktree,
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

#[cfg(test)]
mod kitty_keyboard_tests {
    use super::*;
    use monkeycode_vt::KITTY_FLAG_DISAMBIGUATE;

    fn character(c: char) -> Key {
        Key::Character(winit::keyboard::SmolStr::new(c.to_string()))
    }

    #[test]
    fn modifier_value_with_no_modifiers_is_one() {
        assert_eq!(kitty_modifier_value(ModifiersState::empty()), 1);
    }

    #[test]
    fn modifier_value_matches_the_one_plus_bitmask_formula() {
        assert_eq!(kitty_modifier_value(ModifiersState::SHIFT), 2);
        assert_eq!(kitty_modifier_value(ModifiersState::ALT), 3);
        assert_eq!(kitty_modifier_value(ModifiersState::CONTROL), 5);
        assert_eq!(kitty_modifier_value(ModifiersState::SUPER), 9);
        assert_eq!(
            kitty_modifier_value(ModifiersState::SHIFT | ModifiersState::CONTROL),
            6
        );
    }

    #[test]
    fn flags_zero_never_escalates_any_key_regardless_of_modifiers() {
        assert_eq!(
            kitty_encode_key(
                &Key::Named(NamedKey::Escape), PhysicalKey::Code(KeyCode::KeyA),
                None, None,
                ModifiersState::empty(),
                0,
                KittyEventType::Press
            ),
            None
        );
        assert_eq!(
            kitty_encode_key(
                &Key::Named(NamedKey::Enter), PhysicalKey::Code(KeyCode::KeyA),
                None, None,
                ModifiersState::CONTROL,
                0,
                KittyEventType::Press
            ),
            None
        );
        assert_eq!(
            kitty_encode_key(
                &Key::Named(NamedKey::ArrowUp), PhysicalKey::Code(KeyCode::KeyA),
                None, None,
                ModifiersState::SHIFT,
                0,
                KittyEventType::Press
            ),
            None
        );
        assert_eq!(
            kitty_encode_key(&character('a'), PhysicalKey::Code(KeyCode::KeyA), Some('a' as u32), None, ModifiersState::empty(), 0, KittyEventType::Press),
            None
        );
    }

    #[test]
    fn disambiguate_flag_escalates_escape_enter_tab_backspace_even_unmodified() {
        let flags = KITTY_FLAG_DISAMBIGUATE;
        assert_eq!(
            kitty_encode_key(&Key::Named(NamedKey::Escape), PhysicalKey::Code(KeyCode::KeyA), None, None, ModifiersState::empty(), flags, KittyEventType::Press),
            Some(b"\x1b[27u".to_vec())
        );
        assert_eq!(
            kitty_encode_key(&Key::Named(NamedKey::Enter), PhysicalKey::Code(KeyCode::KeyA), None, None, ModifiersState::empty(), flags, KittyEventType::Press),
            Some(b"\x1b[13u".to_vec())
        );
        assert_eq!(
            kitty_encode_key(&Key::Named(NamedKey::Tab), PhysicalKey::Code(KeyCode::KeyA), None, None, ModifiersState::empty(), flags, KittyEventType::Press),
            Some(b"\x1b[9u".to_vec())
        );
        assert_eq!(
            kitty_encode_key(&Key::Named(NamedKey::Backspace), PhysicalKey::Code(KeyCode::KeyA), None, None, ModifiersState::empty(), flags, KittyEventType::Press),
            Some(b"\x1b[127u".to_vec())
        );
    }

    #[test]
    fn disambiguate_flag_adds_modifiers_to_special_keys() {
        let flags = KITTY_FLAG_DISAMBIGUATE;
        assert_eq!(
            kitty_encode_key(&Key::Named(NamedKey::Enter), PhysicalKey::Code(KeyCode::KeyA), None, None, ModifiersState::CONTROL, flags, KittyEventType::Press),
            Some(b"\x1b[13;5u".to_vec())
        );
    }

    #[test]
    fn nav_keys_stay_bare_legacy_bytes_when_unmodified_even_with_flags_active() {
        let flags = KITTY_FLAG_DISAMBIGUATE;
        assert_eq!(
            kitty_encode_key(&Key::Named(NamedKey::ArrowUp), PhysicalKey::Code(KeyCode::KeyA), None, None, ModifiersState::empty(), flags, KittyEventType::Press),
            Some(b"\x1b[A".to_vec())
        );
        assert_eq!(
            kitty_encode_key(&Key::Named(NamedKey::Home), PhysicalKey::Code(KeyCode::KeyA), None, None, ModifiersState::empty(), flags, KittyEventType::Press),
            Some(b"\x1b[H".to_vec())
        );
        assert_eq!(
            kitty_encode_key(&Key::Named(NamedKey::Delete), PhysicalKey::Code(KeyCode::KeyA), None, None, ModifiersState::empty(), flags, KittyEventType::Press),
            Some(b"\x1b[3~".to_vec())
        );
    }

    #[test]
    fn nav_keys_gain_a_modifier_parameter_when_modified() {
        let flags = KITTY_FLAG_DISAMBIGUATE;
        assert_eq!(
            kitty_encode_key(&Key::Named(NamedKey::ArrowUp), PhysicalKey::Code(KeyCode::KeyA), None, None, ModifiersState::CONTROL, flags, KittyEventType::Press),
            Some(b"\x1b[1;5A".to_vec())
        );
        assert_eq!(
            kitty_encode_key(&Key::Named(NamedKey::ArrowLeft), PhysicalKey::Code(KeyCode::KeyA), None, None, ModifiersState::SHIFT, flags, KittyEventType::Press),
            Some(b"\x1b[1;2D".to_vec())
        );
        assert_eq!(
            kitty_encode_key(&Key::Named(NamedKey::Delete), PhysicalKey::Code(KeyCode::KeyA), None, None, ModifiersState::SHIFT, flags, KittyEventType::Press),
            Some(b"\x1b[3;2~".to_vec())
        );
        assert_eq!(
            kitty_encode_key(&Key::Named(NamedKey::PageDown), PhysicalKey::Code(KeyCode::KeyA), None, None, ModifiersState::ALT, flags, KittyEventType::Press),
            Some(b"\x1b[6;3~".to_vec())
        );
    }

    #[test]
    fn report_event_types_always_shows_the_modifier_field_even_unmodified() {
        let flags = KITTY_FLAG_DISAMBIGUATE | KITTY_FLAG_REPORT_EVENT_TYPES;
        assert_eq!(
            kitty_encode_key(&Key::Named(NamedKey::Enter), PhysicalKey::Code(KeyCode::KeyA), None, None, ModifiersState::empty(), flags, KittyEventType::Press),
            Some(b"\x1b[13;1:1u".to_vec())
        );
        assert_eq!(
            kitty_encode_key(&Key::Named(NamedKey::ArrowUp), PhysicalKey::Code(KeyCode::KeyA), None, None, ModifiersState::empty(), flags, KittyEventType::Release),
            Some(b"\x1b[1;1:3A".to_vec())
        );
        assert_eq!(
            kitty_encode_key(&Key::Named(NamedKey::ArrowUp), PhysicalKey::Code(KeyCode::KeyA), None, None, ModifiersState::empty(), flags, KittyEventType::Repeat),
            Some(b"\x1b[1;1:2A".to_vec())
        );
    }

    #[test]
    fn report_event_types_alone_escalates_nav_and_special_keys_without_disambiguate() {
        let flags = KITTY_FLAG_REPORT_EVENT_TYPES;
        assert_eq!(
            kitty_encode_key(&Key::Named(NamedKey::ArrowDown), PhysicalKey::Code(KeyCode::KeyA), None, None, ModifiersState::empty(), flags, KittyEventType::Release),
            Some(b"\x1b[1;1:3B".to_vec())
        );
    }

    #[test]
    fn plain_characters_stay_legacy_unless_report_all_keys_is_set() {
        assert_eq!(
            kitty_encode_key(&character('a'), PhysicalKey::Code(KeyCode::KeyA), Some('a' as u32), None, ModifiersState::empty(), KITTY_FLAG_DISAMBIGUATE, KittyEventType::Press),
            None
        );
        assert_eq!(
            kitty_encode_key(&character('a'), PhysicalKey::Code(KeyCode::KeyA), Some('a' as u32), None, ModifiersState::empty(), KITTY_FLAG_REPORT_EVENT_TYPES, KittyEventType::Press),
            None
        );
    }

    #[test]
    fn report_all_keys_encodes_plain_characters_as_csi_u() {
        let flags = KITTY_FLAG_REPORT_ALL_KEYS;
        assert_eq!(
            kitty_encode_key(&character('a'), PhysicalKey::Code(KeyCode::KeyA), Some('a' as u32), None, ModifiersState::empty(), flags, KittyEventType::Press),
            Some(b"\x1b[97u".to_vec())
        );
    }

    #[test]
    fn report_all_keys_uses_the_unshifted_lowercase_codepoint() {
        let flags = KITTY_FLAG_REPORT_ALL_KEYS;
        assert_eq!(
            kitty_encode_key(
                &character('a'),
                PhysicalKey::Code(KeyCode::KeyA),
                Some('a' as u32),
                None,
                ModifiersState::SHIFT | ModifiersState::CONTROL,
                flags,
                KittyEventType::Press
            ),
            Some(b"\x1b[97;6u".to_vec())
        );
    }

    #[test]
    fn kitty_base_layout_codepoint_maps_the_main_cluster_to_us_qwerty() {
        assert_eq!(kitty_base_layout_codepoint(PhysicalKey::Code(KeyCode::KeyA)), Some('a' as u32));
        assert_eq!(kitty_base_layout_codepoint(PhysicalKey::Code(KeyCode::KeyZ)), Some('z' as u32));
        assert_eq!(kitty_base_layout_codepoint(PhysicalKey::Code(KeyCode::Digit1)), Some('1' as u32));
        assert_eq!(kitty_base_layout_codepoint(PhysicalKey::Code(KeyCode::Semicolon)), Some(';' as u32));
        assert_eq!(kitty_base_layout_codepoint(PhysicalKey::Code(KeyCode::F1)), None);
        assert_eq!(
            kitty_base_layout_codepoint(PhysicalKey::Unidentified(
                winit::keyboard::NativeKeyCode::Unidentified
            )),
            None
        );
    }

    #[test]
    fn report_alternate_keys_includes_the_base_layout_code_when_it_differs() {
        let flags = KITTY_FLAG_REPORT_ALL_KEYS | KITTY_FLAG_REPORT_ALTERNATE_KEYS;
        // A non-US layout where the physical "E" key produces 'é' (233):
        // base layout key (US QWERTY) for that physical key is 'e' (101).
        assert_eq!(
            kitty_encode_key(
                &character('é'),
                PhysicalKey::Code(KeyCode::KeyE),
                Some(233),
                None,
                ModifiersState::empty(),
                flags,
                KittyEventType::Press
            ),
            Some(b"\x1b[233::101u".to_vec())
        );
    }

    #[test]
    fn report_alternate_keys_omits_the_base_layout_code_when_it_matches_the_codepoint() {
        let flags = KITTY_FLAG_REPORT_ALL_KEYS | KITTY_FLAG_REPORT_ALTERNATE_KEYS;
        assert_eq!(
            kitty_encode_key(
                &character('a'),
                PhysicalKey::Code(KeyCode::KeyA),
                Some('a' as u32),
                None,
                ModifiersState::empty(),
                flags,
                KittyEventType::Press
            ),
            Some(b"\x1b[97u".to_vec()),
            "no point reporting a base-layout code identical to the actual codepoint"
        );
    }

    #[test]
    fn without_report_alternate_keys_flag_the_base_layout_code_is_never_sent() {
        let flags = KITTY_FLAG_REPORT_ALL_KEYS;
        assert_eq!(
            kitty_encode_key(
                &character('é'),
                PhysicalKey::Code(KeyCode::KeyE),
                Some(233),
                None,
                ModifiersState::empty(),
                flags,
                KittyEventType::Press
            ),
            Some(b"\x1b[233u".to_vec())
        );
    }

    #[test]
    fn report_associated_text_appends_the_text_codepoints() {
        let flags = KITTY_FLAG_REPORT_ALL_KEYS | KITTY_FLAG_REPORT_ASSOCIATED_TEXT;
        assert_eq!(
            kitty_encode_key(
                &character('a'),
                PhysicalKey::Code(KeyCode::KeyA),
                Some('a' as u32),
                Some("a"),
                ModifiersState::empty(),
                flags,
                KittyEventType::Press
            ),
            Some(b"\x1b[97;1;97u".to_vec())
        );
    }

    #[test]
    fn report_associated_text_joins_multiple_codepoints_with_a_colon() {
        let flags = KITTY_FLAG_REPORT_ALL_KEYS | KITTY_FLAG_REPORT_ASSOCIATED_TEXT;
        // Simulates a dead-key composition producing two characters, as
        // winit's own KeyEvent::text docs describe can happen on Windows.
        assert_eq!(
            kitty_encode_key(
                &character('a'),
                PhysicalKey::Code(KeyCode::KeyA),
                Some('a' as u32),
                Some("áa"),
                ModifiersState::empty(),
                flags,
                KittyEventType::Press
            ),
            Some(format!("\x1b[97;1;{}:97u", 'á' as u32).into_bytes())
        );
    }

    #[test]
    fn report_associated_text_is_never_sent_on_key_release() {
        let flags =
            KITTY_FLAG_REPORT_ALL_KEYS | KITTY_FLAG_REPORT_ASSOCIATED_TEXT | KITTY_FLAG_REPORT_EVENT_TYPES;
        assert_eq!(
            kitty_encode_key(
                &character('a'),
                PhysicalKey::Code(KeyCode::KeyA),
                Some('a' as u32),
                Some("a"),
                ModifiersState::empty(),
                flags,
                KittyEventType::Release
            ),
            Some(b"\x1b[97;1:3u".to_vec()),
            "release events must never carry associated text, only the event-type marker"
        );
    }

    #[test]
    fn without_report_associated_text_flag_no_text_is_ever_sent() {
        let flags = KITTY_FLAG_REPORT_ALL_KEYS;
        assert_eq!(
            kitty_encode_key(
                &character('a'),
                PhysicalKey::Code(KeyCode::KeyA),
                Some('a' as u32),
                Some("a"),
                ModifiersState::empty(),
                flags,
                KittyEventType::Press
            ),
            Some(b"\x1b[97u".to_vec())
        );
    }

    #[test]
    fn report_all_keys_without_a_resolvable_codepoint_returns_none() {
        let flags = KITTY_FLAG_REPORT_ALL_KEYS;
        assert_eq!(
            kitty_encode_key(&Key::Named(NamedKey::F1), PhysicalKey::Code(KeyCode::KeyA), None, None, ModifiersState::empty(), flags, KittyEventType::Press),
            None
        );
    }

    #[test]
    fn unrelated_named_keys_are_never_escalated() {
        let flags = KITTY_FLAG_DISAMBIGUATE | KITTY_FLAG_REPORT_EVENT_TYPES | KITTY_FLAG_REPORT_ALL_KEYS;
        assert_eq!(
            kitty_encode_key(&Key::Named(NamedKey::F1), PhysicalKey::Code(KeyCode::KeyA), None, None, ModifiersState::empty(), flags, KittyEventType::Press),
            None
        );
    }
}

#[cfg(test)]
mod link_open_tests {
    use super::*;

    #[test]
    fn allows_http_and_https() {
        assert!(is_openable_url("https://example.com"));
        assert!(is_openable_url("http://example.com"));
    }

    #[test]
    fn rejects_every_other_scheme() {
        assert!(!is_openable_url("file:///etc/passwd"));
        assert!(!is_openable_url("javascript:alert(1)"));
        assert!(!is_openable_url("mailto:a@b.com"));
        assert!(!is_openable_url("ftp://example.com"));
        assert!(!is_openable_url(""));
        assert!(!is_openable_url("not a url at all"));
    }
}

#[cfg(test)]
mod app_pane_lifecycle_tests {
    use super::*;
    use layout::{Orientation, SplitNode};

    #[test]
    fn new_app_starts_with_exactly_one_tab_and_one_pane() {
        let app = App::new(Config::default(), std::env::temp_dir().join("monkeycode-test-config.toml"));
        assert_eq!(app.tabs.len(), 1);
        assert_eq!(app.panes.len(), 1);
        assert_eq!(app.active_tab, 0);
        let pane_id = app.tabs[0].focused;
        assert_eq!(app.tabs[0].root, SplitNode::Leaf(pane_id));
        assert!(app.panes.contains_key(&pane_id));
    }

    #[test]
    fn closing_the_only_pane_closes_its_tab() {
        let mut app = App::new(Config::default(), std::env::temp_dir().join("monkeycode-test-config.toml"));
        let pane_id = app.tabs[0].focused;

        app.close_pane(pane_id);

        assert!(app.tabs.is_empty());
        assert!(app.panes.is_empty());
    }

    #[test]
    fn closing_one_pane_of_a_split_tab_keeps_the_tab_open_on_the_sibling() {
        let mut app = App::new(Config::default(), std::env::temp_dir().join("monkeycode-test-config.toml"));
        let first_id = app.tabs[0].focused;
        let second_id = PaneId::new(1);
        let second_pane =
            Pane::spawn(24, 80, &app.config).expect("spawning a second real shell should succeed");
        app.panes.insert(second_id, second_pane);
        app.tabs[0]
            .root
            .split(first_id, Orientation::Vertical, second_id);
        app.tabs[0].panes = app.tabs[0].root.panes();
        app.tabs[0].focused = second_id;

        app.close_pane(second_id);

        assert_eq!(app.tabs.len(), 1);
        assert_eq!(app.tabs[0].root, SplitNode::Leaf(first_id));
        assert_eq!(app.tabs[0].focused, first_id);
        assert!(app.panes.contains_key(&first_id));
        assert!(!app.panes.contains_key(&second_id));
    }

    #[test]
    fn closing_the_focused_pane_refocuses_on_a_remaining_sibling() {
        let mut app = App::new(Config::default(), std::env::temp_dir().join("monkeycode-test-config.toml"));
        let first_id = app.tabs[0].focused;
        let second_id = PaneId::new(1);
        let second_pane =
            Pane::spawn(24, 80, &app.config).expect("spawning a second real shell should succeed");
        app.panes.insert(second_id, second_pane);
        app.tabs[0]
            .root
            .split(first_id, Orientation::Vertical, second_id);
        app.tabs[0].panes = app.tabs[0].root.panes();
        app.tabs[0].focused = first_id;

        app.close_pane(first_id);

        assert_eq!(app.tabs.len(), 1);
        assert_eq!(app.tabs[0].focused, second_id);
    }

    #[test]
    fn close_pane_on_an_unknown_id_is_a_harmless_no_op() {
        let mut app = App::new(Config::default(), std::env::temp_dir().join("monkeycode-test-config.toml"));
        let before_tabs = app.tabs.len();
        let before_panes = app.panes.len();

        app.close_pane(PaneId::new(9999));

        assert_eq!(app.tabs.len(), before_tabs);
        assert_eq!(app.panes.len(), before_panes);
    }
}

#[cfg(test)]
mod app_wiring_tests {
    use super::*;
    use layout::{Direction, Orientation, SplitNode};

    const WINDOW_W: f32 = 800.0;
    const WINDOW_H: f32 = 600.0;

    fn test_app() -> App {
        App::new(Config::default(), std::env::temp_dir().join("monkeycode-test-config.toml"))
    }

    #[test]
    fn alt_arrow_direction_maps_the_four_arrow_keys() {
        assert_eq!(alt_arrow_direction(&NamedKey::ArrowUp), Some(Direction::Up));
        assert_eq!(alt_arrow_direction(&NamedKey::ArrowDown), Some(Direction::Down));
        assert_eq!(alt_arrow_direction(&NamedKey::ArrowLeft), Some(Direction::Left));
        assert_eq!(alt_arrow_direction(&NamedKey::ArrowRight), Some(Direction::Right));
    }

    #[test]
    fn alt_arrow_direction_ignores_non_arrow_keys() {
        assert_eq!(alt_arrow_direction(&NamedKey::Enter), None);
        assert_eq!(alt_arrow_direction(&NamedKey::Escape), None);
    }

    #[test]
    fn window_rect_below_tab_bar_reserves_the_tab_bar_strip() {
        let cell_height = 20.0;
        let rect = window_rect_below_tab_bar(cell_height, 800.0, 600.0);
        assert_eq!(rect.x, 0.0);
        assert_eq!(rect.y, tab_bar_height(cell_height));
        assert_eq!(rect.width, 800.0);
        assert_eq!(rect.height, 600.0 - tab_bar_height(cell_height));
    }

    #[test]
    fn window_rect_below_tab_bar_never_goes_negative_on_a_tiny_window() {
        let rect = window_rect_below_tab_bar(20.0, 800.0, 1.0);
        assert_eq!(rect.height, 0.0);
    }

    #[test]
    fn split_focused_adds_a_second_pane_and_focuses_it() {
        let mut app = test_app();
        let original_focused = app.tabs[0].focused;

        app.split_focused(Orientation::Vertical);

        assert_eq!(app.tabs.len(), 1);
        assert_eq!(app.panes.len(), 2);
        assert_eq!(app.tabs[0].panes.len(), 2);
        assert_ne!(app.tabs[0].focused, original_focused);
        assert!(app.tabs[0].panes.contains(&original_focused));
        assert!(app.tabs[0].panes.contains(&app.tabs[0].focused));
        match &app.tabs[0].root {
            SplitNode::Split { orientation, children } => {
                assert_eq!(*orientation, Orientation::Vertical);
                assert_eq!(children.len(), 2);
            }
            SplitNode::Leaf(_) => panic!("expected the root to become a split after split_focused"),
        }
    }

    #[test]
    fn save_and_load_layout_round_trips_the_split_structure_as_new_tabs() {
        let config_dir =
            std::env::temp_dir().join(format!("monkeycode-layout-apptest-{}", std::process::id()));
        let config_path = config_dir.join("monkeycode.toml");
        let mut app = App::new(Config::default(), config_path);

        app.split_focused(Orientation::Horizontal);
        assert_eq!(app.tabs[0].panes.len(), 2);

        app.save_current_layout_as("app-level-test".to_string());
        let names = saved_layouts::list_layout_names(&app.layouts_dir());
        assert!(names.contains(&"app-level-test".to_string()));

        let tabs_before = app.tabs.len();
        app.load_saved_layout("app-level-test");

        assert_eq!(app.tabs.len(), tabs_before + 1);
        assert_eq!(app.active_tab, tabs_before);
        assert_eq!(app.tabs[app.active_tab].panes.len(), 2);
        match &app.tabs[app.active_tab].root {
            SplitNode::Split { orientation, children } => {
                assert_eq!(*orientation, Orientation::Horizontal);
                assert_eq!(children.len(), 2);
            }
            SplitNode::Leaf(_) => panic!("expected the restored tab's root to be a split"),
        }

        let _ = std::fs::remove_dir_all(&config_dir);
    }

    #[test]
    fn split_focused_then_relayout_gives_both_panes_a_narrower_grid() {
        let mut app = test_app();
        let first_id = app.tabs[0].focused;

        app.split_focused(Orientation::Vertical);
        let second_id = app.tabs[0].focused;
        app.relayout_active_tab(WINDOW_W, WINDOW_H);

        let first_cols = app.panes[&first_id].cols;
        let second_cols = app.panes[&second_id].cols;
        let (_, full_cols) = size_to_grid(WINDOW_W as u32, WINDOW_H as u32, app.cell_size);
        assert!(first_cols < full_cols);
        assert!(second_cols < full_cols);
    }

    #[test]
    fn toggle_zoom_focused_zooms_in_then_back_out() {
        let mut app = test_app();
        app.split_focused(Orientation::Horizontal);
        let focused = app.tabs[0].focused;
        assert_eq!(app.tabs[0].zoomed, None);

        app.toggle_zoom_focused();
        assert_eq!(app.tabs[0].zoomed, Some(focused));

        app.toggle_zoom_focused();
        assert_eq!(app.tabs[0].zoomed, None);
    }

    #[test]
    fn zoomed_pane_rects_collapse_to_a_single_full_size_entry() {
        let mut app = test_app();
        app.split_focused(Orientation::Vertical);
        app.toggle_zoom_focused();

        let rects = app.pane_rects_for_active_tab(WINDOW_W, WINDOW_H);
        assert_eq!(rects.len(), 1);
        assert!(rects.contains_key(&app.tabs[0].focused));
    }

    #[test]
    fn navigate_focus_moves_between_a_left_and_right_split() {
        let mut app = test_app();
        let left_id = app.tabs[0].focused;
        app.split_focused(Orientation::Vertical);
        let right_id = app.tabs[0].focused;

        app.navigate_focus_with_size(Direction::Left, WINDOW_W, WINDOW_H);
        assert_eq!(app.tabs[0].focused, left_id);

        app.navigate_focus_with_size(Direction::Right, WINDOW_W, WINDOW_H);
        assert_eq!(app.tabs[0].focused, right_id);
    }

    #[test]
    fn navigate_focus_with_no_neighbor_leaves_focus_unchanged() {
        let mut app = test_app();
        let only_pane = app.tabs[0].focused;

        app.navigate_focus_with_size(Direction::Up, WINDOW_W, WINDOW_H);

        assert_eq!(app.tabs[0].focused, only_pane);
    }

    #[test]
    fn pane_id_at_resolves_to_the_pane_under_each_half_of_a_vertical_split() {
        let mut app = test_app();
        let left_id = app.tabs[0].focused;
        app.split_focused(Orientation::Vertical);
        let right_id = app.tabs[0].focused;

        assert_eq!(app.pane_id_at(1.0, 100.0, WINDOW_W, WINDOW_H), Some(left_id));
        assert_eq!(
            app.pane_id_at(WINDOW_W as f64 - 1.0, 100.0, WINDOW_W, WINDOW_H),
            Some(right_id)
        );
    }

    #[test]
    fn focus_pane_at_with_size_moves_focus_to_the_clicked_pane() {
        let mut app = test_app();
        let left_id = app.tabs[0].focused;
        app.split_focused(Orientation::Vertical);
        let right_id = app.tabs[0].focused;
        assert_eq!(app.tabs[0].focused, right_id);

        app.focus_pane_at_with_size(1.0, 100.0, WINDOW_W, WINDOW_H);

        assert_eq!(app.tabs[0].focused, left_id);
    }

    #[test]
    fn new_tab_appends_a_tab_and_switches_to_it() {
        let mut app = test_app();

        app.new_tab();

        assert_eq!(app.tabs.len(), 2);
        assert_eq!(app.active_tab, 1);
        assert_eq!(app.panes.len(), 2);
        assert_eq!(app.tabs[1].name, "2");
    }

    #[test]
    fn tab_label_falls_back_to_the_tab_name_when_its_focused_pane_never_set_a_title() {
        let app = test_app();
        let tab = &app.tabs[0];
        assert_eq!(tab_label(tab, &app.panes), "1");
    }

    #[test]
    fn tab_label_uses_the_focused_panes_osc_title_once_it_sets_one() {
        let mut app = test_app();
        let pane_id = app.tabs[0].focused;
        app.panes.get_mut(&pane_id).unwrap().vt.feed(b"\x1b]0;neovim\x07");
        let tab = &app.tabs[0];
        assert_eq!(tab_label(tab, &app.panes), "neovim");
    }

    #[test]
    fn desired_window_title_defaults_to_the_app_name() {
        let app = test_app();
        assert_eq!(app.desired_window_title(), DEFAULT_WINDOW_TITLE);
    }

    #[test]
    fn desired_window_title_follows_the_active_tabs_focused_panes_osc_title() {
        let mut app = test_app();
        let pane_id = app.tabs[0].focused;
        app.panes.get_mut(&pane_id).unwrap().vt.feed(b"\x1b]2;zsh: ~/monkeycode\x07");
        assert_eq!(app.desired_window_title(), "zsh: ~/monkeycode");
    }

    #[test]
    fn sync_window_title_updates_the_cached_title_even_without_a_real_window() {
        let mut app = test_app();
        let pane_id = app.tabs[0].focused;
        app.panes.get_mut(&pane_id).unwrap().vt.feed(b"\x1b]0;hello\x07");

        app.sync_window_title();

        assert_eq!(app.window_title, "hello");
    }

    #[test]
    fn handle_tab_bar_click_on_the_new_tab_button_opens_a_tab() {
        let mut app = test_app();

        app.handle_tab_bar_click_with_width(1.0, 1.0, WINDOW_W);

        assert_eq!(app.tabs.len(), 2);
        assert_eq!(app.active_tab, 1);
    }

    #[test]
    fn handle_tab_bar_click_on_an_existing_tab_activates_it() {
        let mut app = test_app();
        app.new_tab();
        assert_eq!(app.active_tab, 1);

        let bar = build_tab_bar(&app.tabs, &app.panes, WINDOW_W, app.cell_size.0, app.cell_size.1);
        let first_tab_x = (bar.new_tab_button_width + 1.0) as f64;
        app.handle_tab_bar_click_with_width(first_tab_x, 1.0, WINDOW_W);

        assert_eq!(app.active_tab, 0);
    }

    #[test]
    fn toggle_broadcast_flips_the_flag() {
        let mut app = test_app();
        assert!(!app.broadcast_input);
        app.toggle_broadcast();
        assert!(app.broadcast_input);
        app.toggle_broadcast();
        assert!(!app.broadcast_input);
    }

    #[test]
    fn write_to_tab_panes_broadcasts_the_same_bytes_to_every_pane_in_the_active_tab() {
        let mut app = test_app();
        let first_id = app.tabs[0].focused;
        app.split_focused(Orientation::Vertical);
        let second_id = app.tabs[0].focused;
        assert_ne!(first_id, second_id);

        app.write_to_tab_panes(b"monkeycode_broadcast_test\n");

        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
        let mut seen_first = false;
        let mut seen_second = false;
        let mut buf = [0u8; 4096];
        while std::time::Instant::now() < deadline && !(seen_first && seen_second) {
            if let Some(pane) = app.panes.get_mut(&first_id)
                && let Ok(n) = pane.pty.read(&mut buf)
                && String::from_utf8_lossy(&buf[..n]).contains("monkeycode_broadcast_test")
            {
                seen_first = true;
            }
            if let Some(pane) = app.panes.get_mut(&second_id)
                && let Ok(n) = pane.pty.read(&mut buf)
                && String::from_utf8_lossy(&buf[..n]).contains("monkeycode_broadcast_test")
            {
                seen_second = true;
            }
        }
        assert!(seen_first, "el primer pane nunca vio el input broadcast");
        assert!(seen_second, "el segundo pane nunca vio el input broadcast");
    }
}

#[cfg(test)]
mod agent_worktree_app_tests {
    use super::*;
    use std::path::Path;
    use std::time::Duration;

    fn test_app() -> App {
        App::new(Config::default(), std::env::temp_dir().join("monkeycode-agent-worktree-test-config.toml"))
    }

    struct TempRepo {
        dir: PathBuf,
    }

    impl TempRepo {
        fn new(tag: &str) -> TempRepo {
            let nanos =
                std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
            let dir = std::env::temp_dir().join(format!("monkeycode-app-agent-worktree-{tag}-{nanos}"));
            std::fs::create_dir_all(&dir).unwrap();
            let run = |args: &[&str]| {
                let status = std::process::Command::new("git").arg("-C").arg(&dir).args(args).status().unwrap();
                assert!(status.success(), "git {args:?} failed");
            };
            run(&["init", "-q"]);
            run(&["config", "user.email", "test@monkeycode.invalid"]);
            run(&["config", "user.name", "monkeycode-test"]);
            std::fs::write(dir.join("f.txt"), b"hi\n").unwrap();
            run(&["add", "f.txt"]);
            run(&["commit", "-q", "-m", "init"]);
            TempRepo { dir }
        }
    }

    impl Drop for TempRepo {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }

    fn set_focused_pane_cwd(app: &mut App, path: &Path) {
        let pane_id = app.tabs[app.active_tab].focused;
        let pane = app.panes.get_mut(&pane_id).unwrap();
        let osc7 = format!("\x1b]7;file://localhost{}\x07", path.display());
        pane.vt.feed(osc7.as_bytes());
    }

    fn read_pty_until_contains(pane: &mut Pane, needle: &str) -> bool {
        let mut buf = [0u8; 4096];
        for _ in 0..200 {
            if let Ok(n) = pane.pty.read(&mut buf)
                && String::from_utf8_lossy(&buf[..n]).contains(needle)
            {
                return true;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        false
    }

    #[test]
    fn request_agent_worktree_with_an_invalid_branch_name_sets_a_clear_error_and_opens_no_tab() {
        let mut app = test_app();
        let tabs_before = app.tabs.len();

        app.request_agent_worktree("../escape", "");

        assert_eq!(app.tabs.len(), tabs_before);
        assert_eq!(app.agent_worktree_error, Some(agent_worktree::WorktreeError::InvalidBranchName.to_string()));
    }

    #[test]
    fn request_agent_worktree_creates_a_real_worktree_and_opens_a_new_tab_there() {
        let repo = TempRepo::new("happy-path");
        let mut app = test_app();
        set_focused_pane_cwd(&mut app, &repo.dir);
        let tabs_before = app.tabs.len();

        app.request_agent_worktree("fix-the-thing", "");

        assert_eq!(app.tabs.len(), tabs_before + 1);
        assert_eq!(app.active_tab, tabs_before);
        assert_eq!(app.agent_worktree_error, None);

        let worktree_path = agent_worktree::agent_worktrees_root(&repo.dir).join("fix-the-thing");
        assert!(worktree_path.is_dir());

        let pane_id = app.tabs[app.active_tab].focused;
        let pane = app.panes.get_mut(&pane_id).unwrap();
        pane.pty.write(b"pwd\n").unwrap();
        let canonical_worktree = std::fs::canonicalize(&worktree_path).unwrap();
        let marker = canonical_worktree.display().to_string();
        assert!(read_pty_until_contains(pane, &marker), "expected the new pane's shell to report the worktree cwd");
    }

    #[test]
    fn request_agent_worktree_with_a_task_description_types_but_does_not_submit_the_claude_command() {
        let repo = TempRepo::new("typed-command");
        let mut app = test_app();
        set_focused_pane_cwd(&mut app, &repo.dir);

        app.request_agent_worktree("do-the-task", "fix the login bug");

        assert_eq!(app.agent_worktree_error, None);
        let pane_id = app.tabs[app.active_tab].focused;
        let pane = app.panes.get_mut(&pane_id).unwrap();
        assert!(
            read_pty_until_contains(pane, "claude -p 'fix the login bug'"),
            "expected the claude command to be typed into the new pane"
        );
    }

    #[test]
    fn request_agent_worktree_called_twice_with_the_same_branch_reuses_the_worktree_and_opens_a_second_tab() {
        let repo = TempRepo::new("reuse");
        let mut app = test_app();
        set_focused_pane_cwd(&mut app, &repo.dir);

        app.request_agent_worktree("same-branch", "");
        assert_eq!(app.agent_worktree_error, None);
        let tabs_after_first = app.tabs.len();

        set_focused_pane_cwd(&mut app, &repo.dir);
        app.request_agent_worktree("same-branch", "");

        assert_eq!(app.agent_worktree_error, None);
        assert_eq!(app.tabs.len(), tabs_after_first + 1);
    }
}

#[cfg(test)]
mod control_socket_app_tests {
    use super::*;
    use std::sync::mpsc;
    use std::time::Duration;

    fn test_app() -> App {
        App::new(Config::default(), std::env::temp_dir().join("monkeycode-control-test-config.toml"))
    }

    fn recv_quickly(rx: &std::sync::mpsc::Receiver<Value>) -> Option<Value> {
        rx.recv_timeout(Duration::from_secs(5)).ok()
    }

    #[test]
    fn control_socket_is_spawned_by_default() {
        let app = test_app();
        assert!(app.control_socket.is_some());
    }

    #[test]
    fn control_socket_is_never_spawned_when_the_feature_is_disabled() {
        let mut config = Config::default();
        config.features.control_socket = false;
        let app = App::new(config, std::env::temp_dir().join("monkeycode-control-test-config-no-socket.toml"));
        assert!(app.control_socket.is_none());
    }

    #[test]
    fn list_tabs_reports_the_single_starting_tab() {
        let app = test_app();
        let response = app.control_list_tabs();
        let tabs = response["result"]["tabs"].as_array().unwrap();
        assert_eq!(tabs.len(), 1);
        assert_eq!(tabs[0]["tab_id"], 0);
        assert_eq!(tabs[0]["focused_pane_id"], app.tabs[0].focused.raw());
    }

    #[test]
    fn list_panes_on_an_unknown_tab_id_reports_tab_not_found() {
        let app = test_app();
        let response = app.control_list_panes(99);
        assert_eq!(response["ok"], false);
        assert_eq!(response["error"], "tab not found");
    }

    #[test]
    fn list_panes_reports_the_starting_panes_agent_status() {
        let app = test_app();
        let response = app.control_list_panes(0);
        let panes = response["result"]["panes"].as_array().unwrap();
        assert_eq!(panes.len(), 1);
        assert_eq!(panes[0]["agent_status"], "idle");
    }

    #[test]
    fn read_pane_on_an_unknown_pane_id_reports_pane_not_found() {
        let app = test_app();
        let response = app.control_read_pane(999_999, None);
        assert_eq!(response["ok"], false);
        assert_eq!(response["error"], "pane not found");
    }

    #[test]
    fn read_pane_on_a_real_pane_returns_its_screen_text() {
        let mut app = test_app();
        let pane_id = app.tabs[0].focused;
        app.panes.get_mut(&pane_id).unwrap().vt.feed(b"hello from control socket");
        let response = app.control_read_pane(pane_id.raw(), None);
        assert_eq!(response["ok"], true);
        assert!(response["result"]["text"].as_str().unwrap().contains("hello from control socket"));
    }

    #[test]
    fn read_block_on_an_unknown_pane_id_reports_pane_not_found() {
        let app = test_app();
        let response = app.control_read_block(999_999, 0);
        assert_eq!(response["error"], "pane not found");
    }

    #[test]
    fn read_block_on_an_unknown_block_id_reports_block_not_found() {
        let app = test_app();
        let pane_id = app.tabs[0].focused;
        let response = app.control_read_block(pane_id.raw(), 123_456);
        assert_eq!(response["error"], "block not found");
    }

    #[test]
    fn send_input_on_an_unknown_pane_id_reports_pane_not_found() {
        let mut app = test_app();
        let response = app.control_send_input(999_999, b"echo hi\n");
        assert_eq!(response["ok"], false);
        assert_eq!(response["error"], "pane not found");
    }

    #[test]
    fn send_input_on_a_real_pane_reaches_its_shell() {
        let mut app = test_app();
        let pane_id = app.tabs[0].focused;
        let response = app.control_send_input(pane_id.raw(), b"echo monkeycode_control_socket_test\n");
        assert_eq!(response["ok"], true);

        let pane = app.panes.get_mut(&pane_id).unwrap();
        let mut buf = [0u8; 4096];
        let mut seen = false;
        for _ in 0..200 {
            if let Ok(n) = pane.pty.read(&mut buf)
                && String::from_utf8_lossy(&buf[..n]).contains("monkeycode_control_socket_test")
            {
                seen = true;
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(seen, "the shell never echoed the input sent via the control socket");
    }

    #[test]
    fn send_input_on_a_real_pane_starts_its_external_input_flash() {
        let mut app = test_app();
        let pane_id = app.tabs[0].focused;
        app.control_send_input(pane_id.raw(), b"echo hi\n");

        let pane = app.panes.get(&pane_id).unwrap();
        assert!(pane.external_input_flash_started.is_some());
    }

    #[test]
    fn send_input_never_starts_the_external_input_flash_when_the_feature_is_disabled() {
        let mut config = Config::default();
        config.features.external_input_flash = false;
        let mut app = App::new(config, std::env::temp_dir().join("monkeycode-control-test-config-no-flash.toml"));
        let pane_id = app.tabs[0].focused;
        app.control_send_input(pane_id.raw(), b"echo hi\n");

        let pane = app.panes.get(&pane_id).unwrap();
        assert!(pane.external_input_flash_started.is_none());
    }

    #[test]
    fn a_real_bell_starts_the_bell_flash_when_the_feature_is_enabled() {
        let mut app = test_app();
        let pane_id = app.tabs[0].focused;
        app.control_send_input(pane_id.raw(), b"printf '\\a'\n");

        let mut started = false;
        for _ in 0..200 {
            app.pump_pty();
            if app.panes.get(&pane_id).unwrap().bell_flash_started.is_some() {
                started = true;
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(started, "expected a real bell to start the bell flash when the feature is enabled");
    }

    #[test]
    fn a_real_bell_never_starts_the_bell_flash_when_the_feature_is_disabled() {
        let mut config = Config::default();
        config.features.bell_flash = false;
        let mut app = App::new(config, std::env::temp_dir().join("monkeycode-control-test-config-no-bell.toml"));
        let pane_id = app.tabs[0].focused;
        app.control_send_input(pane_id.raw(), b"printf '\\a'\n");

        for _ in 0..200 {
            app.pump_pty();
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(app.panes.get(&pane_id).unwrap().bell_flash_started.is_none());
    }

    #[test]
    fn send_input_on_a_real_pane_records_an_activity_log_entry() {
        let mut app = test_app();
        let pane_id = app.tabs[0].focused;
        app.control_send_input(pane_id.raw(), b"echo hi\n");

        assert_eq!(app.activity_log.len(), 1);
        let entry = app.activity_log.back().unwrap();
        assert_eq!(entry.pane_id, pane_id.raw());
        assert_eq!(entry.byte_count, b"echo hi\n".len());
    }

    #[test]
    fn send_input_on_an_unknown_pane_id_does_not_record_an_activity_log_entry() {
        let mut app = test_app();
        app.control_send_input(999_999, b"echo hi\n");
        assert!(app.activity_log.is_empty());
    }

    #[test]
    fn the_activity_log_never_grows_past_its_bound() {
        let mut app = test_app();
        for i in 0..(ACTIVITY_LOG_LIMIT + 50) {
            app.record_external_input_activity(1, i);
        }
        assert_eq!(app.activity_log.len(), ACTIVITY_LOG_LIMIT);
        assert_eq!(app.activity_log.back().unwrap().byte_count, ACTIVITY_LOG_LIMIT + 49);
    }

    #[test]
    fn control_activity_log_reports_recorded_entries_in_order() {
        let mut app = test_app();
        let pane_id = app.tabs[0].focused;
        app.record_external_input_activity(pane_id.raw(), 3);
        app.record_external_input_activity(pane_id.raw(), 7);

        let response = app.control_activity_log();
        assert_eq!(response["ok"], true);
        let entries = response["result"]["entries"].as_array().unwrap();
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0]["byte_count"], 3);
        assert_eq!(entries[1]["byte_count"], 7);
        assert_eq!(entries[1]["pane_id"], pane_id.raw());
    }

    #[test]
    fn subscribe_to_an_unknown_pane_id_reports_pane_not_found() {
        let mut app = test_app();
        let (tx, _rx) = mpsc::channel();
        let response = app.control_subscribe(999_999, tx);
        assert_eq!(response["ok"], false);
        assert_eq!(response["error"], "pane not found");
        assert!(app.control_subscriptions.is_empty());
    }

    #[test]
    fn subscribe_to_a_real_pane_registers_it() {
        let mut app = test_app();
        let pane_id = app.tabs[0].focused;
        let (tx, _rx) = mpsc::channel();
        let response = app.control_subscribe(pane_id.raw(), tx);
        assert_eq!(response["ok"], true);
        assert_eq!(app.control_subscriptions.len(), 1);
    }

    #[test]
    fn broadcast_reports_an_agent_status_change_and_keeps_the_subscription_alive() {
        let mut app = test_app();
        let pane_id = app.tabs[0].focused;
        let (tx, rx) = mpsc::channel();
        app.control_subscribe(pane_id.raw(), tx);

        app.panes.get_mut(&pane_id).unwrap().vt.feed(b"\x1b]7501;state=working\x07");
        app.broadcast_control_events();

        let event = recv_quickly(&rx).expect("expected an agent_status_changed event");
        assert_eq!(event["event"], "agent_status_changed");
        assert_eq!(event["pane_id"], pane_id.raw());
        assert_eq!(event["status"], "working");
        assert_eq!(app.control_subscriptions.len(), 1);
    }

    #[test]
    fn broadcast_reports_a_finished_block_exactly_once() {
        let mut app = test_app();
        let pane_id = app.tabs[0].focused;
        let (tx, rx) = mpsc::channel();
        app.control_subscribe(pane_id.raw(), tx);

        app.panes
            .get_mut(&pane_id)
            .unwrap()
            .vt
            .feed(b"\x1b]133;A\x07$ \x1b]133;B\x07echo hi\r\n\x1b]133;C\x07hi\r\n\x1b]133;D;0\x07");
        app.broadcast_control_events();

        let event = recv_quickly(&rx).expect("expected a block_finished event");
        assert_eq!(event["event"], "block_finished");
        assert_eq!(event["pane_id"], pane_id.raw());
        assert_eq!(event["exit_code"], 0);

        app.broadcast_control_events();
        assert!(rx.try_recv().is_err(), "the same finished block must not be reported twice");
    }

    #[test]
    fn closing_a_subscribed_pane_sends_pane_closed_and_drops_the_subscription() {
        let mut app = test_app();
        let pane_id = app.tabs[0].focused;
        let (tx, rx) = mpsc::channel();
        app.control_subscribe(pane_id.raw(), tx);

        app.close_pane(pane_id);
        app.broadcast_control_events();

        let event = recv_quickly(&rx).expect("expected a pane_closed event");
        assert_eq!(event["event"], "pane_closed");
        assert_eq!(event["pane_id"], pane_id.raw());
        assert!(
            app.control_subscriptions.is_empty(),
            "the subscription must not linger as a phantom pane after close"
        );
    }

    #[test]
    fn a_disconnected_subscriber_is_dropped_on_the_next_broadcast_without_panicking() {
        let mut app = test_app();
        let pane_id = app.tabs[0].focused;
        let (tx, rx) = mpsc::channel();
        app.control_subscribe(pane_id.raw(), tx);
        drop(rx);

        app.panes.get_mut(&pane_id).unwrap().vt.feed(b"\x1b]7501;state=working\x07");
        app.broadcast_control_events();

        assert!(app.control_subscriptions.is_empty());
    }
}

#[cfg(test)]
mod keybinding_dispatch_tests {
    use super::*;

    const CTRL_SHIFT: ModifiersState = ModifiersState::CONTROL.union(ModifiersState::SHIFT);

    fn character(c: &str) -> Key {
        Key::Character(c.into())
    }

    #[test]
    fn every_legacy_hardcoded_shortcut_still_resolves_to_its_action_through_the_default_config() {
        let defaults = Config::default();
        let legacy_shortcuts = [
            ("c", KeyAction::CopySelection),
            ("v", KeyAction::PasteClipboard),
            ("w", KeyAction::ClosePane),
            ("p", KeyAction::OpenPreferences),
            ("e", KeyAction::SplitVertical),
            ("o", KeyAction::SplitHorizontal),
            ("x", KeyAction::ToggleZoom),
            ("t", KeyAction::NewTab),
            ("g", KeyAction::ToggleBroadcast),
        ];
        for (key, expected_action) in legacy_shortcuts {
            let combo = key_combo_from_event(CTRL_SHIFT, &character(key))
                .unwrap_or_else(|| panic!("ctrl+shift+{key} should produce a combo"));
            assert_eq!(
                defaults.keybindings.action_for(&combo),
                Some(expected_action),
                "ctrl+shift+{key} should resolve to {expected_action:?} by default, matching \
                 the legacy hardcoded behavior"
            );
        }
    }

    #[test]
    fn an_uppercase_character_matches_the_same_binding_as_lowercase_just_like_the_legacy_eq_ignore_ascii_case() {
        let defaults = Config::default();
        let lower = key_combo_from_event(CTRL_SHIFT, &character("e")).unwrap();
        let upper = key_combo_from_event(CTRL_SHIFT, &character("E")).unwrap();
        assert_eq!(lower, upper);
        assert_eq!(defaults.keybindings.action_for(&upper), Some(KeyAction::SplitVertical));
    }

    #[test]
    fn ctrl_alone_without_shift_never_triggers_a_configurable_action() {
        let defaults = Config::default();
        let combo = key_combo_from_event(ModifiersState::CONTROL, &character("e")).unwrap();
        assert_eq!(defaults.keybindings.action_for(&combo), None);
    }

    #[test]
    fn shift_alone_without_ctrl_never_triggers_a_configurable_action() {
        let defaults = Config::default();
        let combo = key_combo_from_event(ModifiersState::SHIFT, &character("e")).unwrap();
        assert_eq!(defaults.keybindings.action_for(&combo), None);
    }

    #[test]
    fn plain_typing_with_no_modifiers_never_triggers_a_configurable_action() {
        let defaults = Config::default();
        let combo = key_combo_from_event(ModifiersState::empty(), &character("e")).unwrap();
        assert_eq!(defaults.keybindings.action_for(&combo), None);
    }

    #[test]
    fn a_named_key_with_ctrl_shift_held_is_not_bound_to_any_default_action() {
        let defaults = Config::default();
        let combo = key_combo_from_event(CTRL_SHIFT, &Key::Named(NamedKey::Escape)).unwrap();
        assert_eq!(defaults.keybindings.action_for(&combo), None);
    }

    #[test]
    fn dead_keys_never_produce_a_combo() {
        assert_eq!(key_combo_from_event(CTRL_SHIFT, &Key::Dead(Some('e'))), None);
    }

    #[test]
    fn remapping_an_action_fires_the_new_combo_and_no_longer_the_old_one() {
        let mut config = Config::default();
        let displaced =
            config.keybindings.set(KeyAction::NewTab, monkeycode_config::KeyCombo::new(true, false, "n"));
        assert_eq!(displaced, None);

        let old_combo = key_combo_from_event(CTRL_SHIFT, &character("t")).unwrap();
        assert_eq!(
            config.keybindings.action_for(&old_combo),
            None,
            "the old ctrl+shift+t shortcut must stop firing NewTab after remapping"
        );

        let new_combo = key_combo_from_event(ModifiersState::CONTROL, &character("n")).unwrap();
        assert_eq!(
            config.keybindings.action_for(&new_combo),
            Some(KeyAction::NewTab),
            "the new ctrl+n shortcut must now fire NewTab"
        );
    }

    #[test]
    fn remapping_to_a_combo_already_used_by_another_action_swaps_instead_of_losing_either_binding() {
        let mut config = Config::default();
        let close_pane_combo = config.keybindings.get(KeyAction::ClosePane).clone();

        let displaced = config.keybindings.set(KeyAction::NewTab, close_pane_combo.clone());
        assert_eq!(displaced, Some(KeyAction::ClosePane));

        assert_eq!(config.keybindings.action_for(&close_pane_combo), Some(KeyAction::NewTab));
        let new_tab_combo = key_combo_from_event(CTRL_SHIFT, &character("t")).unwrap();
        assert_eq!(config.keybindings.action_for(&new_tab_combo), Some(KeyAction::ClosePane));
    }

    #[test]
    fn egui_key_combo_requires_ctrl_or_shift_to_avoid_swallowing_plain_typing() {
        assert_eq!(key_combo_from_egui_key(egui::Key::E, egui::Modifiers::NONE), None);
        assert_eq!(
            key_combo_from_egui_key(egui::Key::E, egui::Modifiers { ctrl: true, ..egui::Modifiers::NONE }),
            Some(monkeycode_config::KeyCombo::new(true, false, "e"))
        );
    }

    #[test]
    fn egui_key_combo_never_captures_escape_so_it_can_still_cancel() {
        assert_eq!(
            key_combo_from_egui_key(
                egui::Key::Escape,
                egui::Modifiers { ctrl: true, ..egui::Modifiers::NONE }
            ),
            None
        );
    }

    #[test]
    fn egui_key_combo_rejects_multi_character_key_names() {
        assert_eq!(
            key_combo_from_egui_key(egui::Key::F1, egui::Modifiers { ctrl: true, ..egui::Modifiers::NONE }),
            None
        );
    }

    #[test]
    fn ctrl_shift_f_resolves_to_open_search_by_default() {
        let defaults = Config::default();
        let combo = key_combo_from_event(CTRL_SHIFT, &character("f")).unwrap();
        assert_eq!(defaults.keybindings.action_for(&combo), Some(KeyAction::OpenSearch));
    }
}

#[cfg(test)]
mod search_tests {
    use super::*;

    fn unique_config_path(tag: &str) -> PathBuf {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        std::env::temp_dir().join(format!("monkeycode-test-search-{tag}-{nanos}/monkeycode.toml"))
    }

    #[test]
    fn open_search_sets_the_overlay_state() {
        let mut app = App::new(Config::default(), unique_config_path("open"));

        app.open_search();

        assert!(app.search_open);
        assert!(app.search_request_focus);
    }

    #[test]
    fn close_search_clears_the_overlay_and_the_focused_panes_matches() {
        let mut app = App::new(Config::default(), unique_config_path("close"));
        let pane_id = app.tabs[0].focused;
        app.panes.get_mut(&pane_id).unwrap().vt.feed(b"foo bar foo");
        app.open_search();
        app.panes.get_mut(&pane_id).unwrap().vt.set_search_query("foo");

        app.close_search();

        assert!(!app.search_open);
        assert_eq!(app.panes.get(&pane_id).unwrap().vt.search_match_count(), 0);
    }

    #[test]
    fn search_next_and_prev_cycle_through_matches_on_the_focused_pane() {
        let mut app = App::new(Config::default(), unique_config_path("cycle"));
        let pane_id = app.tabs[0].focused;
        app.panes.get_mut(&pane_id).unwrap().vt.feed(b"foo bar foo baz foo");
        app.panes.get_mut(&pane_id).unwrap().vt.set_search_query("foo");
        assert_eq!(app.panes.get(&pane_id).unwrap().vt.search_active_index(), Some(0));

        app.search_next();
        assert_eq!(app.panes.get(&pane_id).unwrap().vt.search_active_index(), Some(1));

        app.search_next();
        assert_eq!(app.panes.get(&pane_id).unwrap().vt.search_active_index(), Some(2));

        app.search_next();
        assert_eq!(
            app.panes.get(&pane_id).unwrap().vt.search_active_index(),
            Some(0),
            "next from the last match should wrap to the first"
        );

        app.search_prev();
        assert_eq!(
            app.panes.get(&pane_id).unwrap().vt.search_active_index(),
            Some(2),
            "prev from the first match should wrap to the last"
        );
    }

    #[test]
    fn search_next_and_prev_never_panic_with_no_matches() {
        let mut app = App::new(Config::default(), unique_config_path("no_matches"));
        app.search_next();
        app.search_prev();
    }
}

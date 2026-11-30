mod agent_worktree;
mod app;
mod context_menu;
mod control_socket;
mod changes_panel;
mod event_handler;
mod git_changes;
mod kitty_keyboard;
mod layout;
mod pane_arrange;
mod pane_titles;
mod palette;
mod plugins;
mod saved_layouts;
mod session;
mod tab_bar;
mod touch;

use app::{App, BroadcastMode};
use touch::TouchTracker;

use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;
use std::sync::mpsc::Sender;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde_json::{Value, json};
use winit::application::ApplicationHandler;
use winit::event::{ElementState, MouseButton, MouseScrollDelta, TouchPhase, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::keyboard::{Key, ModifiersState, NamedKey};
use winit::platform::modifier_supplement::KeyEventExtModifierSupplement;
use winit::platform::wayland::WindowAttributesExtWayland;
use winit::window::{Icon, Window, WindowId};

use monkeyshell_config::{Config, KeyAction, KeyCombo};
use monkeyshell_renderer::{PanelView, Renderer, TabBarView};
use monkeyshell_vt::{
    AgentStatus, Block, Cell, CellEdge, Scroll, SelectionKind, KITTY_FLAG_REPORT_EVENT_TYPES,
};

use context_menu::{
    ContextMenu, MenuAction, PluginEntry, attach_link_to_menu, attach_plugin_actions, build_tab_context_menu, context_menu_hit_test, context_menu_separator_index,
    open_or_reposition_context_menu, resolve_context_menu_action,
};
use control_socket::{ControlRequest, ControlSocketServer};
use kitty_keyboard::{KittyEventType, kitty_key_event_to_bytes};
use layout::{PaneId, PixelRect, compute_rects, inset_rect};
use palette::PaletteEntry;
use session::{Pane, Tab};
use tab_bar::{
    build_tab_bar, close_button_width, tab_bar_close_button_hit_test, tab_bar_height,
    tab_bar_new_tab_button_hit_test, tab_bar_tab_hit_test,
};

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
const DEFAULT_WINDOW_TITLE: &str = "MonkeyShell";
const MAX_PTY_READS_PER_TICK: usize = 64;
const PTY_READ_CHUNK_SIZE: usize = 4096;
const WAIT_MS: u64 = 10;
const SEARCH_MATCH_BACKGROUND: monkeyshell_vt::Rgb = monkeyshell_vt::Rgb { r: 0x8a, g: 0x6d, b: 0x00 };
const SEARCH_ACTIVE_MATCH_BACKGROUND: monkeyshell_vt::Rgb =
    monkeyshell_vt::Rgb { r: 0xe6, g: 0x9a, b: 0x00 };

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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum MouseReportKind {
    Press,
    Release,
    Motion,
}

pub(crate) fn mouse_report_button_code(button: MouseButton) -> Option<u16> {
    match button {
        MouseButton::Left => Some(0),
        MouseButton::Middle => Some(1),
        MouseButton::Right => Some(2),
        _ => None,
    }
}

pub(crate) fn sgr_mouse_report_bytes(
    button_code: u16,
    kind: MouseReportKind,
    col: u16,
    row: u16,
    modifiers: ModifiersState,
) -> Vec<u8> {
    let mut code = button_code;
    if kind == MouseReportKind::Motion {
        code |= 0x20;
    }
    if modifiers.shift_key() {
        code |= 0x04;
    }
    if modifiers.alt_key() {
        code |= 0x08;
    }
    if modifiers.control_key() {
        code |= 0x10;
    }
    let final_char = if kind == MouseReportKind::Release { 'm' } else { 'M' };
    format!("\x1b[<{code};{};{}{final_char}", col as u32 + 1, row as u32 + 1).into_bytes()
}

pub(crate) fn legacy_mouse_report_bytes(
    button_code: u16,
    kind: MouseReportKind,
    col: u16,
    row: u16,
    modifiers: ModifiersState,
) -> Option<Vec<u8>> {
    const MAX_COORD: u16 = 222;
    if col > MAX_COORD || row > MAX_COORD {
        return None;
    }
    let mut code = if kind == MouseReportKind::Release { 3 } else { button_code };
    if kind == MouseReportKind::Motion {
        code |= 0x20;
    }
    if modifiers.shift_key() {
        code |= 0x04;
    }
    if modifiers.alt_key() {
        code |= 0x08;
    }
    if modifiers.control_key() {
        code |= 0x10;
    }
    Some(vec![0x1b, b'[', b'M', (code + 32) as u8, (col + 33) as u8, (row + 33) as u8])
}

pub(crate) fn mouse_report_bytes(
    sgr: bool,
    button_code: u16,
    kind: MouseReportKind,
    col: u16,
    row: u16,
    modifiers: ModifiersState,
) -> Option<Vec<u8>> {
    if sgr {
        Some(sgr_mouse_report_bytes(button_code, kind, col, row, modifiers))
    } else {
        legacy_mouse_report_bytes(button_code, kind, col, row, modifiers)
    }
}

pub(crate) fn wheel_report_bytes(
    sgr: bool,
    scrolled_up: bool,
    col: u16,
    row: u16,
    modifiers: ModifiersState,
) -> Option<Vec<u8>> {
    mouse_report_bytes(sgr, if scrolled_up { 64 } else { 65 }, MouseReportKind::Press, col, row, modifiers)
}

const FONT_ZOOM_POINTS_PER_WHEEL_NOTCH: f64 = 1.0;

fn accumulate_font_zoom_points(accumulator: &mut f64, delta: MouseScrollDelta, cell_height: f32) -> i32 {
    let raw_points = match delta {
        MouseScrollDelta::LineDelta(_, y) => y as f64 * FONT_ZOOM_POINTS_PER_WHEEL_NOTCH,
        MouseScrollDelta::PixelDelta(position) if cell_height > 0.0 => {
            position.y / cell_height as f64
        }
        MouseScrollDelta::PixelDelta(_) => 0.0,
    };
    *accumulator += raw_points;
    let whole_points = accumulator.trunc();
    *accumulator -= whole_points;
    whole_points as i32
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
        .arg("MonkeyShell")
        .arg("--")
        .arg("Agent status changed")
        .arg(body)
        .spawn();
}

fn external_input_flash_active(started: Instant, now: Instant) -> bool {
    flash_active(started, now, EXTERNAL_INPUT_FLASH_DURATION)
}

pub(crate) fn pane_should_show_focus_border(
    is_focused: bool,
    broadcast_mode: BroadcastMode,
    is_broadcast_group_member: bool,
) -> bool {
    is_focused || (broadcast_mode == BroadcastMode::Group && is_broadcast_group_member)
}

fn cursor_shape_for_pane(
    shape: monkeyshell_vt::CursorShape,
    is_focused_pane: bool,
    window_focused: bool,
) -> monkeyshell_vt::CursorShape {
    if shape == monkeyshell_vt::CursorShape::Block && !(is_focused_pane && window_focused) {
        monkeyshell_vt::CursorShape::HollowBlock
    } else {
        shape
    }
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

const APP_ICON_RGBA: &[u8] = include_bytes!("../../assets/icons/monkeyshell-32.rgba");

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

fn copy_to_primary(clipboard: &mut Option<arboard::Clipboard>, text: &str) {
    use arboard::{LinuxClipboardKind, SetExtLinux};
    if let Some(cb) = clipboard_handle(clipboard) {
        let _ = cb.set().clipboard(LinuxClipboardKind::Primary).text(text.to_owned());
    }
}

fn read_primary(clipboard: &mut Option<arboard::Clipboard>) -> Option<String> {
    use arboard::{GetExtLinux, LinuxClipboardKind};
    clipboard_handle(clipboard)?.get().clipboard(LinuxClipboardKind::Primary).text().ok()
}

fn paste_payload(bracketed: bool, text: &str) -> Vec<u8> {
    if !bracketed {
        return text.as_bytes().to_vec();
    }
    let mut out = Vec::with_capacity(text.len() + 12);
    out.extend_from_slice(b"\x1b[200~");
    out.extend_from_slice(text.as_bytes());
    out.extend_from_slice(b"\x1b[201~");
    out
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
        let mut app = App::new(Config::default(), std::env::temp_dir().join("monkeyshell-test-prefs-section.toml"));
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
        std::env::temp_dir().join(format!("monkeyshell-test-profiles-{tag}-{nanos}/monkeyshell.toml"))
    }

    #[test]
    fn create_profile_saves_it_to_disk_and_marks_it_active() {
        let config_path = unique_config_path("create");
        let mut app = App::new(Config::default(), config_path);

        app.create_profile("trabajo".to_string());

        assert_eq!(app.config.active_profile, Some("trabajo".to_string()));
        assert_eq!(monkeyshell_config::list_profiles(&app.profiles_dir), vec!["trabajo".to_string()]);
    }

    #[test]
    fn activate_profile_applies_its_font_and_colors_live() {
        let config_path = unique_config_path("activate");
        let mut app = App::new(Config::default(), config_path);

        let personal = Config {
            font_size: 24.0,
            colors: monkeyshell_config::Theme {
                foreground: monkeyshell_vt::Rgb { r: 1, g: 2, b: 3 },
                ..Config::default().colors
            },
            ..Config::default()
        };
        monkeyshell_config::save_profile(&app.profiles_dir, "personal", &personal).unwrap();

        app.activate_profile("personal");

        assert_eq!(app.config.font_size, 24.0);
        assert_eq!(app.config.colors.foreground, monkeyshell_vt::Rgb { r: 1, g: 2, b: 3 });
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
        assert_eq!(monkeyshell_config::list_profiles(&app.profiles_dir), vec!["work".to_string()]);
    }

    #[test]
    fn deleting_the_active_profile_falls_back_to_no_active_profile_without_crashing() {
        let config_path = unique_config_path("delete_active");
        let mut app = App::new(Config::default(), config_path);
        app.create_profile("trabajo".to_string());
        assert_eq!(app.config.active_profile, Some("trabajo".to_string()));

        app.delete_profile("trabajo");

        assert_eq!(app.config.active_profile, None);
        assert!(monkeyshell_config::list_profiles(&app.profiles_dir).is_empty());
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
    let is_rebindable_named_key = matches!(name, "PageUp" | "PageDown" | "Home" | "End" | "Space");
    if name.chars().count() != 1 && !is_rebindable_named_key {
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

fn named_key_bytes(key: &NamedKey, app_cursor_keys: bool) -> Option<&'static [u8]> {
    match key {
        NamedKey::Enter => Some(b"\r"),
        NamedKey::Backspace => Some(&[0x7f]),
        NamedKey::Tab => Some(b"\t"),
        NamedKey::ArrowUp => Some(if app_cursor_keys { b"\x1bOA" } else { b"\x1b[A" }),
        NamedKey::ArrowDown => Some(if app_cursor_keys { b"\x1bOB" } else { b"\x1b[B" }),
        NamedKey::ArrowRight => Some(if app_cursor_keys { b"\x1bOC" } else { b"\x1b[C" }),
        NamedKey::ArrowLeft => Some(if app_cursor_keys { b"\x1bOD" } else { b"\x1b[D" }),
        NamedKey::Home => Some(if app_cursor_keys { b"\x1bOH" } else { b"\x1b[H" }),
        NamedKey::End => Some(if app_cursor_keys { b"\x1bOF" } else { b"\x1b[F" }),
        NamedKey::Delete => Some(b"\x1b[3~"),
        NamedKey::PageUp => Some(b"\x1b[5~"),
        NamedKey::PageDown => Some(b"\x1b[6~"),
        _ => None,
    }
}

fn key_event_to_bytes(event: &winit::event::KeyEvent, app_cursor_keys: bool) -> Option<Vec<u8>> {
    if let Key::Named(named) = &event.logical_key
        && let Some(bytes) = named_key_bytes(named, app_cursor_keys)
    {
        return Some(bytes.to_vec());
    }
    event
        .text_with_all_modifiers()
        .map(|text| text.as_bytes().to_vec())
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
    Option<(u16, u16, monkeyshell_vt::CursorShape)>,
    monkeyshell_vt::Damage,
    bool,
    bool,
    bool,
    Option<monkeyshell_vt::AgentStatus>,
    f32,
);


fn main() {
    let config_path = std::env::var_os("MONKEYSHELL_CONFIG")
        .map(PathBuf::from)
        .unwrap_or_else(|| dirs_config_path().unwrap_or_else(|| PathBuf::from("monkeyshell.toml")));
    let (config, config_issue) = Config::load_with_status(&config_path);
    if let Some(issue) = config_issue.as_ref() {
        eprintln!("monkeyshell: {issue}");
        let mut backup = config_path.clone().into_os_string();
        backup.push(".broken");
        let _ = std::fs::copy(&config_path, PathBuf::from(backup));
    }

    let event_loop = EventLoop::new().expect("failed to create event loop");
    event_loop.set_control_flow(ControlFlow::WaitUntil(Instant::now()));

    let mut app = App::new(config, config_path);
    app.config_notice = config_issue;
    event_loop.run_app(&mut app).expect("event loop failed");
}

fn dirs_config_path() -> Option<PathBuf> {
    let home = std::env::var_os("HOME")?;
    Some(PathBuf::from(home).join(".config/monkeyshell/monkeyshell.toml"))
}

fn plugins_dir_for(config_path: &std::path::Path) -> PathBuf {
    config_path
        .parent()
        .map(|parent| parent.join("plugins"))
        .unwrap_or_else(|| PathBuf::from("plugins"))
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
    fn named_keys_map_to_expected_control_sequences_in_normal_cursor_mode() {
        assert_eq!(named_key_bytes(&NamedKey::Enter, false), Some(&b"\r"[..]));
        assert_eq!(named_key_bytes(&NamedKey::Backspace, false), Some(&[0x7f][..]));
        assert_eq!(named_key_bytes(&NamedKey::Tab, false), Some(&b"\t"[..]));
        assert_eq!(named_key_bytes(&NamedKey::ArrowUp, false), Some(&b"\x1b[A"[..]));
        assert_eq!(named_key_bytes(&NamedKey::ArrowDown, false), Some(&b"\x1b[B"[..]));
        assert_eq!(named_key_bytes(&NamedKey::ArrowRight, false), Some(&b"\x1b[C"[..]));
        assert_eq!(named_key_bytes(&NamedKey::ArrowLeft, false), Some(&b"\x1b[D"[..]));
        assert_eq!(named_key_bytes(&NamedKey::Home, false), Some(&b"\x1b[H"[..]));
        assert_eq!(named_key_bytes(&NamedKey::End, false), Some(&b"\x1b[F"[..]));
        assert_eq!(named_key_bytes(&NamedKey::Delete, false), Some(&b"\x1b[3~"[..]));
        assert_eq!(named_key_bytes(&NamedKey::PageUp, false), Some(&b"\x1b[5~"[..]));
        assert_eq!(named_key_bytes(&NamedKey::PageDown, false), Some(&b"\x1b[6~"[..]));
    }

    #[test]
    fn cursor_keys_switch_to_ss3_sequences_in_application_cursor_mode() {
        assert_eq!(named_key_bytes(&NamedKey::ArrowUp, true), Some(&b"\x1bOA"[..]));
        assert_eq!(named_key_bytes(&NamedKey::ArrowDown, true), Some(&b"\x1bOB"[..]));
        assert_eq!(named_key_bytes(&NamedKey::ArrowRight, true), Some(&b"\x1bOC"[..]));
        assert_eq!(named_key_bytes(&NamedKey::ArrowLeft, true), Some(&b"\x1bOD"[..]));
        assert_eq!(named_key_bytes(&NamedKey::Home, true), Some(&b"\x1bOH"[..]));
        assert_eq!(named_key_bytes(&NamedKey::End, true), Some(&b"\x1bOF"[..]));
    }

    #[test]
    fn keys_unrelated_to_cursor_mode_stay_the_same_in_either_mode() {
        assert_eq!(named_key_bytes(&NamedKey::Delete, true), Some(&b"\x1b[3~"[..]));
        assert_eq!(named_key_bytes(&NamedKey::PageUp, true), Some(&b"\x1b[5~"[..]));
        assert_eq!(named_key_bytes(&NamedKey::PageDown, true), Some(&b"\x1b[6~"[..]));
    }

    #[test]
    fn unmapped_named_keys_return_none() {
        assert_eq!(named_key_bytes(&NamedKey::F1, false), None);
        assert_eq!(named_key_bytes(&NamedKey::Escape, false), None);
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
    fn font_zoom_line_delta_changes_one_point_per_notch_in_either_direction() {
        let mut accumulator = 0.0;
        assert_eq!(
            accumulate_font_zoom_points(&mut accumulator, MouseScrollDelta::LineDelta(0.0, 1.0), 20.0),
            1
        );
        let mut accumulator = 0.0;
        assert_eq!(
            accumulate_font_zoom_points(&mut accumulator, MouseScrollDelta::LineDelta(0.0, -1.0), 20.0),
            -1
        );
    }

    #[test]
    fn mouse_report_button_code_maps_the_three_buttons_winit_supports() {
        assert_eq!(mouse_report_button_code(MouseButton::Left), Some(0));
        assert_eq!(mouse_report_button_code(MouseButton::Middle), Some(1));
        assert_eq!(mouse_report_button_code(MouseButton::Right), Some(2));
        assert_eq!(mouse_report_button_code(MouseButton::Back), None);
        assert_eq!(mouse_report_button_code(MouseButton::Forward), None);
    }

    #[test]
    fn legacy_left_press_is_esc_bracket_m_with_offset_bytes() {
        let bytes = legacy_mouse_report_bytes(0, MouseReportKind::Press, 4, 9, ModifiersState::empty());
        assert_eq!(bytes, Some(vec![0x1b, b'[', b'M', 32, 4 + 33, 9 + 33]));
    }

    #[test]
    fn legacy_release_always_reports_button_three() {
        let bytes = legacy_mouse_report_bytes(2, MouseReportKind::Release, 0, 0, ModifiersState::empty());
        assert_eq!(bytes, Some(vec![0x1b, b'[', b'M', 3 + 32, 33, 33]));
    }

    #[test]
    fn legacy_motion_and_modifiers_set_their_bits() {
        let bytes = legacy_mouse_report_bytes(0, MouseReportKind::Motion, 0, 0, ModifiersState::CONTROL);
        assert_eq!(bytes, Some(vec![0x1b, b'[', b'M', (0x20 | 0x10) + 32, 33, 33]));
    }

    #[test]
    fn legacy_reports_are_dropped_past_the_223_cell_limit_instead_of_overflowing() {
        assert!(legacy_mouse_report_bytes(0, MouseReportKind::Press, 222, 0, ModifiersState::empty()).is_some());
        assert_eq!(legacy_mouse_report_bytes(0, MouseReportKind::Press, 223, 0, ModifiersState::empty()), None);
        assert_eq!(legacy_mouse_report_bytes(0, MouseReportKind::Press, 0, 223, ModifiersState::empty()), None);
    }

    #[test]
    fn mouse_report_bytes_picks_the_encoding_from_the_sgr_flag() {
        let sgr = mouse_report_bytes(true, 0, MouseReportKind::Press, 0, 0, ModifiersState::empty());
        assert_eq!(sgr, Some(b"\x1b[<0;1;1M".to_vec()));
        let legacy = mouse_report_bytes(false, 0, MouseReportKind::Press, 0, 0, ModifiersState::empty());
        assert_eq!(legacy, Some(vec![0x1b, b'[', b'M', 32, 33, 33]));
    }

    #[test]
    fn wheel_report_bytes_uses_buttons_64_and_65_in_both_encodings() {
        assert_eq!(
            wheel_report_bytes(false, true, 0, 0, ModifiersState::empty()),
            Some(vec![0x1b, b'[', b'M', 64 + 32, 33, 33])
        );
        assert_eq!(
            wheel_report_bytes(true, false, 0, 0, ModifiersState::empty()),
            Some(b"\x1b[<65;1;1M".to_vec())
        );
    }

    #[test]
    fn sgr_mouse_report_bytes_encodes_a_left_press_with_one_based_coordinates() {
        let bytes = sgr_mouse_report_bytes(0, MouseReportKind::Press, 4, 9, ModifiersState::empty());
        assert_eq!(bytes, b"\x1b[<0;5;10M".to_vec());
    }

    #[test]
    fn sgr_mouse_report_bytes_release_uses_lowercase_m() {
        let bytes = sgr_mouse_report_bytes(0, MouseReportKind::Release, 0, 0, ModifiersState::empty());
        assert_eq!(bytes, b"\x1b[<0;1;1m".to_vec());
    }

    #[test]
    fn sgr_mouse_report_bytes_motion_sets_the_motion_bit() {
        let bytes = sgr_mouse_report_bytes(0, MouseReportKind::Motion, 0, 0, ModifiersState::empty());
        assert_eq!(bytes, b"\x1b[<32;1;1M".to_vec());
    }

    #[test]
    fn sgr_mouse_report_bytes_encodes_modifiers() {
        let bytes =
            sgr_mouse_report_bytes(2, MouseReportKind::Press, 0, 0, ModifiersState::SHIFT);
        assert_eq!(bytes, b"\x1b[<6;1;1M".to_vec());
        let bytes =
            sgr_mouse_report_bytes(2, MouseReportKind::Press, 0, 0, ModifiersState::CONTROL);
        assert_eq!(bytes, b"\x1b[<18;1;1M".to_vec());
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
    fn cursor_shape_for_pane_stays_filled_block_for_the_focused_pane_in_a_focused_window() {
        assert_eq!(
            cursor_shape_for_pane(monkeyshell_vt::CursorShape::Block, true, true),
            monkeyshell_vt::CursorShape::Block
        );
    }

    #[test]
    fn cursor_shape_for_pane_goes_hollow_for_the_focused_pane_in_an_unfocused_window() {
        assert_eq!(
            cursor_shape_for_pane(monkeyshell_vt::CursorShape::Block, true, false),
            monkeyshell_vt::CursorShape::HollowBlock
        );
    }

    #[test]
    fn cursor_shape_for_pane_goes_hollow_for_an_unfocused_pane_even_in_a_focused_window() {
        assert_eq!(
            cursor_shape_for_pane(monkeyshell_vt::CursorShape::Block, false, true),
            monkeyshell_vt::CursorShape::HollowBlock
        );
    }

    #[test]
    fn cursor_shape_for_pane_leaves_non_block_shapes_untouched() {
        assert_eq!(
            cursor_shape_for_pane(monkeyshell_vt::CursorShape::Beam, false, false),
            monkeyshell_vt::CursorShape::Beam
        );
        assert_eq!(
            cursor_shape_for_pane(monkeyshell_vt::CursorShape::Underline, false, false),
            monkeyshell_vt::CursorShape::Underline
        );
    }

    #[test]
    fn pane_should_show_focus_border_is_true_for_the_focused_pane_in_any_broadcast_mode() {
        assert!(pane_should_show_focus_border(true, BroadcastMode::Off, false));
        assert!(pane_should_show_focus_border(true, BroadcastMode::All, false));
        assert!(pane_should_show_focus_border(true, BroadcastMode::Group, false));
    }

    #[test]
    fn pane_should_show_focus_border_highlights_group_members_only_in_group_mode() {
        assert!(pane_should_show_focus_border(false, BroadcastMode::Group, true));
        assert!(!pane_should_show_focus_border(false, BroadcastMode::All, true));
        assert!(!pane_should_show_focus_border(false, BroadcastMode::Off, true));
        assert!(!pane_should_show_focus_border(false, BroadcastMode::Group, false));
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
mod paste_payload_tests {
    use super::*;

    #[test]
    fn plain_paste_sends_text_unmodified() {
        assert_eq!(paste_payload(false, "hello"), b"hello".to_vec());
    }

    #[test]
    fn bracketed_paste_wraps_text_in_bracket_markers() {
        let mut expected = b"\x1b[200~".to_vec();
        expected.extend_from_slice(b"hello");
        expected.extend_from_slice(b"\x1b[201~");
        assert_eq!(paste_payload(true, "hello"), expected);
    }
}

#[cfg(test)]
mod app_pane_lifecycle_tests {
    use super::*;
    use layout::{Orientation, SplitNode};

    #[test]
    fn new_app_starts_with_exactly_one_tab_and_one_pane() {
        let app = App::new(Config::default(), std::env::temp_dir().join("monkeyshell-test-config.toml"));
        assert_eq!(app.tabs.len(), 1);
        assert_eq!(app.panes.len(), 1);
        assert_eq!(app.active_tab, 0);
        let pane_id = app.tabs[0].focused;
        assert_eq!(app.tabs[0].root, SplitNode::Leaf(pane_id));
        assert!(app.panes.contains_key(&pane_id));
    }

    #[test]
    fn closing_the_only_pane_closes_its_tab() {
        let mut app = App::new(Config::default(), std::env::temp_dir().join("monkeyshell-test-config.toml"));
        let pane_id = app.tabs[0].focused;

        app.close_pane(pane_id);

        assert!(app.tabs.is_empty());
        assert!(app.panes.is_empty());
    }

    #[test]
    fn closing_one_pane_of_a_split_tab_keeps_the_tab_open_on_the_sibling() {
        let mut app = App::new(Config::default(), std::env::temp_dir().join("monkeyshell-test-config.toml"));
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
        let mut app = App::new(Config::default(), std::env::temp_dir().join("monkeyshell-test-config.toml"));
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
        let mut app = App::new(Config::default(), std::env::temp_dir().join("monkeyshell-test-config.toml"));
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
        App::new(Config::default(), std::env::temp_dir().join("monkeyshell-test-config.toml"))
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
            std::env::temp_dir().join(format!("monkeyshell-layout-apptest-{}", std::process::id()));
        let config_path = config_dir.join("monkeyshell.toml");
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
    fn load_saved_layout_seeds_new_panes_with_the_current_defaults_without_touching_existing_ones() {
        let config_dir =
            std::env::temp_dir().join(format!("monkeyshell-layout-zoom-apptest-{}", std::process::id()));
        let config_path = config_dir.join("monkeyshell.toml");
        let mut app = App::new(Config::default(), config_path);

        app.save_current_layout_as("zoom-test".to_string());

        let original_id = app.tabs[0].focused;
        app.zoom_pane_font_with_wheel(original_id, MouseScrollDelta::LineDelta(0.0, 5.0));
        let zoomed_cell_size = app.panes.get(&original_id).unwrap().cell_size;
        assert_ne!(zoomed_cell_size, app.cell_size);

        app.load_saved_layout("zoom-test");
        let restored_id = app.tabs[app.active_tab].focused;

        assert_eq!(app.panes.get(&restored_id).unwrap().cell_size, app.cell_size);
        assert_eq!(app.panes.get(&restored_id).unwrap().font_size, app.config.font_size);
        assert_eq!(app.panes.get(&original_id).unwrap().cell_size, zoomed_cell_size);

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
        assert_eq!(crate::tab_bar::tab_label(tab, &app.panes), "1");
    }

    #[test]
    fn tab_label_uses_the_focused_panes_osc_title_once_it_sets_one() {
        let mut app = test_app();
        let pane_id = app.tabs[0].focused;
        app.panes.get_mut(&pane_id).unwrap().vt.feed(b"\x1b]0;neovim\x07");
        let tab = &app.tabs[0];
        assert_eq!(crate::tab_bar::tab_label(tab, &app.panes), "neovim");
    }

    #[test]
    fn window_title_flags_an_active_broadcast_mode() {
        let mut app = test_app();
        assert_eq!(app.desired_window_title(), DEFAULT_WINDOW_TITLE);

        app.broadcast_mode = BroadcastMode::All;
        assert_eq!(app.desired_window_title(), format!("{DEFAULT_WINDOW_TITLE} [broadcast: all panes]"));

        app.broadcast_mode = BroadcastMode::Group;
        assert_eq!(app.desired_window_title(), format!("{DEFAULT_WINDOW_TITLE} [broadcast: group]"));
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
        app.panes.get_mut(&pane_id).unwrap().vt.feed(b"\x1b]2;zsh: ~/monkeyshell\x07");
        assert_eq!(app.desired_window_title(), "zsh: ~/monkeyshell");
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
    fn handle_tab_bar_click_on_a_tab_starts_a_drag_from_that_tab() {
        let mut app = test_app();
        app.new_tab();

        let bar = build_tab_bar(&app.tabs, &app.panes, WINDOW_W, app.cell_size.0, app.cell_size.1);
        let first_tab_x = (bar.new_tab_button_width + 1.0) as f64;
        app.handle_tab_bar_click_with_width(first_tab_x, 1.0, WINDOW_W);

        assert_eq!(app.dragging_tab, Some(0));
    }

    #[test]
    fn handle_tab_drag_swaps_the_dragged_tab_with_the_one_under_the_cursor() {
        let mut app = test_app();
        app.new_tab();
        app.new_tab();
        let names: Vec<String> = app.tabs.iter().map(|tab| tab.name.clone()).collect();
        assert_eq!(names, vec!["1", "2", "3"]);

        let bar = build_tab_bar(&app.tabs, &app.panes, WINDOW_W, app.cell_size.0, app.cell_size.1);
        let third_tab_x = (bar.new_tab_button_width + bar.widths[0] + bar.widths[1] + 1.0) as f64;
        app.handle_tab_drag_with_width(0, third_tab_x, 1.0, WINDOW_W);

        let names: Vec<String> = app.tabs.iter().map(|tab| tab.name.clone()).collect();
        assert_eq!(names, vec!["3", "2", "1"]);
    }

    #[test]
    fn handle_tab_drag_moves_the_active_tab_index_along_with_the_dragged_tab() {
        let mut app = test_app();
        app.new_tab();
        app.new_tab();
        assert_eq!(app.active_tab, 2);

        let bar = build_tab_bar(&app.tabs, &app.panes, WINDOW_W, app.cell_size.0, app.cell_size.1);
        let first_tab_x = (bar.new_tab_button_width + 1.0) as f64;
        app.handle_tab_drag_with_width(2, first_tab_x, 1.0, WINDOW_W);

        assert_eq!(app.active_tab, 0);
        assert_eq!(app.dragging_tab, Some(0));
    }

    #[test]
    fn zoom_pane_font_with_wheel_increases_that_panes_font_size_on_scroll_up() {
        let mut app = test_app();
        let pane_id = app.tabs[0].focused;
        let starting_size = app.panes.get(&pane_id).unwrap().font_size;

        let changed = app.zoom_pane_font_with_wheel(pane_id, MouseScrollDelta::LineDelta(0.0, 1.0));

        assert!(changed);
        assert_eq!(app.panes.get(&pane_id).unwrap().font_size, starting_size + 1.0);
    }

    #[test]
    fn zoom_pane_font_with_wheel_decreases_that_panes_font_size_on_scroll_down() {
        let mut app = test_app();
        let pane_id = app.tabs[0].focused;
        let starting_size = app.panes.get(&pane_id).unwrap().font_size;

        let changed = app.zoom_pane_font_with_wheel(pane_id, MouseScrollDelta::LineDelta(0.0, -1.0));

        assert!(changed);
        assert_eq!(app.panes.get(&pane_id).unwrap().font_size, starting_size - 1.0);
    }

    #[test]
    fn zoom_pane_font_with_wheel_clamps_at_the_configured_minimum() {
        let mut app = test_app();
        let pane_id = app.tabs[0].focused;
        app.panes.get_mut(&pane_id).unwrap().font_size = monkeyshell_config::MIN_FONT_SIZE;

        app.zoom_pane_font_with_wheel(pane_id, MouseScrollDelta::LineDelta(0.0, -1.0));

        assert_eq!(app.panes.get(&pane_id).unwrap().font_size, monkeyshell_config::MIN_FONT_SIZE);
    }

    #[test]
    fn zooming_one_pane_does_not_affect_another_pane_the_chrome_or_the_global_default() {
        let mut app = test_app();
        let first_id = app.tabs[0].focused;
        app.split_focused(Orientation::Vertical);
        let second_id = app.tabs[0].focused;
        assert_ne!(first_id, second_id);

        let starting_chrome_cell_size = app.chrome_cell_size;
        let starting_chrome_font_size = app.chrome_font_size;
        let starting_global_cell_size = app.cell_size;
        let starting_second_cell_size = app.panes.get(&second_id).unwrap().cell_size;

        for _ in 0..20 {
            app.zoom_pane_font_with_wheel(first_id, MouseScrollDelta::LineDelta(0.0, 1.0));
        }

        assert_ne!(app.panes.get(&first_id).unwrap().cell_size, starting_second_cell_size);
        assert_eq!(app.panes.get(&second_id).unwrap().cell_size, starting_second_cell_size);
        assert_eq!(app.cell_size, starting_global_cell_size);
        assert_eq!(app.chrome_cell_size, starting_chrome_cell_size);
        assert_eq!(app.chrome_font_size, starting_chrome_font_size);
    }

    #[test]
    fn split_focused_seeds_the_new_panes_font_size_and_cell_size_from_the_apps_current_defaults() {
        let mut app = test_app();
        app.cell_size = (12.3, 45.6);
        app.config.font_size = 21.0;

        app.split_focused(Orientation::Vertical);
        let new_id = app.tabs[0].focused;

        assert_eq!(app.panes.get(&new_id).unwrap().cell_size, app.cell_size);
        assert_eq!(app.panes.get(&new_id).unwrap().font_size, app.config.font_size);
    }

    #[test]
    fn new_tab_seeds_the_new_panes_font_size_and_cell_size_from_the_apps_current_defaults() {
        let mut app = test_app();
        app.cell_size = (12.3, 45.6);
        app.config.font_size = 21.0;

        app.new_tab();
        let new_id = app.tabs[app.active_tab].focused;

        assert_eq!(app.panes.get(&new_id).unwrap().cell_size, app.cell_size);
        assert_eq!(app.panes.get(&new_id).unwrap().font_size, app.config.font_size);
    }

    #[test]
    fn close_tab_removes_the_tab_and_its_panes() {
        let mut app = test_app();
        app.new_tab();
        assert_eq!(app.tabs.len(), 2);
        assert_eq!(app.panes.len(), 2);

        app.close_tab(0);

        assert_eq!(app.tabs.len(), 1);
        assert_eq!(app.panes.len(), 1);
        assert_eq!(app.active_tab, 0);
        assert_eq!(app.tabs[0].name, "2");
    }

    #[test]
    fn close_tab_clamps_the_active_tab_when_closing_the_last_one() {
        let mut app = test_app();
        app.new_tab();
        assert_eq!(app.active_tab, 1);

        app.close_tab(1);

        assert_eq!(app.tabs.len(), 1);
        assert_eq!(app.active_tab, 0);
    }

    #[test]
    fn handle_tab_bar_click_on_the_close_button_closes_that_tab_instead_of_activating_it() {
        let mut app = test_app();
        app.new_tab();
        assert_eq!(app.tabs.len(), 2);

        let bar = build_tab_bar(&app.tabs, &app.panes, WINDOW_W, app.cell_size.0, app.cell_size.1);
        let first_tab_right = bar.new_tab_button_width as f64 + bar.widths[0] as f64;
        let close_x = first_tab_right - 1.0;
        app.handle_tab_bar_click_with_width(close_x, 1.0, WINDOW_W);

        assert_eq!(app.tabs.len(), 1);
        assert_eq!(app.tabs[0].name, "2");
    }

    #[test]
    fn cycle_broadcast_mode_goes_off_all_group_off() {
        let mut app = test_app();
        assert_eq!(app.broadcast_mode, BroadcastMode::Off);
        app.cycle_broadcast_mode();
        assert_eq!(app.broadcast_mode, BroadcastMode::All);
        app.cycle_broadcast_mode();
        assert_eq!(app.broadcast_mode, BroadcastMode::Group);
        app.cycle_broadcast_mode();
        assert_eq!(app.broadcast_mode, BroadcastMode::Off);
    }

    #[test]
    fn toggle_broadcast_group_member_flips_the_pane_flag() {
        let mut app = test_app();
        let pane_id = app.tabs[0].focused;
        assert!(!app.panes.get(&pane_id).unwrap().broadcast_group_member);
        app.toggle_broadcast_group_member(pane_id);
        assert!(app.panes.get(&pane_id).unwrap().broadcast_group_member);
        app.toggle_broadcast_group_member(pane_id);
        assert!(!app.panes.get(&pane_id).unwrap().broadcast_group_member);
    }

    #[test]
    fn write_to_tab_panes_does_nothing_in_group_mode_when_the_focused_pane_is_not_a_group_member() {
        let mut app = test_app();
        let original_pane_id = app.tabs[0].focused;
        app.split_focused(Orientation::Vertical);
        let new_focused_pane_id = app.tabs[0].focused;
        assert_ne!(original_pane_id, new_focused_pane_id);
        app.panes.get_mut(&original_pane_id).unwrap().broadcast_group_member = true;
        app.broadcast_mode = BroadcastMode::Group;

        app.write_to_tab_panes(b"monkeyshell_group_test\n");
        std::thread::sleep(Duration::from_millis(200));

        let mut buf = [0u8; 4096];
        let seen_on_member = matches!(
            app.panes.get_mut(&original_pane_id).unwrap().pty.read(&mut buf),
            Ok(n) if n > 0 && String::from_utf8_lossy(&buf[..n]).contains("monkeyshell_group_test")
        );
        assert!(!seen_on_member, "el grupo no debería recibir nada si el pane enfocado no es miembro");
    }

    #[test]
    fn write_to_tab_panes_only_reaches_group_members_in_group_mode() {
        let mut app = test_app();
        let pane_id = app.tabs[0].focused;
        app.split_focused(Orientation::Vertical);
        let other_pane_id = *app.tabs[0].panes.iter().find(|id| **id != pane_id).unwrap();
        app.panes.get_mut(&pane_id).unwrap().broadcast_group_member = true;
        app.panes.get_mut(&other_pane_id).unwrap().broadcast_group_member = true;
        app.broadcast_mode = BroadcastMode::Group;

        app.write_to_tab_panes(b"monkeyshell_group_test2\n");

        let mut seen_other = false;
        for _ in 0..100 {
            let mut buf = [0u8; 4096];
            if let Ok(n) = app.panes.get_mut(&other_pane_id).unwrap().pty.read(&mut buf)
                && n > 0
                && String::from_utf8_lossy(&buf[..n]).contains("monkeyshell_group_test2")
            {
                seen_other = true;
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(seen_other, "el otro miembro del grupo debería haber recibido el broadcast");
    }

    #[test]
    fn write_to_tab_panes_broadcasts_the_same_bytes_to_every_pane_in_the_active_tab() {
        let mut app = test_app();
        let first_id = app.tabs[0].focused;
        app.split_focused(Orientation::Vertical);
        let second_id = app.tabs[0].focused;
        assert_ne!(first_id, second_id);
        app.broadcast_mode = BroadcastMode::All;

        app.write_to_tab_panes(b"monkeyshell_broadcast_test\n");

        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
        let mut seen_first = false;
        let mut seen_second = false;
        let mut buf = [0u8; 4096];
        while std::time::Instant::now() < deadline && !(seen_first && seen_second) {
            if let Some(pane) = app.panes.get_mut(&first_id)
                && let Ok(n) = pane.pty.read(&mut buf)
                && String::from_utf8_lossy(&buf[..n]).contains("monkeyshell_broadcast_test")
            {
                seen_first = true;
            }
            if let Some(pane) = app.panes.get_mut(&second_id)
                && let Ok(n) = pane.pty.read(&mut buf)
                && String::from_utf8_lossy(&buf[..n]).contains("monkeyshell_broadcast_test")
            {
                seen_second = true;
            }
        }
        assert!(seen_first, "el primer pane nunca vio el input broadcast");
        assert!(seen_second, "el segundo pane nunca vio el input broadcast");
    }

    fn feed_enough_lines_to_scroll_back(app: &mut App) {
        let pane_id = app.tabs[0].focused;
        let pane = app.panes.get_mut(&pane_id).unwrap();
        for i in 0..200 {
            pane.vt.feed(format!("line {i}\r\n").as_bytes());
        }
    }

    #[test]
    fn tick_selection_autoscroll_scrolls_up_and_extends_the_selection_while_dragging_above_the_pane() {
        let mut app = test_app();
        feed_enough_lines_to_scroll_back(&mut app);
        let pane_id = app.tabs[0].focused;
        let content_rect = app.focused_pane_content_rect(WINDOW_W, WINDOW_H).unwrap();

        {
            let pane = app.panes.get_mut(&pane_id).unwrap();
            pane.vt.start_selection(SelectionKind::Simple, 0, 0, CellEdge::Left);
            pane.mouse_button_down = true;
        }
        app.mouse_pos = (content_rect.x as f64 + 10.0, content_rect.y as f64 - 50.0);

        let mut scrolled = false;
        for _ in 0..10 {
            if app.tick_selection_autoscroll_with_size(WINDOW_W, WINDOW_H) {
                scrolled = true;
            }
        }

        assert!(scrolled);
        assert!(app.panes[&pane_id].vt.is_scrolled_back());
    }

    #[test]
    fn tick_selection_autoscroll_does_nothing_while_the_mouse_stays_inside_the_pane() {
        let mut app = test_app();
        feed_enough_lines_to_scroll_back(&mut app);
        let pane_id = app.tabs[0].focused;
        let content_rect = app.focused_pane_content_rect(WINDOW_W, WINDOW_H).unwrap();

        {
            let pane = app.panes.get_mut(&pane_id).unwrap();
            pane.vt.start_selection(SelectionKind::Simple, 0, 0, CellEdge::Left);
            pane.mouse_button_down = true;
        }
        app.mouse_pos = (content_rect.x as f64 + 10.0, content_rect.y as f64 + 10.0);

        for _ in 0..10 {
            assert!(!app.tick_selection_autoscroll_with_size(WINDOW_W, WINDOW_H));
        }
        assert!(!app.panes[&pane_id].vt.is_scrolled_back());
    }

    #[test]
    fn tick_selection_autoscroll_does_nothing_without_an_active_drag() {
        let mut app = test_app();
        feed_enough_lines_to_scroll_back(&mut app);
        let pane_id = app.tabs[0].focused;
        let content_rect = app.focused_pane_content_rect(WINDOW_W, WINDOW_H).unwrap();
        app.mouse_pos = (content_rect.x as f64 + 10.0, content_rect.y as f64 - 50.0);

        for _ in 0..10 {
            assert!(!app.tick_selection_autoscroll_with_size(WINDOW_W, WINDOW_H));
        }
        assert!(!app.panes[&pane_id].vt.is_scrolled_back());
    }

    #[test]
    fn tick_selection_autoscroll_does_not_scroll_down_past_the_live_tail() {
        let mut app = test_app();
        feed_enough_lines_to_scroll_back(&mut app);
        let pane_id = app.tabs[0].focused;
        let content_rect = app.focused_pane_content_rect(WINDOW_W, WINDOW_H).unwrap();

        {
            let pane = app.panes.get_mut(&pane_id).unwrap();
            pane.vt.start_selection(SelectionKind::Simple, 0, 0, CellEdge::Left);
            pane.mouse_button_down = true;
        }
        app.mouse_pos = (content_rect.x as f64 + 10.0, (content_rect.y + content_rect.height) as f64 + 50.0);

        for _ in 0..10 {
            assert!(!app.tick_selection_autoscroll_with_size(WINDOW_W, WINDOW_H));
        }
        assert!(!app.panes[&pane_id].vt.is_scrolled_back());
    }
}

#[cfg(test)]
mod agent_worktree_app_tests {
    use super::*;
    use std::path::Path;
    use std::time::Duration;

    fn test_app() -> App {
        App::new(Config::default(), std::env::temp_dir().join("monkeyshell-agent-worktree-test-config.toml"))
    }

    struct TempRepo {
        dir: PathBuf,
    }

    impl TempRepo {
        fn new(tag: &str) -> TempRepo {
            let nanos =
                std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
            let dir = std::env::temp_dir().join(format!("monkeyshell-app-agent-worktree-{tag}-{nanos}"));
            std::fs::create_dir_all(&dir).unwrap();
            let run = |args: &[&str]| {
                let status = std::process::Command::new("git").arg("-C").arg(&dir).args(args).status().unwrap();
                assert!(status.success(), "git {args:?} failed");
            };
            run(&["init", "-q"]);
            run(&["config", "user.email", "test@monkeyshell.invalid"]);
            run(&["config", "user.name", "monkeyshell-test"]);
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
        App::new(Config::default(), std::env::temp_dir().join("monkeyshell-control-test-config.toml"))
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
        let app = App::new(config, std::env::temp_dir().join("monkeyshell-control-test-config-no-socket.toml"));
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
        let response = app.control_send_input(pane_id.raw(), b"echo monkeyshell_control_socket_test\n");
        assert_eq!(response["ok"], true);

        let pane = app.panes.get_mut(&pane_id).unwrap();
        let mut buf = [0u8; 4096];
        let mut seen = false;
        for _ in 0..200 {
            if let Ok(n) = pane.pty.read(&mut buf)
                && String::from_utf8_lossy(&buf[..n]).contains("monkeyshell_control_socket_test")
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
        let mut app = App::new(config, std::env::temp_dir().join("monkeyshell-control-test-config-no-flash.toml"));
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
        for _ in 0..400 {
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
        let mut app = App::new(config, std::env::temp_dir().join("monkeyshell-control-test-config-no-bell.toml"));
        let pane_id = app.tabs[0].focused;
        app.control_send_input(pane_id.raw(), b"printf '\\a'\n");

        for _ in 0..200 {
            app.pump_pty();
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(app.panes.get(&pane_id).unwrap().bell_flash_started.is_none());
    }

    #[test]
    fn a_real_decset_2026_holds_the_pane_and_auto_releases_past_the_timeout() {
        let mut app = test_app();
        let pane_id = app.tabs[0].focused;
        app.control_send_input(pane_id.raw(), b"printf '\\033[?2026hstill mid-frame'\n");

        let mut saw_held = false;
        for _ in 0..400 {
            app.pump_pty();
            if app.panes.get_mut(&pane_id).unwrap().vt.sync_update_held() {
                saw_held = true;
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(saw_held, "expected DECSET 2026 to engage the synchronized-update hold");

        let mut saw_catch_up_redraw = false;
        for _ in 0..200 {
            if app.pump_pty() {
                saw_catch_up_redraw = true;
            }
            if !app.panes.get_mut(&pane_id).unwrap().vt.sync_update_held() {
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(!app.panes.get_mut(&pane_id).unwrap().vt.sync_update_held());
        assert!(saw_catch_up_redraw, "expected a dirty redraw once the safety timeout released the hold");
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
            config.keybindings.set(KeyAction::NewTab, monkeyshell_config::KeyCombo::new(true, false, "n"));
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
            Some(monkeyshell_config::KeyCombo::new(true, false, "e"))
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
    fn egui_key_combo_accepts_page_up_down_home_end_so_tab_shortcuts_can_be_rebound() {
        let ctrl = egui::Modifiers { ctrl: true, ..egui::Modifiers::NONE };
        assert_eq!(
            key_combo_from_egui_key(egui::Key::PageDown, ctrl),
            Some(KeyCombo::new(true, false, "pagedown"))
        );
        assert_eq!(
            key_combo_from_egui_key(egui::Key::PageUp, ctrl),
            Some(KeyCombo::new(true, false, "pageup"))
        );
        assert!(key_combo_from_egui_key(egui::Key::Home, ctrl).is_some());
        assert!(key_combo_from_egui_key(egui::Key::End, ctrl).is_some());
    }

    #[test]
    fn egui_key_combo_accepts_space_so_the_palette_shortcut_is_rebindable() {
        assert_eq!(
            key_combo_from_egui_key(egui::Key::Space, egui::Modifiers { ctrl: true, shift: true, ..egui::Modifiers::NONE }),
            Some(KeyCombo::new(true, true, "space"))
        );
    }

    #[test]
    fn ctrl_shift_space_resolves_to_open_palette_by_default() {
        let defaults = Config::default();
        let combo = key_combo_from_event(CTRL_SHIFT, &Key::Named(NamedKey::Space)).unwrap();
        assert_eq!(defaults.keybindings.action_for(&combo), Some(KeyAction::OpenPalette));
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
        std::env::temp_dir().join(format!("monkeyshell-test-search-{tag}-{nanos}/monkeyshell.toml"))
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
    fn open_tab_rename_seeds_the_text_field_with_the_tabs_current_name() {
        let mut app = App::new(Config::default(), unique_config_path("rename-open"));

        app.open_tab_rename(0);

        assert!(app.tab_rename_open);
        assert_eq!(app.tab_rename_index, Some(0));
        assert_eq!(app.tab_rename_text, app.tabs[0].name);
        assert!(app.tab_rename_request_focus);
    }

    #[test]
    fn close_tab_rename_clears_the_overlay_without_changing_the_tabs_name() {
        let mut app = App::new(Config::default(), unique_config_path("rename-close"));
        let original_name = app.tabs[0].name.clone();
        app.open_tab_rename(0);
        app.tab_rename_text = "scratch".to_string();

        app.close_tab_rename();

        assert!(!app.tab_rename_open);
        assert_eq!(app.tabs[0].name, original_name);
    }

    #[test]
    fn commit_tab_rename_applies_the_trimmed_text_and_closes_the_overlay() {
        let mut app = App::new(Config::default(), unique_config_path("rename-commit"));
        app.open_tab_rename(0);
        app.tab_rename_text = "  deploys  ".to_string();

        app.commit_tab_rename();

        assert!(!app.tab_rename_open);
        assert_eq!(app.tabs[0].name, "deploys");
    }

    #[test]
    fn commit_tab_rename_with_blank_text_keeps_the_original_name() {
        let mut app = App::new(Config::default(), unique_config_path("rename-blank"));
        let original_name = app.tabs[0].name.clone();
        app.open_tab_rename(0);
        app.tab_rename_text = "   ".to_string();

        app.commit_tab_rename();

        assert_eq!(app.tabs[0].name, original_name);
    }

    #[test]
    fn a_renamed_tab_keeps_its_name_even_when_the_shell_sets_a_title() {
        let mut app = App::new(Config::default(), unique_config_path("tab-label-custom"));
        let pane_id = app.tabs[0].focused;
        app.panes.get_mut(&pane_id).unwrap().vt.feed(b"\x1b]0;zsh: ~/proyecto\x07");
        assert_eq!(tab_bar::tab_label(&app.tabs[0], &app.panes), "zsh: ~/proyecto");

        app.open_tab_rename(0);
        app.tab_rename_text = "deploys".to_string();
        app.commit_tab_rename();

        assert_eq!(tab_bar::tab_label(&app.tabs[0], &app.panes), "deploys");
    }

    #[test]
    fn a_tab_that_was_never_renamed_keeps_following_the_shell_title() {
        let mut app = App::new(Config::default(), unique_config_path("tab-label-auto"));
        let pane_id = app.tabs[0].focused;
        app.panes.get_mut(&pane_id).unwrap().vt.feed(b"\x1b]0;vim notas.md\x07");

        assert_eq!(tab_bar::tab_label(&app.tabs[0], &app.panes), "vim notas.md");
        assert!(!app.tabs[0].custom_name);
    }

    #[test]
    fn pinching_out_grows_only_the_pane_under_the_fingers_one_point_per_step() {
        let mut app = App::new(Config::default(), unique_config_path("pinch"));
        let pane_id = app.tabs[0].focused;
        let start = app.panes.get(&pane_id).unwrap().font_size;

        assert!(!app.apply_pinch(10.0, (100.0, 100.0)), "below one step does nothing yet");
        assert!(app.apply_pinch(2.0 * touch::PINCH_PX_PER_ZOOM_STEP, (100.0, 100.0)));

        assert_eq!(app.panes.get(&pane_id).unwrap().font_size, start + 2.0);
        assert_eq!(app.config.font_size, start, "the global default must not move");
    }

    fn fake_claude(tag: &str, body: &str) -> String {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("monkeyshell_fake_claude_{tag}_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("claude.sh");
        std::fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        path.to_string_lossy().into_owned()
    }

    fn wait_for_claude(app: &mut App) {
        let deadline = Instant::now() + Duration::from_secs(8);
        while app.claude_run.is_some() && Instant::now() < deadline {
            app.poll_claude();
            std::thread::sleep(Duration::from_millis(20));
        }
        app.poll_claude();
    }

    #[test]
    fn claude_context_prefers_the_selection_then_the_last_finished_block_then_the_screen() {
        let mut app = App::new(Config::default(), unique_config_path("claude-ctx"));
        let pane_id = app.tabs[0].focused;
        let pane = app.panes.get_mut(&pane_id).unwrap();
        pane.vt.feed(b"\x1b]133;A\x07$ \x1b]133;B\x07ls /nope\r\n\x1b]133;C\x07ls: cannot access\r\n\x1b]133;D;2\x07");

        let (text, exit_code) = app::claude_context_for(app.panes.get(&pane_id).unwrap()).unwrap();
        assert!(text.contains("ls /nope") && text.contains("cannot access"), "{text}");
        assert_eq!(exit_code, Some(2));

        app.panes.get_mut(&pane_id).unwrap().vt.select_all();
        let (selected, selected_exit) = app::claude_context_for(app.panes.get(&pane_id).unwrap()).unwrap();
        assert_eq!(selected_exit, None, "a manual selection has no known exit status");
        assert!(!selected.is_empty());
    }

    #[test]
    fn asking_claude_streams_the_reply_into_the_panel_and_sends_the_block() {
        let mut app = App::new(Config::default(), unique_config_path("claude-ask"));
        app.config.claude.model = Some("haiku".to_string());
        app.claude_binary = fake_claude(
            "ask",
            "count=$(echo \"$2\" | grep -c 'ls /nope')\n\
while [ $# -gt 2 ]; do shift; done\n\
echo \"{\\\"type\\\":\\\"stream_event\\\",\\\"event\\\":{\\\"type\\\":\\\"content_block_delta\\\",\\\"delta\\\":{\\\"type\\\":\\\"text_delta\\\",\\\"text\\\":\\\"REPLY: count=$count tail=$1 $2\\\"}}}\"\n\
echo '{\"type\":\"result\",\"is_error\":false,\"result\":\"x\",\"duration_ms\":1500,\"total_cost_usd\":0.031,\"usage\":{\"input_tokens\":100,\"output_tokens\":20},\"modelUsage\":{\"claude-test\":{\"costUSD\":0.031,\"contextWindow\":1000}}}'",
        );
        let pane_id = app.tabs[0].focused;
        app.panes.get_mut(&pane_id).unwrap().vt.feed(
            b"\x1b]133;A\x07$ \x1b]133;B\x07ls /nope\r\n\x1b]133;C\x07ls: cannot access\r\n\x1b]133;D;2\x07",
        );

        app.ask_claude();
        assert!(app.claude_open);
        wait_for_claude(&mut app);

        assert_eq!(app.claude_status, Some(app::ClaudeStatus::Done));
        assert_eq!(app.claude_text, "REPLY: count=1 tail=--model haiku");
        let usage = app.claude_usage.clone().expect("usage from the result event");
        assert_eq!(usage.model.as_deref(), Some("claude-test"));
        assert_eq!(usage.output_tokens, Some(20));
        let header = app::claude_header(app.claude_status.as_ref(), None, None, Some(&usage), true);
        assert_eq!(header, "done \u{b7} claude-test \u{b7} 1.5s \u{b7} 100 in / 20 out \u{b7} $0.03 \u{b7} 10% ctx");
    }

    #[test]
    fn the_claude_header_omits_unknown_data_and_honors_show_usage() {
        use app::ClaudeStatus::*;
        let running = app::claude_header(Some(&Running), None, Some(3200), None, true);
        assert_eq!(running, "thinking\u{2026} 3.2s");
        let with_model = app::claude_header(Some(&Running), Some("opus"), Some(12_000), None, true);
        assert_eq!(with_model, "thinking\u{2026} 12s \u{b7} opus");
        let hidden = app::claude_header(Some(&Done), Some("opus"), Some(900), None, false);
        assert_eq!(hidden, "done");
        let partial = monkeyshell_panel::ClaudeUsage { output_tokens: Some(5), ..Default::default() };
        let text = app::claude_header(Some(&Done), None, None, Some(&partial), true);
        assert_eq!(text, "done \u{b7} 5 out");
        assert_eq!(app::claude_header(None, None, None, None, true), "");
    }

    #[test]
    fn asking_claude_without_the_binary_shows_a_readable_failure() {
        let mut app = App::new(Config::default(), unique_config_path("claude-missing"));
        app.claude_binary = "/nonexistent/claude-binary".to_string();
        let pane_id = app.tabs[0].focused;
        app.panes.get_mut(&pane_id).unwrap().vt.feed(b"something to ask about");

        app.ask_claude();
        wait_for_claude(&mut app);

        match &app.claude_status {
            Some(app::ClaudeStatus::Failed(message)) => assert!(message.contains("could not start"), "{message}"),
            other => panic!("expected a failure, got {other:?}"),
        }
    }

    #[test]
    fn closing_the_claude_panel_cancels_a_running_request_and_clears_it() {
        let mut app = App::new(Config::default(), unique_config_path("claude-close"));
        app.claude_binary = fake_claude("close", "sleep 30");
        let pane_id = app.tabs[0].focused;
        app.panes.get_mut(&pane_id).unwrap().vt.feed(b"x");

        app.ask_claude();
        assert!(app.claude_run.is_some());
        app.close_claude_panel();

        assert!(!app.claude_open);
        assert!(app.claude_run.is_none());
        assert_eq!(app.claude_status, None);
    }

    #[test]
    fn link_at_finds_a_plain_url_under_the_cursor_and_ignores_other_text() {
        let mut app = App::new(Config::default(), unique_config_path("link-at"));
        let pane_id = app.tabs[0].focused;
        app.panes.get_mut(&pane_id).unwrap().vt.feed(b"see https://example.com/x here");
        let (width, height) = (800.0, 600.0);
        let (origin_x, origin_y) = app.pane_content_origin(pane_id, width, height).unwrap();
        let cell = app.panes.get(&pane_id).unwrap().cell_size;

        let on_url_x = origin_x + (cell.0 as f64) * 8.5;
        let on_text_x = origin_x + (cell.0 as f64) * 1.5;
        let y = origin_y + (cell.1 as f64) * 0.5;

        assert_eq!(app.link_at_with_size(on_url_x, y, width, height).as_deref(), Some("https://example.com/x"));
        assert_eq!(app.link_at_with_size(on_text_x, y, width, height), None);
    }

    #[test]
    fn link_at_respects_the_clickable_urls_setting() {
        let mut config = Config::default();
        config.features.clickable_urls = false;
        let mut app = App::new(config, unique_config_path("link-off"));
        let pane_id = app.tabs[0].focused;
        app.panes.get_mut(&pane_id).unwrap().vt.feed(b"https://example.com");
        let (origin_x, origin_y) = app.pane_content_origin(pane_id, 800.0, 600.0).unwrap();

        assert_eq!(app.link_at_with_size(origin_x + 2.0, origin_y + 2.0, 800.0, 600.0), None);
    }

    #[test]
    fn keyboard_zoom_changes_only_the_focused_pane_and_reset_restores_the_default() {
        let mut app = App::new(Config::default(), unique_config_path("kbd-zoom"));
        let first = app.tabs[0].focused;
        app.split_focused(layout::Orientation::Vertical);
        let second = app.tabs[0].focused;
        let default = app.config.font_size;

        assert!(app.zoom_focused_pane_by(2.0));
        assert_eq!(app.panes.get(&second).unwrap().font_size, default + 2.0);
        assert_eq!(app.panes.get(&first).unwrap().font_size, default);

        assert!(app.zoom_focused_pane_by(-1.0));
        assert_eq!(app.panes.get(&second).unwrap().font_size, default + 1.0);

        assert!(app.reset_focused_pane_zoom());
        assert_eq!(app.panes.get(&second).unwrap().font_size, default);
        assert!(!app.reset_focused_pane_zoom(), "resetting an unzoomed pane changes nothing");
    }

    fn start_a_foreground_job(app: &mut App, tab_index: usize) {
        let pane_id = app.tabs[tab_index].focused;
        app.panes.get_mut(&pane_id).unwrap().queue_write(b"sleep 30\n");
        let deadline = Instant::now() + Duration::from_secs(8);
        let mut buf = [0u8; 4096];
        while Instant::now() < deadline {
            let pane = app.panes.get_mut(&pane_id).unwrap();
            let _ = pane.pty.read(&mut buf);
            if pane.pty.has_foreground_job() {
                return;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        panic!("the foreground job never started");
    }

    #[test]
    fn closing_a_tab_with_a_running_command_asks_first_and_cancel_keeps_it() {
        let mut app = App::new(Config::default(), unique_config_path("close-confirm-cancel"));
        app.new_tab();
        start_a_foreground_job(&mut app, 1);

        app.request_close_tab(1);

        assert_eq!(app.pending_close, Some(app::CloseRequest::Tab(1)));
        assert_eq!(app.tabs.len(), 2, "nothing closes until confirmed");

        app.cancel_pending_close();
        assert_eq!(app.pending_close, None);
        assert_eq!(app.tabs.len(), 2);
    }

    #[test]
    fn confirming_the_close_of_a_busy_tab_closes_it() {
        let mut app = App::new(Config::default(), unique_config_path("close-confirm-yes"));
        app.new_tab();
        start_a_foreground_job(&mut app, 1);

        app.request_close_tab(1);
        app.confirm_pending_close();

        assert_eq!(app.tabs.len(), 1);
        assert_eq!(app.pending_close, None);
    }

    #[test]
    fn quitting_with_a_running_command_asks_and_confirming_requests_the_exit() {
        let mut app = App::new(Config::default(), unique_config_path("quit-confirm"));
        start_a_foreground_job(&mut app, 0);

        app.request_quit();
        assert_eq!(app.pending_close, Some(app::CloseRequest::Window));
        assert!(!app.quit_requested);

        app.confirm_pending_close();
        assert!(app.quit_requested);
    }

    #[test]
    fn quitting_an_idle_window_exits_without_asking() {
        let mut app = App::new(Config::default(), unique_config_path("quit-idle"));
        std::thread::sleep(Duration::from_millis(600));

        app.request_quit();

        assert_eq!(app.pending_close, None);
        assert!(app.quit_requested);
    }

    #[test]
    fn close_other_tabs_keeps_only_the_chosen_tab() {
        let mut app = App::new(Config::default(), unique_config_path("close-others"));
        app.new_tab();
        app.new_tab();
        app.tabs[0].name = "a".to_string();
        app.tabs[1].name = "b".to_string();
        app.tabs[2].name = "c".to_string();
        std::thread::sleep(Duration::from_millis(600));

        app.request_close_other_tabs(1);

        assert_eq!(app.tabs.len(), 1);
        assert_eq!(app.tabs[0].name, "b");
        assert_eq!(app.active_tab, 0);
        assert_eq!(app.panes.len(), 1, "the closed tabs' panes are gone too");
    }

    #[test]
    fn close_other_tabs_asks_when_another_tab_is_busy() {
        let mut app = App::new(Config::default(), unique_config_path("close-others-busy"));
        app.new_tab();
        start_a_foreground_job(&mut app, 1);

        app.request_close_other_tabs(0);

        assert_eq!(app.pending_close, Some(app::CloseRequest::OtherTabs(0)));
        assert_eq!(app.tabs.len(), 2);
        app.confirm_pending_close();
        assert_eq!(app.tabs.len(), 1);
    }

    #[test]
    fn closing_an_idle_tab_does_not_ask() {
        let mut app = App::new(Config::default(), unique_config_path("close-idle"));
        app.new_tab();
        std::thread::sleep(Duration::from_millis(600));

        app.request_close_tab(1);

        assert_eq!(app.pending_close, None);
        assert_eq!(app.tabs.len(), 1);
    }

    #[test]
    fn duplicate_tab_opens_one_more_tab_and_focuses_it() {
        let mut app = App::new(Config::default(), unique_config_path("tab-dup"));
        assert_eq!(app.tabs.len(), 1);

        app.duplicate_tab(0);

        assert_eq!(app.tabs.len(), 2);
        assert_eq!(app.active_tab, 1);
        assert_eq!(app.panes.len(), 2);
    }

    #[test]
    fn select_all_and_clear_scrollback_act_on_the_focused_pane() {
        let mut app = App::new(Config::default(), unique_config_path("sel-clear"));
        let pane_id = app.tabs[0].focused;
        app.panes.get_mut(&pane_id).unwrap().vt.feed(b"hola mundo");

        app.select_all_in_focused();
        assert!(app.panes.get(&pane_id).unwrap().vt.has_selection());
        assert!(app.selection_dirty);

        app.clear_focused_scrollback();
        assert!(app.scroll_dirty);
    }

    #[test]
    fn pinching_in_shrinks_the_pane() {
        let mut app = App::new(Config::default(), unique_config_path("pinch-in"));
        let pane_id = app.tabs[0].focused;
        let start = app.panes.get(&pane_id).unwrap().font_size;

        app.apply_pinch(-touch::PINCH_PX_PER_ZOOM_STEP, (100.0, 100.0));

        assert_eq!(app.panes.get(&pane_id).unwrap().font_size, start - 1.0);
    }

    #[test]
    fn switch_to_tab_number_is_one_based_and_ignores_out_of_range() {
        let mut app = App::new(Config::default(), unique_config_path("tab-number"));
        app.new_tab();
        app.new_tab();
        app.active_tab = 0;

        app.switch_to_tab_number(3);
        assert_eq!(app.active_tab, 2);
        app.switch_to_tab_number(9);
        assert_eq!(app.active_tab, 2);
        app.switch_to_tab_number(0);
        assert_eq!(app.active_tab, 2);
        app.switch_to_tab_number(1);
        assert_eq!(app.active_tab, 0);
    }

    #[test]
    fn move_active_tab_swaps_with_its_neighbour_and_follows_it() {
        let mut app = App::new(Config::default(), unique_config_path("tab-move"));
        app.new_tab();
        app.new_tab();
        app.tabs[0].name = "a".to_string();
        app.tabs[1].name = "b".to_string();
        app.tabs[2].name = "c".to_string();
        app.active_tab = 0;

        app.move_active_tab(1);
        assert_eq!(app.active_tab, 1);
        assert_eq!(app.tabs.iter().map(|t| t.name.as_str()).collect::<Vec<_>>(), vec!["b", "a", "c"]);

        app.move_active_tab(-1);
        app.move_active_tab(-1);
        assert_eq!(app.active_tab, 0, "moving past the left edge is a no-op");
        assert_eq!(app.tabs.iter().map(|t| t.name.as_str()).collect::<Vec<_>>(), vec!["a", "b", "c"]);
    }

    #[test]
    fn rename_active_tab_opens_the_overlay_for_the_current_tab() {
        let mut app = App::new(Config::default(), unique_config_path("tab-rename-active"));
        app.new_tab();
        app.active_tab = 1;

        app.rename_active_tab();

        assert!(app.tab_rename_open);
        assert_eq!(app.tab_rename_index, Some(1));
    }

    #[test]
    fn middle_clicking_a_tab_closes_exactly_that_tab() {
        let mut app = App::new(Config::default(), unique_config_path("tab-middle-close"));
        app.new_tab();
        app.tabs[0].name = "first".to_string();
        app.tabs[1].name = "second".to_string();
        let bar = build_tab_bar(&app.tabs, &app.panes, 800.0, app.chrome_cell_size.0, app.chrome_cell_size.1);
        let first_tab_x = (bar.new_tab_button_width + 1.0) as f64;

        app.close_tab_at_with_width(first_tab_x, 1.0, 800.0);

        assert_eq!(app.tabs.len(), 1);
        assert_eq!(app.tabs[0].name, "second");
    }

    #[test]
    fn middle_clicking_empty_space_closes_nothing() {
        let mut app = App::new(Config::default(), unique_config_path("tab-middle-none"));
        app.close_tab_at_with_width(1.0, 1.0, 800.0);
        assert_eq!(app.tabs.len(), 1);
    }

    #[test]
    fn switch_tab_relative_wraps_around_in_both_directions() {
        let mut app = App::new(Config::default(), unique_config_path("tab-nav"));
        app.new_tab();
        app.new_tab();
        app.active_tab = 0;

        app.switch_tab_relative(-1);
        assert_eq!(app.active_tab, 2);
        app.switch_tab_relative(1);
        assert_eq!(app.active_tab, 0);
        app.switch_tab_relative(1);
        assert_eq!(app.active_tab, 1);
    }

    #[test]
    fn switch_tab_relative_does_nothing_with_a_single_tab() {
        let mut app = App::new(Config::default(), unique_config_path("tab-nav-single"));
        app.switch_tab_relative(1);
        assert_eq!(app.active_tab, 0);
    }

    #[test]
    fn right_clicking_a_tab_opens_a_tab_menu_targeting_that_tab() {
        let mut app = App::new(Config::default(), unique_config_path("tab-menu"));
        app.new_tab();
        let bar = build_tab_bar(&app.tabs, &app.panes, 800.0, app.chrome_cell_size.0, app.chrome_cell_size.1);
        let first_tab_x = (bar.new_tab_button_width + 1.0) as f64;

        let opened = app.open_tab_context_menu_at_with_size(first_tab_x, 1.0, 800.0, 600.0);

        assert!(opened);
        let menu = app.context_menu.as_ref().expect("a tab menu should be open");
        assert_eq!(menu.target_tab, Some(0));
        assert!(menu.actions.contains(&MenuAction::RenameTab));
    }

    #[test]
    fn right_clicking_the_new_tab_button_area_opens_no_tab_menu() {
        let mut app = App::new(Config::default(), unique_config_path("tab-menu-empty"));

        let opened = app.open_tab_context_menu_at_with_size(1.0, 1.0, 800.0, 600.0);

        assert!(!opened);
        assert!(app.context_menu.is_none());
    }

    #[test]
    fn double_clicking_a_tab_opens_rename_instead_of_just_switching_focus() {
        let mut app = App::new(Config::default(), unique_config_path("rename-doubleclick"));
        app.new_tab();
        assert_eq!(app.tabs.len(), 2);
        app.active_tab = 1;

        let bar = build_tab_bar(&app.tabs, &app.panes, 800.0, app.chrome_cell_size.0, app.chrome_cell_size.1);
        let first_tab_x = (bar.new_tab_button_width + 1.0) as f64;

        app.handle_tab_bar_click_with_width(first_tab_x, 1.0, 800.0);
        assert_eq!(app.active_tab, 0, "first click should switch focus to tab 0");
        assert!(!app.tab_rename_open);

        app.handle_tab_bar_click_with_width(first_tab_x, 1.0, 800.0);
        assert!(app.tab_rename_open, "second click within the window should open rename");
        assert_eq!(app.tab_rename_index, Some(0));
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

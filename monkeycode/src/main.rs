mod layout;
mod session;

use std::collections::HashMap;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use winit::application::ApplicationHandler;
use winit::event::{ElementState, MouseButton, MouseScrollDelta, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::keyboard::{Key, ModifiersState, NamedKey};
use winit::platform::modifier_supplement::KeyEventExtModifierSupplement;
use winit::platform::wayland::WindowAttributesExtWayland;
use winit::window::{Icon, Window, WindowId};

use monkeycode_config::Config;
use monkeycode_renderer::{PanelView, Renderer, TabBarView, distribute_tab_widths};
use monkeycode_vt::{Cell, CellEdge, Scroll, SelectionKind};

use layout::{PaneId, PixelRect, compute_rects};
use session::{Pane, Tab};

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

fn bell_flash_active(started: Instant, now: Instant) -> bool {
    now.saturating_duration_since(started) < BELL_FLASH_DURATION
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

fn context_menu_actions(has_selection: bool) -> Vec<MenuAction> {
    let mut actions = Vec::with_capacity(9);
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PreferenceRow {
    FontSize,
    BackgroundOpacity,
    Foreground,
    Background,
    SelectionBackground,
}

const PREFERENCE_ROWS: [PreferenceRow; 5] = [
    PreferenceRow::FontSize,
    PreferenceRow::BackgroundOpacity,
    PreferenceRow::Foreground,
    PreferenceRow::Background,
    PreferenceRow::SelectionBackground,
];

const PREFERENCE_COLOR_SWATCHES: [monkeycode_vt::Rgb; 8] = [
    monkeycode_vt::Rgb {
        r: 0xff,
        g: 0xff,
        b: 0xff,
    },
    monkeycode_vt::Rgb {
        r: 0x28,
        g: 0x2c,
        b: 0x34,
    },
    monkeycode_vt::Rgb {
        r: 0xcc,
        g: 0x66,
        b: 0x66,
    },
    monkeycode_vt::Rgb {
        r: 0xb5,
        g: 0xbd,
        b: 0x68,
    },
    monkeycode_vt::Rgb {
        r: 0xf0,
        g: 0xc6,
        b: 0x74,
    },
    monkeycode_vt::Rgb {
        r: 0x81,
        g: 0xa2,
        b: 0xbe,
    },
    monkeycode_vt::Rgb {
        r: 0xb2,
        g: 0x94,
        b: 0xbb,
    },
    monkeycode_vt::Rgb {
        r: 0x8a,
        g: 0xbe,
        b: 0xb7,
    },
];

const FONT_SIZE_STEP: f32 = 1.0;
const OPACITY_STEP: f32 = 0.1;

fn cycle_font_size(current: f32, direction: i32) -> f32 {
    monkeycode_config::clamp_font_size(current + direction as f32 * FONT_SIZE_STEP)
}

fn cycle_opacity(current: f32, direction: i32) -> f32 {
    monkeycode_config::clamp_opacity(current + direction as f32 * OPACITY_STEP)
}

fn cycle_palette_color(current: monkeycode_vt::Rgb, direction: i32) -> monkeycode_vt::Rgb {
    let len = PREFERENCE_COLOR_SWATCHES.len() as i32;
    let index = PREFERENCE_COLOR_SWATCHES
        .iter()
        .position(|c| *c == current)
        .map(|i| i as i32)
        .unwrap_or(0);
    let next = (index + direction).rem_euclid(len);
    PREFERENCE_COLOR_SWATCHES[next as usize]
}

fn cycle_selection_color(
    current: Option<monkeycode_vt::Rgb>,
    direction: i32,
) -> Option<monkeycode_vt::Rgb> {
    let len = PREFERENCE_COLOR_SWATCHES.len() as i32 + 1;
    let index = match current {
        None => 0,
        Some(rgb) => PREFERENCE_COLOR_SWATCHES
            .iter()
            .position(|c| *c == rgb)
            .map(|i| i as i32 + 1)
            .unwrap_or(0),
    };
    let next = (index + direction).rem_euclid(len);
    if next == 0 {
        None
    } else {
        Some(PREFERENCE_COLOR_SWATCHES[(next - 1) as usize])
    }
}

fn preferences_navigate(highlighted: usize, direction: i32) -> usize {
    let len = PREFERENCE_ROWS.len() as i32;
    ((highlighted as i32 + direction).rem_euclid(len)) as usize
}

fn format_hex(rgb: monkeycode_vt::Rgb) -> String {
    format!("#{:02x}{:02x}{:02x}", rgb.r, rgb.g, rgb.b)
}

fn preferences_row_label(config: &Config, row: PreferenceRow) -> String {
    match row {
        PreferenceRow::FontSize => format!("Font size: {:.0}", config.font_size),
        PreferenceRow::BackgroundOpacity => format!(
            "Background opacity: {:.0}%",
            config.colors.background_opacity * 100.0
        ),
        PreferenceRow::Foreground => format!("Foreground: {}", format_hex(config.colors.foreground)),
        PreferenceRow::Background => format!("Background: {}", format_hex(config.colors.background)),
        PreferenceRow::SelectionBackground => match config.colors.selection_background {
            Some(rgb) => format!("Selection: {}", format_hex(rgb)),
            None => "Selection: default (invert)".to_string(),
        },
    }
}

fn preferences_rows(config: &Config) -> Vec<String> {
    PREFERENCE_ROWS
        .iter()
        .map(|row| preferences_row_label(config, *row))
        .collect()
}

fn preferences_width(cell_width: f32, rows: &[String]) -> f32 {
    let max_chars = rows.iter().map(|row| row.chars().count()).max().unwrap_or(0);
    max_chars as f32 * cell_width + cell_width
}

struct PreferencesOverlay {
    x: f32,
    y: f32,
    item_width: f32,
    item_height: f32,
    highlighted: usize,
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
    PixelRect,
    Vec<Cell>,
    u16,
    u16,
    Option<(u16, u16, monkeycode_vt::CursorShape)>,
    monkeycode_vt::Damage,
    bool,
    bool,
);

struct App {
    config: Config,
    config_path: PathBuf,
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
    context_menu: Option<ContextMenu>,
    context_menu_dirty: bool,
    preferences_open: Option<PreferencesOverlay>,
    preferences_dirty: bool,
    clipboard: Option<arboard::Clipboard>,
    window_title: String,
}

impl App {
    fn new(config: Config, config_path: PathBuf) -> App {
        let cell_size = Renderer::measure_cell_size(&config.font_family, config.font_size);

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
            context_menu: None,
            context_menu_dirty: false,
            preferences_open: None,
            preferences_dirty: false,
            clipboard: None,
            window_title: DEFAULT_WINDOW_TITLE.to_string(),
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
            | MenuAction::Preferences => unreachable!(),
        }
    }

    fn open_preferences(&mut self) {
        self.context_menu = None;
        self.context_menu_dirty = true;

        let rows = preferences_rows(&self.config);
        let item_width = preferences_width(self.cell_size.0, &rows);
        let item_height = self.cell_size.1 * MENU_ITEM_HEIGHT_SCALE;
        let total_height = item_height * PREFERENCE_ROWS.len() as f32;

        let (window_w, window_h) = self
            .window
            .as_ref()
            .map(|window| {
                let size = window.inner_size();
                (size.width as f32, size.height as f32)
            })
            .unwrap_or((item_width, total_height));

        let x = ((window_w - item_width) / 2.0).max(0.0);
        let y = ((window_h - total_height) / 2.0).max(0.0);

        self.preferences_open = Some(PreferencesOverlay {
            x,
            y,
            item_width,
            item_height,
            highlighted: 0,
        });
        self.preferences_dirty = true;
    }

    fn handle_preferences_key(&mut self, event: &winit::event::KeyEvent) {
        if self.preferences_open.is_none() {
            return;
        }
        match &event.logical_key {
            Key::Named(NamedKey::Escape) => {
                self.preferences_open = None;
                self.preferences_dirty = true;
                let _ = self.config.save(&self.config_path);
            }
            Key::Named(NamedKey::ArrowUp) => {
                if let Some(overlay) = self.preferences_open.as_mut() {
                    overlay.highlighted = preferences_navigate(overlay.highlighted, -1);
                }
                self.preferences_dirty = true;
            }
            Key::Named(NamedKey::ArrowDown) => {
                if let Some(overlay) = self.preferences_open.as_mut() {
                    overlay.highlighted = preferences_navigate(overlay.highlighted, 1);
                }
                self.preferences_dirty = true;
            }
            Key::Named(NamedKey::ArrowLeft) => self.cycle_preference_row(-1),
            Key::Named(NamedKey::ArrowRight) | Key::Named(NamedKey::Enter) => {
                self.cycle_preference_row(1)
            }
            _ => {}
        }
    }

    fn cycle_preference_row(&mut self, direction: i32) {
        let Some(highlighted) = self.preferences_open.as_ref().map(|overlay| overlay.highlighted)
        else {
            return;
        };
        match PREFERENCE_ROWS[highlighted] {
            PreferenceRow::FontSize => {
                let new_size = cycle_font_size(self.config.font_size, direction);
                self.apply_font_size_change(new_size);
            }
            PreferenceRow::BackgroundOpacity => {
                self.config.colors.background_opacity =
                    cycle_opacity(self.config.colors.background_opacity, direction);
                self.apply_colors_change();
            }
            PreferenceRow::Foreground => {
                self.config.colors.foreground =
                    cycle_palette_color(self.config.colors.foreground, direction);
                self.apply_colors_change();
            }
            PreferenceRow::Background => {
                self.config.colors.background =
                    cycle_palette_color(self.config.colors.background, direction);
                self.apply_colors_change();
            }
            PreferenceRow::SelectionBackground => {
                self.config.colors.selection_background =
                    cycle_selection_color(self.config.colors.selection_background, direction);
                self.apply_colors_change();
            }
        }
        self.preferences_dirty = true;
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
                let (rows, cols) = size_to_grid(rect.width as u32, rect.height as u32, self.cell_size);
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
                        if pane.vt.bell_rung() {
                            pane.bell_flash_started = Some(Instant::now());
                        }
                        dirty = true;
                    }
                    Err(_) => break, // WouldBlock (no data yet) or a real I/O error either way
                }
            }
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

            let mut cells: Vec<Cell> = Vec::with_capacity(pane.rows as usize * pane.cols as usize);
            for row in 0..pane.rows {
                for col in 0..pane.cols {
                    let mut cell = pane.vt.cell(row, col);
                    let is_cursor_cell = cursor_pos == Some((row, col));
                    if cell.selected
                        && !is_cursor_cell
                        && let Some(sel_bg) = selection_background
                    {
                        cell.bg = sel_bg;
                        cell.selected = false;
                    }
                    cells.push(cell);
                }
            }
            let focused = *pane_id == focused_pane_id;
            panel_cells.push((rect, cells, pane.rows, pane.cols, cursor, damage, bell_flash, focused));
            pane.vt.reset_damage();
        }

        let panels: Vec<PanelView<'_>> = panel_cells
            .iter()
            .map(|(rect, cells, rows, cols, cursor, damage, bell_flash, focused)| PanelView {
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
                focused: *focused,
            })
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

        let preferences_labels: Vec<String> = self
            .preferences_open
            .as_ref()
            .map(|_| preferences_rows(&self.config))
            .unwrap_or_default();
        let preferences_label_refs: Vec<&str> =
            preferences_labels.iter().map(|label| label.as_str()).collect();
        let preferences_view = self.preferences_open.as_ref().map(|overlay| {
            monkeycode_renderer::PreferencesView {
                x: overlay.x,
                y: overlay.y,
                width: overlay.item_width,
                item_height: overlay.item_height,
                items: &preferences_label_refs,
                highlighted: overlay.highlighted,
            }
        });

        let needs_retry = renderer.render(&panels, Some(tab_bar_view), context_menu_view, preferences_view);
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
        match event {
            WindowEvent::CloseRequested => event_loop.exit(),
            WindowEvent::Resized(size) => self.handle_resize(size.width, size.height),
            WindowEvent::RedrawRequested => self.redraw(),
            WindowEvent::ModifiersChanged(modifiers) => {
                self.modifiers = modifiers.state();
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
                } else if let Some(pane_id) = self.tabs.get(self.active_tab).map(|tab| tab.focused)
                    && let Some(pane) = self.panes.get_mut(&pane_id)
                    && pane.mouse_button_down
                {
                    let (row, col, edge) =
                        pixel_to_cell(position.x, position.y, self.cell_size, pane.rows, pane.cols);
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
                    let Some(pane_id) = self.tabs.get(self.active_tab).map(|tab| tab.focused) else {
                        return;
                    };
                    let Some(pane) = self.panes.get_mut(&pane_id) else {
                        return;
                    };
                    match state {
                        ElementState::Pressed => {
                            let (row, col, edge) =
                                pixel_to_cell(x, y, self.cell_size, pane.rows, pane.cols);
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
                    if self.preferences_open.is_some() {
                        return;
                    }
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
                    return;
                }
                if self.preferences_open.is_some() {
                    self.handle_preferences_key(&event);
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
                if self.modifiers.control_key()
                    && self.modifiers.shift_key()
                    && let Key::Character(ref s) = event.logical_key
                {
                    if s.eq_ignore_ascii_case("c") {
                        if let Some(text) = pane.vt.selected_text().filter(|t| !t.is_empty()) {
                            copy_to_clipboard(&mut self.clipboard, &text);
                        }
                        return;
                    }
                    if s.eq_ignore_ascii_case("v") {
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
                        return;
                    }
                    if s.eq_ignore_ascii_case("w") {
                        self.close_focused_pane(event_loop);
                        return;
                    }
                    if s.eq_ignore_ascii_case("p") {
                        self.open_preferences();
                        return;
                    }
                    if s.eq_ignore_ascii_case("e") {
                        self.split_focused(layout::Orientation::Vertical);
                        return;
                    }
                    if s.eq_ignore_ascii_case("o") {
                        self.split_focused(layout::Orientation::Horizontal);
                        return;
                    }
                    if s.eq_ignore_ascii_case("x") {
                        self.toggle_zoom_focused();
                        return;
                    }
                    if s.eq_ignore_ascii_case("t") {
                        self.new_tab();
                        return;
                    }
                    if s.eq_ignore_ascii_case("g") {
                        self.toggle_broadcast();
                        return;
                    }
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
                if let Some(bytes) = key_event_to_bytes(&event) {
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
        // Pump the PTY even when no window event arrived this tick, so
        // shell output shows up continuously rather than only on input.
        let pty_dirty = self.pump_pty();
        self.reap_exited_panes();
        if self.tabs.is_empty() {
            event_loop.exit();
            return;
        }
        let resize_dirty = std::mem::take(&mut self.resize_dirty);
        let scroll_dirty = std::mem::take(&mut self.scroll_dirty);
        let selection_dirty = std::mem::take(&mut self.selection_dirty);
        let context_menu_dirty = std::mem::take(&mut self.context_menu_dirty);
        let preferences_dirty = std::mem::take(&mut self.preferences_dirty);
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

    #[test]
    fn preferences_navigate_wraps_both_directions_across_all_rows() {
        let last = PREFERENCE_ROWS.len() - 1;
        assert_eq!(preferences_navigate(0, -1), last);
        assert_eq!(preferences_navigate(last, 1), 0);
        assert_eq!(preferences_navigate(0, 1), 1);
    }

    #[test]
    fn cycle_font_size_steps_by_one_and_clamps_to_the_shared_bounds() {
        assert_eq!(cycle_font_size(13.0, 1), 14.0);
        assert_eq!(cycle_font_size(13.0, -1), 12.0);
        assert_eq!(
            cycle_font_size(monkeycode_config::MAX_FONT_SIZE, 1),
            monkeycode_config::MAX_FONT_SIZE
        );
        assert_eq!(
            cycle_font_size(monkeycode_config::MIN_FONT_SIZE, -1),
            monkeycode_config::MIN_FONT_SIZE
        );
    }

    #[test]
    fn cycle_opacity_steps_by_a_tenth_and_clamps_to_zero_one() {
        assert!((cycle_opacity(1.0, -1) - 0.9).abs() < f32::EPSILON);
        assert_eq!(cycle_opacity(1.0, 1), 1.0);
        assert_eq!(cycle_opacity(0.0, -1), 0.0);
    }

    #[test]
    fn cycle_palette_color_wraps_forward_and_backward_through_every_swatch() {
        let first = PREFERENCE_COLOR_SWATCHES[0];
        let last = PREFERENCE_COLOR_SWATCHES[PREFERENCE_COLOR_SWATCHES.len() - 1];
        assert_eq!(cycle_palette_color(first, -1), last);
        assert_eq!(cycle_palette_color(last, 1), first);
        assert_eq!(cycle_palette_color(first, 1), PREFERENCE_COLOR_SWATCHES[1]);
    }

    #[test]
    fn cycle_palette_color_starts_from_the_first_swatch_for_an_unlisted_color() {
        let unlisted = monkeycode_vt::Rgb {
            r: 1,
            g: 2,
            b: 3,
        };
        assert_eq!(cycle_palette_color(unlisted, 1), PREFERENCE_COLOR_SWATCHES[1]);
    }

    #[test]
    fn cycle_selection_color_toggles_between_default_and_every_swatch() {
        assert_eq!(cycle_selection_color(None, 1), Some(PREFERENCE_COLOR_SWATCHES[0]));
        assert_eq!(
            cycle_selection_color(Some(PREFERENCE_COLOR_SWATCHES[0]), -1),
            None
        );
        let last = PREFERENCE_COLOR_SWATCHES[PREFERENCE_COLOR_SWATCHES.len() - 1];
        assert_eq!(cycle_selection_color(None, -1), Some(last));
        assert_eq!(cycle_selection_color(Some(last), 1), None);
    }

    #[test]
    fn preferences_rows_formats_every_row_from_the_config() {
        let mut config = Config {
            font_size: 16.0,
            colors: monkeycode_config::Theme {
                background_opacity: 0.5,
                foreground: monkeycode_vt::Rgb {
                    r: 0xff,
                    g: 0xff,
                    b: 0xff,
                },
                background: monkeycode_vt::Rgb {
                    r: 0x28,
                    g: 0x2c,
                    b: 0x34,
                },
                selection_background: None,
                divider_color: monkeycode_config::Config::default().colors.divider_color,
                focus_border_color: monkeycode_config::Config::default().colors.focus_border_color,
            },
            ..Config::default()
        };

        let rows = preferences_rows(&config);
        assert_eq!(
            rows,
            vec![
                "Font size: 16".to_string(),
                "Background opacity: 50%".to_string(),
                "Foreground: #ffffff".to_string(),
                "Background: #282c34".to_string(),
                "Selection: default (invert)".to_string(),
            ]
        );

        config.colors.selection_background = Some(monkeycode_vt::Rgb {
            r: 0x44,
            g: 0x47,
            b: 0x5a,
        });
        let rows = preferences_rows(&config);
        assert_eq!(rows[4], "Selection: #44475a");
    }

    #[test]
    fn preferences_width_scales_with_the_longest_row_label() {
        let rows = vec!["short".to_string(), "a much longer row label".to_string()];
        let width = preferences_width(10.0, &rows);
        let expected_chars = "a much longer row label".chars().count() as f32;
        assert_eq!(width, expected_chars * 10.0 + 10.0);
    }

    #[test]
    fn preferences_width_never_panics_with_no_rows() {
        assert_eq!(preferences_width(10.0, &[]), 10.0);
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

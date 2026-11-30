use std::collections::BTreeMap;
use std::io;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

use monkeyshell_vt::Rgb;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum KeyAction {
    CopySelection,
    PasteClipboard,
    ClosePane,
    OpenPreferences,
    SplitVertical,
    SplitHorizontal,
    ToggleZoom,
    NewTab,
    ToggleBroadcast,
    ToggleBroadcastGroupMember,
    OpenSearch,
    NextTab,
    PrevTab,
    RenameTab,
    MoveTabLeft,
    MoveTabRight,
    ClearScrollback,
    SelectAll,
    ZoomIn,
    ZoomOut,
    ZoomReset,
    AskClaude,
    OpenPalette,
    ShowChanges,
}

impl KeyAction {
    pub const ALL: [KeyAction; 24] = [
        KeyAction::CopySelection,
        KeyAction::PasteClipboard,
        KeyAction::ClosePane,
        KeyAction::OpenPreferences,
        KeyAction::SplitVertical,
        KeyAction::SplitHorizontal,
        KeyAction::ToggleZoom,
        KeyAction::NewTab,
        KeyAction::ToggleBroadcast,
        KeyAction::ToggleBroadcastGroupMember,
        KeyAction::OpenSearch,
        KeyAction::NextTab,
        KeyAction::PrevTab,
        KeyAction::RenameTab,
        KeyAction::MoveTabLeft,
        KeyAction::MoveTabRight,
        KeyAction::ClearScrollback,
        KeyAction::SelectAll,
        KeyAction::ZoomIn,
        KeyAction::ZoomOut,
        KeyAction::ZoomReset,
        KeyAction::AskClaude,
        KeyAction::OpenPalette,
        KeyAction::ShowChanges,
    ];

    pub fn label(self) -> &'static str {
        match self {
            KeyAction::CopySelection => "Copy selection",
            KeyAction::PasteClipboard => "Paste from clipboard",
            KeyAction::ClosePane => "Close pane",
            KeyAction::OpenPreferences => "Open preferences",
            KeyAction::SplitVertical => "Split vertical",
            KeyAction::SplitHorizontal => "Split horizontal",
            KeyAction::ToggleZoom => "Toggle zoom",
            KeyAction::NewTab => "New tab",
            KeyAction::ToggleBroadcast => "Toggle broadcast input",
            KeyAction::ToggleBroadcastGroupMember => "Toggle broadcast group membership",
            KeyAction::OpenSearch => "Search scrollback",
            KeyAction::NextTab => "Next tab",
            KeyAction::PrevTab => "Previous tab",
            KeyAction::RenameTab => "Rename tab",
            KeyAction::MoveTabLeft => "Move tab left",
            KeyAction::MoveTabRight => "Move tab right",
            KeyAction::ClearScrollback => "Clear scrollback",
            KeyAction::SelectAll => "Select all",
            KeyAction::ZoomIn => "Zoom in (focused pane)",
            KeyAction::ZoomOut => "Zoom out (focused pane)",
            KeyAction::ZoomReset => "Reset zoom (focused pane)",
            KeyAction::AskClaude => "Ask Claude about the last command",
            KeyAction::OpenPalette => "Command palette",
            KeyAction::ShowChanges => "Git changes",
        }
    }

    pub fn config_key(self) -> &'static str {
        match self {
            KeyAction::CopySelection => "copy_selection",
            KeyAction::PasteClipboard => "paste_clipboard",
            KeyAction::ClosePane => "close_pane",
            KeyAction::OpenPreferences => "open_preferences",
            KeyAction::SplitVertical => "split_vertical",
            KeyAction::SplitHorizontal => "split_horizontal",
            KeyAction::ToggleZoom => "toggle_zoom",
            KeyAction::NewTab => "new_tab",
            KeyAction::ToggleBroadcast => "toggle_broadcast",
            KeyAction::ToggleBroadcastGroupMember => "toggle_broadcast_group_member",
            KeyAction::OpenSearch => "open_search",
            KeyAction::NextTab => "next_tab",
            KeyAction::PrevTab => "prev_tab",
            KeyAction::RenameTab => "rename_tab",
            KeyAction::MoveTabLeft => "move_tab_left",
            KeyAction::MoveTabRight => "move_tab_right",
            KeyAction::ClearScrollback => "clear_scrollback",
            KeyAction::SelectAll => "select_all",
            KeyAction::ZoomIn => "zoom_in",
            KeyAction::ZoomOut => "zoom_out",
            KeyAction::ZoomReset => "zoom_reset",
            KeyAction::AskClaude => "ask_claude",
            KeyAction::OpenPalette => "open_palette",
            KeyAction::ShowChanges => "show_changes",
        }
    }

    pub fn from_config_key(key: &str) -> Option<KeyAction> {
        KeyAction::ALL.into_iter().find(|action| action.config_key() == key)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct KeyCombo {
    pub ctrl: bool,
    pub shift: bool,
    pub key: String,
}

impl KeyCombo {
    pub fn new(ctrl: bool, shift: bool, key: impl Into<String>) -> KeyCombo {
        KeyCombo {
            ctrl,
            shift,
            key: key.into().to_lowercase(),
        }
    }

    pub fn format(&self) -> String {
        let mut parts = Vec::with_capacity(3);
        if self.ctrl {
            parts.push("ctrl".to_string());
        }
        if self.shift {
            parts.push("shift".to_string());
        }
        parts.push(self.key.clone());
        parts.join("+")
    }

    pub fn parse(s: &str) -> Option<KeyCombo> {
        let mut ctrl = false;
        let mut shift = false;
        let mut key: Option<String> = None;
        for token in s.split('+') {
            let token = token.trim();
            if token.is_empty() {
                return None;
            }
            match token.to_lowercase().as_str() {
                "ctrl" | "control" => ctrl = true,
                "shift" => shift = true,
                other => {
                    if key.is_some() {
                        return None;
                    }
                    key = Some(other.to_string());
                }
            }
        }
        Some(KeyCombo { ctrl, shift, key: key? })
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Keybindings {
    bindings: Vec<(KeyAction, KeyCombo)>,
}

impl Keybindings {
    pub fn get(&self, action: KeyAction) -> &KeyCombo {
        self.bindings
            .iter()
            .find(|(candidate, _)| *candidate == action)
            .map(|(_, combo)| combo)
            .expect("Keybindings always holds every KeyAction::ALL entry")
    }

    pub fn action_for(&self, combo: &KeyCombo) -> Option<KeyAction> {
        self.bindings
            .iter()
            .find(|(_, candidate)| candidate == combo)
            .map(|(action, _)| *action)
    }

    pub fn iter(&self) -> impl Iterator<Item = (KeyAction, &KeyCombo)> {
        self.bindings.iter().map(|(action, combo)| (*action, combo))
    }

    pub fn set_exact(&mut self, action: KeyAction, combo: KeyCombo) {
        if let Some(entry) = self.bindings.iter_mut().find(|(candidate, _)| *candidate == action) {
            entry.1 = combo;
        }
    }

    pub fn set(&mut self, action: KeyAction, combo: KeyCombo) -> Option<KeyAction> {
        let displaced = self.action_for(&combo).filter(|&candidate| candidate != action);
        let previous = self.get(action).clone();
        self.set_exact(action, combo);
        if let Some(displaced_action) = displaced {
            self.set_exact(displaced_action, previous);
        }
        displaced
    }
}

impl Default for Keybindings {
    fn default() -> Self {
        Keybindings {
            bindings: vec![
                (KeyAction::SplitVertical, KeyCombo::new(true, true, "e")),
                (KeyAction::SplitHorizontal, KeyCombo::new(true, true, "o")),
                (KeyAction::ClosePane, KeyCombo::new(true, true, "w")),
                (KeyAction::NewTab, KeyCombo::new(true, true, "t")),
                (KeyAction::ToggleZoom, KeyCombo::new(true, true, "x")),
                (KeyAction::ToggleBroadcast, KeyCombo::new(true, true, "g")),
                (KeyAction::ToggleBroadcastGroupMember, KeyCombo::new(true, true, "b")),
                (KeyAction::OpenPreferences, KeyCombo::new(true, true, "p")),
                (KeyAction::CopySelection, KeyCombo::new(true, true, "c")),
                (KeyAction::PasteClipboard, KeyCombo::new(true, true, "v")),
                (KeyAction::OpenSearch, KeyCombo::new(true, true, "f")),
                (KeyAction::NextTab, KeyCombo::new(true, false, "pagedown")),
                (KeyAction::PrevTab, KeyCombo::new(true, false, "pageup")),
                (KeyAction::RenameTab, KeyCombo::new(true, true, "r")),
                (KeyAction::MoveTabLeft, KeyCombo::new(true, true, "pageup")),
                (KeyAction::MoveTabRight, KeyCombo::new(true, true, "pagedown")),
                (KeyAction::ClearScrollback, KeyCombo::new(true, true, "k")),
                (KeyAction::SelectAll, KeyCombo::new(true, true, "a")),
                (KeyAction::ZoomIn, KeyCombo::new(true, false, "=")),
                (KeyAction::ZoomOut, KeyCombo::new(true, false, "-")),
                (KeyAction::ZoomReset, KeyCombo::new(true, false, "0")),
                (KeyAction::AskClaude, KeyCombo::new(true, true, "y")),
                (KeyAction::OpenPalette, KeyCombo::new(true, true, "space")),
                (KeyAction::ShowChanges, KeyCombo::new(true, true, "j")),
            ],
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Theme {
    pub background: Rgb,
    pub foreground: Rgb,
    pub background_opacity: f32,
    pub selection_background: Option<Rgb>,
    pub divider_color: Rgb,
    pub focus_border_color: Rgb,
}

impl Default for Theme {
    fn default() -> Self {
        Theme {
            background: Rgb {
                r: 0x28,
                g: 0x2c,
                b: 0x34,
            },
            foreground: Rgb {
                r: 0xff,
                g: 0xff,
                b: 0xff,
            },
            background_opacity: 1.0,
            selection_background: None,
            divider_color: Rgb {
                r: 0x3a,
                g: 0x3a,
                b: 0x3a,
            },
            focus_border_color: Rgb {
                r: 0x5e,
                g: 0x9e,
                b: 0xff,
            },
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
pub struct Features {
    #[serde(default = "default_true")]
    pub agent_status_indicator: bool,
    #[serde(default = "default_true")]
    pub external_input_flash: bool,
    #[serde(default = "default_true")]
    pub bell_flash: bool,
    #[serde(default = "default_true")]
    pub agent_notifications: bool,
    #[serde(default = "default_true")]
    pub clickable_urls: bool,
    #[serde(default = "default_true")]
    pub control_socket: bool,
    #[serde(default = "default_true")]
    pub pane_titlebar: bool,
}

fn default_true() -> bool {
    true
}

impl Default for Features {
    fn default() -> Self {
        Features {
            agent_status_indicator: true,
            external_input_flash: true,
            bell_flash: true,
            agent_notifications: true,
            clickable_urls: true,
            control_socket: true,
            pane_titlebar: true,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
pub struct ClaudeSettings {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(default = "default_true")]
    pub show_usage: bool,
}

impl Default for ClaudeSettings {
    fn default() -> Self {
        ClaudeSettings { model: None, show_usage: true }
    }
}

impl ClaudeSettings {
    pub fn effective_model(&self) -> Option<&str> {
        self.model.as_deref().map(str::trim).filter(|m| !m.is_empty())
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Config {
    pub font_family: String,
    pub font_size: f32,
    pub colors: Theme,
    pub active_profile: Option<String>,
    pub keybindings: Keybindings,
    pub features: Features,
    pub claude: ClaudeSettings,
}

impl Default for Config {
    fn default() -> Self {
        Config {
            font_family: "JetBrainsMono Nerd Font Mono".to_string(),
            font_size: 13.0,
            colors: Theme::default(),
            active_profile: None,
            keybindings: Keybindings::default(),
            features: Features::default(),
            claude: ClaudeSettings::default(),
        }
    }
}

/// Raw TOML shape. Colors are hex strings ("#rrggbb") in the file;
/// `TryFrom` below converts them to `Rgb` and is where a malformed file
/// (bad hex, missing `#`) turns into a parse error instead of a panic.
#[derive(Deserialize, Serialize)]
struct RawConfig {
    #[serde(default = "default_font_family")]
    font_family: String,
    #[serde(default = "default_font_size")]
    font_size: f32,
    #[serde(default)]
    colors: RawTheme,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    active_profile: Option<String>,
    #[serde(default)]
    keybindings: BTreeMap<String, String>,
    #[serde(default)]
    features: Features,
    #[serde(default)]
    claude: ClaudeSettings,
}

fn default_font_family() -> String {
    "JetBrainsMono Nerd Font Mono".to_string()
}

fn default_font_size() -> f32 {
    13.0
}

#[derive(Deserialize, Serialize)]
struct RawTheme {
    #[serde(default = "default_background")]
    background: String,
    #[serde(default = "default_foreground")]
    foreground: String,
    #[serde(default = "default_background_opacity")]
    background_opacity: f32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    selection_background: Option<String>,
    #[serde(default = "default_divider_color")]
    divider_color: String,
    #[serde(default = "default_focus_border_color")]
    focus_border_color: String,
}

fn default_background() -> String {
    "#282c34".to_string()
}

fn default_foreground() -> String {
    "#ffffff".to_string()
}

fn default_divider_color() -> String {
    "#3a3a3a".to_string()
}

fn default_focus_border_color() -> String {
    "#5e9eff".to_string()
}

fn default_background_opacity() -> f32 {
    1.0
}

pub fn clamp_opacity(value: f32) -> f32 {
    if value.is_finite() {
        value.clamp(0.0, 1.0)
    } else {
        default_background_opacity()
    }
}

pub const MIN_FONT_SIZE: f32 = 4.0;
pub const MAX_FONT_SIZE: f32 = 200.0;

pub fn clamp_font_size(value: f32) -> f32 {
    if value.is_finite() {
        value.clamp(MIN_FONT_SIZE, MAX_FONT_SIZE)
    } else {
        default_font_size()
    }
}

impl Default for RawTheme {
    fn default() -> Self {
        RawTheme {
            background: default_background(),
            foreground: default_foreground(),
            background_opacity: default_background_opacity(),
            selection_background: None,
            divider_color: default_divider_color(),
            focus_border_color: default_focus_border_color(),
        }
    }
}

#[derive(Debug)]
struct HexColorError;

fn parse_hex_color(s: &str) -> Result<Rgb, HexColorError> {
    let hex = s.strip_prefix('#').ok_or(HexColorError)?;
    // `.is_ascii()` must be checked before byte-slicing below: a non-ASCII
    // string can have `.len() == 6` in bytes while containing fewer than 6
    // chars (e.g. "aébcd" is 5 chars / 6 bytes), which would slice through
    // the middle of a multi-byte char and panic instead of erroring.
    if hex.len() != 6 || !hex.is_ascii() {
        return Err(HexColorError);
    }
    let r = u8::from_str_radix(&hex[0..2], 16).map_err(|_| HexColorError)?;
    let g = u8::from_str_radix(&hex[2..4], 16).map_err(|_| HexColorError)?;
    let b = u8::from_str_radix(&hex[4..6], 16).map_err(|_| HexColorError)?;
    Ok(Rgb { r, g, b })
}

impl TryFrom<RawConfig> for Config {
    type Error = HexColorError;

    fn try_from(raw: RawConfig) -> Result<Self, Self::Error> {
        let mut keybindings = Keybindings::default();
        for (config_key, combo_str) in &raw.keybindings {
            let (Some(action), Some(combo)) =
                (KeyAction::from_config_key(config_key), KeyCombo::parse(combo_str))
            else {
                continue;
            };
            keybindings.set_exact(action, combo);
        }

        Ok(Config {
            font_family: raw.font_family,
            font_size: clamp_font_size(raw.font_size),
            colors: Theme {
                background: parse_hex_color(&raw.colors.background)?,
                foreground: parse_hex_color(&raw.colors.foreground)?,
                background_opacity: clamp_opacity(raw.colors.background_opacity),
                selection_background: raw
                    .colors
                    .selection_background
                    .as_deref()
                    .map(parse_hex_color)
                    .transpose()?,
                divider_color: parse_hex_color(&raw.colors.divider_color)?,
                focus_border_color: parse_hex_color(&raw.colors.focus_border_color)?,
            },
            active_profile: raw.active_profile,
            keybindings,
            features: raw.features,
            claude: raw.claude,
        })
    }
}

fn rgb_to_hex(rgb: Rgb) -> String {
    format!("#{:02x}{:02x}{:02x}", rgb.r, rgb.g, rgb.b)
}

impl Config {
    /// Loads config from `path`. Any failure (missing file, unreadable,
    /// malformed TOML, bad color string) falls back to `Config::default()`
    /// rather than panicking — a broken config file must never stop the
    /// terminal from starting.
    pub fn load_or_default(path: &Path) -> Config {
        Config::load_with_status(path).0
    }

    /// Same fallback behavior as `load_or_default`, but also reports why the
    /// defaults were used when the file existed and couldn't be applied. A
    /// missing file is the normal first-run case and reports nothing.
    pub fn load_with_status(path: &Path) -> (Config, Option<String>) {
        let text = match std::fs::read_to_string(path) {
            Ok(text) => text,
            Err(err) if err.kind() == io::ErrorKind::NotFound => return (Config::default(), None),
            Err(err) => {
                return (Config::default(), Some(format!("could not read {}: {err}", path.display())));
            }
        };
        let raw = match toml::from_str::<RawConfig>(&text) {
            Ok(raw) => raw,
            Err(err) => {
                return (
                    Config::default(),
                    Some(format!("{} is not valid TOML ({}); using defaults", path.display(), err.message())),
                );
            }
        };
        match Config::try_from(raw) {
            Ok(config) => (config, None),
            Err(_) => (
                Config::default(),
                Some(format!("{} has an invalid value (e.g. a bad color); using defaults", path.display())),
            ),
        }
    }

    fn to_raw(&self) -> RawConfig {
        RawConfig {
            font_family: self.font_family.clone(),
            font_size: self.font_size,
            colors: RawTheme {
                background: rgb_to_hex(self.colors.background),
                foreground: rgb_to_hex(self.colors.foreground),
                background_opacity: self.colors.background_opacity,
                selection_background: self.colors.selection_background.map(rgb_to_hex),
                divider_color: rgb_to_hex(self.colors.divider_color),
                focus_border_color: rgb_to_hex(self.colors.focus_border_color),
            },
            active_profile: self.active_profile.clone(),
            keybindings: self
                .keybindings
                .iter()
                .map(|(action, combo)| (action.config_key().to_string(), combo.format()))
                .collect(),
            features: self.features,
            claude: self.claude.clone(),
        }
    }

    pub fn save(&self, path: &Path) -> io::Result<()> {
        let text = toml::to_string_pretty(&self.to_raw())
            .map_err(|err| io::Error::new(io::ErrorKind::InvalidData, err))?;

        let dir = path
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."));
        std::fs::create_dir_all(dir)?;

        let file_name = path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| "monkeyshell.toml".to_string());
        let tmp_path = dir.join(format!(".{file_name}.tmp-{}", std::process::id()));

        let write_result = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&tmp_path)
            .and_then(|mut file| {
                use std::io::Write;
                file.write_all(text.as_bytes())
            });
        if let Err(err) = write_result {
            let _ = std::fs::remove_file(&tmp_path);
            return Err(err);
        }
        std::fs::rename(&tmp_path, path)
    }
}

pub fn profiles_dir(config_path: &Path) -> PathBuf {
    config_path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .map(|parent| parent.join("profiles"))
        .unwrap_or_else(|| PathBuf::from("profiles"))
}

pub fn sanitize_profile_name(name: &str) -> Option<String> {
    let trimmed = name.trim();
    if trimmed.is_empty() || trimmed == "." || trimmed == ".." {
        return None;
    }
    if trimmed.contains('/') || trimmed.contains('\\') || trimmed.contains('\0') {
        return None;
    }
    Some(trimmed.to_string())
}

fn profile_file_path(profiles_dir: &Path, sanitized_name: &str) -> PathBuf {
    profiles_dir.join(format!("{sanitized_name}.toml"))
}

pub fn list_profiles(profiles_dir: &Path) -> Vec<String> {
    let Ok(entries) = std::fs::read_dir(profiles_dir) else {
        return Vec::new();
    };
    let mut names: Vec<String> = entries
        .filter_map(Result::ok)
        .filter(|entry| entry.path().extension().and_then(|ext| ext.to_str()) == Some("toml"))
        .filter_map(|entry| entry.path().file_stem().map(|stem| stem.to_string_lossy().into_owned()))
        .collect();
    names.sort();
    names
}

pub fn load_profile(profiles_dir: &Path, name: &str) -> Option<Config> {
    let name = sanitize_profile_name(name)?;
    let path = profile_file_path(profiles_dir, &name);
    if !path.is_file() {
        return None;
    }
    let mut config = Config::load_or_default(&path);
    config.active_profile = None;
    Some(config)
}

pub fn save_profile(profiles_dir: &Path, name: &str, config: &Config) -> io::Result<()> {
    let name = sanitize_profile_name(name)
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "invalid profile name"))?;
    let mut to_save = config.clone();
    to_save.active_profile = None;
    to_save.save(&profile_file_path(profiles_dir, &name))
}

pub fn delete_profile(profiles_dir: &Path, name: &str) -> io::Result<()> {
    let name = sanitize_profile_name(name)
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "invalid profile name"))?;
    match std::fs::remove_file(profile_file_path(profiles_dir, &name)) {
        Ok(()) => Ok(()),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(err) => Err(err),
    }
}

pub fn rename_profile(profiles_dir: &Path, old_name: &str, new_name: &str) -> io::Result<()> {
    let old_name = sanitize_profile_name(old_name)
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "invalid profile name"))?;
    let new_name = sanitize_profile_name(new_name)
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "invalid profile name"))?;
    let old_path = profile_file_path(profiles_dir, &old_name);
    let new_path = profile_file_path(profiles_dir, &new_name);
    if new_path == old_path {
        return Ok(());
    }
    if new_path.exists() {
        return Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            "a profile with that name already exists",
        ));
    }
    std::fs::rename(&old_path, &new_path)
}

#[cfg(test)]
mod features_tests {
    use super::*;

    #[test]
    fn features_default_is_all_true() {
        let features = Features::default();
        assert!(features.agent_status_indicator);
        assert!(features.external_input_flash);
        assert!(features.bell_flash);
        assert!(features.agent_notifications);
        assert!(features.clickable_urls);
        assert!(features.control_socket);
        assert!(features.pane_titlebar);
    }

    #[test]
    fn config_default_has_all_features_enabled() {
        assert_eq!(Config::default().features, Features::default());
    }

    #[test]
    fn loading_a_config_with_no_features_table_at_all_defaults_every_flag_to_true() {
        let dir = std::env::temp_dir().join(format!(
            "monkeyshell_config_features_missing_table_{}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("monkeyshell.toml");
        std::fs::write(
            &path,
            "font_family = \"x\"\n[colors]\nbackground = \"#1e1e2e\"\nforeground = \"#cdd6f4\"\n",
        )
        .unwrap();

        let cfg = Config::load_or_default(&path);
        assert_eq!(cfg.features, Features::default());

        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn loading_a_config_with_a_partial_features_table_keeps_the_other_flags_true() {
        let dir = std::env::temp_dir().join(format!(
            "monkeyshell_config_features_partial_table_{}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("monkeyshell.toml");
        std::fs::write(
            &path,
            "font_family = \"x\"\n[colors]\nbackground = \"#1e1e2e\"\nforeground = \"#cdd6f4\"\n\
             [features]\nbell_flash = false\n",
        )
        .unwrap();

        let cfg = Config::load_or_default(&path);
        assert!(!cfg.features.bell_flash);
        assert!(cfg.features.agent_status_indicator);
        assert!(cfg.features.external_input_flash);
        assert!(cfg.features.agent_notifications);
        assert!(cfg.features.clickable_urls);
        assert!(cfg.features.control_socket);
        assert!(cfg.features.pane_titlebar);

        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn config_save_then_load_round_trips_disabled_features() {
        let dir = std::env::temp_dir().join(format!(
            "monkeyshell_config_features_roundtrip_{}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("monkeyshell.toml");

        let mut config = Config::default();
        config.features.control_socket = false;
        config.features.agent_notifications = false;
        config.features.pane_titlebar = false;
        config.save(&path).expect("save should succeed");

        let loaded = Config::load_or_default(&path);
        assert_eq!(loaded, config);
        assert!(!loaded.features.control_socket);
        assert!(!loaded.features.agent_notifications);
        assert!(!loaded.features.pane_titlebar);
        assert!(loaded.features.bell_flash);

        std::fs::remove_dir_all(&dir).ok();
    }
}

#[cfg(test)]
mod claude_settings_tests {
    use super::*;

    fn temp_toml(tag: &str, body: &str) -> (std::path::PathBuf, std::path::PathBuf) {
        let dir = std::env::temp_dir().join(format!("monkeyshell_config_claude_{tag}_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("monkeyshell.toml");
        std::fs::write(&path, body).unwrap();
        (dir, path)
    }

    #[test]
    fn claude_defaults_to_no_model_and_visible_usage() {
        let settings = ClaudeSettings::default();
        assert_eq!(settings.model, None);
        assert!(settings.show_usage);
        assert_eq!(Config::default().claude, settings);
        assert_eq!(settings.effective_model(), None);
    }

    #[test]
    fn a_missing_claude_table_loads_the_defaults() {
        let (dir, path) = temp_toml("missing", "font_family = \"x\"\n");
        assert_eq!(Config::load_or_default(&path).claude, ClaudeSettings::default());
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_partial_claude_table_keeps_the_other_default() {
        let (dir, path) = temp_toml("partial", "[claude]\nmodel = \"haiku\"\n");
        let claude = Config::load_or_default(&path).claude;
        assert_eq!(claude.model.as_deref(), Some("haiku"));
        assert!(claude.show_usage);
        let (dir2, path2) = temp_toml("partial2", "[claude]\nshow_usage = false\n");
        let claude = Config::load_or_default(&path2).claude;
        assert_eq!(claude.model, None);
        assert!(!claude.show_usage);
        std::fs::remove_dir_all(&dir).ok();
        std::fs::remove_dir_all(&dir2).ok();
    }

    #[test]
    fn a_blank_model_means_the_cli_default() {
        let settings = ClaudeSettings { model: Some("   ".to_string()), show_usage: true };
        assert_eq!(settings.effective_model(), None);
        let named = ClaudeSettings { model: Some(" opus ".to_string()), show_usage: true };
        assert_eq!(named.effective_model(), Some("opus"));
    }

    #[test]
    fn broken_claude_values_fall_back_without_panicking() {
        let (dir, path) = temp_toml("broken", "[claude]\nmodel = 5\nshow_usage = \"maybe\"\n");
        let (config, status) = Config::load_with_status(&path);
        assert_eq!(config, Config::default());
        assert!(status.is_some());
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn claude_settings_round_trip_through_save_and_load() {
        let (dir, path) = temp_toml("roundtrip", "");
        let mut config = Config::default();
        config.claude.model = Some("claude-haiku-4-5".to_string());
        config.claude.show_usage = false;
        config.save(&path).unwrap();
        assert_eq!(Config::load_or_default(&path), config);
        std::fs::remove_dir_all(&dir).ok();
    }
}

#[cfg(test)]
mod keybindings_tests {
    use super::*;

    #[test]
    fn default_tab_management_shortcuts_do_not_collide_with_each_other() {
        let defaults = Keybindings::default();
        let mut seen = std::collections::HashSet::new();
        for action in KeyAction::ALL {
            let combo = defaults.get(action);
            assert!(seen.insert((combo.ctrl, combo.shift, combo.key.clone())), "{action:?} collides");
        }
    }

    #[test]
    fn default_tab_navigation_uses_ctrl_page_up_and_down() {
        let defaults = Keybindings::default();
        let next = defaults.get(KeyAction::NextTab);
        let prev = defaults.get(KeyAction::PrevTab);
        assert!(next.ctrl && !next.shift && next.key == "pagedown");
        assert!(prev.ctrl && !prev.shift && prev.key == "pageup");
    }

    #[test]
    fn default_keybindings_match_the_legacy_hardcoded_shortcuts() {
        let defaults = Keybindings::default();
        let expected = [
            (KeyAction::SplitVertical, "e"),
            (KeyAction::SplitHorizontal, "o"),
            (KeyAction::ClosePane, "w"),
            (KeyAction::NewTab, "t"),
            (KeyAction::ToggleZoom, "x"),
            (KeyAction::ToggleBroadcast, "g"),
            (KeyAction::ToggleBroadcastGroupMember, "b"),
            (KeyAction::OpenPreferences, "p"),
            (KeyAction::CopySelection, "c"),
            (KeyAction::PasteClipboard, "v"),
        ];
        for (action, key) in expected {
            let combo = defaults.get(action);
            assert!(combo.ctrl, "{action:?} should default to ctrl held");
            assert!(combo.shift, "{action:?} should default to shift held");
            assert_eq!(combo.key, key, "{action:?} should default to key {key:?}");
        }
    }

    #[test]
    fn open_search_defaults_to_ctrl_shift_f_and_does_not_collide_with_any_other_default() {
        let defaults = Keybindings::default();
        let combo = defaults.get(KeyAction::OpenSearch);
        assert!(combo.ctrl);
        assert!(combo.shift);
        assert_eq!(combo.key, "f");
        assert_eq!(defaults.action_for(combo), Some(KeyAction::OpenSearch));
    }

    #[test]
    fn open_palette_defaults_to_ctrl_shift_space_and_does_not_collide_with_any_other_default() {
        let defaults = Keybindings::default();
        let combo = defaults.get(KeyAction::OpenPalette);
        assert!(combo.ctrl);
        assert!(combo.shift);
        assert_eq!(combo.key, "space");
        assert_eq!(defaults.action_for(combo), Some(KeyAction::OpenPalette));
        assert_eq!(KeyCombo::parse("ctrl+shift+space").as_ref(), Some(combo));
        assert_eq!(KeyAction::from_config_key("open_palette"), Some(KeyAction::OpenPalette));
    }

    #[test]
    fn show_changes_defaults_to_ctrl_shift_j_and_does_not_collide_with_any_other_default() {
        let defaults = Keybindings::default();
        let combo = defaults.get(KeyAction::ShowChanges);
        assert!(combo.ctrl);
        assert!(combo.shift);
        assert_eq!(combo.key, "j");
        assert_eq!(defaults.action_for(combo), Some(KeyAction::ShowChanges));
        assert_eq!(KeyCombo::parse("ctrl+shift+j").as_ref(), Some(combo));
        assert_eq!(KeyAction::from_config_key("show_changes"), Some(KeyAction::ShowChanges));
        assert_eq!(KeyAction::ShowChanges.label(), "Git changes");
        let same = defaults.iter().filter(|(_, other)| *other == combo).count();
        assert_eq!(same, 1);
    }

    #[test]
    fn every_key_action_has_a_distinct_config_key() {
        let mut keys: Vec<&str> = KeyAction::ALL.iter().map(|action| action.config_key()).collect();
        let before = keys.len();
        keys.sort_unstable();
        keys.dedup();
        assert_eq!(keys.len(), before);
    }

    #[test]
    fn config_key_round_trips_through_from_config_key() {
        for action in KeyAction::ALL {
            assert_eq!(KeyAction::from_config_key(action.config_key()), Some(action));
        }
    }

    #[test]
    fn unknown_config_key_returns_none() {
        assert_eq!(KeyAction::from_config_key("not_a_real_action"), None);
    }

    #[test]
    fn key_combo_format_and_parse_round_trip() {
        let combo = KeyCombo::new(true, true, "e");
        assert_eq!(combo.format(), "ctrl+shift+e");
        assert_eq!(KeyCombo::parse(&combo.format()), Some(combo));
    }

    #[test]
    fn key_combo_parse_is_case_insensitive_and_normalizes_the_key_to_lowercase() {
        assert_eq!(KeyCombo::parse("CTRL+SHIFT+E"), Some(KeyCombo::new(true, true, "e")));
    }

    #[test]
    fn key_combo_parse_accepts_a_bare_key_with_no_modifiers() {
        assert_eq!(KeyCombo::parse("f1"), Some(KeyCombo::new(false, false, "f1")));
    }

    #[test]
    fn key_combo_parse_rejects_an_empty_string() {
        assert_eq!(KeyCombo::parse(""), None);
    }

    #[test]
    fn key_combo_parse_rejects_two_keys_with_no_recognizable_modifier_between_them() {
        assert_eq!(KeyCombo::parse("e+o"), None);
    }

    #[test]
    fn keybindings_get_returns_the_combo_for_an_action() {
        let bindings = Keybindings::default();
        assert_eq!(bindings.get(KeyAction::NewTab), &KeyCombo::new(true, true, "t"));
    }

    #[test]
    fn keybindings_action_for_finds_the_action_bound_to_a_combo() {
        let bindings = Keybindings::default();
        assert_eq!(
            bindings.action_for(&KeyCombo::new(true, true, "t")),
            Some(KeyAction::NewTab)
        );
        assert_eq!(bindings.action_for(&KeyCombo::new(true, true, "z")), None);
    }

    #[test]
    fn keybindings_set_rebinds_without_a_collision() {
        let mut bindings = Keybindings::default();
        let displaced = bindings.set(KeyAction::NewTab, KeyCombo::new(true, false, "n"));
        assert_eq!(displaced, None);
        assert_eq!(bindings.get(KeyAction::NewTab), &KeyCombo::new(true, false, "n"));
    }

    #[test]
    fn keybindings_set_on_a_colliding_combo_swaps_the_two_actions_bindings() {
        let mut bindings = Keybindings::default();
        let new_tab_was = bindings.get(KeyAction::NewTab).clone();
        let close_pane_was = bindings.get(KeyAction::ClosePane).clone();

        let displaced = bindings.set(KeyAction::NewTab, close_pane_was.clone());

        assert_eq!(displaced, Some(KeyAction::ClosePane));
        assert_eq!(bindings.get(KeyAction::NewTab), &close_pane_was);
        assert_eq!(bindings.get(KeyAction::ClosePane), &new_tab_was);
    }

    #[test]
    fn keybindings_set_to_its_own_current_combo_is_a_no_op_not_a_self_collision() {
        let mut bindings = Keybindings::default();
        let current = bindings.get(KeyAction::NewTab).clone();
        let displaced = bindings.set(KeyAction::NewTab, current.clone());
        assert_eq!(displaced, None);
        assert_eq!(bindings.get(KeyAction::NewTab), &current);
    }

    #[test]
    fn config_default_keybindings_equal_keybindings_default() {
        assert_eq!(Config::default().keybindings, Keybindings::default());
    }

    #[test]
    fn config_save_then_load_round_trips_a_remapped_keybinding() {
        let dir = std::env::temp_dir().join(format!(
            "monkeyshell_config_keybindings_roundtrip_{}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("monkeyshell.toml");

        let mut config = Config::default();
        config.keybindings.set_exact(KeyAction::NewTab, KeyCombo::new(true, false, "n"));
        config.save(&path).expect("save should succeed");

        let loaded = Config::load_or_default(&path);
        assert_eq!(loaded, config);
        assert_eq!(loaded.keybindings.get(KeyAction::NewTab), &KeyCombo::new(true, false, "n"));

        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn config_load_ignores_an_unknown_keybindings_action_instead_of_failing() {
        let dir = std::env::temp_dir().join(format!(
            "monkeyshell_config_keybindings_unknown_action_{}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("monkeyshell.toml");
        std::fs::write(
            &path,
            "font_family = \"x\"\n[colors]\nbackground = \"#1e1e2e\"\nforeground = \"#cdd6f4\"\n\
             [keybindings]\nnot_a_real_action = \"ctrl+shift+q\"\n",
        )
        .unwrap();

        let cfg = Config::load_or_default(&path);
        assert_eq!(cfg.keybindings, Keybindings::default());

        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn config_load_ignores_an_unparseable_keybinding_value_instead_of_failing() {
        let dir = std::env::temp_dir().join(format!(
            "monkeyshell_config_keybindings_unparseable_{}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("monkeyshell.toml");
        std::fs::write(
            &path,
            "font_family = \"x\"\n[colors]\nbackground = \"#1e1e2e\"\nforeground = \"#cdd6f4\"\n\
             [keybindings]\nnew_tab = \"\"\n",
        )
        .unwrap();

        let cfg = Config::load_or_default(&path);
        assert_eq!(cfg.keybindings.get(KeyAction::NewTab), Keybindings::default().get(KeyAction::NewTab));

        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn config_load_applies_a_valid_custom_keybinding_from_toml() {
        let dir = std::env::temp_dir().join(format!(
            "monkeyshell_config_keybindings_custom_{}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("monkeyshell.toml");
        std::fs::write(
            &path,
            "font_family = \"x\"\n[colors]\nbackground = \"#1e1e2e\"\nforeground = \"#cdd6f4\"\n\
             [keybindings]\nnew_tab = \"ctrl+shift+n\"\n",
        )
        .unwrap();

        let cfg = Config::load_or_default(&path);
        assert_eq!(cfg.keybindings.get(KeyAction::NewTab), &KeyCombo::new(true, true, "n"));

        std::fs::remove_dir_all(&dir).ok();
    }
}

#[cfg(test)]
mod load_status_tests {
    use super::*;

    fn temp_path(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("monkeyshell_config_status_{tag}_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        dir.join("monkeyshell.toml")
    }

    #[test]
    fn a_missing_file_is_a_normal_first_run_with_no_issue() {
        let path = temp_path("missing");
        let (config, issue) = Config::load_with_status(&path);
        assert_eq!(config, Config::default());
        assert_eq!(issue, None);
    }

    #[test]
    fn malformed_toml_falls_back_to_defaults_and_says_so() {
        let path = temp_path("malformed");
        std::fs::write(&path, "font_size = [[[ nope").unwrap();
        let (config, issue) = Config::load_with_status(&path);
        assert_eq!(config, Config::default());
        let issue = issue.expect("a broken file must be reported");
        assert!(issue.contains("not valid TOML"), "{issue}");
    }

    #[test]
    fn a_bad_color_falls_back_to_defaults_and_says_so() {
        let path = temp_path("badcolor");
        std::fs::write(
            &path,
            "font_family = \"x\"\n[colors]\nbackground = \"not-a-color\"\nforeground = \"#cdd6f4\"\n",
        )
        .unwrap();
        let (_, issue) = Config::load_with_status(&path);
        assert!(issue.expect("a bad color must be reported").contains("invalid value"));
    }

    #[test]
    fn a_valid_file_reports_no_issue() {
        let path = temp_path("valid");
        Config::default().save(&path).unwrap();
        let (_, issue) = Config::load_with_status(&path);
        assert_eq!(issue, None);
    }
}

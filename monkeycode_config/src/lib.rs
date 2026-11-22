use std::io;
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;

use monkeycode_vt::Rgb;
use serde::{Deserialize, Serialize};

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

#[derive(Debug, Clone, PartialEq)]
pub struct Config {
    pub font_family: String,
    pub font_size: f32,
    pub colors: Theme,
}

impl Default for Config {
    fn default() -> Self {
        Config {
            font_family: "JetBrainsMono Nerd Font Mono".to_string(),
            font_size: 13.0,
            colors: Theme::default(),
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
        let Ok(text) = std::fs::read_to_string(path) else {
            return Config::default();
        };
        let Ok(raw) = toml::from_str::<RawConfig>(&text) else {
            return Config::default();
        };
        Config::try_from(raw).unwrap_or_else(|_| Config::default())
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
            .unwrap_or_else(|| "monkeycode.toml".to_string());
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

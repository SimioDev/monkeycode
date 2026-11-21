use std::path::Path;

use monkeycode_vt::Rgb;
use serde::Deserialize;

#[derive(Debug, Clone, PartialEq)]
pub struct Theme {
    pub background: Rgb,
    pub foreground: Rgb,
    pub background_opacity: f32,
}

impl Default for Theme {
    fn default() -> Self {
        Theme {
            background: Rgb {
                r: 0x00,
                g: 0x00,
                b: 0x00,
            },
            foreground: Rgb {
                r: 0xd3,
                g: 0xd7,
                b: 0xcf,
            },
            background_opacity: 1.0,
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
            font_family: "monospace".to_string(),
            font_size: 13.0,
            colors: Theme::default(),
        }
    }
}

/// Raw TOML shape. Colors are hex strings ("#rrggbb") in the file;
/// `TryFrom` below converts them to `Rgb` and is where a malformed file
/// (bad hex, missing `#`) turns into a parse error instead of a panic.
#[derive(Deserialize)]
struct RawConfig {
    #[serde(default = "default_font_family")]
    font_family: String,
    #[serde(default = "default_font_size")]
    font_size: f32,
    #[serde(default)]
    colors: RawTheme,
}

fn default_font_family() -> String {
    "monospace".to_string()
}

fn default_font_size() -> f32 {
    13.0
}

#[derive(Deserialize)]
struct RawTheme {
    #[serde(default = "default_background")]
    background: String,
    #[serde(default = "default_foreground")]
    foreground: String,
    #[serde(default = "default_background_opacity")]
    background_opacity: f32,
}

fn default_background() -> String {
    "#000000".to_string()
}

fn default_foreground() -> String {
    "#d3d7cf".to_string()
}

fn default_background_opacity() -> f32 {
    1.0
}

fn clamp_opacity(value: f32) -> f32 {
    if value.is_finite() {
        value.clamp(0.0, 1.0)
    } else {
        default_background_opacity()
    }
}

const MIN_FONT_SIZE: f32 = 4.0;
const MAX_FONT_SIZE: f32 = 200.0;

fn clamp_font_size(value: f32) -> f32 {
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
            },
        })
    }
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
}

//! Minimal public API around a vendored copy of `alacritty_terminal` 0.25.1's
//! VT100/xterm parsing engine (grid, cell model, ANSI state machine).
//!
//! The vendored sources live under `src/vendored/` (see `vendor/LICENSE` and
//! `vendor/NOTICE` for the upstream Apache-2.0 attribution required for that
//! vendoring). Everything in `vendored` is a private implementation detail;
//! this file is the only public surface callers should depend on.

// The vendored sources address the `vte` crate as `crate::vte` (matching
// upstream alacritty_terminal's own `pub use vte;` at its crate root), so it
// must be reachable under that path here too.
#[allow(clippy::single_component_path_imports)]
use vte;

// The vendored engine carries more surface (selection, vi-mode cursor
// motion, regex search) than this crate's minimal Vt/Cell/Rgb API exposes
// today — it's kept rather than trimmed, matching the vendoring goal of
// being able to grow into it later without re-fetching upstream. `dead_code`
// is expected and allowed here rather than upstream code being pruned.
#[allow(dead_code)]
#[path = "vendored/event.rs"]
mod event;
#[allow(dead_code)]
#[path = "vendored/grid/mod.rs"]
mod grid;
#[allow(dead_code)]
#[path = "vendored/index.rs"]
mod index;
#[allow(dead_code, clippy::collapsible_if)]
#[path = "vendored/selection.rs"]
mod selection;
#[allow(dead_code, clippy::collapsible_if, clippy::manual_is_multiple_of)]
#[path = "vendored/term/mod.rs"]
mod term;
#[allow(dead_code)]
#[path = "vendored/vi_mode.rs"]
mod vi_mode;

use event::VoidListener;
use grid::Dimensions;
use grid::Scroll as VendoredScroll;
use index::{Column, Line, Point};
use term::test::TermSize;
use term::{Config, Term, TermDamage, TermMode};
use vte::ansi::{Color, NamedColor};

/// Plain RGB color: publicly constructible, no alacritty-internal context
/// needed to build one. Re-exported from the vendored engine's own `vte`
/// dependency rather than redefined, so a later `Theme` type can reuse it
/// directly without a conversion layer.
pub use vte::ansi::Rgb;

/// A single resolved terminal grid cell: character plus concrete colors.
///
/// Colors are always resolved to a concrete `Rgb` here (never left as a
/// palette index or named color) so callers never need engine-internal
/// context to render a cell.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Cell {
    pub c: char,
    pub fg: Rgb,
    pub bg: Rgb,
    pub inverse: bool,
    pub wide_spacer: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Damage {
    Full,
    Partial(Vec<(u16, u16, u16)>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scroll {
    Delta(i32),
    PageUp,
    PageDown,
    Top,
    Bottom,
}

const FALLBACK_FOREGROUND: Rgb = Rgb {
    r: 0xd3,
    g: 0xd7,
    b: 0xcf,
};
const FALLBACK_BACKGROUND: Rgb = Rgb {
    r: 0x00,
    g: 0x00,
    b: 0x00,
};

impl Default for Cell {
    fn default() -> Self {
        Cell {
            c: ' ',
            fg: resolve_color(
                Color::Named(NamedColor::Foreground),
                FALLBACK_FOREGROUND,
                FALLBACK_BACKGROUND,
            ),
            bg: resolve_color(
                Color::Named(NamedColor::Background),
                FALLBACK_FOREGROUND,
                FALLBACK_BACKGROUND,
            ),
            inverse: false,
            wide_spacer: false,
        }
    }
}

/// VT100/xterm engine instance: a grid of cells driven by an ANSI parser.
pub struct Vt {
    term: Term<VoidListener>,
    parser: vte::ansi::Processor,
    default_fg: Rgb,
    default_bg: Rgb,
}

impl Vt {
    /// Create a new terminal of the given size, blank and in default state.
    pub fn new(rows: u16, cols: u16, default_fg: Rgb, default_bg: Rgb) -> Vt {
        let size = TermSize::new(cols as usize, rows as usize);
        let term = Term::new(Config::default(), &size, VoidListener);
        Vt {
            term,
            parser: vte::ansi::Processor::new(),
            default_fg,
            default_bg,
        }
    }

    /// Feed raw bytes from the PTY into the parser. Accepts partial UTF-8
    /// sequences split across calls; the underlying parser carries decoder
    /// state between calls.
    pub fn feed(&mut self, bytes: &[u8]) {
        self.parser.advance(&mut self.term, bytes);
    }

    /// Read the resolved cell at `(row, col)`. Out-of-range coordinates
    /// never panic: they return a default blank cell with theme-neutral
    /// colors instead.
    pub fn cell(&self, row: u16, col: u16) -> Cell {
        let grid = self.term.grid();
        let (row, col) = (row as usize, col as usize);
        if row >= grid.screen_lines() || col >= grid.columns() {
            return Cell::default();
        }

        let line = (row as i32 - grid.display_offset() as i32)
            .clamp(grid.topmost_line().0, grid.bottommost_line().0);
        let point = Point::new(Line(line), Column(col));
        let cell = &grid[point];
        Cell {
            c: cell.c,
            fg: resolve_color(cell.fg, self.default_fg, self.default_bg),
            bg: resolve_color(cell.bg, self.default_fg, self.default_bg),
            inverse: cell.flags.contains(term::cell::Flags::INVERSE),
            wide_spacer: cell.flags.contains(term::cell::Flags::WIDE_CHAR_SPACER),
        }
    }

    /// Resize the terminal grid in place.
    pub fn resize(&mut self, rows: u16, cols: u16) {
        let size = TermSize::new(cols as usize, rows as usize);
        self.term.resize(size);
    }

    pub fn cursor_position(&self) -> Option<(u16, u16)> {
        let grid = self.term.grid();
        let viewport_point = term::point_to_viewport(grid.display_offset(), grid.cursor.point)?;
        if viewport_point.line >= grid.screen_lines() {
            return None;
        }
        Some((viewport_point.line as u16, viewport_point.column.0 as u16))
    }

    pub fn cursor_visible(&self) -> bool {
        self.term.mode().contains(TermMode::SHOW_CURSOR)
    }

    pub fn alt_screen_active(&self) -> bool {
        self.term.mode().contains(TermMode::ALT_SCREEN)
    }

    pub fn damaged_lines(&mut self) -> Damage {
        match self.term.damage() {
            TermDamage::Full => Damage::Full,
            TermDamage::Partial(lines) => Damage::Partial(
                lines
                    .map(|bounds| (bounds.line as u16, bounds.left as u16, bounds.right as u16))
                    .collect(),
            ),
        }
    }

    pub fn reset_damage(&mut self) {
        self.term.reset_damage();
    }

    pub fn scroll(&mut self, scroll: Scroll) {
        let scroll = match scroll {
            Scroll::Delta(count) => {
                let offset = self.term.grid().display_offset() as i32;
                let target = offset.saturating_add(count);
                let safe_count = target.saturating_sub(offset);
                VendoredScroll::Delta(safe_count)
            }
            Scroll::PageUp => VendoredScroll::PageUp,
            Scroll::PageDown => VendoredScroll::PageDown,
            Scroll::Top => VendoredScroll::Top,
            Scroll::Bottom => VendoredScroll::Bottom,
        };
        self.term.scroll_display(scroll);
    }

    pub fn is_scrolled_back(&self) -> bool {
        self.term.grid().display_offset() > 0
    }
}

fn resolve_color(color: Color, default_fg: Rgb, default_bg: Rgb) -> Rgb {
    match color {
        Color::Spec(rgb) => rgb,
        Color::Named(NamedColor::Foreground) | Color::Named(NamedColor::BrightForeground) => {
            default_fg
        }
        Color::Named(NamedColor::Background) => default_bg,
        Color::Named(named) => named_color(named),
        Color::Indexed(index) => indexed_color(index),
    }
}

/// The "Tango" 16-color ANSI palette — the GNOME/VTE default that
/// Terminator itself ships with, not the harsh saturated-primary palette
/// (pure 255/0/0 red, 0/255/0 green, 0/0/255 blue) that early terminals
/// used. Values match Terminator's/GNOME Terminal's default profile.
fn named_color(named: NamedColor) -> Rgb {
    let rgb = |r: u8, g: u8, b: u8| Rgb { r, g, b };
    match named {
        NamedColor::Black => rgb(0x2e, 0x34, 0x36),
        NamedColor::Red => rgb(0xcc, 0x00, 0x00),
        NamedColor::Green => rgb(0x4e, 0x9a, 0x06),
        NamedColor::Yellow => rgb(0xc4, 0xa0, 0x00),
        NamedColor::Blue => rgb(0x34, 0x65, 0xa4),
        NamedColor::Magenta => rgb(0x75, 0x50, 0x7b),
        NamedColor::Cyan => rgb(0x06, 0x98, 0x9a),
        NamedColor::White => rgb(0xd3, 0xd7, 0xcf),
        NamedColor::BrightBlack => rgb(0x55, 0x57, 0x53),
        NamedColor::BrightRed => rgb(0xef, 0x29, 0x29),
        NamedColor::BrightGreen => rgb(0x8a, 0xe2, 0x34),
        NamedColor::BrightYellow => rgb(0xfc, 0xe9, 0x4f),
        NamedColor::BrightBlue => rgb(0x72, 0x9f, 0xcf),
        NamedColor::BrightMagenta => rgb(0xad, 0x7f, 0xa8),
        NamedColor::BrightCyan => rgb(0x34, 0xe2, 0xe2),
        NamedColor::BrightWhite => rgb(0xee, 0xee, 0xec),
        NamedColor::Foreground | NamedColor::BrightForeground => rgb(0xd3, 0xd7, 0xcf),
        NamedColor::Background => rgb(0x00, 0x00, 0x00),
        NamedColor::Cursor => rgb(0xd3, 0xd7, 0xcf),
        NamedColor::DimBlack => rgb(0x00, 0x00, 0x00),
        NamedColor::DimRed => rgb(0x66, 0x00, 0x00),
        NamedColor::DimGreen => rgb(0x27, 0x4d, 0x03),
        NamedColor::DimYellow => rgb(0x62, 0x50, 0x00),
        NamedColor::DimBlue => rgb(0x1a, 0x32, 0x52),
        NamedColor::DimMagenta => rgb(0x3a, 0x28, 0x3d),
        NamedColor::DimCyan => rgb(0x03, 0x4c, 0x4d),
        NamedColor::DimWhite => rgb(0x69, 0x6b, 0x67),
        NamedColor::DimForeground => rgb(0x69, 0x6b, 0x67),
    }
}

/// Standard xterm 256-color cube/grayscale resolution for indices 16..=255;
/// indices 0..16 fall back to the same table as the named ANSI colors.
fn indexed_color(index: u8) -> Rgb {
    match index {
        0..=15 => named_color(named_color_for_index(index)),
        16..=231 => {
            let i = index - 16;
            let r = i / 36;
            let g = (i / 6) % 6;
            let b = i % 6;
            let level = |c: u8| if c == 0 { 0 } else { c * 40 + 55 };
            Rgb {
                r: level(r),
                g: level(g),
                b: level(b),
            }
        }
        232..=255 => {
            let level = (index - 232) * 10 + 8;
            Rgb {
                r: level,
                g: level,
                b: level,
            }
        }
    }
}

fn named_color_for_index(index: u8) -> NamedColor {
    match index {
        0 => NamedColor::Black,
        1 => NamedColor::Red,
        2 => NamedColor::Green,
        3 => NamedColor::Yellow,
        4 => NamedColor::Blue,
        5 => NamedColor::Magenta,
        6 => NamedColor::Cyan,
        7 => NamedColor::White,
        8 => NamedColor::BrightBlack,
        9 => NamedColor::BrightRed,
        10 => NamedColor::BrightGreen,
        11 => NamedColor::BrightYellow,
        12 => NamedColor::BrightBlue,
        13 => NamedColor::BrightMagenta,
        14 => NamedColor::BrightCyan,
        _ => NamedColor::BrightWhite,
    }
}

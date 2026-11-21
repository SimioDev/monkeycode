use std::path::PathBuf;
use std::time::{Duration, Instant};

use winit::application::ApplicationHandler;
use winit::event::{ElementState, MouseScrollDelta, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::keyboard::{Key, ModifiersState, NamedKey};
use winit::platform::modifier_supplement::KeyEventExtModifierSupplement;
use winit::window::{Window, WindowId};

use monkeycode_config::Config;
use monkeycode_pty::Pty;
use monkeycode_renderer::Renderer;
use monkeycode_vt::{Cell, Scroll, Vt};

/// Caps how many PTY read chunks we drain per frame tick. `Pty::read` is
/// non-blocking, so without a cap a command that floods output (`yes`,
/// `cat` on a huge file) would pin this thread reading forever before a
/// frame ever gets a chance to render — this bounds that without needing
/// a channel/thread at all (see the M0 plan's backpressure Review Focus
/// item).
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

struct App {
    config: Config,
    window: Option<&'static Window>,
    renderer: Option<Renderer<'static>>,
    vt: Vt,
    pty: Pty,
    rows: u16,
    cols: u16,
    cell_size: (f32, f32),
    resize_dirty: bool,
    scroll_dirty: bool,
    modifiers: ModifiersState,
    scroll_accumulator: f64,
    scale_factor: f64,
}

impl App {
    fn new(config: Config) -> App {
        let cell_size = Renderer::measure_cell_size(&config.font_family, config.font_size);

        // Default starting grid before we have a real window size; the
        // first Resized event (always delivered before first draw on
        // winit/Wayland) corrects this to the window's actual size.
        let (rows, cols) = (24u16, 80u16);
        let pty = Pty::spawn(rows, cols).expect("failed to spawn shell in pty");
        let vt = Vt::new(
            rows,
            cols,
            config.colors.foreground,
            config.colors.background,
        );
        App {
            config,
            window: None,
            renderer: None,
            vt,
            pty,
            rows,
            cols,
            cell_size,
            resize_dirty: false,
            scroll_dirty: false,
            modifiers: ModifiersState::empty(),
            scroll_accumulator: 0.0,
            scale_factor: 1.0,
        }
    }

    fn pump_pty(&mut self) -> bool {
        let mut buf = [0u8; PTY_READ_CHUNK_SIZE];
        let mut dirty = false;
        for _ in 0..MAX_PTY_READS_PER_TICK {
            match self.pty.read(&mut buf) {
                Ok(0) => break, // child exited; nothing more to read right now
                Ok(n) => {
                    self.vt.feed(&buf[..n]);
                    dirty = true;
                }
                Err(_) => break, // WouldBlock (no data yet) or a real I/O error either way
            }
        }
        dirty
    }

    fn redraw(&mut self) {
        self.pump_pty();

        let Some(renderer) = self.renderer.as_mut() else {
            return;
        };

        let damage = self.vt.damaged_lines();
        let cursor = if self.vt.cursor_visible() {
            self.vt.cursor_position()
        } else {
            None
        };

        let mut cells: Vec<Cell> = Vec::with_capacity(self.rows as usize * self.cols as usize);
        for row in 0..self.rows {
            for col in 0..self.cols {
                cells.push(self.vt.cell(row, col));
            }
        }
        let needs_retry = renderer.render(&cells, self.rows, self.cols, cursor, damage);
        self.vt.reset_damage();
        if needs_retry
            && let Some(window) = self.window.as_ref()
        {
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

        let (rows, cols) = size_to_grid(width, height, self.cell_size);
        if (rows, cols) != (self.rows, self.cols) {
            self.rows = rows;
            self.cols = cols;
            self.vt.resize(rows, cols);
            self.pty.resize(rows, cols);
        }
    }
}

impl ApplicationHandler for App {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.window.is_some() {
            return;
        }

        let window_attrs = Window::default_attributes()
            .with_title("MonkeyCode")
            .with_transparent(true);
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
                let lines =
                    accumulate_scroll_lines(&mut self.scroll_accumulator, delta, self.cell_size.1);
                if lines != 0 {
                    if self.vt.alt_screen_active() {
                        let bytes: &[u8] = if lines > 0 { b"\x1b[A" } else { b"\x1b[B" };
                        for _ in 0..lines.unsigned_abs() {
                            let _ = self.pty.write(bytes);
                        }
                    } else {
                        self.vt.scroll(Scroll::Delta(lines));
                        self.scroll_dirty = true;
                    }
                }
            }
            WindowEvent::KeyboardInput { event, .. } => {
                if event.state != ElementState::Pressed {
                    return;
                }
                if self.modifiers.shift_key()
                    && let Key::Named(named) = &event.logical_key
                    && let Some(scroll) = shift_scroll_shortcut(named)
                {
                    self.vt.scroll(scroll);
                    self.scroll_dirty = true;
                    return;
                }
                if let Some(bytes) = key_event_to_bytes(&event) {
                    if self.vt.is_scrolled_back() {
                        self.vt.scroll(Scroll::Bottom);
                        self.scroll_dirty = true;
                    }
                    let _ = self.pty.write(&bytes);
                }
            }
            _ => {}
        }
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        // Pump the PTY even when no window event arrived this tick, so
        // shell output shows up continuously rather than only on input.
        let pty_dirty = self.pump_pty();
        if self.pty.try_wait().is_some() {
            event_loop.exit();
            return;
        }
        let resize_dirty = std::mem::take(&mut self.resize_dirty);
        let scroll_dirty = std::mem::take(&mut self.scroll_dirty);
        if (pty_dirty || resize_dirty || scroll_dirty)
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

    let mut app = App::new(config);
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
}

use std::path::PathBuf;

use winit::application::ApplicationHandler;
use winit::event::{ElementState, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::keyboard::{Key, NamedKey};
use winit::window::{Window, WindowId};

use monkeycode_config::Config;
use monkeycode_pty::Pty;
use monkeycode_renderer::Renderer;
use monkeycode_vt::{Cell, Vt};

/// Caps how many PTY read chunks we drain per frame tick. `Pty::read` is
/// non-blocking, so without a cap a command that floods output (`yes`,
/// `cat` on a huge file) would pin this thread reading forever before a
/// frame ever gets a chance to render — this bounds that without needing
/// a channel/thread at all (see `docs/.../design.md`'s backpressure
/// Review Focus item).
const MAX_PTY_READS_PER_TICK: usize = 64;
const PTY_READ_CHUNK_SIZE: usize = 4096;

/// Rough monospace cell metrics used only to turn a window's pixel size
/// into a terminal row/column count. Not tied to the renderer's actual
/// glyph metrics yet — good enough for M0, revisited once real font
/// metrics are threaded through.
fn cell_size_px(font_size: f32) -> (f32, f32) {
    (font_size * 0.6, font_size * 1.25)
}

fn size_to_grid(width: u32, height: u32, font_size: f32) -> (u16, u16) {
    let (cell_w, cell_h) = cell_size_px(font_size);
    let cols = ((width as f32 / cell_w).floor() as u16).max(1);
    let rows = ((height as f32 / cell_h).floor() as u16).max(1);
    (rows, cols)
}

struct App {
    config: Config,
    window: Option<&'static Window>,
    renderer: Option<Renderer<'static>>,
    vt: Vt,
    pty: Pty,
    rows: u16,
    cols: u16,
}

impl App {
    fn new(config: Config) -> App {
        // Default starting grid before we have a real window size; the
        // first Resized event (always delivered before first draw on
        // winit/Wayland) corrects this to the window's actual size.
        let (rows, cols) = (24u16, 80u16);
        let pty = Pty::spawn(rows, cols).expect("failed to spawn shell in pty");
        let vt = Vt::new(rows, cols);
        App {
            config,
            window: None,
            renderer: None,
            vt,
            pty,
            rows,
            cols,
        }
    }

    fn pump_pty(&mut self) {
        let mut buf = [0u8; PTY_READ_CHUNK_SIZE];
        for _ in 0..MAX_PTY_READS_PER_TICK {
            match self.pty.read(&mut buf) {
                Ok(0) => break, // child exited; nothing more to read right now
                Ok(n) => self.vt.feed(&buf[..n]),
                Err(_) => break, // WouldBlock (no data yet) or a real I/O error either way
            }
        }
    }

    fn redraw(&mut self) {
        self.pump_pty();

        let Some(renderer) = self.renderer.as_mut() else {
            return;
        };

        let mut cells: Vec<Cell> = Vec::with_capacity(self.rows as usize * self.cols as usize);
        for row in 0..self.rows {
            for col in 0..self.cols {
                cells.push(self.vt.cell(row, col));
            }
        }
        renderer.render(&cells, self.rows, self.cols);

        if let Some(window) = self.window.as_ref() {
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

        let (rows, cols) = size_to_grid(width, height, self.config.font_size);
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

        let window_attrs = Window::default_attributes().with_title("MonkeyCode");
        let window = event_loop
            .create_window(window_attrs)
            .expect("failed to create window");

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

        match Renderer::new(window, &self.config) {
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
            WindowEvent::KeyboardInput { event, .. } => {
                if event.state != ElementState::Pressed {
                    return;
                }
                match &event.logical_key {
                    Key::Named(NamedKey::Enter) => {
                        let _ = self.pty.write(b"\r");
                    }
                    Key::Named(NamedKey::Backspace) => {
                        let _ = self.pty.write(&[0x7f]);
                    }
                    Key::Named(NamedKey::Tab) => {
                        let _ = self.pty.write(b"\t");
                    }
                    _ => {
                        if let Some(text) = event.text.as_ref() {
                            let _ = self.pty.write(text.as_bytes());
                        }
                    }
                }
            }
            _ => {}
        }
    }

    fn about_to_wait(&mut self, _event_loop: &ActiveEventLoop) {
        // Pump the PTY even when no window event arrived this tick, so
        // shell output shows up continuously rather than only on input.
        self.pump_pty();
        if let Some(window) = self.window.as_ref() {
            window.request_redraw();
        }
    }
}

fn main() {
    let config_path = std::env::var_os("MONKEYCODE_CONFIG")
        .map(PathBuf::from)
        .unwrap_or_else(|| dirs_config_path().unwrap_or_else(|| PathBuf::from("monkeycode.toml")));
    let config = Config::load_or_default(&config_path);

    let event_loop = EventLoop::new().expect("failed to create event loop");
    event_loop.set_control_flow(ControlFlow::Poll);

    let mut app = App::new(config);
    event_loop.run_app(&mut app).expect("event loop failed");
}

fn dirs_config_path() -> Option<PathBuf> {
    let home = std::env::var_os("HOME")?;
    Some(PathBuf::from(home).join(".config/monkeycode/monkeycode.toml"))
}

use std::io;
use std::path::Path;
use std::time::Instant;

use monkeyshell_config::Config;
use monkeyshell_pty::Pty;
use monkeyshell_renderer::Renderer;
use monkeyshell_vt::{AgentStatus, Vt};

use crate::layout::{PaneId, SplitNode};

pub struct Pane {
    pub vt: Vt,
    pub pty: Pty,
    pub rows: u16,
    pub cols: u16,
    pub font_size: f32,
    pub cell_size: (f32, f32),
    pub font_zoom_accumulator: f64,
    pub scroll_accumulator: f64,
    pub autoscroll_accumulator: f64,
    pub mouse_button_down: bool,
    pub broadcast_group_member: bool,
    pub custom_title: Option<String>,
    pub sync_update_was_held: bool,
    pub reporting_mouse_button: Option<u16>,
    pub last_reported_mouse_cell: Option<(u16, u16)>,
    pub last_click: Option<(Instant, f64, f64, u8)>,
    pub bell_flash_started: Option<Instant>,
    pub last_notified_agent_status: AgentStatus,
    pub external_input_flash_started: Option<Instant>,
    pub pending_write: Vec<u8>,
}

const PENDING_WRITE_CAP: usize = 64 * 1024 * 1024;

impl Pane {
    pub fn spawn(rows: u16, cols: u16, config: &Config) -> io::Result<Pane> {
        Pane::spawn_in(rows, cols, config, None)
    }

    pub fn spawn_in(rows: u16, cols: u16, config: &Config, cwd: Option<&Path>) -> io::Result<Pane> {
        let pty = Pty::spawn_in_dir(rows, cols, cwd)?;
        let vt = Vt::new(rows, cols, config.colors.foreground, config.colors.background);
        let cell_size = Renderer::measure_cell_size(&config.font_family, config.font_size);
        Ok(Pane {
            vt,
            pty,
            rows,
            cols,
            font_size: config.font_size,
            cell_size,
            font_zoom_accumulator: 0.0,
            scroll_accumulator: 0.0,
            autoscroll_accumulator: 0.0,
            mouse_button_down: false,
            broadcast_group_member: false,
            custom_title: None,
            sync_update_was_held: false,
            reporting_mouse_button: None,
            last_reported_mouse_cell: None,
            last_click: None,
            bell_flash_started: None,
            last_notified_agent_status: AgentStatus::default(),
            external_input_flash_started: None,
            pending_write: Vec::new(),
        })
    }

    /// Queues `bytes` for the pty, writing as much as the kernel currently
    /// accepts without blocking. A paste (or any other large write) that
    /// outruns the pty's buffer — the child isn't reading fast enough —
    /// keeps the remainder queued instead of silently dropping it;
    /// `flush_pending_write` (called every tick from `pump_pty`) drains it
    /// as the child catches up. Bounded so a child that never drains at all
    /// can't grow this without limit.
    pub fn queue_write(&mut self, bytes: &[u8]) {
        if bytes.is_empty() {
            return;
        }
        if self.pending_write.is_empty() {
            match self.pty.write(bytes) {
                Ok(n) if n < bytes.len() => self.queue_remainder(&bytes[n..]),
                Ok(_) => {}
                Err(_) => {}
            }
        } else {
            self.queue_remainder(bytes);
        }
    }

    fn queue_remainder(&mut self, bytes: &[u8]) {
        let room = PENDING_WRITE_CAP.saturating_sub(self.pending_write.len());
        let take = bytes.len().min(room);
        self.pending_write.extend_from_slice(&bytes[..take]);
    }

    pub fn flush_pending_write(&mut self) {
        if self.pending_write.is_empty() {
            return;
        }
        match self.pty.write(&self.pending_write) {
            Ok(n) => {
                self.pending_write.drain(..n);
            }
            Err(_) => {
                self.pending_write.clear();
            }
        }
    }
}

pub struct Tab {
    pub name: String,
    pub custom_name: bool,
    pub root: SplitNode,
    pub panes: Vec<PaneId>,
    pub focused: PaneId,
    pub zoomed: Option<PaneId>,
}

impl Tab {
    pub fn single_pane(name: impl Into<String>, pane_id: PaneId) -> Tab {
        Tab {
            name: name.into(),
            custom_name: false,
            root: SplitNode::Leaf(pane_id),
            panes: vec![pane_id],
            focused: pane_id,
            zoomed: None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spawn_creates_a_pane_with_a_live_pty_and_matching_grid_size() {
        let config = Config::default();
        let mut pane = Pane::spawn(24, 80, &config).expect("spawning a real shell should succeed");
        assert_eq!(pane.rows, 24);
        assert_eq!(pane.cols, 80);
        assert!(!pane.mouse_button_down);
        assert_eq!(pane.last_click, None);
        assert_eq!(pane.bell_flash_started, None);
        assert_eq!(pane.last_notified_agent_status, AgentStatus::Idle);
        assert_eq!(pane.external_input_flash_started, None);

        pane.pty.write(b"echo monkeyshell_session_test\n").expect("pty should accept input");
        let mut buf = [0u8; 4096];
        let _ = pane.pty.read(&mut buf);
    }

    #[test]
    fn queue_write_writes_immediately_when_the_pty_is_not_backed_up() {
        let config = Config::default();
        let mut pane = Pane::spawn(24, 80, &config).expect("spawning a real shell should succeed");

        pane.queue_write(b"echo monkeyshell_queue_write_test\n");

        assert!(pane.pending_write.is_empty(), "a small write should never need queuing");
    }

    #[test]
    fn queue_write_keeps_the_remainder_queued_under_real_backpressure_and_drains_once_read() {
        let config = Config::default();
        let mut pane = Pane::spawn(24, 80, &config).expect("spawning a real shell should succeed");

        let chunk = vec![b'a'; 1024 * 1024];
        let fill_deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while pane.pending_write.is_empty() && std::time::Instant::now() < fill_deadline {
            pane.queue_write(&chunk);
        }
        assert!(
            !pane.pending_write.is_empty(),
            "expected the real pty's buffer to back up and queue a remainder within the deadline"
        );

        let drain_deadline = std::time::Instant::now() + std::time::Duration::from_secs(15);
        let mut buf = [0u8; 65536];
        while !pane.pending_write.is_empty() && std::time::Instant::now() < drain_deadline {
            let _ = pane.pty.read(&mut buf);
            pane.flush_pending_write();
        }
        assert!(
            pane.pending_write.is_empty(),
            "expected the queued remainder to fully drain once the real pty keeps getting read, \
             instead of staying stuck forever"
        );
    }

    #[test]
    fn spawn_in_starts_the_pane_in_the_requested_directory() {
        let config = Config::default();
        let dir = std::env::temp_dir();
        let canonical = std::fs::canonicalize(&dir).unwrap_or_else(|_| dir.clone());
        let marker = format!("monkeyshell-pane-cwd-{}", canonical.display());
        let mut pane = Pane::spawn_in(24, 80, &config, Some(dir.as_path()))
            .expect("spawning a real shell should succeed");

        pane.pty.write(b"echo monkeyshell-pane-cwd-$(pwd)\n").expect("pty should accept input");
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(8);
        let mut out = Vec::new();
        let mut buf = [0u8; 4096];
        while std::time::Instant::now() < deadline && !String::from_utf8_lossy(&out).contains(&marker)
        {
            if let Ok(n) = pane.pty.read(&mut buf) {
                out.extend_from_slice(&buf[..n]);
            }
        }
        assert!(
            String::from_utf8_lossy(&out).contains(&marker),
            "expected pane cwd to be {canonical:?}"
        );
    }

    #[test]
    fn single_pane_builds_a_tab_whose_root_is_a_leaf_focused_on_that_pane() {
        let pane_id = PaneId::new(7);
        let tab = Tab::single_pane("1", pane_id);
        assert_eq!(tab.name, "1");
        assert_eq!(tab.root, SplitNode::Leaf(pane_id));
        assert_eq!(tab.panes, vec![pane_id]);
        assert_eq!(tab.focused, pane_id);
        assert_eq!(tab.zoomed, None);
    }
}

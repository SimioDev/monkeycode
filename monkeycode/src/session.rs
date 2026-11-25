use std::io;
use std::path::Path;
use std::time::Instant;

use monkeycode_config::Config;
use monkeycode_pty::Pty;
use monkeycode_renderer::Renderer;
use monkeycode_vt::{AgentStatus, Vt};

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
    pub sync_update_was_held: bool,
    pub reporting_mouse_button: Option<u16>,
    pub last_reported_mouse_cell: Option<(u16, u16)>,
    pub last_click: Option<(Instant, f64, f64, u8)>,
    pub bell_flash_started: Option<Instant>,
    pub last_notified_agent_status: AgentStatus,
    pub external_input_flash_started: Option<Instant>,
}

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
            sync_update_was_held: false,
            reporting_mouse_button: None,
            last_reported_mouse_cell: None,
            last_click: None,
            bell_flash_started: None,
            last_notified_agent_status: AgentStatus::default(),
            external_input_flash_started: None,
        })
    }
}

pub struct Tab {
    pub name: String,
    pub root: SplitNode,
    pub panes: Vec<PaneId>,
    pub focused: PaneId,
    pub zoomed: Option<PaneId>,
}

impl Tab {
    pub fn single_pane(name: impl Into<String>, pane_id: PaneId) -> Tab {
        Tab {
            name: name.into(),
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

        pane.pty.write(b"echo monkeycode_session_test\n").expect("pty should accept input");
        let mut buf = [0u8; 4096];
        let _ = pane.pty.read(&mut buf);
    }

    #[test]
    fn spawn_in_starts_the_pane_in_the_requested_directory() {
        let config = Config::default();
        let dir = std::env::temp_dir();
        let canonical = std::fs::canonicalize(&dir).unwrap_or_else(|_| dir.clone());
        let marker = format!("monkeycode-pane-cwd-{}", canonical.display());
        let mut pane = Pane::spawn_in(24, 80, &config, Some(dir.as_path()))
            .expect("spawning a real shell should succeed");

        pane.pty.write(b"echo monkeycode-pane-cwd-$(pwd)\n").expect("pty should accept input");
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

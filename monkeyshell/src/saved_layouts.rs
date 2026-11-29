use std::collections::HashMap;
use std::io;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use monkeyshell_config::Config;

use crate::layout::{Orientation, PaneId, SplitNode};
use crate::session::{Pane, Tab};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SavedOrientation {
    Horizontal,
    Vertical,
}

impl From<Orientation> for SavedOrientation {
    fn from(value: Orientation) -> Self {
        match value {
            Orientation::Horizontal => SavedOrientation::Horizontal,
            Orientation::Vertical => SavedOrientation::Vertical,
        }
    }
}

impl From<SavedOrientation> for Orientation {
    fn from(value: SavedOrientation) -> Self {
        match value {
            SavedOrientation::Horizontal => Orientation::Horizontal,
            SavedOrientation::Vertical => Orientation::Vertical,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum SavedNode {
    Leaf {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        cwd: Option<String>,
    },
    Split {
        orientation: SavedOrientation,
        children: Vec<SavedChild>,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SavedChild {
    pub ratio: f32,
    pub node: SavedNode,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SavedTab {
    pub name: String,
    #[serde(default)]
    pub custom_name: bool,
    pub root: SavedNode,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SavedLayout {
    pub name: String,
    pub tabs: Vec<SavedTab>,
}

fn capture_node<F: Fn(PaneId) -> Option<String>>(node: &SplitNode, pane_cwd: &F) -> SavedNode {
    match node {
        SplitNode::Leaf(id) => SavedNode::Leaf { cwd: pane_cwd(*id) },
        SplitNode::Split { orientation, children } => SavedNode::Split {
            orientation: (*orientation).into(),
            children: children
                .iter()
                .map(|(child, ratio)| SavedChild { ratio: *ratio, node: capture_node(child, pane_cwd) })
                .collect(),
        },
    }
}

pub fn capture_tab<F: Fn(PaneId) -> Option<String>>(tab: &Tab, pane_cwd: &F) -> SavedTab {
    SavedTab { name: tab.name.clone(), custom_name: tab.custom_name, root: capture_node(&tab.root, pane_cwd) }
}

pub fn capture_layout<F: Fn(PaneId) -> Option<String>>(
    name: impl Into<String>,
    tabs: &[Tab],
    pane_cwd: &F,
) -> SavedLayout {
    SavedLayout {
        name: name.into(),
        tabs: tabs.iter().map(|tab| capture_tab(tab, pane_cwd)).collect(),
    }
}

fn spawn_node(
    node: &SavedNode,
    rows: u16,
    cols: u16,
    config: &Config,
    next_pane_id: &mut u64,
    panes: &mut HashMap<PaneId, Pane>,
) -> io::Result<SplitNode> {
    match node {
        SavedNode::Leaf { cwd } => {
            let cwd_path = cwd.as_deref().map(Path::new);
            let pane = Pane::spawn_in(rows, cols, config, cwd_path)?;
            *next_pane_id += 1;
            let id = PaneId::new(*next_pane_id);
            panes.insert(id, pane);
            Ok(SplitNode::Leaf(id))
        }
        SavedNode::Split { orientation, children } => {
            let mut built = Vec::with_capacity(children.len());
            for child in children {
                let child_node = spawn_node(&child.node, rows, cols, config, next_pane_id, panes)?;
                built.push((child_node, child.ratio));
            }
            Ok(SplitNode::Split { orientation: (*orientation).into(), children: built })
        }
    }
}

pub fn spawn_tab(
    saved: &SavedTab,
    rows: u16,
    cols: u16,
    config: &Config,
    next_pane_id: &mut u64,
    panes: &mut HashMap<PaneId, Pane>,
) -> io::Result<Tab> {
    let root = spawn_node(&saved.root, rows, cols, config, next_pane_id, panes)?;
    let pane_ids = root.panes();
    let Some(&focused) = pane_ids.first() else {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "saved layout has a split node with no leaf panes",
        ));
    };
    Ok(Tab { name: saved.name.clone(), custom_name: saved.custom_name, root, panes: pane_ids, focused, zoomed: None })
}

fn sanitize_file_stem(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .map(|c| if c.is_alphanumeric() || c == '-' || c == '_' || c == ' ' { c } else { '_' })
        .collect();
    let trimmed = cleaned.trim();
    if trimmed.is_empty() {
        "layout".to_string()
    } else {
        trimmed.to_string()
    }
}

pub fn layout_path(dir: &Path, name: &str) -> PathBuf {
    dir.join(format!("{}.toml", sanitize_file_stem(name)))
}

pub fn save_layout(dir: &Path, layout: &SavedLayout) -> io::Result<()> {
    let text = toml::to_string_pretty(layout)
        .map_err(|err| io::Error::new(io::ErrorKind::InvalidData, err))?;

    std::fs::create_dir_all(dir)?;
    let path = layout_path(dir, &layout.name);
    let file_name = path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| "layout.toml".to_string());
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
    std::fs::rename(&tmp_path, &path)
}

pub fn list_layout_names(dir: &Path) -> Vec<String> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut names: Vec<String> = entries
        .filter_map(|entry| entry.ok())
        .filter_map(|entry| {
            let path = entry.path();
            if path.extension().and_then(|ext| ext.to_str()) != Some("toml") {
                return None;
            }
            let text = std::fs::read_to_string(&path).ok()?;
            let layout: SavedLayout = toml::from_str(&text).ok()?;
            Some(layout.name)
        })
        .collect();
    names.sort();
    names
}

pub fn load_layout(dir: &Path, name: &str) -> io::Result<SavedLayout> {
    let path = layout_path(dir, name);
    let text = std::fs::read_to_string(&path)?;
    toml::from_str(&text).map_err(|err| io::Error::new(io::ErrorKind::InvalidData, err))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::Orientation;

    fn cwd_lookup(map: &HashMap<PaneId, String>) -> impl Fn(PaneId) -> Option<String> + '_ {
        move |id| map.get(&id).cloned()
    }

    #[test]
    fn capture_and_round_trip_toml_for_a_single_leaf_tab() {
        let tab = Tab::single_pane("1", PaneId::new(0));
        let mut cwds = HashMap::new();
        cwds.insert(PaneId::new(0), "/home/nestor".to_string());

        let layout = capture_layout("my-layout", std::slice::from_ref(&tab), &cwd_lookup(&cwds));
        assert_eq!(layout.name, "my-layout");
        assert_eq!(layout.tabs.len(), 1);
        assert_eq!(layout.tabs[0].root, SavedNode::Leaf { cwd: Some("/home/nestor".to_string()) });

        let text = toml::to_string_pretty(&layout).expect("serialize");
        let round_tripped: SavedLayout = toml::from_str(&text).expect("deserialize");
        assert_eq!(round_tripped, layout);
    }

    #[test]
    fn capture_and_round_trip_toml_for_a_nested_split_tab() {
        let mut tab = Tab::single_pane("1", PaneId::new(0));
        assert!(tab.root.split(PaneId::new(0), Orientation::Vertical, PaneId::new(1)));
        assert!(tab.root.split(PaneId::new(1), Orientation::Horizontal, PaneId::new(2)));

        let mut cwds = HashMap::new();
        cwds.insert(PaneId::new(0), "/a".to_string());
        cwds.insert(PaneId::new(2), "/b".to_string());

        let layout = capture_layout("nested", std::slice::from_ref(&tab), &cwd_lookup(&cwds));
        let text = toml::to_string_pretty(&layout).expect("serialize");
        let round_tripped: SavedLayout = toml::from_str(&text).expect("deserialize");
        assert_eq!(round_tripped, layout);

        let SavedNode::Split { children, .. } = &layout.tabs[0].root else {
            panic!("expected a split root");
        };
        assert_eq!(children.len(), 2);
    }

    #[test]
    fn capture_leaves_cwd_none_when_no_pane_has_recorded_one() {
        let tab = Tab::single_pane("1", PaneId::new(0));
        let cwds: HashMap<PaneId, String> = HashMap::new();
        let layout = capture_layout("no-cwd", std::slice::from_ref(&tab), &cwd_lookup(&cwds));
        assert_eq!(layout.tabs[0].root, SavedNode::Leaf { cwd: None });
    }

    #[test]
    fn save_and_load_round_trips_through_disk() {
        let dir =
            std::env::temp_dir().join(format!("monkeyshell-layout-test-{}", std::process::id()));
        let tab = Tab::single_pane("1", PaneId::new(0));
        let mut cwds = HashMap::new();
        cwds.insert(PaneId::new(0), "/tmp".to_string());
        let layout = capture_layout("disk-test", std::slice::from_ref(&tab), &cwd_lookup(&cwds));

        save_layout(&dir, &layout).expect("save should succeed");
        let names = list_layout_names(&dir);
        assert!(names.contains(&"disk-test".to_string()));

        let loaded = load_layout(&dir, "disk-test").expect("load should succeed");
        assert_eq!(loaded, layout);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn list_layout_names_on_a_missing_directory_returns_empty_instead_of_erroring() {
        let dir = std::env::temp_dir().join("monkeyshell-layout-dir-that-does-not-exist");
        assert_eq!(list_layout_names(&dir), Vec::<String>::new());
    }

    #[test]
    fn load_layout_on_a_missing_file_returns_an_error_instead_of_panicking() {
        let dir = std::env::temp_dir().join("monkeyshell-layout-dir-that-does-not-exist");
        assert!(load_layout(&dir, "nope").is_err());
    }

    #[test]
    fn spawn_node_for_a_leaf_with_an_invalid_cwd_falls_back_instead_of_failing() {
        let config = Config::default();
        let saved = SavedNode::Leaf { cwd: Some("/this/path/does/not/exist/monkeyshell".to_string()) };
        let mut next_pane_id = 0u64;
        let mut panes = HashMap::new();

        let node = spawn_node(&saved, 24, 80, &config, &mut next_pane_id, &mut panes)
            .expect("spawning with an invalid cwd must fall back, not fail");
        assert_eq!(panes.len(), 1);
        assert!(matches!(node, SplitNode::Leaf(_)));
    }

    #[test]
    fn a_saved_tab_without_the_custom_name_field_loads_as_automatic() {
        let toml_text = "name = \"old\"\n[root]\nkind = \"leaf\"\n";
        let saved: SavedTab = toml::from_str(toml_text).expect("older layouts must still load");
        assert!(!saved.custom_name);
    }

    #[test]
    fn spawn_tab_for_a_nested_split_creates_one_pane_per_leaf() {
        let config = Config::default();
        let saved = SavedTab {
            name: "restored".to_string(),
            custom_name: false,
            root: SavedNode::Split {
                orientation: SavedOrientation::Vertical,
                children: vec![
                    SavedChild { ratio: 0.5, node: SavedNode::Leaf { cwd: None } },
                    SavedChild { ratio: 0.5, node: SavedNode::Leaf { cwd: None } },
                ],
            },
        };
        let mut next_pane_id = 0u64;
        let mut panes = HashMap::new();

        let tab = spawn_tab(&saved, 24, 80, &config, &mut next_pane_id, &mut panes)
            .expect("spawning a nested split should succeed");
        assert_eq!(tab.name, "restored");
        assert_eq!(tab.panes.len(), 2);
        assert_eq!(panes.len(), 2);
    }

    #[test]
    fn spawn_tab_for_a_split_with_no_children_returns_an_error_instead_of_panicking() {
        let config = Config::default();
        let saved = SavedTab {
            name: "broken".to_string(),
            custom_name: false,
            root: SavedNode::Split { orientation: SavedOrientation::Vertical, children: vec![] },
        };
        let mut next_pane_id = 0u64;
        let mut panes = HashMap::new();

        let result = spawn_tab(&saved, 24, 80, &config, &mut next_pane_id, &mut panes);
        assert!(result.is_err());
    }

    #[test]
    fn sanitize_file_stem_never_produces_an_empty_name() {
        assert_eq!(sanitize_file_stem(""), "layout");
        assert_eq!(sanitize_file_stem("   "), "layout");
    }

    #[test]
    fn sanitize_file_stem_strips_path_separators_and_dots() {
        let stem = sanitize_file_stem("../../etc/passwd");
        assert!(!stem.contains('/'));
        assert!(!stem.contains('.'));
        assert!(!stem.is_empty());
    }
}

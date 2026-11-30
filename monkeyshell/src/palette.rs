use super::*;

pub(crate) const VISIBLE_ROWS: usize = 10;

const CONSECUTIVE_BONUS: i32 = 6;
const WORD_START_BONUS: i32 = 8;
const MATCH_BASE: i32 = 2;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum PaletteCommand {
    Action(KeyAction),
    Plugin { plugin_id: String, action_id: String },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PaletteEntry {
    pub(crate) label: String,
    pub(crate) shortcut: Option<String>,
    pub(crate) command: PaletteCommand,
}

fn fold(text: &str) -> Vec<char> {
    text.chars().flat_map(char::to_lowercase).collect()
}

pub(crate) fn fuzzy_score(query: &str, candidate: &str) -> Option<i32> {
    let query = fold(query.trim());
    if query.is_empty() {
        return Some(0);
    }
    let candidate = fold(candidate);
    if query.len() > candidate.len() {
        return None;
    }
    let word_start = |i: usize| i == 0 || !candidate[i - 1].is_alphanumeric();
    let mut previous: Vec<Option<i32>> = Vec::new();
    for (j, &wanted) in query.iter().enumerate() {
        let mut current: Vec<Option<i32>> = vec![None; candidate.len()];
        for (i, &c) in candidate.iter().enumerate() {
            if c != wanted {
                continue;
            }
            let bonus = MATCH_BASE + if word_start(i) { WORD_START_BONUS } else { 0 };
            let lead = if j == 0 {
                Some(-(i.min(20) as i32))
            } else {
                (0..i)
                    .filter_map(|k| {
                        previous[k].map(|score| {
                            if k + 1 == i {
                                score + CONSECUTIVE_BONUS
                            } else {
                                score - ((i - k - 1).min(10) as i32)
                            }
                        })
                    })
                    .max()
            };
            current[i] = lead.map(|value| value + bonus);
        }
        previous = current;
    }
    previous.into_iter().flatten().max()
}

pub(crate) fn filter_entries(entries: &[PaletteEntry], query: &str) -> Vec<usize> {
    let mut scored: Vec<(usize, i32)> = entries
        .iter()
        .enumerate()
        .filter_map(|(index, entry)| fuzzy_score(query, &entry.label).map(|score| (index, score)))
        .collect();
    scored.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
    scored.into_iter().map(|(index, _)| index).collect()
}

impl App {
    pub(crate) fn build_palette_entries(&self) -> Vec<PaletteEntry> {
        let mut entries: Vec<PaletteEntry> = KeyAction::ALL
            .into_iter()
            .filter(|action| *action != KeyAction::OpenPalette)
            .map(|action| PaletteEntry {
                label: action.label().to_string(),
                shortcut: Some(self.config.keybindings.get(action).format()),
                command: PaletteCommand::Action(action),
            })
            .collect();
        entries.extend(self.plugin_menu_entries().into_iter().map(|entry| PaletteEntry {
            label: format!("Plugin: {}", entry.label),
            shortcut: None,
            command: PaletteCommand::Plugin {
                plugin_id: entry.plugin_id,
                action_id: entry.action_id,
            },
        }));
        entries
    }

    pub(crate) fn another_modal_is_open(&self) -> bool {
        self.preferences_open
            || self.search_open
            || self.tab_rename_open
            || self.pending_close.is_some()
            || self.claude_open
            || self.changes_open
    }

    pub(crate) fn open_palette(&mut self) {
        if self.palette_open || self.another_modal_is_open() {
            return;
        }
        self.context_menu = None;
        self.context_menu_dirty = true;
        self.palette_entries = self.build_palette_entries();
        self.palette_query.clear();
        self.palette_selected = 0;
        self.palette_request_focus = true;
        self.palette_pending_action = None;
        self.palette_open = true;
        self.palette_dirty = true;
    }

    pub(crate) fn close_palette(&mut self) {
        self.palette_open = false;
        self.palette_dirty = true;
        self.palette_query.clear();
        self.palette_selected = 0;
        self.palette_entries.clear();
    }

    pub(crate) fn palette_matches(&self) -> Vec<usize> {
        filter_entries(&self.palette_entries, &self.palette_query)
    }

    pub(crate) fn clamp_palette_selection(&mut self) {
        let count = self.palette_matches().len();
        self.palette_selected = self.palette_selected.min(count.saturating_sub(1));
    }

    pub(crate) fn set_palette_query(&mut self, query: &str) {
        self.palette_query = query.to_string();
        self.palette_selected = 0;
        self.clamp_palette_selection();
    }

    pub(crate) fn execute_palette_entry(&mut self, index: usize) {
        let Some(entry) = self.palette_entries.get(index).cloned() else {
            self.close_palette();
            return;
        };
        self.close_palette();
        match entry.command {
            PaletteCommand::Action(action) => self.palette_pending_action = Some(action),
            PaletteCommand::Plugin { plugin_id, action_id } => self.run_plugin_action(&plugin_id, &action_id),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;
    use std::time::{Duration, Instant};

    fn unique_dir(tag: &str) -> PathBuf {
        let nanos = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
        let dir = std::env::temp_dir().join(format!("monkeyshell-palette-{tag}-{nanos}"));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn app_in(tag: &str) -> (App, PathBuf) {
        let root = unique_dir(tag);
        (App::new(Config::default(), root.join("monkeyshell.toml")), root)
    }

    fn entry(label: &str) -> PaletteEntry {
        PaletteEntry {
            label: label.to_string(),
            shortcut: None,
            command: PaletteCommand::Action(KeyAction::NewTab),
        }
    }

    fn labels(entries: &[PaletteEntry], indices: &[usize]) -> Vec<String> {
        indices.iter().map(|&i| entries[i].label.clone()).collect()
    }

    fn install_demo_plugin(app: &mut App, root: &std::path::Path, script: &str) {
        let src = root.join("src-plugin");
        std::fs::create_dir_all(&src).unwrap();
        std::fs::write(
            src.join("plugin.toml"),
            "id = \"demo\"\nname = \"Demo\"\nversion = \"1.0.0\"\npermissions = []\n\n[[actions]]\nid = \"go\"\nlabel = \"Shout\"\ncommand = [\"./run.sh\"]\ninput = \"none\"\noutput = \"panel\"\n",
        )
        .unwrap();
        let script_path = src.join("run.sh");
        std::fs::write(&script_path, format!("#!/bin/sh\n{script}\n")).unwrap();
        std::fs::set_permissions(&script_path, std::fs::Permissions::from_mode(0o755)).unwrap();
        app.import_plugin(&src);
        app.confirm_pending_plugin();
        app.preferences_open = false;
    }

    #[test]
    fn an_empty_query_keeps_every_entry_in_its_original_order() {
        let entries = vec![entry("Zeta"), entry("Alpha"), entry("Mid")];
        assert_eq!(filter_entries(&entries, ""), vec![0, 1, 2]);
        assert_eq!(filter_entries(&entries, "   "), vec![0, 1, 2]);
    }

    #[test]
    fn a_query_with_no_subsequence_match_returns_nothing() {
        let entries = vec![entry("New tab"), entry("Close pane")];
        assert!(filter_entries(&entries, "zzz").is_empty());
        assert!(filter_entries(&entries, "tabs and more than the label has").is_empty());
    }

    #[test]
    fn matching_is_a_case_insensitive_subsequence() {
        let entries = vec![entry("Split vertical"), entry("Select all")];
        let hits = filter_entries(&entries, "SPLV");
        assert_eq!(labels(&entries, &hits), vec!["Split vertical"]);
    }

    #[test]
    fn consecutive_and_word_start_matches_rank_higher() {
        let entries = vec![entry("Toggle zoom"), entry("Zoom in"), entry("Rezoom helper")];
        let hits = filter_entries(&entries, "zoom");
        assert_eq!(labels(&entries, &hits)[0], "Zoom in");
        assert_eq!(hits.len(), 3);
        let first = fuzzy_score("zoom", "Zoom in").unwrap();
        let scattered = fuzzy_score("zoom", "Zxoxoxm").unwrap();
        assert!(first > scattered);
    }

    #[test]
    fn equal_scores_keep_the_original_order() {
        let entries = vec![entry("Tab one"), entry("Tab two"), entry("Tab six")];
        assert_eq!(filter_entries(&entries, "tab"), vec![0, 1, 2]);
    }

    #[test]
    fn accents_and_unicode_never_panic() {
        let entries = vec![entry("Cerrar pestaña"), entry("日本語のコマンド"), entry("İstanbul")];
        for query in ["ñ", "pestaña", "日本", "İ", "i̇", "ß", "🙂", "\u{0}", "é"] {
            let _ = filter_entries(&entries, query);
        }
        assert_eq!(labels(&entries, &filter_entries(&entries, "pestaña")), vec!["Cerrar pestaña"]);
        assert_eq!(labels(&entries, &filter_entries(&entries, "日本")), vec!["日本語のコマンド"]);
    }

    #[test]
    fn the_list_has_every_action_except_the_palette_itself_with_its_current_shortcut() {
        let (app, _root) = app_in("list");
        let entries = app.build_palette_entries();
        assert_eq!(entries.len(), KeyAction::ALL.len() - 1);
        assert!(!entries.iter().any(|e| e.command == PaletteCommand::Action(KeyAction::OpenPalette)));
        let new_tab = entries
            .iter()
            .find(|e| e.command == PaletteCommand::Action(KeyAction::NewTab))
            .unwrap();
        assert_eq!(new_tab.label, "New tab");
        assert_eq!(new_tab.shortcut.as_deref(), Some("ctrl+shift+t"));
    }

    #[test]
    fn enabled_plugin_actions_are_listed_and_disabled_ones_are_not() {
        let (mut app, root) = app_in("plugins");
        install_demo_plugin(&mut app, &root, "echo hi");
        let plugin_entry = |app: &App| {
            app.build_palette_entries().into_iter().find(|e| matches!(e.command, PaletteCommand::Plugin { .. }))
        };
        let found = plugin_entry(&app).expect("enabled plugin action is listed");
        assert_eq!(found.label, "Plugin: Shout");
        assert_eq!(found.shortcut, None);

        app.set_plugin_enabled("demo", false);
        assert!(plugin_entry(&app).is_none());
    }

    #[test]
    fn opening_and_closing_clear_the_filter_and_selection() {
        let (mut app, _root) = app_in("clear");
        app.open_palette();
        assert!(app.palette_open);
        assert!(app.palette_request_focus);
        assert!(!app.palette_entries.is_empty());
        app.set_palette_query("tab");
        app.palette_selected = 1;

        app.close_palette();
        assert!(!app.palette_open);
        assert!(app.palette_query.is_empty());
        assert_eq!(app.palette_selected, 0);

        app.palette_query = "stale".to_string();
        app.palette_selected = 3;
        app.open_palette();
        assert!(app.palette_query.is_empty());
        assert_eq!(app.palette_selected, 0);
    }

    #[test]
    fn opening_closes_the_context_menu() {
        let (mut app, _root) = app_in("ctx");
        app.context_menu = Some(ContextMenu {
            x: 10.0,
            y: 10.0,
            item_width: 100.0,
            item_height: 20.0,
            actions: vec![MenuAction::Paste],
            hovered: None,
            target_tab: None,
            link: None,
            plugin_entries: Vec::new(),
        });
        app.open_palette();
        assert!(app.context_menu.is_none());
        assert!(app.palette_open);
    }

    #[test]
    fn the_selection_stays_in_range_when_the_filter_shrinks() {
        let (mut app, _root) = app_in("range");
        app.open_palette();
        let all = app.palette_matches().len();
        app.palette_selected = all - 1;
        app.clamp_palette_selection();
        assert_eq!(app.palette_selected, all - 1);

        app.set_palette_query("zoom");
        let narrowed = app.palette_matches().len();
        assert!(narrowed > 0 && narrowed < all);
        assert!(app.palette_selected < narrowed);

        app.palette_selected = 50;
        app.clamp_palette_selection();
        assert_eq!(app.palette_selected, narrowed - 1);

        app.set_palette_query("qqqqqq");
        assert!(app.palette_matches().is_empty());
        assert_eq!(app.palette_selected, 0);
    }

    #[test]
    fn the_palette_does_not_open_over_another_modal_overlay() {
        let (mut app, _root) = app_in("modal");
        for set in [
            (|a: &mut App| a.preferences_open = true) as fn(&mut App),
            |a| a.search_open = true,
            |a| a.tab_rename_open = true,
            |a| a.claude_open = true,
            |a| a.changes_open = true,
            |a| a.pending_close = Some(app::CloseRequest::Window),
        ] {
            let (mut fresh, _r) = app_in("modal-each");
            set(&mut fresh);
            fresh.open_palette();
            assert!(!fresh.palette_open);
        }
        app.open_palette();
        assert!(app.palette_open);
    }

    #[test]
    fn executing_an_action_closes_the_palette_and_queues_it_so_it_can_open_other_panels() {
        let (mut app, _root) = app_in("exec-action");
        let before = app.tabs.len();
        app.open_palette();
        let index = app
            .palette_entries
            .iter()
            .position(|e| e.command == PaletteCommand::Action(KeyAction::NewTab))
            .unwrap();

        app.execute_palette_entry(index);

        assert!(!app.palette_open);
        assert!(app.palette_query.is_empty());
        let action = app.palette_pending_action.take().expect("the chosen action is queued");
        assert_eq!(action, KeyAction::NewTab);
        app.perform_key_action_without_loop(action);
        assert_eq!(app.tabs.len(), before + 1);
    }

    #[test]
    fn running_the_palette_then_opening_preferences_works() {
        let (mut app, _root) = app_in("exec-prefs");
        app.open_palette();
        let index = app
            .palette_entries
            .iter()
            .position(|e| e.command == PaletteCommand::Action(KeyAction::OpenPreferences))
            .unwrap();
        app.execute_palette_entry(index);
        let action = app.palette_pending_action.take().unwrap();
        app.perform_key_action_without_loop(action);
        assert!(app.preferences_open);
        assert!(!app.palette_open);
    }

    #[test]
    fn executing_a_plugin_entry_closes_the_palette_and_starts_the_run() {
        let (mut app, root) = app_in("exec-plugin");
        install_demo_plugin(&mut app, &root, "echo from-palette");
        app.open_palette();
        let index = app
            .palette_entries
            .iter()
            .position(|e| matches!(e.command, PaletteCommand::Plugin { .. }))
            .unwrap();

        app.execute_palette_entry(index);

        assert!(!app.palette_open);
        assert!(app.palette_pending_action.is_none());
        assert!(app.claude_run.is_some());
        assert_eq!(app.claude_title, "Shout");
        let deadline = Instant::now() + Duration::from_secs(8);
        while app.claude_run.is_some() && Instant::now() < deadline {
            app.poll_claude();
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(app.claude_text.contains("from-palette"), "{}", app.claude_text);
    }

    #[test]
    fn executing_an_out_of_range_entry_just_closes_the_palette() {
        let (mut app, _root) = app_in("exec-oob");
        app.open_palette();
        app.execute_palette_entry(9999);
        assert!(!app.palette_open);
        assert!(app.palette_pending_action.is_none());
    }
}

use super::*;
use app::ClaudeStatus;
use monkeyshell_panel::{ClaudeRun, CommandSpec};
use monkeyshell_plugin::{Input, Output};

fn non_blank(text: String) -> Option<String> {
    (!text.trim().is_empty()).then_some(text)
}

pub(crate) fn plugin_input_for(pane: &Pane, input: Input) -> Option<String> {
    match input {
        Input::None => Some(String::new()),
        Input::Selection => pane.vt.selected_text().and_then(non_blank),
        Input::LastBlock => pane
            .vt
            .blocks()
            .iter()
            .rev()
            .find(|block| block.end_line.is_some())
            .and_then(|block| pane.vt.block_text(block.start_line))
            .and_then(non_blank),
        Input::Screen => non_blank(pane.vt.recent_text(Some(60))),
    }
}

fn missing_input_message(input: Input) -> &'static str {
    match input {
        Input::Selection => "Select some text in the pane first, then run this action again.",
        Input::LastBlock => "There is no finished command in this pane yet.",
        Input::Screen => "There is nothing on screen to send yet.",
        Input::None => "",
    }
}

impl App {
    pub(crate) fn plugin_menu_entries(&self) -> Vec<PluginEntry> {
        self.plugin_store
            .list()
            .into_iter()
            .filter(|plugin| plugin.enabled)
            .flat_map(|plugin| {
                let plugin_id = plugin.manifest.id.clone();
                plugin.manifest.actions.into_iter().map(move |action| PluginEntry {
                    label: action.label,
                    plugin_id: plugin_id.clone(),
                    action_id: action.id,
                })
            })
            .collect()
    }

    fn show_plugin_failure(&mut self, title: &str, message: &str) {
        self.claude_open = true;
        self.claude_dirty = true;
        self.claude_title = title.to_string();
        self.reset_claude_stats();
        self.claude_text.clear();
        self.claude_status = Some(ClaudeStatus::Failed(message.to_string()));
    }

    pub(crate) fn run_plugin_action(&mut self, plugin_id: &str, action_id: &str) {
        self.context_menu = None;
        self.context_menu_dirty = true;
        let Some(plugin) = self
            .plugin_store
            .list()
            .into_iter()
            .find(|plugin| plugin.enabled && plugin.manifest.id == plugin_id)
        else {
            return;
        };
        let Some(action) = plugin.manifest.actions.iter().find(|action| action.id == action_id).cloned() else {
            return;
        };
        let Some(pane_id) = self.tabs.get(self.active_tab).map(|tab| tab.focused) else {
            return;
        };
        let input = self.panes.get(&pane_id).and_then(|pane| plugin_input_for(pane, action.input));
        let Some(input) = input else {
            self.show_plugin_failure(&action.label, missing_input_message(action.input));
            return;
        };
        if let Some(run) = self.claude_run.take() {
            run.cancel();
        }
        let Some((program, args)) = action.command.split_first() else {
            return;
        };
        let spec = CommandSpec {
            program: program.clone(),
            args: args.to_vec(),
            stdin: (action.input != Input::None).then_some(input),
            cwd: Some(plugin.dir.clone()),
            env: vec![
                ("MONKEYSHELL_INPUT_KIND".to_string(), action.input.as_str().to_string()),
                ("MONKEYSHELL_PLUGIN_ID".to_string(), plugin.manifest.id.clone()),
            ],
        };
        self.claude_text.clear();
        self.reset_claude_stats();
        self.claude_title = action.label.clone();
        self.claude_run = Some(ClaudeRun::start_command(spec));
        self.claude_status = Some(ClaudeStatus::Running);
        self.plugin_target = Some((action.output, pane_id));
        self.claude_open = action.output == Output::Panel;
        self.claude_dirty = true;
    }

    pub(crate) fn deliver_plugin_output(&mut self) {
        let Some((output, pane_id)) = self.plugin_target.take() else {
            return;
        };
        let text = self.claude_text.trim_end_matches(['\n', '\r']).to_string();
        match output {
            Output::Clipboard => copy_to_clipboard(&mut self.clipboard, &text),
            Output::Paste => {
                if let Some(pane) = self.panes.get_mut(&pane_id) {
                    let payload = paste_payload(pane.vt.bracketed_paste_active(), &text);
                    pane.queue_write(&payload);
                }
            }
            Output::Panel | Output::None => {}
        }
    }

    pub(crate) fn import_plugin(&mut self, path: &std::path::Path) {
        self.cancel_pending_plugin();
        let result = if path.is_dir() {
            self.plugin_store.install_from_dir(path)
        } else {
            self.plugin_store.install_from_archive(path)
        };
        match result {
            Ok(manifest) => {
                self.plugin_message = None;
                self.plugin_pending = Some(manifest);
            }
            Err(err) => self.plugin_message = Some(err.to_string()),
        }
        self.preferences_section = PreferencesSection::Plugins;
        self.open_preferences();
    }

    pub(crate) fn confirm_pending_plugin(&mut self) {
        let Some(manifest) = self.plugin_pending.take() else {
            return;
        };
        self.plugin_message = Some(match self.plugin_store.confirm(&manifest.id) {
            Ok(()) => format!("`{}` is installed and enabled.", manifest.name),
            Err(err) => err.to_string(),
        });
        self.preferences_dirty = true;
    }

    pub(crate) fn cancel_pending_plugin(&mut self) {
        if let Some(manifest) = self.plugin_pending.take() {
            let _ = self.plugin_store.remove(&manifest.id);
            self.plugin_message = Some(format!("Import of `{}` cancelled.", manifest.name));
            self.preferences_dirty = true;
        }
    }

    pub(crate) fn set_plugin_enabled(&mut self, id: &str, enabled: bool) {
        if let Err(err) = self.plugin_store.set_enabled(id, enabled) {
            self.plugin_message = Some(err.to_string());
        }
        self.preferences_dirty = true;
    }

    pub(crate) fn remove_plugin(&mut self, id: &str) {
        self.plugin_message = Some(match self.plugin_store.remove(id) {
            Ok(()) => format!("`{id}` removed."),
            Err(err) => err.to_string(),
        });
        self.preferences_dirty = true;
    }

    pub(crate) fn export_plugin(&mut self, id: &str, destination: &str) {
        let trimmed = destination.trim();
        let target = if trimmed.is_empty() {
            std::env::var_os("HOME")
                .map(PathBuf::from)
                .unwrap_or_default()
                .join(format!("{id}.mcplugin"))
        } else {
            PathBuf::from(trimmed)
        };
        self.plugin_message = Some(match self.plugin_store.export(id, &target) {
            Ok(()) => format!("Exported to {}", target.display()),
            Err(err) => err.to_string(),
        });
        self.preferences_dirty = true;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;
    use std::time::{Duration, Instant};

    fn unique_dir(tag: &str) -> PathBuf {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("monkeyshell-plugin-app-{tag}-{nanos}"));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn app_with_store(tag: &str) -> (App, PathBuf) {
        let root = unique_dir(tag);
        (App::new(Config::default(), root.join("monkeyshell.toml")), root)
    }

    fn write_plugin(dir: &std::path::Path, input: &str, output: &str, script: &str) {
        std::fs::create_dir_all(dir).unwrap();
        std::fs::write(
            dir.join("plugin.toml"),
            format!(
                "id = \"demo\"\nname = \"Demo\"\nversion = \"1.0.0\"\npermissions = [\"read_selection\", \"read_last_block\", \"read_screen\", \"write_clipboard\", \"paste_to_pane\"]\n\n[[actions]]\nid = \"go\"\nlabel = \"Shout\"\ncommand = [\"./run.sh\"]\ninput = \"{input}\"\noutput = \"{output}\"\n"
            ),
        )
        .unwrap();
        let script_path = dir.join("run.sh");
        std::fs::write(&script_path, format!("#!/bin/sh\n{script}\n")).unwrap();
        std::fs::set_permissions(&script_path, std::fs::Permissions::from_mode(0o755)).unwrap();
    }

    fn wait_for_run(app: &mut App) {
        let deadline = Instant::now() + Duration::from_secs(8);
        while app.claude_run.is_some() && Instant::now() < deadline {
            app.poll_claude();
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(app.claude_run.is_none(), "the plugin run never finished");
    }

    fn install_enabled(app: &mut App, root: &std::path::Path, input: &str, output: &str, script: &str) {
        let src = root.join("src-plugin");
        write_plugin(&src, input, output, script);
        app.import_plugin(&src);
        assert!(app.plugin_pending.is_some(), "{:?}", app.plugin_message);
        app.confirm_pending_plugin();
    }

    #[test]
    fn an_imported_plugin_is_inert_until_the_user_confirms_it() {
        let (mut app, root) = app_with_store("inert");
        let src = root.join("src-plugin");
        write_plugin(&src, "none", "panel", "echo hi");

        app.import_plugin(&src);

        assert_eq!(app.plugin_pending.as_ref().map(|m| m.id.as_str()), Some("demo"));
        assert!(app.plugin_menu_entries().is_empty(), "an unconfirmed plugin must not reach the menu");
        app.run_plugin_action("demo", "go");
        assert!(app.claude_run.is_none(), "an unconfirmed plugin must never run");

        app.confirm_pending_plugin();
        assert!(app.plugin_pending.is_none());
        let entries = app.plugin_menu_entries();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].label, "Shout");
    }

    #[test]
    fn cancelling_the_confirmation_removes_the_imported_plugin() {
        let (mut app, root) = app_with_store("cancel");
        let src = root.join("src-plugin");
        write_plugin(&src, "none", "panel", "echo hi");
        app.import_plugin(&src);

        app.cancel_pending_plugin();

        assert!(app.plugin_pending.is_none());
        assert!(app.plugin_store.list().is_empty());
    }

    #[test]
    fn a_broken_import_shows_a_message_and_installs_nothing() {
        let (mut app, root) = app_with_store("broken");
        let junk = root.join("junk.mcplugin");
        std::fs::write(&junk, b"not a zip").unwrap();

        app.import_plugin(&junk);

        assert!(app.plugin_pending.is_none());
        assert!(app.plugin_message.as_deref().is_some_and(|m| !m.is_empty()));
        assert!(app.plugin_store.list().is_empty());
    }

    #[test]
    fn running_an_action_feeds_it_the_selection_and_streams_the_output_into_the_panel() {
        let (mut app, root) = app_with_store("panel");
        install_enabled(&mut app, &root, "selection", "panel", "tr a-z A-Z");
        let pane_id = app.tabs[0].focused;
        let pane = app.panes.get_mut(&pane_id).unwrap();
        pane.vt.feed(b"hello plugin");
        pane.vt.select_all();

        app.run_plugin_action("demo", "go");
        assert!(app.claude_open);
        assert_eq!(app.claude_title, "Shout");
        wait_for_run(&mut app);

        assert_eq!(app.claude_status, Some(ClaudeStatus::Done));
        assert!(app.claude_text.contains("HELLO PLUGIN"), "{}", app.claude_text);
    }

    #[test]
    fn an_action_that_needs_a_selection_explains_what_to_do_instead_of_running() {
        let (mut app, root) = app_with_store("noselection");
        install_enabled(&mut app, &root, "selection", "panel", "cat");

        app.run_plugin_action("demo", "go");

        assert!(app.claude_run.is_none());
        match &app.claude_status {
            Some(ClaudeStatus::Failed(message)) => assert!(message.contains("Select some text"), "{message}"),
            other => panic!("expected an explanation, got {other:?}"),
        }
    }

    #[test]
    fn a_failing_command_surfaces_its_error_even_when_the_output_is_not_a_panel() {
        let (mut app, root) = app_with_store("failing");
        install_enabled(&mut app, &root, "none", "clipboard", "echo boom >&2; exit 3");

        app.run_plugin_action("demo", "go");
        assert!(!app.claude_open, "a clipboard action stays quiet while it runs");
        wait_for_run(&mut app);

        assert!(app.claude_open, "a failure must always be shown");
        assert!(matches!(&app.claude_status, Some(ClaudeStatus::Failed(m)) if m.contains("boom")));
    }

    #[test]
    fn a_disabled_plugin_neither_shows_in_the_menu_nor_runs() {
        let (mut app, root) = app_with_store("disabled");
        install_enabled(&mut app, &root, "none", "panel", "echo ran");
        app.set_plugin_enabled("demo", false);

        assert!(app.plugin_menu_entries().is_empty());
        app.run_plugin_action("demo", "go");
        assert!(app.claude_run.is_none());

        app.set_plugin_enabled("demo", true);
        assert_eq!(app.plugin_menu_entries().len(), 1);
    }

    #[test]
    fn export_then_import_through_the_app_round_trips_a_plugin() {
        let (mut alice, alice_root) = app_with_store("alice");
        install_enabled(&mut alice, &alice_root, "none", "panel", "echo shared");
        let package = alice_root.join("demo.mcplugin");
        alice.export_plugin("demo", &package.to_string_lossy());
        assert!(package.is_file(), "{:?}", alice.plugin_message);

        let (mut bob, _bob_root) = app_with_store("bob");
        bob.import_plugin(&package);
        assert_eq!(bob.plugin_pending.as_ref().map(|m| m.id.as_str()), Some("demo"));
        assert!(bob.plugin_menu_entries().is_empty());
        bob.confirm_pending_plugin();
        assert_eq!(bob.plugin_menu_entries().len(), 1);
    }

    #[test]
    fn removing_a_plugin_drops_it_from_the_menu() {
        let (mut app, root) = app_with_store("remove");
        install_enabled(&mut app, &root, "none", "panel", "echo x");
        app.remove_plugin("demo");
        assert!(app.plugin_menu_entries().is_empty());
        assert!(app.plugin_store.list().is_empty());
    }
}

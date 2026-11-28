use std::collections::HashSet;
use std::fmt;

use serde::{Deserialize, Serialize};

const MAX_ACTIONS: usize = 20;
const MAX_ID_LEN: usize = 40;
const MAX_LABEL_LEN: usize = 60;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Permission {
    ReadSelection,
    ReadLastBlock,
    ReadScreen,
    WriteClipboard,
    PasteToPane,
}

impl Permission {
    pub fn describe(self) -> &'static str {
        match self {
            Permission::ReadSelection => "Read the text you have selected",
            Permission::ReadLastBlock => "Read the last finished command and its output",
            Permission::ReadScreen => "Read everything visible on screen",
            Permission::WriteClipboard => "Write to your clipboard",
            Permission::PasteToPane => "Type text into the terminal as if you had typed it",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Input {
    #[default]
    None,
    Selection,
    LastBlock,
    Screen,
}

impl Input {
    pub fn as_str(self) -> &'static str {
        match self {
            Input::None => "none",
            Input::Selection => "selection",
            Input::LastBlock => "last_block",
            Input::Screen => "screen",
        }
    }

    fn required_permission(self) -> Option<Permission> {
        match self {
            Input::None => None,
            Input::Selection => Some(Permission::ReadSelection),
            Input::LastBlock => Some(Permission::ReadLastBlock),
            Input::Screen => Some(Permission::ReadScreen),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Output {
    #[default]
    Panel,
    Clipboard,
    Paste,
    None,
}

impl Output {
    fn required_permission(self) -> Option<Permission> {
        match self {
            Output::Panel | Output::None => None,
            Output::Clipboard => Some(Permission::WriteClipboard),
            Output::Paste => Some(Permission::PasteToPane),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
pub struct Action {
    pub id: String,
    pub label: String,
    pub command: Vec<String>,
    #[serde(default)]
    pub input: Input,
    #[serde(default)]
    pub output: Output,
    #[serde(default)]
    pub shortcut: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
pub struct Manifest {
    pub id: String,
    pub name: String,
    pub version: String,
    #[serde(default)]
    pub author: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub permissions: Vec<Permission>,
    #[serde(default)]
    pub actions: Vec<Action>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ManifestError {
    Parse(String),
    InvalidId(String),
    EmptyField(&'static str),
    FieldTooLong(&'static str),
    NoActions,
    TooManyActions,
    DuplicateAction(String),
    EmptyCommand(String),
    UnsafeCommand(String),
    MissingPermission { action: String, permission: Permission },
}

impl fmt::Display for ManifestError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ManifestError::Parse(message) => write!(f, "plugin.toml is not valid: {message}"),
            ManifestError::InvalidId(id) => write!(
                f,
                "`{id}` is not a valid id: use 1 to {MAX_ID_LEN} lowercase letters, digits or dashes"
            ),
            ManifestError::EmptyField(field) => write!(f, "`{field}` must not be empty"),
            ManifestError::FieldTooLong(field) => write!(f, "`{field}` is too long"),
            ManifestError::NoActions => write!(f, "the plugin declares no actions"),
            ManifestError::TooManyActions => write!(f, "the plugin declares more than {MAX_ACTIONS} actions"),
            ManifestError::DuplicateAction(id) => write!(f, "action `{id}` is declared twice"),
            ManifestError::EmptyCommand(id) => write!(f, "action `{id}` has an empty command"),
            ManifestError::UnsafeCommand(id) => {
                write!(f, "action `{id}` points its command outside the plugin folder")
            }
            ManifestError::MissingPermission { action, permission } => write!(
                f,
                "action `{action}` needs the {permission:?} permission, which the plugin does not declare"
            ),
        }
    }
}

impl std::error::Error for ManifestError {}

pub fn is_valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= MAX_ID_LEN
        && !id.starts_with('-')
        && !id.ends_with('-')
        && id.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

fn command_stays_inside_plugin(program: &str) -> bool {
    if !program.contains('/') {
        return !program.is_empty();
    }
    !program.starts_with('/') && program.split('/').all(|part| part != "..")
}

pub fn parse_manifest(text: &str) -> Result<Manifest, ManifestError> {
    let manifest: Manifest = toml::from_str(text).map_err(|err| ManifestError::Parse(err.to_string()))?;
    validate(&manifest)?;
    Ok(manifest)
}

fn validate(manifest: &Manifest) -> Result<(), ManifestError> {
    if !is_valid_id(&manifest.id) {
        return Err(ManifestError::InvalidId(manifest.id.clone()));
    }
    if manifest.name.trim().is_empty() {
        return Err(ManifestError::EmptyField("name"));
    }
    if manifest.name.chars().count() > MAX_LABEL_LEN {
        return Err(ManifestError::FieldTooLong("name"));
    }
    if manifest.version.trim().is_empty() {
        return Err(ManifestError::EmptyField("version"));
    }
    if manifest.actions.is_empty() {
        return Err(ManifestError::NoActions);
    }
    if manifest.actions.len() > MAX_ACTIONS {
        return Err(ManifestError::TooManyActions);
    }
    let mut seen = HashSet::new();
    for action in &manifest.actions {
        if !is_valid_id(&action.id) {
            return Err(ManifestError::InvalidId(action.id.clone()));
        }
        if !seen.insert(action.id.as_str()) {
            return Err(ManifestError::DuplicateAction(action.id.clone()));
        }
        if action.label.trim().is_empty() {
            return Err(ManifestError::EmptyField("label"));
        }
        if action.label.chars().count() > MAX_LABEL_LEN {
            return Err(ManifestError::FieldTooLong("label"));
        }
        let Some(program) = action.command.first() else {
            return Err(ManifestError::EmptyCommand(action.id.clone()));
        };
        if !command_stays_inside_plugin(program) {
            return Err(ManifestError::UnsafeCommand(action.id.clone()));
        }
        for needed in [action.input.required_permission(), action.output.required_permission()]
            .into_iter()
            .flatten()
        {
            if !manifest.permissions.contains(&needed) {
                return Err(ManifestError::MissingPermission {
                    action: action.id.clone(),
                    permission: needed,
                });
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const VALID: &str = r#"
id = "explain-error"
name = "Explain error"
version = "1.0.0"
author = "someone"
description = "Explains the last error"
permissions = ["read_last_block", "paste_to_pane"]

[[actions]]
id = "explain"
label = "Explain this error"
command = ["./run.sh"]
input = "last_block"
output = "paste"
shortcut = "ctrl+shift+e"
"#;

    #[test]
    fn a_complete_manifest_parses_into_typed_fields() {
        let manifest = parse_manifest(VALID).unwrap();
        assert_eq!(manifest.id, "explain-error");
        assert_eq!(manifest.permissions, vec![Permission::ReadLastBlock, Permission::PasteToPane]);
        let action = &manifest.actions[0];
        assert_eq!(action.input, Input::LastBlock);
        assert_eq!(action.output, Output::Paste);
        assert_eq!(action.shortcut.as_deref(), Some("ctrl+shift+e"));
    }

    #[test]
    fn optional_fields_take_their_defaults() {
        let manifest = parse_manifest(
            "id = \"a\"\nname = \"A\"\nversion = \"1\"\n[[actions]]\nid = \"x\"\nlabel = \"X\"\ncommand = [\"echo\"]\n",
        )
        .unwrap();
        assert_eq!(manifest.author, "");
        assert_eq!(manifest.actions[0].input, Input::None);
        assert_eq!(manifest.actions[0].output, Output::Panel);
        assert_eq!(manifest.actions[0].shortcut, None);
    }

    #[test]
    fn malformed_toml_is_a_readable_error_not_a_panic() {
        assert!(matches!(parse_manifest("id = [[["), Err(ManifestError::Parse(_))));
        assert!(matches!(parse_manifest(""), Err(ManifestError::Parse(_))));
    }

    #[test]
    fn unknown_permissions_inputs_and_outputs_are_rejected() {
        assert!(parse_manifest(&VALID.replace("read_last_block\", \"paste_to_pane", "root")).is_err());
        assert!(parse_manifest(&VALID.replace("input = \"last_block\"", "input = \"keystrokes\"")).is_err());
        assert!(parse_manifest(&VALID.replace("output = \"paste\"", "output = \"network\"")).is_err());
    }

    #[test]
    fn ids_must_be_lowercase_dashed_and_bounded() {
        for bad in ["", "Has Caps", "has_underscore", "-lead", "trail-", "a/b", "..", &"x".repeat(41)] {
            assert!(!is_valid_id(bad), "{bad:?} should be rejected");
        }
        for good in ["a", "explain-error", "tool2", &"x".repeat(40)] {
            assert!(is_valid_id(good), "{good:?} should be accepted");
        }
        assert!(matches!(
            parse_manifest(&VALID.replace("id = \"explain-error\"", "id = \"../evil\"")),
            Err(ManifestError::InvalidId(_))
        ));
    }

    #[test]
    fn a_plugin_without_actions_or_with_duplicate_actions_is_rejected() {
        let no_actions = "id = \"a\"\nname = \"A\"\nversion = \"1\"\n";
        assert_eq!(parse_manifest(no_actions), Err(ManifestError::NoActions));
        let duplicated = format!("{VALID}\n[[actions]]\nid = \"explain\"\nlabel = \"Again\"\ncommand = [\"echo\"]\n");
        assert_eq!(parse_manifest(&duplicated), Err(ManifestError::DuplicateAction("explain".into())));
    }

    #[test]
    fn commands_may_not_escape_the_plugin_folder() {
        for bad in ["/bin/sh", "../run.sh", "sub/../../run.sh"] {
            let text = VALID.replace("\"./run.sh\"", &format!("\"{bad}\""));
            assert_eq!(parse_manifest(&text), Err(ManifestError::UnsafeCommand("explain".into())), "{bad}");
        }
        for good in ["./run.sh", "bin/run.sh", "python3"] {
            let text = VALID.replace("\"./run.sh\"", &format!("\"{good}\""));
            assert!(parse_manifest(&text).is_ok(), "{good}");
        }
        let empty = VALID.replace("[\"./run.sh\"]", "[]");
        assert_eq!(parse_manifest(&empty), Err(ManifestError::EmptyCommand("explain".into())));
    }

    #[test]
    fn an_action_cannot_use_an_input_or_output_its_plugin_did_not_declare() {
        let no_perms = VALID.replace("permissions = [\"read_last_block\", \"paste_to_pane\"]", "permissions = []");
        assert_eq!(
            parse_manifest(&no_perms),
            Err(ManifestError::MissingPermission {
                action: "explain".into(),
                permission: Permission::ReadLastBlock
            })
        );
        let no_paste = VALID.replace("\"read_last_block\", \"paste_to_pane\"", "\"read_last_block\"");
        assert_eq!(
            parse_manifest(&no_paste),
            Err(ManifestError::MissingPermission {
                action: "explain".into(),
                permission: Permission::PasteToPane
            })
        );
    }
}

use std::collections::BTreeMap;
use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::archive::{self, ArchiveError};
use crate::manifest::{Manifest, ManifestError, is_valid_id, parse_manifest};

const MANIFEST_FILE: &str = "plugin.toml";
const STATE_FILE: &str = "state.toml";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PluginError {
    Manifest(ManifestError),
    Archive(ArchiveError),
    Io(String),
    AlreadyInstalled(String),
    NotFound(String),
    NotConfirmed(String),
}

impl fmt::Display for PluginError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            PluginError::Manifest(err) => write!(f, "{err}"),
            PluginError::Archive(err) => write!(f, "{err}"),
            PluginError::Io(message) => write!(f, "file error: {message}"),
            PluginError::AlreadyInstalled(id) => write!(f, "a plugin with id `{id}` is already installed"),
            PluginError::NotFound(id) => write!(f, "no plugin with id `{id}`"),
            PluginError::NotConfirmed(id) => {
                write!(f, "plugin `{id}` has not been reviewed and confirmed since it was installed or changed")
            }
        }
    }
}

impl std::error::Error for PluginError {}

impl From<ManifestError> for PluginError {
    fn from(err: ManifestError) -> Self {
        PluginError::Manifest(err)
    }
}

impl From<ArchiveError> for PluginError {
    fn from(err: ArchiveError) -> Self {
        PluginError::Archive(err)
    }
}

impl From<std::io::Error> for PluginError {
    fn from(err: std::io::Error) -> Self {
        PluginError::Io(err.to_string())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Installed {
    pub manifest: Manifest,
    pub dir: PathBuf,
    pub enabled: bool,
    pub confirmed: bool,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct State {
    #[serde(default)]
    plugins: BTreeMap<String, PluginState>,
}

#[derive(Debug, Default, Clone, Serialize, Deserialize)]
struct PluginState {
    #[serde(default)]
    enabled: bool,
    #[serde(default)]
    confirmed_hash: String,
}

pub struct Store {
    root: PathBuf,
}

fn content_hash(dir: &Path) -> Result<String, PluginError> {
    let mut hasher = Sha256::new();
    for relative in archive::list_plugin_files(dir)? {
        hasher.update(relative.to_string_lossy().as_bytes());
        hasher.update([0]);
        hasher.update(fs::read(dir.join(&relative))?);
        hasher.update([0]);
    }
    Ok(hasher.finalize().iter().map(|byte| format!("{byte:02x}")).collect())
}

fn copy_dir(src: &Path, dest: &Path) -> Result<(), PluginError> {
    for relative in archive::list_plugin_files(src)? {
        let target = dest.join(&relative);
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::copy(src.join(&relative), &target)?;
    }
    Ok(())
}

impl Store {
    pub fn new(root: impl Into<PathBuf>) -> Store {
        Store { root: root.into() }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    fn plugin_dir(&self, id: &str) -> Option<PathBuf> {
        is_valid_id(id).then(|| self.root.join(id))
    }

    fn load_state(&self) -> State {
        fs::read_to_string(self.root.join(STATE_FILE))
            .ok()
            .and_then(|text| toml::from_str(&text).ok())
            .unwrap_or_default()
    }

    fn save_state(&self, state: &State) -> Result<(), PluginError> {
        fs::create_dir_all(&self.root)?;
        let text = toml::to_string(state).map_err(|err| PluginError::Io(err.to_string()))?;
        fs::write(self.root.join(STATE_FILE), text)?;
        Ok(())
    }

    fn read_manifest(dir: &Path) -> Result<Manifest, PluginError> {
        let text = fs::read_to_string(dir.join(MANIFEST_FILE))
            .map_err(|_| PluginError::Archive(ArchiveError::MissingManifest))?;
        Ok(parse_manifest(&text)?)
    }

    pub fn list(&self) -> Vec<Installed> {
        let state = self.load_state();
        let Ok(entries) = fs::read_dir(&self.root) else {
            return Vec::new();
        };
        let mut found: Vec<Installed> = entries
            .flatten()
            .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()))
            .filter_map(|entry| {
                let dir = entry.path();
                let manifest = Store::read_manifest(&dir).ok()?;
                if dir.file_name()?.to_str()? != manifest.id {
                    return None;
                }
                let saved = state.plugins.get(&manifest.id).cloned().unwrap_or_default();
                let confirmed = !saved.confirmed_hash.is_empty()
                    && content_hash(&dir).is_ok_and(|hash| hash == saved.confirmed_hash);
                Some(Installed {
                    enabled: saved.enabled && confirmed,
                    confirmed,
                    manifest,
                    dir,
                })
            })
            .collect();
        found.sort_by(|a, b| a.manifest.id.cmp(&b.manifest.id));
        found
    }

    pub fn install_from_dir(&self, src: &Path) -> Result<Manifest, PluginError> {
        let manifest = Store::read_manifest(src)?;
        let dest = self.root.join(&manifest.id);
        if dest.exists() {
            return Err(PluginError::AlreadyInstalled(manifest.id));
        }
        fs::create_dir_all(&self.root)?;
        if let Err(err) = copy_dir(src, &dest) {
            let _ = fs::remove_dir_all(&dest);
            return Err(err);
        }
        Ok(manifest)
    }

    pub fn install_from_archive(&self, archive_path: &Path) -> Result<Manifest, PluginError> {
        fs::create_dir_all(&self.root)?;
        let staging = tempfile_in(&self.root)?;
        let result = archive::extract(archive_path, &staging)
            .map_err(PluginError::from)
            .and_then(|()| self.install_from_dir(&staging));
        let _ = fs::remove_dir_all(&staging);
        result
    }

    pub fn confirm(&self, id: &str) -> Result<(), PluginError> {
        let dir = self.plugin_dir(id).filter(|dir| dir.is_dir()).ok_or_else(|| PluginError::NotFound(id.to_string()))?;
        Store::read_manifest(&dir)?;
        let mut state = self.load_state();
        state.plugins.insert(
            id.to_string(),
            PluginState {
                enabled: true,
                confirmed_hash: content_hash(&dir)?,
            },
        );
        self.save_state(&state)
    }

    pub fn set_enabled(&self, id: &str, enabled: bool) -> Result<(), PluginError> {
        let installed = self
            .list()
            .into_iter()
            .find(|plugin| plugin.manifest.id == id)
            .ok_or_else(|| PluginError::NotFound(id.to_string()))?;
        if enabled && !installed.confirmed {
            return Err(PluginError::NotConfirmed(id.to_string()));
        }
        let mut state = self.load_state();
        let entry = state.plugins.entry(id.to_string()).or_default();
        entry.enabled = enabled;
        self.save_state(&state)
    }

    pub fn remove(&self, id: &str) -> Result<(), PluginError> {
        let dir = self.plugin_dir(id).filter(|dir| dir.is_dir()).ok_or_else(|| PluginError::NotFound(id.to_string()))?;
        fs::remove_dir_all(&dir)?;
        let mut state = self.load_state();
        if state.plugins.remove(id).is_some() {
            self.save_state(&state)?;
        }
        Ok(())
    }

    pub fn export(&self, id: &str, out: &Path) -> Result<(), PluginError> {
        let dir = self.plugin_dir(id).filter(|dir| dir.is_dir()).ok_or_else(|| PluginError::NotFound(id.to_string()))?;
        Store::read_manifest(&dir)?;
        archive::pack(&dir, out)?;
        Ok(())
    }
}

fn tempfile_in(root: &Path) -> Result<PathBuf, PluginError> {
    let mut attempt = 0u32;
    loop {
        let candidate = root.join(format!(".staging-{}-{attempt}", std::process::id()));
        match fs::create_dir(&candidate) {
            Ok(()) => return Ok(candidate),
            Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists && attempt < 100 => attempt += 1,
            Err(err) => return Err(err.into()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    fn write_plugin(dir: &Path, id: &str) {
        fs::create_dir_all(dir).unwrap();
        fs::write(
            dir.join("plugin.toml"),
            format!(
                "id = \"{id}\"\nname = \"{id}\"\nversion = \"1.0.0\"\npermissions = [\"read_selection\"]\n\n[[actions]]\nid = \"go\"\nlabel = \"Go\"\ncommand = [\"./run.sh\"]\ninput = \"selection\"\n"
            ),
        )
        .unwrap();
        fs::write(dir.join("run.sh"), "#!/bin/sh\ncat\n").unwrap();
    }

    #[test]
    fn a_fresh_install_is_listed_but_disabled_and_unconfirmed() {
        let tmp = tempdir().unwrap();
        let store = Store::new(tmp.path().join("plugins"));
        write_plugin(&tmp.path().join("src"), "demo");

        let manifest = store.install_from_dir(&tmp.path().join("src")).unwrap();
        assert_eq!(manifest.id, "demo");

        let listed = store.list();
        assert_eq!(listed.len(), 1);
        assert!(!listed[0].enabled);
        assert!(!listed[0].confirmed);
    }

    #[test]
    fn enabling_requires_confirmation_and_confirming_enables() {
        let tmp = tempdir().unwrap();
        let store = Store::new(tmp.path().join("plugins"));
        write_plugin(&tmp.path().join("src"), "demo");
        store.install_from_dir(&tmp.path().join("src")).unwrap();

        assert_eq!(store.set_enabled("demo", true), Err(PluginError::NotConfirmed("demo".into())));
        store.confirm("demo").unwrap();
        assert!(store.list()[0].enabled);

        store.set_enabled("demo", false).unwrap();
        assert!(!store.list()[0].enabled);
        assert!(store.list()[0].confirmed);
        store.set_enabled("demo", true).unwrap();
        assert!(store.list()[0].enabled);
    }

    #[test]
    fn changing_an_installed_plugin_revokes_its_confirmation() {
        let tmp = tempdir().unwrap();
        let store = Store::new(tmp.path().join("plugins"));
        write_plugin(&tmp.path().join("src"), "demo");
        store.install_from_dir(&tmp.path().join("src")).unwrap();
        store.confirm("demo").unwrap();

        fs::write(store.root().join("demo/run.sh"), "#!/bin/sh\necho tampered\n").unwrap();

        let listed = store.list();
        assert!(!listed[0].confirmed);
        assert!(!listed[0].enabled, "a modified plugin must not keep running on the old approval");
    }

    #[test]
    fn installing_the_same_id_twice_is_refused() {
        let tmp = tempdir().unwrap();
        let store = Store::new(tmp.path().join("plugins"));
        write_plugin(&tmp.path().join("src"), "demo");
        store.install_from_dir(&tmp.path().join("src")).unwrap();
        assert_eq!(
            store.install_from_dir(&tmp.path().join("src")),
            Err(PluginError::AlreadyInstalled("demo".into()))
        );
    }

    #[test]
    fn an_invalid_manifest_installs_nothing() {
        let tmp = tempdir().unwrap();
        let store = Store::new(tmp.path().join("plugins"));
        let src = tmp.path().join("src");
        fs::create_dir_all(&src).unwrap();
        fs::write(src.join("plugin.toml"), "id = \"Bad Id\"\nname = \"x\"\nversion = \"1\"\n").unwrap();
        assert!(matches!(store.install_from_dir(&src), Err(PluginError::Manifest(_))));
        assert!(store.list().is_empty());
        assert!(!store.root().join("Bad Id").exists());
    }

    #[test]
    fn export_then_import_on_another_machine_round_trips() {
        let tmp = tempdir().unwrap();
        let alice = Store::new(tmp.path().join("alice"));
        let bob = Store::new(tmp.path().join("bob"));
        write_plugin(&tmp.path().join("src"), "shared");
        alice.install_from_dir(&tmp.path().join("src")).unwrap();

        let package = tmp.path().join("shared.mcplugin");
        alice.export("shared", &package).unwrap();
        let manifest = bob.install_from_archive(&package).unwrap();

        assert_eq!(manifest.id, "shared");
        let listed = bob.list();
        assert_eq!(listed.len(), 1);
        assert!(!listed[0].confirmed, "an imported plugin always needs its own confirmation");
        assert!(fs::read_dir(bob.root()).unwrap().flatten().all(|e| !e.file_name().to_string_lossy().starts_with(".staging")));
    }

    #[test]
    fn a_failed_archive_import_leaves_no_staging_folder_behind() {
        let tmp = tempdir().unwrap();
        let store = Store::new(tmp.path().join("plugins"));
        let junk = tmp.path().join("junk.mcplugin");
        fs::write(&junk, b"nope").unwrap();
        assert!(store.install_from_archive(&junk).is_err());
        let leftovers: Vec<_> = fs::read_dir(store.root()).unwrap().flatten().collect();
        assert!(leftovers.is_empty(), "{leftovers:?}");
    }

    #[test]
    fn remove_deletes_the_folder_and_forgets_its_state() {
        let tmp = tempdir().unwrap();
        let store = Store::new(tmp.path().join("plugins"));
        write_plugin(&tmp.path().join("src"), "demo");
        store.install_from_dir(&tmp.path().join("src")).unwrap();
        store.confirm("demo").unwrap();

        store.remove("demo").unwrap();
        assert!(store.list().is_empty());
        assert_eq!(store.remove("demo"), Err(PluginError::NotFound("demo".into())));
        write_plugin(&tmp.path().join("src2"), "demo");
        store.install_from_dir(&tmp.path().join("src2")).unwrap();
        assert!(!store.list()[0].confirmed, "a reinstall must not inherit the old approval");
    }

    #[test]
    fn ids_that_try_to_leave_the_store_are_not_found() {
        let tmp = tempdir().unwrap();
        let store = Store::new(tmp.path().join("plugins"));
        fs::create_dir_all(tmp.path().join("victim")).unwrap();
        assert_eq!(store.remove("../victim"), Err(PluginError::NotFound("../victim".into())));
        assert!(tmp.path().join("victim").exists());
        assert_eq!(store.confirm("../victim"), Err(PluginError::NotFound("../victim".into())));
    }

    #[test]
    fn a_corrupt_state_file_degrades_to_nothing_enabled() {
        let tmp = tempdir().unwrap();
        let store = Store::new(tmp.path().join("plugins"));
        write_plugin(&tmp.path().join("src"), "demo");
        store.install_from_dir(&tmp.path().join("src")).unwrap();
        store.confirm("demo").unwrap();
        fs::write(store.root().join(STATE_FILE), "][ not toml").unwrap();
        let listed = store.list();
        assert_eq!(listed.len(), 1);
        assert!(!listed[0].enabled);
    }

    #[test]
    fn listing_a_missing_store_is_empty_and_broken_folders_are_skipped() {
        let tmp = tempdir().unwrap();
        let store = Store::new(tmp.path().join("nothing-here"));
        assert!(store.list().is_empty());
        fs::create_dir_all(store.root().join("broken")).unwrap();
        fs::write(store.root().join("broken/plugin.toml"), "garbage").unwrap();
        assert!(store.list().is_empty());
    }

    #[test]
    fn every_bundled_example_plugin_is_valid_and_installable() {
        let examples = Path::new(env!("CARGO_MANIFEST_DIR")).join("../examples/plugins");
        let tmp = tempdir().unwrap();
        let store = Store::new(tmp.path().join("plugins"));
        let mut count = 0;
        for entry in fs::read_dir(&examples).unwrap().flatten() {
            if entry.path().is_dir() {
                store.install_from_dir(&entry.path()).unwrap_or_else(|err| panic!("{:?}: {err}", entry.path()));
                count += 1;
            }
        }
        assert!(count >= 2);
        assert_eq!(store.list().len(), count);
    }
}

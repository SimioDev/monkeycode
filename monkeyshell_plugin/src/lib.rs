pub mod archive;
pub mod manifest;
pub mod store;

pub use manifest::{Action, Input, Manifest, ManifestError, Output, Permission, parse_manifest};
pub use store::{Installed, PluginError, Store};

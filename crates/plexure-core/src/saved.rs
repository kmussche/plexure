//! What is kept between runs of Plexure, as far as a session is concerned. A UI
//! stores it (together with how things are viewed, which only it knows about) and
//! gives it back to a new session with a [`Restore`].

use crate::select::SavedSelection;
use crate::value::Limits;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Version of everything that is stored. Stored data of any other version is
/// discarded, all but the entry [`SETTINGS_KEY`], so increase this whenever the
/// meaning or shape of something stored changes.
pub const SCHEMA_VERSION: u32 = 53;

/// The key of the entry of a UI's settings, which the stores keep when they
/// discard another [`SCHEMA_VERSION`]. A UI reads it field by field, so a field
/// whose meaning or shape changes needs another name.
pub const SETTINGS_KEY: &str = "settings";

/// The value of one parameter, identified such that it survives restarts, as
/// an engine saves and restores them (see `Engine::saved_values`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SavedValue {
    pub label: String,
    /// The type annotation.
    pub ty: String,
    /// What was entered; `None` is unset.
    pub text: Option<String>,
    /// Whether the user chose that: else it is the default, and follows it.
    #[serde(default)]
    pub entered: bool,
    /// Of a parameter defined by a node, what it was last like.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limits: Option<Limits>,
}

/// Brings a new session back to where an earlier one was: the body of
/// [`crate::UiAction::Restore`].
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Restore {
    /// The file that was chosen, relative to the root. Ignored if the session was
    /// given a file.
    pub file: Option<String>,
    /// The selected rows of files, by [`file_key`]. The values of parameters
    /// are the session's: it keeps them in the scopes of the file (see
    /// [`crate::scopes`]).
    #[serde(default)]
    pub selections: BTreeMap<String, Vec<SavedSelection>>,
    /// Whether the UI is dark.
    #[serde(default)]
    pub dark: Option<bool>,
    /// What was chosen for browser nodes, by a web UI.
    #[serde(default)]
    pub pyodide: Option<crate::state::PyodideMode>,
    /// How many runs of node functions the UI chose to have underway at once.
    #[serde(default)]
    pub max_runs: Option<usize>,
}

/// Identifies a file across restarts, whatever the root: the root and the file as
/// a [`crate::Snapshot`] names them.
pub fn file_key(root: Option<&str>, file: &str) -> String {
    match root {
        Some(root) if !file.starts_with('/') => {
            format!("{}/{file}", root.trim_end_matches('/'))
        }
        _ => file.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn files_are_identified_by_their_full_path() {
        assert_eq!(file_key(Some("/p"), "a/b.py"), "/p/a/b.py");
        assert_eq!(file_key(Some("/p/a"), "b.py"), "/p/a/b.py");
        assert_eq!(file_key(Some("/"), "b.py"), "/b.py");
        assert_eq!(file_key(Some("/p"), "/else/b.py"), "/else/b.py");
        assert_eq!(file_key(None, "b.py"), "b.py");
    }
}

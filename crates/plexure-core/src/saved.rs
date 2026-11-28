//! What is kept between runs of plexure, as far as a session is concerned. A UI
//! stores it (together with how things are viewed, which only it knows about) and
//! gives it back to a new session with a [`Restore`].

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Version of everything that is stored. Stored data of any other version is
/// discarded as a whole, so increase this whenever the meaning or shape of
/// something stored changes.
pub const SCHEMA_VERSION: u32 = 12;

/// The value of one parameter, identified such that it survives restarts.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SavedValue {
    pub label: String,
    /// The type annotation.
    pub ty: String,
    /// What was entered; `None` is unset.
    pub text: Option<String>,
}

/// Brings a new session back to where an earlier one was: the body of
/// `POST /restore`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Restore {
    /// The file that was chosen, relative to the root. Ignored if the session was
    /// given a file.
    pub file: Option<String>,
    /// The parameter values of files, by [`file_key`].
    pub values: BTreeMap<String, Vec<SavedValue>>,
    /// Whether the UI is dark.
    #[serde(default)]
    pub dark: Option<bool>,
    /// What was chosen for pyodide nodes, by a web UI.
    #[serde(default)]
    pub pyodide: Option<crate::state::PyodideMode>,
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

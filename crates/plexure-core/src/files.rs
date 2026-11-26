//! The files below the root directory, from which the user picks the Python file
//! to show. Directories are listed one at a time, so large trees are no problem.

use serde::{Deserialize, Serialize};
use std::path::{Component, Path, PathBuf};

/// Asks for what a directory below the root contains.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct DirQuery {
    /// Relative to the root, with `/` between names; empty for the root itself.
    pub dir: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Entry {
    pub name: String,
    pub is_dir: bool,
}

/// The answer to a [`DirQuery`]: the entries, or why they cannot be listed.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Listing {
    pub query: DirQuery,
    pub entries: Result<Vec<Entry>, String>,
}

/// The path of `relative` below `root`. Refuses anything that would not stay
/// below it, such as `..` or an absolute path.
pub fn resolve(root: &Path, relative: &str) -> Result<PathBuf, String> {
    let relative_path = Path::new(relative);
    if relative_path
        .components()
        .all(|c| matches!(c, Component::Normal(_)))
    {
        Ok(root.join(relative_path))
    } else {
        Err(format!("`{relative}` is not a path below the root"))
    }
}

/// Whether the browser shows the file or directory called `name`.
fn listed(name: &str, is_dir: bool) -> bool {
    if name.starts_with('.') || name == "__pycache__" {
        return false;
    }
    is_dir || Path::new(name).extension().is_some_and(|e| e == "py")
}

/// The directories and Python files in `dir` (below `root`): directories first,
/// both ordered by name. Hidden ones are left out.
pub fn list(root: &Path, dir: &str) -> Result<Vec<Entry>, String> {
    let path = resolve(root, dir)?;
    let read = std::fs::read_dir(&path).map_err(|e| format!("cannot list `{dir}`: {e}"))?;
    let mut entries: Vec<Entry> = read
        .filter_map(Result::ok)
        .filter_map(|entry| {
            // Names that are not Unicode cannot be sent to a UI.
            let name = entry.file_name().into_string().ok()?;
            // Follows symbolic links.
            let is_dir = entry.path().is_dir();
            listed(&name, is_dir).then_some(Entry { name, is_dir })
        })
        .collect();
    entries.sort_by_cached_key(|e| (!e.is_dir, e.name.to_lowercase(), e.name.clone()));
    Ok(entries)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stays_below_the_root() {
        let root = Path::new("/r");
        assert_eq!(resolve(root, "a/b.py"), Ok("/r/a/b.py".into()));
        assert_eq!(resolve(root, ""), Ok("/r".into()));
        for bad in ["..", "a/../../b.py", "/etc/passwd", "./a.py"] {
            assert!(resolve(root, bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn lists_directories_and_python_files() {
        let root = std::env::temp_dir().join(format!("plexure-files-{}", std::process::id()));
        for dir in ["sub", "Zed", ".hidden", "__pycache__"] {
            std::fs::create_dir_all(root.join(dir)).unwrap();
        }
        for file in ["b.py", "A.py", "notes.txt", ".secret.py", "sub/c.py"] {
            std::fs::write(root.join(file), "").unwrap();
        }
        let names = |dir: &str| -> Vec<(String, bool)> {
            let entries = list(&root, dir).unwrap();
            entries.into_iter().map(|e| (e.name, e.is_dir)).collect()
        };
        assert_eq!(
            names(""),
            [
                ("sub".into(), true),
                ("Zed".into(), true),
                ("A.py".into(), false),
                ("b.py".into(), false),
            ]
        );
        assert_eq!(names("sub"), [("c.py".into(), false)]);
        assert!(list(&root, "nope").is_err());
        std::fs::remove_dir_all(root).unwrap();
    }
}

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

/// Asks what directories there are in one, to choose another root. Unlike a
/// [`DirQuery`] it is not limited to the root.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct FolderQuery {
    /// Absolute, relative to the root, or starting with `~`.
    pub path: String,
}

/// The answer to a [`FolderQuery`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Folders {
    pub query: FolderQuery,
    /// The directory asked about, as an absolute path.
    pub path: String,
    /// The one it is in.
    pub parent: Option<String>,
    /// The directories in it, with their paths; or why they cannot be listed.
    pub entries: Result<Vec<(String, String)>, String>,
}

/// The directory `path` stands for: below `home` if it starts with `~`, else below
/// `root` if it is relative.
pub fn folder_path(root: &Path, home: Option<&Path>, path: &str) -> PathBuf {
    let path = path.trim();
    let expanded = match (path.strip_prefix('~'), home) {
        (Some(""), Some(home)) => home.to_owned(),
        (Some(rest), Some(home)) if rest.starts_with('/') => home.join(&rest[1..]),
        _ => root.join(path),
    };
    // Without `..`, which names would keep.
    expanded.canonicalize().unwrap_or(expanded)
}

/// The directories in [`folder_path`], ordered by name. Hidden ones are left out.
pub fn folders(root: &Path, home: Option<&Path>, query: FolderQuery) -> Folders {
    let dir = folder_path(root, home, &query.path);
    let entries = std::fs::read_dir(&dir)
        .map_err(|e| format!("cannot list {}: {e}", dir.display()))
        .map(|read| {
            let mut entries: Vec<(String, String)> = read
                .filter_map(Result::ok)
                .filter_map(|entry| {
                    let name = entry.file_name().into_string().ok()?;
                    let path = entry.path();
                    let shown = path.is_dir() && listed(&name, true);
                    shown.then(|| Some((name, path.to_str()?.to_owned())))?
                })
                .collect();
            entries.sort_by_cached_key(|(name, _)| (name.to_lowercase(), name.clone()));
            entries
        });
    Folders {
        query,
        path: dir.display().to_string(),
        parent: dir.parent().map(|p| p.display().to_string()),
        entries,
    }
}

/// How many entries of a directory are told about at most.
const MAX_PATHS: usize = 2000;

/// Asks what files and directories there are in one, to pick a path from.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct PathQuery {
    /// Absolute, relative to the working directory, or starting with `~`; empty
    /// for the working directory.
    pub dir: String,
    /// Also those whose names start with a dot.
    pub hidden: bool,
}

/// The answer to a [`PathQuery`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PathListing {
    pub query: PathQuery,
    /// The directory asked about, as an absolute path.
    pub path: String,
    /// The one it is in, if that may be asked about.
    pub parent: Option<String>,
    /// What the path of an entry starts with, before its name: empty in the
    /// working directory, relative below it and else absolute.
    pub prefix: String,
    /// Directories first, both ordered by name; or why they cannot be listed.
    pub entries: Result<Vec<Entry>, String>,
    /// There are more entries than are told about.
    pub incomplete: bool,
}

/// `path` without `.` and `..`, taken by the names alone: what is below a
/// directory by its names stays so, whatever links there are.
fn normalized(path: &Path) -> PathBuf {
    let mut found = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                found.pop();
            }
            other => found.push(other),
        }
    }
    found
}

/// What there is to pick paths from in a directory. Paths are relative to `cwd`
/// (absolute), where the node functions run. With `root` (absolute), nothing
/// outside it is listed: the web server relies on that.
pub fn browse(
    cwd: &Path,
    home: Option<&Path>,
    root: Option<&Path>,
    query: PathQuery,
) -> PathListing {
    let cwd = normalized(cwd);
    let root = root.map(normalized);
    let within = |path: &Path| root.as_ref().is_none_or(|root| path.starts_with(root));
    let asked = query.dir.as_str();
    let dir = match (asked.strip_prefix('~'), home) {
        (Some(""), Some(home)) => home.to_owned(),
        (Some(rest), Some(home)) if rest.starts_with('/') => home.join(&rest[1..]),
        _ => cwd.join(asked),
    };
    let mut dir = normalized(&dir);
    if asked.is_empty()
        && !within(&dir)
        && let Some(root) = &root
    {
        dir.clone_from(root);
    }
    let text = |path: &Path| path.display().to_string();
    let prefix = match dir.strip_prefix(&cwd) {
        Ok(below) if below.as_os_str().is_empty() => String::new(),
        Ok(below) => format!("{}/", text(below)),
        Err(_) => format!("{}/", text(&dir).trim_end_matches('/')),
    };
    let mut incomplete = false;
    let entries = if within(&dir) {
        std::fs::read_dir(&dir)
            .map_err(|e| format!("cannot list {}: {e}", dir.display()))
            .map(|read| {
                let mut entries: Vec<Entry> = read
                    .filter_map(Result::ok)
                    .filter_map(|entry| {
                        let name = entry.file_name().into_string().ok()?;
                        let shown = query.hidden || !name.starts_with('.');
                        shown.then(|| Entry {
                            is_dir: entry.path().is_dir(),
                            name,
                        })
                    })
                    .collect();
                entries.sort_by_cached_key(|e| (!e.is_dir, e.name.to_lowercase(), e.name.clone()));
                incomplete = entries.len() > MAX_PATHS;
                entries.truncate(MAX_PATHS);
                entries
            })
    } else {
        Err("it is outside the root folder, where browsing is not allowed".into())
    };
    PathListing {
        path: text(&dir),
        parent: dir.parent().filter(|p| within(p)).map(text),
        prefix,
        entries,
        incomplete,
        query,
    }
}

/// Whether the browser shows the file or directory called `name`.
pub(crate) fn listed(name: &str, is_dir: bool) -> bool {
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
    fn lists_folders_anywhere() {
        let top = std::env::temp_dir().join(format!("plexure-folders-{}", std::process::id()));
        for dir in ["root/b", "root/A", "root/.hidden", "home/x"] {
            std::fs::create_dir_all(top.join(dir)).unwrap();
        }
        std::fs::write(top.join("root/file.py"), "").unwrap();
        let top = top.canonicalize().unwrap();
        let (root, home) = (top.join("root"), top.join("home"));
        let ask = |path: &str| folders(&root, Some(&home), FolderQuery { path: path.into() });
        let names = |found: Folders| -> Vec<String> {
            found.entries.unwrap().into_iter().map(|(n, _)| n).collect()
        };
        assert_eq!(names(ask("")), ["A", "b"]);
        assert_eq!(ask("..").path, top.display().to_string());
        assert_eq!(names(ask("~")), ["x"]);
        assert_eq!(ask("~/x").path, home.join("x").display().to_string());
        assert_eq!(ask("b").parent, Some(root.display().to_string()));
        assert!(ask("file.py").entries.is_err());
        assert!(ask("/nowhere/at/all").entries.is_err());
        std::fs::remove_dir_all(top).unwrap();
    }

    #[test]
    fn browses_paths_within_the_root() {
        let top = std::env::temp_dir().join(format!("plexure-browse-{}", std::process::id()));
        for dir in ["work/data", "work/.hidden", "else"] {
            std::fs::create_dir_all(top.join(dir)).unwrap();
        }
        std::fs::write(top.join("work/b.csv"), "").unwrap();
        let cwd = top.join("work");
        let ask = |root: Option<&Path>, dir: &str, hidden| {
            let query = PathQuery {
                dir: dir.into(),
                hidden,
            };
            browse(&cwd, Some(&top.join("else")), root, query)
        };
        let names = |found: &PathListing| -> Vec<String> {
            let entries = found.entries.as_ref().unwrap();
            entries.iter().map(|e| e.name.clone()).collect()
        };
        let here = ask(Some(&cwd), "", false);
        assert_eq!(names(&here), ["data", "b.csv"]);
        assert_eq!((here.prefix.as_str(), here.parent), ("", None));
        assert_eq!(
            names(&ask(Some(&cwd), "", true)),
            [".hidden", "data", "b.csv"]
        );
        assert_eq!(ask(Some(&cwd), "data", false).prefix, "data/");
        assert_eq!(ask(Some(&cwd), "data/..", false).prefix, "");
        for outside in ["..", "data/../..", "/", "~"] {
            assert!(
                ask(Some(&cwd), outside, false).entries.is_err(),
                "{outside}"
            );
        }
        let anywhere = ask(None, "../else", false);
        assert_eq!(anywhere.prefix, format!("{}/", top.join("else").display()));
        assert_eq!(anywhere.parent, Some(top.display().to_string()));
        assert_eq!(ask(None, "/", false).prefix, "/");
        // A root which the working directory is not in: start there.
        let else_ = top.join("else");
        assert_eq!(
            ask(Some(&else_), "", false).path,
            else_.display().to_string()
        );
        std::fs::remove_dir_all(top).unwrap();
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

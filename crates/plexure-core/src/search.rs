//! Finds the Python files below the root, all or those which define Plexure nodes.
//! The latter by reading them: importing would run whatever they do.

use crate::files::listed;
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use std::io::Read;
use std::path::Path;

/// How many files and directories are looked at before giving up.
const MAX_ENTRIES: usize = 50_000;
/// Larger files are not read.
const MAX_SIZE: u64 = 1 << 20;

/// Asks which Python files there are below the root.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SearchQuery {
    /// Tells answers apart: only that to the latest query counts.
    pub request: u64,
    /// Only those which define nodes.
    pub nodes_only: bool,
}

/// The answer to a [`SearchQuery`]: what was found, or why nothing could be.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Search {
    pub query: SearchQuery,
    pub found: Result<Found, String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Found {
    /// Relative to the root, with `/` between names, ordered by file name.
    pub files: Vec<String>,
    /// Whether there was too much below the root to look at all of it.
    pub incomplete: bool,
}

/// The Python files below `root`, or those which [`defines_nodes`]. Leaves out what the file browser
/// does not show, installed packages and virtual environments, and does not follow
/// links to directories (which may lead anywhere, also in circles).
pub fn find(root: &Path, nodes_only: bool) -> Result<Found, String> {
    find_in(root, nodes_only, MAX_ENTRIES)
}

fn find_in(root: &Path, nodes_only: bool, mut left: usize) -> Result<Found, String> {
    std::fs::read_dir(root).map_err(|e| format!("cannot list {}: {e}", root.display()))?;
    let mut found = Found::default();
    // Breadth first, so that what is near the root is found when giving up.
    let mut dirs = VecDeque::from([(root.to_owned(), String::new())]);
    'search: while let Some((dir, prefix)) = dirs.pop_front() {
        // What cannot be read has no nodes to show.
        let Ok(read) = std::fs::read_dir(&dir) else {
            continue;
        };
        let mut entries: Vec<_> = read.filter_map(Result::ok).collect();
        entries.sort_by_key(std::fs::DirEntry::file_name);
        for entry in entries {
            if left == 0 {
                found.incomplete = true;
                break 'search;
            }
            left -= 1;
            let Ok(name) = entry.file_name().into_string() else {
                continue;
            };
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            let path = entry.path();
            if kind.is_dir() {
                let installed = matches!(name.as_str(), "node_modules" | "site-packages")
                    || path.join("pyvenv.cfg").exists();
                if listed(&name, true) && !installed {
                    dirs.push_back((path, format!("{prefix}{name}/")));
                }
            } else if listed(&name, false) && shown(&path, nodes_only) {
                found.files.push(format!("{prefix}{name}"));
            }
        }
    }
    found.files.sort_by_cached_key(|path| {
        let name = path.rsplit('/').next().unwrap_or(path);
        (name.to_lowercase(), path.clone())
    });
    Ok(found)
}

/// Whether the file at `path` is one to pick: a regular file, or with
/// `nodes_only` one which has nodes, and no library of nodes, which is not shown
/// by itself.
fn shown(path: &Path, nodes_only: bool) -> bool {
    match read_source(path) {
        Some(source) => !is_library(&source) && (!nodes_only || defines_nodes(&source)),
        // Too large to tell.
        None => !nodes_only && path.is_file(),
    }
}

/// The text of a file, unless it is too large or not a regular file (reading a
/// pipe would not end).
pub(crate) fn read_source(path: &Path) -> Option<String> {
    let metadata = std::fs::metadata(path).ok()?;
    if !metadata.is_file() || metadata.len() > MAX_SIZE {
        return None;
    }
    let mut bytes = Vec::new();
    let file = std::fs::File::open(path).ok()?;
    file.take(MAX_SIZE).read_to_end(&mut bytes).ok()?;
    Some(String::from_utf8_lossy(&bytes).into_owned())
}

/// Whether the Python source decorates something with Plexure's `node`, under
/// whatever names it imports `plexure` or `node`. It looks at lines only, so that
/// for instance an example in a docstring counts too.
pub fn defines_nodes(source: &str) -> bool {
    // What a decorator may call `node`.
    let mut names: Vec<String> = Vec::new();
    let mut lines = source.trim_start_matches('\u{feff}').lines();
    while let Some(line) = lines.next() {
        let line = code(line);
        note_imports(line, &mut lines, "node", &mut names);
        if let Some(decorator) = line.strip_prefix('@') {
            let name = decorator.split('(').next().unwrap_or_default().trim();
            if names.iter().any(|n| n == name) {
                return true;
            }
        }
    }
    false
}

/// Whether the Python source says it is a library of nodes, by a line
/// `plexure.library()` which is not indented, under whatever names it imports
/// `plexure` or `library`. What is in strings of several lines does not count.
pub fn is_library(source: &str) -> bool {
    let mut names: Vec<String> = Vec::new();
    let mut lines = source.trim_start_matches('\u{feff}').lines();
    // The quotes of the string the line is in, if it is in one.
    let mut quoted: Option<&str> = None;
    while let Some(line) = lines.next() {
        let inside = quoted.is_some();
        for quotes in ["\"\"\"", "\'\'\'"] {
            if quoted.is_none_or(|q| q == quotes) && line.matches(quotes).count() % 2 == 1 {
                quoted = match quoted {
                    Some(_) => None,
                    None => Some(quotes),
                };
            }
        }
        if inside || line.starts_with(char::is_whitespace) {
            continue;
        }
        let line = code(line);
        note_imports(line, &mut lines, "library", &mut names);
        let called = line.strip_suffix("()").map(str::trim_end);
        if called.is_some_and(|called| names.iter().any(|n| n == called)) {
            return true;
        }
    }
    false
}

/// If `line` imports Plexure or its `wanted`, notes in `names` what that is
/// called from then on. `lines` are those after it, for a list in parentheses.
fn note_imports<'a>(
    line: &str,
    lines: &mut impl Iterator<Item = &'a str>,
    wanted: &str,
    names: &mut Vec<String>,
) {
    if let Some(modules) = line.strip_prefix("import ") {
        for (module, alias) in modules.split(',').map(imported) {
            if module == "plexure" || module.starts_with("plexure.") {
                names.push(format!("{}.{wanted}", alias.unwrap_or("plexure")));
            }
        }
    } else if let Some(rest) = line.strip_prefix("from plexure import ") {
        let mut list = rest.to_owned();
        if list.starts_with('(') {
            while !list.contains(')') {
                let Some(next) = lines.next() else { break };
                list.push(' ');
                list.push_str(code(next));
            }
        }
        let list = list.trim_matches(['(', ')', ' ']);
        for (name, alias) in list.split(',').map(imported) {
            if name == wanted || name == "*" {
                names.push(alias.unwrap_or(wanted).to_owned());
            }
        }
    }
}

/// A line without indentation and comment.
fn code(line: &str) -> &str {
    line.split('#').next().unwrap_or_default().trim()
}

/// `name` or `name as alias`.
fn imported(item: &str) -> (&str, Option<&str>) {
    let mut words = item.split_whitespace();
    let name = words.next().unwrap_or_default();
    let alias = (words.next() == Some("as")).then(|| words.next()).flatten();
    (name, alias)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recognizes_nodes() {
        for source in [
            "import plexure\n\n@plexure.node()\ndef a() -> int: ...",
            "import plexure as px\n@px.node(cache=True)  # kept\ndef a(): ...",
            "import os, plexure\n@plexure.node\ndef a(): ...",
            "from plexure import Parameter, node\n@node()\ndef a(): ...",
            "from plexure import node as step\n@step()\ndef a(): ...",
            "from plexure import (\n    Parameter,  # one\n    node,\n)\n@node()\ndef a(): ...",
            "from plexure import *\n@node()\ndef a(): ...",
            "\u{feff}import plexure\r\nif True:\r\n    @plexure.node(\r\n    )\r\n    def a(): ...",
        ] {
            assert!(defines_nodes(source), "{source:?}");
        }
        for source in [
            "",
            "import plexure\nx = plexure.Parameter[int]()",
            "import plexure\n# @plexure.node()",
            "from other import node\n@node()\ndef a(): ...",
            "from plexure import Image\n@node()\ndef a(): ...",
            "import plexure_extra\n@plexure_extra.node()\ndef a(): ...",
            "import plexure\n@plexure.nodes()\ndef a(): ...",
        ] {
            assert!(!defines_nodes(source), "{source:?}");
        }
    }

    #[test]
    fn recognizes_libraries() {
        for source in [
            "import plexure\n\nplexure.library()  # not opened by itself\n",
            "import plexure as px\n\"\"\"Doc.\"\"\"\npx.library()",
            "from plexure import library, node\nlibrary()",
        ] {
            assert!(is_library(source), "{source:?}");
        }
        for source in [
            "import plexure",
            "import plexure\n# plexure.library()",
            "import plexure\ndef f():\n    plexure.library()",
            "\"\"\"\nimport plexure\nplexure.library()\n\"\"\"",
            "other.library()",
        ] {
            assert!(!is_library(source), "{source:?}");
        }
    }

    #[test]
    fn finds_files_with_nodes_below_the_root() {
        let top = std::env::temp_dir().join(format!("plexure-modules-{}", std::process::id()));
        let root = top.join("root");
        let nodes = "import plexure\n@plexure.node()\ndef a() -> int: ...\n";
        for (file, source) in [
            ("root/z.py", nodes),
            ("root/other.py", "import os\n"),
            ("root/notes.txt", nodes),
            ("root/deep/er/B.py", nodes),
            ("root/.hidden/c.py", nodes),
            ("root/env/pyvenv.cfg", ""),
            ("root/env/d.py", nodes),
            ("root/lib/site-packages/e.py", nodes),
            ("outside/f.py", nodes),
        ] {
            let path = top.join(file);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, source).unwrap();
        }
        #[cfg(unix)]
        for (target, link) in [(top.join("outside"), "out"), (root.clone(), "deep/loop")] {
            std::os::unix::fs::symlink(target, root.join(link)).unwrap();
        }
        let all = find(&root, false).unwrap();
        assert_eq!(all.files, ["deep/er/B.py", "other.py", "z.py"]);
        let found = find(&root, true).unwrap();
        assert_eq!(found.files, ["deep/er/B.py", "z.py"]);
        assert!(!found.incomplete);
        assert!(find_in(&root, true, 2).unwrap().incomplete);
        assert!(find(&root.join("nowhere"), true).is_err());
        std::fs::remove_dir_all(top).unwrap();
    }
}

// The files results were computed from: of each path a parameter has as its
// value, and of each a run said it reads, what told it apart when it was last
// looked at. The engine does not
// read the disk itself; it is given something which does.

use crate::protocol::{FileStates, Files};
use std::cell::RefCell;
use std::collections::BTreeMap;

/// Tells apart what a file is now from what it was.
pub trait FileStamps: Send {
    /// `None` if there is no file or directory at `path` which can be looked at.
    /// That of a directory starts with [`DIRECTORY`]. The worker makes the same
    /// ones (`plexure/_track.py`).
    fn stamp(&self, path: &str) -> Option<String>;
}

/// What the stamps of directories start with, which say when an entry was last
/// added or removed.
pub const DIRECTORY: &str = "dir:";

/// How often in a row a file may change while what reads it is computed, before
/// computing again for that is given up: a node which writes the file it takes
/// would otherwise never be done.
const CHANGES_DURING_RUNS: u32 = 2;

impl std::fmt::Debug for dyn FileStamps {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("FileStamps")
    }
}

#[derive(Debug, Default)]
pub(super) struct Stamps {
    source: Option<Box<dyn FileStamps>>,
    /// Looked at when first asked for, and by [`Self::refresh`] after that.
    known: RefCell<BTreeMap<String, Option<String>>>,
    during_runs: BTreeMap<String, u32>,
    /// Of an engine which cannot look at the disk: what another says of the files
    /// the results it takes were computed from.
    followed: FileStates,
}

impl Stamps {
    pub(super) fn set_source(&mut self, source: Box<dyn FileStamps>) {
        self.source = Some(source);
        self.known.get_mut().clear();
    }

    /// The stamp of the file at `path`, if there is one: not of a directory.
    pub(super) fn of(&self, path: &str) -> Option<String> {
        self.now(path).filter(|stamp| !stamp.starts_with(DIRECTORY))
    }

    /// The stamp of what is at `path`, which is looked at again from now on.
    pub(super) fn now(&self, path: &str) -> Option<String> {
        let source = self.source.as_ref()?;
        let mut known = self.known.borrow_mut();
        if let Some(stamp) = known.get(path) {
            return stamp.clone();
        }
        let stamp = source.stamp(path);
        known.insert(path.to_owned(), stamp.clone());
        stamp
    }

    /// Whether `files` are as they were: what was computed from them holds.
    pub(super) fn hold(&self, files: &Files) -> bool {
        self.changed_of(&files.watched).is_empty() && self.changed_of(&files.unwatched).is_empty()
    }

    /// Those of `files` which are not as they were.
    pub(super) fn changed_of(&self, files: &FileStates) -> Vec<String> {
        let changed = |(path, stamp): (&String, &Option<String>)| {
            let same = match self.source {
                Some(_) => self.now(path) == *stamp,
                None => self.followed.get(path) == Some(stamp),
            };
            (!same).then(|| path.clone())
        };
        files.iter().filter_map(changed).collect()
    }

    /// Adds what `from` was computed from to what `into` was. Of a file they saw
    /// differently it says what does not hold, if either does not.
    pub(super) fn merge(&self, into: &mut Files, from: &Files) {
        let maps = [
            (&mut into.watched, &from.watched),
            (&mut into.unwatched, &from.unwatched),
        ];
        for (into, from) in maps {
            for (path, stamp) in from {
                let one = FileStates::from([(path.clone(), stamp.clone())]);
                if !into.contains_key(path) || !self.changed_of(&one).is_empty() {
                    into.extend(one);
                }
            }
        }
    }

    /// Takes what another engine says of files.
    pub(super) fn follow(&mut self, files: FileStates) {
        self.followed = files;
    }

    /// Looks at the files again; the paths of those which are not as before.
    pub(super) fn refresh(&mut self) -> Vec<String> {
        let Some(source) = &self.source else {
            return Vec::new();
        };
        let mut changed = Vec::new();
        for (path, stamp) in self.known.get_mut() {
            let now = source.stamp(path);
            if now != *stamp {
                *stamp = now;
                changed.push(path.clone());
            }
        }
        changed
    }

    /// Notes a change of `path` seen while a run which reads it was `underway`
    /// or not; whether to compute again for it.
    pub(super) fn recompute(&mut self, path: &str, underway: bool) -> bool {
        if !underway {
            self.during_runs.remove(path);
            return true;
        }
        let count = self.during_runs.entry(path.to_owned()).or_default();
        *count += 1;
        *count <= CHANGES_DURING_RUNS
    }
}

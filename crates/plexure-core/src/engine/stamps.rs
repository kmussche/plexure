// The files results were computed from: of each path a parameter has as its
// value, what told it apart when it was last looked at. The engine does not
// read the disk itself; it is given something which does.

use std::cell::RefCell;
use std::collections::BTreeMap;

/// Tells apart what a file is now from what it was.
pub trait FileStamps: Send {
    /// `None` if `path` is not a file which can be looked at.
    fn stamp(&self, path: &str) -> Option<String>;
}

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
}

impl Stamps {
    pub(super) fn set_source(&mut self, source: Box<dyn FileStamps>) {
        self.source = Some(source);
        self.known.get_mut().clear();
    }

    /// The stamp of the file at `path`, if there is one.
    pub(super) fn of(&self, path: &str) -> Option<String> {
        let source = self.source.as_ref()?;
        let mut known = self.known.borrow_mut();
        if let Some(stamp) = known.get(path) {
            return stamp.clone();
        }
        let stamp = source.stamp(path);
        known.insert(path.to_owned(), stamp.clone());
        stamp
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

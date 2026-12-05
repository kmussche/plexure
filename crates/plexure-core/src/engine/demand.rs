//! What is in view, which nodes keep what they display, and what that was.

use super::Display;
use crate::graph::NodeId;
use crate::protocol::RunId;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Debug, Default)]
pub(super) struct Demand {
    /// The names of the nodes whose results are in view, for the lazy ones.
    demanded: BTreeSet<String>,
    /// Lazy nodes asked to be computed once, until their inputs change.
    wanted: BTreeSet<NodeId>,
    /// The names of the nodes whose displays are kept. Their results are neither
    /// cached nor stored, as what a run displays is only there if it runs.
    debug: BTreeSet<String>,
    /// What those have displayed, by node.
    displays: BTreeMap<NodeId, Display>,
}

impl Demand {
    /// Takes the names of the nodes in view; whether they are others than before.
    pub(super) fn set_demanded(&mut self, demanded: &BTreeSet<String>) -> bool {
        if self.demanded == *demanded {
            return false;
        }
        self.demanded.clone_from(demanded);
        true
    }

    pub(super) fn is_demanded(&self, name: &str) -> bool {
        self.demanded.contains(name)
    }

    /// The lazy node is to be computed once.
    pub(super) fn want(&mut self, node: NodeId) {
        self.wanted.insert(node);
    }

    pub(super) fn unwant(&mut self, node: NodeId) {
        self.wanted.remove(&node);
    }

    pub(super) fn is_wanted(&self, node: NodeId) -> bool {
        self.wanted.contains(&node)
    }

    pub(super) fn clear_wanted(&mut self) {
        self.wanted.clear();
    }

    /// Takes the names of the nodes which keep what they display: those which
    /// were, if they are others than now.
    pub(super) fn set_debug(&mut self, names: &BTreeSet<String>) -> Option<BTreeSet<String>> {
        (self.debug != *names).then(|| std::mem::replace(&mut self.debug, names.clone()))
    }

    pub(super) fn is_debug(&self, name: &str) -> bool {
        self.debug.contains(name)
    }

    /// Forgets what `node` displayed; returns the runs to have the worker forget.
    pub(super) fn drop_display(&mut self, node: NodeId) -> Vec<RunId> {
        match self.displays.remove(&node) {
            Some(display) => vec![display.run, display.source],
            None => Vec::new(),
        }
    }

    /// What nodes have displayed.
    pub(super) fn displays(&self) -> &BTreeMap<NodeId, Display> {
        &self.displays
    }

    /// What `node` has displayed now: what it displayed before.
    pub(super) fn show(&mut self, node: NodeId, display: Display) -> Option<Display> {
        self.displays.insert(node, display)
    }

    pub(super) fn clear_displays(&mut self) {
        self.displays.clear();
    }

    /// Forgets what is in view and wanted, before switching to an unrelated graph.
    pub(super) fn forget(&mut self) {
        self.demanded.clear();
        self.wanted.clear();
    }
}

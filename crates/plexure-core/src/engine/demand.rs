//! What is in view, by context, which nodes keep what they display (in the
//! main context), and what that was.

use super::Display;
use super::instances::{ContextId, ROOT};
use crate::graph::NodeId;
use crate::protocol::RunId;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Debug, Default)]
pub(super) struct Demand {
    /// The names of the nodes whose results are in view, by context: in the
    /// root for the lazy ones, in the others for all.
    demanded: BTreeMap<ContextId, BTreeSet<String>>,
    /// Of those, by context, the names of the nodes whose results are in a tab
    /// in front.
    visible: BTreeMap<ContextId, BTreeSet<String>>,
    /// Nodes asked to be computed once in a context, until their inputs
    /// change: in the root lazy ones.
    wanted: BTreeSet<(ContextId, NodeId)>,
    /// The names of the nodes whose displays are kept. Their results are neither
    /// cached nor stored, as what a run displays is only there if it runs.
    debug: BTreeSet<String>,
    /// What those have displayed, by node.
    displays: BTreeMap<NodeId, Display>,
}

impl Demand {
    /// Takes the names of the nodes in view in `context`; whether they are
    /// others than before.
    pub(super) fn set_demanded(&mut self, context: ContextId, demanded: &BTreeSet<String>) -> bool {
        let empty = BTreeSet::new();
        if self.demanded.get(&context).unwrap_or(&empty) == demanded {
            return false;
        }
        match demanded.is_empty() {
            true => self.demanded.remove(&context),
            false => self.demanded.insert(context, demanded.clone()),
        };
        true
    }

    /// Takes the names of the nodes in a tab in front in `context`; whether
    /// they are others than before.
    pub(super) fn set_visible(&mut self, context: ContextId, visible: &BTreeSet<String>) -> bool {
        let empty = BTreeSet::new();
        if self.visible.get(&context).unwrap_or(&empty) == visible {
            return false;
        }
        match visible.is_empty() {
            true => self.visible.remove(&context),
            false => self.visible.insert(context, visible.clone()),
        };
        true
    }

    /// The names of the nodes in a tab in front in `context`.
    pub(super) fn visible(&self, context: ContextId) -> impl Iterator<Item = &String> {
        self.visible.get(&context).into_iter().flatten()
    }

    pub(super) fn is_demanded(&self, context: ContextId, name: &str) -> bool {
        self.demanded
            .get(&context)
            .is_some_and(|names| names.contains(name))
    }

    /// The names of the nodes in view in `context`.
    pub(super) fn demanded(&self, context: ContextId) -> impl Iterator<Item = &String> {
        self.demanded.get(&context).into_iter().flatten()
    }

    /// The node is to be computed once in `context`.
    pub(super) fn want(&mut self, context: ContextId, node: NodeId) {
        self.wanted.insert((context, node));
    }

    pub(super) fn unwant(&mut self, context: ContextId, node: NodeId) {
        self.wanted.remove(&(context, node));
    }

    pub(super) fn is_wanted(&self, context: ContextId, node: NodeId) -> bool {
        self.wanted.contains(&(context, node))
    }

    /// The nodes wanted in `context`.
    pub(super) fn wanted(&self, context: ContextId) -> impl Iterator<Item = NodeId> + '_ {
        let wanted = self.wanted.iter();
        wanted
            .filter(move |(c, _)| *c == context)
            .map(|&(_, node)| node)
    }

    pub(super) fn clear_wanted(&mut self) {
        self.wanted.clear();
    }

    /// Forgets what is in view and wanted in a context which is gone.
    pub(super) fn drop_context(&mut self, context: ContextId) {
        self.demanded.remove(&context);
        self.visible.remove(&context);
        self.wanted.retain(|&(c, _)| c != context);
    }

    /// Forgets what is in view in the contexts below the root but `main` (see
    /// `Engine::set_main`), which is made again with the same id.
    pub(super) fn drop_children(&mut self, main: ContextId) {
        let kept = |c: ContextId| c == ROOT || c == main;
        self.demanded.retain(|&c, _| kept(c));
        self.visible.retain(|&c, _| kept(c));
        self.wanted.retain(|&(c, _)| kept(c));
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
        self.visible.clear();
        self.wanted.clear();
    }
}

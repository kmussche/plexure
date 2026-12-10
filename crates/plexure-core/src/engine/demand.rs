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
    /// The names of the nodes whose displays are kept in a context, by context
    /// (not the contexts below it: whoever says which nodes keep their displays
    /// names every context). Their results are neither cached nor stored, as
    /// what a run displays is only there if it runs.
    debug: BTreeMap<ContextId, BTreeSet<String>>,
    /// What those have displayed, by context and node. Contexts which agree on
    /// a node's values and keep its display share the run and what it shows.
    displays: BTreeMap<(ContextId, NodeId), Display>,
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

    /// Forgets what is in view and wanted in a context which is gone, and what
    /// it kept the displays of; returns what it had displayed.
    pub(super) fn drop_context(&mut self, context: ContextId) -> Vec<Display> {
        self.demanded.remove(&context);
        self.visible.remove(&context);
        self.wanted.retain(|&(c, _)| c != context);
        self.debug.remove(&context);
        let shown: Vec<(ContextId, NodeId)> = self
            .displays
            .keys()
            .filter(|(c, _)| *c == context)
            .copied()
            .collect();
        shown
            .into_iter()
            .filter_map(|key| self.displays.remove(&key))
            .collect()
    }

    /// Forgets what is in view in the contexts below the root but `main` (see
    /// `Engine::set_main`), which is made again with the same id.
    pub(super) fn drop_children(&mut self, main: ContextId) {
        let kept = |c: ContextId| c == ROOT || c == main;
        self.demanded.retain(|&c, _| kept(c));
        self.visible.retain(|&c, _| kept(c));
        self.wanted.retain(|&(c, _)| kept(c));
        self.debug.retain(|&c, _| kept(c));
    }

    /// Takes the names of the nodes which keep what they display in `context`:
    /// those which did, if they are others than now.
    pub(super) fn set_debug(
        &mut self,
        context: ContextId,
        names: &BTreeSet<String>,
    ) -> Option<BTreeSet<String>> {
        let before = self.debug.get(&context).cloned().unwrap_or_default();
        if before == *names {
            return None;
        }
        match names.is_empty() {
            true => self.debug.remove(&context),
            false => self.debug.insert(context, names.clone()),
        };
        Some(before)
    }

    pub(super) fn is_debug(&self, context: ContextId, name: &str) -> bool {
        self.debug
            .get(&context)
            .is_some_and(|names| names.contains(name))
    }

    /// Whether any node keeps what it displays in `context`.
    pub(super) fn is_debugging(&self, context: ContextId) -> bool {
        self.debug.contains_key(&context)
    }

    /// The names of the nodes which keep what they display in `context`.
    pub(super) fn debug(&self, context: ContextId) -> BTreeSet<String> {
        self.debug.get(&context).cloned().unwrap_or_default()
    }

    /// Forgets what `node` displayed in `context`; returns what it was.
    pub(super) fn drop_display(&mut self, context: ContextId, node: NodeId) -> Option<Display> {
        self.displays.remove(&(context, node))
    }

    /// What nodes have displayed in `context`.
    pub(super) fn displays(&self, context: ContextId) -> BTreeMap<NodeId, Display> {
        let shown = self.displays.range((context, NodeId(0))..);
        let of_it = shown.take_while(|((c, _), _)| *c == context);
        of_it.map(|(&(_, node), d)| (node, d.clone())).collect()
    }

    /// What `node` displayed in `context`.
    pub(super) fn display(&self, context: ContextId, node: NodeId) -> Option<&Display> {
        self.displays.get(&(context, node))
    }

    /// What some context has displayed in the run `run`, of `node`.
    pub(super) fn display_of(&self, node: NodeId, run: RunId) -> Option<&Display> {
        let shown = self.displays.iter();
        let mut found = shown.filter(|((_, n), d)| *n == node && d.of == run);
        found.next().map(|(_, d)| d)
    }

    /// What `node` has displayed now in `context`: what it displayed before.
    pub(super) fn show(
        &mut self,
        context: ContextId,
        node: NodeId,
        display: Display,
    ) -> Option<Display> {
        self.displays.insert((context, node), display)
    }

    /// Whether any display is made of the run `run`, as the tree of it or what
    /// the worker keeps it as.
    pub(super) fn uses(&self, run: RunId) -> bool {
        let uses = |d: &Display| d.run == run || d.source == run;
        self.displays.values().any(uses)
    }

    /// Whether a display of `run` has figures in it.
    pub(super) fn has_figures_of(&self, run: RunId) -> bool {
        let figures = |d: &&Display| d.of == run && d.shown.figures;
        self.displays.values().find(figures).is_some()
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

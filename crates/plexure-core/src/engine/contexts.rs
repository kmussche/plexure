//! The tree of contexts below the root. A context sets values of some
//! parameters and takes the others from its parent; the root (whose values are
//! in `params.rs`) has them all. What a context sees of the nodes is in
//! `instances.rs`, the graph it has in use in `chosen.rs`, what it has in view
//! in `demand.rs`.
//!
//! The engine makes contexts of its own, which nobody sees, for inputs which
//! override parameters ([`crate::graph::Input::overrides`]): such an input
//! takes the result of its node in a *hidden* context below the consumer's,
//! which sets the overridden values. There is one for every context and set of
//! overrides some node in it needs, numbered from [`FIRST_HIDDEN_CONTEXT`] on.

use super::instances::{ContextId, ROOT};
use crate::graph::{NodeId, ParamKey};
use crate::select::Selected;
use crate::value::Limits;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

/// Contexts with this id and above are the hidden ones the engine makes for
/// overrides: neither clients (below [`crate::FIRST_SESSION_CONTEXT`]) nor
/// the session (sweeps, from there on) are given one of them.
pub const FIRST_HIDDEN_CONTEXT: ContextId = 3 << 30;

/// The values an input overrides, as text.
pub(super) type Overrides = BTreeMap<ParamKey, String>;

/// How urgent what a context wants is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Priority {
    /// What the user looks at: computed at once.
    #[default]
    Foreground,
    /// Started only while nothing a foreground context wants is ready or
    /// running (sweeps). A run started is not stopped when that changes.
    Background,
}

/// A context below the root.
#[derive(Debug)]
pub(super) struct Context {
    pub(super) parent: ContextId,
    /// The values set here, as text (as [`super::Engine::set_parameter`] takes
    /// it); `None` is no value.
    pub(super) values: BTreeMap<ParamKey, Option<String>>,
    pub(super) priority: Priority,
    /// Nodes with `confirm` which run here without asking.
    pub(super) confirmed: BTreeSet<NodeId>,
    /// Of parameters nodes define, what their instances in this context last
    /// returned; until they do, what the parent has.
    pub(super) limits: BTreeMap<ParamKey, Limits>,
    /// Of optional parameters, whether their instances in this context last
    /// returned `None`; until they do, what the parent has.
    pub(super) unused: BTreeMap<ParamKey, bool>,
    /// The rows selected in this context.
    pub(super) selected: Vec<Selected>,
    /// Set for a hidden context the engine made for inputs with these
    /// overrides, which are its values.
    pub(super) overrides: Option<Overrides>,
}

impl Context {
    pub(super) fn new(
        parent: ContextId,
        values: BTreeMap<ParamKey, Option<String>>,
        priority: Priority,
        confirmed: BTreeSet<NodeId>,
    ) -> Self {
        Self {
            parent,
            values,
            priority,
            confirmed,
            limits: BTreeMap::new(),
            unused: BTreeMap::new(),
            selected: Vec::new(),
            overrides: None,
        }
    }
}

#[derive(Debug, Default)]
pub(super) struct Contexts {
    /// By id; the root is not there.
    children: BTreeMap<ContextId, Context>,
    /// How many hidden contexts were made: the next one is numbered after.
    made: ContextId,
}

impl Contexts {
    pub(super) fn get(&self, context: ContextId) -> Option<&Context> {
        self.children.get(&context)
    }

    pub(super) fn get_mut(&mut self, context: ContextId) -> Option<&mut Context> {
        self.children.get_mut(&context)
    }

    /// Whether there is such a context, the root included.
    pub(super) fn contains(&self, context: ContextId) -> bool {
        context == ROOT || self.children.contains_key(&context)
    }

    /// Whether there are contexts besides the root.
    pub(super) fn is_empty(&self) -> bool {
        self.children.is_empty()
    }

    /// All contexts, the root first, then by id.
    pub(super) fn ids(&self) -> Vec<ContextId> {
        std::iter::once(ROOT)
            .chain(self.children.keys().copied())
            .collect()
    }

    pub(super) fn priority(&self, context: ContextId) -> Priority {
        self.get(context)
            .map_or(Priority::Foreground, |c| c.priority)
    }

    pub(super) fn is_background(&self, context: ContextId) -> bool {
        self.priority(context) == Priority::Background
    }

    /// Whether `node` runs in `context` without asking.
    pub(super) fn confirms(&self, context: ContextId, node: NodeId) -> bool {
        self.get(context)
            .is_some_and(|c| c.confirmed.contains(&node))
    }

    /// Whether `context` is `ancestor` or below it.
    pub(super) fn is_within(&self, mut context: ContextId, ancestor: ContextId) -> bool {
        loop {
            if context == ancestor {
                return true;
            }
            match self.get(context) {
                Some(c) => context = c.parent,
                None => return false,
            }
        }
    }

    /// `context` and the contexts below it, parents before children.
    pub(super) fn with_descendants(&self, context: ContextId) -> Vec<ContextId> {
        let mut found = vec![context];
        let mut i = 0;
        while i < found.len() {
            let parent = found[i];
            let children = self.children.iter().filter(|(_, c)| c.parent == parent);
            found.extend(children.map(|(&id, _)| id));
            i += 1;
        }
        found
    }

    /// Adds or replaces a context.
    pub(super) fn insert(&mut self, context: ContextId, value: Context) {
        self.children.insert(context, value);
    }

    /// Removes a context and those below it; returns them, parents first.
    pub(super) fn remove(&mut self, context: ContextId) -> Vec<ContextId> {
        if !self.children.contains_key(&context) {
            return Vec::new();
        }
        let removed = self.with_descendants(context);
        for id in &removed {
            self.children.remove(id);
        }
        removed
    }

    pub(super) fn clear(&mut self) {
        self.children.clear();
    }

    /// The id of a hidden context about to be made: one which no context
    /// had before.
    pub(super) fn next_hidden(&mut self) -> ContextId {
        let id = FIRST_HIDDEN_CONTEXT.saturating_add(self.made);
        self.made = self.made.saturating_add(1);
        id
    }

    /// Whether `context` is a hidden one, see [`FIRST_HIDDEN_CONTEXT`].
    pub(super) fn is_hidden(&self, context: ContextId) -> bool {
        self.get(context).is_some_and(|c| c.overrides.is_some())
    }

    /// The hidden context below `parent` for `overrides`, if there is one.
    pub(super) fn hidden(&self, parent: ContextId, overrides: &Overrides) -> Option<ContextId> {
        let below = self.children.iter();
        let mut found = below.filter(|(_, c)| c.parent == parent);
        found
            .find(|(_, c)| c.overrides.as_ref() == Some(overrides))
            .map(|(&id, _)| id)
    }

    /// The hidden contexts right below `parent`, with their overrides.
    pub(super) fn hidden_below(&self, parent: ContextId) -> Vec<(ContextId, Overrides)> {
        let below = self.children.iter().filter(|(_, c)| c.parent == parent);
        let hidden = below.filter_map(|(&id, c)| Some((id, c.overrides.clone()?)));
        hidden.collect()
    }

    /// `context` if it is not hidden, else the first context above it which
    /// is not: whose work it is.
    pub(super) fn visible(&self, mut context: ContextId) -> ContextId {
        while let Some(found) = self.get(context).filter(|c| c.overrides.is_some()) {
            context = found.parent;
        }
        context
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn child(parent: ContextId) -> Context {
        Context::new(
            parent,
            BTreeMap::new(),
            Priority::Foreground,
            BTreeSet::new(),
        )
    }

    #[test]
    fn contexts_form_a_tree_below_the_root() {
        let mut contexts = Contexts::default();
        contexts.insert(1, child(ROOT));
        contexts.insert(2, child(1));
        contexts.insert(3, child(ROOT));
        assert_eq!(contexts.ids(), [ROOT, 1, 2, 3]);
        assert_eq!(contexts.with_descendants(ROOT), [ROOT, 1, 3, 2]);
        assert!(contexts.is_within(2, 1) && contexts.is_within(2, ROOT));
        assert!(!contexts.is_within(3, 1));
        assert_eq!(contexts.remove(1), [1, 2]);
        assert_eq!(contexts.ids(), [ROOT, 3]);
        assert!(contexts.remove(ROOT).is_empty());
    }
}

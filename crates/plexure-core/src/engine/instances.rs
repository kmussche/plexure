//! The states of what is computed. An [`Instance`] is a node with the values of
//! exactly what its result depends on; every context (the root and the
//! contexts below it) resolves each node to one
//! ([`Resolved`]). States are kept per instance, and what a context sees of a
//! node is the state of the instance it resolves to: contexts resolving a node
//! to the same instance share its state. A node a context cannot resolve to an
//! instance yet (a value is missing, or a decision) has a state of the
//! context's own.
//!
//! The engine decides when a node is resolved again (see `Engine::resolve`): a
//! node whose state is settled keeps its instance until that state is dropped
//! or the context lets go of it ([`Instances::release_in`]). There is a state
//! only for instances some context resolves to: one which no context resolves
//! to any more loses its state, which the engine is given to deal with (a run
//! to stop, a result for the worker to forget).

use super::NodeState;
use crate::cache::Key;
use crate::graph::{NodeId, ParamKey};
use std::collections::{BTreeMap, HashMap};
use std::sync::OnceLock;

/// A context: values of parameters, which the root has for all of them and the
/// others for those they set, taking the rest from their parent.
pub type ContextId = u32;

/// The top of the tree of contexts. It is the main context unless another one
/// is named (see `Engine::set_main`): a session names its scope `Default`,
/// and nothing sets values in the root then, which so has the defaults.
pub const ROOT: ContextId = 0;

/// What is computed: a node, with what its result depends on.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(super) struct Instance {
    pub(super) node: NodeId,
    /// The values of its parameter set under the branches in use, and digests of
    /// the stored data it queries, as far as they are there. Unlike the key a
    /// result is kept by, there is one for every instance.
    pub(super) key: Key,
    /// The nodes debug display is on for, of it and what it takes its results
    /// from: what a node displays is only there if its function is called, so
    /// it is not the instance of the same values without. Contexts which share
    /// the results of a node so share those of what it takes them from.
    pub(super) debug: Vec<NodeId>,
    /// Computed by browsers, as the root of a server leaves its browser nodes to
    /// them: not what the server computes for the same values in other contexts.
    pub(super) browser: bool,
}

/// What a context sees of a node.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Resolved {
    /// The instance it is.
    Is(Instance),
    /// These parameters of its parameter set have no value (none listed before
    /// the node is resolved at all).
    Missing(Vec<ParamKey>),
    /// A conditional binding of it takes the branch which the result of this
    /// node chooses, which is not there yet: what it is computed with is not
    /// known. What decides is what the same context resolves that node to.
    Deciding(NodeId),
    /// Its results are found by that of this node, which is tracked by value and
    /// is not there yet.
    Awaiting(NodeId),
}

impl Resolved {
    /// What a node is before it is resolved.
    const UNRESOLVED: Self = Self::Missing(Vec::new());
}

/// What there is of an instance.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct InstanceState {
    pub(super) state: NodeState,
}

/// The default state, of an instance or node which has none.
const WAITING: NodeState = NodeState::Waiting;

/// What one context resolves the nodes to.
#[derive(Debug, Default)]
struct Resolution {
    /// By node.
    nodes: Vec<Resolved>,
    /// The states of the nodes which are no instance (yet), which are this
    /// context's own; those of the others are their instances'.
    own: HashMap<NodeId, NodeState>,
}

impl Resolution {
    fn new(nodes: usize) -> Self {
        Self {
            nodes: vec![Resolved::UNRESOLVED; nodes],
            own: HashMap::new(),
        }
    }
}

#[derive(Debug)]
pub(super) struct Instances {
    /// The states of the instances which have one other than the default, all
    /// of which some context resolves to.
    states: HashMap<Instance, InstanceState>,
    /// What each context resolves the nodes to. There is always the root.
    contexts: BTreeMap<ContextId, Resolution>,
    /// The main context (see `Engine::set_main`), whose states [`Self::states`]
    /// are; the root while it is not there.
    main: ContextId,
    /// The states the main context sees, by node, made when asked for.
    view: OnceLock<Vec<NodeState>>,
}

impl Default for Instances {
    fn default() -> Self {
        Self::new(0)
    }
}

impl Instances {
    /// For a graph of `nodes` nodes, none of which is resolved, with the root as
    /// the only context.
    pub(super) fn new(nodes: usize) -> Self {
        Self {
            states: HashMap::new(),
            contexts: BTreeMap::from([(ROOT, Resolution::new(nodes))]),
            main: ROOT,
            view: OnceLock::new(),
        }
    }

    /// Makes `context` the main one, whose states [`Self::states`] are.
    pub(super) fn set_main(&mut self, context: ContextId) {
        if self.main != context {
            self.main = context;
            self.view.take();
        }
    }

    /// The main context if it is there, else the root.
    fn here(&self) -> ContextId {
        match self.contexts.contains_key(&self.main) {
            true => self.main,
            false => ROOT,
        }
    }

    /// Adds a context, which resolves nothing yet; nothing if it is there.
    pub(super) fn add_context(&mut self, context: ContextId) {
        let nodes = self.len();
        if context == self.main {
            self.view.take();
        }
        self.contexts
            .entry(context)
            .or_insert_with(|| Resolution::new(nodes));
    }

    /// Removes a context (not the root): returns the states it had which no
    /// other context resolves to, which are gone.
    pub(super) fn drop_context(&mut self, context: ContextId) -> Vec<NodeState> {
        if context == ROOT {
            return Vec::new();
        }
        let Some(resolution) = self.contexts.remove(&context) else {
            return Vec::new();
        };
        self.view.take();
        let mut dropped: Vec<NodeState> = resolution.own.into_values().collect();
        for resolved in resolution.nodes {
            if let Resolved::Is(instance) = resolved
                && !self.resolves(&instance)
                && let Some(state) = self.states.remove(&instance)
            {
                dropped.push(state.state);
            }
        }
        dropped
    }

    /// The contexts, the root first.
    pub(super) fn contexts(&self) -> Vec<ContextId> {
        self.contexts.keys().copied().collect()
    }

    fn root(&self) -> &Resolution {
        &self.contexts[&ROOT]
    }

    /// The number of nodes.
    pub(super) fn len(&self) -> usize {
        self.root().nodes.len()
    }

    /// What `context` resolves `node` to.
    pub(super) fn resolved_in(&self, context: ContextId, node: NodeId) -> Option<&Resolved> {
        self.contexts.get(&context)?.nodes.get(node.0)
    }

    /// What the root resolves `node` to.
    #[cfg(test)]
    pub(super) fn resolved(&self, node: NodeId) -> Option<&Resolved> {
        self.resolved_in(ROOT, node)
    }

    /// The instance `node` is in `context`, if it is one.
    pub(super) fn instance_in(&self, context: ContextId, node: NodeId) -> Option<&Instance> {
        match self.resolved_in(context, node)? {
            Resolved::Is(instance) => Some(instance),
            Resolved::Missing(_) | Resolved::Deciding(_) | Resolved::Awaiting(_) => None,
        }
    }

    /// The instance `node` is in the root, if it is one.
    #[cfg(test)]
    fn instance(&self, node: NodeId) -> Option<&Instance> {
        self.instance_in(ROOT, node)
    }

    /// Whether some context resolves its node to `instance`.
    pub(super) fn resolves(&self, instance: &Instance) -> bool {
        self.contexts.values().any(|resolution| {
            matches!(resolution.nodes.get(instance.node.0),
                Some(Resolved::Is(i)) if i == instance)
        })
    }

    /// The contexts resolving its node to `instance`, the root first.
    pub(super) fn resolving(&self, instance: &Instance) -> Vec<ContextId> {
        let resolves = |(_, resolution): &(&ContextId, &Resolution)| {
            matches!(resolution.nodes.get(instance.node.0),
                Some(Resolved::Is(i)) if i == instance)
        };
        self.contexts
            .iter()
            .filter(resolves)
            .map(|(&context, _)| context)
            .collect()
    }

    /// Makes `resolved` what `node` is in `context`. The engine resolves a node
    /// again only while the state it sees is not settled (it is about to be
    /// made again, but for the call to confirm, which keeps its ticket), or
    /// when it replaces it. That state goes with the node to what it is now,
    /// if no other context resolves to what it was before (which keeps it) and
    /// what it is now has none (one another context resolves to has its own).
    /// Returns a state which is gone, as neither kept it.
    pub(super) fn resolve_in(
        &mut self,
        context: ContextId,
        node: NodeId,
        resolved: Resolved,
    ) -> Option<NodeState> {
        let resolution = self.contexts.get_mut(&context)?;
        let current = resolution.nodes.get_mut(node.0)?;
        if *current == resolved {
            return None;
        }
        self.view.take();
        let old = std::mem::replace(current, resolved.clone());
        let state = match old {
            Resolved::Is(old) => match self.resolves(&old) {
                true => None,
                false => self.states.remove(&old).map(|s| s.state),
            },
            Resolved::Missing(_) | Resolved::Deciding(_) | Resolved::Awaiting(_) => {
                let resolution = self.contexts.get_mut(&context).expect("the context");
                resolution.own.remove(&node)
            }
        }?;
        match resolved {
            Resolved::Is(instance) => match self.states.entry(instance) {
                std::collections::hash_map::Entry::Occupied(_) => Some(state),
                std::collections::hash_map::Entry::Vacant(entry) => {
                    entry.insert(InstanceState { state });
                    None
                }
            },
            Resolved::Missing(_) | Resolved::Deciding(_) | Resolved::Awaiting(_) => {
                let resolution = self.contexts.get_mut(&context).expect("the context");
                resolution.own.insert(node, state);
                None
            }
        }
    }

    /// Makes `resolved` what `node` is in the root, see [`Self::resolve_in`].
    #[cfg(test)]
    fn resolve(&mut self, node: NodeId, resolved: Resolved) -> Option<NodeState> {
        self.resolve_in(ROOT, node, resolved)
    }

    /// `context` lets go of what it resolves `node` to, which is then resolved
    /// again. Returns the state it had, if it is gone: that of the context's
    /// own, or of an instance which no other context resolves to.
    pub(super) fn release_in(&mut self, context: ContextId, node: NodeId) -> Option<NodeState> {
        let resolution = self.contexts.get_mut(&context)?;
        let current = resolution.nodes.get_mut(node.0)?;
        let old = std::mem::replace(current, Resolved::UNRESOLVED);
        self.view.take();
        match old {
            Resolved::Is(old) => match self.resolves(&old) {
                true => None,
                false => self.states.remove(&old).map(|s| s.state),
            },
            Resolved::Missing(_) | Resolved::Deciding(_) | Resolved::Awaiting(_) => {
                let resolution = self.contexts.get_mut(&context).expect("the context");
                resolution.own.remove(&node)
            }
        }
    }

    /// The state of `node` in `context`, if there are such a context and node.
    pub(super) fn get_in(&self, context: ContextId, node: NodeId) -> Option<&NodeState> {
        let resolution = self.contexts.get(&context)?;
        let state = match resolution.nodes.get(node.0)? {
            Resolved::Is(instance) => self.states.get(instance).map(|s| &s.state),
            Resolved::Missing(_) | Resolved::Deciding(_) | Resolved::Awaiting(_) => {
                resolution.own.get(&node)
            }
        };
        Some(state.unwrap_or(&WAITING))
    }

    /// The state of `node` in the root, if there is such a node.
    #[cfg(test)]
    fn get(&self, node: NodeId) -> Option<&NodeState> {
        self.get_in(ROOT, node)
    }

    /// The state of `node` in `context`.
    ///
    /// # Panics
    ///
    /// If there is no such context or node.
    pub(super) fn state_in(&self, context: ContextId, node: NodeId) -> &NodeState {
        self.get_in(context, node)
            .expect("a node of the graph, in a context")
    }

    /// The state of `node` in the root.
    ///
    /// # Panics
    ///
    /// If there is no such node.
    pub(super) fn state(&self, node: NodeId) -> &NodeState {
        self.state_in(ROOT, node)
    }

    /// The state of `node` in `context`, to be changed: that of every context
    /// resolving it to the same instance.
    pub(super) fn state_mut_in(&mut self, context: ContextId, node: NodeId) -> &mut NodeState {
        self.view.take();
        let resolution = self.contexts.get_mut(&context).expect("a context");
        match &resolution.nodes[node.0] {
            Resolved::Is(instance) => {
                let instance = instance.clone();
                &mut self.states.entry(instance).or_default().state
            }
            Resolved::Missing(_) | Resolved::Deciding(_) | Resolved::Awaiting(_) => {
                resolution.own.entry(node).or_default()
            }
        }
    }

    pub(super) fn set_in(&mut self, context: ContextId, node: NodeId, state: NodeState) {
        *self.state_mut_in(context, node) = state;
    }

    pub(super) fn set(&mut self, node: NodeId, state: NodeState) {
        self.set_in(ROOT, node, state);
    }

    /// The state of `instance`, if it has one.
    pub(super) fn state_of(&self, instance: &Instance) -> Option<&NodeState> {
        self.states.get(instance).map(|s| &s.state)
    }

    /// Gives `instance` the state `state`, if some context still resolves to
    /// it; whether one does.
    pub(super) fn set_of(&mut self, instance: &Instance, state: NodeState) -> bool {
        let current = self.resolves(instance);
        debug_assert!(current, "a run which is not stale is of what a node is");
        if current {
            self.view.take();
            self.states
                .insert(instance.clone(), InstanceState { state });
        }
        current
    }

    /// Takes the state of `node` in `context`, which is then the default: also
    /// for every other context resolving it to the same instance.
    pub(super) fn take_in(&mut self, context: ContextId, node: NodeId) -> NodeState {
        let Some(resolution) = self.contexts.get_mut(&context) else {
            return NodeState::default();
        };
        let taken = match resolution.nodes.get(node.0) {
            Some(Resolved::Is(instance)) => self.states.remove(instance).map(|s| s.state),
            Some(Resolved::Missing(_) | Resolved::Deciding(_) | Resolved::Awaiting(_)) => {
                resolution.own.remove(&node)
            }
            None => None,
        };
        match taken {
            Some(state) => {
                self.view.take();
                state
            }
            None => NodeState::default(),
        }
    }

    /// Takes the state of `node` in the root.
    #[cfg(test)]
    fn take(&mut self, node: NodeId) -> NodeState {
        self.take_in(ROOT, node)
    }

    /// The states of all nodes in `context`, in order.
    pub(super) fn iter_in(
        &self,
        context: ContextId,
    ) -> impl Iterator<Item = (NodeId, &NodeState)> + '_ {
        let nodes = match self.contexts.contains_key(&context) {
            true => self.len(),
            false => 0,
        };
        (0..nodes).map(move |i| {
            let node = NodeId(i);
            (node, self.state_in(context, node))
        })
    }

    /// The states of all nodes in the main context (in the root while it is
    /// not there), by node.
    pub(super) fn states(&self) -> &[NodeState] {
        self.view.get_or_init(|| {
            let states = self.iter_in(self.here());
            states.map(|(_, s)| s.clone()).collect()
        })
    }

    /// Whether the result of `run` is what a node has, in any context.
    pub(super) fn shows(&self, run: crate::protocol::RunId) -> bool {
        let shown =
            |state: &NodeState| matches!(state, NodeState::Done { run: done, .. } if *done == run);
        self.contexts.values().any(|resolution| {
            resolution.nodes.iter().any(|resolved| match resolved {
                Resolved::Is(instance) => {
                    self.states.get(instance).is_some_and(|s| shown(&s.state))
                }
                Resolved::Missing(_) | Resolved::Deciding(_) | Resolved::Awaiting(_) => false,
            }) || resolution.own.values().any(shown)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cache::Value;
    use crate::graph::ParamId;

    const P: ParamKey = ParamKey::Explicit {
        parameter: ParamId(0),
    };

    fn instance(node: usize, value: u64) -> Instance {
        Instance {
            node: NodeId(node),
            key: Key {
                params: vec![(P, Value::Float(value))],
                data: Vec::new(),
            },
            debug: Vec::new(),
            browser: false,
        }
    }

    #[test]
    fn a_node_has_the_state_of_the_instance_it_resolves_to() {
        let mut instances = Instances::new(2);
        assert_eq!(instances.states(), [NodeState::Waiting, NodeState::Waiting]);
        instances.resolve(NodeId(1), Resolved::Is(instance(1, 0)));
        instances.set(NodeId(1), NodeState::Pending);
        assert_eq!(instances.states()[1], NodeState::Pending);
        // The state goes with the node to its new instance.
        instances.resolve(NodeId(1), Resolved::Is(instance(1, 1)));
        assert_eq!(instances.states()[1], NodeState::Pending);
        assert_eq!(instances.states.len(), 1);
        instances.set(NodeId(1), NodeState::Idle);
        assert_eq!(instances.take(NodeId(1)), NodeState::Idle);
        assert_eq!(instances.state(NodeId(1)), &NodeState::Waiting);
        assert!(instances.get(NodeId(2)).is_none());
    }

    #[test]
    fn a_node_which_is_no_instance_has_a_state_of_the_context() {
        let mut instances = Instances::new(2);
        let node = NodeId(1);
        instances.resolve(node, Resolved::Deciding(NodeId(0)));
        instances.set(node, NodeState::Pending);
        assert!(instances.instance(node).is_none());
        assert_eq!(instances.state(node), &NodeState::Pending);
        assert!(instances.states.is_empty());
        // Decided: the state goes to the instance, and back once a value is
        // missing.
        instances.resolve(node, Resolved::Is(instance(1, 0)));
        assert_eq!(instances.states.len(), 1);
        assert_eq!(instances.state(node), &NodeState::Pending);
        instances.resolve(node, Resolved::Missing(vec![P]));
        assert!(instances.states.is_empty());
        assert_eq!(instances.state(node), &NodeState::Pending);
        let run = NodeState::Done {
            run: 4,
            output: Default::default(),
            origin: Default::default(),
        };
        instances.set(node, run);
        assert!(instances.shows(4) && !instances.shows(5));
        assert!(matches!(instances.take(node), NodeState::Done { .. }));
        assert_eq!(instances.state(node), &NodeState::Waiting);
    }
}

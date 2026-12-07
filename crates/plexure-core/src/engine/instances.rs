//! The states of what is computed. An [`Instance`] is a node with the values of
//! exactly what its result depends on; a context (so far only the root, which the
//! inputs panel shows) resolves each node to one ([`Resolved`]). States are kept
//! per instance, and what a context sees of a node is the state of the instance it
//! resolves to. A node a context cannot resolve to an instance yet (a value is
//! missing, or a decision) has a state of the context's own.
//!
//! The engine decides when a node is resolved again (see `Engine::resolve`): a
//! node whose state is settled keeps its instance until that state is dropped.

use super::NodeState;
use crate::cache::Key;
use crate::graph::{NodeId, ParamKey};
use std::collections::{BTreeMap, HashMap};
use std::sync::OnceLock;

/// A context: values of parameters, which the root has for all of them.
pub(super) type ContextId = u32;

/// The context the inputs panel shows.
pub(super) const ROOT: ContextId = 0;

/// What is computed: a node, with what its result depends on.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(super) struct Instance {
    pub(super) node: NodeId,
    /// The values of its parameter set under the branches in use, and digests of
    /// the stored data it queries, as far as they are there. Unlike the key a
    /// result is kept by, there is one for every instance.
    pub(super) key: Key,
    /// Debug display is on for it: what it displays is only there if its
    /// function is called, so it is not the instance of the same values without.
    pub(super) debug: bool,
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
    /// The states of the instances which have one other than the default.
    states: HashMap<Instance, InstanceState>,
    /// What each context resolves the nodes to. There is always the root.
    contexts: BTreeMap<ContextId, Resolution>,
    /// The states the root sees, by node, made when asked for.
    view: OnceLock<Vec<NodeState>>,
}

impl Default for Instances {
    fn default() -> Self {
        Self::new(0)
    }
}

impl Instances {
    /// For a graph of `nodes` nodes, none of which is resolved.
    pub(super) fn new(nodes: usize) -> Self {
        Self {
            states: HashMap::new(),
            contexts: BTreeMap::from([(ROOT, Resolution::new(nodes))]),
            view: OnceLock::new(),
        }
    }

    fn root(&self) -> &Resolution {
        &self.contexts[&ROOT]
    }

    /// The number of nodes.
    pub(super) fn len(&self) -> usize {
        self.root().nodes.len()
    }

    /// What the root resolves `node` to.
    pub(super) fn resolved(&self, node: NodeId) -> Option<&Resolved> {
        self.root().nodes.get(node.0)
    }

    /// The instance `node` is, if it is one.
    pub(super) fn instance(&self, node: NodeId) -> Option<&Instance> {
        match self.resolved(node)? {
            Resolved::Is(instance) => Some(instance),
            Resolved::Missing(_) | Resolved::Deciding(_) => None,
        }
    }

    /// Makes `resolved` what `node` is. The state of what it was before goes
    /// with it: the engine resolves a node again only while that state is not
    /// settled (it is about to be made again, but for the call to confirm,
    /// which keeps its ticket), or when it replaces it.
    pub(super) fn resolve(&mut self, node: NodeId, resolved: Resolved) {
        let root = self.contexts.get_mut(&ROOT).expect("the root context");
        let Some(current) = root.nodes.get_mut(node.0) else {
            return;
        };
        if *current == resolved {
            return;
        }
        let old = std::mem::replace(current, resolved.clone());
        let state = match old {
            Resolved::Is(old) => self.states.remove(&old).map(|s| s.state),
            Resolved::Missing(_) | Resolved::Deciding(_) => root.own.remove(&node),
        };
        let Some(state) = state else {
            return;
        };
        match resolved {
            Resolved::Is(instance) => {
                self.states.insert(instance, InstanceState { state });
            }
            Resolved::Missing(_) | Resolved::Deciding(_) => {
                root.own.insert(node, state);
            }
        }
    }

    /// The state of `node`, if there is such a node.
    pub(super) fn get(&self, node: NodeId) -> Option<&NodeState> {
        let root = self.root();
        let state = match root.nodes.get(node.0)? {
            Resolved::Is(instance) => self.states.get(instance).map(|s| &s.state),
            Resolved::Missing(_) | Resolved::Deciding(_) => root.own.get(&node),
        };
        Some(state.unwrap_or(&WAITING))
    }

    /// The state of `node`.
    ///
    /// # Panics
    ///
    /// If there is no such node.
    pub(super) fn state(&self, node: NodeId) -> &NodeState {
        self.get(node).expect("a node of the graph")
    }

    /// The state of `node`, to be changed.
    pub(super) fn state_mut(&mut self, node: NodeId) -> &mut NodeState {
        self.view.take();
        let root = self.contexts.get_mut(&ROOT).expect("the root context");
        match &root.nodes[node.0] {
            Resolved::Is(instance) => {
                let instance = instance.clone();
                &mut self.states.entry(instance).or_default().state
            }
            Resolved::Missing(_) | Resolved::Deciding(_) => root.own.entry(node).or_default(),
        }
    }

    pub(super) fn set(&mut self, node: NodeId, state: NodeState) {
        *self.state_mut(node) = state;
    }

    /// Gives the instance of `node` the state `state`, if `node` still is
    /// `instance`; whether it is.
    pub(super) fn set_of(&mut self, instance: &Instance, state: NodeState) -> bool {
        let current = self.instance(instance.node) == Some(instance);
        debug_assert!(current, "a run which is not stale is of what its node is");
        if current {
            self.set(instance.node, state);
        }
        current
    }

    /// Takes the state of `node`, which is then the default.
    pub(super) fn take(&mut self, node: NodeId) -> NodeState {
        let root = self.contexts.get_mut(&ROOT).expect("the root context");
        let taken = match root.nodes.get(node.0) {
            Some(Resolved::Is(instance)) => self.states.remove(instance).map(|s| s.state),
            Some(Resolved::Missing(_) | Resolved::Deciding(_)) => root.own.remove(&node),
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

    /// The states of all nodes, in order.
    pub(super) fn iter(&self) -> impl Iterator<Item = (NodeId, &NodeState)> {
        (0..self.len()).map(|i| {
            let node = NodeId(i);
            (node, self.state(node))
        })
    }

    /// The states of all nodes, by node.
    pub(super) fn states(&self) -> &[NodeState] {
        self.view
            .get_or_init(|| self.iter().map(|(_, s)| s.clone()).collect())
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
                Resolved::Missing(_) | Resolved::Deciding(_) => false,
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
            debug: false,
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

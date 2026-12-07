//! The states of what is computed. An [`Instance`] is a node with the values of
//! exactly what its result depends on; a context (so far only the root, which the
//! inputs panel shows) resolves each node to one. States are kept per instance,
//! and what a context sees of a node is the state of the instance it resolves to.
//!
//! The engine decides when a node is resolved again (see `Engine::resolve`): a
//! node whose state is settled keeps its instance until that state is dropped.

use super::NodeState;
use crate::cache::Key;
use crate::graph::NodeId;
use std::collections::HashMap;
use std::sync::OnceLock;

/// What is computed: a node, with what its result depends on.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(super) struct Instance {
    pub(super) node: NodeId,
    /// The values of its parameter set under the branches in use, and digests of
    /// the stored data it queries, as far as known; `None` while a value is
    /// missing. Unlike the key a result is kept by, there is one for every node.
    pub(super) key: Option<Key>,
    /// Debug display is on for it: what it displays is only there if its
    /// function is called, so it is not the instance of the same values without.
    pub(super) debug: bool,
}

impl Instance {
    /// What a node is before it is resolved.
    fn unresolved(node: NodeId) -> Self {
        Self {
            node,
            key: None,
            debug: false,
        }
    }
}

/// What there is of an instance.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct InstanceState {
    pub(super) state: NodeState,
}

/// The default state, of an instance which has none.
const WAITING: NodeState = NodeState::Waiting;

#[derive(Debug, Default)]
pub(super) struct Instances {
    /// The states of the instances which have one other than the default.
    states: HashMap<Instance, InstanceState>,
    /// The instance the root context resolves each node to, by node.
    resolved: Vec<Instance>,
    /// The states of [`Self::resolved`], by node, made when asked for.
    view: OnceLock<Vec<NodeState>>,
}

impl Instances {
    /// For a graph of `nodes` nodes, none of which is resolved.
    pub(super) fn new(nodes: usize) -> Self {
        Self {
            resolved: (0..nodes)
                .map(|i| Instance::unresolved(NodeId(i)))
                .collect(),
            ..Self::default()
        }
    }

    /// The number of nodes.
    pub(super) fn len(&self) -> usize {
        self.resolved.len()
    }

    /// The instance `node` is.
    pub(super) fn instance(&self, node: NodeId) -> Option<&Instance> {
        self.resolved.get(node.0)
    }

    /// Makes `instance` what its node is. The state of what it was before goes
    /// with it: the engine resolves a node again only while that state is not
    /// settled (it is about to be made again, but for the call to confirm,
    /// which keeps its ticket), or when it replaces it.
    pub(super) fn resolve(&mut self, instance: Instance) {
        let Some(current) = self.resolved.get_mut(instance.node.0) else {
            return;
        };
        if *current == instance {
            return;
        }
        let old = std::mem::replace(current, instance.clone());
        if let Some(state) = self.states.remove(&old) {
            self.states.insert(instance, state);
        }
    }

    /// The state of `node`, if there is such a node.
    pub(super) fn get(&self, node: NodeId) -> Option<&NodeState> {
        let instance = self.resolved.get(node.0)?;
        Some(self.states.get(instance).map_or(&WAITING, |s| &s.state))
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
        let instance = self.resolved[node.0].clone();
        &mut self.states.entry(instance).or_default().state
    }

    pub(super) fn set(&mut self, node: NodeId, state: NodeState) {
        *self.state_mut(node) = state;
    }

    /// Gives the instance of `node` the state `state`, if `node` still is
    /// `instance`; whether it is.
    pub(super) fn set_of(&mut self, instance: &Instance, state: NodeState) -> bool {
        let current = self.resolved.get(instance.node.0) == Some(instance);
        debug_assert!(current, "a run which is not stale is of what its node is");
        if current {
            self.set(instance.node, state);
        }
        current
    }

    /// Takes the state of `node`, which is then the default.
    pub(super) fn take(&mut self, node: NodeId) -> NodeState {
        let Some(instance) = self.resolved.get(node.0) else {
            return NodeState::default();
        };
        match self.states.remove(instance) {
            Some(state) => {
                self.view.take();
                state.state
            }
            None => NodeState::default(),
        }
    }

    /// The states of all nodes, in order.
    pub(super) fn iter(&self) -> impl Iterator<Item = (NodeId, &NodeState)> {
        self.resolved.iter().map(|instance| {
            let state = self.states.get(instance).map_or(&WAITING, |s| &s.state);
            (instance.node, state)
        })
    }

    /// The states of all nodes, by node.
    pub(super) fn states(&self) -> &[NodeState] {
        self.view
            .get_or_init(|| self.iter().map(|(_, s)| s.clone()).collect())
    }

    /// Whether the result of `run` is what a node has.
    pub(super) fn shows(&self, run: crate::protocol::RunId) -> bool {
        self.iter()
            .any(|(_, state)| matches!(state, NodeState::Done { run: done, .. } if *done == run))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cache::Value;
    use crate::graph::{ParamId, ParamKey};

    fn instance(node: usize, value: u64) -> Instance {
        let parameter = ParamKey::Explicit {
            parameter: ParamId(0),
        };
        Instance {
            node: NodeId(node),
            key: Some(Key {
                params: vec![(parameter, Value::Float(value))],
                data: Vec::new(),
            }),
            debug: false,
        }
    }

    #[test]
    fn a_node_has_the_state_of_the_instance_it_resolves_to() {
        let mut instances = Instances::new(2);
        assert_eq!(instances.states(), [NodeState::Waiting, NodeState::Waiting]);
        instances.resolve(instance(1, 0));
        instances.set(NodeId(1), NodeState::Pending);
        assert_eq!(instances.states()[1], NodeState::Pending);
        // The state goes with the node to its new instance.
        instances.resolve(instance(1, 1));
        assert_eq!(instances.states()[1], NodeState::Pending);
        assert_eq!(instances.states.len(), 1);
        instances.set(NodeId(1), NodeState::Idle);
        assert_eq!(instances.take(NodeId(1)), NodeState::Idle);
        assert_eq!(instances.state(NodeId(1)), &NodeState::Waiting);
        assert!(instances.get(NodeId(2)).is_none());
    }
}

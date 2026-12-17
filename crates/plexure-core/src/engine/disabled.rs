//! Nodes which are switched off: by the user (by name, for the whole file), in
//! the code ([`crate::graph::Node::disabled`]) or for want of a connection
//! ([`crate::graph::Node::unconnected`]). They are not computed, and
//! neither is what takes something from them through a branch in use.

use super::{Engine, overrides_of, stays};
use crate::engine::instances::ContextId;
use crate::graph::{EdgeKind, Node, NodeId, Vertex};
use std::collections::BTreeSet;

impl Engine {
    /// Says which nodes the user switched off, by name, in every context. They
    /// and what takes from them have [`NodeState::Disabled`] instead of a
    /// result; what runs of them are underway are stale. Names which the graph
    /// does not have are kept, for a reload which brings them back.
    pub fn set_disabled_nodes(&mut self, names: BTreeSet<String>) {
        if self.disabled_names != names {
            self.disabled_names = names;
            self.schedule();
        }
    }

    /// The names of the nodes the user switched off.
    pub fn disabled_nodes(&self) -> &BTreeSet<String> {
        &self.disabled_names
    }

    /// For every node, the node which keeps it from being computed in
    /// `context`, if one does: itself, or one it takes something from. Only
    /// what gives it something counts: not what it is merely ordered after
    /// (overlays, tables of metadata), nor what is stored of a node (a history
    /// query), nor a branch which is not in use.
    pub(super) fn switched_off(&self, context: ContextId) -> Vec<Option<NodeId>> {
        let graph = self.chosen.graph(context);
        let mut off = vec![None; graph.nodes().len()];
        let named = |name: &String| self.disabled_names.contains(name);
        let by_code = |n: &Node| n.disabled || n.unconnected().is_some();
        if !(graph.nodes().iter()).any(|n| by_code(n) || named(&n.name)) {
            return off;
        }
        for &id in graph.topological_order() {
            let node = &graph.nodes()[id.0];
            if by_code(node) || named(&node.name) {
                off[id.0] = Some(id);
                continue;
            }
            let taken = graph.incoming(Vertex::Node(id)).find_map(|edge| {
                let (from, _) = edge.nodes()?;
                match edge.kind {
                    EdgeKind::Data | EdgeKind::Decision => off[from.0],
                    // Computed in a hidden context, which may choose other
                    // branches.
                    EdgeKind::Override => {
                        let overrides = overrides_of(&node.inputs[edge.input?])?;
                        match self.contexts.hidden(context, &overrides) {
                            Some(hidden) => self.switched_off(hidden)[from.0],
                            None => off[from.0],
                        }
                    }
                    _ => None,
                }
            });
            // What a node defines a parameter for is taken from it too.
            off[id.0] = taken.or_else(|| {
                let keys = graph.parameter_set(id).iter();
                let sources = keys.filter_map(|&key| graph.parameter_source(key));
                sources.filter(|&s| s != id).find_map(|s| off[s.0])
            });
        }
        off
    }

    /// Drops what there is of the nodes of `context` which `off` says are not
    /// to be computed: results, errors and runs.
    pub(super) fn drop_switched_off(&mut self, context: ContextId, off: &[Option<NodeId>]) {
        let has = |id: NodeId| stays(id, self.instances.state_in(context, id));
        let had: BTreeSet<NodeId> = (off.iter().enumerate())
            .filter_map(|(i, by)| by.map(|_| NodeId(i)))
            .filter(|&id| has(id))
            .collect();
        if !had.is_empty() {
            self.invalidate_in(context, had);
        }
    }
}

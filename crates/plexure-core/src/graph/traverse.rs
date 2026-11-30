//! Walking the graph: the one traversal, and what it is asked.

use crate::graph::Query;
use super::{Binding, Edge, EdgeKind, Followed, Graph, NodeId, ParamKey, Vertex};
use std::collections::BTreeSet;

/// Which way edges are walked.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Direction {
    /// Against them: to what something is made of.
    Upstream,
    /// Along them: to what is made with it.
    Downstream,
}

/// The vertices reached from `starts` in one step or more over the edges `edges`
/// gives which are to be followed. A start is only part of them if it is reached.
pub(super) fn reach<I: Iterator<Item = Edge>>(
    starts: impl IntoIterator<Item = Vertex>,
    direction: Direction,
    edges: impl Fn(Vertex) -> I,
    follow: impl Fn(EdgeKind) -> bool,
) -> BTreeSet<Vertex> {
    let mut found = BTreeSet::new();
    let mut todo: Vec<Vertex> = starts.into_iter().collect();
    while let Some(vertex) = todo.pop() {
        for edge in edges(vertex).filter(|e| follow(e.kind)) {
            let next = match direction {
                Direction::Upstream => edge.from,
                Direction::Downstream => edge.to,
            };
            if found.insert(next) {
                todo.push(next);
            }
        }
    }
    found
}

fn nodes(vertices: &BTreeSet<Vertex>) -> BTreeSet<NodeId> {
    vertices.iter().filter_map(|v| v.node()).collect()
}

impl Graph {
    /// The vertices reached from `starts` in one step or more over edges of the
    /// kinds `follow` says. A start is only part of them if it is reached.
    pub fn reach(
        &self,
        starts: impl IntoIterator<Item = Vertex>,
        direction: Direction,
        follow: impl Fn(EdgeKind) -> bool,
    ) -> BTreeSet<Vertex> {
        let edges = |vertex| {
            let (incoming, outgoing) = match direction {
                Direction::Upstream => (Some(self.incoming(vertex)), None),
                Direction::Downstream => (None, Some(self.outgoing(vertex))),
            };
            incoming.into_iter().flatten().chain(outgoing.into_iter().flatten())
        };
        reach(starts, direction, edges, follow)
    }

    /// The nodes that `node` depends on, directly or indirectly.
    pub fn upstream_nodes(&self, node: NodeId) -> BTreeSet<NodeId> {
        let start = [Vertex::Node(node)];
        nodes(&self.reach(start, Direction::Upstream, EdgeKind::carries_result))
    }

    /// The nodes that depend on `node`, directly or indirectly.
    pub fn downstream_nodes(&self, node: NodeId) -> BTreeSet<NodeId> {
        let start = [Vertex::Node(node)];
        nodes(&self.reach(start, Direction::Downstream, EdgeKind::carries_result))
    }

    /// The nodes with an edge from `node` of the kinds `direct` says, and
    /// everything depending on them.
    fn computed_from(&self, node: NodeId, direct: impl Fn(EdgeKind) -> bool) -> BTreeSet<NodeId> {
        let edges = self.outgoing(Vertex::Node(node)).filter(|e| direct(e.kind));
        let first: BTreeSet<Vertex> = edges.map(|e| e.to).collect();
        let starts = first.iter().copied();
        let mut found = self.reach(starts, Direction::Downstream, EdgeKind::carries_result);
        found.extend(first);
        nodes(&found)
    }

    /// The nodes computed from the history of `node`: those which query it, and
    /// everything depending on them.
    pub fn history_dependents(&self, node: NodeId) -> BTreeSet<NodeId> {
        self.computed_from(node, |kind| kind == EdgeKind::Query(Query::History))
    }

    /// The nodes computed from `binding`, a query of annotations: those bound to
    /// it, and everything depending on them.
    pub fn annotation_dependents(&self, binding: Binding) -> BTreeSet<NodeId> {
        let Binding::Query { node, what: what @ Query::Annotations { .. } } = binding else {
            return BTreeSet::new();
        };
        let bound = EdgeKind::Query(what);
        self.computed_from(node, |kind| kind == bound)
    }

    /// The edges to `node` and to the nodes upstream of it.
    fn taken(&self, node: NodeId) -> impl Iterator<Item = Edge> + '_ {
        let mut found = self.upstream_nodes(node);
        found.insert(node);
        found.into_iter().flat_map(|n| self.incoming(Vertex::Node(n)))
    }

    /// The nodes whose history `node` is computed from: those it queries, or a
    /// node upstream of it does.
    pub fn history_set(&self, node: NodeId) -> BTreeSet<NodeId> {
        let queries = self.taken(node).filter(|e| e.kind == EdgeKind::Query(Query::History));
        queries.filter_map(|e| e.from.node()).collect()
    }

    /// The annotations `node` is computed from, as `(node, layer, all)`: those
    /// it is bound to, or a node upstream of it is.
    pub fn annotation_set(&self, node: NodeId) -> BTreeSet<(NodeId, usize, bool)> {
        self.taken(node)
            .filter_map(|edge| match edge.kind {
                EdgeKind::Query(Query::Annotations { layer, all }) => Some((edge.from.node()?, layer, all)),
                _ => None,
            })
            .collect()
    }

    /// The nodes and parameters `start` depends on, also through the nodes which
    /// define parameters; for highlighting (see [`Followed`]). `start` is not
    /// part of it.
    pub fn upstream_through_definitions(
        &self,
        start: NodeId,
    ) -> (BTreeSet<NodeId>, BTreeSet<ParamKey>) {
        let first = self.incoming(Vertex::Node(start));
        let first = first.filter(|e| e.kind.highlighted() == Followed::AtTheEnd);
        let first: BTreeSet<Vertex> = first.map(|e| e.from).collect();
        let starts = first.iter().copied().chain([Vertex::Node(start)]);
        let mut found = self.reach(starts, Direction::Upstream, |kind| {
            kind.highlighted() == Followed::Always
        });
        found.extend(first);
        let found = nodes(&found);
        // Those of the inputs, also implicit ones.
        let params = found
            .iter()
            .copied()
            .chain([start])
            .filter_map(|id| self.node(id))
            .flat_map(|n| (0..n.inputs.len()).filter_map(|i| self.input_parameter(n.id, i)))
            .collect();
        (found, params)
    }

    /// The nodes and parameters depending on the nodes in `start`, also through
    /// the nodes which define parameters; for highlighting (see [`Followed`]).
    pub fn downstream_through_definitions(
        &self,
        start: impl IntoIterator<Item = NodeId>,
    ) -> (BTreeSet<NodeId>, BTreeSet<ParamKey>) {
        let starts: Vec<Vertex> = start.into_iter().map(Vertex::Node).collect();
        let found = self.reach(starts.iter().copied(), Direction::Downstream, |kind| {
            kind.highlighted() == Followed::Always
        });
        // Those at the end, which nothing else depends on for that.
        let last = starts
            .iter()
            .chain(&found)
            .flat_map(|&vertex| self.outgoing(vertex))
            .filter(|e| e.kind.highlighted() == Followed::AtTheEnd)
            .filter_map(|e| e.to.node());
        let mut reached = nodes(&found);
        reached.extend(last);
        let params = found.iter().filter_map(|v| v.parameter());
        let params = params.map(|parameter| ParamKey::Explicit { parameter });
        (reached, params.collect())
    }
}

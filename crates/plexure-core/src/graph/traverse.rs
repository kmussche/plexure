//! Walking the graph: the one traversal, and what it is asked.

use super::{
    Binding, Edge, EdgeGroup, EdgeKind, Followed, Graph, Input, MetadataId, Node, NodeId, ParamKey,
    Vertex,
};
use crate::graph::Query;
use std::collections::BTreeSet;

/// Which way edges are walked.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Direction {
    /// Against them: to what something is made of.
    Upstream,
    /// Along them: to what is made with it.
    Downstream,
}

/// What [`Graph::related`] is asked about.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ParamOrNode {
    Parameter(ParamKey),
    Node(NodeId),
    Table(MetadataId),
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
            incoming
                .into_iter()
                .flatten()
                .chain(outgoing.into_iter().flatten())
        };
        reach(starts, direction, edges, follow)
    }

    /// The nodes that `node` depends on, directly or indirectly.
    pub fn upstream_nodes(&self, node: NodeId) -> BTreeSet<NodeId> {
        let start = [Vertex::Node(node)];
        nodes(&self.reach(start, Direction::Upstream, EdgeKind::carries_result))
    }

    /// `node` and the nodes upstream of it which results of it are found by: not
    /// those tracked by value ([`Node::by_value`]), whose values count, nor what
    /// is only upstream of these.
    pub fn key_nodes(&self, node: NodeId) -> BTreeSet<NodeId> {
        self.nodes_up_to_values(node, Direction::Upstream)
            .into_iter()
            .filter(|&n| n == node || !self.nodes()[n.0].by_value)
            .collect()
    }

    /// `node` and the nodes downstream of it which take from it other than through
    /// a node tracked by value, up to and including those.
    pub fn downstream_to_values(&self, node: NodeId) -> BTreeSet<NodeId> {
        if self.node(node).is_some_and(|n| n.by_value) {
            return BTreeSet::from([node]);
        }
        self.nodes_up_to_values(node, Direction::Downstream)
    }

    /// `start` and the nodes in `direction` of it, not walking on from those
    /// tracked by value.
    fn nodes_up_to_values(&self, start: NodeId, direction: Direction) -> BTreeSet<NodeId> {
        let mut found = BTreeSet::from([start]);
        let mut todo = vec![start];
        while let Some(id) = todo.pop() {
            for vertex in self.next(id, direction) {
                if found.insert(vertex) && !self.nodes()[vertex.0].by_value {
                    todo.push(vertex);
                }
            }
        }
        found
    }

    /// The nodes `node` takes results from, or which take that of it.
    fn next(&self, node: NodeId, direction: Direction) -> Vec<NodeId> {
        let vertex = Vertex::Node(node);
        let passes = |edge: &Edge| edge.kind.carries_result();
        match direction {
            Direction::Upstream => {
                let edges = self.incoming(vertex).filter(passes);
                edges.filter_map(|e| e.from.node()).collect()
            }
            Direction::Downstream => {
                let edges = self.outgoing(vertex).filter(passes);
                edges.filter_map(|e| e.to.node()).collect()
            }
        }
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

    /// The nodes computed from `table`: those with an input bound to it, and
    /// everything depending on them.
    pub fn table_dependents(&self, table: MetadataId) -> BTreeSet<NodeId> {
        let queries = |n: &&Node| {
            let bound =
                |i: &Input| matches!(i.binding, Binding::Table { table: t, .. } if t == table);
            n.inputs.iter().any(bound)
        };
        let first: BTreeSet<Vertex> = self
            .nodes()
            .iter()
            .filter(queries)
            .map(|n| Vertex::Node(n.id))
            .collect();
        let starts = first.iter().copied();
        let mut found = self.reach(starts, Direction::Downstream, EdgeKind::carries_result);
        found.extend(first);
        nodes(&found)
    }

    /// The edges to `node` and to the nodes upstream of it which results of it
    /// are found by.
    fn taken(&self, node: NodeId) -> impl Iterator<Item = Edge> + '_ {
        self.key_nodes(node)
            .into_iter()
            .flat_map(|n| self.incoming(Vertex::Node(n)))
    }

    /// The nodes whose history results of `node` are found by: those it queries,
    /// or a node upstream of it does (not through one tracked by value).
    pub fn history_set(&self, node: NodeId) -> BTreeSet<NodeId> {
        let queries = self
            .taken(node)
            .filter(|e| e.kind == EdgeKind::Query(Query::History));
        queries.filter_map(|e| e.from.node()).collect()
    }

    /// The tables of metadata results of `node` are found by, as `(table, all)`:
    /// those it is bound to, or a node upstream of it is (not through one tracked
    /// by value).
    pub fn table_set(&self, node: NodeId) -> BTreeSet<(MetadataId, bool)> {
        let inputs = self
            .key_nodes(node)
            .into_iter()
            .filter_map(|n| self.node(n))
            .flat_map(|n| &n.inputs);
        inputs
            .filter_map(|input| match input.binding {
                Binding::Table { table, all } => Some((table, all)),
                _ => None,
            })
            .collect()
    }

    /// What `start` is made of ([`Direction::Upstream`]) or what is made with it
    /// ([`Direction::Downstream`]), over edges of the types in `chosen`; for
    /// highlighting (see [`Followed`]). `start` is not part of it.
    ///
    /// An implicit parameter is part of its node: it is related to it as by
    /// [`EdgeGroup::Parameter`].
    pub fn related(
        &self,
        start: ParamOrNode,
        direction: Direction,
        chosen: &BTreeSet<EdgeGroup>,
    ) -> (BTreeSet<NodeId>, BTreeSet<ParamKey>, BTreeSet<MetadataId>) {
        let arguments = chosen.contains(&EdgeGroup::Parameter);
        let follows =
            |kind: EdgeKind, how| chosen.contains(&kind.group()) && kind.highlighted() == how;
        // Where to walk from, and what is found before doing so.
        let (start_vertex, mut found) = match start {
            ParamOrNode::Node(node) => (Some(Vertex::Node(node)), BTreeSet::new()),
            ParamOrNode::Table(table) => (Some(Vertex::Table(table)), BTreeSet::new()),
            ParamOrNode::Parameter(ParamKey::Explicit { parameter }) => {
                (Some(Vertex::Parameter(parameter)), BTreeSet::new())
            }
            // Nothing is upstream of an implicit parameter.
            ParamOrNode::Parameter(ParamKey::Implicit { node, .. }) => {
                let down = direction == Direction::Downstream && arguments;
                let node = down.then_some(Vertex::Node(node));
                (None, node.into_iter().collect())
            }
        };
        let mut starts: BTreeSet<Vertex> = found.iter().copied().chain(start_vertex).collect();
        if direction == Direction::Upstream {
            let first = starts.iter().flat_map(|&v| self.incoming(v));
            let first = first.filter(|e| follows(e.kind, Followed::AtTheEnd));
            let first: Vec<Vertex> = first.map(|e| e.from).collect();
            starts.extend(first.iter().copied());
            found.extend(first);
        }
        found.extend(self.reach(starts.iter().copied(), direction, |kind| {
            follows(kind, Followed::Always)
        }));
        if direction == Direction::Downstream {
            // Those at the end, which nothing else depends on for that.
            let last: Vec<Vertex> = starts
                .iter()
                .chain(&found)
                .flat_map(|&v| self.outgoing(v))
                .filter(|e| follows(e.kind, Followed::AtTheEnd))
                .map(|e| e.to)
                .collect();
            found.extend(last);
        }
        let reached = nodes(&found);
        let tables = found.iter().filter_map(|v| v.table()).collect();
        let mut params: BTreeSet<ParamKey> = found
            .iter()
            .filter_map(|v| v.parameter())
            .map(|parameter| ParamKey::Explicit { parameter })
            .collect();
        // The implicit ones of what something is made of are upstream of it.
        if direction == Direction::Upstream && arguments {
            let own = start_vertex.and_then(Vertex::node);
            let all = reached.iter().copied().chain(own);
            for node in all.filter_map(|id| self.node(id)) {
                let implicit = node.inputs.iter().enumerate();
                let implicit = implicit.filter(|(_, input)| input.binding == Binding::Implicit);
                params.extend(implicit.map(|(input, _)| ParamKey::Implicit {
                    node: node.id,
                    input,
                }));
            }
        }
        (reached, params, tables)
    }
}

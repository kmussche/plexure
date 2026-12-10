//! The layout of a compute graph: one column per layer, left to right, long edges
//! running through the gaps between boxes (see [`sugiyama`], which has the algorithm).
//!
//! Nodes are in the layer of [`Graph::layers`], but after a table of metadata they
//! query when that does not make a cycle. An explicit parameter is in the layer before
//! the first node using it, and a table of metadata after the last node editing it.
//! Boxes which were placed before (and the user may have moved) stay where they were
//! ([`Layout::new`]); the rest is laid out around them.

pub mod sugiyama;

use crate::{BoxIdentity, node_identity, parameter_identity, table_identity};
use egui::{Pos2, Rect, Vec2};
use plexure_core::{Edge, EdgeKind, Graph, Metadata, NodeId, Vertex};
use std::collections::HashMap;
use sugiyama::{Link, Metrics};

pub const NODE_WIDTH: f32 = 230.0;
pub const PARAM_WIDTH: f32 = 170.0;
pub const HEADER_HEIGHT: f32 = 26.0;
pub const DOC_HEIGHT: f32 = 18.0;
pub const ROW_HEIGHT: f32 = 20.0;
pub const PARAM_HEIGHT: f32 = 46.0;
const PADDING: f32 = 6.0;
const COLUMN_GAP: f32 = 90.0;
const ROW_GAP: f32 = 24.0;
/// The room around a point an edge runs through.
const ROUTE_GAP: f32 = 12.0;

const METRICS: Metrics = Metrics {
    column_width: if NODE_WIDTH > PARAM_WIDTH {
        NODE_WIDTH
    } else {
        PARAM_WIDTH
    },
    column_gap: COLUMN_GAP,
    row_gap: ROW_GAP,
    route_gap: ROUTE_GAP,
};

/// Something else which has a box in the layout of the graph, next to a node.
#[derive(Clone, Copy, Debug)]
pub struct Extra {
    pub node: NodeId,
    pub size: Vec2,
}

/// Where everything goes, in scene coordinates. Indexed like the graph.
#[derive(Clone, Debug, Default)]
pub struct Layout {
    pub nodes: Vec<Rect>,
    pub parameters: Vec<Rect>,
    /// The tables of metadata, indexed by their ids.
    pub tables: Vec<Rect>,
    /// The points each edge runs through between its ends, by the index of the edge in
    /// [`Graph::edges`]; none for one which goes straight to the next layer.
    pub edges: Vec<Vec<Pos2>>,
    /// The boxes of the [`Extra`]s the layout was given.
    pub extras: Vec<Rect>,
}

/// Height of a node box: header, optional doc line, one row per input, and a
/// row of the stored results of a `persist` node.
pub fn node_height(has_doc: bool, inputs: usize, results: bool) -> f32 {
    let rows = inputs + usize::from(results);
    HEADER_HEIGHT + if has_doc { DOC_HEIGHT } else { 0.0 } + rows as f32 * ROW_HEIGHT + PADDING
}

/// The rows of a table of metadata: one per key, one for the shape and one per
/// other field.
pub fn table_rows(table: &Metadata) -> usize {
    table.keys.len() + usize::from(table.region.is_some()) + table.fields.len()
}

/// Height of the box of a table: header and its rows.
pub fn table_height(table: &Metadata) -> f32 {
    HEADER_HEIGHT + table_rows(table).max(1) as f32 * ROW_HEIGHT + PADDING
}

/// How far below the top of a box row `i` of a node is, in the middle.
fn row_middle(has_doc: bool, i: usize) -> f32 {
    let top = HEADER_HEIGHT + if has_doc { DOC_HEIGHT } else { 0.0 };
    top + i as f32 * ROW_HEIGHT + ROW_HEIGHT / 2.0
}

/// How far below the top of its box an edge leaves `vertex`: the header of a node
/// (the row of its stored results for a query), the middle of a parameter.
fn leaves(graph: &Graph, edge: &Edge) -> f32 {
    match edge.from {
        Vertex::Node(node) => {
            let node = &graph.nodes()[node.0];
            let doc = node.doc_summary().is_some();
            if matches!(edge.kind, EdgeKind::Query(_)) && node.storage.persist {
                row_middle(doc, node.inputs.len())
            } else {
                HEADER_HEIGHT / 2.0
            }
        }
        Vertex::Parameter(_) => PARAM_HEIGHT / 2.0,
        Vertex::Table(_) => HEADER_HEIGHT / 2.0,
    }
}

/// How far below the top of its box an edge arrives: at the row of the input it
/// feeds, else at the header.
fn arrives(graph: &Graph, edge: &Edge) -> f32 {
    match edge.to {
        Vertex::Node(node) => match edge.input {
            Some(input) => row_middle(graph.nodes()[node.0].doc_summary().is_some(), input),
            None => HEADER_HEIGHT / 2.0,
        },
        Vertex::Parameter(_) => PARAM_HEIGHT / 2.0,
        Vertex::Table(_) => HEADER_HEIGHT / 2.0,
    }
}

/// The layers of the boxes, by index: nodes, then explicit parameters, then tables.
///
/// As [`Graph::layers`], except that a table is before the nodes which query it (unless
/// that is a cycle: an editor which queries its table) and a parameter is in the layer
/// before the first node it goes to.
fn layers(graph: &Graph) -> Vec<usize> {
    let nodes = graph.nodes().len();
    let parameters = graph.parameters().len();
    let count = nodes + parameters + graph.metadata().len();
    let index = |vertex: Vertex| match vertex {
        Vertex::Node(n) => n.0,
        Vertex::Parameter(p) => nodes + p.0,
        Vertex::Table(t) => nodes + parameters + t.0,
    };
    let mut out: Vec<Vec<usize>> = vec![Vec::new(); count];
    let mut incoming = vec![0_usize; count];
    for edge in graph.edges() {
        if edge.kind.orders() || edge.kind == EdgeKind::Edits {
            out[index(edge.from)].push(index(edge.to));
            incoming[index(edge.to)] += 1;
        }
    }
    let reaches = |out: &[Vec<usize>], from: usize, to: usize| {
        let mut seen = vec![false; out.len()];
        let mut stack = vec![from];
        while let Some(at) = stack.pop() {
            if at == to {
                return true;
            }
            if !std::mem::replace(&mut seen[at], true) {
                stack.extend(&out[at]);
            }
        }
        false
    };
    for edge in graph.edges().filter(|e| e.kind == EdgeKind::Table) {
        let (table, node) = (index(edge.from), index(edge.to));
        if !reaches(&out, node, table) {
            out[table].push(node);
            incoming[node] += 1;
        }
    }
    // The longest path to each, in topological order.
    let mut layers = vec![0_usize; count];
    let mut waiting = incoming.clone();
    let mut ready: Vec<usize> = (0..count).filter(|&v| waiting[v] == 0).collect();
    while let Some(v) = ready.pop() {
        for &next in &out[v] {
            layers[next] = layers[next].max(layers[v] + 1);
            waiting[next] -= 1;
            if waiting[next] == 0 {
                ready.push(next);
            }
        }
    }
    // A parameter is next to what uses it, a table without editors too.
    for v in nodes..count {
        let wanted = out[v].iter().map(|&n| layers[n]).min();
        if let Some(first) = wanted
            && (v < nodes + parameters || incoming[v] == 0)
        {
            layers[v] = layers[v].max(first.saturating_sub(1));
        }
    }
    layers
}

impl Layout {
    /// Lays the graph out. A box which has a place in `placed` stays there; the others
    /// are laid out around those, and given a place there, so that `placed` has them all
    /// afterwards. `extras` get boxes in the layer after their node.
    pub(crate) fn new(
        graph: &Graph,
        placed: &mut HashMap<BoxIdentity, Pos2>,
        extras: &[Extra],
    ) -> Self {
        let nodes = graph.nodes().len();
        let parameters = graph.parameters().len();
        let layer = layers(graph);
        let identity = |i: usize| {
            if i < nodes {
                node_identity(graph, i)
            } else if i < nodes + parameters {
                parameter_identity(graph, i - nodes)
            } else {
                table_identity(graph, i - nodes - parameters)
            }
        };
        let mut vertices: Vec<sugiyama::Vertex> = Vec::new();
        let mut add = |layer: usize, size: Vec2, align: f32, at: usize| {
            vertices.push(sugiyama::Vertex {
                size,
                layer,
                align,
                fixed: placed.get(&identity(at)).copied(),
            });
        };
        for (i, node) in graph.nodes().iter().enumerate() {
            let height = node_height(
                node.doc_summary().is_some(),
                node.inputs.len(),
                node.storage.persist,
            );
            add(layer[i], Vec2::new(NODE_WIDTH, height), 0.0, i);
        }
        for i in 0..parameters {
            let at = nodes + i;
            add(layer[at], Vec2::new(PARAM_WIDTH, PARAM_HEIGHT), 1.0, at);
        }
        for (i, table) in graph.metadata().iter().enumerate() {
            let at = nodes + parameters + i;
            let extent = Vec2::new(NODE_WIDTH, table_height(table));
            add(layer[at], extent, 0.0, at);
        }
        let index = |vertex: Vertex| match vertex {
            Vertex::Node(n) => n.0,
            Vertex::Parameter(p) => nodes + p.0,
            Vertex::Table(t) => nodes + parameters + t.0,
        };
        let mut links: Vec<Link> = graph
            .edges()
            .map(|edge| Link {
                from: index(edge.from),
                to: index(edge.to),
                from_port: leaves(graph, &edge),
                to_port: arrives(graph, &edge),
            })
            .collect();
        let edge_count = links.len();
        for extra in extras {
            let node = extra.node.0;
            vertices.push(sugiyama::Vertex {
                size: extra.size,
                layer: layer[node] + 1,
                align: 0.0,
                fixed: None,
            });
            links.push(Link {
                from: node,
                to: vertices.len() - 1,
                from_port: HEADER_HEIGHT / 2.0,
                to_port: HEADER_HEIGHT / 2.0,
            });
        }
        let solved = sugiyama::layout(&vertices, &links, METRICS);
        let rect = |i: usize| Rect::from_min_size(solved.places[i], vertices[i].size);
        let layout = Self {
            nodes: (0..nodes).map(rect).collect(),
            parameters: (nodes..nodes + parameters).map(rect).collect(),
            tables: (nodes + parameters..layer_boxes(graph)).map(rect).collect(),
            edges: solved.routes[..edge_count].to_vec(),
            extras: (layer_boxes(graph)..vertices.len()).map(rect).collect(),
        };
        for (i, at) in solved.places.iter().take(layer_boxes(graph)).enumerate() {
            placed.insert(identity(i), *at);
        }
        layout
    }

    /// Where an edge starts and ends.
    pub fn ends(&self, graph: &Graph, edge: &Edge) -> (Pos2, Pos2) {
        let rect = |vertex: Vertex| match vertex {
            Vertex::Node(n) => self.nodes[n.0],
            Vertex::Parameter(p) => self.parameters[p.0],
            Vertex::Table(t) => self.tables[t.0],
        };
        let from = rect(edge.from);
        let to = rect(edge.to);
        (
            Pos2::new(from.right(), from.top() + leaves(graph, edge)),
            Pos2::new(to.left(), to.top() + arrives(graph, edge)),
        )
    }

    /// Every box of the graph.
    pub fn boxes(&self) -> impl Iterator<Item = &Rect> {
        self.nodes
            .iter()
            .chain(&self.parameters)
            .chain(&self.tables)
    }

    /// Runs the edges of a box which moved through the gaps again: evenly between
    /// their ends, and not through a box.
    pub fn reroute(&mut self, graph: &Graph, moved: Vertex) {
        let edges: Vec<Edge> = graph.edges().collect();
        for (edge, i) in edges.iter().zip(0..) {
            if (edge.from != moved && edge.to != moved) || self.edges[i].is_empty() {
                continue;
            }
            let (from, to) = self.ends(graph, edge);
            let count = self.edges[i].len() as f32 + 1.0;
            for k in 0..self.edges[i].len() {
                let t = (k as f32 + 1.0) / count;
                let mut at = self.edges[i][k];
                at.y = from.y + (to.y - from.y) * t;
                self.edges[i][k] = self.clear_of_boxes(at);
            }
        }
    }

    /// Moves a point out of the boxes it is in, vertically, the shorter way.
    fn clear_of_boxes(&self, mut at: Pos2) -> Pos2 {
        for _ in 0..8 {
            let room = ROUTE_GAP;
            let Some(rect) = self
                .boxes()
                .find(|r| r.expand(room - 1.0).contains(at))
                .copied()
            else {
                break;
            };
            let above = rect.top() - room;
            let below = rect.bottom() + room;
            at.y = if at.y - above < below - at.y {
                above
            } else {
                below
            };
        }
        at
    }
}

/// How many boxes the graph has: its nodes, explicit parameters and tables.
fn layer_boxes(graph: &Graph) -> usize {
    graph.nodes().len() + graph.parameters().len() + graph.metadata().len()
}

#[cfg(test)]
mod tests;

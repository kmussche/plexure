//! Every relation of a [`Graph`], as the edges between its nodes and explicit
//! parameters.
//!
//! The graph stores them where they belong ([`Input::binding`], [`Node::overlays`],
//! [`Node::select`], [`Parameter::source`]); [`Graph::edges`] has them all, found in
//! one place which gives all of that. What each [`EdgeKind`] means is said by its methods
//! and nowhere else, so that a new kind has to answer them.
//!
//! Every edge but [`EdgeKind::Feedback`] puts what it comes from before what it
//! goes to ([`EdgeKind::orders`]): in the order of computing, in the layout, and
//! for cycles.
//!
//! [`Input::binding`]: super::Input::binding
//! [`Node::overlays`]: super::Node::overlays
//! [`Node::select`]: super::Node::select
//! [`Parameter::source`]: super::Parameter::source

use crate::graph::Query;
#[cfg(feature = "imgui")]
use crate::imgui::IMGUI;
use serde::{Deserialize, Serialize};
use super::{Binding, Graph, Node, NodeId, ParamId, Parameter};

/// What an edge connects: the boxes of the graph view. Implicit parameters are
/// part of their node, so no edge leads to or from one.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Vertex {
    Node(NodeId),
    Parameter(ParamId),
}

impl Vertex {
    pub fn node(self) -> Option<NodeId> {
        match self {
            Self::Node(node) => Some(node),
            Self::Parameter(_) => None,
        }
    }

    pub fn parameter(self) -> Option<ParamId> {
        match self {
            Self::Parameter(parameter) => Some(parameter),
            Self::Node(_) => None,
        }
    }
}

/// How two vertices are related.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EdgeKind {
    /// An input gets the result of a node ([`Binding::Node`]).
    Data,
    /// An input gets what the database has of a node ([`Binding::Query`]).
    Query(Query),
    /// An input gets the value of a parameter ([`Binding::Parameter`]).
    Argument,
    /// A node is drawn on the images of another one.
    Overlay,
    /// A node says what a parameter is like.
    Definition,
    /// An input gets a function setting a parameter ([`Binding::Setter`]).
    Setter,
    /// The same for a view drawn with Dear ImGui (`plexure.ImGui`): it shows what
    /// it sets, so what is set may be upstream of it, and this orders nothing.
    Feedback,
    /// Selecting in the results of a node sets a parameter.
    Select,
}

/// Which of the parameters of what an edge comes from affect the result of the
/// node it goes to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Passes {
    /// All which affect the node it comes from.
    All,
    /// Those the annotations of the node it comes from are kept by.
    AnnotationKey,
    /// The parameter it comes from.
    Itself,
    Nothing,
}

impl EdgeKind {
    /// Whether it is a data dependency: the node it goes to waits for the result
    /// of the one it comes from, and gets it.
    pub fn carries_result(self) -> bool {
        match self {
            Self::Data => true,
            Self::Query(_)
            | Self::Argument
            | Self::Overlay
            | Self::Definition
            | Self::Setter
            | Self::Feedback
            | Self::Select => false,
        }
    }

    /// Whether it puts what it comes from before what it goes to: in the order
    /// of computing, in the layout, and for cycles.
    pub fn orders(self) -> bool {
        match self {
            Self::Data
            | Self::Query(_)
            | Self::Argument
            | Self::Overlay
            | Self::Definition
            | Self::Setter
            | Self::Select => true,
            Self::Feedback => false,
        }
    }

    /// Which type of edge it is to the user choosing what to highlight.
    pub fn group(self) -> EdgeGroup {
        match self {
            Self::Data => EdgeGroup::Data,
            Self::Argument => EdgeGroup::Parameter,
            Self::Definition => EdgeGroup::Definition,
            Self::Query(Query::History) => EdgeGroup::History,
            Self::Query(Query::Annotations { .. }) => EdgeGroup::Annotations,
            Self::Overlay => EdgeGroup::Overlay,
            Self::Setter | Self::Feedback => EdgeGroup::Setter,
            Self::Select => EdgeGroup::Select,
        }
    }

    pub fn highlighted(self) -> Followed {
        match self {
            Self::Data
            | Self::Query(_)
            | Self::Argument
            | Self::Definition
            | Self::Setter
            | Self::Feedback
            | Self::Select => Followed::Always,
            Self::Overlay => Followed::AtTheEnd,
        }
    }

    pub fn passes(self) -> Passes {
        match self {
            Self::Data => Passes::All,
            Self::Query(Query::Annotations { all: false, .. }) => Passes::AnnotationKey,
            Self::Argument => Passes::Itself,
            // All annotations, for whatever values.
            Self::Query(Query::Annotations { all: true, .. } | Query::History)
            | Self::Overlay
            | Self::Definition
            | Self::Setter
            | Self::Feedback
            | Self::Select => Passes::Nothing,
        }
    }
}

/// The types of edges the user chooses from for highlighting, see
/// [`Graph::related`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EdgeGroup {
    Data,
    Parameter,
    Definition,
    History,
    Annotations,
    Overlay,
    Setter,
    Select,
}

impl EdgeGroup {
    /// All, in the order they are offered.
    pub const ALL: [Self; 8] = [
        Self::Data,
        Self::Parameter,
        Self::Definition,
        Self::History,
        Self::Annotations,
        Self::Overlay,
        Self::Setter,
        Self::Select,
    ];
}

/// How highlighting what depends on what follows an edge of a chosen type. Both
/// ways follow the same edges: what is upstream of a node has it downstream.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Followed {
    Always,
    /// Only as the last step downstream, so the first one upstream: nothing
    /// depends on what it goes to because of it.
    AtTheEnd,
}

/// One relation of the graph.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Edge {
    pub from: Vertex,
    pub to: Vertex,
    pub kind: EdgeKind,
    /// The input of the node which declares it, if an input does: of `from` for
    /// [`EdgeKind::Setter`], else of `to`.
    pub input: Option<usize>,
}

impl Edge {
    /// The nodes at its ends, if it connects two.
    pub fn nodes(&self) -> Option<(NodeId, NodeId)> {
        self.from.node().zip(self.to.node())
    }
}

impl Binding {
    /// The edge it is as input `input` of `node`, if it is one.
    pub fn edge(self, node: NodeId, input: usize) -> Option<Edge> {
        let this = Vertex::Node(node);
        let (from, to, kind) = match self {
            Self::Node { node } => (Vertex::Node(node), this, EdgeKind::Data),
            Self::Query { node, what } => (Vertex::Node(node), this, EdgeKind::Query(what)),
            Self::Parameter { parameter } => {
                (Vertex::Parameter(parameter), this, EdgeKind::Argument)
            }
            Self::Setter { parameter } => (this, Vertex::Parameter(parameter), EdgeKind::Setter),
            Self::Progress | Self::Cancel | Self::Implicit => return None,
        };
        Some(Edge {
            from,
            to,
            kind,
            input: Some(input),
        })
    }
}

impl Node {
    /// The edges it declares.
    pub fn edges(&self) -> impl Iterator<Item = Edge> + '_ {
        let this = Vertex::Node(self.id);
        let edge = |from, to, kind| Edge {
            from,
            to,
            kind,
            input: None,
        };
        let inputs = self.inputs.iter().enumerate();
        #[cfg(feature = "imgui")]
        let feedback = self.returns == IMGUI;
        #[cfg(not(feature = "imgui"))]
        let feedback = false;
        let bound = inputs
            .filter_map(|(i, input)| input.binding.edge(self.id, i))
            .map(move |mut edge| {
                if feedback && edge.kind == EdgeKind::Setter {
                    edge.kind = EdgeKind::Feedback;
                }
                edge
            });
        let overlays = self
            .overlays
            .iter()
            .map(move |&from| edge(Vertex::Node(from), this, EdgeKind::Overlay));
        let select = self
            .select
            .iter()
            .map(move |s| edge(this, Vertex::Parameter(s.parameter), EdgeKind::Select));
        bound.chain(overlays).chain(select)
    }
}

/// All relations: what the nodes declare, then what defines parameters.
pub(super) fn declared<'a>(
    nodes: &'a [Node],
    parameters: &'a [Parameter],
) -> impl Iterator<Item = Edge> + 'a {
    let declared = nodes.iter().flat_map(Node::edges);
    let defined = parameters.iter().filter_map(|p| {
        Some(Edge {
            from: Vertex::Node(p.source?),
            to: Vertex::Parameter(p.id),
            kind: EdgeKind::Definition,
            input: None,
        })
    });
    declared.chain(defined)
}

impl Graph {
    /// All relations, see [`declared`].
    pub fn edges(&self) -> impl Iterator<Item = Edge> + '_ {
        self.index.edges().iter().copied()
    }

    /// The edges to `vertex`.
    pub fn incoming(&self, vertex: Vertex) -> impl Iterator<Item = Edge> + '_ {
        self.index.incoming(vertex)
    }

    /// The edges from `vertex`.
    pub fn outgoing(&self, vertex: Vertex) -> impl Iterator<Item = Edge> + '_ {
        self.index.outgoing(vertex)
    }
}

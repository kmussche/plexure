//! Every relation of a [`Graph`], as the edges between its nodes and explicit
//! parameters.
//!
//! The graph stores them where they belong ([`Input::binding`], [`Node::overlays`],
//! [`Node::select`], [`Parameter::source`]); [`Graph::edges`] has them all, found in
//! one place which gives all of that. What each [`EdgeKind`] means is said by its methods
//! and nowhere else, so that a new kind has to answer them.
//!
//! Every edge but [`EdgeKind::Feedback`], [`EdgeKind::Table`] and [`EdgeKind::Edits`] puts what it
//! comes from before what it goes to ([`EdgeKind::orders`]): in the order of
//! computing, in the layout, and for cycles.
//!
//! [`Input::binding`]: super::Input::binding
//! [`Node::overlays`]: super::Node::overlays
//! [`Node::select`]: super::Node::select
//! [`Parameter::source`]: super::Parameter::source

use super::{Binding, BranchSource, Graph, Input, MetadataId, Node, NodeId, ParamId, Parameter};
use crate::graph::Query;
use serde::{Deserialize, Serialize};

/// What an edge connects: the boxes of the graph view. Implicit parameters are
/// part of their node, so no edge leads to or from one. The results a node
/// keeps in the database are a row of its box, not a vertex.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Vertex {
    Node(NodeId),
    Parameter(ParamId),
    /// A table of metadata ([`Graph::table`]).
    Table(MetadataId),
}

impl Vertex {
    pub fn node(self) -> Option<NodeId> {
        match self {
            Self::Node(node) => Some(node),
            Self::Parameter(_) | Self::Table(_) => None,
        }
    }

    pub fn parameter(self) -> Option<ParamId> {
        match self {
            Self::Parameter(parameter) => Some(parameter),
            Self::Node(_) | Self::Table(_) => None,
        }
    }

    pub fn table(self) -> Option<MetadataId> {
        match self {
            Self::Table(table) => Some(table),
            Self::Node(_) | Self::Parameter(_) => None,
        }
    }
}

/// How two vertices are related.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EdgeKind {
    /// An input gets the result of a node ([`Binding::Node`]).
    Data,
    /// An input gets the result of a node computed with some parameters set
    /// otherwise ([`Input::overrides`]): as [`EdgeKind::Data`], but the
    /// overridden parameters do not affect the node it goes to through it.
    ///
    /// [`Input::overrides`]: super::Input::overrides
    Override,
    /// An input gets what the database has of a node ([`Binding::Query`]).
    Query(Query),
    /// An input gets the value of a parameter ([`Binding::Parameter`]).
    Argument,
    /// An input gets the saved records of a table of metadata
    /// ([`Binding::Table`]). It orders nothing: what edits a table may take
    /// from what queries it.
    Table,
    /// A node edits a table of metadata (`@image(annotate=...)`, [`Node::annotate`]).
    /// It orders nothing either, and no result is passed.
    ///
    /// [`Node::annotate`]: super::Node::annotate
    Edits,
    /// What a node computes is shown together with the result of another one,
    /// for its view only (shapes drawn on images today). The payload depends on
    /// the view of the node it goes to. It is no data dependency and not in any
    /// key.
    DisplayData,
    /// A node says what a parameter is like.
    Definition,
    /// An input gets a function setting a parameter ([`Binding::Setter`]).
    Setter,
    /// The same for a view drawn with Dear ImGui (`plexure.ImGui`): it shows what
    /// it sets, so what is set may be upstream of it, and this orders nothing.
    Feedback,
    /// Selecting in the results of a node sets a parameter.
    Select,
    /// An input could be fed by a node or a parameter, but another source is
    /// in use ([`Binding::Conditional`]), or none: also an input bound to a
    /// parameter whose node returned `None` ([`Parameter::unused`]). It orders,
    /// so that what is chosen can change without changing the graph's layout,
    /// but nothing waits for it or gets from it.
    ///
    /// [`Parameter::unused`]: super::Parameter::unused
    Branch,
    /// The value of a parameter says what an input is fed by
    /// ([`Binding::Conditional`]).
    Condition,
    /// The result of a node says what an input is fed by
    /// ([`Binding::Conditional`] with `by_node`): the node waits for it, as for
    /// a [`EdgeKind::Data`] edge, but is not given it.
    Decision,
}

/// Which of the parameters of what an edge comes from affect the result of the
/// node it goes to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Passes {
    /// All which affect the node it comes from.
    All,
    /// All which affect the node it comes from when the parameters the input
    /// overrides have the values it gives them, but those.
    Overridden,
    /// The parameter it comes from.
    Itself,
    Nothing,
}

impl EdgeKind {
    /// Every kind.
    pub const ALL: [Self; 14] = [
        Self::Data,
        Self::Override,
        Self::Query(Query::History),
        Self::Argument,
        Self::Table,
        Self::Edits,
        Self::DisplayData,
        Self::Definition,
        Self::Setter,
        Self::Feedback,
        Self::Select,
        Self::Branch,
        Self::Condition,
        Self::Decision,
    ];

    /// What the edge is, for the user: a short name and a sentence of what it
    /// does, with `from` and `to` for the two ends.
    pub fn describe(self) -> (&'static str, &'static str) {
        match self {
            Self::Data => (
                "data",
                "`to` waits for `from` and gets its result as an input.",
            ),
            Self::Override => (
                "override",
                "`to` waits for `from`, computed with some parameters set as the input says, \
                 and gets its result as an input. Those parameters do not affect `to` \
                 through it.",
            ),
            Self::Query(Query::History) => (
                "history query",
                "`to` gets all results which the database has of `from`, as a data frame. \
                 It does not wait for them to be computed again.",
            ),
            Self::Argument => ("argument", "`to` gets the value of the parameter `from`."),
            Self::Table => (
                "metadata table",
                "`to` gets the saved records of the table `from`. It orders nothing.",
            ),
            Self::Edits => (
                "edits",
                "`from` shows the records of the table `to` and the user edits them there. \
                 It orders nothing.",
            ),
            Self::DisplayData => (
                "display data",
                "What `from` computes is shown together with the result of `to`, for its view \
                 only (shapes on an image). It is no data dependency.",
            ),
            Self::Definition => (
                "definition",
                "`from` says what the parameter `to` is like: its limits and default.",
            ),
            Self::Setter => (
                "setter",
                "`from` gets a function which sets the parameter `to` while the user interacts.",
            ),
            Self::Feedback => (
                "feedback",
                "`from` is a view which shows what it sets, so what it sets may be upstream. \
                 It orders nothing.",
            ),
            Self::Select => (
                "selection",
                "Clicking a row in the results of `from` sets the parameter `to`.",
            ),
            Self::Branch => (
                "branch not in use",
                "`from` could feed this input, but another source, or none, is in use. It \
                 only orders.",
            ),
            Self::Condition => (
                "condition",
                "The value of the parameter `from` chooses what feeds an input of `to`.",
            ),
            Self::Decision => (
                "decision",
                "The result of `from` chooses what feeds an input of `to`; `to` waits for it \
                 but is not given it.",
            ),
        }
    }

    /// Whether it is a data dependency: the node it goes to waits for the result
    /// of the one it comes from, and gets it.
    pub fn carries_result(self) -> bool {
        match self {
            Self::Data | Self::Override | Self::Decision => true,
            Self::Query(_)
            | Self::Table
            | Self::Edits
            | Self::Argument
            | Self::DisplayData
            | Self::Definition
            | Self::Setter
            | Self::Feedback
            | Self::Select
            | Self::Branch
            | Self::Condition => false,
        }
    }

    /// Whether it puts what it comes from before what it goes to: in the order
    /// of computing, in the layout, and for cycles.
    pub fn orders(self) -> bool {
        match self {
            Self::Data
            | Self::Override
            | Self::Query(_)
            | Self::Argument
            | Self::DisplayData
            | Self::Definition
            | Self::Setter
            | Self::Select
            | Self::Branch
            | Self::Condition
            | Self::Decision => true,
            Self::Feedback | Self::Table | Self::Edits => false,
        }
    }

    /// Which type of edge it is to the user choosing what to highlight.
    pub fn group(self) -> EdgeGroup {
        match self {
            Self::Data | Self::Override | Self::Decision => EdgeGroup::Data,
            Self::Argument => EdgeGroup::Parameter,
            Self::Definition => EdgeGroup::Definition,
            Self::Query(Query::History) => EdgeGroup::History,
            Self::Table | Self::Edits => EdgeGroup::Annotations,
            Self::DisplayData => EdgeGroup::Overlay,
            Self::Setter | Self::Feedback => EdgeGroup::Setter,
            Self::Select => EdgeGroup::Select,
            Self::Branch => EdgeGroup::Data,
            Self::Condition => EdgeGroup::Parameter,
        }
    }

    pub fn highlighted(self) -> Followed {
        match self {
            Self::Data
            | Self::Override
            | Self::Query(_)
            | Self::Table
            | Self::Edits
            | Self::Argument
            | Self::Definition
            | Self::Setter
            | Self::Feedback
            | Self::Select
            | Self::Branch
            | Self::Condition
            | Self::Decision => Followed::Always,
            Self::DisplayData => Followed::AtTheEnd,
        }
    }

    pub fn passes(self) -> Passes {
        match self {
            Self::Data | Self::Decision => Passes::All,
            Self::Override => Passes::Overridden,
            Self::Argument | Self::Condition => Passes::Itself,
            // The keys of a table are found from the binding, not the edge.
            Self::Query(Query::History)
            | Self::Table
            | Self::Edits
            | Self::DisplayData
            | Self::Definition
            | Self::Setter
            | Self::Feedback
            | Self::Select
            | Self::Branch => Passes::Nothing,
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
    /// The edges it is as input `input` of `node`: one, except for a
    /// conditional binding, which has the condition, the branch in use and the
    /// others.
    pub fn edges(&self, node: NodeId, input: usize) -> Vec<Edge> {
        self.edges_in(node, input, false)
    }

    /// The same; with `wide`, every branch of a conditional binding is taken as
    /// if it were in use ([`Graph::all_branches`]).
    pub(super) fn edges_in(&self, node: NodeId, input: usize, wide: bool) -> Vec<Edge> {
        let this = Vertex::Node(node);
        let (from, to, kind) = match self {
            Self::Node { node } => (Vertex::Node(*node), this, EdgeKind::Data),
            Self::Query { node, what } => (Vertex::Node(*node), this, EdgeKind::Query(*what)),
            Self::Parameter { parameter } => {
                (Vertex::Parameter(*parameter), this, EdgeKind::Argument)
            }
            Self::Setter { parameter } => (this, Vertex::Parameter(*parameter), EdgeKind::Setter),
            Self::Conditional(conditional) => {
                let edge = |from, kind| Edge {
                    from,
                    to: this,
                    kind,
                    input: Some(input),
                };
                let condition = match (conditional.condition, conditional.by_node) {
                    (Some(p), _) => Some(edge(Vertex::Parameter(p), EdgeKind::Condition)),
                    (None, Some(node)) => Some(edge(Vertex::Node(node), EdgeKind::Decision)),
                    (None, None) => None,
                };
                let branches = conditional
                    .branches
                    .iter()
                    .enumerate()
                    .filter_map(|(i, branch)| {
                        let chosen = wide || conditional.chosen == Some(i);
                        match branch.source {
                            BranchSource::Node { node } => {
                                let kind = if chosen {
                                    EdgeKind::Data
                                } else {
                                    EdgeKind::Branch
                                };
                                Some(edge(Vertex::Node(node), kind))
                            }
                            BranchSource::Parameter { parameter } => {
                                let kind = if chosen {
                                    EdgeKind::Argument
                                } else {
                                    EdgeKind::Branch
                                };
                                Some(edge(Vertex::Parameter(parameter), kind))
                            }
                            BranchSource::Constant => None,
                        }
                    });
                return condition.into_iter().chain(branches).collect();
            }
            // Between the table and this node, see [`declared`].
            Self::Table { .. }
            | Self::Progress
            | Self::Cancel
            | Self::Run
            | Self::Parameters
            | Self::Implicit
            | Self::Unconnected => {
                return Vec::new();
            }
        };
        vec![Edge {
            from,
            to,
            kind,
            input: Some(input),
        }]
    }
}

impl Input {
    /// The edges it is as input `input` of `node`: those of its binding (see
    /// [`Binding::edges_in`]), where one carrying a result is an
    /// [`EdgeKind::Override`] edge if it overrides parameters.
    pub(super) fn edges_in(&self, node: NodeId, input: usize, wide: bool) -> Vec<Edge> {
        let mut edges = self.binding.edges_in(node, input, wide);
        if !self.overrides.is_empty() {
            for edge in &mut edges {
                if edge.kind == EdgeKind::Data {
                    edge.kind = EdgeKind::Override;
                }
            }
        }
        edges
    }
}

impl Node {
    /// The edges it declares.
    pub fn edges(&self) -> impl Iterator<Item = Edge> + '_ {
        self.edges_in(false)
    }

    pub(super) fn edges_in(&self, wide: bool) -> impl Iterator<Item = Edge> + '_ {
        let this = Vertex::Node(self.id);
        let edge = |from, to, kind| Edge {
            from,
            to,
            kind,
            input: None,
        };
        let inputs = self.inputs.iter().enumerate();
        let feedback = crate::plugin::feedback(&self.returns);
        let bound = inputs
            .flat_map(move |(i, input)| input.edges_in(self.id, i, wide))
            .map(move |mut edge| {
                if feedback && edge.kind == EdgeKind::Setter {
                    edge.kind = EdgeKind::Feedback;
                }
                edge
            });
        let overlays = self
            .overlays
            .iter()
            .map(move |&from| edge(Vertex::Node(from), this, EdgeKind::DisplayData));
        let select = self
            .select
            .iter()
            .map(move |s| edge(this, Vertex::Parameter(s.parameter), EdgeKind::Select));
        bound.chain(overlays).chain(select)
    }
}

/// `edge` as it is with the parameters in use: unless `wide`, an argument of
/// one which is not ([`Parameter::unused`]) is a [`EdgeKind::Branch`] edge, as
/// that of a branch which is not chosen.
pub(super) fn in_use(mut edge: Edge, parameters: &[Parameter], wide: bool) -> Edge {
    let parameter = edge.from.parameter().and_then(|p| parameters.get(p.0));
    if !wide && edge.kind == EdgeKind::Argument && parameter.is_some_and(|p| p.unused) {
        edge.kind = EdgeKind::Branch;
    }
    edge
}

/// All relations: what the nodes declare, the editing and querying of tables, then what
/// defines parameters, as they are with the parameters in use ([`in_use`]).
pub(super) fn declared<'a>(
    nodes: &'a [Node],
    parameters: &'a [Parameter],
    wide: bool,
) -> impl Iterator<Item = Edge> + 'a {
    let declared = nodes.iter().flat_map(move |n| n.edges_in(wide));
    let declared = declared.map(move |edge| in_use(edge, parameters, wide));
    // Which nodes edit a table, and which query it.
    let edits = nodes.iter().flat_map(|node| {
        let tables = node.annotate.iter().flat_map(|a| a.tables.iter());
        tables.map(|&table| Edge {
            from: Vertex::Node(node.id),
            to: Vertex::Table(table),
            kind: EdgeKind::Edits,
            input: None,
        })
    });
    let tabled = nodes.iter().flat_map(|node| {
        let inputs = node.inputs.iter().enumerate();
        inputs.filter_map(move |(input, i)| match i.binding {
            Binding::Table { table, .. } => Some(Edge {
                from: Vertex::Table(table),
                to: Vertex::Node(node.id),
                kind: EdgeKind::Table,
                input: Some(input),
            }),
            _ => None,
        })
    });
    let defined = parameters.iter().filter_map(|p| {
        Some(Edge {
            from: Vertex::Node(p.source?),
            to: Vertex::Parameter(p.id),
            kind: EdgeKind::Definition,
            input: None,
        })
    });
    declared.chain(edits).chain(tabled).chain(defined)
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_kind_is_described() {
        for kind in EdgeKind::ALL {
            let (name, what) = kind.describe();
            assert!(!name.is_empty() && !what.is_empty(), "{kind:?}");
        }
    }
}

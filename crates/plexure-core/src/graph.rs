//! The parameterized compute graph.
//!
//! A [`Graph`] is a directed acyclic graph whose vertices are [`Node`]s (operations)
//! and whose edges are data dependencies: every [`Input`] of a node is either bound
//! to the output of another node, bound to an explicit [`Parameter`], or left
//! unbound, which makes it an *implicit* parameter of that node.
//!
//! The graph only describes structure (names, docs, type annotations as text); it
//! does not know how to run anything.

use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::fmt;

/// Identifies a node; equal to its index in [`Graph::nodes`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct NodeId(pub usize);

/// Identifies an explicit parameter; equal to its index in [`Graph::parameters`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct ParamId(pub usize);

/// What feeds a node input.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Binding {
    /// The output of another node.
    Node { node: NodeId },
    /// An explicit [`Parameter`], possibly shared with other inputs.
    Parameter { parameter: ParamId },
    /// Not bound: an implicit parameter owned by this input alone.
    Implicit,
}

/// One named input of a node.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Input {
    pub name: String,
    /// The type annotation, as text.
    pub ty: String,
    pub binding: Binding,
}

/// An operation in the graph.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Node {
    pub id: NodeId,
    pub name: String,
    pub doc: Option<String>,
    pub inputs: Vec<Input>,
    /// The return type annotation, as text.
    pub returns: String,
}

impl Node {
    /// The first non-empty line of the docstring.
    pub fn doc_summary(&self) -> Option<&str> {
        self.doc
            .as_deref()?
            .lines()
            .map(str::trim)
            .find(|l| !l.is_empty())
    }
}

/// An explicitly defined parameter. Shared by every input bound to it, so it only
/// has a single value per execution.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Parameter {
    pub id: ParamId,
    /// The type annotation, as text.
    pub ty: String,
    pub name: Option<String>,
}

impl Parameter {
    /// Name shown to humans.
    pub fn display_name(&self) -> String {
        match &self.name {
            Some(name) => name.clone(),
            None => format!("parameter {}", self.id.0),
        }
    }
}

/// Why a graph (or a change to it) is invalid.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GraphError {
    /// A node or parameter's id does not equal its position.
    BadId(String),
    DuplicateInput {
        node: String,
        input: String,
    },
    UnknownNode(NodeId),
    UnknownParameter(ParamId),
    Cycle,
    Json(String),
}

impl fmt::Display for GraphError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::BadId(what) => write!(f, "{what} has an id that does not match its position"),
            Self::DuplicateInput { node, input } => {
                write!(f, "node `{node}` has more than one input named `{input}`")
            }
            Self::UnknownNode(id) => write!(f, "reference to unknown node {}", id.0),
            Self::UnknownParameter(id) => write!(f, "reference to unknown parameter {}", id.0),
            Self::Cycle => write!(f, "the compute graph contains a cycle"),
            Self::Json(e) => write!(f, "invalid graph JSON: {e}"),
        }
    }
}

impl std::error::Error for GraphError {}

/// A data dependency between two nodes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Edge {
    pub from: NodeId,
    pub to: NodeId,
    /// Index into the `to` node's inputs.
    pub input: usize,
}

/// A parameterized compute graph.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Graph {
    pub nodes: Vec<Node>,
    pub parameters: Vec<Parameter>,
}

impl Graph {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn is_empty(&self) -> bool {
        self.nodes.is_empty() && self.parameters.is_empty()
    }

    pub fn node(&self, id: NodeId) -> Option<&Node> {
        self.nodes.get(id.0)
    }

    pub fn parameter(&self, id: ParamId) -> Option<&Parameter> {
        self.parameters.get(id.0)
    }

    /// Defines an explicit parameter.
    pub fn add_parameter(&mut self, ty: impl Into<String>, name: Option<String>) -> ParamId {
        let id = ParamId(self.parameters.len());
        self.parameters.push(Parameter {
            id,
            ty: ty.into(),
            name,
        });
        id
    }

    /// Adds a node. It can only be bound to nodes that already exist, which keeps
    /// the graph acyclic by construction.
    pub fn add_node(
        &mut self,
        name: impl Into<String>,
        doc: Option<String>,
        inputs: Vec<Input>,
        returns: impl Into<String>,
    ) -> Result<NodeId, GraphError> {
        let id = NodeId(self.nodes.len());
        let node = Node {
            id,
            name: name.into(),
            doc,
            inputs,
            returns: returns.into(),
        };
        self.check_node(&node, id.0)?;
        self.nodes.push(node);
        Ok(id)
    }

    /// Checks one node; references must point below `node_limit`.
    fn check_node(&self, node: &Node, node_limit: usize) -> Result<(), GraphError> {
        let mut seen = HashSet::new();
        for input in &node.inputs {
            if !seen.insert(input.name.as_str()) {
                return Err(GraphError::DuplicateInput {
                    node: node.name.clone(),
                    input: input.name.clone(),
                });
            }
            match input.binding {
                Binding::Node { node } if node.0 >= node_limit => {
                    return Err(GraphError::UnknownNode(node));
                }
                Binding::Parameter { parameter } if parameter.0 >= self.parameters.len() => {
                    return Err(GraphError::UnknownParameter(parameter));
                }
                _ => {}
            }
        }
        Ok(())
    }

    /// Checks all invariants: ids match positions, references resolve, input names
    /// are unique per node and the graph is acyclic.
    pub fn validate(&self) -> Result<(), GraphError> {
        for (i, p) in self.parameters.iter().enumerate() {
            if p.id.0 != i {
                return Err(GraphError::BadId(format!("parameter {i}")));
            }
        }
        for (i, n) in self.nodes.iter().enumerate() {
            if n.id.0 != i {
                return Err(GraphError::BadId(format!("node {i}")));
            }
            self.check_node(n, self.nodes.len())?;
        }
        self.topological_order().map(|_| ())
    }

    /// All node-to-node data dependencies.
    pub fn edges(&self) -> impl Iterator<Item = Edge> + '_ {
        self.nodes.iter().flat_map(|n| {
            n.inputs
                .iter()
                .enumerate()
                .filter_map(move |(i, input)| match input.binding {
                    Binding::Node { node } => Some(Edge {
                        from: node,
                        to: n.id,
                        input: i,
                    }),
                    _ => None,
                })
        })
    }

    /// The `(node, input index)` pairs that are implicit parameters.
    pub fn implicit_parameters(&self) -> impl Iterator<Item = (NodeId, usize)> + '_ {
        self.nodes.iter().flat_map(|n| {
            n.inputs
                .iter()
                .enumerate()
                .filter(|(_, input)| input.binding == Binding::Implicit)
                .map(move |(i, _)| (n.id, i))
        })
    }

    /// Nodes ordered so that every node comes after the nodes it depends on.
    pub fn topological_order(&self) -> Result<Vec<NodeId>, GraphError> {
        let mut pending: Vec<usize> = vec![0; self.nodes.len()];
        let mut dependents: Vec<Vec<usize>> = vec![Vec::new(); self.nodes.len()];
        for e in self.edges() {
            if e.from.0 >= self.nodes.len() {
                return Err(GraphError::UnknownNode(e.from));
            }
            pending[e.to.0] += 1;
            dependents[e.from.0].push(e.to.0);
        }
        let mut ready: Vec<usize> = (0..self.nodes.len()).filter(|&i| pending[i] == 0).collect();
        let mut order = Vec::with_capacity(self.nodes.len());
        while let Some(i) = ready.pop() {
            order.push(NodeId(i));
            for &d in &dependents[i] {
                pending[d] -= 1;
                if pending[d] == 0 {
                    ready.push(d);
                }
            }
        }
        if order.len() == self.nodes.len() {
            Ok(order)
        } else {
            Err(GraphError::Cycle)
        }
    }

    /// The layer of every node (indexed by node id): 0 for nodes that depend on
    /// nothing, otherwise one more than the deepest node dependency. Nodes bound to
    /// an explicit parameter are at least in layer 1, so parameters can be drawn in
    /// a column before them. Fails if the graph has a cycle.
    pub fn layers(&self) -> Result<Vec<usize>, GraphError> {
        let mut layers = vec![0; self.nodes.len()];
        for id in self.topological_order()? {
            let node = &self.nodes[id.0];
            layers[id.0] = node
                .inputs
                .iter()
                .map(|input| match input.binding {
                    Binding::Node { node } => layers[node.0] + 1,
                    Binding::Parameter { .. } => 1,
                    Binding::Implicit => 0,
                })
                .max()
                .unwrap_or(0);
        }
        Ok(layers)
    }

    /// Serializes to JSON (the transport format towards the UI).
    pub fn to_json(&self) -> String {
        serde_json::to_string(self).expect("a graph is always serializable")
    }

    /// Parses and validates a graph from JSON.
    pub fn from_json(json: &str) -> Result<Self, GraphError> {
        let graph: Self =
            serde_json::from_str(json).map_err(|e| GraphError::Json(e.to_string()))?;
        graph.validate()?;
        Ok(graph)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn input(name: &str, binding: Binding) -> Input {
        Input {
            name: name.into(),
            ty: "float".into(),
            binding,
        }
    }

    /// compute -> answer, plus bar(param), baz(param, bar), foo(implicit x).
    fn sample() -> Graph {
        let mut g = Graph::new();
        let compute = g.add_node("compute", None, vec![], "int").unwrap();
        g.add_node(
            "answer",
            Some("doc".into()),
            vec![input("value", Binding::Node { node: compute })],
            "str",
        )
        .unwrap();
        let p = g.add_parameter("float", None);
        let bar = g
            .add_node(
                "bar",
                None,
                vec![input("x", Binding::Parameter { parameter: p })],
                "float",
            )
            .unwrap();
        g.add_node(
            "baz",
            None,
            vec![
                input("y", Binding::Parameter { parameter: p }),
                input("z", Binding::Node { node: bar }),
            ],
            "float",
        )
        .unwrap();
        g.add_node("foo", None, vec![input("x", Binding::Implicit)], "float")
            .unwrap();
        g
    }

    #[test]
    fn builds_and_validates() {
        let g = sample();
        g.validate().unwrap();
        assert_eq!(g.edges().count(), 2);
        assert_eq!(
            g.implicit_parameters().collect::<Vec<_>>(),
            vec![(NodeId(4), 0)]
        );
    }

    #[test]
    fn layers_follow_dependencies() {
        assert_eq!(sample().layers().unwrap(), vec![0, 1, 1, 2, 0]);
    }

    #[test]
    fn rejects_unknown_references() {
        let mut g = Graph::new();
        let err = g
            .add_node(
                "a",
                None,
                vec![input("x", Binding::Node { node: NodeId(0) })],
                "int",
            )
            .unwrap_err();
        assert_eq!(err, GraphError::UnknownNode(NodeId(0)));
        let err = g
            .add_node(
                "a",
                None,
                vec![input(
                    "x",
                    Binding::Parameter {
                        parameter: ParamId(3),
                    },
                )],
                "int",
            )
            .unwrap_err();
        assert_eq!(err, GraphError::UnknownParameter(ParamId(3)));
        assert!(g.nodes.is_empty());
    }

    #[test]
    fn rejects_duplicate_inputs() {
        let mut g = Graph::new();
        let err = g
            .add_node(
                "a",
                None,
                vec![input("x", Binding::Implicit), input("x", Binding::Implicit)],
                "int",
            )
            .unwrap_err();
        assert!(matches!(err, GraphError::DuplicateInput { .. }));
    }

    #[test]
    fn json_roundtrip() {
        let g = sample();
        assert_eq!(Graph::from_json(&g.to_json()).unwrap(), g);
    }

    #[test]
    fn json_with_cycle_is_rejected() {
        let mut g = Graph::new();
        g.add_node("a", None, vec![], "int").unwrap();
        g.add_node(
            "b",
            None,
            vec![input("x", Binding::Node { node: NodeId(0) })],
            "int",
        )
        .unwrap();
        g.nodes[0]
            .inputs
            .push(input("y", Binding::Node { node: NodeId(1) }));
        assert_eq!(g.validate(), Err(GraphError::Cycle));
        assert_eq!(Graph::from_json(&g.to_json()), Err(GraphError::Cycle));
    }

    #[test]
    fn malformed_json_is_an_error() {
        assert!(matches!(Graph::from_json("{"), Err(GraphError::Json(_))));
    }
}

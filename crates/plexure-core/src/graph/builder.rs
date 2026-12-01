//! Putting a [`Graph`] together, and what makes one valid.

use super::traverse::reach;
use super::{
    Binding, Direction, EdgeKind, Graph, GraphError, Index, Input, Node, NodeId, ParamId, ParamKey,
    Parameter, Vertex,
};
use crate::graph::Query;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::sync::Arc;

/// A graph being put together, or one received and not checked yet: nothing is
/// guaranteed about it. [`Self::build`] makes it a [`Graph`].
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct GraphBuilder {
    pub nodes: Vec<Node>,
    pub parameters: Vec<Parameter>,
}

impl GraphBuilder {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn node(&self, id: NodeId) -> Option<&Node> {
        self.nodes.get(id.0)
    }

    pub fn parameter(&self, id: ParamId) -> Option<&Parameter> {
        self.parameters.get(id.0)
    }

    /// The id the next node gets.
    pub fn next_node(&self) -> NodeId {
        NodeId(self.nodes.len())
    }

    /// The id the next parameter gets.
    pub fn next_parameter(&self) -> ParamId {
        ParamId(self.parameters.len())
    }

    /// Adds a parameter, giving it its id.
    pub fn push_parameter(&mut self, mut parameter: Parameter) -> ParamId {
        parameter.id = self.next_parameter();
        self.parameters.push(parameter);
        ParamId(self.parameters.len() - 1)
    }

    /// Defines an explicit parameter.
    pub fn add_parameter(&mut self, ty: impl Into<String>, name: Option<String>) -> ParamId {
        self.push_parameter(Parameter::new(ty, name))
    }

    /// Adds `parameters`, numbered from [`Self::next_parameter`] on, and then
    /// `node`, giving it its id: all of it, or nothing if the graph would not be
    /// valid. The node can only be bound to nodes that already exist, which keeps
    /// the graph acyclic by construction.
    pub fn try_add(
        &mut self,
        parameters: Vec<Parameter>,
        mut node: Node,
    ) -> Result<NodeId, GraphError> {
        let (nodes, before) = (self.nodes.len(), self.parameters.len());
        let id = self.next_node();
        node.id = id;
        for parameter in parameters {
            self.push_parameter(parameter);
        }
        let earlier = check_earlier(&node);
        self.nodes.push(node);
        let checked = earlier.and_then(|()| self.clone().build().map(|_| ()));
        if let Err(error) = checked {
            self.nodes.truncate(nodes);
            self.parameters.truncate(before);
            return Err(error);
        }
        Ok(id)
    }

    /// Adds a node with these inputs. Only that what it refers to exists is
    /// checked: more may be said about it in [`Self::nodes`] before the whole is
    /// checked by [`Self::build`].
    pub fn add_node(
        &mut self,
        name: impl Into<String>,
        doc: Option<String>,
        inputs: Vec<Input>,
        returns: impl Into<String>,
    ) -> Result<NodeId, GraphError> {
        let mut node = Node::new(name, inputs, returns);
        node.id = self.next_node();
        node.doc = doc;
        let id = node.id;
        check_earlier(&node)?;
        self.nodes.push(node);
        // Not indexed: only to look up what the node refers to.
        let graph = Graph {
            nodes: self.nodes.as_slice().into(),
            parameters: self.parameters.as_slice().into(),
            index: Default::default(),
        };
        if let Err(error) = graph.check_references(&graph.nodes[id.0]) {
            self.nodes.pop();
            return Err(error);
        }
        Ok(id)
    }

    /// Checks all invariants: ids match positions, references resolve, input
    /// names are unique per node, browser nodes are only used by browser nodes,
    /// no node sets what is upstream of it, and the graph is acyclic.
    pub fn build(self) -> Result<Graph, GraphError> {
        let mut graph = Graph {
            nodes: self.nodes.into(),
            parameters: self.parameters.into(),
            index: Default::default(),
        };
        graph.index = Arc::new(graph.validate()?);
        Ok(graph)
    }

    /// Serializes to JSON, as [`Graph::to_json`] does.
    pub fn to_json(&self) -> String {
        serde_json::to_string(self).expect("a graph is always serializable")
    }
}

/// That `node`, which is being added, only takes from nodes which are there.
fn check_earlier(node: &Node) -> Result<(), GraphError> {
    let later = node.edges().find_map(|edge| {
        let from = edge.from.node()?;
        (edge.to == Vertex::Node(node.id) && from.0 >= node.id.0).then_some(from)
    });
    later.map_or(Ok(()), |later| Err(GraphError::UnknownNode(later)))
}

impl TryFrom<GraphBuilder> for Graph {
    type Error = GraphError;

    fn try_from(builder: GraphBuilder) -> Result<Self, GraphError> {
        builder.build()
    }
}

impl Graph {
    /// A builder which starts with what the graph has.
    pub fn to_builder(&self) -> GraphBuilder {
        GraphBuilder {
            nodes: self.nodes.to_vec(),
            parameters: self.parameters.to_vec(),
        }
    }

    /// See [`GraphBuilder::build`], the only way to a graph which has any nodes.
    /// Returns what follows from the graph, if it is valid.
    fn validate(&self) -> Result<Index, GraphError> {
        for (i, p) in self.parameters.iter().enumerate() {
            if p.id.0 != i {
                return Err(GraphError::BadId(format!("parameter {i}")));
            }
            if let Some(source) = p.source {
                let node = self.node(source).ok_or(GraphError::UnknownNode(source))?;
                let again = self.parameters[..i].iter().any(|q| q.source == p.source);
                if again || node.browser {
                    return Err(GraphError::BadSource(node.name.clone()));
                }
            }
        }
        for (i, node) in self.nodes.iter().enumerate() {
            if node.id.0 != i {
                return Err(GraphError::BadId(format!("node {i}")));
            }
            self.check_references(node)?;
            self.check_browser(node)?;
        }
        let mut index = Index::new(&self.nodes, &self.parameters);
        // The latest first: when one is added, it is the one to blame.
        for node in self.nodes.iter().rev() {
            check_targets(&index, node, &self.parameters)?;
        }
        // Setting a parameter upstream of a node would be a cycle too.
        index.sort(self)?;
        Ok(index)
    }

    /// That what `node` refers to exists, and its input names are unique.
    fn check_references(&self, node: &Node) -> Result<(), GraphError> {
        let mut seen = HashSet::new();
        if let Some(input) = node.inputs.iter().find(|i| !seen.insert(i.name.as_str())) {
            return Err(GraphError::DuplicateInput {
                node: node.name.clone(),
                input: input.name.clone(),
            });
        }
        for edge in node.edges() {
            for vertex in [edge.from, edge.to] {
                match vertex {
                    Vertex::Node(id) if self.node(id).is_none() => {
                        return Err(GraphError::UnknownNode(id));
                    }
                    Vertex::Parameter(id) if self.parameter(id).is_none() => {
                        return Err(GraphError::UnknownParameter(id));
                    }
                    _ => {}
                }
            }
            if let EdgeKind::Query(Query::Annotations { layer, .. }) = edge.kind
                && let Some(of) = edge.from.node().and_then(|id| self.node(id))
                && of.annotate.as_ref().is_none_or(|a| layer >= a.layers.len())
            {
                return Err(GraphError::NoSuchLayer {
                    node: node.name.clone(),
                    of: of.name.clone(),
                });
            }
        }
        let key = node.annotate.iter().flat_map(|a| a.key.iter().flatten());
        for &key in key {
            match key {
                ParamKey::Explicit { parameter } if self.parameter(parameter).is_none() => {
                    return Err(GraphError::UnknownParameter(parameter));
                }
                ParamKey::Implicit { node: of, input } => {
                    let found = self.node(of).and_then(|n| n.inputs.get(input));
                    if found.is_none_or(|i| i.binding != Binding::Implicit) {
                        return Err(GraphError::UnknownNode(of));
                    }
                }
                ParamKey::Explicit { .. } => {}
            }
        }
        Ok(())
    }

    /// That only browser nodes are bound to browser nodes, and that those do
    /// nothing which needs the server.
    fn check_browser(&self, node: &Node) -> Result<(), GraphError> {
        let name = || node.name.clone();
        if !node.browser {
            let from = node.edges().find_map(|edge| {
                let (from, _) = edge.nodes()?;
                let needed = matches!(edge.kind, EdgeKind::Data | EdgeKind::Overlay);
                self.node(from).filter(|from| needed && from.browser)
            });
            return match from {
                Some(from) => Err(GraphError::BrowserInput {
                    node: name(),
                    from: from.name.clone(),
                }),
                None => Ok(()),
            };
        }
        let has = |wanted: fn(EdgeKind) -> bool| node.edges().any(|e| wanted(e.kind));
        if has(|kind| kind == EdgeKind::Query(Query::History)) {
            return Err(GraphError::BrowserHistory(name()));
        }
        if node.annotate.is_some()
            || has(|k| matches!(k, EdgeKind::Query(Query::Annotations { .. })))
        {
            return Err(GraphError::BrowserAnnotations(name()));
        }
        if has(|kind| matches!(kind, EdgeKind::Setter | EdgeKind::Select)) {
            return Err(GraphError::BrowserSelect(name()));
        }
        Ok(())
    }
}

/// That no parameter `node` sets is upstream of it, counting all edges which
/// order, those of setting among them.
fn check_targets(index: &Index, node: &Node, parameters: &[Parameter]) -> Result<(), GraphError> {
    let ordering = node.edges().filter(|e| e.kind.orders());
    let set: Vec<ParamId> = ordering.filter_map(|e| e.to.parameter()).collect();
    if set.is_empty() {
        return Ok(());
    }
    let upstream = reach(
        [Vertex::Node(node.id)],
        Direction::Upstream,
        |vertex| index.incoming(vertex),
        |kind| kind.orders(),
    );
    match set
        .into_iter()
        .find(|&p| upstream.contains(&Vertex::Parameter(p)))
    {
        Some(parameter) => Err(GraphError::SelectUpstream {
            node: node.name.clone(),
            parameter: parameters[parameter.0].display_name(),
        }),
        None => Ok(()),
    }
}

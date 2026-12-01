//! What is derived from a [`Graph`] once, when it is built, as it does not change
//! after that.

use super::{Edge, Graph, GraphError, Node, NodeId, ParamKey, Parameter, Passes, Vertex};
use std::collections::BTreeSet;

/// The edges by their ends, and what follows from them.
#[derive(Debug, Default)]
pub(super) struct Index {
    edges: Vec<Edge>,
    /// The number of nodes: the position of parameter 0.
    nodes: usize,
    /// Indices into `edges`, by the position of the vertex they go to.
    incoming: Vec<Vec<usize>>,
    /// The same, by the one they come from.
    outgoing: Vec<Vec<usize>>,
    /// The nodes in topological order.
    pub(super) order: Vec<NodeId>,
    /// The parameters which affect the result of each node.
    pub(super) parameter_sets: Vec<BTreeSet<ParamKey>>,
}

impl Index {
    /// The edges of a graph whose references all resolve, by their ends. What
    /// follows from them is for [`Self::sort`] to find.
    pub(super) fn new(nodes: &[Node], parameters: &[Parameter]) -> Self {
        let edges: Vec<Edge> = super::edges::declared(nodes, parameters).collect();
        let mut index = Self {
            nodes: nodes.len(),
            incoming: vec![Vec::new(); nodes.len() + parameters.len()],
            outgoing: vec![Vec::new(); nodes.len() + parameters.len()],
            ..Self::default()
        };
        for (i, edge) in edges.iter().enumerate() {
            let (from, to) = (index.position(edge.from), index.position(edge.to));
            index.outgoing[from].push(i);
            index.incoming[to].push(i);
        }
        index.edges = edges;
        index
    }

    fn position(&self, vertex: Vertex) -> usize {
        match vertex {
            Vertex::Node(node) => node.0,
            Vertex::Parameter(parameter) => self.nodes + parameter.0,
        }
    }

    pub(super) fn edges(&self) -> &[Edge] {
        &self.edges
    }

    fn at<'a>(
        &'a self,
        lists: &'a [Vec<usize>],
        vertex: Vertex,
    ) -> impl Iterator<Item = Edge> + 'a {
        let known = match vertex {
            Vertex::Node(node) => node.0 < self.nodes,
            Vertex::Parameter(_) => true,
        };
        let list = lists.get(self.position(vertex)).filter(|_| known);
        list.into_iter().flatten().map(|&i| self.edges[i])
    }

    pub(super) fn incoming(&self, vertex: Vertex) -> impl Iterator<Item = Edge> + '_ {
        self.at(&self.incoming, vertex)
    }

    pub(super) fn outgoing(&self, vertex: Vertex) -> impl Iterator<Item = Edge> + '_ {
        self.at(&self.outgoing, vertex)
    }

    /// Finds the order and the parameter sets; fails if there is a cycle.
    pub(super) fn sort(&mut self, graph: &Graph) -> Result<(), GraphError> {
        let count = self.incoming.len();
        let ordering = |list: &Vec<usize>| {
            let edges = list.iter().filter(|&&i| self.edges[i].kind.orders());
            edges.count()
        };
        let mut pending: Vec<usize> = self.incoming.iter().map(ordering).collect();
        let mut ready: Vec<usize> = (0..count).filter(|&i| pending[i] == 0).collect();
        let mut sorted = 0;
        self.order = Vec::with_capacity(self.nodes);
        self.parameter_sets = vec![BTreeSet::new(); self.nodes];
        while let Some(i) = ready.pop() {
            sorted += 1;
            // What it takes from is done, so its parameters can be found.
            if i < self.nodes {
                self.order.push(NodeId(i));
                self.parameter_sets[i] = self.parameters_of(graph, &graph.nodes[i]);
            }
            let outgoing = self.outgoing[i].iter();
            for &edge in outgoing.filter(|&&e| self.edges[e].kind.orders()) {
                let to = self.position(self.edges[edge].to);
                pending[to] -= 1;
                if pending[to] == 0 {
                    ready.push(to);
                }
            }
        }
        if sorted == count {
            Ok(())
        } else {
            Err(GraphError::Cycle)
        }
    }

    /// The parameters which affect the result of `node`, given those of what it
    /// takes from.
    fn parameters_of(&self, graph: &Graph, node: &Node) -> BTreeSet<ParamKey> {
        let mut found = BTreeSet::new();
        for (i, input) in node.inputs.iter().enumerate() {
            let Some(edge) = input.binding.edge(node.id, i) else {
                // An implicit one, if it is a parameter at all.
                found.extend(graph.input_parameter(node.id, i));
                continue;
            };
            match (edge.kind.passes(), edge.from) {
                (Passes::All, Vertex::Node(from)) => {
                    found.extend(self.parameter_sets[from.0].iter().copied());
                }
                (Passes::AnnotationKey, Vertex::Node(from)) => {
                    let given = graph.nodes[from.0].annotate.as_ref();
                    match given.and_then(|a| a.key.as_ref()) {
                        Some(key) => found.extend(key.iter().copied()),
                        None => found.extend(self.parameter_sets[from.0].iter().copied()),
                    }
                }
                (Passes::Itself, Vertex::Parameter(parameter)) => {
                    found.insert(ParamKey::Explicit { parameter });
                }
                _ => {}
            }
        }
        found
    }
}

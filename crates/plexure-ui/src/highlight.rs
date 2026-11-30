//! What is selected, and what is highlighted because of that.

use egui::Color32;
use plexure_core::{Graph, NodeId, ParamKey};
use std::collections::BTreeMap;

/// Color of what the selection depends on.
pub(crate) const UPSTREAM_COLOR: Color32 = Color32::from_rgb(0x3a, 0xa8, 0x6b);
/// Color of what depends on the selection.
pub(crate) const DOWNSTREAM_COLOR: Color32 = Color32::from_rgb(0xa8, 0x6b, 0xd9);

/// A faint version of a color, for backgrounds in light and dark themes.
pub(crate) fn tint(color: Color32) -> Color32 {
    color.gamma_multiply(0.22)
}

/// The node or parameter the user clicked.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Selection {
    Parameter(ParamKey),
    Node(NodeId),
}

/// Why something is highlighted.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Relation {
    Selected,
    /// The selection depends on it.
    Upstream,
    /// It depends on the selection.
    Downstream,
}

impl Relation {
    /// The color for something related to the selection; the selection itself has
    /// the colors of the theme.
    pub(crate) fn color(self) -> Option<Color32> {
        match self {
            Self::Selected => None,
            Self::Upstream => Some(UPSTREAM_COLOR),
            Self::Downstream => Some(DOWNSTREAM_COLOR),
        }
    }
}

/// What is highlighted.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Highlight {
    pub params: BTreeMap<ParamKey, Relation>,
    pub nodes: BTreeMap<NodeId, Relation>,
}

impl Highlight {
    pub(crate) fn of(
        graph: &Graph,
        selection: Option<Selection>,
        upstream: bool,
        downstream: bool,
        // Also through the nodes which define parameters.
        definitions: bool,
    ) -> Self {
        let mut highlight = Self::default();
        let (params, nodes) = (&mut highlight.params, &mut highlight.nodes);
        match selection {
            None => {}
            Some(Selection::Parameter(key)) => {
                params.insert(key, Relation::Selected);
                let source = graph.parameter_source(key).filter(|_| definitions);
                // Else nothing is upstream of a parameter.
                if upstream && let Some(source) = source {
                    let (found, of) = graph.upstream_through_definitions(source);
                    nodes.extend(found.into_iter().map(|n| (n, Relation::Upstream)));
                    nodes.insert(source, Relation::Upstream);
                    params.extend(of.into_iter().map(|p| (p, Relation::Upstream)));
                }
                if downstream {
                    let found = graph.downstream_set(key);
                    if definitions {
                        let (more, of) = graph.downstream_through_definitions(found.clone());
                        nodes.extend(more.into_iter().map(|n| (n, Relation::Downstream)));
                        params.extend(of.into_iter().map(|p| (p, Relation::Downstream)));
                    }
                    nodes.extend(found.into_iter().map(|n| (n, Relation::Downstream)));
                }
            }
            Some(Selection::Node(node)) => {
                nodes.insert(node, Relation::Selected);
                if upstream {
                    let (found, of) = if definitions {
                        graph.upstream_through_definitions(node)
                    } else {
                        (graph.upstream_nodes(node), graph.parameter_set(node).clone())
                    };
                    params.extend(of.into_iter().map(|p| (p, Relation::Upstream)));
                    nodes.extend(found.into_iter().map(|n| (n, Relation::Upstream)));
                }
                if downstream {
                    let (found, of) = if definitions {
                        graph.downstream_through_definitions([node])
                    } else {
                        (graph.downstream_nodes(node), Default::default())
                    };
                    params.extend(of.into_iter().map(|p| (p, Relation::Downstream)));
                    nodes.extend(found.into_iter().map(|n| (n, Relation::Downstream)));
                }
            }
        }
        highlight
    }
}

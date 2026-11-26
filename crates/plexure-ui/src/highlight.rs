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
    ) -> Self {
        let mut highlight = Self::default();
        let (params, nodes) = (&mut highlight.params, &mut highlight.nodes);
        match selection {
            None => {}
            // Nothing is upstream of a parameter.
            Some(Selection::Parameter(key)) => {
                params.insert(key, Relation::Selected);
                if downstream {
                    let found = graph.downstream_set(key).into_iter();
                    nodes.extend(found.map(|n| (n, Relation::Downstream)));
                }
            }
            Some(Selection::Node(node)) => {
                nodes.insert(node, Relation::Selected);
                if upstream {
                    let found = graph.parameter_set(node).into_iter();
                    params.extend(found.map(|p| (p, Relation::Upstream)));
                    let found = graph.upstream_nodes(node).into_iter();
                    nodes.extend(found.map(|n| (n, Relation::Upstream)));
                }
                if downstream {
                    let found = graph.downstream_nodes(node).into_iter();
                    nodes.extend(found.map(|n| (n, Relation::Downstream)));
                }
            }
        }
        highlight
    }
}

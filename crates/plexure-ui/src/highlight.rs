//! What is selected, and what is highlighted because of that.

use egui::Color32;
use plexure_core::MetadataId;
use plexure_core::{Direction, EdgeGroup, Graph, NodeId, ParamKey, ParamOrNode};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

/// Color of what the selection depends on.
pub(crate) const UPSTREAM_COLOR: Color32 = Color32::from_rgb(0x3a, 0xa8, 0x6b);
/// Color of what depends on the selection.
pub(crate) const DOWNSTREAM_COLOR: Color32 = Color32::from_rgb(0xa8, 0x6b, 0xd9);

/// A faint version of a color, for backgrounds in light and dark themes.
pub(crate) fn tint(color: Color32) -> Color32 {
    color.gamma_multiply(0.22)
}

/// The node, parameter or table of metadata the user clicked.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Selection {
    Parameter(ParamKey),
    Node(NodeId),
    Table(MetadataId),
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
    pub tables: BTreeMap<MetadataId, Relation>,
}

/// Which of what is related to the selection is highlighted.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Directions {
    /// What the selection depends on.
    Upstream,
    /// What depends on the selection.
    Downstream,
    #[default]
    Both,
}

/// What highlighting includes, when it is on.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct HighlightSettings {
    pub directions: Directions,
    /// The types of edges which are followed.
    pub edges: BTreeSet<EdgeGroup>,
}

impl Default for HighlightSettings {
    fn default() -> Self {
        Self {
            directions: Directions::default(),
            edges: BTreeSet::from([EdgeGroup::Data, EdgeGroup::Parameter]),
        }
    }
}

impl Highlight {
    /// The selection, and with `settings` also what is related to it.
    pub(crate) fn of(
        graph: &Graph,
        selection: Option<Selection>,
        settings: Option<&HighlightSettings>,
    ) -> Self {
        let mut highlight = Self::default();
        let Some(selection) = selection else {
            return highlight;
        };
        let start = match selection {
            Selection::Parameter(key) => ParamOrNode::Parameter(key),
            Selection::Node(node) => ParamOrNode::Node(node),
            Selection::Table(table) => ParamOrNode::Table(table),
        };
        if let Some(settings) = settings {
            let (up, down) = match settings.directions {
                Directions::Upstream => (true, false),
                Directions::Downstream => (false, true),
                Directions::Both => (true, true),
            };
            let ways = [
                (up, Direction::Upstream, Relation::Upstream),
                (down, Direction::Downstream, Relation::Downstream),
            ];
            for (_, direction, relation) in ways.into_iter().filter(|way| way.0) {
                let (nodes, params, tables) = graph.related(start, direction, &settings.edges);
                highlight
                    .nodes
                    .extend(nodes.into_iter().map(|n| (n, relation)));
                highlight
                    .params
                    .extend(params.into_iter().map(|p| (p, relation)));
                highlight
                    .tables
                    .extend(tables.into_iter().map(|t| (t, relation)));
            }
        }
        match selection {
            Selection::Parameter(key) => highlight.params.insert(key, Relation::Selected),
            Selection::Node(node) => highlight.nodes.insert(node, Relation::Selected),
            Selection::Table(table) => highlight.tables.insert(table, Relation::Selected),
        };
        highlight
    }
}

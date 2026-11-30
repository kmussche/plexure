//! Layered layout of a compute graph: one column per layer, explicit parameters in
//! the first column, in front of the nodes. Those a node defines are in the column
//! after it.

use egui::{Pos2, Rect, Vec2};
use plexure_core::Graph;

pub const NODE_WIDTH: f32 = 230.0;
pub const PARAM_WIDTH: f32 = 170.0;
pub const HEADER_HEIGHT: f32 = 26.0;
pub const DOC_HEIGHT: f32 = 18.0;
pub const ROW_HEIGHT: f32 = 20.0;
pub const PARAM_HEIGHT: f32 = 46.0;
const PADDING: f32 = 6.0;
const COLUMN_GAP: f32 = 90.0;
const ROW_GAP: f32 = 24.0;

/// Where everything goes, in scene coordinates. Indexed like the graph.
#[derive(Clone, Debug, Default)]
pub struct Layout {
    pub nodes: Vec<Rect>,
    pub parameters: Vec<Rect>,
}

/// Height of a node box: header, optional doc line, one row per input.
pub fn node_height(has_doc: bool, inputs: usize) -> f32 {
    HEADER_HEIGHT + if has_doc { DOC_HEIGHT } else { 0.0 } + inputs as f32 * ROW_HEIGHT + PADDING
}

impl Layout {
    pub fn new(graph: &Graph) -> Self {
        let layers = graph
            .layers()
            .unwrap_or_else(|_| vec![0; graph.nodes().len()]);
        // Parameters a node defines or sets are in a column after it.
        let columns: Vec<usize> = graph
            .parameters()
            .iter()
            .map(|p| graph.parameter_layer(p.id, &layers))
            .collect();
        let layer_count = layers
            .iter()
            .chain(&columns)
            .map(|l| l + 1)
            .max()
            .unwrap_or(0);
        let column_width = NODE_WIDTH.max(PARAM_WIDTH);
        let mut cursors = vec![0.0_f32; layer_count.max(1)];
        let x = |layer: usize| layer as f32 * (column_width + COLUMN_GAP);

        let size = Vec2::new(PARAM_WIDTH, PARAM_HEIGHT);
        let mut place = |layer: usize, size: Vec2| {
            let rect = Rect::from_min_size(Pos2::new(x(layer), cursors[layer]), size);
            cursors[layer] += size.y + ROW_GAP;
            rect
        };
        // Those at the start first, above the nodes there.
        let mut parameters = vec![Rect::NOTHING; graph.parameters().len()];
        for (rect, &column) in parameters.iter_mut().zip(&columns) {
            if column == 0 {
                *rect = place(0, size);
            }
        }

        let nodes = graph
            .nodes()
            .iter()
            .zip(&layers)
            .map(|(node, &layer)| {
                let height = node_height(node.doc_summary().is_some(), node.inputs.len());
                place(layer, Vec2::new(NODE_WIDTH, height))
            })
            .collect();
        for (rect, &column) in parameters.iter_mut().zip(&columns) {
            if column > 0 {
                *rect = place(column, size);
            }
        }

        Self { nodes, parameters }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use plexure_core::{GraphBuilder, Binding, Input};

    #[test]
    fn columns_follow_layers_and_nothing_overlaps() {
        let mut g = GraphBuilder::new();
        let a = g.add_node("a", None, vec![], "int").unwrap();
        let b = g.add_node("b", None, vec![], "int").unwrap();
        let input = |name: &str, binding| Input {
            name: name.into(),
            ty: "int".into(),
            binding,
            default: None,
            choices: None,
        };
        g.add_node(
            "c",
            None,
            vec![
                input("x", Binding::Node { node: a }),
                input("y", Binding::Node { node: b }),
            ],
            "int",
        )
        .unwrap();
        g.add_parameter("int", None);

        let layout = Layout::new(&g.build().unwrap());
        assert!(layout.nodes[2].min.x > layout.nodes[0].max.x);
        assert_eq!(layout.nodes[0].min.x, layout.nodes[1].min.x);
        assert!(layout.nodes[1].min.y >= layout.nodes[0].max.y);
        // the parameter shares the first column with the other root nodes
        assert!(layout.parameters[0].max.y <= layout.nodes[0].min.y);
        assert!(!layout.parameters[0].intersects(layout.nodes[0]));
    }
}

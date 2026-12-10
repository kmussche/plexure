use super::*;
use plexure_core::{Binding, GraphBuilder, Input};
use std::path::PathBuf;

fn fresh(graph: &Graph) -> Layout {
    Layout::new(graph, &mut HashMap::new(), &[])
}

fn input(name: &str, binding: Binding) -> Input {
    Input {
        name: name.into(),
        ty: "int".into(),
        binding,
        default: None,
        choices: None,
        transform: None,
        overrides: Vec::new(),
    }
}

/// The compute graphs of the examples (see `scripts/layout-fixtures.py`).
fn examples() -> Vec<(String, Graph)> {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src/layout/fixtures");
    let mut found: Vec<_> = std::fs::read_dir(dir)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.extension().is_some_and(|e| e == "json"))
        .collect();
    found.sort();
    assert!(found.len() > 10);
    found
        .into_iter()
        .map(|path| {
            let json = std::fs::read_to_string(&path).unwrap();
            let name = path.file_stem().unwrap().to_string_lossy().into_owned();
            let graph = Graph::from_json(&json).unwrap_or_else(|e| panic!("{name}: {e:?}"));
            (name, graph)
        })
        .collect()
}

/// The layout the graph had before the layered one: a column per layer, a stack of
/// boxes in each.
fn old_layout(graph: &Graph) -> Layout {
    let layers = graph.layers();
    let columns: Vec<usize> = graph
        .parameters()
        .iter()
        .map(|p| graph.parameter_layer(p.id, &layers))
        .collect();
    let table_columns: Vec<usize> = graph
        .metadata()
        .iter()
        .map(|t| graph.table_layer(t.id, &layers))
        .collect();
    let count = layers
        .iter()
        .chain(&columns)
        .chain(&table_columns)
        .map(|l| l + 1)
        .max()
        .unwrap_or(1);
    let mut cursors = vec![0.0_f32; count];
    let mut place = |layer: usize, size: Vec2| {
        let x = layer as f32 * (NODE_WIDTH + COLUMN_GAP);
        let rect = Rect::from_min_size(Pos2::new(x, cursors[layer]), size);
        cursors[layer] += size.y + ROW_GAP;
        rect
    };
    let size = Vec2::new(PARAM_WIDTH, PARAM_HEIGHT);
    let mut parameters = vec![Rect::NOTHING; columns.len()];
    for (rect, &column) in parameters.iter_mut().zip(&columns) {
        if column == 0 {
            *rect = place(0, size);
        }
    }
    let mut tables = vec![Rect::NOTHING; table_columns.len()];
    let table_size = |t: &Metadata| Vec2::new(NODE_WIDTH, table_height(t));
    for ((rect, t), &column) in tables.iter_mut().zip(graph.metadata()).zip(&table_columns) {
        if column == 0 {
            *rect = place(0, table_size(t));
        }
    }
    let nodes = graph
        .nodes()
        .iter()
        .zip(&layers)
        .map(|(node, &layer)| {
            let height = node_height(
                node.doc_summary().is_some(),
                node.inputs.len(),
                node.storage.persist,
            );
            place(layer, Vec2::new(NODE_WIDTH, height))
        })
        .collect();
    for ((rect, t), &column) in tables.iter_mut().zip(graph.metadata()).zip(&table_columns) {
        if column > 0 {
            *rect = place(column, table_size(t));
        }
    }
    for (rect, &column) in parameters.iter_mut().zip(&columns) {
        if column > 0 {
            *rect = place(column, size);
        }
    }
    Layout {
        nodes,
        parameters,
        tables,
        edges: vec![Vec::new(); graph.edges().count()],
        extras: Vec::new(),
    }
}

/// Whether the segments `a` and `b` cross, not just touch.
fn crosses(a: (Pos2, Pos2), b: (Pos2, Pos2)) -> bool {
    let side = |p: Pos2, q: Pos2, r: Pos2| (q - p).x * (r - p).y - (q - p).y * (r - p).x;
    let (d1, d2) = (side(a.0, a.1, b.0), side(a.0, a.1, b.1));
    let (d3, d4) = (side(b.0, b.1, a.0), side(b.0, b.1, a.1));
    d1 * d2 < -1e-3 && d3 * d4 < -1e-3
}

/// How many pairs of edges cross, drawn as straight lines through their points.
fn crossings(graph: &Graph, layout: &Layout) -> usize {
    let lines: Vec<Vec<(Pos2, Pos2)>> = graph
        .edges()
        .enumerate()
        .map(|(i, edge)| {
            let (from, to) = layout.ends(graph, &edge);
            let mut points = vec![from];
            points.extend(&layout.edges[i]);
            points.push(to);
            points.windows(2).map(|w| (w[0], w[1])).collect()
        })
        .collect();
    let mut count = 0;
    for (i, a) in lines.iter().enumerate() {
        for b in &lines[i + 1..] {
            count += a
                .iter()
                .flat_map(|x| b.iter().map(move |y| (*x, *y)))
                .filter(|&(x, y)| crosses(x, y))
                .count();
        }
    }
    count
}

#[test]
fn the_layered_layout_has_no_more_crossings_than_the_old_one_on_the_examples() {
    let (mut before, mut after) = (0, 0);
    for (name, graph) in examples() {
        let old = crossings(&graph, &old_layout(&graph));
        let new = crossings(&graph, &fresh(&graph));
        println!("{name}: {old} crossings before, {new} now");
        assert!(new <= old, "{name}: {new} crossings, were {old}");
        before += old;
        after += new;
    }
    println!("all examples: {before} crossings before, {after} now");
    assert!(after < before);
}

#[test]
fn boxes_do_not_overlap_and_no_edge_runs_through_a_box_on_the_examples() {
    for (name, graph) in examples() {
        let layout = fresh(&graph);
        let boxes: Vec<&Rect> = layout.boxes().collect();
        for (i, a) in boxes.iter().enumerate() {
            for b in &boxes[i + 1..] {
                assert!(!a.intersects(**b), "{name}: {a:?} overlaps {b:?}");
            }
        }
        for points in &layout.edges {
            for point in points {
                assert!(
                    boxes.iter().all(|b| !b.contains(*point)),
                    "{name}: {point:?} is in a box"
                );
            }
        }
    }
}

#[test]
fn the_same_graph_is_laid_out_the_same_way() {
    for (name, graph) in examples() {
        let (a, b) = (fresh(&graph), fresh(&graph));
        assert_eq!(a.nodes, b.nodes, "{name}");
        assert_eq!(a.parameters, b.parameters, "{name}");
        assert_eq!(a.tables, b.tables, "{name}");
        assert_eq!(a.edges, b.edges, "{name}");
    }
}

/// The column of a box, from its place.
fn column(rect: Rect) -> usize {
    (rect.right() / (NODE_WIDTH + COLUMN_GAP)).floor() as usize
}

#[test]
fn a_parameter_is_in_the_column_before_the_first_node_using_it() {
    let mut checked = 0;
    for (name, graph) in examples() {
        let layout = fresh(&graph);
        for parameter in graph.parameters() {
            let to = graph
                .edges()
                .filter(|e| e.from == Vertex::Parameter(parameter.id))
                .filter_map(|e| e.to.node())
                .map(|node| column(layout.nodes[node.0]));
            if let Some(first) = to.min() {
                let own = column(layout.parameters[parameter.id.0]);
                assert_eq!(own + 1, first, "{name}: {}", parameter.display_name());
                checked += 1;
            }
        }
    }
    assert!(checked > 10);
}

#[test]
fn a_table_is_after_its_editors_and_before_what_queries_it() {
    let (_, graph) = examples()
        .into_iter()
        .find(|(name, _)| name == "annotations")
        .unwrap();
    let layout = fresh(&graph);
    for edge in graph.edges() {
        match (edge.kind, edge.from, edge.to) {
            (EdgeKind::Edits, Vertex::Node(n), Vertex::Table(t)) => {
                assert!(column(layout.tables[t.0]) > column(layout.nodes[n.0]));
            }
            (EdgeKind::Table, Vertex::Table(t), Vertex::Node(n)) => {
                assert!(column(layout.nodes[n.0]) > column(layout.tables[t.0]));
            }
            _ => {}
        }
    }
}

/// `a`, `b`, and `c` which takes from both, then `d` from `c` and `e` from `a`.
fn chain() -> GraphBuilder {
    let mut g = GraphBuilder::new();
    let a = g.add_node("a", None, vec![], "int").unwrap();
    let b = g.add_node("b", None, vec![], "int").unwrap();
    let from = |x, y| vec![input("x", Binding::Node { node: x }), input("y", Binding::Node { node: y })];
    g.add_node("c", None, from(a, b), "int").unwrap();
    g
}

#[test]
fn what_was_placed_stays_and_what_is_new_goes_where_nothing_is() {
    let mut placed = HashMap::new();
    let first = Layout::new(&chain().build().unwrap(), &mut placed, &[]);
    assert_eq!(placed.len(), 3);
    // The user moves a box, and a node is added which takes from it.
    let moved = first.nodes[0].min + egui::vec2(10.0, 400.0);
    placed.insert(
        node_identity(&chain().build().unwrap(), 0),
        moved,
    );
    let mut g = chain();
    let a = plexure_core::NodeId(0);
    let own = vec![input("x", Binding::Node { node: a })];
    g.add_node("d", None, own, "int").unwrap();
    let graph = g.build().unwrap();
    let layout = Layout::new(&graph, &mut placed, &[]);
    assert_eq!(layout.nodes[0].min, moved);
    assert_eq!(layout.nodes[1].min, first.nodes[1].min);
    assert_eq!(layout.nodes[2].min, first.nodes[2].min);
    assert_eq!(placed.len(), 4);
    let boxes: Vec<&Rect> = layout.boxes().collect();
    for (i, a) in boxes.iter().enumerate() {
        for b in &boxes[i + 1..] {
            assert!(!a.intersects(**b), "{a:?} overlaps {b:?}");
        }
    }
}

#[test]
fn a_new_box_in_a_column_of_boxes_which_stay_goes_past_them() {
    let mut placed = HashMap::new();
    let graph = chain().build().unwrap();
    let first = Layout::new(&graph, &mut placed, &[]);
    // Where `c` went is where the new node `d` would be put, so it moves down.
    let mut g = chain();
    g.add_node("d", None, vec![input("x", Binding::Node { node: plexure_core::NodeId(0) }), input("y", Binding::Node { node: plexure_core::NodeId(1) })], "int").unwrap();
    let layout = Layout::new(&g.build().unwrap(), &mut placed, &[]);
    assert_eq!(layout.nodes[2], first.nodes[2]);
    assert!(!layout.nodes[3].intersects(layout.nodes[2]));
}

#[test]
fn extras_get_a_box_in_the_layer_after_their_node() {
    let graph = chain().build().unwrap();
    let extra = Extra {
        node: plexure_core::NodeId(2),
        size: Vec2::new(220.0, 100.0),
    };
    let layout = Layout::new(&graph, &mut HashMap::new(), &[extra]);
    assert_eq!(layout.extras.len(), 1);
    assert!(layout.extras[0].min.x > layout.nodes[2].max.x);
    assert!(layout.boxes().all(|b| !b.intersects(layout.extras[0])));
}

#[test]
fn an_edge_over_several_layers_runs_through_the_gaps() {
    // `a` feeds `b`, `b` feeds `c`, and `a` feeds `c` too: the last one is long.
    let mut g = GraphBuilder::new();
    let a = g.add_node("a", None, vec![], "int").unwrap();
    let b = g
        .add_node("b", None, vec![input("x", Binding::Node { node: a })], "int")
        .unwrap();
    let both = vec![
        input("x", Binding::Node { node: a }),
        input("y", Binding::Node { node: b }),
    ];
    g.add_node("c", None, both, "int").unwrap();
    let graph = g.build().unwrap();
    let layout = fresh(&graph);
    let long: Vec<_> = layout.edges.iter().filter(|e| !e.is_empty()).collect();
    assert_eq!(long.len(), 1);
    assert_eq!(long[0].len(), 1);
    assert!(layout.boxes().all(|b| !b.contains(long[0][0])));
}

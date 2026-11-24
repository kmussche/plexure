//! The plexure user interface, shared by the native and web apps.
//!
//! The UI is a plain [`egui`] widget tree ([`PlexureApp::show`]) so it can be
//! tested headlessly with `egui_kittest`, and is wrapped in an
//! [`eframe::App`] for actually running it.
//!
//! The app is told about the compute graph through [`PlexureApp::new`] or
//! [`PlexureApp::set_graph`]; frontends obtain it as JSON (see
//! [`plexure_core::Graph::from_json`]).

pub mod layout;

use egui::{Align2, Color32, FontId, Pos2, Rect, Stroke, StrokeKind, Ui};
use layout::{DOC_HEIGHT, HEADER_HEIGHT, Layout, ROW_HEIGHT};
use plexure_core::{Binding, Graph};

/// Window / page title.
pub const APP_TITLE: &str = "plexure";

/// Application state of the plexure UI.
#[derive(Debug)]
pub struct PlexureApp {
    graph: Graph,
    layout: Layout,
    /// Visible part of the graph scene; a zero rect means "fit everything".
    scene_rect: Rect,
    error: Option<String>,
}

impl Default for PlexureApp {
    fn default() -> Self {
        Self {
            graph: Graph::default(),
            layout: Layout::default(),
            scene_rect: Rect::ZERO,
            error: None,
        }
    }
}

impl PlexureApp {
    pub fn new(graph: Graph) -> Self {
        let mut app = Self::default();
        app.set_graph(graph);
        app
    }

    /// Like [`Self::new`], from the JSON produced by `Graph::to_json`. An invalid
    /// document shows up as an error message in the UI.
    pub fn from_json(json: &str) -> Self {
        match Graph::from_json(json) {
            Ok(graph) => Self::new(graph),
            Err(e) => Self {
                error: Some(e.to_string()),
                ..Self::default()
            },
        }
    }

    /// Replaces the displayed graph.
    pub fn set_graph(&mut self, graph: Graph) {
        self.layout = Layout::new(&graph);
        self.graph = graph;
        self.scene_rect = Rect::ZERO;
        self.error = None;
    }

    pub fn graph(&self) -> &Graph {
        &self.graph
    }

    /// Draws the whole UI into `ui`.
    pub fn show(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            ui.heading(APP_TITLE);
            ui.weak(format!("v{}", plexure_core::version()));
            ui.separator();
            ui.label(self.summary());
            ui.separator();
            if ui.button("Reset view").clicked() {
                self.scene_rect = Rect::ZERO;
            }
        });
        ui.separator();

        if let Some(error) = &self.error {
            ui.colored_label(ui.visuals().error_fg_color, error);
        } else if self.graph.is_empty() {
            ui.centered_and_justified(|ui| {
                ui.weak(
                    "No compute graph: define nodes with @plexure.node() and pass the graph on.",
                );
            });
        } else {
            self.show_graph(ui);
        }
    }

    fn summary(&self) -> String {
        let nodes = self.graph.nodes.len();
        let edges = self.graph.edges().count();
        let explicit = self.graph.parameters.len();
        let implicit = self.graph.implicit_parameters().count();
        format!(
            "{nodes} nodes · {edges} edges · {explicit} explicit and {implicit} implicit parameters"
        )
    }

    fn show_graph(&mut self, ui: &mut Ui) {
        let Self {
            graph,
            layout,
            scene_rect,
            ..
        } = self;
        egui::Scene::new()
            .zoom_range(0.1..=3.0)
            .show(ui, scene_rect, |ui| draw_graph(ui, graph, layout));
    }
}

/// Output port of a box, on its right edge.
fn out_port(rect: Rect, y: f32) -> Pos2 {
    Pos2::new(rect.right(), y)
}

/// Row `i` of a node box (the rows after header and optional doc line).
fn row_rect(rect: Rect, has_doc: bool, i: usize) -> Rect {
    let top = rect.top() + HEADER_HEIGHT + if has_doc { DOC_HEIGHT } else { 0.0 };
    Rect::from_min_size(
        Pos2::new(rect.left(), top + i as f32 * ROW_HEIGHT),
        egui::vec2(rect.width(), ROW_HEIGHT),
    )
}

fn draw_graph(ui: &mut Ui, graph: &Graph, layout: &Layout) {
    let visuals = ui.visuals().clone();
    let edge_stroke = Stroke::new(1.5, visuals.text_color().gamma_multiply(0.7));
    let param_color = Color32::from_rgb(0xd9, 0x9a, 0x2b);
    let param_stroke = Stroke::new(1.5, param_color.gamma_multiply(0.8));
    let font = FontId::proportional(13.0);

    let curve = |ui: &Ui, from: Pos2, to: Pos2, stroke: Stroke| {
        let dx = ((to.x - from.x).abs() * 0.5).max(30.0);
        ui.painter()
            .add(egui::epaint::CubicBezierShape::from_points_stroke(
                [
                    from,
                    from + egui::vec2(dx, 0.0),
                    to - egui::vec2(dx, 0.0),
                    to,
                ],
                false,
                Color32::TRANSPARENT,
                stroke,
            ));
        ui.painter().circle_filled(to, 3.5, stroke.color);
    };

    // Edges first, so the boxes cover their ends.
    for edge in graph.edges() {
        let from = layout.nodes[edge.from.0];
        let to_node = &graph.nodes[edge.to.0];
        let row = row_rect(
            layout.nodes[edge.to.0],
            to_node.doc_summary().is_some(),
            edge.input,
        );
        curve(
            ui,
            out_port(from, from.top() + HEADER_HEIGHT / 2.0),
            Pos2::new(row.left(), row.center().y),
            edge_stroke,
        );
    }
    for node in &graph.nodes {
        let rect = layout.nodes[node.id.0];
        for (i, input) in node.inputs.iter().enumerate() {
            if let Binding::Parameter { parameter } = input.binding {
                let p = layout.parameters[parameter.0];
                let row = row_rect(rect, node.doc_summary().is_some(), i);
                curve(
                    ui,
                    out_port(p, p.center().y),
                    Pos2::new(row.left(), row.center().y),
                    param_stroke,
                );
            }
        }
    }

    for parameter in &graph.parameters {
        let rect = layout.parameters[parameter.id.0];
        let painter = ui.painter();
        painter.rect(
            rect,
            rect.height() / 2.0,
            param_color.gamma_multiply(0.15),
            param_stroke,
            StrokeKind::Inside,
        );
        ui.put(
            Rect::from_min_size(
                rect.min + egui::vec2(14.0, 4.0),
                egui::vec2(rect.width() - 28.0, 18.0),
            ),
            egui::Label::new(egui::RichText::new(parameter.display_name()).strong()).truncate(),
        );
        ui.put(
            Rect::from_min_size(
                rect.min + egui::vec2(14.0, 24.0),
                egui::vec2(rect.width() - 28.0, 16.0),
            ),
            egui::Label::new(egui::RichText::new(&parameter.ty).weak().small()).truncate(),
        );
    }

    for node in &graph.nodes {
        let rect = layout.nodes[node.id.0];
        let doc = node.doc_summary();
        let painter = ui.painter();
        painter.rect(
            rect,
            6.0,
            visuals.extreme_bg_color,
            Stroke::new(1.0, visuals.widgets.noninteractive.bg_stroke.color),
            StrokeKind::Inside,
        );
        let header = Rect::from_min_size(rect.min, egui::vec2(rect.width(), HEADER_HEIGHT));
        painter.rect_filled(header, 6.0, visuals.widgets.inactive.bg_fill);
        painter.circle_filled(out_port(rect, header.center().y), 3.5, edge_stroke.color);

        let inner = |r: Rect| r.shrink2(egui::vec2(10.0, 0.0));
        ui.put(
            inner(header),
            egui::Label::new(egui::RichText::new(&node.name).strong()).truncate(),
        );
        // Return type, right aligned in the header.
        ui.painter().text(
            Pos2::new(header.right() - 10.0, header.center().y),
            Align2::RIGHT_CENTER,
            format!("-> {}", node.returns),
            font.clone(),
            visuals.weak_text_color(),
        );
        if let Some(doc) = doc {
            let r = Rect::from_min_size(
                Pos2::new(rect.left(), header.bottom()),
                egui::vec2(rect.width(), DOC_HEIGHT),
            );
            ui.put(
                inner(r),
                egui::Label::new(egui::RichText::new(doc).weak().small()).truncate(),
            );
        }
        for (i, input) in node.inputs.iter().enumerate() {
            let row = row_rect(rect, doc.is_some(), i);
            let (text, color) = match input.binding {
                Binding::Implicit => (
                    format!("{}: {}  · parameter", input.name, input.ty),
                    param_color,
                ),
                _ => (
                    format!("{}: {}", input.name, input.ty),
                    visuals.text_color(),
                ),
            };
            ui.put(
                inner(row),
                egui::Label::new(
                    egui::RichText::new(text)
                        .color(color)
                        .monospace()
                        .size(12.0),
                )
                .truncate(),
            );
            ui.painter().circle_filled(
                Pos2::new(row.left(), row.center().y),
                3.5,
                edge_stroke.color,
            );
        }
    }
}

impl eframe::App for PlexureApp {
    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        egui::CentralPanel::default().show(ui, |ui| self.show(ui));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui_kittest::Harness;
    use egui_kittest::kittest::Queryable;
    use plexure_core::Input;

    fn input(name: &str, ty: &str, binding: Binding) -> Input {
        Input {
            name: name.into(),
            ty: ty.into(),
            binding,
        }
    }

    fn sample() -> Graph {
        let mut g = Graph::new();
        let compute = g
            .add_node(
                "compute",
                Some("Some very complex computation".into()),
                vec![],
                "int",
            )
            .unwrap();
        g.add_node(
            "answer",
            None,
            vec![input("value", "int", Binding::Node { node: compute })],
            "str",
        )
        .unwrap();
        let p = g.add_parameter("float", Some("scale".into()));
        g.add_node(
            "bar",
            None,
            vec![
                input("x", "float", Binding::Parameter { parameter: p }),
                input("y", "float", Binding::Implicit),
            ],
            "float",
        )
        .unwrap();
        g
    }

    fn harness(app: PlexureApp) -> Harness<'static, PlexureApp> {
        Harness::new_ui_state(|ui, app: &mut PlexureApp| app.show(ui), app)
    }

    #[test]
    fn empty_graph_shows_hint() {
        let harness = harness(PlexureApp::default());
        harness.get_by_label_contains("No compute graph");
        harness.get_by_label("0 nodes · 0 edges · 0 explicit and 0 implicit parameters");
    }

    #[test]
    fn shows_graph_structure() {
        let harness = harness(PlexureApp::new(sample()));
        harness.get_by_label("3 nodes · 1 edges · 1 explicit and 1 implicit parameters");
        harness.get_by_label("compute");
        harness.get_by_label("answer");
        harness.get_by_label("bar");
        harness.get_by_label("Some very complex computation");
        harness.get_by_label("value: int");
        harness.get_by_label("x: float");
        harness.get_by_label("y: float  · parameter");
        harness.get_by_label("scale");
    }

    #[test]
    fn loads_json_and_reports_errors() {
        let ok = harness(PlexureApp::from_json(&sample().to_json()));
        ok.get_by_label("answer");

        let bad = harness(PlexureApp::from_json("{"));
        bad.get_by_label_contains("invalid graph JSON");
    }

    #[test]
    fn set_graph_replaces_the_display() {
        let mut harness = harness(PlexureApp::default());
        harness.state_mut().set_graph(sample());
        harness.run();
        harness.get_by_label("answer");
    }
}

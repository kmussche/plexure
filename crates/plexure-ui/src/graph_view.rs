//! The graph view: boxes for nodes and explicit parameters, which can be dragged.

use crate::highlight::tint;
use crate::layout::{DOC_HEIGHT, HEADER_HEIGHT, Layout, ROW_HEIGHT};
use crate::pyodide_icon;
use crate::{Highlight, Relation, Selection};
use egui::text::{LayoutJob, TextWrapping};
use egui::{Align2, Color32, FontId, Id, Pos2, Rect, Sense, Stroke, StrokeKind, Ui, Vec2};
use plexure_core::{Binding, Graph, Node, ParamKey};

pub(crate) const PARAM_COLOR: Color32 = Color32::from_rgb(0xd9, 0x9a, 0x2b);

/// A box that was dragged, and how far.
#[derive(Clone, Copy, Debug)]
pub enum Dragged {
    Node(usize, Vec2),
    Parameter(usize, Vec2),
}

/// What the user did with the graph.
#[derive(Clone, Copy, Debug, Default)]
pub struct Interaction {
    pub dragged: Option<Dragged>,
    pub clicked: Option<Selection>,
}

/// The outline of a box, given how it is highlighted.
fn outline(relation: Option<Relation>, accent: Stroke, normal: Stroke) -> Stroke {
    match relation {
        None => normal,
        Some(relation) => relation
            .color()
            .map_or(accent, |color| Stroke::new(1.5, color)),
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

/// Text in a box. Not selectable, so that dragging it drags the box.
fn label(ui: &mut Ui, rect: Rect, text: egui::RichText) {
    ui.put(
        rect,
        egui::Label::new(text).truncate().selectable(false),
    );
}

/// A box which can be clicked and dragged: whether it was clicked, and how far it
/// was dragged.
fn box_area(ui: &mut Ui, rect: Rect, id: Id) -> (bool, Option<Vec2>) {
    let response = ui
        .interact(rect, id, Sense::click_and_drag())
        .on_hover_cursor(egui::CursorIcon::Grab);
    let delta = response.dragged().then(|| response.drag_delta());
    (response.clicked(), delta)
}

/// Side of the mark of browser nodes.
const MARK_SIZE: f32 = 18.0;

/// Marks the header of a node the web UI computes in the browser.
fn browser_mark(ui: &mut Ui, header: Rect, node: &Node) {
    let center = Pos2::new(header.left() + 8.0 + MARK_SIZE / 2.0, header.center().y);
    let rect = Rect::from_center_size(center, egui::Vec2::splat(MARK_SIZE));
    let letters = ui.visuals().strong_text_color();
    if let Some(texture) = pyodide_icon::texture(ui.ctx(), letters) {
        let uv = Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0));
        ui.painter().image(texture.id(), rect, uv, Color32::WHITE);
    }
    // Only hovering, so that the box is still clicked and dragged here.
    let id = Id::unique(("pyodide-mark", node.id.0));
    let response = ui.interact(rect, id, Sense::hover());
    let label = format!("{} is a browser node", node.name);
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Image, true, &label));
    response.on_hover_text("Browser node: the web UI computes it in the browser");
}

pub fn draw(ui: &mut Ui, graph: &Graph, layout: &Layout, highlight: &Highlight) -> Interaction {
    let visuals = ui.visuals().clone();
    let accent = Stroke::new(2.5, visuals.selection.stroke.color);
    let edge_stroke = Stroke::new(1.5, visuals.text_color().gamma_multiply(0.7));
    let param_stroke = Stroke::new(1.5, PARAM_COLOR.gamma_multiply(0.8));
    let font = FontId::proportional(13.0);
    let mut done = Interaction::default();

    let bezier = |from: Pos2, to: Pos2, stroke: Stroke| {
        let dx = ((to.x - from.x).abs() * 0.5).max(30.0);
        egui::epaint::CubicBezierShape::from_points_stroke(
            [
                from,
                from + egui::vec2(dx, 0.0),
                to - egui::vec2(dx, 0.0),
                to,
            ],
            false,
            Color32::TRANSPARENT,
            stroke,
        )
    };
    let curve = |ui: &Ui, from: Pos2, to: Pos2, stroke: Stroke| {
        ui.painter().add(bezier(from, to, stroke));
        ui.painter().circle_filled(to, 3.5, stroke.color);
    };
    let dashed_curve = |ui: &Ui, from: Pos2, to: Pos2, stroke: Stroke| {
        let points = bezier(from, to, stroke).flatten(Some(0.5));
        ui.painter()
            .extend(egui::Shape::dashed_line(&points, stroke, 6.0, 4.0));
        ui.painter().circle_filled(to, 3.5, stroke.color);
    };

    // The view is fitted to what is allocated, which painting alone is not.
    for rect in layout.nodes.iter().chain(&layout.parameters) {
        ui.expand_to_include_rect(rect.expand(6.0));
    }

    // Edges first, so the boxes cover their ends.
    for node in &graph.nodes {
        let rect = layout.nodes[node.id.0];
        for (i, input) in node.inputs.iter().enumerate() {
            let row = row_rect(rect, node.doc_summary().is_some(), i);
            let to = Pos2::new(row.left(), row.center().y);
            match input.binding {
                Binding::Node { node } => {
                    let from = layout.nodes[node.0];
                    let port = out_port(from, from.top() + HEADER_HEIGHT / 2.0);
                    curve(ui, port, to, edge_stroke);
                }
                // Dashed: not the result of the node, but all that is stored.
                Binding::Query { node } | Binding::Annotations { node, .. } => {
                    let from = layout.nodes[node.0];
                    let port = out_port(from, from.top() + HEADER_HEIGHT / 2.0);
                    dashed_curve(ui, port, to, edge_stroke);
                }
                Binding::Parameter { parameter } => {
                    let p = layout.parameters[parameter.0];
                    curve(ui, out_port(p, p.center().y), to, param_stroke);
                }
                // Drawn from the node, below.
                Binding::Setter { .. }
                | Binding::Progress
                | Binding::Cancel
                | Binding::Implicit => {}
            }
        }
    }

    // From each overlay node into the header of the node it is drawn on.
    for (from, to) in graph.overlay_edges() {
        let from = layout.nodes[from.0];
        let port = out_port(from, from.top() + HEADER_HEIGHT / 2.0);
        let to = layout.nodes[to.0];
        let target = Pos2::new(to.left(), to.top() + HEADER_HEIGHT / 2.0);
        curve(ui, port, target, edge_stroke);
    }

    // From the node which says what a parameter is like.
    for parameter in &graph.parameters {
        if let Some(source) = parameter.source {
            let from = layout.nodes[source.0];
            let port = out_port(from, from.top() + HEADER_HEIGHT / 2.0);
            let p = layout.parameters[parameter.id.0];
            curve(ui, port, Pos2::new(p.left(), p.center().y), param_stroke);
        }
    }

    // Dotted: from a node to what it sets.
    for node in &graph.nodes {
        let from = layout.nodes[node.id.0];
        let port = out_port(from, from.top() + HEADER_HEIGHT / 2.0);
        for parameter in graph.set_by(node.id) {
            let p = layout.parameters[parameter.0];
            let to = Pos2::new(p.left(), p.center().y);
            let points = bezier(port, to, param_stroke).flatten(Some(0.5));
            ui.painter()
                .extend(egui::Shape::dashed_line(&points, param_stroke, 2.0, 4.0));
            ui.painter().circle_filled(to, 3.5, param_stroke.color);
        }
    }

    for parameter in &graph.parameters {
        let i = parameter.id.0;
        let rect = layout.parameters[i];
        let key = ParamKey::Explicit {
            parameter: parameter.id,
        };
        let (clicked, delta) = box_area(ui, rect, Id::unique(("parameter-box", i)));
        if clicked {
            done.clicked = Some(Selection::Parameter(key));
        }
        if let Some(delta) = delta {
            done.dragged = Some(Dragged::Parameter(i, delta));
        }
        let relation = highlight.params.get(&key).copied();
        ui.painter().rect(
            rect,
            rect.height() / 2.0,
            PARAM_COLOR.gamma_multiply(0.15),
            outline(relation, accent, param_stroke),
            StrokeKind::Inside,
        );
        if let Some(color) = relation.and_then(Relation::color) {
            let inside = rect.shrink(1.5);
            ui.painter()
                .rect_filled(inside, inside.height() / 2.0, tint(color));
        }
        label(
            ui,
            Rect::from_min_size(
                rect.min + egui::vec2(14.0, 4.0),
                egui::vec2(rect.width() - 28.0, 18.0),
            ),
            egui::RichText::new(parameter.display_name()).strong(),
        );
        label(
            ui,
            Rect::from_min_size(
                rect.min + egui::vec2(14.0, 24.0),
                egui::vec2(rect.width() - 28.0, 16.0),
            ),
            egui::RichText::new(&parameter.ty).weak().small(),
        );
        if parameter.source.is_some() || graph.setting(parameter.id).next().is_some() {
            let port = Pos2::new(rect.left(), rect.center().y);
            ui.painter().circle_filled(port, 3.5, param_stroke.color);
        }
    }

    for node in &graph.nodes {
        let rect = layout.nodes[node.id.0];
        let (clicked, delta) = box_area(ui, rect, Id::unique(("node-box", node.id.0)));
        if clicked {
            done.clicked = Some(Selection::Node(node.id));
        }
        if let Some(delta) = delta {
            done.dragged = Some(Dragged::Node(node.id.0, delta));
        }
        let relation = highlight.nodes.get(&node.id).copied();
        let doc = node.doc_summary();
        let painter = ui.painter();
        painter.rect(
            rect,
            6.0,
            visuals.extreme_bg_color,
            outline(
                relation,
                accent,
                Stroke::new(1.0, visuals.widgets.noninteractive.bg_stroke.color),
            ),
            StrokeKind::Inside,
        );
        let header = Rect::from_min_size(rect.min, egui::vec2(rect.width(), HEADER_HEIGHT));
        painter.rect_filled(header.shrink(2.5), 4.0, visuals.widgets.inactive.bg_fill);
        if let Some(color) = relation.and_then(Relation::color) {
            painter.rect_filled(rect.shrink(1.5), 4.5, tint(color));
        }
        painter.circle_filled(out_port(rect, header.center().y), 3.5, edge_stroke.color);

        let inner = |r: Rect| r.shrink2(egui::vec2(10.0, 0.0));
        // The mark of a browser node, at the left of the header.
        let mark = if node.browser {
            browser_mark(ui, header, node);
            MARK_SIZE + 4.0
        } else {
            0.0
        };
        let width = ui
            .painter()
            .layout_no_wrap(node.name.clone(), font.clone(), visuals.text_color())
            .size()
            .x;
        // Return type, right aligned in the header. Cut off where it would
        // squeeze out the name, though it always gets some room.
        let mut job = LayoutJob::simple_singleline(
            format!("-> {}", node.returns),
            font.clone(),
            visuals.weak_text_color(),
        );
        let room = (header.width() - 32.0 - mark - width).max(header.width() * 0.35);
        job.wrap = TextWrapping::truncate_at_width(room);
        let galley = ui.painter().layout_job(job);
        let returns = Align2::RIGHT_CENTER.anchor_size(
            Pos2::new(header.right() - 10.0, header.center().y),
            galley.size(),
        );
        ui.painter()
            .galley(returns.min, galley, visuals.weak_text_color());
        // The name is centered if it then stays clear of the return type, and
        // otherwise gets all the room left of it.
        let mut name = inner(header);
        name.min.x += mark;
        name.max.x = returns.left() - 6.0;
        let margin = header.right() - name.right();
        if margin >= 10.0 + mark && header.width() - 2.0 * margin >= width + 8.0 {
            name.min.x = header.left() + margin;
        }
        label(ui, name, egui::RichText::new(&node.name).strong());
        if let Some(doc) = &doc {
            let r = Rect::from_min_size(
                Pos2::new(rect.left(), header.bottom()),
                egui::vec2(rect.width(), DOC_HEIGHT),
            );
            label(ui, inner(r), egui::RichText::new(doc).weak().small());
        }
        for (i, input) in node.inputs.iter().enumerate() {
            let row = row_rect(rect, doc.is_some(), i);
            let (text, color) = match input.binding {
                Binding::Implicit => {
                    let key = ParamKey::Implicit {
                        node: node.id,
                        input: i,
                    };
                    // On top of the box, which still gets the drags.
                    let id = Id::unique(("implicit-parameter", node.id.0, i));
                    if ui.interact(row, id, Sense::click()).clicked() {
                        done.clicked = Some(Selection::Parameter(key));
                    }
                    if let Some(relation) = highlight.params.get(&key) {
                        ui.painter().rect_filled(
                            row.shrink2(egui::vec2(4.0, 1.0)),
                            3.0,
                            relation.color().map_or(visuals.selection.bg_fill, tint),
                        );
                    }
                    (
                        format!("{}: {}  · parameter", input.name, input.ty),
                        PARAM_COLOR,
                    )
                }
                Binding::Setter { .. } => (
                    format!("{}  · setter", input.name),
                    visuals.text_color(),
                ),
                Binding::Progress => (
                    format!("{}  · progress", input.name),
                    visuals.text_color(),
                ),
                Binding::Cancel => (
                    format!("{}  · cancel", input.name),
                    visuals.text_color(),
                ),
                Binding::Query { .. } => (
                    format!("{}: {}  · query", input.name, input.ty),
                    visuals.text_color(),
                ),
                Binding::Annotations { .. } => (
                    format!("{}: {}  · annotations", input.name, input.ty),
                    visuals.text_color(),
                ),
                _ => (
                    format!("{}: {}", input.name, input.ty),
                    visuals.text_color(),
                ),
            };
            label(
                ui,
                inner(row),
                egui::RichText::new(text)
                    .color(color)
                    .monospace()
                    .size(12.0),
            );
            ui.painter().circle_filled(
                Pos2::new(row.left(), row.center().y),
                3.5,
                edge_stroke.color,
            );
        }
    }
    done
}

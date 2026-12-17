//! The graph view: boxes for nodes and explicit parameters, which can be dragged.

use crate::highlight::tint;
use crate::icons;
use crate::layout::{DOC_HEIGHT, HEADER_HEIGHT, Layout, ROW_HEIGHT};
use crate::pyodide_icon;
use crate::{Highlight, Relation, Selection};
use egui::text::{LayoutJob, TextWrapping};
use egui::{Align2, Color32, FontId, Id, Pos2, Rect, Sense, Stroke, StrokeKind, Ui, Vec2};
use plexure_core::{Binding, Edge, EdgeKind, Graph, Metadata, Node, NodeId, ParamKey, Vertex};
use plexure_core::{Origin, Query};

pub(crate) const PARAM_COLOR: Color32 = Color32::from_rgb(0xd9, 0x9a, 0x2b);
/// The color of what is in the database: the tables of metadata, and the row of
/// stored results of a node.
pub(crate) const DATABASE_COLOR: Color32 = Color32::from_rgb(0x2b, 0x9a, 0xb8);

/// A box that was dragged, and how far.
#[derive(Clone, Copy, Debug)]
pub struct Dragged {
    pub what: Selection,
    pub delta: Vec2,
}

/// What the user did with the graph.
#[derive(Clone, Copy, Debug, Default)]
pub struct Interaction {
    pub dragged: Option<Dragged>,
    pub clicked: Option<Selection>,
    /// The keys held when a box was clicked or dragged.
    pub modifiers: egui::Modifiers,
    /// The context menu of a box was opened.
    pub menu_opened: Option<Selection>,
    /// "Disable" or "Enable" was chosen in the context menu of a node.
    pub switched: Option<NodeId>,
    /// "Reset layout of selected" was chosen in the context menu of a box.
    pub reset_selected: bool,
    /// An edge was clicked: it is kept shown.
    pub clicked_edge: Option<Edge>,
    /// Something else was clicked, which ends that.
    pub clicked_elsewhere: bool,
    /// The eye of a node was clicked: its preview opens or closes.
    pub preview_toggled: Option<plexure_core::NodeId>,
    /// The row of the stored results of a node was clicked: they open as a table.
    pub stored_clicked: Option<plexure_core::NodeId>,
}

/// How near the pointer has to be to an edge, in pixels of the screen.
const EDGE_REACH: f32 = 5.0;

/// What an edge is, for the user: its title and the lines under it (the ends,
/// what the kind does, and which branch it is).
pub(crate) fn edge_text(graph: &Graph, edge: &Edge) -> (String, Vec<String>) {
    let (name, what) = edge.kind.describe();
    let vertex = |vertex: Vertex, input: Option<usize>| {
        let (label, owner) = match vertex {
            Vertex::Node(node) => (
                graph.node(node).map_or("?", |n| n.name.as_str()).to_owned(),
                Some(node),
            ),
            Vertex::Parameter(parameter) => (
                graph.parameter_label(ParamKey::Explicit { parameter }),
                None,
            ),
            Vertex::Table(table) => (
                graph
                    .table(table)
                    .map_or("?", |t| t.name.as_str())
                    .to_owned(),
                None,
            ),
        };
        let input = owner
            .zip(input)
            .and_then(|(node, i)| graph.node(node)?.inputs.get(i));
        match input {
            Some(input) => format!("{label} (input {})", input.name),
            None => label,
        }
    };
    let vertex = |v: Vertex, input: Option<usize>| {
        let text = vertex(v, input);
        match (edge.kind, v) {
            (EdgeKind::Query(_), Vertex::Node(_)) if v == edge.from => {
                format!("{text} (stored results)")
            }
            (EdgeKind::Table | EdgeKind::Edits, Vertex::Table(_)) => format!("{text} (table)"),
            _ => text,
        }
    };
    // The input is that of the node it comes from for a setter, else of the one
    // it goes to.
    let (from_input, to_input) = if edge.kind == EdgeKind::Setter {
        (edge.input, None)
    } else {
        (None, edge.input)
    };
    let mut lines = vec![
        format!(
            "{} -> {}",
            vertex(edge.from, from_input),
            vertex(edge.to, to_input)
        ),
        what.to_owned(),
    ];
    if edge.kind == EdgeKind::Branch
        && let Some(label) = edge.to.node().zip(edge.input).and_then(|(node, i)| {
            match &graph.node(node)?.inputs.get(i)?.binding {
                Binding::Conditional(conditional) => conditional
                    .branches
                    .iter()
                    .find(|branch| match (branch.source, edge.from) {
                        (plexure_core::graph::BranchSource::Node { node }, Vertex::Node(from)) => {
                            node == from
                        }
                        (
                            plexure_core::graph::BranchSource::Parameter { parameter },
                            Vertex::Parameter(from),
                        ) => parameter == from,
                        _ => false,
                    })
                    .map(|branch| branch.label.clone()),
                _ => None,
            }
        })
    {
        lines.push(format!("Branch for the value {label}."));
    }
    (format!("{name} edge"), lines)
}

/// The text of an edge, as a tooltip or in a frame.
fn show_edge_text(ui: &mut Ui, graph: &Graph, edge: &Edge) {
    let (title, lines) = edge_text(graph, edge);
    ui.label(egui::RichText::new(title).strong());
    for line in lines {
        ui.label(line);
    }
}

/// The curve of an edge from `from` to `to` through the points `via`: a Catmull-Rom
/// spline which leaves and arrives horizontally, as a polyline.
fn spline(from: Pos2, via: &[Pos2], to: Pos2) -> Vec<Pos2> {
    let mut points = vec![from];
    points.extend(via);
    points.push(to);
    let last = points.len() - 1;
    // How the curve is going at every point.
    let reach = |a: Pos2, b: Pos2| ((b.x - a.x).abs() * 0.5).max(30.0) * 3.0;
    let tangent = |i: usize| match i {
        0 => egui::vec2(reach(points[0], points[1]), 0.0),
        i if i == last => egui::vec2(reach(points[last - 1], points[last]), 0.0),
        i => (points[i + 1] - points[i - 1]) * 0.5,
    };
    let mut out = vec![from];
    for i in 0..last {
        let curve = egui::epaint::CubicBezierShape::from_points_stroke(
            [
                points[i],
                points[i] + tangent(i) / 3.0,
                points[i + 1] - tangent(i + 1) / 3.0,
                points[i + 1],
            ],
            false,
            Color32::TRANSPARENT,
            Stroke::NONE,
        );
        out.extend(curve.flatten(Some(0.5)).into_iter().skip(1));
    }
    out
}

/// The distance of `point` to the polyline.
fn distance_to(points: &[Pos2], point: Pos2) -> f32 {
    points
        .windows(2)
        .map(|segment| {
            let (a, b) = (segment[0], segment[1]);
            let ab = b - a;
            let length = ab.length_sq();
            let t = if length > 0.0 {
                ((point - a).dot(ab) / length).clamp(0.0, 1.0)
            } else {
                0.0
            };
            (a + ab * t).distance(point)
        })
        .fold(f32::INFINITY, f32::min)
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

/// The row of the stored results of `node`, if it has one: the one after its
/// inputs.
fn results_row(rect: Rect, node: &Node) -> Option<Rect> {
    let doc = node.doc_summary().is_some();
    node.storage
        .persist
        .then(|| row_rect(rect, doc, node.inputs.len()))
}

/// Text in a box. Not selectable, so that dragging it drags the box.
fn label(ui: &mut Ui, rect: Rect, text: egui::RichText) {
    ui.put(rect, egui::Label::new(text).truncate().selectable(false));
}

/// A box which can be clicked and dragged, and has a context menu. Locked, it
/// cannot be dragged: a drag on it reaches the scene, which pans.
fn box_area(
    ui: &mut Ui,
    rect: Rect,
    id: Id,
    locked: bool,
    what: Selection,
    done: &mut Interaction,
    switch: Option<&crate::disabled::Switch>,
) {
    let sense = if locked {
        Sense::click()
    } else {
        Sense::click_and_drag()
    };
    let cursor = if locked {
        egui::CursorIcon::Default
    } else {
        egui::CursorIcon::Grab
    };
    let response = ui.interact(rect, id, sense).on_hover_cursor(cursor);
    if response.clicked() {
        done.clicked = Some(what);
    }
    if response.dragged() {
        done.dragged = Some(Dragged {
            what,
            delta: response.drag_delta(),
        });
    }
    if response.secondary_clicked() {
        done.menu_opened = Some(what);
    }
    response.context_menu(|ui| {
        if let (Selection::Node(node), Some(switch)) = (what, switch) {
            let text = format!("{} {}", icons::DISABLE, switch.text());
            let button = ui.add_enabled(switch.enabled, egui::Button::new(text));
            let button = button.on_hover_text(switch.hint());
            if button.on_disabled_hover_text(switch.hint()).clicked() {
                done.switched = Some(node);
                ui.close();
            }
        }
        if ui.button("Reset layout of selected").clicked() {
            done.reset_selected = true;
            ui.close();
        }
    });
}

/// How much of what is not in use shows: the nodes only used by branches which
/// are not chosen, and the parameters only they have.
const UNUSED_OPACITY: f32 = 0.4;

/// Side of the mark of browser nodes.
const MARK_SIZE: f32 = 18.0;

/// Marks the header of a node the web UI computes in the browser.
fn browser_mark(ui: &mut Ui, header: Rect, x: f32, node: &Node) {
    let center = Pos2::new(x + MARK_SIZE / 2.0, header.center().y);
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

/// What the header of a node says of what it keeps and whether its result is
/// there, for the values the outputs show.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct NodeMarks {
    /// `cache=True` (and no debug display).
    pub cache: bool,
    /// `persist=True` (and no debug display): `Err` with the reason when
    /// persistence is off.
    pub persist: Option<Result<(), String>>,
    pub confirm: bool,
    /// Where the result the node has now came from, if it has one.
    pub result: Option<Origin>,
    /// Idle, but its result is in the cache already.
    pub cached_idle: bool,
    /// Its preview is open.
    pub previewing: bool,
    /// The database has stored results of it which can be shown as a table.
    pub stored: bool,
    /// Why its box is faded: it is disabled, or lacks a value.
    pub faded: Option<String>,
    /// It is disabled, by itself or from upstream.
    pub disabled: bool,
    /// What its menu offers; `None` in tests which need no menu.
    pub switch: Option<crate::disabled::Switch>,
}

/// Side of a mark drawn as text.
const TEXT_MARK_WIDTH: f32 = 16.0;

/// A mark of what a node keeps or asks, strong if the result it has now came
/// from there; a line through it if it is off.
#[allow(clippy::too_many_arguments)]
fn text_mark(
    ui: &mut Ui,
    header: Rect,
    x: f32,
    node: &Node,
    glyph: &str,
    strong: bool,
    off: bool,
    hover: &str,
) {
    let rect = Rect::from_min_size(
        Pos2::new(x, header.top() + 3.0),
        Vec2::new(TEXT_MARK_WIDTH, header.height() - 6.0),
    );
    let visuals = ui.visuals();
    let color = if strong {
        visuals.selection.stroke.color
    } else {
        visuals.weak_text_color()
    };
    ui.painter().text(
        rect.center(),
        Align2::CENTER_CENTER,
        glyph,
        FontId::proportional(12.0),
        color,
    );
    if off {
        ui.painter().line_segment(
            [rect.left_bottom(), rect.right_top()],
            Stroke::new(1.5, color),
        );
    }
    let id = Id::unique(("node-mark", node.id.0, glyph));
    let response = ui.interact(rect, id, Sense::hover());
    let label = format!("{}: {hover}", node.name);
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Image, true, &label));
    response.on_hover_text(hover);
}

/// The marks of a node after its dot, from `x`; the width they took.
fn declared_marks(ui: &mut Ui, header: Rect, x: f32, node: &Node, marks: &NodeMarks) -> f32 {
    let from = x;
    let mut x = x;
    if marks.disabled
        && let Some(why) = &marks.faded
    {
        text_mark(ui, header, x, node, icons::DISABLE, false, false, why);
        x += TEXT_MARK_WIDTH;
    }
    let came = |origin: Origin, name: &str| match marks.result {
        Some(o) if o == origin => format!(" · the current result came from the {name}"),
        Some(_) => format!(" · the current result did not come from the {name}"),
        None if marks.cached_idle && origin == Origin::Cache => {
            " · a result is kept, showing it costs nothing".to_owned()
        }
        None => String::new(),
    };
    if let Some(worker) = &node.worker {
        let hover = format!("Computed in the worker `{worker}`, a process of its own");
        text_mark(ui, header, x, node, icons::WORKER, false, false, &hover);
        x += TEXT_MARK_WIDTH;
    }
    if marks.cache {
        let strong = marks.result == Some(Origin::Cache) || marks.cached_idle;
        let hover = format!(
            "cache=True: results are kept in memory{}",
            came(Origin::Cache, "cache")
        );
        text_mark(ui, header, x, node, icons::CACHE, strong, false, &hover);
        x += TEXT_MARK_WIDTH;
    }
    if let Some(persist) = &marks.persist {
        let strong = marks.result == Some(Origin::Database);
        let hover = match persist {
            Ok(()) => format!(
                "persist=True: results are kept in the database{}",
                came(Origin::Database, "database")
            ),
            Err(why) => format!("persist=True, but persistence is off: {why}"),
        };
        text_mark(
            ui,
            header,
            x,
            node,
            icons::DATABASE,
            strong,
            persist.is_err(),
            &hover,
        );
        x += TEXT_MARK_WIDTH;
    }
    if marks.confirm {
        let hover = "confirm=True: every call of the function has to be confirmed";
        text_mark(ui, header, x, node, icons::CONFIRM, false, false, hover);
        x += TEXT_MARK_WIDTH;
    }
    x - from
}

/// Width of the eye of a node which has a result.
const EYE_WIDTH: f32 = 14.0;

/// The eye of a node which has a result, at the left of its header: it opens the
/// preview of the result. Whether it is clicked.
fn result_eye(ui: &mut Ui, header: Rect, x: f32, node: &Node, marks: &NodeMarks) -> bool {
    let Some(origin) = marks.result else {
        return false;
    };
    let rect = Rect::from_min_size(
        Pos2::new(x, header.top() + 3.0),
        Vec2::new(EYE_WIDTH, header.height() - 6.0),
    );
    let visuals = ui.visuals();
    let color = if marks.previewing {
        visuals.selection.stroke.color
    } else {
        visuals.text_color()
    };
    ui.painter().text(
        rect.center(),
        Align2::CENTER_CENTER,
        crate::icons::RESULT,
        FontId::proportional(12.0),
        color,
    );
    let from = match origin {
        Origin::Computed => "was made by running the node",
        Origin::Cache => "came from the cache",
        Origin::Database => "came from the database",
    };
    let hover = format!("A result for the current values is there; it {from}");
    let id = ui.scope_id().with(("result-eye", node.id.0));
    let response = ui.interact(rect, id, Sense::click());
    let label = format!("{}: {hover}", node.name);
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &label));
    let action = if marks.previewing {
        "Click to hide the preview"
    } else {
        "Click to show a preview of the result"
    };
    let clicked = response.clicked();
    response.on_hover_text(format!("{hover}\n{action}"));
    clicked
}

/// The row of the stored results of a node, which opens them as a table when
/// there are some to show.
fn stored_row(ui: &mut Ui, row: Rect, node: &Node, marks: &NodeMarks, done: &mut Interaction) {
    let version = node.storage.version.as_deref().unwrap_or("?");
    let table = format!("{}@{version}", node.name);
    let off = marks.persist.as_ref().and_then(|p| p.as_ref().err());
    let color = if off.is_some() {
        ui.visuals().weak_text_color()
    } else {
        DATABASE_COLOR
    };
    let text = format!("{} results · {table}", icons::DATABASE);
    label(
        ui,
        row.shrink2(egui::vec2(10.0, 0.0)),
        egui::RichText::new(text)
            .color(color)
            .monospace()
            .size(12.0),
    );
    let hover = match off {
        Some(why) => format!("Stored results of {}: persistence is off: {why}", node.name),
        None if marks.stored => format!(
            "Stored results of {}, in the table {table} of the database. \
             Click to show them as a table.",
            node.name
        ),
        None => format!(
            "Stored results of {}, in the table {table} of the database. \
             There are none to show yet.",
            node.name
        ),
    };
    let sense = if marks.stored {
        Sense::click()
    } else {
        Sense::hover()
    };
    let id = ui.scope_id().with(("stored-results", node.id.0));
    let response = ui.interact(row, id, sense);
    let name = format!("stored results of {}", node.name);
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, marks.stored, &name));
    if response.clicked() {
        done.stored_clicked = Some(node.id);
    }
    response.on_hover_text(hover);
}

/// The box of a table of metadata: its name, then its keys, its shape and its
/// other fields.
fn draw_table(
    ui: &mut Ui,
    graph: &Graph,
    layout: &Layout,
    table: &Metadata,
    highlight: &Highlight,
    locked: bool,
    done: &mut Interaction,
) {
    let visuals = ui.visuals().clone();
    let accent = Stroke::new(2.5, visuals.selection.stroke.color);
    let stroke = Stroke::new(1.5, DATABASE_COLOR.gamma_multiply(0.8));
    let rect = layout.tables[table.id.0];
    let id = Id::unique(("table-box", table.id.0));
    box_area(ui, rect, id, locked, Selection::Table(table.id), done, None);
    let relation = highlight.tables.get(&table.id).copied();
    let painter = ui.painter();
    painter.rect(
        rect,
        6.0,
        visuals.extreme_bg_color,
        outline(relation, accent, stroke),
        StrokeKind::Inside,
    );
    let header = Rect::from_min_size(rect.min, egui::vec2(rect.width(), HEADER_HEIGHT));
    painter.rect_filled(header.shrink(2.5), 4.0, DATABASE_COLOR.gamma_multiply(0.25));
    if let Some(color) = relation.and_then(Relation::color) {
        painter.rect_filled(rect.shrink(1.5), 4.5, tint(color));
    }
    for x in [rect.left(), rect.right()] {
        painter.circle_filled(Pos2::new(x, header.center().y), 3.5, stroke.color);
    }
    let kind = if table.many {
        "metadata, many"
    } else {
        "metadata"
    };
    painter.text(
        Pos2::new(header.right() - 10.0, header.center().y),
        Align2::RIGHT_CENTER,
        kind,
        FontId::proportional(11.0),
        visuals.weak_text_color(),
    );
    let inner = |r: Rect| r.shrink2(egui::vec2(10.0, 0.0));
    let mut name = inner(header);
    name.max.x = header.right() - 100.0;
    label(
        ui,
        name,
        egui::RichText::new(format!("{} {}", icons::DATABASE, table.name)).strong(),
    );
    let keys = table.keys.iter().map(|&parameter| {
        let label = graph.parameter_label(ParamKey::Explicit { parameter });
        format!("key {label}")
    });
    let region = table
        .region
        .iter()
        .map(|r| format!("{}: {:?}  · shape", r.field, r.shape));
    let fields = table.fields.iter().map(|f| format!("{}: {}", f.name, f.ty));
    let rows: Vec<String> = keys.chain(region).chain(fields).collect();
    for (i, text) in rows.into_iter().enumerate() {
        let row = row_rect(rect, false, i);
        label(
            ui,
            inner(row),
            egui::RichText::new(text).monospace().size(12.0),
        );
    }
}

pub(crate) fn draw(
    ui: &mut Ui,
    graph: &Graph,
    layout: &Layout,
    highlight: &Highlight,
    pinned: Option<Edge>,
    marks: &[NodeMarks],
    locked: bool,
) -> Interaction {
    let visuals = ui.visuals().clone();
    let accent = Stroke::new(2.5, visuals.selection.stroke.color);
    let edge_stroke = Stroke::new(1.5, visuals.text_color().gamma_multiply(0.7));
    let param_stroke = Stroke::new(1.5, PARAM_COLOR.gamma_multiply(0.8));
    let font = FontId::proportional(13.0);
    let mut done = Interaction::default();

    let curve = |ui: &Ui, points: &[Pos2], stroke: Stroke| {
        ui.painter().add(egui::Shape::line(points.to_vec(), stroke));
        ui.painter()
            .circle_filled(points[points.len() - 1], 3.5, stroke.color);
    };
    let dashed_curve = |ui: &Ui, points: &[Pos2], stroke: Stroke| {
        ui.painter()
            .extend(egui::Shape::dashed_line(points, stroke, 6.0, 4.0));
        ui.painter()
            .circle_filled(points[points.len() - 1], 3.5, stroke.color);
    };

    // The view is fitted to what is allocated, which painting alone is not.
    for rect in layout
        .nodes
        .iter()
        .chain(&layout.parameters)
        .chain(&layout.tables)
    {
        ui.expand_to_include_rect(rect.expand(6.0));
    }

    // Edges first, so the boxes cover their ends.
    let mut paths: Vec<(Edge, Vec<Pos2>)> = Vec::new();
    for (i, edge) in graph.edges().enumerate() {
        let (from, to) = layout.ends(graph, &edge);
        let via = layout.edges.get(i).map_or(&[][..], Vec::as_slice);
        let points = spline(from, via, to);
        match edge.kind {
            EdgeKind::Data | EdgeKind::Override | EdgeKind::DisplayData | EdgeKind::Decision => {
                curve(ui, &points, edge_stroke)
            }
            // Dashed: not the result of the node, but all that is stored.
            // A table of metadata is not a result of the node either.
            EdgeKind::Query(_) | EdgeKind::Table | EdgeKind::Edits => {
                dashed_curve(ui, &points, edge_stroke)
            }
            EdgeKind::Argument | EdgeKind::Definition | EdgeKind::Condition => {
                curve(ui, &points, param_stroke)
            }
            // Faint and dashed: what could feed an input, but another does.
            EdgeKind::Branch => {
                let stroke = Stroke::new(1.0, edge_stroke.color.gamma_multiply(0.5));
                dashed_curve(ui, &points, stroke);
            }
            // Dotted: from a node to what it sets.
            EdgeKind::Setter | EdgeKind::Feedback | EdgeKind::Select => {
                ui.painter()
                    .extend(egui::Shape::dashed_line(&points, param_stroke, 2.0, 4.0));
                ui.painter().circle_filled(to, 3.5, param_stroke.color);
            }
        }
        paths.push((edge, points));
    }

    for parameter in graph.parameters() {
        let i = parameter.id.0;
        let rect = layout.parameters[i];
        let key = ParamKey::Explicit {
            parameter: parameter.id,
        };
        // Nothing in use is affected by what is not in use.
        let disabled = |n: &NodeId| marks.get(n.0).is_some_and(|m| m.disabled);
        let takers = graph.downstream_set(key);
        let off_alone = !takers.is_empty() && takers.iter().all(disabled);
        ui.set_opacity(if graph.parameter_in_use(key) && !off_alone {
            1.0
        } else {
            UNUSED_OPACITY
        });
        let id = Id::unique(("parameter-box", i));
        box_area(ui, rect, id, locked, Selection::Parameter(key), &mut done, None);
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

    ui.set_opacity(1.0);
    for table in graph.metadata() {
        draw_table(ui, graph, layout, table, highlight, locked, &mut done);
    }
    for node in graph.nodes() {
        let rect = layout.nodes[node.id.0];
        let faded = marks.get(node.id.0).and_then(|m| m.faded.as_ref());
        ui.set_opacity(if graph.inactive(node.id) || faded.is_some() {
            UNUSED_OPACITY
        } else {
            1.0
        });
        let id = Id::unique(("node-box", node.id.0));
        let switch = marks.get(node.id.0).and_then(|m| m.switch.as_ref());
        box_area(
            ui,
            rect,
            id,
            locked,
            Selection::Node(node.id),
            &mut done,
            switch,
        );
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
        let marks = marks.get(node.id.0).cloned().unwrap_or_default();
        let mut x = header.left() + 8.0;
        if marks.result.is_some() {
            if result_eye(ui, header, x, node, &marks) {
                done.preview_toggled = Some(node.id);
            }
            x += EYE_WIDTH;
        }
        if node.browser {
            browser_mark(ui, header, x, node);
            x += MARK_SIZE + 4.0;
        }
        x += declared_marks(ui, header, x, node, &marks);
        let mark = (x - header.left() - 8.0).max(0.0);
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
                Binding::Conditional(ref conditional) => {
                    let key = conditional.condition_key(node.id, i);
                    if conditional.selects_itself()
                        && let Some(key) = key
                    {
                        // Chooses by itself, like an implicit parameter.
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
                    }
                    let text = match (key, conditional.by_node) {
                        _ if conditional.selects_itself() => {
                            format!("{}: {}  · choice", input.name, input.ty)
                        }
                        (Some(key), _) => {
                            let by = graph.parameter_label(key);
                            format!("{}: {}  · by {by}", input.name, input.ty)
                        }
                        (None, Some(decider)) => {
                            let by = graph.node(decider).map_or("?", |n| n.name.as_str());
                            format!("{}: {}  · by result of {by}", input.name, input.ty)
                        }
                        (None, None) => format!("{}: {}", input.name, input.ty),
                    };
                    (text, visuals.text_color())
                }
                Binding::Unconnected => (
                    format!("{}  · not connected", input.name),
                    visuals.weak_text_color(),
                ),
                Binding::Setter { .. } => {
                    (format!("{}  · setter", input.name), visuals.text_color())
                }
                Binding::Progress => (format!("{}  · progress", input.name), visuals.text_color()),
                Binding::Cancel => (format!("{}  · cancel", input.name), visuals.text_color()),
                Binding::Run => (format!("{}  · run", input.name), visuals.text_color()),
                Binding::Parameters => (
                    format!("{}  · parameters", input.name),
                    visuals.text_color(),
                ),
                Binding::Query {
                    what: Query::History,
                    ..
                } => (
                    format!("{}: {}  · history", input.name, input.ty),
                    visuals.text_color(),
                ),
                Binding::Table { table, .. } => {
                    let name = graph.table(table).map_or("?", |t| t.name.as_str());
                    (
                        format!("{}: {}  · {name}", input.name, input.ty),
                        visuals.text_color(),
                    )
                }
                _ => (
                    format!("{}: {}", input.name, input.ty),
                    visuals.text_color(),
                ),
            };
            let text = match plexure_core::command::overrides(graph, input) {
                Some(overrides) => format!("{text}  · {overrides}"),
                None => text,
            };
            let text = match &input.transform {
                Some(transform) => format!("{text}  · via {}", transform.text),
                None => text,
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
        if let Some(row) = results_row(rect, node) {
            stored_row(ui, row, node, &marks, &mut done);
            ui.painter()
                .circle_filled(out_port(rect, row.center().y), 3.5, edge_stroke.color);
        }
    }
    ui.set_opacity(1.0);
    inspect_edges(ui, graph, layout, &paths, pinned, accent, &mut done);
    done.modifiers = ui.input(|input| input.modifiers);
    done
}

/// Draws the edge under the pointer, and the pinned one, again on top, with the
/// text of the hovered one. Boxes win over edges.
fn inspect_edges(
    ui: &mut Ui,
    graph: &Graph,
    layout: &Layout,
    paths: &[(Edge, Vec<Pos2>)],
    pinned: Option<Edge>,
    accent: Stroke,
    done: &mut Interaction,
) {
    let to_local = ui.ctx().layer_transform_from_global(ui.layer_id());
    let scale = ui
        .ctx()
        .layer_transform_to_global(ui.layer_id())
        .map_or(1.0, |t| t.scaling);
    let pointer = ui
        .input(|input| input.pointer.hover_pos())
        .map(|pos| to_local.map_or(pos, |t| t * pos))
        .filter(|pos| ui.clip_rect().contains(*pos));
    let over_box = |pos: Pos2| {
        layout
            .nodes
            .iter()
            .chain(&layout.parameters)
            .chain(&layout.tables)
            .any(|rect| rect.contains(pos))
    };
    let hovered = pointer.filter(|pos| !over_box(*pos)).and_then(|pos| {
        paths
            .iter()
            .map(|(edge, points)| (edge, distance_to(points, pos)))
            .filter(|(_, distance)| *distance * scale <= EDGE_REACH)
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(edge, _)| *edge)
    });
    if pointer.is_some() && ui.input(|input| input.pointer.primary_clicked()) {
        match hovered {
            Some(edge) => done.clicked_edge = Some(edge),
            None => done.clicked_elsewhere = true,
        }
    }
    let end = |vertex: Vertex| match vertex {
        Vertex::Node(node) => layout.nodes[node.0],
        Vertex::Parameter(parameter) => layout.parameters[parameter.0],
        Vertex::Table(table) => layout.tables[table.0],
    };
    for edge in hovered.into_iter().chain(pinned) {
        if let Some((_, points)) = paths.iter().find(|(other, _)| *other == edge) {
            ui.painter().add(egui::Shape::line(
                points.clone(),
                Stroke::new(3.5, accent.color),
            ));
        }
        for vertex in [edge.from, edge.to] {
            ui.painter()
                .rect_stroke(end(vertex), 6.0, accent, StrokeKind::Outside);
        }
    }
    if let Some(edge) = hovered {
        egui::Tooltip::always_open(
            ui.ctx().clone(),
            ui.layer_id(),
            Id::unique("edge-tooltip"),
            egui::PopupAnchor::Pointer,
        )
        .gap(12.0)
        .show(|ui| show_edge_text(ui, graph, &edge));
    }
}

/// What is said of the pinned edge, in a frame at the bottom left of the view.
pub(crate) fn show_pinned(ui: &Ui, graph: &Graph, edge: &Edge) {
    egui::Area::new(Id::unique("pinned-edge"))
        .order(egui::Order::Foreground)
        .anchor(Align2::LEFT_BOTTOM, egui::vec2(8.0, -8.0))
        .constrain_to(ui.max_rect())
        .show(ui.ctx(), |ui| {
            egui::Frame::popup(ui.style()).show(ui, |ui| {
                ui.set_max_width(360.0);
                show_edge_text(ui, graph, edge);
            });
        });
}

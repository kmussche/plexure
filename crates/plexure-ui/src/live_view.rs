//! The live view (parameter and output tables) and the running computations.

use crate::spinner::spinner;
use crate::dock::Tab;
use crate::highlight::tint;
use crate::icons;
use crate::value_view::Target;
use crate::{Highlight, PlexureApp, Relation, Request, Selection};
use egui::{Id, Key, PopupCloseBehavior, Rect, Response, RichText, Sense, Stroke, Ui};
use plexure_core::database::unversioned;
use plexure_core::{Choices, Kind, NodeId, NodeState, Origin, ParamKey, ParamState, ValueType};

/// Text typed into a parameter field that has focus.
#[derive(Clone, Debug)]
pub(crate) struct Draft {
    text: String,
    edited: bool,
}

/// What the output table says about a node.
pub(crate) fn output_text(app: &PlexureApp, id: NodeId) -> String {
    let graph = &app.snapshot.graph;
    let Some(node) = graph.node(id) else {
        return String::new();
    };
    let supported = node.has_supported_output();
    let unsupported = || format!("unsupported data type: {}", node.returns);
    match app.snapshot.nodes.get(id.0) {
        Some(NodeState::Pending | NodeState::Running { .. }) => "computing…".into(),
        // The web UI says what it computed instead.
        Some(NodeState::Browser) => "computed in the browser".into(),
        Some(NodeState::Failed { failure }) => failure.message.clone(),
        Some(NodeState::UpstreamFailed { node }) => format!(
            "upstream failed: {}",
            graph.node(*node).map_or("?", |n| &n.name)
        ),
        _ if !supported => unsupported(),
        Some(NodeState::Done { output, .. }) if output.text.is_empty() => "(empty string)".into(),
        Some(NodeState::Done { output, .. }) => output.text.clone(),
        _ => "waiting for input".into(),
    }
}

pub(crate) fn show(app: &mut PlexureApp, ui: &mut Ui) {
    // Below the tables, which scroll above it.
    crate::highlight_bar(app, ui, "outputs");
    // With what the bar just changed.
    let highlight = app.current_highlight();
    egui::ScrollArea::both().auto_shrink(false).show(ui, |ui| {
        ui.strong("Inputs");
        inputs(app, ui, &highlight);
        ui.separator();
        ui.strong("Outputs");
        outputs(app, ui, &highlight);
    });
}

/// A clickable name which toggles the selection of what it names.
fn name(
    app: &mut PlexureApp,
    ui: &mut Ui,
    text: &str,
    relation: Option<Relation>,
    weak: bool,
    what: Selection,
) {
    let mut text = RichText::new(text);
    if weak {
        text = text.weak();
    }
    let mut button = egui::Button::selectable(relation == Some(Relation::Selected), text);
    if let Some(color) = relation.and_then(Relation::color) {
        button = button.fill(tint(color));
    }
    if ui.add(button).clicked() {
        app.toggle_selection(what);
        // The graph and the rows above were drawn with the old selection.
        ui.ctx().request_repaint();
    }
}

fn inputs(app: &mut PlexureApp, ui: &mut Ui, highlight: &Highlight) {
    if app.snapshot.params.is_empty() {
        ui.weak("no parameters");
        return;
    }
    egui::Grid::new("inputs")
        .num_columns(3)
        .striped(true)
        .show(ui, |ui| {
            for param in app.snapshot.params.clone() {
                let key = param.key;
                let label = app.snapshot.graph.parameter_label(key);
                let ty = app.snapshot.graph.parameter_type(key).to_owned();
                let supported = app.snapshot.graph.parameter_kind(key).map(Supported::from);
                let relation = highlight.params.get(&key).copied();
                name(
                    app,
                    ui,
                    &label,
                    relation,
                    supported.is_none(),
                    Selection::Parameter(key),
                );
                type_name(ui, &ty);
                match supported {
                    None => {
                        ui.weak(format!("unsupported data type: {ty}"));
                    }
                    Some(Supported::Choices(choices)) => {
                        let rect = choice_input(app, ui, key, &label, &choices, &param.state);
                        app.input_rects.push((label, rect));
                    }
                    Some(Supported::Value(ValueType::Bool)) => {
                        let rect = bool_input(app, ui, key, &param.state);
                        app.input_rects.push((label, rect));
                    }
                    Some(Supported::Value(ty)) => {
                        let rect = text_input(app, ui, key, &label, ty, &param.state);
                        app.input_rects.push((label, rect));
                    }
                }
                ui.end_row();
            }
        });
}

/// [`Kind`], owned.
enum Supported {
    Value(ValueType),
    Choices(Choices),
}

impl From<Kind<'_>> for Supported {
    fn from(kind: Kind<'_>) -> Self {
        match kind {
            Kind::Value(ty) => Self::Value(ty),
            Kind::Choice(choices) => Self::Choices(choices.clone()),
        }
    }
}

/// A type annotation, shortened if long (as `Literal`s can be).
fn type_name(ui: &mut Ui, ty: &str) {
    const MAX: usize = 18;
    if ty.chars().count() <= MAX {
        ui.weak(ty);
    } else {
        let short: String = ty.chars().take(MAX).collect();
        ui.weak(format!("{short}…")).on_hover_text(ty);
    }
}

/// A dropdown to choose from, or for flags to tick any number of. Returns where
/// it is.
fn choice_input(
    app: &mut PlexureApp,
    ui: &mut Ui,
    key: ParamKey,
    label: &str,
    choices: &Choices,
    state: &ParamState,
) -> Rect {
    let selected = match state.text.as_deref() {
        None => "unset".to_owned(),
        Some("") if choices.multiple => "none".to_owned(),
        Some(text) if choices.multiple => text.replace('|', " | "),
        Some(text) => text.to_owned(),
    };
    // What the user picked; the outer `None` for nothing.
    let mut picked: Option<Option<String>> = None;
    let close = if choices.multiple {
        PopupCloseBehavior::CloseOnClickOutside
    } else {
        PopupCloseBehavior::CloseOnClick
    };
    let mut entries = Vec::new();
    let combo = egui::ComboBox::from_id_salt(("parameter-choice", key))
        .width(120.0)
        .truncate()
        .close_behavior(close)
        .selected_text(&selected)
        .show_ui(ui, |ui| {
            let named = |ui: &mut Ui, response: &Response, name: &str, on: bool| {
                let name = format!("{label}: {name}");
                response.widget_info(|| {
                    egui::WidgetInfo::selected(egui::Role::Button, ui.is_enabled(), on, &name)
                });
            };
            let unset = ui.selectable_label(state.text.is_none(), "unset");
            named(ui, &unset, "unset", state.text.is_none());
            entries.push(("unset".to_owned(), unset.rect));
            if unset.clicked() {
                picked = Some(None);
            }
            let current = state.text.as_deref().and_then(|t| choices.indices(t));
            for (i, option) in (0..).zip(&choices.options) {
                let on = current.as_ref().is_some_and(|c| c.contains(&i));
                let response = if choices.multiple {
                    let mut ticked = on;
                    ui.checkbox(&mut ticked, option)
                } else {
                    ui.selectable_label(on, option)
                };
                named(ui, &response, option, on);
                entries.push((option.clone(), response.rect));
                if !response.clicked() {
                    continue;
                }
                let mut indices = if choices.multiple {
                    current.clone().unwrap_or_default()
                } else {
                    Vec::new()
                };
                if choices.multiple && on {
                    indices.retain(|&c| c != i);
                } else {
                    indices.push(i);
                    indices.sort_unstable();
                }
                picked = Some(Some(choices.text(&indices)));
            }
        });
    combo.response.widget_info(|| {
        let mut info =
            egui::WidgetInfo::labeled(egui::Role::ComboBox, true, format!("value of {label}"));
        info.current_text_value = Some(selected.clone());
        info
    });
    app.choice_rects.extend(
        entries
            .into_iter()
            .map(|(name, rect)| (format!("{label}: {name}"), rect)),
    );
    if let Some(value) = picked
        && value != state.text
    {
        app.set_parameter(ui.ctx(), key, value);
    }
    combo.response.rect
}

/// Three choices; returns where "true" is.
fn bool_input(app: &mut PlexureApp, ui: &mut Ui, key: ParamKey, state: &ParamState) -> Rect {
    let current = state.text.as_deref();
    let mut rect = Rect::ZERO;
    ui.horizontal(|ui| {
        for (value, text) in [(None, "unset"), (Some("true"), "true"), (Some("false"), "false")] {
            let response = ui.selectable_label(current == value, text);
            if value == Some("true") {
                rect = response.rect;
            }
            if response.clicked() && current != value {
                app.set_parameter(ui.ctx(), key, value.map(str::to_owned));
            }
        }
    });
    rect
}

/// A text field, committed on Enter or when it loses focus, and a button to unset.
fn text_input(
    app: &mut PlexureApp,
    ui: &mut Ui,
    key: ParamKey,
    label: &str,
    ty: ValueType,
    state: &ParamState,
) -> Rect {
    let mut rect = Rect::ZERO;
    ui.horizontal(|ui| {
        let draft = app.drafts.get(&key);
        let mut text = draft.map_or_else(
            || state.text.clone().unwrap_or_default(),
            |d| d.text.clone(),
        );
        let mut edited = draft.is_some_and(|d| d.edited);
        let hint = match state.text {
            None => "unset",
            Some(_) => "empty string",
        };
        let error_color = ui.visuals().error_fg_color;
        let mut edit = egui::TextEdit::singleline(&mut text)
            .id(Id::unique(("parameter-input", key)))
            .hint_text(hint)
            .desired_width(120.0);
        if state.error.is_some() {
            edit = edit.text_color(error_color);
        }
        let response = ui.add(edit);
        response.widget_info(|| {
            egui::WidgetInfo::labeled(egui::Role::TextInput, true, format!("value of {label}"))
        });
        rect = response.rect;
        edited |= response.changed();

        if response.lost_focus() {
            app.drafts.remove(&key);
            let (enter, escape) =
                ui.input(|i| (i.key_pressed(Key::Enter), i.key_pressed(Key::Escape)));
            // Enter in an untouched, unset string field enters the empty string.
            let empty_string = ty == ValueType::Str && enter && state.text.is_none();
            if !escape && (edited || empty_string) {
                let value = (ty == ValueType::Str || !text.trim().is_empty()).then_some(text);
                app.set_parameter(ui.ctx(), key, value);
            }
        } else if response.has_focus() {
            app.drafts.insert(key, Draft { text, edited });
        } else {
            app.drafts.remove(&key);
        }

        let unset = ui.add_enabled(state.text.is_some(), egui::Button::new("×").small());
        unset.widget_info(|| {
            egui::WidgetInfo::labeled(egui::Role::Button, true, format!("unset {label}"))
        });
        if unset.on_hover_text("Unset").clicked() {
            app.drafts.remove(&key);
            app.set_parameter(ui.ctx(), key, None);
        }
        if let Some(error) = &state.error {
            ui.colored_label(error_color, "invalid").on_hover_text(error);
        }
    });
    rect
}

/// A row per node. Everything has a column of its own, so that the rows line up
/// whatever a node has: its name, type, "Recompute", "Clear", the stored
/// results, information and warnings, what shows more, and the value.
fn outputs(app: &mut PlexureApp, ui: &mut Ui, highlight: &Highlight) {
    egui::Grid::new("outputs")
        .num_columns(8)
        // Columns which no node uses take no room.
        .min_col_width(0.0)
        .striped(true)
        .show(ui, |ui| {
            for i in 0..app.snapshot.graph.nodes.len() {
                let node = &app.snapshot.graph.nodes[i];
                let (id, label, returns) = (node.id, node.name.clone(), node.returns.clone());
                let supported = node.has_supported_output();
                let relation = highlight.nodes.get(&id).copied();
                name(app, ui, &label, relation, !supported, Selection::Node(id));
                type_name(ui, &returns);
                recompute_button(app, ui, id);
                clear_button(app, ui, id);
                stored_button(app, ui, id);
                ui.horizontal(|ui| marks(app, ui, id));
                ui.horizontal(|ui| offer(app, ui, id));
                ui.horizontal(|ui| value(app, ui, id));
                ui.end_row();
            }
        });
}

/// The first line of `text`, marked if there is more.
pub(crate) fn first_line(text: &str) -> String {
    let mut lines = text.lines();
    let first: String = lines.next().unwrap_or_default().chars().take(200).collect();
    if first.len() < text.len() {
        format!("{first}…")
    } else {
        first
    }
}

/// Where the shown result of a node which keeps results came from.
pub(crate) fn origin_text(app: &PlexureApp, id: NodeId) -> Option<&'static str> {
    let node = app.snapshot.graph.node(id)?;
    let Some(NodeState::Done { origin, .. }) = app.snapshot.nodes.get(id.0) else {
        return None;
    };
    node.storage.any().then_some(match origin {
        Origin::Computed => "computed",
        Origin::Cache => "cache",
        Origin::Database => "database",
    })
}

/// A small button with an icon, named after what it does to a node.
fn node_button(ui: &mut Ui, enabled: bool, icon: &str, name: String, hint: &str) -> Response {
    let response = ui.add_enabled(enabled, egui::Button::new(icon).small());
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, enabled, &name));
    response.on_hover_text(hint)
}

fn recompute_button(app: &mut PlexureApp, ui: &mut Ui, id: NodeId) {
    let Some(node) = app.snapshot.graph.node(id) else {
        return;
    };
    let label = format!("recompute {}", node.name);
    // Without values, or for what is computed elsewhere, there is nothing to do.
    let computable = !matches!(
        app.snapshot.nodes.get(id.0),
        None | Some(NodeState::Waiting | NodeState::Browser)
    );
    let recompute = node_button(
        ui,
        computable && app.backend.is_some(),
        icons::RECOMPUTE,
        label,
        "Recompute: this node and what depends on it, without using stored results",
    );
    if recompute.clicked()
        && let Some(backend) = &mut app.backend
    {
        backend.recompute(ui.ctx(), id);
        ui.ctx().request_repaint();
    }
}

/// Where the database has results which can be seen as a table, the button
/// showing them; else an empty cell.
fn stored_button(app: &mut PlexureApp, ui: &mut Ui, id: NodeId) {
    let stored = app.snapshot.storing.tables.contains_key(&id);
    let Some(node) = app.snapshot.graph.node(id).filter(|_| stored) else {
        ui.horizontal(|_| {});
        return;
    };
    let target = Target::stored(&node.name);
    let open = app.tables.get(&target).is_some_and(|t| t.open);
    let button = ui.add(egui::Button::new(icons::STORED).small().selected(open));
    let label = format!("show stored results of {}", node.name);
    button.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &label));
    app.table_buttons.push((target.label.clone(), button.rect));
    if button.on_hover_text("Show stored results").clicked() {
        app.requests.push(Request {
            tab: Tab::Table(target),
            figure: false,
        });
    }
}

/// "Clear" where results are stored, else an empty cell.
fn clear_button(app: &mut PlexureApp, ui: &mut Ui, id: NodeId) {
    let graph = &app.snapshot.graph;
    let node = graph.node(id).filter(|_| graph.keeps_results(id));
    let Some(label) = node.map(|n| format!("clear {}", n.name)) else {
        ui.horizontal(|_| {});
        return;
    };
    let clear = node_button(
        ui,
        app.backend.is_some(),
        icons::CLEAR,
        label,
        "Clear: remove the stored results of this node and what depends on it",
    );
    if clear.clicked() {
        app.confirm_clear = Some(id);
        ui.ctx().request_repaint();
    }
}

/// What there is to know about how the database keeps a `db` node's results.
pub(crate) fn database_info(app: &PlexureApp, id: NodeId) -> Option<String> {
    let graph = &app.snapshot.graph;
    let node = graph.node(id).filter(|n| n.storage.db)?;
    let version = node.storage.version.as_deref().unwrap_or_default();
    let unversioned = unversioned(graph, id);
    let upstream = if unversioned.is_empty() {
        "All nodes upstream have a version.".to_owned()
    } else {
        format!(
            "Changes to the code of these unversioned nodes upstream are not noticed: {}.",
            unversioned.join(", ")
        )
    };
    Some(format!(
        "Results are kept in the database, version \"{version}\". {upstream}"
    ))
}

/// What there is to know about the results of a node which keeps them: where the
/// shown one came from, and how they are kept.
pub(crate) fn results_info(app: &PlexureApp, id: NodeId) -> Option<String> {
    let node = app.snapshot.graph.node(id).filter(|n| n.storage.any())?;
    let mut lines: Vec<String> = origin_text(app, id).map(str::to_owned).into_iter().collect();
    if let Some(info) = database_info(app, id) {
        lines.push(info);
        if let Some(database) = &app.snapshot.storing.database {
            lines.push(format!("Database: {database}"));
        }
        if let Some(data) = &app.snapshot.storing.data_storage
            && node.stored_as.is_some()
        {
            lines.push(format!("Data storage: {data}"));
        }
    } else {
        lines.push("Results are kept in memory.".to_owned());
    }
    Some(lines.join("\n\n"))
}

/// The information icon, and the warnings about a node and its result.
fn marks(app: &PlexureApp, ui: &mut Ui, id: NodeId) {
    let Some(node) = app.snapshot.graph.node(id) else {
        return;
    };
    if let Some(info) = results_info(app, id) {
        let mark = ui.weak(icons::INFO);
        let label = format!("information of {}", node.name);
        mark.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, &label));
        mark.on_hover_text(info);
    }
    // About the database, whatever the state of the node.
    if let Some(why) = app.snapshot.storing.disabled.get(&id) {
        let why = format!("Results are not kept in the database: {why}");
        warning_symbol(ui).on_hover_text(why);
    }
    if let Some(warning) = app.snapshot.storing.warnings.get(&id) {
        warning_symbol(ui).on_hover_text(warning);
    }
    if let Some(NodeState::Done { output, .. }) = app.snapshot.nodes.get(id.0)
        && node.has_supported_output()
    {
        if output.mismatch {
            let warning = format!(
                "The type is not as expected: the node is annotated to return \
                 {}, but returned {}.",
                node.returns, output.ty
            );
            warning_symbol(ui).on_hover_text(warning);
        }
        if let Some(error) = &output.image_error {
            warning_symbol(ui).on_hover_text(format!("Cannot show this as an image: {error}"));
        }
    }
}

/// Before the value, where it is not cut off in a narrow panel: the button which
/// shows more of a result, or that it is being computed.
fn offer(app: &mut PlexureApp, ui: &mut Ui, id: NodeId) {
    let Some(node) = app.snapshot.graph.node(id) else {
        return;
    };
    let (name, supported) = (node.name.clone(), node.has_supported_output());
    let output = match app.snapshot.nodes.get(id.0) {
        Some(NodeState::Pending | NodeState::Running { .. }) => {
            spinner(ui);
            return;
        }
        Some(NodeState::Done { output, .. }) if supported => output,
        _ => return,
    };
    if output.table.is_some() {
        let target = Target::result(&name);
        let open = app.tables.get(&target).is_some_and(|t| t.open);
        table_button(ui, open, &mut app.requests, &mut app.table_buttons, target);
    } else if let Some(image) = &output.image {
        let figure = image.figure;
        let target = Target::result(&name);
        let open = app.images.get(&target).is_some_and(|i| i.open);
        let buttons = &mut app.image_buttons;
        image_button(ui, open, &mut app.requests, buttons, target, figure);
    } else if output.tree {
        value_button(app, ui, name);
    }
}

/// The value of a node, or why there is none.
fn value(app: &PlexureApp, ui: &mut Ui, id: NodeId) {
    let text = output_text(app, id);
    let short = first_line(&text);
    let error_color = ui.visuals().error_fg_color;
    let supported = app
        .snapshot
        .graph
        .node(id)
        .is_some_and(|n| n.has_supported_output());
    match app.snapshot.nodes.get(id.0) {
        Some(NodeState::Failed { failure }) => {
            // Without egui's own tooltip for cut off text, which would be a second one.
            let label = egui::Label::new(RichText::new(short).color(error_color))
                .truncate()
                .show_tooltip_when_elided(false);
            ui.add(label)
                .on_hover_text(RichText::new(&failure.details).monospace());
        }
        Some(NodeState::UpstreamFailed { .. }) => {
            ui.colored_label(error_color, short);
        }
        Some(NodeState::Done { output, .. }) if supported => {
            let label = egui::Label::new(short).truncate();
            // What has a button to show more needs no tooltip.
            if output.table.is_some() || output.image.is_some() || output.tree {
                ui.add(label);
            } else {
                ui.add(label.show_tooltip_when_elided(false))
                    .on_hover_text(text);
            }
        }
        _ => {
            ui.weak(short);
        }
    }
}

/// A "Show ..." button, an icon, pressed while what it shows is open.
/// Clicking it also brings what is open but hidden to the front.
fn show_button(
    ui: &mut Ui,
    buttons: &mut Vec<(String, Rect)>,
    open: bool,
    what: &str,
    label: &str,
) -> bool {
    let icon = match what {
        "table" => icons::TABLE,
        "plot" => icons::PLOT,
        "image" => icons::IMAGE,
        _ => icons::VALUE,
    };
    let button = ui.add(egui::Button::new(icon).selected(open));
    button.widget_info(|| {
        egui::WidgetInfo::labeled(egui::Role::Button, true, format!("show {what} of {label}"))
    });
    buttons.push((label.to_owned(), button.rect));
    button.on_hover_text(format!("Show {what}")).clicked()
}

/// Asks for the tab showing a data frame.
pub(crate) fn table_button(
    ui: &mut Ui,
    open: bool,
    requests: &mut Vec<Request>,
    buttons: &mut Vec<(String, Rect)>,
    target: Target,
) {
    if show_button(ui, buttons, open, "table", &target.label) {
        requests.push(Request {
            tab: Tab::Table(target),
            figure: false,
        });
    }
}

/// Asks for the tab showing images.
pub(crate) fn image_button(
    ui: &mut Ui,
    open: bool,
    requests: &mut Vec<Request>,
    buttons: &mut Vec<(String, Rect)>,
    target: Target,
    figure: bool,
) {
    let what = if figure { "plot" } else { "image" };
    if show_button(ui, buttons, open, what, &target.label) {
        requests.push(Request {
            tab: Tab::Image(target),
            figure,
        });
    }
}

/// Asks for the tab showing a node's structured result.
fn value_button(app: &mut PlexureApp, ui: &mut Ui, node: String) {
    let open = app.trees.get(&node).is_some_and(|t| t.open);
    if show_button(ui, &mut app.value_buttons, open, "value", &node) {
        app.requests.push(Request {
            tab: Tab::Value(node),
            figure: false,
        });
    }
}

/// A warning triangle (drawn, as egui's fonts have no such glyph).
pub(crate) fn warning_symbol(ui: &mut Ui) -> Response {
    let (rect, response) = ui.allocate_exact_size(egui::vec2(14.0, 14.0), Sense::hover());
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, "warning"));
    let color = ui.visuals().warn_fg_color;
    let stroke = Stroke::new(1.5, color);
    let r = rect.shrink(1.0);
    ui.painter().add(egui::Shape::closed_line(
        vec![r.center_top(), r.right_bottom(), r.left_bottom()],
        stroke,
    ));
    let x = r.center().x;
    ui.painter()
        .vline(x, r.top() + 4.0..=r.bottom() - 4.5, stroke);
    ui.painter()
        .circle_filled(egui::pos2(x, r.bottom() - 2.5), 1.0, color);
    response
}

pub(crate) fn running(app: &PlexureApp, ui: &mut Ui) {
    if app.snapshot.running.is_empty() {
        ui.weak("none");
        return;
    }
    // Time passed since the snapshot was taken.
    let since = (ui.input(|i| i.time) - app.received).max(0.0);
    for run in &app.snapshot.running {
        let name = app
            .snapshot
            .graph
            .node(run.node)
            .map_or("?", |n| n.name.as_str());
        let stale = if run.stale { " (stale)" } else { "" };
        ui.horizontal(|ui| {
            spinner(ui);
            ui.label(format!("{name}{stale} · {:.1} s", run.elapsed_secs + since));
        });
    }
}

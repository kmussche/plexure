//! The live view: the parameter and output tables.

use crate::parameter_state::{Inherited, default_button, field_id, state_button};
use crate::dock::Tab;
use crate::help;
use crate::highlight::tint;
use crate::icons;
use crate::row_items::RowItem;
use crate::scopes::Source;
use crate::spinner::spinner;
use crate::value_view::{NotThere, Target};
use crate::{Highlight, PlexureApp, Relation, Request, Selection, file_picker, pick_list};
use egui::containers::menu::{MenuButton, MenuConfig};
use egui::{
    Align, Color32, Key, Layout, PopupCloseBehavior, Rect, Response, RichText, Sense, Stroke,
    TextStyle, TextWrapMode, Ui, UiBuilder,
};
use plexure_core::database::unversioned;
use plexure_core::{Confirmation, 
    Choices, ContextId, Kind, Limits, NodeId, NodeState, Origin, Param, ParamKey, ParamState,
    Progress, Run, ValueQuery, ValueType, ViewKind,
};
use plexure_core::UiAction;

/// Text typed into a parameter field that has focus.
#[derive(Clone, Debug)]
pub(crate) struct Draft {
    text: String,
    edited: bool,
}

/// What the output table says about a node.
pub(crate) fn output_text(app: &PlexureApp, id: NodeId) -> String {
    output_text_in(app, id, None)
}

/// The same in a context of the app, `None` for the root.
pub(crate) fn output_text_in(app: &PlexureApp, id: NodeId, context: Option<ContextId>) -> String {
    let graph = &app.snapshot.graph;
    let Some(node) = graph.node(id) else {
        return String::new();
    };
    let state = app.state_in(id, context);
    // What has a table (such as the array of a torch tensor) can be seen.
    let tabular = matches!(
        state,
        Some(NodeState::Done { output, .. }) if output.table.is_some()
    );
    let supported = node.has_supported_output() || tabular;
    let unsupported = || format!("unsupported data type: {}", node.returns);
    match state {
        Some(NodeState::Pending | NodeState::Running { .. }) => "computing…".into(),
        Some(NodeState::Idle) => "not computed".into(),
        Some(NodeState::Disabled { node: by }) => {
            let by_node = graph.node(*by);
            let name = by_node.map_or("?", |n| &n.name);
            if by_node.is_some_and(|n| n.unconnected().is_some()) {
                return match *by == id {
                    true => "not connected".into(),
                    false => format!("upstream not connected: {name}"),
                };
            }
            match (*by == id, by_node.is_some_and(|n| n.disabled)) {
                (true, true) => "disabled in the code".into(),
                (true, false) => "disabled".into(),
                (false, _) => format!("upstream disabled: {name}"),
            }
        }
        Some(NodeState::Blocked { node, .. }) if *node == id => "needs confirmation".into(),
        Some(NodeState::Blocked { node, .. }) => format!(
            "waiting for confirmation of {}",
            graph.node(*node).map_or("?", |n| &n.name)
        ),
        Some(NodeState::Cancelled { node }) if *node == id => "cancelled".into(),
        Some(NodeState::Cancelled { node }) => format!(
            "upstream cancelled: {}",
            graph.node(*node).map_or("?", |n| &n.name)
        ),
        // The web UI says what it computed instead.
        Some(NodeState::Browser) => "computed in the browser".into(),
        Some(NodeState::Failed { failure }) => failure.message.clone(),
        Some(NodeState::UpstreamFailed { node }) => format!(
            "upstream failed: {}",
            graph.node(*node).map_or("?", |n| &n.name)
        ),
        // Such as an action: there is no result to show, only that it ran.
        Some(NodeState::Done { .. }) if node.returns == "None" => "done".into(),
        _ if !supported => unsupported(),
        Some(NodeState::Done { output, .. }) if output.text.is_empty() => "(empty string)".into(),
        Some(NodeState::Done { output, .. }) => output.text.clone(),
        _ => "waiting for input".into(),
    }
}

/// The state of a node as the outputs show it: in the context of the scope
/// the inputs show.
fn shown_state(app: &PlexureApp, id: NodeId) -> Option<&NodeState> {
    app.state_in(id, app.panel_context())
}

/// The context of what is done in the outputs.
fn panel_context(app: &PlexureApp) -> ContextId {
    app.panel_address()
}

pub(crate) fn show(app: &mut PlexureApp, ui: &mut Ui) {
    // Below the tables, which scroll above it.
    crate::highlight_bar::show(app, ui, "outputs");
    // With what the bar just changed.
    let highlight = app.current_highlight();
    egui::ScrollArea::both().auto_shrink(false).show(ui, |ui| {
        // Of what is in view, whatever the width of the inputs.
        let width = ui.available_width();
        let title = crate::scopes::section_title(app);
        section(app, ui, width, Section::Scopes, &title, |_, _| {}, |app, ui| {
            crate::scopes::tree(app, ui);
        });
        section(
            app,
            ui,
            width,
            Section::Parameters,
            "Parameters",
            |app, ui| {
                reset_button(app, ui);
                new_scope_button(app, ui);
            },
            |app, ui| {
                if let Some(scope) = app.selected_scope().filter(|_| app.several_scopes()) {
                    let text = format!("Values of {}", scope.path);
                    ui.weak(text);
                }
                inputs(app, ui, &highlight);
            },
        );
        section(
            app,
            ui,
            width,
            Section::Nodes,
            "Nodes",
            |app, ui| {
                configure_button(app, ui);
                parameter_nodes_toggle(app, ui);
            },
            |app, ui| outputs(app, ui, &highlight, width),
        );
        section(app, ui, width, Section::Tabs, "Tabs", |_, _| {}, |app, ui| {
            crate::scopes::tabs(app, ui);
        });
    });
}

/// The sections of the Control tab.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Section {
    Scopes,
    Parameters,
    Nodes,
    Tabs,
}

/// Which sections of the Control tab are open (kept with the global state).
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub(crate) struct Sections {
    pub scopes: bool,
    pub parameters: bool,
    pub nodes: bool,
    pub tabs: bool,
}

impl Default for Sections {
    fn default() -> Self {
        Self {
            scopes: false,
            parameters: true,
            nodes: true,
            tabs: true,
        }
    }
}

impl Sections {
    fn open_mut(&mut self, section: Section) -> &mut bool {
        match section {
            Section::Scopes => &mut self.scopes,
            Section::Parameters => &mut self.parameters,
            Section::Nodes => &mut self.nodes,
            Section::Tabs => &mut self.tabs,
        }
    }
}

/// A collapsible section: its title with `buttons` at the right end of the
/// header, and `body` while it is open. The header is as wide as the view,
/// `width`, even where a body above it is wider, so that the buttons are seen.
fn section(
    app: &mut PlexureApp,
    ui: &mut Ui,
    width: f32,
    which: Section,
    title: &str,
    buttons: impl FnOnce(&mut PlexureApp, &mut Ui),
    body: impl FnOnce(&mut PlexureApp, &mut Ui),
) {
    let id = ui.make_persistent_id(("control section", which as u8));
    let mut state = egui::collapsing_header::CollapsingState::load_with_default_open(
        ui.ctx(),
        id,
        *app.sections.open_mut(which),
    );
    // What the app says (a button which makes the section open) wins.
    state.set_open(*app.sections.open_mut(which));
    let mut clicked = false;
    let right = ui.cursor().left() + width;
    let header = state.show_header(ui, |ui| {
        // A child of that width: `set_max_width` here would put the cursor
        // back to the start of the row, and the title over the triangle.
        let size = egui::vec2(right - ui.cursor().left(), ui.spacing().interact_size.y);
        ui.allocate_ui_with_layout(size, *ui.layout(), |ui| {
            let label = egui::Label::new(egui::RichText::new(title).strong())
                .truncate()
                .sense(egui::Sense::click());
            let response = ui.add(label);
            response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, title));
            clicked = response.clicked();
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| buttons(app, ui));
        });
    });
    let mut header = header;
    if clicked {
        header.toggle();
    }
    *app.sections.open_mut(which) = header.is_open();
    header.body_unindented(|ui| body(app, ui));
}

/// "+ Scope" in the header of Parameters: asks for the name of a scope below
/// the one shown.
fn new_scope_button(app: &mut PlexureApp, ui: &mut Ui) {
    let button = egui::Button::new("+ Scope").small();
    let button = ui.add_enabled(app.connected(), button);
    button.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, "new scope"));
    let hint = "A scope below the one shown: it takes all values from there, until you set some in it";
    if button.on_hover_text(hint).clicked() {
        crate::scopes::begin_new_scope(app, ui);
    }
}

/// Gives all parameters their current defaults again; in a scope with a
/// parent, has it set none.
fn reset_button(app: &mut PlexureApp, ui: &mut Ui) {
    let params = app.params_in(app.panel_context()).to_vec();
    if params.is_empty() {
        return;
    }
    let below = app.selected_scope().filter(|s| s.parent.is_some());
    let below = below.map(|s| {
        let keys: Vec<ParamKey> = s.values.iter().map(|(key, _)| *key).collect();
        (keys, s.context)
    });
    let main = app.selected_scope().is_none_or(|s| s.main);
    // Those of a top-level scope which differ from their defaults.
    let changed: Vec<(ParamKey, String)> = params
        .iter()
        .filter_map(|p| {
            let default = app.default_of(p)?;
            (p.state.text.as_ref() != Some(&default)).then_some((p.key, default))
        })
        .collect();
    let (something, hint) = match &below {
        Some((keys, _)) => (
            !keys.is_empty(),
            "Reset: set nothing in this scope, take every value from the parent",
        ),
        None => (
            !changed.is_empty() || main && !app.snapshot.selected.is_empty(),
            "Reset: give all parameters their current defaults",
        ),
    };
    let enabled = something && app.connected();
    let button = egui::Button::new(format!("{} Reset", icons::RESET_VIEW)).small();
    let button = ui.add_enabled(enabled, button);
    button
        .widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, enabled, "Reset parameters"));
    let button = button.on_disabled_hover_text("Nothing to reset");
    if !button.on_hover_text(hint).clicked() || app.backend.is_none() {
        return;
    }
    app.drafts.clear();
    let ctx = ui.ctx().clone();
    match below {
        Some((keys, context)) => {
            if let Some(backend) = &mut app.backend {
                for key in keys {
                    backend.send(&ctx, UiAction::UnsetParameter { key, context });
                }
            }
        }
        // Which also ends the selections of rows.
        None if main => {
            if let Some(backend) = &mut app.backend {
                backend.send(&ctx, UiAction::ResetParameters);
            }
        }
        None => {
            for (key, default) in changed {
                app.enter(&ctx, key, Some(default));
            }
        }
    }
    ctx.request_repaint();
}

/// The menu choosing what rows of the output table have; what is not chosen is in
/// the menu of the node.
fn configure_button(app: &mut PlexureApp, ui: &mut Ui) {
    let config = MenuConfig::new().close_behavior(PopupCloseBehavior::CloseOnClickOutside);
    let button = egui::Button::new(icons::SETTINGS).small();
    let (button, _) = MenuButton::from_button(button).config(config).ui(ui, |ui| {
        ui.label("Shown in each row:");
        for item in RowItem::ALL {
            let mut on = app.row_items.contains(&item);
            let label = item.label();
            let response = ui.checkbox(&mut on, &label);
            response
                .widget_info(|| egui::WidgetInfo::selected(egui::Role::CheckBox, true, on, &label));
            if response.changed() {
                if on {
                    app.row_items.insert(item);
                } else {
                    app.row_items.remove(&item);
                }
                ui.ctx().request_repaint();
            }
        }
        ui.separator();
        ui.weak("The others are in the … menu of the node.");
    });
    button.widget_info(|| {
        egui::WidgetInfo::labeled(egui::Role::Button, true, "configure the rows of outputs")
    });
    button.on_hover_text("Choose the buttons and icons of each row");
}

/// Where nodes define parameters, whether they have rows.
fn parameter_nodes_toggle(app: &mut PlexureApp, ui: &mut Ui) {
    if app
        .snapshot
        .graph
        .parameters()
        .iter()
        .all(|p| p.source.is_none())
    {
        return;
    }
    let shown = !app.hide_parameter_nodes;
    let button = egui::Button::new("Parameter nodes").small().selected(shown);
    let button = ui.add(button);
    button.widget_info(|| {
        let label = "Show parameter nodes";
        egui::WidgetInfo::selected(egui::Role::Button, true, shown, label)
    });
    if button
        .on_hover_text("Show the nodes which define parameters")
        .clicked()
    {
        app.hide_parameter_nodes = shown;
        ui.ctx().request_repaint();
    }
}

/// Whether a node has a row in the output table. A hidden node defining a
/// parameter has one while there is something about it to see to.
fn listed(app: &PlexureApp, id: NodeId) -> bool {
    let parameters = &app.snapshot.graph.parameters();
    if !app.hide_parameter_nodes || parameters.iter().all(|p| p.source != Some(id)) {
        return true;
    }
    match shown_state(app, id) {
        Some(NodeState::Failed { .. }) => true,
        Some(NodeState::Blocked { node, .. } | NodeState::Cancelled { node }) => *node == id,
        _ => false,
    }
}

/// A clickable name which toggles the selection of what it names.
fn name(
    app: &mut PlexureApp,
    ui: &mut Ui,
    text: &str,
    relation: Option<Relation>,
    weak: bool,
    what: Selection,
) -> Response {
    let mut text = RichText::new(text);
    if weak {
        text = text.weak();
    }
    let mut button = egui::Button::selectable(relation == Some(Relation::Selected), text);
    if let Some(color) = relation.and_then(Relation::color) {
        button = button.fill(tint(color));
    }
    let response = ui.add(button);
    if response.clicked() {
        app.toggle_selection(what);
        // The graph and the rows above were drawn with the old selection.
        ui.ctx().request_repaint();
    }
    response
}

fn inputs(app: &mut PlexureApp, ui: &mut Ui, highlight: &Highlight) {
    let params = app.params_in(app.panel_context()).to_vec();
    if params.is_empty() {
        ui.weak("no parameters");
        return;
    }
    egui::Grid::new("inputs")
        .num_columns(2)
        .striped(true)
        .show(ui, |ui| {
            for param in params {
                let key = param.key;
                let label = app.snapshot.graph.parameter_label(key);
                let ty = app.snapshot.graph.parameter_type(key).to_owned();
                let limits = param.limits.clone().unwrap_or_default();
                let supported = app.snapshot.graph.parameter_kind(key).map(|kind| {
                    // Values to choose from, whatever the type.
                    match limits.labels() {
                        Some(choices) => Supported::Choices(choices),
                        None => Supported::from(kind),
                    }
                });
                let relation = highlight.params.get(&key).copied();
                // What only branches which are not chosen use is grayed.
                let in_use = app.snapshot.graph.parameter_in_use(key)
                    && !app.only_disabled_take(key, app.panel_context());
                ui.set_opacity(if in_use { 1.0 } else { 0.45 });
                // Not used as the node defining it returned None: nothing to enter.
                let unused_by = app
                    .snapshot
                    .graph
                    .unused_parameter(key)
                    .and_then(|source| app.snapshot.graph.node(source))
                    .map(|node| {
                        format!(
                            "Not used with the current settings: `{}` returned None",
                            node.name
                        )
                    });
                // The node saying what can be entered has not said.
                let waiting = app
                    .snapshot
                    .graph
                    .parameter_source(key)
                    .filter(|_| param.pending)
                    .and_then(|source| app.snapshot.graph.node(source))
                    .map(|node| format!("waiting for the node `{}`", node.name));
                let available = waiting.is_none() && unused_by.is_none();
                let named = name(
                    app,
                    ui,
                    &label,
                    relation,
                    supported.is_none(),
                    Selection::Parameter(key),
                );
                let unused = match &unused_by {
                    Some(why) => Some(why.clone()),
                    None => (!in_use).then(|| "Not used with the choices made".to_owned()),
                };
                let hint = [Some(ty.clone()), limits.describe(), unused];
                let hint = hint.into_iter().flatten().collect::<Vec<_>>().join("\n");
                match &limits.description {
                    Some(description) => {
                        help::tooltip(app, &named, &label, Some(&hint), description);
                    }
                    None => {
                        named.on_hover_text(hint);
                    }
                }
                let enabled = !app.offline && app.connected();
                let response = ui.add_enabled_ui(enabled, |ui| {
                    scoped_editor(app, ui, &param, &label, available);
                });
                if let Some(why) = waiting.or(unused_by) {
                    response.response.on_hover_text(why);
                }
                ui.set_opacity(1.0);
                ui.end_row();
            }
        });
}

/// The field of a parameter in the scope the inputs show, with where the value
/// comes from if the scope does not set it.
fn scoped_editor(
    app: &mut PlexureApp,
    ui: &mut Ui,
    param: &Param,
    label: &str,
    available: bool,
) {
    let source = (app.selected_scope()).map_or(Source::Default, |s| app.source_of(s, param.key));
    ui.horizontal(|ui| {
        let inherited = app.inherited_in_scope(param);
        let rect = editor(app, ui, param, label, &inherited, available);
        if let Some(rect) = rect {
            app.input_rects.push((label.to_owned(), rect));
        }
        let (text, hint) = match source {
            Source::Above(from) => (format!("from {from}"), format!("Inherited from {from}")),
            Source::Default if inherited.parent && !inherited.set => {
                ("default".to_owned(), "No scope sets it".to_owned())
            }
            Source::Here | Source::Default => return,
        };
        // Readable also beside a disabled field.
        let note = ui.weak(&text);
        note.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, &text));
        note.on_hover_text(hint);
    });
}

/// The control of a parameter, as its type and limits have it, which writes to
/// `dest` and says of the parameter whether that sets it, see [`Inherited`].
/// `name` is what its widgets are called by. Without `available` there is nothing
/// to set, but what is set can be undone. Returns where it is, unless the type is
/// not supported.
pub(crate) fn editor(
    app: &mut PlexureApp,
    ui: &mut Ui,
    param: &Param,
    name: &str,
    inherited: &Inherited,
    available: bool,
) -> Option<Rect> {
    let key = param.key;
    let limits = param.limits.clone().unwrap_or_default();
    let supported = app.snapshot.graph.parameter_kind(key).map(|kind| {
        // Values to choose from, whatever the type.
        match limits.labels() {
            Some(choices) => Supported::Choices(choices),
            None => Supported::from(kind),
        }
    });
    let state = &param.state;
    match supported {
        None => {
            let ty = app.snapshot.graph.parameter_type(key);
            ui.weak(format!("unsupported data type: {ty}"));
            None
        }
        Some(Supported::Choices(choices)) => {
            let rect = ui.horizontal(|ui| {
                let list = List {
                    key,
                    name,
                    choices: &choices,
                    search: limits.enable_search,
                };
                let rect = choice_input(app, ui, &list, state, inherited, available);
                default_button(app, ui, param, name, inherited, available);
                invalid(ui, state);
                rect
            });
            Some(rect.inner)
        }
        Some(Supported::Value(ValueType::Bool)) => {
            let choices = Choices {
                options: vec!["true".into(), "false".into()],
                multiple: false,
            };
            let list = List {
                key,
                name,
                choices: &choices,
                search: false,
            };
            let rect = ui.horizontal(|ui| {
                let rect = choice_input(app, ui, &list, state, inherited, available);
                default_button(app, ui, param, name, inherited, available);
                rect
            });
            Some(rect.inner)
        }
        Some(Supported::Value(ty)) => {
            let field = Field {
                key,
                name,
                ty,
            };
            // What the parent has is not typed over by accident; without a
            // value there, there is nothing to guard.
            let guarded = inherited.parent && !inherited.set && state.text.is_some();
            let writable = !guarded && available;
            let mut rect = Rect::ZERO;
            ui.horizontal(|ui| {
                ui.add_enabled_ui(writable, |ui| {
                    rect = text_input(app, ui, &field, state, &limits, &param.recent);
                });
                if inherited.parent {
                    let button = state_button(app, ui, param, name, inherited, available);
                    // For browser tests, which set the parameter before they type.
                    if !inherited.set {
                        app.input_rects.push((format!("set {name}"), button.rect));
                    }
                }
                default_button(app, ui, param, name, inherited, available);
                invalid(ui, state);
            });
            Some(rect)
        }
    }
}

/// Says that what was entered cannot be used, and why.
fn invalid(ui: &mut Ui, state: &ParamState) {
    if let Some(error) = &state.error {
        let color = ui.visuals().error_fg_color;
        ui.colored_label(color, "invalid").on_hover_text(error);
    }
}

/// A text field of a parameter: where it writes, which, how its widgets are
/// called and its type.
struct Field<'a> {
    key: ParamKey,
    name: &'a str,
    ty: ValueType,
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

/// A list to choose from: where it writes, which parameter, how its widgets are
/// called, what there is and whether it can be searched.
struct List<'a> {
    key: ParamKey,
    name: &'a str,
    choices: &'a Choices,
    search: bool,
}

/// A dropdown to choose from, or for flags to tick any number of, which with a
/// parent begins with taking the value from there. Returns where it is.
fn choice_input(
    app: &mut PlexureApp,
    ui: &mut Ui,
    list: &List<'_>,
    state: &ParamState,
    inherited: &Inherited,
    available: bool,
) -> Rect {
    let &List {
        key,
        name: label,
        choices,
        search,
    } = list;
    let set = inherited.set;
    let selected = match state.text.as_deref() {
        None => "unset".to_owned(),
        Some("") if choices.multiple => "none".to_owned(),
        Some(text) if choices.multiple => text.replace('|', " | "),
        Some(text) => text.to_owned(),
    };
    // What the user picked; the outer `None` for nothing.
    let mut picked: Option<Option<String>> = None;
    let mut inherit = false;
    // A click into the search field must not close it.
    let close = if choices.multiple || search {
        PopupCloseBehavior::CloseOnClickOutside
    } else {
        PopupCloseBehavior::CloseOnClick
    };
    let mut entries = Vec::new();
    let mut searching = app.list_search.take();
    let mut combo = egui::ComboBox::from_id_salt(("parameter-choice", key))
        .width(120.0)
        .truncate()
        .close_behavior(close)
        .selected_text(&selected);
    // The list below the search field scrolls, so that the field stays.
    if search {
        combo = combo.height(320.0);
    }
    // What is set can be undone, also where there is nothing to choose.
    let enabled = (inherited.parent && set || available) && ui.is_enabled();
    let combo = ui.add_enabled_ui(enabled, |ui| combo.show_ui(ui, |ui| {
        let named = |ui: &mut Ui, response: &Response, name: &str, on: bool| {
            let name = format!("{label}: {name}");
            response.widget_info(|| {
                egui::WidgetInfo::selected(egui::Role::Button, ui.is_enabled(), on, &name)
            });
        };
        let (filter, submitted) = if search {
            ui.set_min_width(180.0);
            pick_list::field(&mut searching, ui, key, label)
        } else {
            (String::new(), false)
        };
        let current = state.text.as_deref().and_then(|t| choices.indices(t));
        // What choosing the option at `i`, which is `on`, makes of the value.
        let with = |i: u32, on: bool| {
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
            choices.text(&indices)
        };
        let matches = pick_list::matching(&filter, &choices.options);
        let mut list = |ui: &mut Ui| {
            if inherited.parent && filter.trim().is_empty() {
                let from = ui.selectable_label(!set, inherited.entry());
                named(ui, &from, Inherited::NAME, !set);
                entries.push((Inherited::NAME.to_owned(), from.rect));
                inherit = from.clicked();
                ui.separator();
            } else if matches.is_empty() && !filter.trim().is_empty() {
                ui.weak("nothing matches");
            }
            if !available {
                ui.disable();
            }
            for (at, matched) in &matches {
                let option = &choices.options[*at];
                let Ok(i) = u32::try_from(*at) else { continue };
                let on = current.as_ref().is_some_and(|c| c.contains(&i));
                // What is inherited is not chosen here; flags show what they
                // start from.
                let marked = on && (set || choices.multiple);
                let text = pick_list::marked(ui, option, matched);
                let response = if choices.multiple {
                    let mut ticked = on;
                    ui.checkbox(&mut ticked, text)
                } else {
                    ui.selectable_label(marked, text)
                };
                named(ui, &response, option, marked);
                entries.push((option.clone(), response.rect));
                if response.clicked() {
                    picked = Some(Some(with(i, on)));
                }
            }
        };
        if search {
            egui::ScrollArea::vertical()
                .id_salt("choices")
                .max_height(240.0)
                .show(ui, list);
        } else {
            list(ui);
        }
        // The best match.
        if submitted
            && !filter.trim().is_empty()
            && let Some(i) = matches.first().and_then(|&(at, _)| u32::try_from(at).ok())
        {
            let on = current.as_ref().is_some_and(|c| c.contains(&i));
            picked = Some(Some(with(i, on)));
        }
        if search && !choices.multiple && picked.is_some() {
            ui.close();
        }
    }))
    .inner;
    app.list_search = searching;
    combo.response.widget_info(|| {
        let what = format!("value of {label}");
        let mut info = egui::WidgetInfo::labeled(egui::Role::ComboBox, enabled, what);
        info.current_text_value = Some(selected.clone());
        info
    });
    app.choice_rects.extend(
        entries
            .into_iter()
            .map(|(name, rect)| (format!("{label}: {name}"), rect)),
    );
    // Choosing what is inherited sets it here. Unticking the last flag is
    // "none", which is a value.
    if let Some(value) = picked
        && (value != state.text || !set)
    {
        app.enter(ui.ctx(), key, value);
    } else if inherit && set {
        app.unset_parameter(ui.ctx(), key);
    }
    combo.response.rect
}

/// A pair of small arrows, as of a spinner; which one was clicked (up is `true`).
fn arrows(ui: &mut Ui, label: &str) -> Option<bool> {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(14.0, 18.0), Sense::hover());
    let half = egui::vec2(rect.width(), rect.height() / 2.0);
    let mut clicked = None;
    for (up, min, what) in [
        (true, rect.min, "increase"),
        (false, rect.min + egui::vec2(0.0, half.y), "decrease"),
    ] {
        let area = Rect::from_min_size(min, half);
        let id = ui.scope_id().with((what, label));
        let response = ui.interact(area, id, Sense::click());
        response.widget_info(|| {
            let name = format!("{what} {label}");
            egui::WidgetInfo::labeled(egui::Role::Button, ui.is_enabled(), name)
        });
        let visuals = ui.style().interact(&response);
        ui.painter()
            .rect_filled(area.shrink(0.5), 2.0, visuals.weak_bg_fill);
        let center = area.center();
        let (tip, base) = if up { (-2.5, 2.0) } else { (2.5, -2.0) };
        ui.painter().add(egui::Shape::convex_polygon(
            vec![
                center + egui::vec2(0.0, tip),
                center + egui::vec2(3.5, base),
                center + egui::vec2(-3.5, base),
            ],
            visuals.fg_stroke.color,
            Stroke::NONE,
        ));
        if response.clicked() {
            clicked = Some(up);
        }
    }
    clicked
}

/// A text field, committed on Enter or when it loses focus.
/// With a step, also arrows, as buttons and as keys while the field has focus. A
/// path has a button to pick it, and with `keep_recent` there is one for what
/// was used before.
fn text_input(
    app: &mut PlexureApp,
    ui: &mut Ui,
    field: &Field<'_>,
    state: &ParamState,
    limits: &Limits,
    recent: &[String],
) -> Rect {
    let &Field {
        key,
        name: label,
        ty,
    } = field;
    let draft_key = key;
    let mut rect = Rect::ZERO;
    ui.horizontal(|ui| {
        let draft = app.drafts.get(&draft_key);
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
        let id = field_id(key);
        let stepping = limits.step.is_some();
        // Taken before the field, which would move the cursor.
        let mut step = None;
        if stepping && ui.memory(|m| m.has_focus(id)) {
            ui.input_mut(|i| {
                if i.consume_key(egui::Modifiers::NONE, Key::ArrowUp) {
                    step = Some(true);
                }
                if i.consume_key(egui::Modifiers::NONE, Key::ArrowDown) {
                    step = Some(false);
                }
            });
        }
        let mut edit = egui::TextEdit::singleline(&mut text)
            .id(id)
            .hint_text(hint)
            .desired_width(120.0);
        if state.error.is_some() {
            edit = edit.text_color(error_color);
        }
        let mut response = ui.add(edit);
        response.widget_info(|| {
            egui::WidgetInfo::labeled(egui::Role::TextInput, true, format!("value of {label}"))
        });
        rect = response.rect;
        edited |= response.changed();
        // A path is often longer than the field: all of it, first.
        let whole = (ty == ValueType::Path)
            .then(|| state.text.clone())
            .flatten();
        let hint = [whole, limits.describe()];
        let hint = hint.into_iter().flatten().collect::<Vec<_>>().join("\n");
        if !hint.is_empty() {
            response = response.on_hover_text(hint);
        }
        // What an arrow steps from.
        let mut current = state.text.clone();

        if response.lost_focus() {
            app.drafts.remove(&draft_key);
            let (enter, escape) =
                ui.input(|i| (i.key_pressed(Key::Enter), i.key_pressed(Key::Escape)));
            // Enter in an untouched, unset string field enters the empty string.
            let empty_string = ty.takes_empty() && enter && state.text.is_none();
            if !escape && (edited || empty_string) {
                let value = (ty.takes_empty() || !text.trim().is_empty()).then_some(text);
                current.clone_from(&value);
                app.enter(ui.ctx(), key, value);
            }
        } else if response.has_focus() {
            if edited {
                current = Some(text.clone());
            }
            app.drafts.insert(draft_key, Draft { text, edited });
        } else {
            app.drafts.remove(&draft_key);
        }

        if stepping {
            step = arrows(ui, label).or(step);
        }
        if let Some(up) = step
            && let Some(next) = limits.stepped(ty, current.as_deref(), up)
        {
            // The field keeps showing it while it has focus.
            if response.has_focus() {
                let draft = Draft {
                    text: next.clone(),
                    edited: false,
                };
                app.drafts.insert(draft_key, draft);
            } else {
                app.drafts.remove(&draft_key);
            }
            app.enter(ui.ctx(), key, Some(next));
        }

        if limits.keep_recent.is_some() {
            recent_button(app, ui, field, state, recent, limits.enable_search);
        }
        if ty == ValueType::Path {
            let browse = ui.add(egui::Button::new(icons::BROWSE).small());
            browse.widget_info(|| {
                let name = format!("pick {label}");
                egui::WidgetInfo::labeled(egui::Role::Button, ui.is_enabled(), name)
            });
            if browse.on_hover_text("Pick a file or folder").clicked() {
                app.drafts.remove(&draft_key);
                app.file_picker = Some(file_picker::FilePicker::for_parameter(
                    key,
                    app.snapshot.graph_version,
                    label,
                    limits.clone(),
                    state.text.as_deref(),
                ));
                ui.ctx().request_repaint();
            }
        }
    });
    rect
}

/// The button opening the list of the values used before, to pick one or to
/// remove it.
fn recent_button(
    app: &mut PlexureApp,
    ui: &mut Ui,
    field: &Field<'_>,
    state: &ParamState,
    recent: &[String],
    search: bool,
) {
    let &Field {
        key,
        name: label,
        ..
    } = field;
    let name = format!("recent values of {label}");
    let enabled = !recent.is_empty() && ui.is_enabled();
    let mut picked = None;
    let mut forgotten = None;
    let mut searching = app.list_search.take();
    let config = MenuConfig::new().close_behavior(PopupCloseBehavior::CloseOnClickOutside);
    let response = ui
        .add_enabled_ui(!recent.is_empty(), |ui| {
            let button = egui::Button::new(icons::RECENT).small();
            let menu = MenuButton::from_button(button).config(config);
            let (response, _) = menu.ui(ui, |ui| {
                ui.set_max_width(360.0);
                let (filter, submitted) = if search {
                    ui.set_min_width(220.0);
                    pick_list::field(&mut searching, ui, key, label)
                } else {
                    (String::new(), false)
                };
                let matches = pick_list::matching(&filter, recent);
                if matches.is_empty() {
                    ui.weak("nothing matches");
                }
                if submitted && !filter.trim().is_empty() {
                    picked = matches.first().map(|&(i, _)| recent[i].clone());
                }
                egui::ScrollArea::vertical()
                    .max_height(240.0)
                    .show(ui, |ui| {
                        for (i, matched) in &matches {
                            let value = &recent[*i];
                            ui.horizontal(|ui| {
                                let remove =
                                    ui.small_button("✖").on_hover_text("Forget this value");
                                remove.widget_info(|| {
                                    let what = format!("forget {value} of {label}");
                                    egui::WidgetInfo::labeled(egui::Role::Button, true, what)
                                });
                                if remove.clicked() {
                                    forgotten = Some(value.clone());
                                }
                                let on = state.text.as_deref() == Some(value);
                                let text = pick_list::marked(ui, value, matched);
                                let row = ui.add(egui::Button::selectable(on, text).truncate());
                                row.widget_info(|| {
                                    let what = format!("{label}: {value}");
                                    egui::WidgetInfo::selected(egui::Role::Button, true, on, what)
                                });
                                if row.on_hover_text(value).clicked() {
                                    picked = Some(value.clone());
                                }
                            });
                        }
                    });
                if picked.is_some() {
                    ui.close();
                }
            });
            response
        })
        .inner;
    app.list_search = searching;
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, enabled, &name));
    response
        .on_hover_text("Recently used values")
        .on_disabled_hover_text("No values were used yet");
    if let Some(value) = picked {
        app.drafts.remove(&key);
        app.enter(ui.ctx(), key, Some(value));
    }
    if let Some(value) = forgotten
        && let Some(backend) = &mut app.backend
    {
        backend.send(ui.ctx(), UiAction::ForgetRecent { key, value });
        ui.ctx().request_repaint();
    }
}

/// The height of a row of the output table, and the width of its columns of
/// buttons.
const ROW_HEIGHT: f32 = 20.0;
const BUTTON_WIDTH: f32 = 28.0;
/// The room for values which long names leave.
const MIN_VALUE_WIDTH: f32 = 60.0;

/// A row per node, `width` wide: its name, its value as text, the button which
/// shows its result in a tab and the button of the menu with everything else.
/// The buttons are at the right, so that the value has all the room in between.
/// How wide the column of names of the rows of `nodes` is, and the rows, in a
/// space `width` wide with `buttons` buttons to the right.
fn column_widths(
    app: &PlexureApp,
    ui: &Ui,
    nodes: &[NodeId],
    width: f32,
    buttons: usize,
) -> (f32, f32) {
    let font = TextStyle::Button.resolve(ui.style());
    let padding = 2.0 * ui.spacing().button_padding.x;
    let gap = ui.spacing().item_spacing.x;
    let listed = app
        .snapshot
        .graph
        .nodes()
        .iter()
        .filter(|n| nodes.contains(&n.id));
    let longest = listed.fold(0.0_f32, |longest, node| {
        let name =
            ui.painter()
                .layout_no_wrap(node.name.clone(), font.clone(), Color32::PLACEHOLDER);
        longest.max(name.size().x.ceil() + padding)
    });
    let buttons = buttons as f32 * (BUTTON_WIDTH + gap);
    let name_width = longest.min((width - buttons - gap - MIN_VALUE_WIDTH).max(MIN_VALUE_WIDTH));
    (
        name_width,
        width.max(name_width + gap + MIN_VALUE_WIDTH + buttons),
    )
}

fn outputs(app: &mut PlexureApp, ui: &mut Ui, highlight: &Highlight, width: f32) {
    let gap = ui.spacing().item_spacing.x;
    let nodes = app.snapshot.graph.nodes().iter();
    let rows: Vec<NodeId> = nodes.map(|n| n.id).filter(|&id| listed(app, id)).collect();
    let items: Vec<RowItem> = RowItem::ALL
        .into_iter()
        .filter(|i| app.row_items.contains(i))
        .collect();
    let (name_width, width) = column_widths(app, ui, &rows, width, items.len() + 1);
    for (i, id) in rows.into_iter().enumerate() {
        let node = &app.snapshot.graph.nodes()[id.0];
        let (id, label) = (node.id, node.name.clone());
        let supported = node.has_supported_output();
        let relation = highlight.nodes.get(&id).copied();
        let (row, _) = ui.allocate_exact_size(egui::vec2(width, ROW_HEIGHT), Sense::hover());
        if i % 2 == 1 {
            let stripe = ui.visuals().faint_bg_color;
            ui.painter().rect_filled(row, 0.0, stripe);
        }
        let columns = |left: f32, right: f32| Rect::from_x_y_ranges(left..=right, row.y_range());
        let more = columns(row.right() - BUTTON_WIDTH, row.right());
        // Right to left, after the one for the menu.
        let mut left = more.left();
        let mut slots = Vec::new();
        for &item in items.iter().rev() {
            slots.push((item, columns(left - gap - BUTTON_WIDTH, left - gap)));
            left -= gap + BUTTON_WIDTH;
        }
        let named = columns(row.left(), row.left() + name_width);
        let text = columns(named.right() + gap, left - gap);
        let doc = node.doc.clone();
        let faded = app.faded(id, app.panel_context()).is_some();
        let fade = |ui: &mut Ui| {
            if faded {
                ui.multiply_opacity(crate::disabled::DISABLED_OPACITY);
            }
        };
        cell(ui, (id.0, "name"), named, |ui| {
            fade(ui);
            let named = name(app, ui, &label, relation, !supported, Selection::Node(id));
            if let Some(doc) = &doc {
                help::tooltip(app, &named, &label, None, doc);
            }
        });
        cell(ui, (id.0, "value"), text, |ui| {
            fade(ui);
            literal(app, ui, id);
        });
        for (item, rect) in slots {
            cell(ui, (id.0, "item", item), rect, |ui| {
                row_item(app, ui, id, item, text.width());
            });
        }
        cell(ui, (id.0, "more"), more, |ui| details_button(app, ui, id));
        if let Some(NodeState::Done { run, output, .. }) = shown_state(app, id) {
            let run = *run;
            let entries: Vec<_> = output.plugin.clone().into_iter().collect();
            for (plugin, entry) in entries {
                ui.scope(|ui| {
                    ui.set_max_width(width);
                    app.with_plugin(&plugin, |host, p| p.output(host, ui, &label, run, &entry));
                });
            }
        }
        if app.debugged_in(app.panel_context(), &label) {
            debug_entry(app, ui, id, width);
        }
    }
}

/// What a node keeps its results in, as it is in effect: nothing while debug
/// display is on, and no database where persistence is off.
pub(crate) fn keeping(app: &PlexureApp, id: NodeId) -> (bool, bool) {
    let Some(node) = app.snapshot.graph.node(id) else {
        return (false, false);
    };
    if app.debugged_in(app.panel_context(), &node.name) {
        return (false, false);
    }
    let database = node.storage.persist && !app.snapshot.storing.disabled.contains_key(&id);
    (node.storage.cache, database)
}

/// A button or icon of a row.
fn row_item(app: &mut PlexureApp, ui: &mut Ui, id: NodeId, item: RowItem, width: f32) {
    match item {
        RowItem::Show => show_result_button(app, ui, id, width),
        RowItem::Recompute => recompute_button(app, ui, id, true),
        RowItem::Stored => stored_button(app, ui, id, true),
        RowItem::Clear => clear_button(app, ui, id, true),
        RowItem::Debug => debug_button(app, ui, id, true),
        RowItem::Cache | RowItem::Database => {
            let (cache, database) = keeping(app, id);
            let (on, icon, label, hint) = if item == RowItem::Cache {
                (
                    cache,
                    icons::CACHE,
                    "cached",
                    "Results are cached in memory",
                )
            } else {
                (
                    database,
                    icons::DATABASE,
                    "in the database",
                    "Results are kept in the database",
                )
            };
            if on {
                let name = app
                    .snapshot
                    .graph
                    .node(id)
                    .map_or("?", |n| &n.name)
                    .to_owned();
                let response = ui.label(icon);
                response.widget_info(|| {
                    egui::WidgetInfo::labeled(egui::Role::Label, true, format!("{name}: {label}"))
                });
                let origin = origin_text(app, id).map(|o| format!(" (shown: {o})"));
                response.on_hover_text(format!("{hint}{}", origin.unwrap_or_default()));
            }
        }
    }
}

/// A part of a row of the output table, cutting off what does not fit.
fn cell(
    ui: &mut Ui,
    salt: impl std::hash::Hash + std::fmt::Debug,
    rect: Rect,
    add: impl FnOnce(&mut Ui),
) {
    let builder = UiBuilder::new()
        .id_salt(salt)
        .max_rect(rect)
        .layout(Layout::left_to_right(Align::Center));
    let mut cell = ui.new_child(builder);
    // With room for the outline of a button which fills its column.
    cell.shrink_clip_rect(rect.expand(2.0));
    cell.style_mut().wrap_mode = Some(TextWrapMode::Truncate);
    add(&mut cell);
}

/// The button opening the menu of a node, in the warning color if the menu has
/// warnings.
fn details_button(app: &mut PlexureApp, ui: &mut Ui, id: NodeId) {
    let Some(node) = app.snapshot.graph.node(id) else {
        return;
    };
    let warned = !warnings(app, id).is_empty();
    let mut label = format!("details of {}", node.name);
    let mut text = RichText::new(icons::MORE);
    let mut hint = "Details and actions";
    let color = ui.visuals().warn_fg_color;
    if warned {
        label.push_str(", with warnings");
        text = text.color(color).strong();
        hint = "Warnings, details and actions";
    }
    let mut button = egui::Button::new(text).small();
    // Dots alone are too small to carry a color.
    if warned {
        button = button.stroke(Stroke::new(1.5, color));
    }
    let config = MenuConfig::new().close_behavior(PopupCloseBehavior::CloseOnClickOutside);
    let (button, _) = MenuButton::from_button(button)
        .config(config)
        .ui(ui, |ui| details(app, ui, id));
    button.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &label));
    button.on_hover_text(hint);
}

/// The menu of a node: warnings, its type, what is known about its result, and
/// what can be done with it.
fn details(app: &mut PlexureApp, ui: &mut Ui, id: NodeId) {
    let Some(node) = app.snapshot.graph.node(id) else {
        return;
    };
    let returns = node.returns.clone();
    ui.set_max_width(320.0);
    // Not justified as the entries of menus are, which would spread out the
    // letters of a long path.
    ui.vertical(|ui| {
        for warning in warnings(app, id) {
            ui.horizontal(|ui| {
                warning_symbol(ui);
                ui.add(egui::Label::new(warning).wrap());
            });
        }
        ui.add(egui::Label::new(format!("Type: {returns}")).wrap());
        // The row has only the button which shows more of such a result.
        if shows_more(app, id) {
            let text = first_line(&output_text_in(app, id, app.panel_context()));
            ui.add(egui::Label::new(format!("Result: {text}")).wrap());
        }
        if let Some(info) = results_info(app, id) {
            ui.add(egui::Label::new(info).wrap());
        }
    });
    // What the row does not have.
    let items = app.row_items.clone();
    let has = |item| items.contains(&item);
    ui.separator();
    if !has(RowItem::Show) {
        ui.horizontal(|ui| show_result_button(app, ui, id, 320.0));
    }
    if !has(RowItem::Recompute) {
        recompute_button(app, ui, id, false);
    }
    if !has(RowItem::Clear) {
        clear_button(app, ui, id, false);
    }
    if !has(RowItem::Stored) {
        stored_button(app, ui, id, false);
    }
    note_button(app, ui, id);
    job_button(app, ui, id);
    disable_button(app, ui, id);
    if !has(RowItem::Debug) {
        ui.separator();
        debug_button(app, ui, id, false);
    }
}

/// Whether the result of a node is shown by a button rather than as text.
fn shows_more(app: &PlexureApp, id: NodeId) -> bool {
    let supported = app
        .snapshot
        .graph
        .node(id)
        .is_some_and(|n| n.has_supported_output());
    matches!(
        shown_state(app, id),
        Some(NodeState::Done { output, .. })
            if supported && (output.table.is_some() || output.image.is_some() || output.tree)
    )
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
    let Some(NodeState::Done { origin, .. }) = shown_state(app, id) else {
        return None;
    };
    node.storage.any().then_some(match origin {
        Origin::Computed => "computed",
        Origin::Cache => "cache",
        Origin::Database => "database",
    })
}

/// An entry of a node's menu, named after what it does to the node. Choosing it
/// closes the menu.
fn menu_entry(ui: &mut Ui, enabled: bool, button: egui::Button, name: &str, hint: &str) -> bool {
    let response = ui.add_enabled(enabled, button);
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, enabled, name));
    let clicked = response.on_hover_text(hint).clicked();
    if clicked {
        // A no-op in a row, which has no menu to close.
        ui.close();
    }
    clicked
}

/// The button of an entry of the menu of a node, which in a row is only the icon.
fn entry_button(compact: bool, icon: &str, text: &str) -> egui::Button<'static> {
    if compact {
        egui::Button::new(icon.to_owned())
    } else {
        egui::Button::new(format!("{icon} {text}"))
    }
}

/// `button` in the warning color: there is a reason to press it.
pub(crate) fn highlighted(ui: &Ui, button: egui::Button<'static>) -> egui::Button<'static> {
    let color = ui.visuals().warn_fg_color;
    button
        .fill(crate::highlight::tint(color))
        .stroke(Stroke::new(1.5, color))
}

fn recompute_button(app: &mut PlexureApp, ui: &mut Ui, id: NodeId, compact: bool) {
    let Some(node) = app.snapshot.graph.node(id) else {
        return;
    };
    let label = format!("recompute {}", node.name);
    // Without values, or for what is computed elsewhere, there is nothing to do.
    let computable = !matches!(
        shown_state(app, id),
        None | Some(
            NodeState::Waiting
                | NodeState::Browser
                | NodeState::Idle
                | NodeState::Disabled { .. }
        )
    );
    let mut button = entry_button(compact, icons::RECOMPUTE, "Recompute");
    let mut hint =
        "Recompute: this node and what depends on it, without using stored results".to_owned();
    if let Some(why) = app.outdated_in(id, app.panel_context()) {
        button = highlighted(ui, button);
        hint = why;
    }
    let clicked = menu_entry(ui, computable && app.can_compute(id), button, &label, &hint);
    let context = panel_context(app);
    if clicked && let Some(backend) = &mut app.backend {
        backend.send(ui.ctx(), UiAction::Recompute { node: id, context });
        ui.ctx().request_repaint();
    }
}

/// Where the database has results which can be seen as a table, the entry
/// showing them.
fn stored_button(app: &mut PlexureApp, ui: &mut Ui, id: NodeId, compact: bool) {
    let stored = app.snapshot.storing.tables.contains_key(&id);
    let Some(node) = app.snapshot.graph.node(id).filter(|_| stored) else {
        return;
    };
    let target = Target::stored(&node.name);
    let open = app.tables.get(&target).is_some_and(|t| t.open);
    let label = format!("show stored results of {}", node.name);
    let button = entry_button(compact, icons::STORED, "Show stored results").selected(open);
    let hint = "Show the results in the database as a table";
    // Closing it needs no session.
    if menu_entry(ui, open || app.connected(), button, &label, hint) {
        toggle_stored(app, id);
    }
}

/// Opens the stored results of a node as a table, or closes it.
pub(crate) fn toggle_stored(app: &mut PlexureApp, id: NodeId) {
    let Some(node) = app.snapshot.graph.node(id) else {
        return;
    };
    let target = Target::stored(&node.name);
    let open = app.tables.get(&target).is_some_and(|t| t.open);
    if open || app.connected() {
        app.requests.push(Request::new(Tab::Table(target), false));
    }
}

/// "Add note…", for nodes with a result: see [`crate::journal_view`].
fn note_button(app: &mut PlexureApp, ui: &mut Ui, id: NodeId) {
    let Some(name) = app.snapshot.graph.node(id).map(|n| n.name.clone()) else {
        return;
    };
    let done = matches!(shown_state(app, id), Some(NodeState::Done { .. }));
    let clicked = menu_entry(
        ui,
        done && app.connected(),
        egui::Button::new(format!("{} Add note…", icons::NOTE)),
        &format!("add note on {name}"),
        "Write a note on this result into the journal, with the values it has",
    );
    if clicked {
        let context = app.panel_context();
        app.add_note(id, context);
        ui.ctx().request_repaint();
    }
}

/// "Job…", for nodes which keep results: opens the editor of a job of it.
fn job_button(app: &mut PlexureApp, ui: &mut Ui, id: NodeId) {
    let node = app.snapshot.graph.node(id).filter(|n| n.storage.any());
    let Some(name) = node.map(|n| n.name.clone()) else {
        return;
    };
    let clicked = menu_entry(
        ui,
        app.connected(),
        egui::Button::new(format!("{} Job…", icons::JOB)),
        &format!("job {name}"),
        "Compute it for many values of its parameters, in the background",
    );
    if clicked {
        crate::jobs_view::job_node(app, &name);
    }
}

/// "Disable" or "Enable", see [`crate::disabled`].
fn disable_button(app: &mut PlexureApp, ui: &mut Ui, id: NodeId) {
    let Some(node) = app.snapshot.graph.node(id) else {
        return;
    };
    let name = node.name.clone();
    let switch = app.switch_of(id);
    let label = format!("{} {name}", switch.text().to_lowercase());
    let clicked = menu_entry(
        ui,
        switch.enabled,
        egui::Button::new(format!("{} {}", icons::DISABLE, switch.text())),
        &label,
        switch.hint(),
    );
    if clicked {
        app.switch_node(ui.ctx(), id);
    }
}

/// "Clear", where results are stored.
fn clear_button(app: &mut PlexureApp, ui: &mut Ui, id: NodeId, compact: bool) {
    let graph = &app.snapshot.graph;
    let node = graph.node(id).filter(|_| graph.keeps_results(id));
    let Some(label) = node.map(|n| format!("clear {}", n.name)) else {
        return;
    };
    let hint = if app.snapshot.storing.resettable.contains_key(&id) {
        "Clear: delete the table of this node which no longer fits and start a new \
         one, and remove the stored results of what depends on it"
    } else {
        "Clear: remove the stored results of this node and what depends on it"
    };
    let clicked = menu_entry(
        ui,
        app.connected(),
        entry_button(compact, icons::CLEAR, "Clear stored results"),
        &label,
        hint,
    );
    if clicked {
        app.confirm_clear = Some(id);
        ui.ctx().request_repaint();
    }
}

/// What there is to know about how the database keeps a `persist` node's results.
pub(crate) fn database_info(app: &PlexureApp, id: NodeId) -> Option<String> {
    let graph = &app.snapshot.graph;
    let node = graph.node(id).filter(|n| n.storage.persist)?;
    let version = node.storage.version.as_deref().unwrap_or_default();
    if version == plexure_core::database::AUTO_VERSION {
        return Some(
            "Results are kept in the database, by the code of this node and of everything \
             upstream."
                .to_owned(),
        );
    }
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
    let mut lines: Vec<String> = origin_text(app, id)
        .map(str::to_owned)
        .into_iter()
        .collect();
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

/// The warnings about a node and its result.
fn warnings(app: &PlexureApp, id: NodeId) -> Vec<String> {
    let mut warnings = Vec::new();
    let Some(node) = app.snapshot.graph.node(id) else {
        return warnings;
    };
    // About the database, whatever the state of the node.
    if let Some(why) = app.snapshot.storing.disabled.get(&id) {
        let mut warning = format!("Results are not kept in the database: {why}");
        if let Some(&rows) = app.snapshot.storing.resettable.get(&id) {
            warning += &format!(
                ". Clear its stored results to start a new table (this deletes its {}).",
                crate::clear_dialog::rows_text(rows)
            );
        }
        warnings.push(warning);
    }
    warnings.extend(app.snapshot.storing.warnings.get(&id).cloned());
    warnings.extend(app.outdated_in(id, app.panel_context()));
    if app.debugged_in(app.panel_context(), &node.name) && node.storage.any() {
        warnings.push(
            "Debug display is on: the results of this node are neither taken from \
             the cache or the database, nor kept there."
                .to_owned(),
        );
    }
    if let Some(NodeState::Done { output, .. }) = shown_state(app, id)
        && node.has_supported_output()
    {
        if output.mismatch {
            warnings.push(format!(
                "The type is not as expected: the node is annotated to return \
                 {}, but returned {}.",
                node.returns, output.ty
            ));
        }
        if let Some(error) = &output.image_error {
            warnings.push(format!("Cannot show this as an image: {error}"));
        }
        for (name, entry) in &output.plugin {
            if let Some(plugin) = app.plugins.iter().find(|p| p.name() == name) {
                warnings.extend(plugin.warning(entry));
            }
        }
    }
    warnings
}

/// The value of a node as text, or why there is none. Nothing for a result
/// which is only shown in a tab.
fn literal(app: &mut PlexureApp, ui: &mut Ui, id: NodeId) {
    if stoppable(app, id) && has_tab_button(app, id) {
        // At the end of the room for the value.
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            cancel_button(app, ui, id);
            ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                computed(app, ui, id);
            });
        });
        return;
    }
    // Another node asks for a call of this one with other values: the row
    // keeps showing its own, and can give the confirmation.
    let own = call_elsewhere(app, id).filter(|call| call.node == id);
    if let Some(call) = own {
        let consumer = call.consumer.and_then(|c| app.snapshot.graph.node(c));
        let name = app.snapshot.graph.node(id).map_or("?", |n| &n.name);
        let label = format!(
            "confirm {name} for {}",
            consumer.map_or("?", |n| &n.name)
        );
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            confirm_button(app, ui, &call, label);
            ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                computed(app, ui, id);
            });
        });
        return;
    }
    computed(app, ui, id);
}

/// A call waiting in the scope the rows show which the row of `id` can confirm,
/// other than that the node itself is shown to wait for: one of `id` asked for
/// by an input overriding parameters, or one which such an input of `id` asks
/// for.
fn call_elsewhere(app: &PlexureApp, id: NodeId) -> Option<Confirmation> {
    let context = app.panel_address();
    let shown = shown_state(app, id);
    let calls = app.snapshot.confirmations.iter();
    calls
        .filter(|call| call.context == context && call.consumer.is_some())
        .find(|call| {
            let own = NodeState::Blocked {
                node: id,
                run: call.run,
            };
            (call.node == id || call.consumer == Some(id)) && shown != Some(&own)
        })
        .cloned()
}

/// The button confirming a call asked for by an input overriding parameters.
fn confirm_button(app: &mut PlexureApp, ui: &mut Ui, call: &Confirmation, label: String) {
    let graph = &app.snapshot.graph;
    let name = |id| graph.node(id).map_or("?", |n| &n.name);
    let values: Vec<String> = call
        .overridden
        .iter()
        .map(|p| format!("{}={}", p.name, p.value.as_deref().unwrap_or("unset")))
        .collect();
    let hint = format!(
        "Confirm: run `{}` with {} for `{}`",
        name(call.node),
        values.join(", "),
        call.consumer.map_or("?", name),
    );
    let button = ui.add_enabled(app.reaches(call.run), egui::Button::new(icons::CONFIRM));
    button.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &label));
    if button.on_hover_text(hint).clicked()
        && let Some(backend) = &mut app.backend
    {
        let action = UiAction::Confirm {
            run: call.run,
            context: call.context,
        };
        backend.send(ui.ctx(), action);
        ui.ctx().request_repaint();
    }
}

fn computed(app: &PlexureApp, ui: &mut Ui, id: NodeId) {
    if matches!(
        shown_state(app, id),
        Some(NodeState::Pending | NodeState::Running { .. })
    ) {
        spinner(ui);
    }
    if let Some(progress) = current_run(app, id).and_then(|run| run.progress) {
        progress_bar(ui, &progress, since(app, ui), ui.available_width());
        return;
    }
    if !shows_more(app, id) {
        value(app, ui, id);
    }
}

/// The run computing the current result of a node, if one is.
fn current_run(app: &PlexureApp, id: NodeId) -> Option<&Run> {
    let Some(NodeState::Running { run }) = shown_state(app, id) else {
        return None;
    };
    app.snapshot.running.iter().find(|r| r.id == *run)
}

/// Whether the column of buttons of a running node has the one of its tab, so
/// that others go elsewhere.
fn has_tab_button(app: &PlexureApp, id: NodeId) -> bool {
    let node = app.snapshot.graph.node(id);
    node.is_some_and(|n| n.lazy && n.view.is_some())
}

/// The button in the output table asking the run of a node to stop.
fn cancel_button(app: &mut PlexureApp, ui: &mut Ui, id: NodeId) {
    let Some(node) = app.snapshot.graph.node(id) else {
        return;
    };
    let label = format!("cancel {}", node.name);
    let Some((run, cancelling)) = current_run(app, id).map(|r| (r.id, r.cancelling)) else {
        return;
    };
    let enabled = !cancelling && app.reaches(run);
    let button = ui.add_enabled(enabled, egui::Button::new(icons::CANCEL));
    button.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, enabled, &label));
    let button = button.on_disabled_hover_text("Cancelling…");
    if button
        .on_hover_text("Cancel: ask the node to stop")
        .clicked()
        && let Some(backend) = &mut app.backend
    {
        backend.send(ui.ctx(), UiAction::Cancel { run });
        ui.ctx().request_repaint();
    }
}

/// Whether the current run of a node can be, or was, asked to stop.
fn stoppable(app: &PlexureApp, id: NodeId) -> bool {
    current_run(app, id).is_some_and(|r| r.cancellable || r.cancelling)
}

/// The button which shows the result of a node in a tab: for what is not shown
/// as text, and for text which does not fit in `width`.
fn show_result_button(app: &mut PlexureApp, ui: &mut Ui, id: NodeId, width: f32) {
    let Some(node) = app.snapshot.graph.node(id) else {
        return;
    };
    let (name, supported) = (node.name.clone(), node.has_supported_output());
    if stoppable(app, id) && !has_tab_button(app, id) {
        return cancel_button(app, ui, id);
    }
    if matches!(shown_state(app, id), Some(NodeState::Cancelled { node }) if *node == id) {
        return run_again_button(app, ui, id, &name);
    }
    // Also of a node waiting for a call which an input of it asks for by
    // overriding parameters: there is no row of that call's own.
    let asked_for = call_elsewhere(app, id).filter(|call| call.consumer == Some(id));
    if let Some(call) = asked_for {
        return confirm_button(app, ui, &call, format!("confirm {name}"));
    }
    if let Some(&NodeState::Blocked { node, run }) = shown_state(app, id)
        && node == id
    {
        let context = panel_context(app);
        let button = ui.add_enabled(app.reaches(run), egui::Button::new(icons::CONFIRM));
        button.widget_info(|| {
            egui::WidgetInfo::labeled(egui::Role::Button, true, format!("confirm {name}"))
        });
        if button.on_hover_text("Confirm: run this node").clicked()
            && let Some(backend) = &mut app.backend
        {
            backend.send(ui.ctx(), UiAction::Confirm { run, context });
            ui.ctx().request_repaint();
        }
        return;
    }
    /// What is shown of a result.
    enum Shown {
        Plugin(String, serde_json::Value),
        Table,
        Image(bool),
        Tree,
        Text,
    }
    let shown = match shown_state(app, id) {
        Some(NodeState::Done { output, .. }) if supported => {
            if let Some((plugin, entry)) = output.plugin.iter().next() {
                Shown::Plugin(plugin.clone(), entry.clone())
            } else if output.table.is_some() {
                Shown::Table
            } else if let Some(image) = &output.image {
                Shown::Image(image.figure)
            } else if output.tree {
                Shown::Tree
            } else {
                Shown::Text
            }
        }
        // What is to be computed once asked for.
        Some(NodeState::Idle | NodeState::Pending | NodeState::Running { .. })
            if app.snapshot.graph.node(id).is_some_and(|n| n.lazy) =>
        {
            return lazy_button(app, ui, id, &name);
        }
        _ => return,
    };
    match shown {
        // With an error too: the tab says what is wrong with the description.
        Shown::Plugin(plugin, entry) => {
            app.with_plugin(&plugin, |host, p| p.button(host, ui, &name, Some(&entry)));
        }
        Shown::Table => scoped_table_button(app, ui, &name),
        Shown::Image(figure) => scoped_image_button(app, ui, &name, figure),
        Shown::Tree => value_button(app, ui, name, "value"),
        Shown::Text => {
            let text = output_text_in(app, id, app.panel_context());
            let short = first_line(&text);
            let cut = short != text || {
                let font = TextStyle::Body.resolve(ui.style());
                let galley = ui
                    .painter()
                    .layout_no_wrap(short, font, Color32::PLACEHOLDER);
                galley.size().x > width
            };
            if cut {
                value_button(app, ui, name, "text");
            }
        }
    }
}

/// The button showing the data frame of node `name` in a tab of the inputs'
/// scope.
fn scoped_table_button(app: &mut PlexureApp, ui: &mut Ui, name: &str) {
    scoped_target_table(app, ui, Target::result(name));
}

/// Likewise for what is inside a result.
fn scoped_target_table(app: &mut PlexureApp, ui: &mut Ui, target: Target) {
    let Tab::Table(target) = app.following_tab(Tab::Table(target)) else {
        return;
    };
    let open = app.tables.get(&target).is_some_and(|t| t.open);
    table_button(ui, open, &mut app.requests, &mut app.table_buttons, target);
}

/// Likewise for images and plots.
fn scoped_image_button(app: &mut PlexureApp, ui: &mut Ui, name: &str, figure: bool) {
    scoped_target_image(app, ui, Target::result(name), figure);
}

/// Likewise for what is inside a result.
fn scoped_target_image(app: &mut PlexureApp, ui: &mut Ui, target: Target, figure: bool) {
    let Tab::Image(target) = app.following_tab(Tab::Image(target)) else {
        return;
    };
    let open = app.images.get(&target).is_some_and(|i| i.open);
    let buttons = &mut app.image_buttons;
    image_button(ui, open, &mut app.requests, buttons, target, figure);
}

/// The button of a lazy node whose result is not there: the tab which will show
/// it, going by its annotation, or else computing it.
fn lazy_button(app: &mut PlexureApp, ui: &mut Ui, id: NodeId, name: &str) {
    let Some(node) = app.snapshot.graph.node(id) else {
        return;
    };
    match node.view {
        Some(ViewKind::Table) => scoped_table_button(app, ui, name),
        Some(view @ (ViewKind::Image | ViewKind::Plot)) => {
            scoped_image_button(app, ui, name, view == ViewKind::Plot);
        }
        Some(ViewKind::Value) => value_button(app, ui, name.to_owned(), "value"),
        Some(ViewKind::Plugin(plugin)) => {
            app.with_plugin(plugin.as_str(), |host, p| p.button(host, ui, name, None));
        }
        None => {
            if !matches!(shown_state(app, id), Some(NodeState::Idle)) {
                return;
            }
            let context = panel_context(app);
            let button = ui.add_enabled(app.can_compute(id), egui::Button::new(icons::RUN));
            button.widget_info(|| {
                egui::WidgetInfo::labeled(egui::Role::Button, true, format!("compute {name}"))
            });
            if button.on_hover_text("Compute").clicked()
                && let Some(backend) = &mut app.backend
            {
                backend.send(ui.ctx(), UiAction::Resume { node: id, context });
                ui.ctx().request_repaint();
            }
        }
    }
}

/// Runs a node the user stopped after all.
fn run_again_button(app: &mut PlexureApp, ui: &mut Ui, id: NodeId, name: &str) {
    let button = ui.add_enabled(app.can_compute(id), egui::Button::new(icons::RUN));
    button.widget_info(|| {
        egui::WidgetInfo::labeled(egui::Role::Button, true, format!("run {name} again"))
    });
    let context = panel_context(app);
    if button.on_hover_text("Run again").clicked()
        && let Some(backend) = &mut app.backend
    {
        backend.send(ui.ctx(), UiAction::Resume { node: id, context });
        ui.ctx().request_repaint();
    }
}

/// The seconds since the snapshot was taken.
pub(crate) fn since(app: &PlexureApp, ui: &Ui) -> f64 {
    (ui.input(|i| i.time) - app.received).max(0.0)
}

/// How far a run is: a bar, or only text without a total to be a part of.
pub(crate) fn progress_bar(ui: &mut Ui, progress: &Progress, since: f64, width: f32) {
    let text = progress.describe(since);
    let response = match progress.fraction() {
        Some(fraction) => {
            let bar = egui::ProgressBar::new(fraction as f32)
                .desired_width(width)
                .text(RichText::new(&text).small());
            ui.add(bar)
        }
        None => ui.add(egui::Label::new(&text).truncate()),
    };
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::ProgressIndicator, true, &text));
}

/// The value of a node, or why there is none.
fn value(app: &PlexureApp, ui: &mut Ui, id: NodeId) {
    let text = output_text_in(app, id, app.panel_context());
    let short = first_line(&text);
    let error_color = ui.visuals().error_fg_color;
    let supported = app
        .snapshot
        .graph
        .node(id)
        .is_some_and(|n| n.has_supported_output());
    match shown_state(app, id) {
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
        Some(NodeState::Done { .. }) if supported => {
            let label = egui::Label::new(short).truncate();
            ui.add(label.show_tooltip_when_elided(false))
                .on_hover_text(text);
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
        "text" => icons::OPEN,
        _ => icons::VALUE,
    };
    show_icon_button(ui, buttons, open, icon, what, label)
}

/// [`show_button`] with an icon of its own.
pub(crate) fn show_icon_button(
    ui: &mut Ui,
    buttons: &mut Vec<(String, Rect)>,
    open: bool,
    icon: &str,
    what: &str,
    label: &str,
) -> bool {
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
) -> bool {
    let clicked = show_button(ui, buttons, open, "table", &target.label);
    if clicked {
        requests.push(Request::new(Tab::Table(target), false));
    }
    clicked
}

/// Asks for the tab showing images.
pub(crate) fn image_button(
    ui: &mut Ui,
    open: bool,
    requests: &mut Vec<Request>,
    buttons: &mut Vec<(String, Rect)>,
    target: Target,
    figure: bool,
) -> bool {
    let what = if figure { "plot" } else { "image" };
    let clicked = show_button(ui, buttons, open, what, &target.label);
    if clicked {
        requests.push(Request::new(Tab::Image(target), figure));
    }
    clicked
}

/// Asks for the tab showing a node's structured result, or all of its text;
/// `what` says which.
fn value_button(app: &mut PlexureApp, ui: &mut Ui, node: String, what: &str) {
    let Tab::Value(key) = app.following_tab(Tab::Value((node, 0))) else {
        return;
    };
    let open = app.trees.get(&key).is_some_and(|t| t.open);
    if show_button(ui, &mut app.value_buttons, open, what, &key.0) {
        app.requests.push(Request::new(Tab::Value(key), false));
    }
}

/// Turns debug display on or off for a node in the scope shown (and so below
/// it). Where a scope above has it on, the entry is pressed and disabled, and
/// says which: it is turned off there.
fn debug_button(app: &mut PlexureApp, ui: &mut Ui, id: NodeId, compact: bool) {
    let Some(node) = app.snapshot.graph.node(id) else {
        return;
    };
    let name = node.name.clone();
    let scope = app.selected_scope();
    let from = scope.and_then(|scope| app.debug_from(scope, &name));
    let here = scope.map(|s| s.id);
    let own = from.is_some_and(|from| Some(from.id) == here);
    let above = from.filter(|_| !own).map(|from| from.path.clone());
    let on = from.is_some();
    let label = format!("debug display of {name}");
    let button = entry_button(compact, icons::DEBUG, "Debug display").selected(on);
    if let Some(path) = above {
        let response = ui.add_enabled(false, button);
        response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, false, &label));
        response.on_disabled_hover_text(format!("on in {path}"));
        return;
    }
    let hint = "Keep what this node shows with plexure.display() in this scope and \
                below it, and show it under the node in Nodes. The node runs again \
                there, and while this is on its results are neither cached nor stored";
    // Turning it off needs no session.
    if menu_entry(ui, on || app.can_compute(id), button, &label, hint) {
        app.set_debug(ui.ctx(), &name, !on);
        ui.ctx().request_repaint();
    }
}

/// The key of the tab of everything a node displayed, as a tab like others
/// below the scope shown.
fn debug_tab_button(app: &mut PlexureApp, ui: &mut Ui, node: &str) {
    let Tab::Value(key) = app.following_tab(Tab::Value((crate::value_view::debug_key(node), 0))) else {
        return;
    };
    let open = app.trees.get(&key).is_some_and(|t| t.open);
    let buttons = &mut app.value_buttons;
    if show_icon_button(ui, buttons, open, icons::DEBUG, "displays", node) {
        app.requests.push(Request::new(Tab::Value(key), false));
    }
}

/// The room a row under a node leaves at the left.
const INDENT: f32 = 16.0;

/// Under the row of a node debug display is on for, what it displayed: a row
/// with the button which shows all of it in a tab, then a row per value, with
/// its text and the button of its kind (a table, an image or a plot).
fn debug_entry(app: &mut PlexureApp, ui: &mut Ui, id: NodeId, width: f32) {
    let Some(node) = app.snapshot.graph.node(id) else {
        return;
    };
    let label = node.name.clone();
    let context = app.panel_context();
    let display = app.displays_in(context).get(&id).cloned();
    let gap = ui.spacing().item_spacing.x;
    let room = ui.available_width().min(width);
    let row = |ui: &mut Ui| {
        let (row, _) = ui.allocate_exact_size(egui::vec2(room, ROW_HEIGHT), Sense::hover());
        let columns = |left: f32, right: f32| Rect::from_x_y_ranges(left..=right, row.y_range());
        let show = columns(row.right() - BUTTON_WIDTH, row.right());
        let text = columns(row.left() + INDENT, show.left() - gap);
        (text, show)
    };
    let shown = display.as_ref().filter(|d| d.shown.count > 0);
    let (text, show) = row(ui);
    let title = format!("{} displays ({})", icons::DEBUG, shown.map_or(0, |d| d.shown.count));
    cell(ui, (id.0, "debug title"), text, |ui| {
        ui.label(title);
    });
    cell(ui, (id.0, "debug show"), show, |ui| {
        if display.is_some() {
            debug_tab_button(app, ui, &label);
        }
    });
    let Some(display) = shown else {
        let (text, _) = row(ui);
        let why = match crate::value_view::not_displayed(app, id, context) {
            NotThere::Computing(why) | NotThere::Gone(why) => why,
        };
        cell(ui, (id.0, "debug none"), text, |ui| {
            ui.weak(why);
        });
        return;
    };
    let query = ValueQuery {
        run: display.run,
        path: Vec::new(),
        offset: 0,
    };
    let page = app.values.get(query).as_deref().cloned();
    let page = match page {
        None => {
            let (text, _) = row(ui);
            cell(ui, (id.0, "debug loading"), text, |ui| {
                ui.weak("…");
            });
            return;
        }
        Some(Err(error)) => {
            let (text, _) = row(ui);
            let color = ui.visuals().error_fg_color;
            cell(ui, (id.0, "debug error"), text, |ui| {
                ui.colored_label(color, error);
            });
            return;
        }
        Some(Ok(page)) => page,
    };
    let tab_key = crate::value_view::debug_key(&label);
    for (index, item) in page.children.iter().enumerate() {
        let (text, show) = row(ui);
        let value = first_line(&item.text);
        cell(ui, (id.0, "debug value", index), text, |ui| {
            ui.label(RichText::new(&item.key).monospace().strong());
            let response = ui.add(egui::Label::new(&value).truncate());
            if value != item.text {
                response.on_hover_text(&item.text);
            }
        });
        let target = Target {
            node: tab_key.clone(),
            path: vec![index as u64],
            label: item.label(&tab_key),
            stored: false,
            instance: 0,
        };
        cell(ui, (id.0, "debug button", index), show, |ui| {
            if item.table.is_some() {
                scoped_target_table(app, ui, target);
            } else if let Some(image) = &item.image {
                scoped_target_image(app, ui, target, image.figure);
            }
        });
    }
    if display.shown.dropped > 0 {
        let (text, _) = row(ui);
        let note = format!("(+{} not kept)", display.shown.dropped);
        cell(ui, (id.0, "debug dropped"), text, |ui| {
            ui.weak(note);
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

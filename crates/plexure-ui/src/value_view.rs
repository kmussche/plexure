//! Tabs showing structured results as a tree. The children of a value are only
//! fetched when it is opened, a page at a time (see [`plexure_core::tree`]), and
//! only the rows in view of what is open are drawn (the others, all as high, only
//! take their space), so structures of any size stay responsive.
//!
//! Data frames and images in a tree are shown in tabs of their own, like those
//! that are results themselves; a [`Target`] says which one a tab is about.
//!
//! While a result is computed again, the tree of the one before stays, until all
//! that is open of the new one is there.

use crate::live_view::{first_line, image_button, table_button, warning_symbol};
use crate::persist::pairs;
use crate::scopes::{ScopeId, instance_for, same_result};
use crate::spinner::spinner;
use crate::tab_values::Fixed;
use crate::{PlexureApp, Request, image_view, table_view, updating_overlay};
use egui::collapsing_header::{CollapsingState, paint_default_icon};
use egui::{Id, Rect, RichText, Ui};
use plexure_core::protocol::Output;
use plexure_core::tree::{Path, VALUE_PAGE};
use plexure_core::{ContextId, Item, NodeState, ValueData, ValuePage, ValueQuery};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::rc::Rc;

/// Values this close to the result start out open, if they are small.
const OPEN_DEPTH: usize = 2;
const OPEN_LEN: u64 = 20;

/// What a tab is about: the result of a node, or something inside it.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub(crate) struct Target {
    pub node: String,
    pub path: Path,
    /// How it is called, such as `node['a'][0]`.
    pub label: String,
    /// The stored results of the node instead, as a table.
    #[serde(default)]
    pub stored: bool,
    /// Tells tabs of the same thing apart (see "Duplicate tab"): 0 is the one
    /// the buttons of the outputs open.
    #[serde(default)]
    pub instance: u32,
}

impl Target {
    /// The result itself.
    pub fn result(node: &str) -> Self {
        Self {
            node: node.to_owned(),
            path: Path::new(),
            label: node.to_owned(),
            stored: false,
            instance: 0,
        }
    }

    /// What the database has of the node.
    pub fn stored(node: &str) -> Self {
        Self {
            label: format!("{node} (stored)"),
            stored: true,
            ..Self::result(node)
        }
    }
}

/// What a tree tab is about: a node, or what it displayed (see [`debug_key`]), and
/// which tab of it, like [`Target::instance`].
pub(crate) type TreeKey = (String, u32);

/// What the key of a tab, and the node of a target, start with when they are about
/// what a node displayed rather than its result. No node name has a colon.
const DEBUG: &str = "debug:";

/// The key of the tab of what `node` displayed.
pub(crate) fn debug_key(node: &str) -> String {
    format!("{DEBUG}{node}")
}

/// The name of the node a key, or the node of a target, is about, and whether it
/// is about what the node displayed.
pub(crate) fn split_key(key: &str) -> (&str, bool) {
    match key.strip_prefix(DEBUG) {
        Some(node) => (node, true),
        None => (key, false),
    }
}

type Answer = Rc<Result<ValuePage, String>>;

/// The parts of structured results received so far.
#[derive(Debug, Default)]
pub(crate) struct Values {
    /// By query; `None` while there is no answer.
    cache: HashMap<ValueQuery, Option<Answer>>,
    /// Asked for while drawing, to be requested.
    wanted: Vec<ValueQuery>,
}

impl Values {
    /// The answer to `query`, if it is there; else it will be asked for.
    pub fn get(&mut self, query: ValueQuery) -> Option<Answer> {
        match self.cache.get(&query) {
            Some(answer) => answer.clone(),
            None => {
                self.cache.insert(query.clone(), None);
                self.wanted.push(query);
                None
            }
        }
    }

    /// The answer to `query`, if it is there, without asking for it.
    fn peek(&self, query: &ValueQuery) -> Option<Answer> {
        self.cache.get(query).cloned().flatten()
    }

    /// What has to be requested.
    pub fn take_wanted(&mut self) -> Vec<ValueQuery> {
        std::mem::take(&mut self.wanted)
    }

    pub fn receive(&mut self, data: ValueData) {
        if let Some(entry) = self.cache.get_mut(&data.query) {
            *entry = Some(Rc::new(data.page));
        }
    }

    /// Drops what belongs to results that are gone.
    pub fn retain_runs(&mut self, runs: &HashSet<u64>) {
        self.cache.retain(|query, _| runs.contains(&query.run));
    }

    /// So that it is asked for again when next wanted.
    pub fn forget(&mut self, query: &ValueQuery) {
        self.cache.remove(query);
    }

    pub fn forget_unanswered(&mut self) {
        self.cache.retain(|_, answer| answer.is_some());
    }

    pub fn clear(&mut self) {
        self.cache.clear();
    }
}

/// How the tree of one node is viewed.
#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct ValueView {
    pub open: bool,
    /// How many pages of children are shown, where more than one.
    #[serde(with = "pairs")]
    pages: BTreeMap<Path, u64>,
    /// Which values were opened or closed, against how they start out.
    #[serde(with = "pairs")]
    toggled: BTreeMap<Path, bool>,
    /// The run whose result was drawn last.
    #[serde(skip)]
    pub run: Option<u64>,
    /// The text drawn last, of a result which is not a tree.
    #[serde(skip)]
    pub text: Option<String>,
    /// The width of the widest row drawn of that result, kept so that scrolling
    /// does not change how far one can scroll sideways.
    #[serde(skip)]
    width: f32,
    #[serde(skip)]
    shown: Option<ShownValue>,
    /// The scope the tab is pinned to, and its title.
    pub fixed: Fixed,
}

impl ValueView {
    pub(crate) fn shown(&self) -> Option<&ShownValue> {
        self.shown.as_ref()
    }

    /// Before drawing a frame, in which it may not be drawn.
    pub(crate) fn forget_shown(&mut self) {
        self.shown = None;
    }

    /// Whether the value at `path`, `depth` below the result with `len` children,
    /// is open.
    fn is_open(&self, path: &Path, depth: usize, len: u64) -> bool {
        let default = default_open(depth, len);
        self.toggled.get(path).copied().unwrap_or(default)
    }
}

fn default_open(depth: usize, len: u64) -> bool {
    depth <= OPEN_DEPTH && len <= OPEN_LEN
}

/// Whether all that is open of the tree of `run` is there, asking for what is not.
fn complete(values: &mut Values, view: &ValueView, run: u64) -> bool {
    let query = ValueQuery {
        run,
        path: Path::new(),
        offset: 0,
    };
    match values.get(query).as_deref() {
        None => false,
        Some(Err(_)) => true,
        Some(Ok(page)) => {
            let len = page.item.len.unwrap_or(0);
            children_complete(values, view, run, &Path::new(), len, 1)
        }
    }
}

fn children_complete(
    values: &mut Values,
    view: &ValueView,
    run: u64,
    path: &Path,
    len: u64,
    depth: usize,
) -> bool {
    if len == 0 {
        return true;
    }
    let mut all = true;
    for page in 0..view.pages.get(path).copied().unwrap_or(1) {
        let offset = page * VALUE_PAGE;
        let query = ValueQuery {
            run,
            path: path.clone(),
            offset,
        };
        match values.get(query).as_deref() {
            None => all = false,
            Some(Err(_)) => {}
            Some(Ok(answer)) => {
                for (i, item) in (offset..).zip(&answer.children) {
                    let Some(len) = item.len else {
                        continue;
                    };
                    let mut child = path.clone();
                    child.push(i);
                    if view.is_open(&child, depth, len) {
                        all &= children_complete(values, view, run, &child, len, depth + 1);
                    }
                }
            }
        }
    }
    all
}

/// What a tree tab showed last frame.
#[derive(Clone, Debug)]
pub struct ShownValue {
    pub node: String,
    /// The rows drawn, as `label: text`.
    pub rows: Vec<String>,
    /// Where the names of values that can be opened or closed were drawn, by label.
    pub toggles: Vec<(String, Rect)>,
}

/// The state of the run `node` last finished, in the root.
pub(crate) fn done<'a>(app: &'a PlexureApp, node: &str) -> Option<(u64, &'a Output)> {
    done_in(app, node, None)
}

/// The same in a context of the app, `None` for the root.
pub(crate) fn done_in<'a>(
    app: &'a PlexureApp,
    node: &str,
    context: Option<ContextId>,
) -> Option<(u64, &'a Output)> {
    let id = app
        .snapshot
        .graph
        .nodes()
        .iter()
        .find(|n| n.name == node)?
        .id;
    match app.state_in(id, context) {
        Some(NodeState::Done { run, output, .. }) => Some((*run, output)),
        _ => None,
    }
}

/// Why a tab has no value to show, as text.
pub enum NotThere {
    /// It is being computed, or on its way.
    Computing(String),
    Gone(String),
}

/// Why `node` has no result, in the root.
pub(crate) fn not_done(app: &PlexureApp, id: plexure_core::NodeId) -> NotThere {
    not_done_in(app, id, None)
}

/// The same in a context of the app, `None` for the root.
pub(crate) fn not_done_in(
    app: &PlexureApp,
    id: plexure_core::NodeId,
    context: Option<ContextId>,
) -> NotThere {
    let text = crate::live_view::output_text_in(app, id, context);
    match app.state_in(id, context) {
        // The previous result stays until the call is confirmed and over.
        // As is a lazy one which was just opened.
        Some(
            NodeState::Pending
            | NodeState::Running { .. }
            | NodeState::Blocked { .. }
            | NodeState::Idle
            | NodeState::Disabled { .. },
        ) => NotThere::Computing(text),
        _ => NotThere::Gone(text),
    }
}

/// Why `node` has nothing displayed to show.
pub(crate) fn not_displayed(
    app: &PlexureApp,
    id: plexure_core::NodeId,
    context: Option<ContextId>,
) -> NotThere {
    let name = app.snapshot.graph.node(id).map_or("", |n| n.name.as_str());
    if !app.debugged_in(context, name) {
        return NotThere::Gone("Debug display is off for this node here.".into());
    }
    match app.state_in(id, context) {
        Some(
            NodeState::Pending
            | NodeState::Running { .. }
            | NodeState::Blocked { .. }
            | NodeState::Idle
            | NodeState::Waiting,
        ) => NotThere::Computing("Waiting for the node to run…".into()),
        Some(NodeState::Disabled { .. }) => NotThere::Computing("The node is disabled.".into()),
        _ => NotThere::Gone("The node has not displayed anything.".into()),
    }
}

/// The title of the tab with `key`, with its icon.
pub(crate) fn title(app: &PlexureApp, key: &TreeKey) -> String {
    let (node, debug) = split_key(&key.0);
    if debug {
        return format!("{} {node} displays", crate::icons::DEBUG);
    }
    let view = app.trees.get(key);
    let context = view.and_then(|v| v.fixed.context());
    let text = done_in(app, node, context).map_or_else(
        || view.is_some_and(|t| t.text.is_some()),
        |(_, output)| !output.tree,
    );
    let icon = if text {
        crate::icons::OPEN
    } else {
        crate::icons::VALUE
    };
    format!("{icon} {node}")
}

/// The value a tab is about, once it is there, as context `context` of the app
/// has it (`None` for the root): the run it belongs to and, for a value inside
/// the result, what the tree says about it.
pub(crate) fn target_item(
    app: &mut PlexureApp,
    target: &Target,
    context: Option<ContextId>,
) -> Result<(u64, Item), NotThere> {
    let gone = |why: &str| NotThere::Gone(why.to_owned());
    let (name, debug) = split_key(&target.node);
    let id = app
        .snapshot
        .graph
        .nodes()
        .iter()
        .find(|n| n.name == name)
        .map(|n| n.id)
        .ok_or_else(|| gone("no such node"))?;
    if target.stored {
        let storing = &app.snapshot.storing;
        let Some(stored) = storing.tables.get(&id) else {
            let why = storing.disabled.get(&id).map_or_else(
                || "there are no stored results to show".to_owned(),
                |why| format!("results are not kept in the database: {why}"),
            );
            return Err(NotThere::Gone(why));
        };
        let info = stored.info.clone().map_err(NotThere::Gone)?;
        let item = Item {
            table: Some(info),
            ..Item::default()
        };
        return Ok((stored.revision, item));
    }
    let run = if debug {
        let Some(display) = app.displays_in(context).get(&id) else {
            return Err(not_displayed(app, id, context));
        };
        display.run
    } else {
        let Some((run, output)) = done_in(app, name, context) else {
            return Err(not_done_in(app, id, context));
        };
        if target.path.is_empty() {
            let item = Item {
                table: output.table.clone(),
                image: output.image.clone(),
                ..Item::default()
            };
            return Ok((run, item));
        }
        if !output.tree {
            return Err(gone("there is no such value in the result"));
        }
        run
    };
    let query = ValueQuery {
        run,
        path: target.path.clone(),
        offset: 0,
    };
    match app.values.get(query).as_deref() {
        None => Err(NotThere::Computing("loading…".into())),
        Some(Err(error)) => Err(gone(error)),
        Some(Ok(page)) => Ok((run, page.item.clone())),
    }
}

/// Everything drawing a tree needs.
struct Tree<'a> {
    file: Option<String>,
    node: &'a str,
    /// Of the tab, given to the tabs of what is inside: those of the same
    /// instance show the same values.
    instance: u32,
    /// The scope of the tab, likewise.
    scope: Option<ScopeId>,
    run: u64,
    /// The result is that of an earlier run: nothing more can be asked of it.
    stale: bool,
    values: &'a mut Values,
    view: &'a mut ValueView,
    tables: &'a BTreeMap<Target, table_view::TableView>,
    images: &'a BTreeMap<Target, image_view::ImageView>,
    requests: &'a mut Vec<Request>,
    table_buttons: &'a mut Vec<(String, Rect)>,
    image_buttons: &'a mut Vec<(String, Rect)>,
    /// Where the rows start, to measure their widths.
    left: f32,
    shown: ShownValue,
    /// What is missing cannot be fetched.
    offline: bool,
}

impl Tree<'_> {
    fn get(&mut self, query: ValueQuery) -> Option<Answer> {
        if self.stale {
            self.values.peek(&query)
        } else {
            self.values.get(query)
        }
    }

    /// For an answer that is not there.
    fn missing(&self, ui: &mut Ui) {
        if self.offline {
            ui.weak("offline");
        } else if self.stale {
            ui.weak("…");
        } else {
            spinner(ui);
        }
    }
}

/// The tab of the tree of a node, or of all of its text.
pub(crate) fn show(app: &mut PlexureApp, ui: &mut Ui, tree_key: &TreeKey) {
    let Some(mut view) = app.trees.remove(tree_key) else {
        return;
    };
    let key = tree_key.0.as_str();
    let context = view.fixed.context();
    let (node, debug) = split_key(key);
    let name = key;
    let id = app
        .snapshot
        .graph
        .nodes()
        .iter()
        .find(|n| n.name == node)
        .map(|n| n.id);
    // What the node displayed is there until the node displays something else.
    let displayed = id
        .and_then(|id| app.displays_in(context).get(&id))
        .map(|d| d.run)
        .filter(|_| debug);
    let not_there = |app: &PlexureApp, id| match debug {
        true => not_displayed(app, id, context),
        false => not_done_in(app, id, context),
    };
    // A result which is not a tree is shown as text, also while it is computed
    // again.
    let computing = id.is_some_and(|id| matches!(not_there(app, id), NotThere::Computing(_)));
    let (text, stale) = match done_in(app, node, context) {
        _ if debug => (None, false),
        Some((_, output)) => ((!output.tree).then(|| output.text.clone()), false),
        None => (view.text.take().filter(|_| computing), true),
    };
    view.text = text;
    if let Some(text) = &view.text {
        view.run = None;
        let area = ui.available_rect_before_wrap();
        whole_text(ui, name, text);
        if stale {
            updating_overlay(ui, area, name);
        }
        app.trees.insert(tree_key.clone(), view);
        return;
    }
    let result = match debug {
        true => displayed.map(|run| (run, true)),
        false => done_in(app, node, context).map(|(run, output)| (run, output.tree)),
    };
    // The run to draw, and whether it is an earlier one.
    let drawn = match (result, id) {
        (Some((run, true)), _) => match view.run {
            Some(old) if old != run && !complete(&mut app.values, &view, run) => Some((old, true)),
            _ => Some((run, false)),
        },
        (None, Some(id)) if matches!(not_there(app, id), NotThere::Computing(_)) => {
            view.run.map(|old| (old, true))
        }
        _ => None,
    };
    let run = drawn.map(|(run, _)| run);
    if view.run != run {
        view.width = 0.0;
    }
    view.run = run;
    match (drawn, id) {
        (Some((run, stale)), _) => {
            let area = ui.available_rect_before_wrap();
            let offline = !app.reaches(run);
            let mut tree = Tree {
                offline,
                file: app.snapshot.graph_file.clone(),
                node: name,
                instance: tree_key.1,
                scope: view.fixed.scope,
                run,
                stale,
                values: &mut app.values,
                view: &mut view,
                tables: &app.tables,
                images: &app.images,
                requests: &mut app.requests,
                table_buttons: &mut app.table_buttons,
                image_buttons: &mut app.image_buttons,
                left: 0.0,
                shown: ShownValue {
                    node: name.to_owned(),
                    rows: Vec::new(),
                    toggles: Vec::new(),
                },
            };
            contents(&mut tree, ui);
            tree.view.shown = Some(tree.shown);
            if stale {
                updating_overlay(ui, area, name);
            }
        }
        (_, Some(id)) if debug => {
            let (NotThere::Computing(why) | NotThere::Gone(why)) = not_displayed(app, id, context);
            ui.weak(why);
        }
        (_, Some(id)) => {
            ui.weak(crate::live_view::output_text_in(app, id, context));
        }
        (_, None) => {
            ui.weak("no such node");
        }
    }
    app.trees.insert(tree_key.clone(), view);
}

/// All of a result shown as text, wrapped.
fn whole_text(ui: &mut Ui, node: &str, text: &str) {
    egui::ScrollArea::vertical()
        .id_salt(("value-text", node))
        .auto_shrink(false)
        .show(ui, |ui| {
            ui.add(egui::Label::new(text).wrap());
        });
}

fn contents(tree: &mut Tree<'_>, ui: &mut Ui) {
    let query = ValueQuery {
        run: tree.run,
        path: Path::new(),
        offset: 0,
    };
    match tree.get(query).as_deref() {
        None => tree.missing(ui),
        Some(Err(error)) => {
            ui.colored_label(ui.visuals().error_fg_color, error);
        }
        Some(Ok(page)) => {
            let item = &page.item;
            ui.weak(format!("{} · {}", item.ty, item.text));
            let len = item.len.unwrap_or(0);
            ui.separator();
            egui::ScrollArea::both()
                .id_salt(("value-tree", tree.node))
                .auto_shrink(false)
                .show(ui, |ui| {
                    tree.left = ui.cursor().left();
                    ui.set_min_width(tree.view.width);
                    let label = tree.node.to_owned();
                    children(tree, ui, &Path::new(), &label, len, 1);
                });
        }
    }
}

/// The `len` children of the value at `path`, which are `depth` below the result.
fn children(tree: &mut Tree<'_>, ui: &mut Ui, path: &Path, label: &str, len: u64, depth: usize) {
    if len == 0 {
        ui.weak("empty");
        return;
    }
    let pages = tree.view.pages.get(path).copied().unwrap_or(1);
    for page in 0..pages {
        let query = ValueQuery {
            run: tree.run,
            path: path.clone(),
            offset: page * VALUE_PAGE,
        };
        match tree.get(query).as_deref() {
            None => {
                tree.missing(ui);
                return;
            }
            Some(Err(error)) => {
                ui.colored_label(ui.visuals().error_fg_color, error);
                return;
            }
            Some(Ok(answer)) => {
                for (i, item) in answer.children.iter().enumerate() {
                    let index = page * VALUE_PAGE + i as u64;
                    row(tree, ui, item, (path, label), index, depth);
                }
            }
        }
    }
    let there = pages.saturating_mul(VALUE_PAGE);
    if len > there {
        let more = ui.button(format!("Show more ({} left)", len - there));
        more.widget_info(|| {
            egui::WidgetInfo::labeled(egui::Role::Button, true, format!("show more of {label}"))
        });
        if more.clicked() {
            tree.view.pages.insert(path.clone(), pages + 1);
        }
    }
}

/// Whether a row of `height` at the cursor is in view, or right next to it.
fn in_view(ui: &Ui, height: f32) -> bool {
    let top = ui.cursor().top();
    let clip = ui.clip_rect();
    top <= clip.bottom() + height && top + height >= clip.top() - height
}

/// One value: its key, type and text, with its children below if it is open. It is
/// child `index` of the value at the path and with the label of `parent`.
fn row(
    tree: &mut Tree<'_>,
    ui: &mut Ui,
    item: &Item,
    (parent, parent_label): (&Path, &str),
    index: u64,
    depth: usize,
) {
    let height = ui.spacing().interact_size.y;
    let visible = in_view(ui, height);
    // What only takes work to draw is not made for rows that are not drawn.
    if !visible && item.len.is_none() {
        ui.allocate_space(egui::vec2(0.0, height));
        return;
    }
    let mut path = parent.clone();
    path.push(index);
    let label = &item.label(parent_label);
    if visible {
        tree.shown.rows.push(format!("{label}: {}", item.text));
    }
    let key = || RichText::new(&item.key).monospace().strong();
    let Some(len) = item.len else {
        let response = ui.horizontal(|ui| {
            // As wide as the button that opens values, to line them up.
            ui.add_space(ui.spacing().indent);
            ui.label(key());
            details(tree, ui, item, path, label);
        });
        note_row(tree, response.response.rect, height);
        return;
    };
    let id = Id::unique(("value", &tree.file, tree.node, &path));
    let default_open = default_open(depth, len);
    let open = tree.view.is_open(&path, depth, len);
    let mut state = CollapsingState::load_with_default_open(ui.ctx(), id, open);
    let header = if visible {
        let header = ui.horizontal(|ui| {
            state.show_toggle_button(ui, paint_default_icon);
            let name = ui.selectable_label(false, key());
            name.widget_info(|| {
                egui::WidgetInfo::labeled(egui::Role::Button, true, format!("toggle {label}"))
            });
            tree.shown.toggles.push((label.to_owned(), name.rect));
            if name.clicked() {
                state.toggle(ui);
            }
            details(tree, ui, item, path.clone(), label);
        });
        note_row(tree, header.response.rect, height);
        header.response
    } else {
        // Its children may be in view all the same.
        ui.allocate_exact_size(egui::vec2(0.0, height), egui::Sense::hover())
            .1
    };
    if state.is_open() == default_open {
        tree.view.toggled.remove(&path);
    } else {
        tree.view.toggled.insert(path.clone(), state.is_open());
    }
    state.show_body_indented(&header, ui, |ui| {
        children(tree, ui, &path, label, len, depth + 1);
    });
}

/// Notes how large a row drawn is.
fn note_row(tree: &mut Tree<'_>, rect: Rect, height: f32) {
    debug_assert!((rect.height() - height).abs() < 0.1, "{rect:?} {height}");
    tree.view.width = tree.view.width.max(rect.right() - tree.left);
}

/// What follows the key of a value.
fn details(tree: &mut Tree<'_>, ui: &mut Ui, item: &Item, path: Path, label: &str) {
    ui.weak(&item.ty);
    if let Some(error) = &item.image_error {
        warning_symbol(ui).on_hover_text(format!("Cannot show this as an image: {error}"));
    }
    // In the tab pinned or following as this one is.
    let target = || Target {
        node: tree.node.to_owned(),
        path,
        label: label.to_owned(),
        stored: false,
        instance: tree.instance,
    };
    // Shown with the values of the tab.
    let values = Some(Fixed::at(tree.scope));
    if item.table.is_some() {
        let mut target = target();
        let views: Vec<_> = (tree.tables.iter())
            .filter(|(t, _)| same_result(t, &target))
            .map(|(t, v)| (t.instance, v.open, v.fixed.scope))
            .collect();
        target.instance = instance_for(&views, tree.scope, tree.instance);
        let open = tree.tables.get(&target).is_some_and(|t| t.open);
        let requests = &mut *tree.requests;
        if table_button(ui, open, requests, tree.table_buttons, target)
            && let Some(request) = requests.last_mut()
        {
            request.fixed.clone_from(&values);
        }
    } else if let Some(image) = &item.image {
        let (mut target, figure) = (target(), image.figure);
        let views: Vec<_> = (tree.images.iter())
            .filter(|(t, _)| same_result(t, &target))
            .map(|(t, v)| (t.instance, v.open, v.fixed.scope))
            .collect();
        target.instance = instance_for(&views, tree.scope, tree.instance);
        let open = tree.images.get(&target).is_some_and(|i| i.open);
        let requests = &mut *tree.requests;
        if image_button(ui, open, requests, tree.image_buttons, target, figure)
            && let Some(request) = requests.last_mut()
        {
            request.fixed.clone_from(&values);
        }
    }
    let short = first_line(&item.text);
    let response = ui.add(egui::Label::new(&short).extend());
    if short != item.text {
        response.on_hover_text(&item.text);
    }
}

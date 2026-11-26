//! Windows showing structured results as a tree. The children of a value are only
//! fetched when it is opened, a page at a time (see [`plexure_core::tree`]), and
//! only what is open is drawn, so structures of any size stay responsive.
//!
//! Data frames and images in a tree are shown in windows of their own, like those
//! that are results themselves; a [`Target`] says which one a window is about.

use crate::live_view::{first_line, image_button, table_button, warning_symbol};
use crate::persist::{Frame, pairs};
use crate::{PlexureApp, image_view, table_view};
use egui::collapsing_header::{CollapsingState, paint_default_icon};
use egui::{Context, Id, Rect, RichText, Ui};
use plexure_core::tree::{Path, VALUE_PAGE};
use plexure_core::protocol::Output;
use plexure_core::{Item, NodeState, ValueData, ValuePage, ValueQuery};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::rc::Rc;

/// Values this close to the result start out open, if they are small.
const OPEN_DEPTH: usize = 2;
const OPEN_LEN: u64 = 20;

/// What a window is about: the result of a node, or something inside it.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub(crate) struct Target {
    pub node: String,
    pub path: Path,
    /// How it is called, such as `node['a'][0]`.
    pub label: String,
}

impl Target {
    /// Where its window starts out, given where that of a result does.
    pub fn window_pos(&self, of_result: [f32; 2]) -> [f32; 2] {
        if self.path.is_empty() {
            of_result
        } else {
            // Beside the tree it is opened from.
            [of_result[0] + 530.0, of_result[1] + 16.0]
        }
    }

    /// The result itself.
    pub fn result(node: &str) -> Self {
        Self {
            node: node.to_owned(),
            path: Path::new(),
            label: node.to_owned(),
        }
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

    pub fn clear(&mut self) {
        self.cache.clear();
    }
}

/// How the tree of one node is viewed.
#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct ValueView {
    pub open: bool,
    /// Of its window.
    frame: Option<Frame>,
    /// How many pages of children are shown, where more than one.
    #[serde(with = "pairs")]
    pages: BTreeMap<Path, u64>,
    /// Which values were opened or closed, against how they start out.
    #[serde(with = "pairs")]
    toggled: BTreeMap<Path, bool>,
    #[serde(skip)]
    shown: Option<ShownValue>,
}

impl ValueView {
    pub(crate) fn shown(&self) -> Option<&ShownValue> {
        self.shown.as_ref()
    }
}

/// What a tree window showed last frame.
#[derive(Clone, Debug)]
pub struct ShownValue {
    pub node: String,
    /// The rows drawn, as `label: text`.
    pub rows: Vec<String>,
    /// Where the names of values that can be opened or closed were drawn, by label.
    pub toggles: Vec<(String, Rect)>,
}

/// The state of the run `node` last finished.
pub(crate) fn done<'a>(app: &'a PlexureApp, node: &str) -> Option<(u64, &'a Output)> {
    let id = app.snapshot.graph.nodes.iter().find(|n| n.name == node)?.id;
    match app.snapshot.nodes.get(id.0) {
        Some(NodeState::Done { run, output }) => Some((*run, output)),
        _ => None,
    }
}

/// The value a window is about, once it is there: the run it belongs to and, for a
/// value inside the result, what the tree says about it. `Err` says why there is
/// none.
pub(crate) fn target_item(app: &mut PlexureApp, target: &Target) -> Result<(u64, Item), String> {
    let id = app
        .snapshot
        .graph
        .nodes
        .iter()
        .find(|n| n.name == target.node)
        .map(|n| n.id)
        .ok_or("no such node")?;
    let Some((run, output)) = done(app, &target.node) else {
        return Err(crate::live_view::output_text(app, id));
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
        return Err("there is no such value in the result".into());
    }
    let query = ValueQuery {
        run,
        path: target.path.clone(),
        offset: 0,
    };
    match app.values.get(query).as_deref() {
        None => Err("loading…".into()),
        Some(Err(error)) => Err(error.clone()),
        Some(Ok(page)) => Ok((run, page.item.clone())),
    }
}

/// Everything drawing a tree needs.
struct Tree<'a> {
    file: Option<String>,
    node: &'a str,
    run: u64,
    values: &'a mut Values,
    view: &'a mut ValueView,
    tables: &'a mut BTreeMap<Target, table_view::TableView>,
    images: &'a mut BTreeMap<Target, image_view::ImageView>,
    table_buttons: &'a mut Vec<(String, Rect)>,
    image_buttons: &'a mut Vec<(String, Rect)>,
    shown: ShownValue,
}

/// The open tree windows.
pub(crate) fn show_windows(app: &mut PlexureApp, ctx: &Context) {
    let mut views = std::mem::take(&mut app.trees);
    for (name, view) in &mut views {
        view.shown = None;
        let Some(id) = app
            .snapshot
            .graph
            .nodes
            .iter()
            .find(|n| &n.name == name)
            .map(|n| n.id)
        else {
            continue;
        };
        if !view.open {
            continue;
        }
        let mut open = true;
        let file = app.snapshot.graph_file.clone();
        let window = egui::Window::new(format!("Value: {name}"))
            .id(Id::unique(("value", &file, name)))
            .open(&mut open);
        let window = Frame::place(view.frame, window, [48.0, 80.0], [480.0, 420.0]);
        let shown = window.show(ctx, |ui| {
                let run = match done(app, name) {
                    Some((run, output)) if output.tree => run,
                    _ => {
                        ui.weak(crate::live_view::output_text(app, id));
                        ui.allocate_space(ui.available_size());
                        return;
                    }
                };
                let mut tree = Tree {
                    file,
                    node: name,
                    run,
                    values: &mut app.values,
                    view,
                    tables: &mut app.tables,
                    images: &mut app.images,
                    table_buttons: &mut app.table_buttons,
                    image_buttons: &mut app.image_buttons,
                    shown: ShownValue {
                        node: name.clone(),
                        rows: Vec::new(),
                        toggles: Vec::new(),
                    },
                };
                contents(&mut tree, ui);
                tree.view.shown = Some(tree.shown);
            });
        if let Some(shown) = shown {
            Frame::note(&mut view.frame, &shown);
        }
        view.open = open;
    }
    app.trees = views;
}

fn contents(tree: &mut Tree<'_>, ui: &mut Ui) {
    let query = ValueQuery {
        run: tree.run,
        path: Path::new(),
        offset: 0,
    };
    match tree.values.get(query).as_deref() {
        None => {
            ui.spinner();
        }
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
                    let label = tree.node.to_owned();
                    children(tree, ui, &Path::new(), &label, len, 1);
                });
            return;
        }
    }
    ui.allocate_space(ui.available_size());
}

/// The `len` children of the value at `path`, which are `depth` below the result.
fn children(
    tree: &mut Tree<'_>,
    ui: &mut Ui,
    path: &Path,
    label: &str,
    len: u64,
    depth: usize,
) {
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
        match tree.values.get(query).as_deref() {
            None => {
                ui.spinner();
                return;
            }
            Some(Err(error)) => {
                ui.colored_label(ui.visuals().error_fg_color, error);
                return;
            }
            Some(Ok(answer)) => {
                for (i, item) in answer.children.iter().enumerate() {
                    let mut child = path.clone();
                    child.push(page * VALUE_PAGE + i as u64);
                    row(tree, ui, item, child, &item.label(label), depth);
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

/// One value: its key, type and text, with its children below if it is open.
fn row(tree: &mut Tree<'_>, ui: &mut Ui, item: &Item, path: Path, label: &str, depth: usize) {
    tree.shown.rows.push(format!("{label}: {}", item.text));
    let key = RichText::new(&item.key).monospace().strong();
    let Some(len) = item.len else {
        ui.horizontal(|ui| {
            // As wide as the button that opens values, to line them up.
            ui.add_space(ui.spacing().indent);
            ui.label(key);
            details(tree, ui, item, path, label);
        });
        return;
    };
    let id = Id::unique(("value", &tree.file, tree.node, &path));
    let default_open = depth <= OPEN_DEPTH && len <= OPEN_LEN;
    let open = tree.view.toggled.get(&path).copied().unwrap_or(default_open);
    let mut state = CollapsingState::load_with_default_open(ui.ctx(), id, open);
    let header = ui.horizontal(|ui| {
        state.show_toggle_button(ui, paint_default_icon);
        let name = ui.selectable_label(false, key);
        name.widget_info(|| {
            egui::WidgetInfo::labeled(egui::Role::Button, true, format!("toggle {label}"))
        });
        tree.shown.toggles.push((label.to_owned(), name.rect));
        if name.clicked() {
            state.toggle(ui);
        }
        details(tree, ui, item, path.clone(), label);
    });
    if state.is_open() == default_open {
        tree.view.toggled.remove(&path);
    } else {
        tree.view.toggled.insert(path.clone(), state.is_open());
    }
    state.show_body_indented(&header.response, ui, |ui| {
        children(tree, ui, &path, label, len, depth + 1);
    });
}

/// What follows the key of a value.
fn details(tree: &mut Tree<'_>, ui: &mut Ui, item: &Item, path: Path, label: &str) {
    ui.weak(&item.ty);
    if let Some(error) = &item.image_error {
        warning_symbol(ui).on_hover_text(format!("Cannot show this as an image: {error}"));
    }
    let target = || Target {
        node: tree.node.to_owned(),
        path,
        label: label.to_owned(),
    };
    if item.table.is_some() {
        table_button(ui, tree.tables, tree.table_buttons, target());
    } else if let Some(image) = &item.image {
        let figure = image.figure;
        image_button(ui, tree.images, tree.image_buttons, target(), figure);
    }
    let short = first_line(&item.text);
    let response = ui.add(egui::Label::new(&short).extend());
    if short != item.text {
        response.on_hover_text(&item.text);
    }
}

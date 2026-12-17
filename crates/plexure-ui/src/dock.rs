//! The docking layout. Every part of the UI below the toolbar is a tab, which can be
//! dragged to reorder it, split an area or, mostly, float as a window.
//!
//! By default the graph is in the main area, the inputs and outputs are to its
//! right, the running computations and the log below it, and the file browser to the
//! left. Data
//! frames, images, plots and values open as further tabs of the main area, which is
//! wherever the graph is. Without the graph, the tabs of documents say where it is,
//! and without those either, it is made anew when needed.
//!
//! The file browser is limited to the left and right: it has to be beside the main
//! area, not above or below it, in a tab group with it, or floating.

use crate::value_view::{Target, TreeKey};
use crate::{
    PlexureApp, docs_view, file_view, icons, image_view, live_view, log_view, tab_values,
    table_view, value_view,
};
use crate::{database_view, journal_view, runs_view, statistics_view, jobs_view};
use egui::containers::menu::{MenuConfig, SubMenuButton};
use egui::{Id, PopupCloseBehavior, Pos2, Rect, Ui, Vec2, WidgetText};
use egui_dock::{
    AllowedSplits, DockArea, DockState, Node, NodeIndex, NodePath, Split, Style, SurfaceIndex,
    TabInteractionStyle, TabPath, TabStyle, TabViewer, Tree,
};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

/// What a tab shows.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub(crate) enum Tab {
    Graph,
    Files,
    /// The tables of parameters and of outputs.
    Live,
    Runs,
    /// What the runs which ended took, per node.
    Statistics,
    /// The jobs of the file.
    Jobs,
    /// What the database of results has.
    Database,
    /// The notes written on results.
    Journal,
    /// A panel of a plugin, such as the list of all pipelines.
    Panel {
        plugin: String,
        id: String,
    },
    /// What Python logged.
    Logging,
    /// The user documentation.
    Docs,
    Table(Target),
    /// An image or plot.
    Image(Target),
    /// The structured result of a node, by name and instance.
    Value(TreeKey),
    /// A document of a plugin, such as the pipeline a node returned, by a key
    /// of the plugin's.
    Plugin {
        plugin: String,
        key: String,
    },
}

impl Tab {
    /// Whether it shows (part of) a result of the file shown.
    fn is_document(&self) -> bool {
        matches!(
            self,
            Self::Table(_) | Self::Image(_) | Self::Value(_) | Self::Plugin { .. }
        )
    }

    /// Whether it can have the whole window: every tab but the sidebars, which are
    /// the inputs and outputs and the file browser.
    fn can_fullscreen(&self) -> bool {
        !matches!(self, Self::Live | Self::Files)
    }

    /// Whether it is one of the panels of the area below the graph.
    fn is_bottom_panel(&self) -> bool {
        matches!(
            self,
            Self::Runs
                | Self::Statistics
                | Self::Logging
                | Self::Jobs
                | Self::Database
                | Self::Journal
                | Self::Panel { .. }
        )
    }

    fn belongs_in_main(&self) -> bool {
        self.is_document()
            || matches!(
                self,
                Self::Graph | Self::Docs | Self::Database | Self::Jobs | Self::Journal
        )
    }
}

/// The panels which the "View" menu shows and hides, besides the file browser.
pub(crate) const PANELS: [(Tab, &str); 8] = [
    (Tab::Graph, "Graph"),
    (Tab::Live, "Control"),
    (Tab::Runs, "Runs"),
    (Tab::Statistics, "Statistics"),
    (Tab::Jobs, "Jobs"),
    (Tab::Logging, "Logging"),
    (Tab::Database, "Database"),
    (Tab::Journal, "Journal"),
];

/// The least size of a pane, in points.
const MIN_PANE: f32 = 60.0;
/// The share of the width the file browser gets at first.
const FILES_WIDTH: f32 = 0.2;
/// The share of the width the inputs and outputs get.
const RIGHT_WIDTH: f32 = 0.32;
/// The share of the height the area below the graph gets.
const BOTTOM_HEIGHT: f32 = 0.18;

/// The layout without file browser and without documents.
fn default_state() -> DockState<Tab> {
    let mut state = DockState::new(vec![Tab::Graph]);
    let tree = state.main_surface_mut();
    let [main, _] = tree.split_right(NodeIndex::root(), 1.0 - RIGHT_WIDTH, vec![Tab::Live]);
    tree.split_below(main, 1.0 - BOTTOM_HEIGHT, vec![Tab::Runs, Tab::Logging]);
    state
}

fn is_ancestor_or_self(ancestor: NodeIndex, mut node: NodeIndex) -> bool {
    loop {
        if node == ancestor {
            return true;
        }
        match node.parent() {
            Some(parent) => node = parent,
            None => return false,
        }
    }
}

/// The tabs which say where the main area is: the graph if it is shown, else the
/// documents, apart from any put with the file browser.
fn main_tabs(state: &DockState<Tab>) -> Vec<TabPath> {
    let files = state.find_tab(&Tab::Files).map(|p| p.node_path());
    if let Some(graph) = state.find_tab(&Tab::Graph) {
        return vec![graph];
    }
    state
        .iter_all_tabs()
        .filter(|(path, tab)| {
            tab.belongs_in_main()
                && !tab.is_bottom_panel()
                && path.surface.is_main()
                && Some(path.node_path()) != files
        })
        .map(|(path, _)| path)
        .collect()
}

/// The side the file browser is on, `Some(true)` for the right; `None` if it is
/// somewhere else: not beside the main area, or if there is none, not beside
/// anything.
fn files_side(state: &DockState<Tab>) -> Option<bool> {
    let files = state.find_tab(&Tab::Files)?;
    if !files.surface.is_main() {
        return None;
    }
    let tree: &Tree<Tab> = state.main_surface();
    let right_of = |split: NodeIndex| is_ancestor_or_self(split.right(), files.node);
    let main = main_tabs(state);
    if main.is_empty() {
        // Alone, it is as much at a side as anywhere.
        let mut node = files.node;
        while let Some(parent) = node.parent() {
            if tree[parent].is_horizontal() {
                return Some(right_of(parent));
            }
            node = parent;
        }
        return (files.node == NodeIndex::root()).then_some(false);
    }
    main.into_iter().find_map(|main| {
        if !main.surface.is_main() || main.node == files.node {
            return None;
        }
        // The split which separates the two.
        let mut split = files.node;
        while !is_ancestor_or_self(split, main.node) {
            split = split.parent()?;
        }
        tree[split].is_horizontal().then(|| right_of(split))
    })
}

/// Whether the file browser, if shown, is where it may be, and the graph is not
/// floating.
fn is_allowed(state: &DockState<Tab>) -> bool {
    let graph_docked = state
        .find_tab(&Tab::Graph)
        .is_none_or(|p| p.surface.is_main());
    graph_docked && (state.find_tab(&Tab::Files).is_none() || files_side(state).is_some())
}

/// Whether a stored layout makes sense.
fn is_valid(state: &DockState<Tab>) -> bool {
    let mut seen = HashSet::new();
    state.iter_all_tabs().all(|(_, tab)| seen.insert(tab)) && is_allowed(state)
}

/// The layout, and what is needed to keep it.
pub(crate) struct Docking {
    state: DockState<Tab>,
    /// Where the file browser returns to when shown again.
    pub files_right: bool,
    pub files_width: f32,
    /// Where the floating windows were drawn, and how large their contents are.
    floating: Vec<(SurfaceIndex, Pos2, Vec2)>,
    /// The tab of the file browser is being dragged.
    dragging_files: bool,
    /// The tabs in front when they were last drawn.
    in_front: Vec<Tab>,
    /// The tab which has the whole window, with no other tab, nor toolbar.
    pub fullscreen: Option<Tab>,
}

impl Default for Docking {
    fn default() -> Self {
        Self {
            state: default_state(),
            files_right: false,
            files_width: FILES_WIDTH,
            floating: Vec::new(),
            dragging_files: false,
            in_front: Vec::new(),
            fullscreen: None,
        }
    }
}

impl Docking {
    pub fn has(&self, tab: &Tab) -> bool {
        self.state.find_tab(tab).is_some()
    }

    /// Whether the tab is there and the one shown of its group.
    pub fn visible(&self, tab: &Tab) -> bool {
        self.state.find_tab(tab).is_some_and(|path| {
            self.state
                .leaf(path.node_path())
                .is_ok_and(|leaf| leaf.active == path.tab)
        })
    }

    /// Whether the tab was in front when the tabs were last drawn: what a
    /// tab asks while it is drawn, as the layout is taken out then.
    pub fn was_in_front(&self, tab: &Tab) -> bool {
        self.in_front.contains(tab)
    }

    /// Brings a tab to the front of its group. Not while the tabs are drawn:
    /// a tab asks with [`PlexureApp::focusing`].
    pub fn focus(&mut self, tab: &Tab) {
        if let Some(path) = self.state.find_tab(tab) {
            // The path was just found.
            let _ = self.state.set_active_tab(path);
            self.state.set_focused_node_and_surface(path.node_path());
        }
    }

    pub fn remove(&mut self, tab: &Tab) {
        if let Some(path) = self.state.find_tab(tab) {
            self.state.remove_tab(path);
        }
    }

    /// Splits next to the leaf showing `sibling`, giving the old part `fraction` of
    /// it (the new part for [`Split::Left`] and [`Split::Above`]). Whether there
    /// was a sibling.
    fn split_at(&mut self, sibling: &Tab, split: Split, fraction: f32, tab: Tab) -> bool {
        let Some(path) = self.state.find_tab(sibling) else {
            return false;
        };
        self.state
            .split(path.node_path(), split, fraction, Node::leaf(tab));
        true
    }

    /// Puts a tab beside everything else: [`Split::Left`], [`Split::Right`] or
    /// [`Split::Below`] it, with `share` of the space.
    fn split_all(&mut self, split: Split, share: f32, tab: Tab) {
        let tree = self.state.main_surface_mut();
        // Without any tabs there is nothing to split.
        if tree.num_tabs() == 0 {
            *tree = Tree::new(vec![tab]);
            return;
        }
        let fraction = match split {
            Split::Left | Split::Above => share,
            Split::Right | Split::Below => 1.0 - share,
        };
        tree.split(NodeIndex::root(), split, fraction, Node::leaf(tab));
    }

    /// Shows one of the [`PANELS`] where it is by default, as far as possible.
    pub fn add_panel(&mut self, tab: Tab) {
        if self.has(&tab) {
            return;
        }
        match tab {
            Tab::Graph => self.add_to_main(tab),
            Tab::Runs
            | Tab::Statistics
            | Tab::Logging
            | Tab::Jobs
            | Tab::Database
            | Tab::Journal
            | Tab::Panel { .. } => {
                // With the other panels of the bottom area, if one is there.
                let other = self
                    .state
                    .iter_all_tabs()
                    .map(|(_, other)| other)
                    .find(|other| other.is_bottom_panel() && **other != tab)
                    .cloned();
                let beside = other.and_then(|other| self.state.find_tab(&other));
                if let Some(path) = beside
                    && let Ok(leaf) = self.state.leaf_mut(path.node_path())
                {
                    leaf.append_tab(tab.clone());
                    self.focus(&tab);
                    return;
                }
                let below = 1.0 - BOTTOM_HEIGHT;
                let main = main_tabs(&self.state).first().copied();
                match main {
                    Some(main) => {
                        self.state
                            .split(main.node_path(), Split::Below, below, Node::leaf(tab));
                    }
                    None => self.split_all(Split::Below, BOTTOM_HEIGHT, tab),
                }
            }
            _ => self.split_all(Split::Right, RIGHT_WIDTH, tab),
        }
    }

    fn add_files(&mut self) {
        let width = self.files_width.clamp(0.05, 0.8);
        let side = if self.files_right {
            Split::Right
        } else {
            Split::Left
        };
        self.split_all(side, width, Tab::Files);
    }

    /// Brings a tab to the front, adding it to the main area if it is not there.
    pub fn open_in_main(&mut self, tab: Tab) {
        if self.has(&tab) {
            self.focus(&tab);
        } else {
            self.add_to_main(tab);
        }
    }

    /// Adds a tab to the main area, in front, making that area if there is none.
    fn add_to_main(&mut self, tab: Tab) {
        let main = main_tabs(&self.state).first().copied();
        if let Some(main) = main
            && let Ok(leaf) = self.state.leaf_mut(main.node_path())
        {
            // The graph comes first.
            if tab == Tab::Graph {
                leaf.insert_tab(0, tab.clone());
            } else {
                leaf.append_tab(tab.clone());
            }
        } else if !(self.split_at(&Tab::Runs, Split::Above, 1.0 - BOTTOM_HEIGHT, tab.clone())
            || self.split_at(
                &Tab::Logging,
                Split::Above,
                1.0 - BOTTOM_HEIGHT,
                tab.clone(),
            )
            || self.split_at(&Tab::Live, Split::Left, 1.0 - RIGHT_WIDTH, tab.clone()))
        {
            let beside = if self.files_right {
                Split::Left
            } else {
                Split::Right
            };
            self.split_all(beside, 1.0 - FILES_WIDTH, tab.clone());
        }
        self.focus(&tab);
    }

    /// Adds and removes tabs so that the file browser is shown if it is open, and
    /// there is a tab for every open document, and no other.
    pub fn sync(&mut self, files: bool, documents: &[Tab]) {
        if files != self.has(&Tab::Files) {
            if files {
                self.add_files();
            } else {
                self.remove(&Tab::Files);
            }
        }
        let gone: Vec<Tab> = self
            .state
            .iter_all_tabs()
            .map(|(_, tab)| tab)
            .filter(|tab| tab.is_document() && !documents.contains(tab))
            .cloned()
            .collect();
        for tab in &gone {
            self.remove(tab);
        }
        for tab in documents {
            if !self.has(tab) {
                self.add_to_main(tab.clone());
            }
        }
    }

    /// Back to the default layout; [`Self::sync`] adds the other tabs again.
    pub fn reset(&mut self) {
        *self = Self::default();
    }

    /// Uses a stored layout, unless it makes no sense.
    pub fn load(&mut self, state: DockState<Tab>) {
        if is_valid(&state) {
            self.state = state;
            self.floating.clear();
        }
    }

    /// The layout as it is stored: without where things happen to be on screen,
    /// which follows from the rest, but for floating windows. Documents belong to a
    /// file, so they are left out unless wanted.
    pub fn stored(&self, documents: bool) -> DockState<Tab> {
        let mut state = self.state.clone();
        for &(surface, pos, size) in &self.floating {
            if state.is_surface_valid(surface)
                && let Some(window) = state.get_window_state_mut(surface)
            {
                window.set_position(pos).set_size(size);
            }
        }
        for (_, node) in state.iter_all_nodes_mut() {
            match node {
                Node::Leaf(leaf) => {
                    leaf.rect = Rect::ZERO;
                    leaf.viewport = Rect::ZERO;
                }
                Node::Vertical(split) | Node::Horizontal(split) => split.rect = Rect::ZERO,
                Node::Empty => {}
            }
        }
        if !documents {
            state.retain_tabs(|tab| !tab.is_document());
        }
        state
    }

    /// Notes where things were drawn, to keep them there.
    fn note(&mut self, ctx: &egui::Context) {
        if let Some(path) = self.state.find_tab(&Tab::Files)
            && let Some(right) = files_side(&self.state)
            // Not when it has all the space.
            && path.node != NodeIndex::root()
        {
            self.files_right = right;
            let width = |path: NodePath| self.state[path].rect().map(|r| r.width());
            let root = NodePath {
                surface: SurfaceIndex::main(),
                node: NodeIndex::root(),
            };
            if let (Some(files), Some(all)) = (width(path.node_path()), width(root))
                && files > 0.0
                && all.is_finite()
                && all > 0.0
            {
                // Rounded, as pixel rounding would make it creep.
                self.files_width = (files / all * 100.0).round() / 100.0;
            }
        }
        let margin = egui::Frame::window(&ctx.global_style()).total_margin();
        self.floating = self
            .state
            .iter_surfaces_indexed()
            .filter(|(index, surface)| !index.is_main() && !surface.is_empty())
            .filter_map(|(index, surface)| {
                let rect = surface.node_tree()?.root_node()?.rect()?;
                (rect.is_finite() && rect.is_positive())
                    .then(|| (index, rect.min - margin.left_top(), rect.size()))
            })
            .collect();
    }

    /// Where the tabs are, to see which side something is on.
    #[cfg(test)]
    pub fn state(&mut self) -> &mut DockState<Tab> {
        &mut self.state
    }

    #[cfg(test)]
    pub fn files_side(&self) -> Option<bool> {
        files_side(&self.state)
    }
}

/// What draws the tabs.
struct Viewer<'a> {
    app: &'a mut PlexureApp,
    /// Tabs the user closed.
    closed: Vec<Tab>,
    dragging_files: bool,
    /// The tab which is the active one of the group the user last clicked in.
    focused: Option<Tab>,
    /// The tab whose fullscreen button or key was pressed.
    toggled: Option<Tab>,
}

impl Viewer<'_> {
    /// Draws a tab, and for all but the sidebars the means to give them the whole window:
    /// a button while the pointer is over them, and the F key while it is, or the
    /// tab has the focus and no text is being edited. Escape ends it.
    fn tab_ui(&mut self, ui: &mut Ui, tab: &mut Tab, full: bool) {
        let rect = ui.max_rect();
        if full {
            // The dock gives scroll bars to tabs which need them, but not here.
            let [horizontal, vertical] = self.scroll_bars(tab);
            egui::ScrollArea::new([horizontal, vertical])
                .auto_shrink(false)
                .show(ui, |ui| self.draw(ui, tab));
        } else {
            self.draw(ui, tab);
        }
        if !tab.can_fullscreen() {
            return;
        }
        let ctx = ui.ctx().clone();
        let area = Id::unique(("fullscreen", &*tab));
        // Over the tab, or over its button, which lies on top of it.
        let button_layer = egui::LayerId::new(egui::Order::Foreground, area);
        let hovered = full
            || ctx.pointer_hover_pos().is_some_and(|pos| {
                rect.contains(pos)
                    && ctx
                        .layer_id_at(pos)
                        .is_none_or(|layer| layer == ui.layer_id() || layer == button_layer)
            });
        let mut toggle = false;
        if hovered {
            let (icon, hint) = if full {
                (icons::EXIT_FULLSCREEN, "Leave fullscreen (F, Escape)")
            } else {
                (icons::FULLSCREEN, "Fullscreen (F)")
            };
            let pos = rect.right_top() + egui::vec2(-30.0, 6.0);
            egui::Area::new(area)
                .order(egui::Order::Foreground)
                .fixed_pos(pos)
                .show(&ctx, |ui| {
                    let button = egui::Button::new(icon).small();
                    toggle |= ui.add(button).on_hover_text(hint).clicked();
                });
        }
        let focused = full || self.focused.as_ref() == Some(&*tab);
        if (hovered || focused) && !ctx.egui_wants_keyboard_input() {
            toggle |= ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::F));
            if full {
                toggle |=
                    ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape));
            }
        }
        if toggle {
            self.toggled = Some(tab.clone());
        }
    }

    fn draw(&mut self, ui: &mut Ui, tab: &mut Tab) {
        let app = &mut *self.app;
        // Its pin and what acts on its node.
        tab_values::bar(app, ui, tab);
        // What a disabled node showed stays, faded.
        if app.shows_disabled(tab) {
            ui.multiply_opacity(crate::disabled::DISABLED_OPACITY);
        }
        match tab {
            Tab::Graph => app.show_graph_tab(ui),
            Tab::Files => file_view::show(app, ui),
            Tab::Live => live_view::show(app, ui),
            Tab::Runs => runs_view::show(app, ui),
            Tab::Statistics => statistics_view::show(app, ui),
            Tab::Jobs => jobs_view::show(app, ui),
            Tab::Database => database_view::show(app, ui),
            Tab::Journal => journal_view::show(app, ui),
            Tab::Logging => log_view::show(app, ui),
            Tab::Docs => docs_view::show(ui, &mut app.docs),
            Tab::Table(target) => table_view::show(app, ui, target),
            Tab::Image(target) => image_view::show(app, ui, target),
            Tab::Value(key) => value_view::show(app, ui, key),
            Tab::Plugin { plugin, key } => {
                app.with_plugin(plugin, |host, plugin| plugin.show_tab(host, ui, key));
            }
            Tab::Panel { plugin, id } => {
                app.with_plugin(plugin, |host, plugin| plugin.show_panel(host, ui, id));
            }
        }
    }
}

impl Viewer<'_> {
    /// In the menu of a result tab: a submenu with a field to give it a
    /// title, and a button to take it back. A submenu, as egui closes a
    /// context menu (which `egui_dock` makes) on any click, also into a field
    /// of it; this one only closes on clicks outside.
    fn rename_entry(&mut self, ui: &mut Ui, tab: &Tab) {
        let current = self.app.fixed(tab).and_then(|f| f.title.clone());
        let id = ui.scope_id().with("rename");
        let config = MenuConfig::new().close_behavior(PopupCloseBehavior::CloseOnClickOutside);
        let button = egui::Button::new(format!("{} Title", icons::RENAME))
            .right_text(SubMenuButton::arrow_atom(None));
        let (_, inner) = SubMenuButton::from_button(button)
            .config(config)
            .ui(ui, |ui| {
                let now = ui.ctx().cumulative_frame_nr();
                // The text is kept while the submenu is drawn, and starts
                // again when it is opened again.
                let kept = ui
                    .data_mut(|d| d.get_temp::<(u64, String)>(id))
                    .filter(|(seen, _)| now <= seen + 1);
                let opened = kept.is_none();
                let (seen, mut text) =
                    kept.unwrap_or_else(|| (now, current.clone().unwrap_or_default()));
                let mut apply = false;
                ui.horizontal(|ui| {
                    let edit = egui::TextEdit::singleline(&mut text)
                        .hint_text("name of the node")
                        .desired_width(140.0);
                    let field = ui.add(edit);
                    field.widget_info(|| {
                        egui::WidgetInfo::labeled(egui::Role::TextInput, true, "rename tab")
                    });
                    if opened {
                        field.request_focus();
                    }
                    apply = field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                    apply |= ui.button("Set").clicked();
                });
                let reset = ui
                    .add_enabled(current.is_some(), egui::Button::new("Reset title"))
                    .on_hover_text("The name of the node again")
                    .clicked();
                if apply || reset {
                    ui.data_mut(|d| d.remove::<(u64, String)>(id));
                    ui.close();
                } else {
                    ui.data_mut(|d| d.insert_temp(id, (now.max(seen), text.clone())));
                }
                (apply.then_some(text), reset)
            });
        let Some((apply, reset)) = inner.map(|r| r.inner) else {
            return;
        };
        if let Some(text) = apply {
            self.app.set_title(tab, Some(text));
        }
        if reset {
            self.app.set_title(tab, None);
        }
    }
}

impl TabViewer for Viewer<'_> {
    type Tab = Tab;

    fn id(&mut self, tab: &mut Tab) -> Id {
        // Panels stay as they are (scrolled, opened) when another file is shown.
        let file = tab
            .belongs_in_main()
            .then_some(&self.app.snapshot.graph_file);
        Id::unique(("tab", file, tab))
    }

    fn title(&mut self, tab: &mut Tab) -> WidgetText {
        match tab {
            Tab::Graph => format!("{} Graph", icons::GRAPH).into(),
            Tab::Files => format!("{} Files", icons::FILES).into(),
            Tab::Live => format!("{} Control", icons::LIVE).into(),
            Tab::Runs => format!("{} Runs", icons::RUNS).into(),
            Tab::Statistics => format!("{} Statistics", icons::STATISTICS).into(),
            Tab::Jobs => format!("{} Jobs", icons::JOB).into(),
            Tab::Database => format!("{} Database", icons::DATABASE).into(),
            Tab::Journal => format!("{} Journal", icons::NOTE).into(),
            Tab::Panel { plugin, id } => self
                .app
                .plugins
                .iter()
                .filter(|p| p.name() == plugin)
                .flat_map(|p| p.panels())
                .find(|panel| panel.id == id)
                .map_or_else(
                    || id.clone(),
                    |panel| format!("{} {}", panel.icon, panel.title),
                )
                .into(),
            Tab::Logging => format!("{} Logging", icons::LOGGING).into(),
            Tab::Docs => "Documentation".into(),
            // The icon of the button which opens it, the node and its
            // scope.
            Tab::Table(_) | Tab::Image(_) | Tab::Value(_) => tab_values::short_title(self.app, tab)
                .unwrap_or_default()
                .into(),
            Tab::Plugin { plugin, key } => self
                .app
                .plugins
                .iter()
                .find(|p| p.name() == plugin)
                .map_or_else(|| key.clone(), |p| p.title(key))
                .into(),
        }
    }

    fn context_menu(&mut self, ui: &mut Ui, tab: &mut Tab, _path: NodePath) {
        if tab_values::tab_node(tab).is_none() {
            return;
        }
        if let Tab::Image(target) = tab
            && let Some(view) = self.app.images.get(target)
            && view.has_picture()
            && ui.button("Copy image").clicked()
        {
            if let Some(picture) = view.picture() {
                ui.ctx().copy_image(picture);
            }
            ui.close();
        }
        if let Tab::Table(target) = tab
            && let Some(view) = self.app.tables.remove(target)
        {
            if let Some((run, info)) = crate::table_view::current(self.app, target, &view)
                && ui.button("Copy table").clicked()
            {
                let copy = view.copy_of(self.app, target, run, &info);
                self.app.start_copy(ui.ctx(), copy);
                ui.close();
            }
            self.app.tables.insert(target.clone(), view);
        }
        if self.app.exportable(tab) {
            let enabled = self.app.connected();
            let button = ui.add_enabled(enabled, egui::Button::new("Export…"));
            if button
                .on_hover_text("Write it to a file once, with the values it shows now")
                .clicked()
            {
                self.app.open_export(tab, false);
                ui.close();
            }
            let button = ui.add_enabled(enabled, egui::Button::new("Add exporter…"));
            let hint = "Write it to a file whenever it changes, with the values it shows now";
            if button.on_hover_text(hint).clicked() {
                self.app.open_export(tab, true);
                ui.close();
            }
            ui.separator();
        }
        let button = ui.button(format!("{} Duplicate tab", icons::DUPLICATE));
        let hint = "Another tab of this, with the values fixed, to change them";
        if button.on_hover_text(hint).clicked() {
            self.app.duplicate_later(tab.clone());
            ui.close();
        }
        self.rename_entry(ui, tab);
        crate::scopes::move_tab_entry(self.app, ui, tab);
    }

    fn ui(&mut self, ui: &mut Ui, tab: &mut Tab) {
        self.tab_ui(ui, tab, false);
    }

    fn on_close(&mut self, tab: &mut Tab) -> egui_dock::tab_viewer::OnCloseResponse {
        self.closed.push(tab.clone());
        egui_dock::tab_viewer::OnCloseResponse::Close
    }

    fn tab_style_override(&self, tab: &Tab, global: &TabStyle) -> Option<TabStyle> {
        let tint = tab_values::tint(self.app, tab)?;
        let mix = |style: &TabInteractionStyle, by: f32| TabInteractionStyle {
            bg_fill: style.bg_fill.lerp_to_gamma(tint, by),
            ..style.clone()
        };
        Some(TabStyle {
            active: mix(&global.active, 0.45),
            inactive: mix(&global.inactive, 0.25),
            focused: mix(&global.focused, 0.55),
            hovered: mix(&global.hovered, 0.35),
            ..global.clone()
        })
    }

    fn on_tab_button(&mut self, tab: &mut Tab, response: &egui::Response) {
        if let Some(details) = tab_values::details(self.app, tab) {
            response.clone().on_hover_text(details);
        }
        let title = self.title(tab).text().to_owned();
        self.app.tab_rects.push((title, response.rect));
        self.dragging_files |= *tab == Tab::Files && response.dragged();
    }

    // The graph marks where the main area is, and the file browser is at a side.
    // Neither floats.
    fn allowed_in_windows(&self, tab: &mut Tab) -> bool {
        !matches!(tab, Tab::Graph | Tab::Files)
    }

    fn scroll_bars(&self, tab: &Tab) -> [bool; 2] {
        match tab {
            Tab::Runs | Tab::Jobs | Tab::Database | Tab::Panel { .. } => [true, true],
            // The others scroll themselves, as do the tables and the
            // documentation.
            _ => [false, false],
        }
    }
}

/// Draws the tabs into `ui`.
pub(crate) fn show(app: &mut PlexureApp, ui: &mut Ui) {
    if let Some(tab) = app.docking.fullscreen.clone() {
        if app.docking.has(&tab) {
            show_fullscreen(app, ui, tab);
            return;
        }
        // Closed, or of another file.
        end_fullscreen(app, ui.ctx());
    }
    let tabs = app.docking.state.iter_all_tabs().map(|(_, tab)| tab);
    let in_front = tabs.filter(|tab| app.docking.visible(tab)).cloned();
    app.docking.in_front = in_front.collect();
    // Taken out, as drawing the tabs needs the app.
    let mut state = std::mem::replace(&mut app.docking.state, DockState::new(Vec::new()));
    let before = state.clone();
    let focused = state.focused_leaf().and_then(|path| {
        let leaf = state.leaf(path).ok()?;
        leaf.tabs.get(leaf.active.0).cloned()
    });
    let splits = if app.docking.dragging_files {
        AllowedSplits::LeftRightOnly
    } else {
        AllowedSplits::All
    };
    let mut viewer = Viewer {
        app,
        closed: Vec::new(),
        dragging_files: false,
        focused,
        toggled: None,
    };
    let mut style = Style::from_egui(ui.style());
    // How close to the edge of what they divide separators may be dragged.
    style.separator.extra = MIN_PANE;
    DockArea::new(&mut state)
        .id(Id::unique("dock"))
        .style(style)
        .allowed_splits(splits)
        .show_leaf_close_all_buttons(false)
        .show_leaf_collapse_buttons(false)
        .show_inside(ui, &mut viewer);
    let Viewer {
        app,
        closed,
        dragging_files,
        toggled,
        ..
    } = viewer;
    if !is_allowed(&state) {
        state = before;
        ui.ctx().request_repaint();
    }
    app.docking.state = state;
    app.docking.dragging_files = dragging_files;
    app.docking.note(ui.ctx());
    if let Some(tab) = toggled {
        begin_fullscreen(app, ui.ctx(), tab);
    }
    if let Some(tab) = app.focusing.take() {
        app.docking.focus(&tab);
    }
    for tab in closed {
        app.close(&tab);
        ui.ctx().request_repaint();
    }
}

/// Draws one tab in all of the window.
fn show_fullscreen(app: &mut PlexureApp, ui: &mut Ui, mut tab: Tab) {
    let mut viewer = Viewer {
        app,
        closed: Vec::new(),
        dragging_files: false,
        focused: None,
        toggled: None,
    };
    let id = viewer.id(&mut tab);
    ui.push_id(id, |ui| viewer.tab_ui(ui, &mut tab, true));
    let toggled = viewer.toggled.is_some();
    if toggled {
        end_fullscreen(app, ui.ctx());
    }
}

fn begin_fullscreen(app: &mut PlexureApp, ctx: &egui::Context, tab: Tab) {
    app.docking.fullscreen = Some(tab);
    // The window itself too, where there is one to do it (not in a browser).
    ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(true));
    ctx.request_repaint();
}

fn end_fullscreen(app: &mut PlexureApp, ctx: &egui::Context) {
    app.docking.fullscreen = None;
    ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(false));
    ctx.request_repaint();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_tabs_but_the_sidebars_can_have_the_whole_window() {
        assert!(!Tab::Live.can_fullscreen());
        assert!(!Tab::Files.can_fullscreen());
        for tab in [
            Tab::Graph,
            Tab::Runs,
            Tab::Logging,
            Tab::Docs,
            Tab::Value(("v".into(), 0)),
        ] {
            assert!(tab.can_fullscreen(), "{tab:?}");
        }
    }

    fn with_files(right: bool) -> Docking {
        let mut docking = Docking {
            files_right: right,
            ..Docking::default()
        };
        docking.sync(true, &[]);
        docking
    }

    #[test]
    fn the_file_browser_is_added_at_either_side() {
        for right in [false, true] {
            let docking = with_files(right);
            assert_eq!(docking.files_side(), Some(right));
            assert!(is_valid(&docking.state));
        }
    }

    #[test]
    fn the_file_browser_may_only_be_beside_the_graph() {
        // Where it may be moved to, as seen from another tab, and what is allowed.
        let cases = [
            (Tab::Live, Split::Below, true),
            (Tab::Graph, Split::Left, true),
            (Tab::Runs, Split::Left, false),
            (Tab::Graph, Split::Above, false),
            (Tab::Graph, Split::Below, false),
        ];
        for (sibling, split, allowed) in cases {
            let mut docking = Docking::default();
            assert!(docking.split_at(&sibling, split, 0.5, Tab::Files));
            assert_eq!(is_allowed(&docking.state), allowed, "{sibling:?} {split:?}");
        }
        // Not in a group with the graph.
        let mut docking = Docking::default();
        docking.open_in_main(Tab::Files);
        assert!(!is_allowed(&docking.state));
        // Nor floating.
        let mut docking = Docking::default();
        docking.state.add_window(vec![Tab::Files]);
        assert!(!is_allowed(&docking.state));
    }

    #[test]
    fn panels_can_be_hidden_and_shown_in_any_order() {
        let panels = || PANELS.iter().map(|(tab, _)| tab.clone());
        let document = Tab::Value(("config".into(), 0));
        for files in [false, true] {
            let mut docking = Docking::default();
            let open = [document.clone()];
            // Hidden one by one, down to nothing, with a document or without.
            for documents in [&open[..], &[]] {
                docking.sync(files, documents);
                for tab in panels() {
                    docking.remove(&tab);
                    assert!(is_valid(&docking.state), "without {tab:?}");
                }
                docking.sync(false, &[]);
                assert_eq!(docking.state.iter_all_tabs().count(), 0);
                docking.sync(files, documents);
                assert!(is_valid(&docking.state), "from nothing");
                for tab in panels() {
                    docking.add_panel(tab.clone());
                    assert!(docking.has(&tab));
                    assert!(is_valid(&docking.state), "with {tab:?}");
                }
            }
        }
    }

    #[test]
    fn jobs_and_database_go_to_the_bottom_area_or_make_one() {
        let mut docking = Docking::default();
        for tab in [Tab::Runs, Tab::Logging, Tab::Statistics] {
            docking.remove(&tab);
        }
        let node = |docking: &Docking, tab: &Tab| {
            docking.state.find_tab(tab).unwrap().node_path()
        };
        // With no bottom area, one is made below the main area.
        docking.add_panel(Tab::Jobs);
        assert!(is_valid(&docking.state));
        assert_ne!(node(&docking, &Tab::Jobs), node(&docking, &Tab::Graph));
        // The next one joins it.
        docking.add_panel(Tab::Database);
        assert!(is_valid(&docking.state));
        assert_eq!(node(&docking, &Tab::Database), node(&docking, &Tab::Jobs));
        assert_ne!(node(&docking, &Tab::Jobs), node(&docking, &Tab::Graph));
    }

    #[test]
    fn without_the_graph_documents_have_a_main_area() {
        let mut docking = with_files(false);
        docking.remove(&Tab::Graph);
        assert!(is_valid(&docking.state));
        let [first, second] = ["a", "b"].map(|node| Tab::Value((node.into(), 0)));
        docking.sync(true, std::slice::from_ref(&first));
        docking.sync(true, &[first.clone(), second.clone()]);
        assert!(is_valid(&docking.state));
        let node = |tab: &Tab| docking.state.find_tab(tab).unwrap().node_path();
        assert_eq!(node(&first), node(&second));
        assert_ne!(node(&first), node(&Tab::Runs));
        // The graph joins them.
        docking.add_panel(Tab::Graph);
        let node = |tab: &Tab| docking.state.find_tab(tab).unwrap().node_path();
        assert_eq!(node(&first), node(&Tab::Graph));
    }

    #[test]
    fn stored_layouts_survive_json_and_nonsense_is_not_used() {
        let mut docking = with_files(false);
        docking.sync(true, &[Tab::Value(("config".into(), 0))]);
        let json = serde_json::to_string(&docking.stored(true)).unwrap();
        let read: DockState<Tab> = serde_json::from_str(&json).unwrap();
        assert!(is_valid(&read));
        assert!(read.find_tab(&Tab::Value(("config".into(), 0))).is_some());
        let without: DockState<Tab> = docking.stored(false);
        assert!(
            without
                .find_tab(&Tab::Value(("config".into(), 0)))
                .is_none()
        );

        let mut docking = Docking::default();
        docking.load(DockState::new(vec![Tab::Graph, Tab::Graph]));
        assert!(docking.has(&Tab::Live));
        docking.load(DockState::new(vec![Tab::Files, Tab::Graph]));
        assert!(docking.has(&Tab::Live));
    }
}

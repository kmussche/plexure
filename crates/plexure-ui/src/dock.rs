//! The docking layout. Every part of the UI below the toolbar is a tab, which can be
//! dragged to reorder it, split an area or, mostly, float as a window.
//!
//! By default the graph is in the main area, the inputs and outputs are to its
//! right, the running computations below it, and the file browser to the left. Data
//! frames, images, plots and values open as further tabs of the main area, which is
//! wherever the graph is.
//!
//! The file browser is limited to the left and right: it has to be beside the graph,
//! not above or below it, in a tab group with it, or floating.

use crate::value_view::Target;
use crate::{PlexureApp, docs_view, file_view, image_view, live_view, table_view, value_view};
use egui::{Id, Pos2, Rect, Ui, Vec2, WidgetText};
use egui_dock::{
    AllowedSplits, DockArea, DockState, Node, NodeIndex, NodePath, Split, Style, SurfaceIndex,
    TabPath, TabViewer, Tree,
};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

/// What a tab shows.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub(crate) enum Tab {
    Graph,
    Files,
    Inputs,
    Outputs,
    Running,
    /// The user documentation.
    Docs,
    Table(Target),
    /// An image or plot.
    Image(Target),
    /// The structured result of a node, by name.
    Value(String),
}

impl Tab {
    /// Whether it shows (part of) a result of the file shown.
    fn is_document(&self) -> bool {
        matches!(self, Self::Table(_) | Self::Image(_) | Self::Value(_))
    }
}

/// The panels which the "View" menu shows and hides, besides the file browser.
pub(crate) const PANELS: [(Tab, &str); 3] = [
    (Tab::Inputs, "Inputs"),
    (Tab::Outputs, "Outputs"),
    (Tab::Running, "Running"),
];

/// The least size of a pane, in points.
const MIN_PANE: f32 = 60.0;
/// The share of the width the file browser gets at first.
const FILES_WIDTH: f32 = 0.2;
/// The share of the width the inputs and outputs get.
const RIGHT_WIDTH: f32 = 0.32;
/// The share of the height of the right area the inputs get.
const INPUTS_HEIGHT: f32 = 0.45;
/// The share of the height the area below the graph gets.
const BOTTOM_HEIGHT: f32 = 0.18;

/// The layout without file browser and without documents.
fn default_state() -> DockState<Tab> {
    let mut state = DockState::new(vec![Tab::Graph]);
    let tree = state.main_surface_mut();
    let [main, right] =
        tree.split_right(NodeIndex::root(), 1.0 - RIGHT_WIDTH, vec![Tab::Inputs]);
    tree.split_below(right, INPUTS_HEIGHT, vec![Tab::Outputs]);
    tree.split_below(main, 1.0 - BOTTOM_HEIGHT, vec![Tab::Running]);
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

/// The side of the graph the file browser is on, `Some(true)` for the right; `None`
/// if it is not beside it.
fn files_side(state: &DockState<Tab>) -> Option<bool> {
    let files = state.find_tab(&Tab::Files)?;
    let graph = state.find_tab(&Tab::Graph)?;
    if !files.surface.is_main() || !graph.surface.is_main() || files.node == graph.node {
        return None;
    }
    // The split which separates the two.
    let mut split = files.node;
    while !is_ancestor_or_self(split, graph.node) {
        split = split.parent()?;
    }
    let tree: &Tree<Tab> = state.main_surface();
    tree[split]
        .is_horizontal()
        .then(|| is_ancestor_or_self(split.right(), files.node))
}

/// Whether the file browser, if shown, is where it may be.
fn files_allowed(state: &DockState<Tab>) -> bool {
    state.find_tab(&Tab::Files).is_none() || files_side(state).is_some()
}

/// Whether a stored layout makes sense.
fn is_valid(state: &DockState<Tab>) -> bool {
    let mut seen = HashSet::new();
    let unique = state.iter_all_tabs().all(|(_, tab)| seen.insert(tab));
    let graph = state.find_tab(&Tab::Graph);
    unique && graph.is_some_and(|p| p.surface.is_main()) && files_allowed(state)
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
}

impl Default for Docking {
    fn default() -> Self {
        Self {
            state: default_state(),
            files_right: false,
            files_width: FILES_WIDTH,
            floating: Vec::new(),
            dragging_files: false,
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

    /// Brings a tab to the front of its group.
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

    /// Shows one of the [`PANELS`] where it is by default, as far as possible.
    pub fn add_panel(&mut self, tab: Tab) {
        if self.has(&tab) {
            return;
        }
        let beside = match tab {
            Tab::Inputs => self.split_at(&Tab::Outputs, Split::Above, INPUTS_HEIGHT, tab.clone()),
            Tab::Outputs => self.split_at(&Tab::Inputs, Split::Below, INPUTS_HEIGHT, tab.clone()),
            _ => false,
        };
        if beside {
            return;
        }
        match tab {
            Tab::Running => {
                self.split_at(&Tab::Graph, Split::Below, 1.0 - BOTTOM_HEIGHT, tab);
            }
            _ => {
                let tree = self.state.main_surface_mut();
                tree.split_right(NodeIndex::root(), 1.0 - RIGHT_WIDTH, vec![tab]);
            }
        }
    }

    fn add_files(&mut self) {
        let width = self.files_width.clamp(0.05, 0.8);
        let tree = self.state.main_surface_mut();
        if self.files_right {
            tree.split_right(NodeIndex::root(), 1.0 - width, vec![Tab::Files]);
        } else {
            tree.split_left(NodeIndex::root(), width, vec![Tab::Files]);
        }
    }

    /// Brings a tab to the front, adding it to the main area if it is not there.
    pub fn open_in_main(&mut self, tab: Tab) {
        if self.has(&tab) {
            self.focus(&tab);
        } else {
            self.add_to_main(tab);
        }
    }

    /// Adds a tab to the main area, in front.
    fn add_to_main(&mut self, tab: Tab) {
        let Some(graph) = self.state.find_tab(&Tab::Graph) else {
            return;
        };
        if let Ok(leaf) = self.state.leaf_mut(graph.node_path()) {
            leaf.append_tab(tab.clone());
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
}

impl TabViewer for Viewer<'_> {
    type Tab = Tab;

    fn id(&mut self, tab: &mut Tab) -> Id {
        Id::unique(("tab", &self.app.snapshot.graph_file, tab))
    }

    fn title(&mut self, tab: &mut Tab) -> WidgetText {
        match tab {
            Tab::Graph => "Graph".into(),
            Tab::Files => "Files".into(),
            Tab::Inputs => "Inputs".into(),
            Tab::Outputs => "Outputs".into(),
            Tab::Running => "Running".into(),
            Tab::Docs => "Documentation".into(),
            Tab::Table(target) => format!("Table: {}", target.label).into(),
            Tab::Image(target) => {
                let figure = self.app.images.get(target).is_some_and(|i| i.figure);
                let what = if figure { "Plot" } else { "Image" };
                format!("{what}: {}", target.label).into()
            }
            Tab::Value(node) => format!("Value: {node}").into(),
        }
    }

    fn ui(&mut self, ui: &mut Ui, tab: &mut Tab) {
        let app = &mut *self.app;
        match tab {
            Tab::Graph => app.show_graph_tab(ui),
            Tab::Files => file_view::show(app, ui),
            Tab::Inputs => live_view::inputs(app, ui, &app.highlight()),
            Tab::Outputs => live_view::outputs(app, ui, &app.highlight()),
            Tab::Running => live_view::running(app, ui),
            Tab::Docs => docs_view::show(ui),
            Tab::Table(target) => table_view::show(app, ui, target),
            Tab::Image(target) => image_view::show(app, ui, target),
            Tab::Value(node) => value_view::show(app, ui, node),
        }
    }

    fn is_closeable(&self, tab: &Tab) -> bool {
        *tab != Tab::Graph
    }

    fn on_close(&mut self, tab: &mut Tab) -> egui_dock::tab_viewer::OnCloseResponse {
        self.closed.push(tab.clone());
        egui_dock::tab_viewer::OnCloseResponse::Close
    }

    fn on_tab_button(&mut self, tab: &mut Tab, response: &egui::Response) {
        self.dragging_files |= *tab == Tab::Files && response.dragged();
    }

    // The graph marks where the main area is, and the file browser is at a side.
    fn allowed_in_windows(&self, tab: &mut Tab) -> bool {
        !matches!(tab, Tab::Graph | Tab::Files)
    }

    fn scroll_bars(&self, tab: &Tab) -> [bool; 2] {
        match tab {
            Tab::Inputs | Tab::Outputs | Tab::Running => [true, true],
            // Its text wraps.
            Tab::Docs => [false, true],
            // The others scroll themselves.
            _ => [false, false],
        }
    }
}

/// Draws the tabs into `ui`.
pub(crate) fn show(app: &mut PlexureApp, ui: &mut Ui) {
    // Taken out, as drawing the tabs needs the app.
    let mut state = std::mem::replace(&mut app.docking.state, DockState::new(Vec::new()));
    let before = state.clone();
    let splits = if app.docking.dragging_files {
        AllowedSplits::LeftRightOnly
    } else {
        AllowedSplits::All
    };
    let mut viewer = Viewer {
        app,
        closed: Vec::new(),
        dragging_files: false,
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
    } = viewer;
    if !files_allowed(&state) || state.find_tab(&Tab::Graph).is_none_or(not_in_main) {
        state = before;
        ui.ctx().request_repaint();
    }
    app.docking.state = state;
    app.docking.dragging_files = dragging_files;
    app.docking.note(ui.ctx());
    for tab in closed {
        app.close(&tab);
        ui.ctx().request_repaint();
    }
}

fn not_in_main(path: TabPath) -> bool {
    !path.surface.is_main()
}

#[cfg(test)]
mod tests {
    use super::*;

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
            (Tab::Inputs, Split::Below, true),
            (Tab::Graph, Split::Left, true),
            (Tab::Running, Split::Left, false),
            (Tab::Graph, Split::Above, false),
            (Tab::Graph, Split::Below, false),
        ];
        for (sibling, split, allowed) in cases {
            let mut docking = Docking::default();
            assert!(docking.split_at(&sibling, split, 0.5, Tab::Files));
            assert_eq!(
                files_allowed(&docking.state),
                allowed,
                "{sibling:?} {split:?}"
            );
        }
        // Not in a group with the graph.
        let mut docking = Docking::default();
        docking.open_in_main(Tab::Files);
        assert!(!files_allowed(&docking.state));
        // Nor floating.
        let mut docking = Docking::default();
        docking.state.add_window(vec![Tab::Files]);
        assert!(!files_allowed(&docking.state));
    }

    #[test]
    fn panels_return_to_where_they_were_by_default() {
        let mut docking = Docking::default();
        for (tab, _) in PANELS {
            docking.remove(&tab);
        }
        for (tab, _) in PANELS {
            docking.add_panel(tab.clone());
            assert!(docking.has(&tab));
        }
        assert!(is_valid(&docking.state));
    }

    #[test]
    fn stored_layouts_survive_json_and_nonsense_is_not_used() {
        let mut docking = with_files(false);
        docking.sync(true, &[Tab::Value("config".into())]);
        let json = serde_json::to_string(&docking.stored(true)).unwrap();
        let read: DockState<Tab> = serde_json::from_str(&json).unwrap();
        assert!(is_valid(&read));
        assert!(read.find_tab(&Tab::Value("config".into())).is_some());
        let without: DockState<Tab> = docking.stored(false);
        assert!(without.find_tab(&Tab::Value("config".into())).is_none());

        let mut docking = Docking::default();
        docking.load(DockState::new(vec![Tab::Inputs]));
        assert!(docking.has(&Tab::Graph));
        docking.load(DockState::new(vec![Tab::Graph, Tab::Graph]));
        assert!(docking.has(&Tab::Inputs));
    }
}

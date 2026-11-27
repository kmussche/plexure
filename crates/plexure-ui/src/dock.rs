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

use crate::value_view::Target;
use crate::{
    PlexureApp, docs_view, file_view, icons, image_view, live_view, log_view,
    table_view, value_view,
};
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
    /// The tables of parameters and of outputs.
    Live,
    Running,
    /// What Python logged.
    Logging,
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

    /// Whether the main area is where it is by default.
    fn belongs_in_main(&self) -> bool {
        self.is_document() || matches!(self, Self::Graph | Self::Docs)
    }
}

/// The panels which the "View" menu shows and hides, besides the file browser.
pub(crate) const PANELS: [(Tab, &str); 4] = [
    (Tab::Graph, "Graph"),
    (Tab::Live, "Inputs & Outputs"),
    (Tab::Running, "Running"),
    (Tab::Logging, "Logging"),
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
    tree.split_below(main, 1.0 - BOTTOM_HEIGHT, vec![Tab::Running, Tab::Logging]);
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
            tab.belongs_in_main() && path.surface.is_main() && Some(path.node_path()) != files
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
            Tab::Running | Tab::Logging => {
                // With the other panel of the bottom area, if that is there.
                let other = if tab == Tab::Running {
                    Tab::Logging
                } else {
                    Tab::Running
                };
                if let Some(path) = self.state.find_tab(&other)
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
        } else if !(self.split_at(&Tab::Running, Split::Above, 1.0 - BOTTOM_HEIGHT, tab.clone())
            || self.split_at(&Tab::Logging, Split::Above, 1.0 - BOTTOM_HEIGHT, tab.clone())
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
}

impl TabViewer for Viewer<'_> {
    type Tab = Tab;

    fn id(&mut self, tab: &mut Tab) -> Id {
        // Panels stay as they are (scrolled, opened) when another file is shown.
        let file = tab.belongs_in_main().then_some(&self.app.snapshot.graph_file);
        Id::unique(("tab", file, tab))
    }

    fn title(&mut self, tab: &mut Tab) -> WidgetText {
        match tab {
            Tab::Graph => format!("{} Graph", icons::GRAPH).into(),
            Tab::Files => format!("{} Files", icons::FILES).into(),
            Tab::Live => format!("{} Inputs & Outputs", icons::LIVE).into(),
            Tab::Running => format!("{} Running", icons::RUNNING).into(),
            Tab::Logging => format!("{} Logging", icons::LOGGING).into(),
            Tab::Docs => "Documentation".into(),
            // The icon of the button which opens it.
            Tab::Table(target) => format!("{} {}", icons::TABLE, target.label).into(),
            Tab::Image(target) => {
                let figure = self.app.images.get(target).is_some_and(|i| i.figure);
                let icon = if figure { icons::PLOT } else { icons::IMAGE };
                format!("{icon} {}", target.label).into()
            }
            Tab::Value(node) => format!("{} {node}", icons::VALUE).into(),
        }
    }

    // Above "Eject" and "Close".
    fn context_menu(&mut self, ui: &mut Ui, tab: &mut Tab, _path: NodePath) {
        if let Tab::Image(target) = tab
            && self.app.images.get(target).is_some_and(|i| i.figure)
        {
            let button = ui.button("Plot settings…");
            let entry = ("Plot settings…".to_owned(), button.rect);
            self.app.setting_rects.push(entry);
            if button.clicked() {
                self.app.plot_settings = Some(target.clone());
                ui.close();
            }
        }
    }

    fn ui(&mut self, ui: &mut Ui, tab: &mut Tab) {
        let app = &mut *self.app;
        match tab {
            Tab::Graph => app.show_graph_tab(ui),
            Tab::Files => file_view::show(app, ui),
            Tab::Live => live_view::show(app, ui),
            Tab::Running => live_view::running(app, ui),
            Tab::Logging => log_view::show(app, ui),
            Tab::Docs => docs_view::show(ui),
            Tab::Table(target) => table_view::show(app, ui, target),
            Tab::Image(target) => image_view::show(app, ui, target),
            Tab::Value(node) => value_view::show(app, ui, node),
        }
    }

    fn on_close(&mut self, tab: &mut Tab) -> egui_dock::tab_viewer::OnCloseResponse {
        self.closed.push(tab.clone());
        egui_dock::tab_viewer::OnCloseResponse::Close
    }

    fn on_tab_button(&mut self, tab: &mut Tab, response: &egui::Response) {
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
            Tab::Running => [true, true],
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
    if !is_allowed(&state) {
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
            (Tab::Live, Split::Below, true),
            (Tab::Graph, Split::Left, true),
            (Tab::Running, Split::Left, false),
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
        let document = Tab::Value("config".into());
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
    fn without_the_graph_documents_have_a_main_area() {
        let mut docking = with_files(false);
        docking.remove(&Tab::Graph);
        assert!(is_valid(&docking.state));
        let [first, second] = ["a", "b"].map(|node| Tab::Value(node.into()));
        docking.sync(true, std::slice::from_ref(&first));
        docking.sync(true, &[first.clone(), second.clone()]);
        assert!(is_valid(&docking.state));
        let node = |tab: &Tab| docking.state.find_tab(tab).unwrap().node_path();
        assert_eq!(node(&first), node(&second));
        assert_ne!(node(&first), node(&Tab::Running));
        // The graph joins them.
        docking.add_panel(Tab::Graph);
        let node = |tab: &Tab| docking.state.find_tab(tab).unwrap().node_path();
        assert_eq!(node(&first), node(&Tab::Graph));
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
        docking.load(DockState::new(vec![Tab::Graph, Tab::Graph]));
        assert!(docking.has(&Tab::Live));
        docking.load(DockState::new(vec![Tab::Files, Tab::Graph]));
        assert!(docking.has(&Tab::Live));
    }
}

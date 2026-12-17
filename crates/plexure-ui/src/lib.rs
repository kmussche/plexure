//! The Plexure user interface, shared by the native and web apps.
//!
//! The UI is a plain [`egui`] widget tree ([`PlexureApp::show`]) so it can be
//! tested headlessly with `egui_kittest`, and is wrapped in an
//! [`eframe::App`] for actually running it.
//!
//! The app shows a [`Snapshot`] of a session. A frontend installs a [`Backend`],
//! which delivers new snapshots and takes the user's actions.

mod about;
mod annotation_view;
mod clear_dialog;
mod database_view;
mod diagnose_view;
mod disabled;
mod dock;
mod docs_view;
mod file_view;
mod file_picker;
mod graph_preview;
mod graph_view;
mod help;
mod highlight;
mod highlight_bar;
mod icons;
mod image_view;
pub mod layout;
mod live_view;
mod parameter_state;
mod log_view;
mod export_dialog;
mod export_fields;
mod persist;
mod pick_list;
mod plot_view;
pub mod plugin;
mod pyodide_icon;
mod records;
mod session_settings;
mod row_items;
mod runs_view;
mod scopes;
mod spinner;
mod statistics_view;
mod status;
mod jobs_view;
mod journal_view;
mod tab_values;
mod table_copy;
mod table_view;
mod table_widget;
mod value_view;

use dock::{Docking, PANELS, Tab};
pub use docs_view::GUIDE;
use egui::emath::TSTransform;
use egui::{Context, Rect, Ui, Vec2, pos2, vec2};
use graph_view::Dragged;
pub use highlight::{
    Directions, GraphSelection, Highlight, HighlightSettings, Relation, Selection,
};
pub use image_view::ShownImage;
pub use image_view::{ImageView, pixel_tooltip_toggle};
use layout::Layout;
pub use log_view::LogUpdate;
use persist::Persistence;
pub use persist::{Store, Window};
use plexure_core::PyodideMode;
use plexure_core::{Graph, NodeId, NodeState, Param, ParamKey, Snapshot, file_key, is_browser_run};
use plexure_core::{MAX_RUN_ENTRIES, MetadataId, RunRecord, Vertex};
use plexure_core::{ROOT_CONTEXT, UiAction, UiQuery, UiReply};
pub use plot_view::ShownPlot;
pub use plugin::{FrameDrawing, Host, PluginPanel, PluginTab, UiPlugin};
pub use runs_view::RunUpdate;
use serde::{Deserialize, Serialize};
pub use spinner::spinner;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::rc::Rc;
pub use table_view::ShownTable;
pub use value_view::NotThere;
pub use value_view::ShownValue;
use value_view::Target;

/// Window / page title.
pub const APP_TITLE: &str = "Plexure";

/// What the word means, the tooltip of the name in the toolbar.
const DEFINITION: &str = "Plexure: the act or process of weaving together, or interweaving; \
    that which is woven together.";

/// The symbol of Plexure, also the favicon of the web page (`index.html`).
const LOGO: &str = "∑";

/// The title of the window or page showing `snapshot`: [`APP_TITLE`], with the name of the
/// chosen file if there is one.
pub fn window_title(snapshot: &Snapshot) -> String {
    match &snapshot.file {
        Some(file) => {
            let name = file.rsplit('/').next().unwrap_or(file);
            format!("{APP_TITLE} - {name}")
        }
        None => APP_TITLE.to_owned(),
    }
}

/// What to do when the file changes, chosen in the reload settings.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum OnChange {
    /// Nothing: it is not even looked for.
    #[default]
    Ignore,
    /// Highlight the Reload button, for the user to press.
    Highlight,
    /// Reload right away.
    Reload,
}

/// Seconds between checks for changes, unless they are ignored.
pub const WATCH_INTERVAL: f64 = 0.25;

/// How a frontend connects the app to a session. Everything happens
/// asynchronously: what the user does ([`Backend::send`]) arrives as a snapshot
/// from [`Backend::poll`], what the app asks ([`Backend::ask`]) as a reply from
/// [`Backend::poll_replies`].
pub trait Backend {
    /// Whether the session cannot be reached. The app then asks nothing which needs
    /// it (but still what is for runs of the browser, see
    /// [`plexure_core::is_browser_run`]) and disables what would. Asked every frame.
    fn offline(&self) -> bool {
        false
    }
    /// Whether it computes browser nodes in workers of its own, so that there is
    /// something to choose about that (see [`UiAction::SetPyodide`]).
    fn computes_in_browser(&self) -> bool {
        false
    }
    /// Says what a changed file is to do, called every frame. Unless it is
    /// [`OnChange::Ignore`], the backend looks every [`WATCH_INTERVAL`] on a timer of
    /// its own, as frames for that would keep the UI from idling: with
    /// [`OnChange::Reload`] it loads a changed file again
    /// ([`UiAction::ReloadIfChanged`]), with [`OnChange::Highlight`] it finds out for
    /// [`Snapshot::changed`] ([`UiAction::CheckChanges`]).
    fn watch(&mut self, ctx: &Context, on_change: OnChange);
    /// Does something; the outcome arrives as a snapshot.
    fn send(&mut self, ctx: &Context, action: UiAction);
    /// Asks something. Every query is answered exactly once, through
    /// [`Backend::poll_replies`].
    fn ask(&mut self, ctx: &Context, query: UiQuery);
    /// The latest snapshot, if it is new. Called every frame; an implementation has
    /// to get a repaint requested when there is something new.
    fn poll(&mut self, ctx: &Context) -> Option<Snapshot>;
    /// The replies that arrived since the last call. Like [`Backend::poll`], an
    /// implementation has to get a repaint requested when there are some, except
    /// for [`UiReply::Stats`], which the app asks for once a second and which is
    /// not worth a frame.
    fn poll_replies(&mut self, ctx: &Context) -> Vec<UiReply>;
    /// Puts a table on the clipboard, as HTML and as tab-separated text (which
    /// `egui` cannot). Answered through [`Backend::poll_copied`].
    fn copy_table(&mut self, ctx: &Context, html: String, text: String);
    /// Whether the last [`Backend::copy_table`] worked, once that is known. Like
    /// [`Backend::poll`], an implementation has to get a repaint requested.
    fn poll_copied(&mut self, ctx: &Context) -> Option<Result<(), String>>;
    /// What was logged since the last call. Like [`Backend::poll`], an
    /// implementation has to get a repaint requested.
    fn poll_logs(&mut self, _ctx: &Context) -> Vec<LogUpdate> {
        Vec::new()
    }
    /// The runs which ended since the last call, like [`Backend::poll_logs`].
    fn poll_runs(&mut self, _ctx: &Context) -> Vec<RunUpdate> {
        Vec::new()
    }
}

/// Where the toolbar widgets were drawn last frame, in points (CSS pixels on the
/// web), relative to the top left of the app.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ToolbarRects {
    pub reload: Rect,
    /// "Session settings" (⚙).
    pub settings: Rect,
    /// The choices for [`OnChange`] and for Pyodide (off, one and two
    /// workers), while the reload settings are open; else zero.
    pub on_change: [Rect; 3],
    pub pyodide: [Rect; 3],
    /// "Dark mode".
    pub dark: Rect,
}

impl Default for ToolbarRects {
    fn default() -> Self {
        Self {
            reload: Rect::ZERO,
            settings: Rect::ZERO,
            on_change: [Rect::ZERO; 3],
            pyodide: [Rect::ZERO; 3],
            dark: Rect::ZERO,
        }
    }
}

/// A "Show ..." button was clicked.
struct Request {
    /// The tab of the document it is about.
    tab: Tab,
    /// The image is a plot.
    figure: bool,
    /// The pin it opens with, such as that of the tab of
    /// the value it is inside of.
    fixed: Option<tab_values::Fixed>,
}

impl Request {
    fn new(tab: Tab, figure: bool) -> Self {
        Self {
            tab,
            figure,
            fixed: None,
        }
    }
}

/// The selection, and what is highlighted besides it.
type HighlightKey = (GraphSelection, Option<HighlightSettings>);

/// A box the user moved, identified so that it survives reloads.
type BoxIdentity = (BoxKind, String, String);

/// What a box of the graph is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum BoxKind {
    Node,
    Parameter,
    Table,
}

/// What the backend was told is in view.
#[derive(Clone, Debug, PartialEq)]
struct Demanded {
    graph_version: u64,
    nodes: BTreeSet<String>,
    /// The nodes in a tab in front.
    visible: BTreeSet<String>,
}

/// Application state of the Plexure UI.
pub struct PlexureApp {
    snapshot: Snapshot,
    /// Egui time at which the snapshot arrived.
    received: f64,
    /// The zone times of day are written in: that of the system, or of the
    /// browser.
    zone: plexure_core::TimeZone,
    /// What [`Backend::demand`] was last told.
    demanded: Option<Demanded>,
    layout: Layout,
    /// Where every box of the graph is, whether the layout put it there or the user
    /// moved it. A box which is in it stays where it was when the graph is laid out
    /// again; the others are laid out around those.
    placed: HashMap<BoxIdentity, egui::Pos2>,
    /// Visible part of the graph scene; a zero rect means "fit everything".
    scene_rect: Rect,
    /// The size of the graph's tab when it was last drawn (not saved).
    scene_size: Vec2,
    /// A saved view (top-left, zoom) waiting for the size of the tab.
    restored_view: Option<[f32; 3]>,
    /// The edge of the graph the user clicked, and the version of the graph it
    /// belongs to; an edge has no identity across graphs.
    pinned_edge: Option<(u64, plexure_core::Edge)>,
    /// What is being typed into the fields of parameters, by where it goes.
    drafts: HashMap<ParamKey, live_view::Draft>,
    /// The values parameters had before the user took them away again.
    remembered: HashMap<parameter_state::Remembered, String>,
    /// Whether the output table leaves out the nodes defining parameters.
    hide_parameter_nodes: bool,
    /// Which sections of the Control tab are open.
    sections: live_view::Sections,
    /// The buttons and icons which rows of the output table have.
    row_items: BTreeSet<row_items::RowItem>,
    /// Whether images leave out the tooltip of the pixel under the pointer.
    hide_pixel_tooltip: bool,
    /// Whether tables of data frames leave out the types of their columns.
    hide_column_types: bool,
    /// The boxes selected; the views follow the primary one.
    selection: GraphSelection,
    /// Whether boxes cannot be moved by dragging them (a drag pans instead).
    graph_locked: bool,
    /// Where (in graph units) the rubber band of the drag under way started.
    banding: Option<egui::Pos2>,
    /// What is highlighted, and for which selection and settings it was found.
    highlighted: Option<(HighlightKey, Rc<Highlight>)>,
    /// Whether to also highlight what is related to the selection.
    highlighting: bool,
    /// What that includes.
    highlight_settings: HighlightSettings,
    backend: Option<Box<dyn Backend>>,
    /// As of the last frame, see [`Backend::offline`].
    offline: bool,
    on_change: OnChange,
    /// What was chosen for browser nodes in the browser.
    pyodide_mode: PyodideMode,
    /// How many runs of node functions the user chose to have underway at once;
    /// `None` is what the session has.
    max_runs: Option<usize>,
    /// What the session was told of it.
    told_max_runs: Option<usize>,
    /// What the session was told about that, until it says otherwise.
    told_pyodide: Option<PyodideMode>,
    session_settings: Option<session_settings::SessionSettings>,
    toolbar: ToolbarRects,
    /// The window title last asked for.
    title: String,
    /// Where the parameter fields were drawn, by parameter label.
    input_rects: Vec<(String, Rect)>,
    /// Where the entries of the open dropdown were drawn, as `label: option`.
    choice_rects: Vec<(String, Rect)>,
    /// From graph coordinates to the screen, as of last frame.
    graph_to_screen: TSTransform,
    /// The previews of results open in the graph, of this session only.
    previews: graph_preview::Previews,
    /// How data frames are viewed.
    tables: BTreeMap<Target, table_view::TableView>,
    /// Where the "Show table" buttons were drawn, by label.
    table_buttons: Vec<(String, Rect)>,
    /// How images are viewed.
    images: BTreeMap<Target, image_view::ImageView>,
    /// Where the "Show image" buttons were drawn, by label.
    image_buttons: Vec<(String, Rect)>,
    files: file_view::FileBrowser,
    /// The window picking a file or folder, while open.
    file_picker: Option<file_picker::FilePicker>,
    /// The window writing the image or plot of a tab to a file, while open.
    export_dialog: Option<export_dialog::ExportDialog>,
    table_copy: Option<table_copy::TableCopy>,
    table_copied: Option<table_copy::Said>,
    list_search: Option<pick_list::ListSearch>,
    /// The folders picked from before, by what they were for.
    recent_places: file_picker::Places,
    log: log_view::Log,
    /// The runs which ended.
    runs: records::Records<RunRecord, MAX_RUN_ENTRIES>,
    /// What the runs which ended took, which the Runs panel forgets.
    statistics: statistics_view::Statistics,
    /// How structured results are viewed, by node name and instance.
    trees: BTreeMap<value_view::TreeKey, value_view::ValueView>,
    /// Where the "Show value" buttons were drawn, by node name.
    value_buttons: Vec<(String, Rect)>,
    /// The plugins, with the state of their views. Taken out while one of them
    /// draws, as it is lent the app.
    plugins: Vec<Box<dyn plugin::UiPlugin>>,
    /// The parts of structured results fetched.
    values: value_view::Values,
    docking: Docking,
    /// What the documentation tab remembers between frames.
    docs: docs_view::DocsView,
    status: status::Status,
    /// The theme chosen: `Some(true)` for dark, `None` to follow the system.
    theme: Option<bool>,
    /// Whether the last frame was dark.
    dark: Option<bool>,
    /// The theme the session was told, until it says otherwise.
    told_theme: Option<bool>,
    /// The "About" window, while open.
    about: Option<about::About>,
    /// The window with all of a long documentation text, while open.
    help: Option<help::Window>,
    /// Where the tabs were drawn, by title.
    tab_rects: Vec<(String, Rect)>,
    /// Where the highlight buttons were drawn, as `panel highlight`.
    highlight_buttons: Vec<(String, Rect)>,
    /// Where the controls in the bars of plot tabs were drawn, by their label.
    setting_rects: Vec<(String, Rect)>,
    /// The node whose stored results are about to be cleared, while asking.
    confirm_clear: Option<NodeId>,
    /// The "Database" panel.
    database: database_view::DatabaseView,
    /// The "Journal" panel and the window of a note.
    journal: journal_view::JournalView,
    diagnosis: Option<diagnose_view::Diagnosis>,
    /// The "Jobs" panel.
    jobs: jobs_view::JobsView,
    /// Buttons clicked while drawing the tabs.
    requests: Vec<Request>,
    /// The contexts of tabs, as the session knows them.
    contexts: tab_values::Contexts,
    /// The scope the inputs show (those there are are the session's).
    scopes: scopes::Scopes,
    /// The tab "Duplicate tab" was chosen for, while drawing.
    duplicating: Option<Tab>,
    /// Tabs to close because another one shows the same in the same place, with
    /// that one.
    merging: Vec<(Tab, Tab)>,
    /// What this UI calls itself to the session, the same across restarts (see
    /// [`UiAction::UseScopes`]).
    ui_id: String,
    /// A tab which a tab asked to bring to the front, done once they are drawn.
    focusing: Option<Tab>,
    /// The latest snapshot awaits being told what to restore.
    restore_due: bool,
    persistence: Persistence,
}

impl Default for PlexureApp {
    fn default() -> Self {
        Self {
            snapshot: Snapshot::default(),
            received: 0.0,
            zone: plexure_core::TimeZone::system(),
            demanded: None,
            layout: Layout::default(),
            placed: HashMap::new(),
            scene_rect: Rect::ZERO,
            scene_size: Vec2::ZERO,
            restored_view: None,
            pinned_edge: None,
            hide_parameter_nodes: false,
            sections: live_view::Sections::default(),
            row_items: row_items::RowItem::defaults(),
            hide_pixel_tooltip: false,
            hide_column_types: false,
            drafts: HashMap::new(),
            remembered: HashMap::new(),
            selection: GraphSelection::default(),
            graph_locked: false,
            banding: None,
            highlighted: None,
            highlighting: false,
            highlight_settings: HighlightSettings::default(),
            backend: None,
            offline: false,
            on_change: OnChange::default(),
            pyodide_mode: PyodideMode::default(),
            max_runs: None,
            told_max_runs: None,
            told_pyodide: None,
            session_settings: None,
            toolbar: ToolbarRects::default(),
            title: String::new(),
            input_rects: Vec::new(),
            choice_rects: Vec::new(),
            graph_to_screen: TSTransform::IDENTITY,
            previews: graph_preview::Previews::default(),
            tables: BTreeMap::new(),
            table_buttons: Vec::new(),
            images: BTreeMap::new(),
            image_buttons: Vec::new(),
            files: file_view::FileBrowser::default(),
            file_picker: None,
            export_dialog: None,
            table_copy: None,
            table_copied: None,
            list_search: None,
            recent_places: file_picker::Places::new(),
            log: log_view::Log::default(),
            runs: Default::default(),
            statistics: Default::default(),
            trees: BTreeMap::new(),
            value_buttons: Vec::new(),
            values: value_view::Values::default(),
            plugins: Vec::new(),
            docking: Docking::default(),
            docs: Default::default(),
            status: status::Status::default(),
            theme: None,
            dark: None,
            told_theme: None,
            about: None,
            help: None,
            tab_rects: Vec::new(),
            highlight_buttons: Vec::new(),
            setting_rects: Vec::new(),
            confirm_clear: None,
            database: database_view::DatabaseView::default(),
            journal: journal_view::JournalView::default(),
            diagnosis: None,
            jobs: jobs_view::JobsView::default(),
            requests: Vec::new(),
            contexts: tab_values::Contexts::default(),
            scopes: scopes::Scopes::default(),
            duplicating: None,
            merging: Vec::new(),
            ui_id: persist::new_ui_id(),
            focusing: None,
            restore_due: false,
            persistence: Persistence::default(),
        }
    }
}

impl std::fmt::Debug for PlexureApp {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PlexureApp")
            .field("snapshot", &self.snapshot)
            .field("on_change", &self.on_change)
            .finish_non_exhaustive()
    }
}

fn node_identity(graph: &Graph, i: usize) -> BoxIdentity {
    let node = &graph.nodes()[i];
    (BoxKind::Node, node.name.clone(), node.returns.clone())
}

fn parameter_identity(graph: &Graph, i: usize) -> BoxIdentity {
    let parameter = &graph.parameters()[i];
    (
        BoxKind::Parameter,
        parameter.display_name(),
        parameter.ty.clone(),
    )
}

fn table_identity(graph: &Graph, i: usize) -> BoxIdentity {
    let table = &graph.metadata()[i];
    (BoxKind::Table, table.name.clone(), String::new())
}

impl PlexureApp {
    /// Starts from a snapshot. Without a file, the file browser starts out open.
    pub fn from_snapshot(snapshot: Snapshot) -> Self {
        let mut app = Self::default();
        app.files.open = snapshot.root.is_some() && snapshot.file.is_none();
        app.apply(snapshot);
        app
    }

    /// Installs the connection to the session (enables reloading and input).
    /// Adds the plugins (see `plexure-ext`), before anything is shown.
    pub fn with_plugins(mut self, plugins: Vec<Box<dyn plugin::UiPlugin>>) -> Self {
        self.plugins = plugins;
        self
    }

    pub fn with_backend(mut self, backend: impl Backend + 'static) -> Self {
        self.backend = Some(Box::new(backend));
        self
    }

    /// Shows a new snapshot. The view and where boxes were moved to are kept,
    /// unless the graph comes from another file, which is viewed as it was last
    /// time.
    pub fn apply(&mut self, snapshot: Snapshot) {
        // Told by where it is, as its name depends on the root.
        let identity = |s: &Snapshot| {
            let file = s.graph_file.as_deref()?;
            Some(file_key(s.root.as_deref(), file))
        };
        let new_file = identity(&snapshot) != identity(&self.snapshot);
        let new_root = snapshot.root != self.snapshot.root;
        let had_root = self.snapshot.root.is_some();
        // How what is being left is viewed.
        if (new_file && self.snapshot.graph_file.is_some()) || (new_root && had_root) {
            self.save();
        }
        if new_file {
            self.placed.clear();
            self.scene_rect = Rect::ZERO;
            self.tables.clear();
            self.images.clear();
            self.trees.clear();
            self.scopes = scopes::Scopes::default();
            self.plugins.iter_mut().for_each(|p| p.clear());
            self.values.clear();
        }
        let new_graph = new_file || snapshot.graph != self.snapshot.graph;
        self.restore_due = snapshot.awaiting_restore;
        // The session's theme changed: another UI of it chose one.
        if snapshot.dark != self.snapshot.dark {
            self.told_theme = None;
            if let Some(dark) = snapshot.dark
                && self.dark != Some(dark)
            {
                self.theme = Some(dark);
            }
        }
        // Likewise how many runs there may be at once, once what a UI chose
        // before is restored.
        if snapshot.max_runs != self.snapshot.max_runs && !snapshot.awaiting_restore {
            self.told_max_runs = None;
            if snapshot.max_runs > 0 {
                self.max_runs = Some(snapshot.max_runs);
            }
        }
        // Likewise what was chosen for browser nodes.
        if snapshot.pyodide != self.snapshot.pyodide {
            self.told_pyodide = None;
            if let Some(mode) = snapshot.pyodide {
                self.pyodide_mode = mode;
            }
        }
        self.snapshot = snapshot;
        if new_root {
            if had_root {
                self.load_root();
            }
            self.note_root();
        }
        let drawn = self.trees.values().filter(|t| t.open).filter_map(|t| t.run);
        let runs = self
            .snapshot
            .nodes
            .iter()
            .filter_map(|n| match n {
                NodeState::Done { run, .. } => Some(*run),
                _ => None,
            })
            // What nodes displayed, there and in the scopes and tabs.
            .chain(self.snapshot.displays.values().map(|d| d.run))
            .chain(
                (self.snapshot.scopes.iter().flat_map(|s| s.displays.values()))
                    .chain(self.snapshot.contexts.iter().flat_map(|c| c.displays.values()))
                    .map(|d| d.run),
            )
            // Trees keep showing these until their new results are there.
            .chain(drawn)
            .collect();
        self.values.retain_runs(&runs);
        // The session has the contexts of the file and graph as it has them.
        if new_graph {
            self.contexts.resync(&self.snapshot);
        }
        if new_graph {
            self.confirm_clear = None;
            self.database.graph_changed();
            self.drafts.clear();
            self.remembered.clear();
            self.selection.clear();
            self.highlighted = None;
            if new_file {
                self.journal.other_file();
                // The job being made is of another file.
                self.jobs = jobs_view::JobsView::default();
                self.load_file();
            }
            self.relayout();
        }
    }

    /// Puts the root first in the history of roots.
    fn note_root(&mut self) {
        if let Some(root) = &self.snapshot.root {
            file_picker::note_place(&mut self.recent_places, file_picker::PlaceKind::Root, root);
        }
    }

    /// The roots there were, the latest (the current one) first.
    pub fn recent_roots(&self) -> &[String] {
        let roots = self.recent_places.get(&file_picker::PlaceKind::Root);
        roots.map_or(&[], Vec::as_slice)
    }

    /// Lays out the graph: the boxes which were placed before stay where they were
    /// (the user may have moved them), the others are laid out around them.
    fn relayout(&mut self) {
        self.layout = Layout::new(&self.snapshot.graph, &mut self.placed, &[]);
    }

    /// Forgets where every box was placed and lays the whole graph out again, the
    /// open previews too. Shows all of it.
    pub(crate) fn reset_graph_layout(&mut self) {
        self.placed.clear();
        let extras = self.previews.extras(&self.snapshot.graph);
        let boxes: Vec<_> = extras.iter().map(|(_, extra)| *extra).collect();
        self.layout = Layout::new(&self.snapshot.graph, &mut self.placed, &boxes);
        let places = extras
            .into_iter()
            .zip(&self.layout.extras)
            .map(|((name, _), rect)| (name, rect.min));
        self.previews.place(places);
        self.scene_rect = Rect::ZERO;
    }

    /// Whether Ctrl+F is for the app in the frame last drawn: the web page
    /// then keeps the browser's own search from opening.
    pub fn takes_find(&self) -> bool {
        self.docs.shown
    }

    pub fn snapshot(&self) -> &Snapshot {
        &self.snapshot
    }

    /// Why the latest load failed, if it did.
    pub fn error(&self) -> Option<&str> {
        self.snapshot.error.as_deref()
    }

    /// Whether the session cannot be reached.
    pub fn offline(&self) -> bool {
        self.offline
    }

    /// Whether the session can be told and asked things.
    fn connected(&self) -> bool {
        self.backend.is_some() && !self.offline
    }

    /// Whether something can be asked of the run, or done with it: also without the
    /// session if the browser computed it.
    fn reaches(&self, run: u64) -> bool {
        self.backend.is_some() && (!self.offline || is_browser_run(run))
    }

    /// Whether a node can be told to compute: browser nodes also without the
    /// session, where the browser computes them.
    fn can_compute(&self, id: NodeId) -> bool {
        let here = || {
            let backend = self.backend.as_ref();
            backend.is_some_and(|b| b.computes_in_browser())
                && self.pyodide_mode != PyodideMode::Off
                && !self.snapshot.computes_browser_nodes
                && self.snapshot.graph.node(id).is_some_and(|n| n.browser)
        };
        self.connected() || here()
    }

    /// The session can no longer be reached: what was asked will not be answered.
    fn disconnected(&mut self) {
        self.tables.values_mut().for_each(|v| v.stop_waiting());
        self.table_copy.iter_mut().for_each(|c| c.stop_waiting());
        self.images.values_mut().for_each(|v| v.stop_waiting());
        self.values.forget_unanswered();
        self.plugins.iter_mut().for_each(|p| p.stop_waiting());
        self.file_picker = None;
        self.export_dialog = None;
        self.confirm_clear = None;
        self.database.stop_waiting();
        self.journal.stop_waiting();
    }

    /// The session can be reached again. It may be another one, as after a restart
    /// of the server, which numbers its runs like the one before: everything
    /// fetched is asked for anew, and the session told what it was told before.
    fn reconnected(&mut self) {
        self.tables.values_mut().for_each(|v| v.unload());
        self.images.values_mut().for_each(|v| v.unload());
        self.trees.values_mut().for_each(|v| v.run = None);
        self.plugins.iter_mut().for_each(|p| p.unload());
        self.values.clear();
        self.files.refresh();
        self.demanded = None;
        self.contexts.forget();
        self.told_theme = None;
        self.told_pyodide = None;
        self.told_max_runs = None;
    }

    /// What is done when the file changes.
    pub fn on_change(&self) -> OnChange {
        self.on_change
    }

    /// Whether the Reload button is highlighted, as the file changed.
    pub fn reload_needed(&self) -> bool {
        self.on_change == OnChange::Highlight && self.snapshot.changed
    }

    /// Whether the UI was dark last frame.
    pub fn dark(&self) -> Option<bool> {
        self.dark
    }

    /// The lines of the memory tooltip, once the memory used is known.
    pub fn memory_lines(&self) -> Vec<String> {
        let web = cfg!(target_arch = "wasm32");
        let stats = self.status.stats.as_ref();
        stats.map_or_else(Vec::new, |s| status::breakdown(s, web))
    }

    /// Whether what is related to the selection is highlighted too.
    pub fn highlighting(&self) -> bool {
        self.highlighting
    }

    /// What highlighting includes when it is on.
    pub fn highlight_settings(&self) -> &HighlightSettings {
        &self.highlight_settings
    }

    pub fn highlight(&self) -> Highlight {
        let (selection, settings) = self.highlight_key();
        Highlight::of(&self.snapshot.graph, &selection, settings.as_ref())
    }

    fn highlight_key(&self) -> HighlightKey {
        let settings = self.highlighting.then(|| self.highlight_settings.clone());
        (self.selection.clone(), settings)
    }

    /// [`Self::highlight`], only found again when something else is asked: with
    /// many nodes it is too much work for every frame. A new graph forgets it.
    fn current_highlight(&mut self) -> Rc<Highlight> {
        let key = self.highlight_key();
        match &self.highlighted {
            Some((found_for, highlight)) if *found_for == key => highlight.clone(),
            _ => {
                let highlight = Rc::new(self.highlight());
                self.highlighted = Some((key, highlight.clone()));
                highlight
            }
        }
    }

    /// What the statistics of the file shown are kept by.
    fn statistics_file(&self) -> String {
        let file = self.snapshot.graph_file.as_deref().unwrap_or_default();
        file_key(self.snapshot.root.as_deref(), file)
    }

    /// Selects something alone, or clears the selection if it is all there is.
    fn toggle_selection(&mut self, what: Selection) {
        if self.selection.boxes() == [what] {
            self.selection.clear();
        } else {
            self.selection.only(what);
        }
    }

    /// A click on something: Shift or Ctrl adds it to the selection or takes it
    /// out, else it is the only one selected.
    fn click_selection(&mut self, what: Selection, modifiers: egui::Modifiers) {
        if modifiers.shift || modifiers.command {
            self.selection.toggle(what);
        } else {
            self.toggle_selection(what);
        }
    }

    /// Every box of the graph.
    fn every_box(&self) -> Vec<Selection> {
        let graph = &self.snapshot.graph;
        let nodes = graph.nodes().iter().map(|n| Selection::Node(n.id));
        let parameters = graph.parameters().iter().map(|p| {
            Selection::Parameter(ParamKey::Explicit { parameter: p.id })
        });
        let tables = graph.metadata().iter().map(|t| Selection::Table(t.id));
        nodes.chain(parameters).chain(tables).collect()
    }

    /// The place of a box in the graph, if what is selected is one: not the row of
    /// an implicit parameter.
    fn box_rect(&self, what: Selection) -> Option<Rect> {
        match what {
            Selection::Node(node) => self.layout.nodes.get(node.0).copied(),
            Selection::Parameter(ParamKey::Explicit { parameter }) => {
                self.layout.parameters.get(parameter.0).copied()
            }
            Selection::Parameter(ParamKey::Implicit { .. }) => None,
            Selection::Table(table) => self.layout.tables.get(table.0).copied(),
        }
    }

    /// The boxes of the graph the rectangle (graph units) touches.
    fn boxes_in(&self, band: Rect) -> Vec<Selection> {
        let touched = |what: &Selection| self.box_rect(*what).is_some_and(|r| r.intersects(band));
        self.every_box().into_iter().filter(touched).collect()
    }

    /// Moves a box (and the preview of a node) by `delta`, and keeps its place.
    fn move_box(&mut self, what: Selection, delta: Vec2) {
        let graph = &self.snapshot.graph;
        let (identity, rect, vertex) = match what {
            Selection::Node(NodeId(i)) => {
                let Some(rect) = self.layout.nodes.get_mut(i) else {
                    return;
                };
                *rect = rect.translate(delta);
                let name = graph.nodes()[i].name.clone();
                self.previews.shift(&name, delta);
                (node_identity(graph, i), *rect, Vertex::Node(NodeId(i)))
            }
            Selection::Parameter(ParamKey::Explicit { parameter }) => {
                let i = parameter.0;
                let Some(rect) = self.layout.parameters.get_mut(i) else {
                    return;
                };
                *rect = rect.translate(delta);
                (parameter_identity(graph, i), *rect, Vertex::Parameter(parameter))
            }
            Selection::Parameter(ParamKey::Implicit { .. }) => return,
            Selection::Table(MetadataId(i)) => {
                let Some(rect) = self.layout.tables.get_mut(i) else {
                    return;
                };
                *rect = rect.translate(delta);
                (table_identity(graph, i), *rect, Vertex::Table(MetadataId(i)))
            }
        };
        self.placed.insert(identity, rect.min);
        self.layout.reroute(graph, vertex);
    }

    /// Lays the selected boxes out again, everything else staying where it is. Their
    /// open previews go next to them again.
    pub(crate) fn reset_selected_layout(&mut self) {
        let graph = &self.snapshot.graph;
        for what in self.selection.boxes() {
            match *what {
                Selection::Node(NodeId(i)) => {
                    self.placed.remove(&node_identity(graph, i));
                    self.previews.forget_place(&graph.nodes()[i].name);
                }
                Selection::Parameter(ParamKey::Explicit { parameter }) => {
                    self.placed.remove(&parameter_identity(graph, parameter.0));
                }
                Selection::Parameter(ParamKey::Implicit { .. }) => {}
                Selection::Table(MetadataId(i)) => {
                    self.placed.remove(&table_identity(graph, i));
                }
            }
        }
        self.relayout();
    }

    /// Where the nodes and explicit parameters are, in graph coordinates.
    pub fn layout(&self) -> &Layout {
        &self.layout
    }

    /// From graph coordinates (see [`Self::layout`]) to the screen.
    pub fn graph_to_screen(&self) -> TSTransform {
        self.graph_to_screen
    }

    /// What is chosen for browser nodes in the browser.
    pub fn pyodide_mode(&self) -> PyodideMode {
        self.pyodide_mode
    }

    /// How many runs of node functions are underway at once at the most: what
    /// the session has, else what was chosen, else the default.
    pub fn max_runs(&self) -> usize {
        match self.snapshot.max_runs {
            0 => self.max_runs.unwrap_or(plexure_core::DEFAULT_MAX_RUNS),
            n => n,
        }
    }

    /// Where the toolbar widgets were drawn last frame.
    pub fn toolbar_rects(&self) -> ToolbarRects {
        self.toolbar
    }

    /// Where the fields of the parameters were drawn last frame, by label.
    pub fn input_rects(&self) -> &[(String, Rect)] {
        &self.input_rects
    }

    /// Where the entries of the open dropdown of a parameter were drawn last
    /// frame, as `label: option`.
    pub fn choice_rects(&self) -> &[(String, Rect)] {
        &self.choice_rects
    }

    /// Where the "Show table" buttons were drawn last frame, by label: the node
    /// name, or e.g. `node['a']` inside a tree.
    pub fn table_button_rects(&self) -> &[(String, Rect)] {
        &self.table_buttons
    }

    /// What the data frame tabs in view showed last frame.
    pub fn shown_tables(&self) -> Vec<ShownTable> {
        self.tables
            .values()
            .filter_map(|t| t.shown().cloned())
            .collect()
    }

    /// Where the highlight buttons were drawn last frame: `graph highlight`,
    /// `graph settings` and the same for `outputs`.
    pub fn highlight_button_rects(&self) -> &[(String, Rect)] {
        &self.highlight_buttons
    }

    /// Where the tabs were drawn last frame, by title.
    pub fn tab_rects(&self) -> &[(String, Rect)] {
        &self.tab_rects
    }

    /// Where the controls choosing how plots are shown, in the bars of their tabs,
    /// were drawn last frame, by their label, such as `interactive node`.
    pub fn setting_rects(&self) -> &[(String, Rect)] {
        &self.setting_rects
    }

    /// Where the "Show image" buttons were drawn last frame, by node name.
    pub fn image_button_rects(&self) -> &[(String, Rect)] {
        &self.image_buttons
    }

    /// What the image tabs in view showed last frame.
    pub fn shown_images(&self) -> Vec<ShownImage> {
        self.images
            .values()
            .filter_map(|i| i.shown().cloned())
            .chain(self.plugins.iter().flat_map(|p| p.shown_images()))
            .collect()
    }

    /// Where the "Show value" buttons were drawn last frame, by node name.
    pub fn value_button_rects(&self) -> &[(String, Rect)] {
        &self.value_buttons
    }

    /// What the tree tabs in view showed last frame.
    pub fn shown_values(&self) -> Vec<ShownValue> {
        self.trees
            .values()
            .filter_map(|t| t.shown().cloned())
            .collect()
    }

    /// Where the rows of the file browser were drawn last frame, by path
    /// below the root; directories end in `/`.
    pub fn file_rows(&self) -> &[(String, Rect)] {
        self.files.rows()
    }

    /// When the runs which ended started, as the Runs tab writes it, by node.
    pub fn run_times(&self) -> Vec<(String, String)> {
        let time = |record: &plexure_core::RunRecord| {
            let started = plexure_core::time_of_day(record.started_ms, &self.zone);
            (record.node.clone(), started)
        };
        self.runs.iter().map(time).collect()
    }

    /// What the output table says, by node name.
    pub fn output_texts(&self) -> Vec<(String, String)> {
        self.snapshot
            .graph
            .nodes()
            .iter()
            .map(|n| (n.name.clone(), live_view::output_text(self, n.id)))
            .collect()
    }

    /// Gives a parameter a value in the scope the inputs show.
    fn set_parameter(&mut self, ctx: &Context, key: ParamKey, text: Option<String>) {
        // Such as of a field left because it was disabled.
        if self.offline {
            return;
        }
        let context = self.panel_address();
        // Shown right away; the next snapshot has the authoritative value.
        let scope = self.selected_scope().map(|s| s.id);
        let found = self.snapshot.scopes.iter_mut().find(|s| Some(s.id) == scope);
        let main = found.as_ref().is_none_or(|s| s.main);
        if let Some(scope) = found {
            match scope.values.iter_mut().find(|(k, _)| *k == key) {
                Some((_, value)) => value.clone_from(&text),
                None => scope.values.push((key, text.clone())),
            }
            if let Some(param) = scope.params.iter_mut().find(|p| p.key == key) {
                param.state.text.clone_from(&text);
                param.state.error = None;
                param.state.entered = true;
            }
        }
        if main && let Some(param) = self.snapshot.params.iter_mut().find(|p| p.key == key) {
            param.state.text.clone_from(&text);
            param.state.error = None;
            param.state.entered = true;
        }
        if let Some(backend) = &mut self.backend {
            backend.send(ctx, UiAction::SetParameter { key, text, context });
        }
        ctx.request_repaint();
    }

    /// Whether the scope the inputs show sets a parameter itself.
    fn is_set(&self, param: &Param) -> bool {
        match self.selected_scope() {
            Some(scope) => scope.values.iter().any(|(key, _)| *key == param.key),
            None => param.state.entered,
        }
    }

    /// Has the scope the inputs show take a parameter from above again.
    fn unset_parameter(&mut self, ctx: &Context, key: ParamKey) {
        if self.offline {
            return;
        }
        let context = self.panel_address();
        self.drafts.remove(&key);
        // Shown right away, like a value which is set.
        let scope = self.selected_scope().map(|s| s.id);
        if let Some(scope) = self.snapshot.scopes.iter_mut().find(|s| Some(s.id) == scope) {
            scope.values.retain(|(k, _)| *k != key);
        }
        if let Some(backend) = &mut self.backend {
            backend.send(ctx, UiAction::UnsetParameter { key, context });
        }
        ctx.request_repaint();
    }

    /// Picks up new snapshots and checks for changes of the file, if chosen. Whether
    /// there was a new snapshot.
    fn drive_backend(&mut self, ctx: &Context) -> bool {
        let restore = std::mem::take(&mut self.restore_due).then(|| self.restore_request());
        // A session being restored is told the theme with that.
        let theme = self.dark.filter(|&dark| {
            !self.snapshot.awaiting_restore
                && self.snapshot.dark != Some(dark)
                && self.told_theme != Some(dark)
        });
        let mode = self.pyodide_mode;
        let tell_mode = !self.snapshot.awaiting_restore
            && !self.snapshot.computes_browser_nodes
            && self.snapshot.pyodide.unwrap_or_default() != mode
            && self.told_pyodide != Some(mode);
        // What the user chose, unless the command line fixed it.
        let tell_runs = self.max_runs.filter(|&n| {
            !self.snapshot.awaiting_restore
                && !self.snapshot.max_runs_fixed
                && self.snapshot.max_runs != n
                && self.told_max_runs != Some(n)
        });
        let Some(backend) = &mut self.backend else {
            return false;
        };
        if let Some(restore) = restore {
            backend.send(ctx, UiAction::Restore(restore));
        }
        if let Some(dark) = theme {
            self.told_theme = Some(dark);
            backend.send(ctx, UiAction::SetTheme { dark });
        }
        if let Some(n) = tell_runs {
            self.told_max_runs = Some(n);
            backend.send(ctx, UiAction::SetMaxRuns { n });
        }
        if tell_mode && backend.computes_in_browser() {
            self.told_pyodide = Some(mode);
            backend.send(ctx, UiAction::SetPyodide { mode });
        }
        let now = ctx.input(|i| i.time);
        backend.watch(ctx, self.on_change);
        if self.status.due(now) {
            backend.ask(ctx, UiQuery::Stats);
        }
        let mut pages = Vec::new();
        let mut images = Vec::new();
        let mut frames = Vec::new();
        for reply in backend.poll_replies(ctx) {
            match reply {
                UiReply::Value(value) => self.values.receive(value),
                UiReply::Dir(listing) => self.files.receive(listing),
                UiReply::Paths(listing) => {
                    if let Some(picker) = &mut self.file_picker {
                        picker.receive(listing);
                    }
                }
                UiReply::Doc(doc) => self.files.receive_doc(doc),
                UiReply::Search(search) => self.files.receive_search(search),
                UiReply::Stats(stats) => self.status.stats = Some(stats),
                UiReply::Database(reply) => self.database.receive(reply),
                UiReply::Journal(reply) => self.journal.receive(reply),
                UiReply::Diagnose(report) => {
                    // Its window may have been closed meanwhile.
                    if let Some(diagnosis) = &mut self.diagnosis {
                        diagnosis.receive(report);
                    }
                }
                UiReply::Plugin(data) => {
                    if let Some(plugin) = self
                        .plugins
                        .iter_mut()
                        .find(|p| p.name() == data.query.plugin)
                    {
                        plugin.receive(&data);
                    }
                }
                UiReply::PluginAll(data) => {
                    if let Some(plugin) = self
                        .plugins
                        .iter_mut()
                        .find(|p| p.name() == data.query.plugin)
                    {
                        plugin.receive_all(&data);
                    }
                }
                UiReply::Page(page) => pages.push(page),
                UiReply::Image(image) => images.push(image),
                UiReply::Frame(frame) => frames.push(frame),
            }
        }
        let snapshot = backend.poll(ctx);
        let offline = backend.offline();
        // After polling, which may hear of more from a browser's worker.
        for update in backend.poll_logs(ctx) {
            self.log.records.receive(update);
        }
        let run_updates = backend.poll_runs(ctx);
        let new_snapshot = snapshot.is_some();
        if offline != self.offline {
            self.offline = offline;
            if offline {
                self.disconnected();
            } else {
                self.reconnected();
            }
            // What was drawn before may be of the other state.
            ctx.request_repaint();
        }
        if let Some(snapshot) = snapshot {
            self.received = now;
            self.apply(snapshot);
            // To be applied in another frame.
            if self.theme.is_some() && self.theme != self.dark {
                ctx.request_repaint();
            }
        }
        // Of the file shown now, which the snapshot may have changed.
        let file = self.statistics_file();
        for update in run_updates {
            self.statistics.count(&file, &update);
            self.runs.receive(update);
        }
        for page in pages {
            self.copy_receive(ctx, &page);
            for table in self.tables.values_mut() {
                table.receive(&page);
            }
        }
        for image in images {
            // Several tabs can show what one overlay node draws.
            if image.query.overlay {
                for view in self.images.values_mut().filter(|v| v.awaits(&image.query)) {
                    view.receive(image.clone());
                }
                continue;
            }
            // Moved rather than copied: it can be large.
            if self.previews.awaits(&image.query) {
                self.previews.receive(ctx, &image);
            }
            let mut views = self.images.values_mut();
            if let Some(view) = views.find(|v| v.awaits(&image.query)) {
                view.receive(image);
            }
        }
        for frame in frames {
            let mut live = self.images.values_mut().filter_map(|v| v.live.as_mut());
            if let Some(live) = live.find(|l| l.awaits(&frame)) {
                live.receive(frame);
                ctx.request_repaint();
            }
        }
        new_snapshot
    }

    /// Makes egui look as chosen, and notes how that is.
    fn apply_theme(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        if let Some(dark) = self.theme {
            let theme = if dark {
                egui::Theme::Dark
            } else {
                egui::Theme::Light
            };
            if ctx.options(|o| o.theme_preference) != theme.into() {
                ctx.set_theme(theme);
                // The decorations of the native window too.
                ctx.send_viewport_cmd(egui::ViewportCommand::SetTheme(if dark {
                    egui::SystemTheme::Dark
                } else {
                    egui::SystemTheme::Light
                }));
                // `ui` was made with the previous style.
                ui.set_style(ctx.global_style());
                ctx.request_repaint();
            }
        }
        self.dark = Some(ctx.theme() == egui::Theme::Dark);
    }

    /// Draws the whole UI into `ui`.
    pub fn show(&mut self, ui: &mut Ui) {
        table_widget::set_local_zone(ui.ctx(), &self.zone);
        self.apply_theme(ui);
        let new_snapshot = self.drive_backend(&ui.ctx().clone());
        let fullscreen = self.docking.fullscreen.is_some();
        if !fullscreen {
            self.show_toolbar(ui);
        }
        let title = window_title(&self.snapshot);
        if title != self.title {
            self.title.clone_from(&title);
            ui.ctx()
                .send_viewport_cmd(egui::ViewportCommand::Title(title));
        }
        if !fullscreen {
            ui.separator();
        }

        if let Some(error) = self.snapshot.error.as_ref().filter(|_| !fullscreen) {
            let color = ui.visuals().error_fg_color;
            ui.colored_label(
                color,
                egui::RichText::new("Failed to load the graph").strong(),
            );
            egui::ScrollArea::vertical()
                .id_salt("load-error")
                .max_height(ui.available_height() * 0.5)
                .auto_shrink([false, true])
                .show(ui, |ui| {
                    ui.add(
                        egui::Label::new(egui::RichText::new(error).monospace().color(color))
                            .selectable(true),
                    );
                });
            ui.separator();
        }
        self.show_awaited_scope(ui.ctx().input(|i| i.time));
        self.pin_to_made_scopes(ui.ctx().input(|i| i.time));
        self.sync_dock();
        self.forget_shown();
        self.share_overlays(ui);
        self.sync_contexts(ui.ctx());
        self.tell_demand(ui.ctx());
        self.docs.shown = false;
        dock::show(self, ui);
        self.merge_tabs(ui.ctx());
        if let Some(tab) = self.duplicating.take() {
            self.duplicate(ui.ctx(), &tab);
        }
        self.handle_requests(ui.ctx());
        session_settings::show(self, ui.ctx());
        export_dialog::show(self, ui.ctx());
        table_copy::show(self, ui.ctx());
        file_picker::show(self, ui.ctx());
        clear_dialog::show(self, ui.ctx());
        database_view::dialog(self, ui.ctx());
        journal_view::dialogs(self, ui.ctx());
        diagnose_view::show(self, ui.ctx());
        if let Some(window) = &mut self.about
            && !about::show(window, ui.ctx())
        {
            self.about = None;
            ui.ctx().request_repaint();
        }
        help::show(self, ui.ctx());
        self.request_values(ui.ctx());
        self.autosave(ui.ctx(), new_snapshot);
    }

    /// Everything noted while drawing, of which only what is in view is drawn.
    fn forget_shown(&mut self) {
        self.input_rects.clear();
        self.choice_rects.clear();
        self.table_buttons.clear();
        self.image_buttons.clear();
        self.value_buttons.clear();
        self.tab_rects.clear();
        self.highlight_buttons.clear();
        self.setting_rects.clear();
        self.files.forget_rows();
        self.tables.values_mut().for_each(|v| v.forget_shown());
        self.images.values_mut().for_each(|v| v.forget_shown());
        self.trees.values_mut().for_each(|v| v.forget_shown());
        self.plugins.iter_mut().for_each(|p| p.forget_shown());
    }

    /// Makes the tabs match what is open.
    fn sync_dock(&mut self) {
        let tables = self.tables.iter().filter(|(_, v)| v.open);
        let images = self.images.iter().filter(|(_, v)| v.open);
        let trees = self.trees.iter().filter(|(_, v)| v.open);
        let documents: Vec<Tab> = trees
            .map(|(key, _)| Tab::Value(key.clone()))
            .chain(tables.map(|(target, _)| Tab::Table(target.clone())))
            .chain(images.map(|(target, _)| Tab::Image(target.clone())))
            .chain(self.plugins.iter().flat_map(|plugin| {
                let name = plugin.name();
                plugin.tabs().into_iter().map(move |tab| Tab::Plugin {
                    plugin: name.to_owned(),
                    key: tab.key,
                })
            }))
            .collect();
        self.plugins.iter_mut().for_each(|p| p.sync());
        for image in self.images.values_mut().filter(|v| !v.open) {
            image.unload();
        }
        for table in self.tables.values_mut().filter(|v| !v.open) {
            table.unload();
        }
        for tree in self.trees.values_mut().filter(|v| !v.open) {
            tree.run = None;
        }
        let files = self.files.open && self.snapshot.root.is_some();
        self.docking.sync(files, &documents);
    }

    /// Tells the backend which results are in view, if that changed: for lazy
    /// nodes, hidden tabs count; those of stored results do not. And which
    /// are in a tab in front (the active tab of its dock node), which are
    /// computed first.
    fn tell_demand(&mut self, ctx: &Context) {
        let lazy = self.snapshot.graph.has_lazy();
        // Tabs shown from a context of their own are in view there.
        let tables = (self.tables.iter())
            .filter(|(t, v)| v.open && !t.stored && v.fixed.context().is_none());
        let images = (self.images.iter()).filter(|(_, v)| v.open && v.fixed.context().is_none());
        let trees = (self.trees.iter()).filter(|(_, v)| v.open && v.fixed.context().is_none());
        // What nodes displayed is no result in view.
        let named = |node: &String| !value_view::split_key(node).1;
        let nodes: BTreeSet<String> = tables
            .map(|(target, _)| target.node.clone())
            .chain(images.map(|(target, _)| target.node.clone()))
            .chain(trees.map(|((node, _), _)| node.clone()))
            .filter(named)
            .chain(
                self.plugins
                    .iter()
                    .flat_map(|plugin| plugin.tabs().into_iter().filter_map(|tab| tab.node)),
            )
            .filter(|_| lazy)
            .collect();
        let visible = self.in_front();
        let demand = Demanded {
            graph_version: self.snapshot.graph_version,
            nodes,
            visible,
        };
        // Nothing to say, unless something was said before.
        let nothing = demand.nodes.is_empty() && demand.visible.is_empty();
        if self.demanded.is_none() && nothing {
            return;
        }
        if self.demanded.as_ref() != Some(&demand)
            && let Some(backend) = &mut self.backend
        {
            backend.send(
                ctx,
                UiAction::Demand {
                    graph_version: demand.graph_version,
                    nodes: demand.nodes.clone(),
                    visible: demand.visible.clone(),
                    context: ROOT_CONTEXT,
                },
            );
            self.demanded = Some(demand);
        }
    }

    /// The nodes whose results are in a tab in front which the root shows:
    /// the active tab of its dock node, in the window or beside it. A tab
    /// with a context is shown from that.
    fn in_front(&self) -> BTreeSet<String> {
        let graph = &self.snapshot.graph;
        let front = |tab: Tab, node: Option<&str>, fixed: &tab_values::Fixed| {
            let node = node.filter(|_| fixed.context().is_none() && self.docking.visible(&tab));
            node.map(|node| tab_values::shown_with(graph, &tab, node))
        };
        let tables = (self.tables.iter()).filter(|(_, v)| v.open);
        let images = (self.images.iter()).filter(|(_, v)| v.open);
        let trees = (self.trees.iter()).filter(|(_, v)| v.open);
        let tables = tables.map(|(target, v)| {
            let tab = Tab::Table(target.clone());
            front(tab.clone(), tab_values::tab_node(&tab), &v.fixed)
        });
        let images = images.map(|(target, v)| {
            let tab = Tab::Image(target.clone());
            front(tab.clone(), tab_values::tab_node(&tab), &v.fixed)
        });
        let trees = trees.map(|(key, v)| {
            let tab = Tab::Value(key.clone());
            front(tab.clone(), tab_values::tab_node(&tab), &v.fixed)
        });
        let plugins = self.plugins.iter().flat_map(|plugin| {
            let name = plugin.name();
            plugin.tabs().into_iter().filter_map(move |tab| {
                let node = tab.node?;
                let shown = Tab::Plugin {
                    plugin: name.to_owned(),
                    key: tab.key,
                };
                self.docking.visible(&shown).then(|| BTreeSet::from([node]))
            })
        });
        tables
            .chain(images)
            .chain(trees)
            .flatten()
            .flatten()
            .chain(plugins.flatten())
            .collect()
    }

    /// Notes that the tab was closed. Of the tabs of one thing, the first is
    /// kept as it was (but for its pin, values and title) to be opened again;
    /// the others go.
    fn close(&mut self, tab: &Tab) {
        match tab {
            Tab::Files => self.files.open = false,
            Tab::Table(target) if target.instance > 0 => {
                self.tables.remove(target);
            }
            Tab::Image(target) if target.instance > 0 => {
                self.images.remove(target);
            }
            Tab::Value(key) if key.1 > 0 => {
                self.trees.remove(key);
            }
            // Its pin, values and title go with it.
            Tab::Table(target) => {
                if let Some(view) = self.tables.get_mut(target) {
                    view.open = false;
                    view.fixed.close();
                }
            }
            Tab::Image(target) => {
                if let Some(view) = self.images.get_mut(target) {
                    view.open = false;
                    view.fixed.close();
                }
            }
            Tab::Value(key) => {
                if let Some(view) = self.trees.get_mut(key) {
                    view.open = false;
                    view.fixed.close();
                }
            }
            Tab::Plugin { plugin, key } => {
                if let Some(plugin) = self.plugins.iter_mut().find(|p| p.name() == plugin) {
                    plugin.set_open(key, false);
                }
            }
            Tab::Graph
            | Tab::Live
            | Tab::Runs
            | Tab::Statistics
            | Tab::Jobs
            | Tab::Database
            | Tab::Journal
            | Tab::Panel { .. }
            | Tab::Logging
            | Tab::Docs => {}
        }
    }

    /// Opens what was asked for, brings it to the front if it is hidden behind
    /// another tab, and else closes it.
    fn handle_requests(&mut self, ctx: &Context) {
        let requests = std::mem::take(&mut self.requests);
        if requests.is_empty() {
            return;
        }
        for Request {
            tab,
            figure,
            fixed: asked,
        } in requests
        {
            let (open, fixed) = match &tab {
                Tab::Table(target) => {
                    let view = self.tables.entry(target.clone()).or_default();
                    (&mut view.open, &mut view.fixed)
                }
                Tab::Image(target) => {
                    let view = self.images.entry(target.clone()).or_default();
                    view.figure = figure;
                    (&mut view.open, &mut view.fixed)
                }
                Tab::Value(key) => {
                    let view = self.trees.entry(key.clone()).or_default();
                    (&mut view.open, &mut view.fixed)
                }
                // A panel, which stays.
                Tab::Jobs => {
                    self.docking.add_panel(tab.clone());
                    self.docking.focus(&tab);
                    continue;
                }
                Tab::Plugin { plugin, key } => {
                    let Some(plugin) = self.plugins.iter_mut().find(|p| p.name() == plugin) else {
                        continue;
                    };
                    let close = plugin.is_open(key) && self.docking.visible(&tab);
                    plugin.set_open(key, !close);
                    self.sync_dock();
                    self.docking.focus(&tab);
                    continue;
                }
                _ => continue,
            };
            let close = *open && self.docking.visible(&tab);
            // Opened with the values asked for.
            if let Some(asked) = asked.filter(|_| !*open) {
                *fixed = asked;
            }
            *open = !close;
            self.sync_dock();
            self.docking.focus(&tab);
        }
        ctx.request_repaint();
    }

    /// Asks for the parts of structured results that were missing while drawing.
    fn request_values(&mut self, ctx: &Context) {
        for query in self.values.take_wanted() {
            if !self.reaches(query.run) {
                // To be wanted again.
                self.values.forget(&query);
            } else if let Some(backend) = &mut self.backend {
                backend.ask(ctx, UiQuery::Value(query));
            }
        }
    }

    fn show_toolbar(&mut self, ui: &mut Ui) {
        status::keep_up(ui.ctx());
        let mut status = std::mem::take(&mut self.status);
        // The status at the right is laid out first, so that it always has room.
        egui::Sides::new()
            .height(24.0)
            .shrink_left()
            .truncate()
            .show(
                ui,
                |ui| self.show_toolbar_items(ui),
                |ui| status::show(&mut status, ui),
            );
        self.status = status;
    }

    fn show_toolbar_items(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            // Said by the name next to it.
            ui.add(egui::Label::new(
                egui::RichText::new(LOGO).heading().strong(),
            ));
            ui.heading(APP_TITLE).on_hover_text(DEFINITION);
            ui.weak(format!("v{}", plexure_core::version()))
                .on_hover_text(format!("commit {}", plexure_core::COMMIT));
            // Early, so that a narrow window does not cut it off.
            if self.offline {
                offline_badge(ui);
            }
            ui.separator();
            if let Some(file) = &self.snapshot.file {
                // Bounded, so that a long path does not push the buttons away.
                ui.scope(|ui| {
                    ui.set_max_width(180.0);
                    ui.add(egui::Label::new(egui::RichText::new(file).strong()).truncate())
                        .on_hover_text(file);
                });
            }
            ui.separator();
            self.view_menu(ui);
            self.help_menu(ui);
            let dark = ui.visuals().dark_mode;
            let toggle = ui.add(egui::Button::new("🌙").selected(dark));
            toggle.widget_info(|| {
                egui::WidgetInfo::selected(egui::Role::Button, true, dark, "Dark mode")
            });
            let toggle = toggle.on_hover_text(
                "Dark mode: switch between the dark and light theme, also for plots",
            );
            let dark_rect = toggle.rect;
            if toggle.clicked() {
                self.theme = Some(!dark);
                ui.ctx().request_repaint();
            }
            ui.separator();
            let can_reload = self.connected() && self.on_change != OnChange::Reload;
            let mut button = egui::Button::new("⟳ Reload");
            let needed = self.reload_needed();
            if needed {
                let color = ui.visuals().warn_fg_color;
                button = button
                    .fill(highlight::tint(color))
                    .stroke(egui::Stroke::new(1.5, color));
            }
            let mut reload = ui.add_enabled(can_reload, button);
            if needed {
                reload = reload.on_hover_text("The file changed since it was loaded");
            }
            reload.widget_info(|| {
                egui::WidgetInfo::labeled(egui::Role::Button, can_reload, "Reload")
            });
            if reload.clicked()
                && let Some(backend) = &mut self.backend
            {
                backend.send(ui.ctx(), UiAction::Reload);
            }
            let open = self.session_settings.is_some();
            let settings = ui.add(egui::Button::new("⚙").selected(open));
            settings.widget_info(|| {
                egui::WidgetInfo::selected(egui::Role::Button, true, open, "Session settings")
            });
            let settings = settings.on_hover_text("Session settings");
            if settings.clicked() {
                self.session_settings =
                    (!open).then(|| session_settings::SessionSettings::below(settings.rect));
                ui.ctx().request_repaint();
            }
            self.toolbar = ToolbarRects {
                reload: reload.rect,
                settings: settings.rect,
                dark: dark_rect,
                // Noted by the window.
                ..self.toolbar
            };
            if self.snapshot.loading {
                spinner::spinner(ui);
            }
            ui.separator();
            // Last, as it is what can best be cut off in a narrow window.
            ui.add(egui::Label::new(self.summary()).truncate());
        });
    }

    /// Which panels are shown, and the way back to the default layout of the tabs.
    fn view_menu(&mut self, ui: &mut Ui) {
        ui.menu_button("View", |ui| {
            if self.snapshot.root.is_some() {
                let mut shown = self.files.open;
                if ui.checkbox(&mut shown, "File browser").changed() {
                    self.files.toggle();
                }
            }
            let panels = PANELS.into_iter().chain(self.plugin_panels());
            for (tab, name) in panels.collect::<Vec<_>>() {
                let mut shown = self.docking.has(&tab);
                if ui.checkbox(&mut shown, name).changed() {
                    if shown {
                        self.docking.add_panel(tab);
                    } else {
                        self.docking.remove(&tab);
                    }
                }
            }
            ui.separator();
            let mut shown = !self.hide_column_types;
            if ui.checkbox(&mut shown, "Column types in tables").changed() {
                self.hide_column_types = !shown;
            }
            ui.separator();
            if ui.button("Reset tab layout").clicked() {
                self.docking.reset();
                ui.close();
            }
        });
    }

    fn help_menu(&mut self, ui: &mut Ui) {
        ui.menu_button("Help", |ui| {
            if ui.button("Documentation").clicked() {
                self.docking.open_in_main(Tab::Docs);
                ui.close();
            }
            if ui.button("About Plexure").clicked() {
                self.about = Some(about::About::default());
                ui.close();
            }
        });
    }

    fn summary(&self) -> String {
        let graph = &self.snapshot.graph;
        let nodes = graph.nodes().len();
        let edges = graph.edges().filter(|e| e.nodes().is_some()).count();
        let explicit = graph.parameters().len();
        let implicit = graph.implicit_parameters().count();
        format!(
            "{nodes} nodes · {edges} edges · {explicit} explicit and {implicit} implicit parameters"
        )
    }

    fn show_graph_tab(&mut self, ui: &mut Ui) {
        highlight_bar::show(self, ui, "graph");
        if !self.snapshot.graph.is_empty() {
            self.show_graph(ui);
        } else if self.snapshot.loading {
            ui.centered_and_justified(|ui| ui.weak("Loading…"));
        } else if self.snapshot.error.is_none() {
            let hint = if self.snapshot.root.is_some() && self.snapshot.file.is_none() {
                "No file loaded: choose a Python file in the file browser (View, File browser)."
            } else {
                "No compute graph: define nodes with @plexure.node() in a Python file."
            };
            ui.centered_and_justified(|ui| {
                ui.weak(hint);
            });
        }
    }

    /// A tab of another size shows more or less of the graph at the same zoom,
    /// from the same top-left corner.
    fn keep_top_left(&mut self, size: Vec2) {
        if let Some([x, y, zoom]) = self.restored_view.take()
            && zoom > 0.0
            && zoom.is_finite()
        {
            self.scene_rect = Rect::from_min_size(pos2(x, y), size / zoom);
        } else if self.scene_rect != Rect::ZERO
            && self.scene_size.x > 0.0
            && self.scene_size.y > 0.0
            && size != self.scene_size
            && size.x > 0.0
            && size.y > 0.0
        {
            let factor = size / self.scene_size;
            self.scene_rect = Rect::from_min_size(
                self.scene_rect.min,
                vec2(
                    self.scene_rect.width() * factor.x,
                    self.scene_rect.height() * factor.y,
                ),
            );
        }
        self.scene_size = size;
    }

    fn show_graph(&mut self, ui: &mut Ui) {
        let highlight = self.current_highlight();
        let version = self.snapshot.graph_version;
        if self.pinned_edge.is_some_and(|(v, _)| v != version)
            || ui.input(|input| input.key_pressed(egui::Key::Escape))
        {
            self.pinned_edge = None;
        }
        let pinned = self.pinned_edge.map(|(_, edge)| edge);
        let marks = self.node_marks();
        let previews = self.update_previews(ui.ctx());
        self.keep_top_left(ui.available_size());
        let area = ui.available_rect_before_wrap();
        self.graph_keys(ui, area);
        self.band_started(ui, area);
        let band = self.band(ui);
        let locked = self.graph_locked;
        // A drag with Shift on empty space draws the band instead of panning.
        let buttons = if self.banding.is_some() {
            egui::DragPanButtons::all()
                - egui::DragPanButtons::PRIMARY
        } else {
            egui::DragPanButtons::all()
        };
        let Self {
            snapshot,
            layout,
            scene_rect,
            graph_to_screen,
            ..
        } = self;
        let scene = egui::Scene::new()
            .zoom_range(0.1..=3.0)
            .drag_pan_buttons(buttons)
            .show(ui, scene_rect, |ui| {
                *graph_to_screen = ui
                    .ctx()
                    .layer_transform_to_global(ui.layer_id())
                    .unwrap_or(TSTransform::IDENTITY);
                let done = graph_view::draw(
                    ui,
                    &snapshot.graph,
                    layout,
                    &highlight,
                    pinned,
                    &marks,
                    locked,
                );
                let shown = graph_preview::draw(ui, layout, &previews);
                if let Some(band) = band {
                    let color = ui.visuals().selection.stroke.color;
                    let painter = ui.painter();
                    painter.rect_filled(band, 0.0, color.gamma_multiply(0.15));
                    painter.rect_stroke(
                        band,
                        0.0,
                        egui::Stroke::new(1.0, color),
                        egui::StrokeKind::Inside,
                    );
                }
                (done, shown)
            });
        let empty_clicked = scene.response.clicked();
        let (interaction, shown) = scene.inner;
        self.band_ended(ui);
        let toggled = interaction
            .preview_toggled
            .and_then(|id| self.snapshot.graph.node(id))
            .map(|node| node.name.clone());
        self.previews.apply(&shown);
        for name in shown.closed.iter().chain(&toggled) {
            self.previews.toggle(name);
            ui.ctx().request_repaint();
        }
        if let Some(edge) = interaction.clicked_edge {
            self.pinned_edge = Some((version, edge));
        } else if interaction.clicked_elsewhere || interaction.clicked.is_some() {
            self.pinned_edge = None;
        }
        if let Some((_, edge)) = self.pinned_edge {
            graph_view::show_pinned(ui, &self.snapshot.graph, &edge);
        }
        if let Some(node) = interaction.switched {
            self.switch_node(ui.ctx(), node);
        }
        if let Some(node) = interaction.stored_clicked {
            live_view::toggle_stored(self, node);
            ui.ctx().request_repaint();
        }
        let modifiers = interaction.modifiers;
        let adding = modifiers.shift || modifiers.command;
        if let Some(what) = interaction.clicked {
            self.click_selection(what, modifiers);
            // The live view was already drawn with the old selection.
            ui.ctx().request_repaint();
        } else if empty_clicked && interaction.clicked_edge.is_none() && !adding {
            self.selection.clear();
            ui.ctx().request_repaint();
        }
        if let Some(what) = interaction.menu_opened
            && !self.selection.contains(what)
        {
            self.selection.only(what);
            ui.ctx().request_repaint();
        }
        if interaction.reset_selected {
            self.reset_selected_layout();
            ui.ctx().request_repaint();
        }
        if let Some(Dragged { what, delta }) = interaction.dragged {
            // A drag of something not selected selects it (with Shift or Ctrl, in
            // addition to what is).
            if !self.selection.contains(what) {
                if adding {
                    self.selection.add(what);
                } else {
                    self.selection.only(what);
                }
                ui.ctx().request_repaint();
            }
            let moved: Vec<_> = self.selection.boxes().to_vec();
            for what in moved {
                self.move_box(what, delta);
            }
        }
    }

    /// Ctrl+A selects every box and Escape unselects all, while the pointer is over
    /// the graph and no text is being edited.
    fn graph_keys(&mut self, ui: &Ui, area: Rect) {
        let over = ui.input(|i| i.pointer.hover_pos()).is_some_and(|p| area.contains(p));
        if !over || ui.ctx().egui_wants_keyboard_input() {
            return;
        }
        let (all, escape) = ui.input_mut(|input| {
            (
                input.consume_key(egui::Modifiers::COMMAND, egui::Key::A),
                input.key_pressed(egui::Key::Escape),
            )
        });
        if all {
            let boxes = self.every_box();
            self.selection.extend(boxes);
        } else if escape {
            self.selection.clear();
        }
        if all || escape {
            ui.ctx().request_repaint();
        }
    }

    /// Whether Shift and the primary button went down on empty space: that starts the
    /// rubber band.
    fn band_started(&mut self, ui: &Ui, area: Rect) {
        let (pressed, pos, shift) = ui.input(|i| {
            (
                i.pointer.primary_pressed(),
                i.pointer.press_origin(),
                i.modifiers.shift,
            )
        });
        let Some(pos) = pos.filter(|p| pressed && shift && area.contains(*p)) else {
            return;
        };
        let at = self.graph_to_screen.inverse() * pos;
        let on_box = self.layout.boxes().any(|r| r.contains(at));
        if !on_box && !self.previews.covers(at) {
            self.banding = Some(at);
        }
    }

    /// The rectangle of the rubber band being drawn, in graph units.
    fn band(&self, ui: &Ui) -> Option<Rect> {
        let start = self.banding?;
        let end = ui.input(|i| i.pointer.latest_pos())?;
        Some(Rect::from_two_pos(start, self.graph_to_screen.inverse() * end))
    }

    /// Selects what the rubber band touches when the button is released.
    fn band_ended(&mut self, ui: &Ui) {
        if self.banding.is_some() && !ui.input(|i| i.pointer.primary_down()) {
            if let Some(band) = self.band(ui) {
                let touched = self.boxes_in(band);
                self.selection.extend(touched);
            }
            self.banding = None;
            ui.ctx().request_repaint();
        }
    }

    /// Hands on what the nodes await, see [`NodeOverlays`].
    fn share_overlays(&self, ui: &Ui) {
        let since = live_view::since(self, ui);
        let graph = &self.snapshot.graph;
        let name = |id: plexure_core::NodeId| Some(graph.node(id)?.name.clone());
        let running = self.snapshot.running.iter().filter(|run| !run.stale);
        let progress = running
            .filter_map(|run| Some((name(run.node)?, Awaited::Progress(run.progress?, since))));
        let blocked = self
            .snapshot
            .nodes
            .iter()
            .enumerate()
            .filter_map(|(i, state)| {
                let blocked = matches!(state, NodeState::Blocked { .. });
                let name = name(plexure_core::NodeId(i)).filter(|_| blocked)?;
                Some((name, Awaited::Confirmation))
            });
        let disabled = self
            .snapshot
            .nodes
            .iter()
            .enumerate()
            .filter_map(|(i, state)| {
                let off = matches!(state, NodeState::Disabled { .. });
                let name = name(plexure_core::NodeId(i)).filter(|_| off)?;
                Some((name, Awaited::Disabled))
            });
        let overlays: BTreeMap<_, _> = progress.chain(blocked).chain(disabled).collect();
        ui.data_mut(|data| {
            data.insert_temp(egui::Id::unique(OVERLAYS), NodeOverlays::new(overlays));
        });
    }

    /// Repaints while computations are underway, to show their elapsed time.
    fn keep_time(&self, ctx: &Context) {
        if !self.snapshot.running.is_empty() {
            ctx.request_repaint_after(std::time::Duration::from_millis(100));
        }
    }
}

/// What is to be said on top of the previous result of a node.
#[derive(Clone, Copy)]
enum Awaited {
    /// How far its run is, and the seconds since that was so.
    Progress(plexure_core::Progress, f64),
    /// Nothing happens until the user confirms.
    Confirmation,
    /// It is disabled: nothing happens until it is enabled.
    Disabled,
}

/// That by node name, for what is drawn without the app at hand.
type NodeOverlays = std::sync::Arc<BTreeMap<String, Awaited>>;
const OVERLAYS: &str = "plexure-overlays";

/// Says in the toolbar that the server cannot be reached.
fn offline_badge(ui: &mut Ui) {
    egui::Frame::new()
        .fill(egui::Color32::from_rgb(0xc6, 0x28, 0x28))
        .corner_radius(4.0)
        .inner_margin(egui::Margin::symmetric(6, 1))
        .show(ui, |ui| {
            let text = egui::RichText::new("⚠ OFFLINE")
                .strong()
                .color(egui::Color32::WHITE);
            ui.label(text).on_hover_text(
                "The server cannot be reached; trying again. What needs it is disabled.",
            );
        });
}

/// A spinner on top of what is shown, while it is computed again.
pub(crate) fn updating_overlay(ui: &mut Ui, area: Rect, label: &str) {
    const SIZE: f32 = 32.0;
    let center = area.center();
    let backdrop = ui.visuals().window_fill.gamma_multiply(0.85);
    // Of the node, also for what is inside its result.
    let node = label.split('[').next().unwrap_or(label);
    let overlays = ui.data(|data| data.get_temp::<NodeOverlays>(egui::Id::unique(OVERLAYS)));
    let awaited = overlays.as_ref().and_then(|all| all.get(node)).copied();
    let still = match awaited {
        Some(Awaited::Confirmation) => Some("outdated: waiting for confirmation"),
        Some(Awaited::Disabled) => Some("disabled"),
        _ => None,
    };
    if let Some(text) = still {
        let font = egui::TextStyle::Body.resolve(ui.style());
        let color = ui.visuals().strong_text_color();
        let painter = ui.painter_at(area);
        let galley = painter.layout_no_wrap(text.into(), font, color);
        let rect = Rect::from_center_size(center, galley.size());
        painter.rect_filled(rect.expand(6.0), 4.0, backdrop);
        painter.galley(rect.min, galley, color);
        let id = egui::Id::unique(("outdated", label, ui.scope_id()));
        let response = ui.interact(rect, id, egui::Sense::hover());
        response.widget_info(|| {
            egui::WidgetInfo::labeled(egui::Role::Label, true, format!("{label} is {text}"))
        });
        return;
    }
    ui.painter_at(area)
        .circle_filled(center, SIZE * 0.8, backdrop);
    let rect = Rect::from_center_size(center, egui::Vec2::splat(SIZE));
    spinner::paint_at(ui, rect);
    if let Some(Awaited::Progress(progress, since)) = awaited {
        let width = (area.width() - 16.0).min(240.0);
        let top = center.y + SIZE;
        let below = Rect::from_x_y_ranges(
            center.x - width / 2.0..=center.x + width / 2.0,
            top..=top + ui.spacing().interact_size.y,
        );
        if width > 40.0 && area.contains_rect(below) {
            ui.painter().rect_filled(below, 4.0, backdrop);
            let mut child = ui.new_child(egui::UiBuilder::new().max_rect(below));
            live_view::progress_bar(&mut child, &progress, since, width);
        }
    }
    let id = egui::Id::unique(("updating", label, ui.scope_id()));
    let response = ui.interact(rect, id, egui::Sense::hover());
    response.widget_info(|| {
        egui::WidgetInfo::labeled(
            egui::Role::ProgressIndicator,
            true,
            format!("updating {label}"),
        )
    });
}

impl eframe::App for PlexureApp {
    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        egui::CentralPanel::default().show(ui, |ui| self.show(ui));
        self.keep_time(ui.ctx());
    }
}

#[cfg(any(test, feature = "testing"))]
pub mod testing;
#[cfg(test)]
mod tests;

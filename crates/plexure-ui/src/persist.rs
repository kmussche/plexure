//! Keeping everything as it was across restarts. The app turns how things are
//! viewed, and the values entered, into entries of JSON text by key, which a
//! frontend keeps in a [`Store`]. Results are not kept: they are computed again.
//!
//! Increase [`plexure_core::SCHEMA_VERSION`] when changing the meaning or shape of
//! anything stored here. The entry of the settings is kept across versions: give a
//! setting whose meaning or shape changes another name.
//!
//! The keys are `settings` ([`SETTINGS_KEY`]), `global`, `root:<root directory>`
//! and `file:<`[`file_key`]`>`.

use crate::dock::Tab;
use crate::image_view::ImageView;
use crate::log_view::LogFilter;
use crate::row_items::RowItem;
use crate::scopes::Scopes;
use crate::table_view::TableView;
use crate::table_widget::TableSettings;
use crate::value_view::{Target, TreeKey, ValueView};
use crate::{BoxIdentity, BoxKind, GraphSelection, HighlightSettings, OnChange, PlexureApp, Selection};
use egui::{Context, Pos2, Rect, pos2, vec2};
use egui_dock::DockState;
use plexure_core::{
    Graph, PyodideMode, Restore, SETTINGS_KEY, SavedSelection, Selected, file_key,
};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

/// Where a frontend keeps the state of the app.
pub trait Store {
    /// Writes entries, replacing those with the same keys.
    fn write(&mut self, entries: &[(String, String)]);
}

/// The least time between writes, in seconds.
const SAVE_INTERVAL: f64 = 0.25;

const GLOBAL: &str = "global";
const ROOT: &str = "root:";
const FILE: &str = "file:";

/// Where the window of the native app is.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Window {
    pub size: [f32; 2],
    /// Not known everywhere.
    pub position: Option<[f32; 2]>,
    pub maximized: bool,
}

impl Window {
    /// The one in stored entries.
    pub fn load(entries: &BTreeMap<String, String>) -> Option<Self> {
        parse::<Global>(entries, GLOBAL)?.window
    }
}

/// What the user chose, as opposed to how things were left: it survives another
/// schema version.
#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct Settings {
    on_change: OnChange,
    /// What was chosen for browser nodes in the browser.
    pyodide: PyodideMode,
    /// How many runs of node functions the user chose to have underway at
    /// once; `None` is the session's.
    max_runs: Option<usize>,
    /// Whether the dark theme was chosen; `None` follows the system.
    dark: Option<bool>,
    highlighting: bool,
    highlight: HighlightSettings,
    hide_parameter_nodes: bool,
    /// Whether dragging a box of the graph pans instead of moving it.
    graph_locked: bool,
    /// What the rows of the output table have; `None` is the default.
    row_items: Option<BTreeSet<RowItem>>,
    hide_pixel_tooltip: bool,
    hide_column_types: bool,
    /// What the log panel shows.
    log: LogFilter,
}

impl Settings {
    /// The stored ones, field by field: one which is unknown or cannot be read
    /// is its default.
    fn load(entries: &BTreeMap<String, String>) -> Self {
        let mut stored: serde_json::Map<String, serde_json::Value> =
            parse(entries, SETTINGS_KEY).unwrap_or_default();
        let read = |fields| serde_json::from_value::<Self>(serde_json::Value::Object(fields));
        stored.retain(|name, value| read([(name.clone(), value.clone())].into_iter().collect()).is_ok());
        read(stored).unwrap_or_default()
    }
}

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct Global {
    /// What the UI calls itself to sessions.
    ui: Option<String>,
    /// Which sections of the Control tab are open.
    sections: crate::live_view::Sections,
    /// How the Statistics tab is viewed.
    statistics: TableSettings,
    /// The folders picked from before, the latest first, by what they were for.
    recent_places: crate::file_picker::Places,
    /// The docking layout last used, without the tabs of documents. For files
    /// without a layout of their own.
    layout: Option<DockState<Tab>>,
    window: Option<Window>,
}

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct Root {
    /// The chosen file, below the root.
    file: Option<String>,
    browser_open: bool,
    /// Whether the file browser showed the files with nodes rather than the tree.
    browser_modules: bool,
    /// Which directories of the file browser were opened or closed.
    dirs: BTreeMap<String, bool>,
    /// Which directories are closed in the list of files with nodes.
    closed_modules: BTreeSet<String>,
    /// Whether the file browser was last on the right, and its share of the width.
    browser_place: Option<(bool, f32)>,
}

/// Generic so that it is written from references to the views.
#[derive(Serialize, Deserialize)]
#[serde(default)]
#[serde(bound(
    deserialize = "T: Deserialize<'de> + Default, I: Deserialize<'de> + Default, \
                             V: Deserialize<'de> + Default"
))]
#[serde(bound(serialize = "T: Serialize, I: Serialize, V: Serialize"))]
struct File<T, I, V> {
    /// The selected rows of data frames.
    selections: Vec<SavedSelection>,
    /// Where the boxes of the graph are.
    placed: Vec<(BoxIdentity, [f32; 2])>,
    /// Top-left corner of the graph in view (graph units) and the zoom.
    view: Option<[f32; 3]>,
    /// What each is, and its name or the label of the parameter, in the order of
    /// selection.
    selection: Vec<(BoxKind, String)>,
    /// The one the views follow, which is among them.
    primary: Option<(BoxKind, String)>,
    tables: Vec<(Target, T)>,
    images: Vec<(Target, I)>,
    trees: Vec<(TreeKey, V)>,
    /// What plugins keep of their open tabs: entries by key, by plugin.
    plugins: BTreeMap<String, Vec<(String, serde_json::Value)>>,
    /// The docking layout.
    layout: Option<DockState<Tab>>,
    /// The scope the inputs show.
    scopes: Scopes,
}

impl<T, I, V> Default for File<T, I, V> {
    fn default() -> Self {
        Self {
            selections: Vec::new(),
            placed: Vec::new(),
            view: None,
            selection: Vec::new(),
            primary: None,
            tables: Vec::new(),
            images: Vec::new(),
            trees: Vec::new(),
            plugins: BTreeMap::new(),
            layout: None,
            scopes: Scopes::default(),
        }
    }
}

type StoredFile = File<TableView, ImageView, ValueView>;

/// An entry, unless there is none or it makes no sense.
fn parse<T: DeserializeOwned>(entries: &BTreeMap<String, String>, key: &str) -> Option<T> {
    serde_json::from_str(entries.get(key)?).ok()
}

fn selection_identity(graph: &Graph, selection: Selection) -> Option<(BoxKind, String)> {
    match selection {
        Selection::Node(id) => Some((BoxKind::Node, graph.node(id)?.name.clone())),
        Selection::Parameter(key) => Some((BoxKind::Parameter, graph.parameter_label(key))),
        Selection::Table(id) => Some((BoxKind::Table, graph.table(id)?.name.clone())),
    }
}

fn find_selection(graph: &Graph, (kind, name): &(BoxKind, String)) -> Option<Selection> {
    match kind {
        BoxKind::Node => {
            let node = graph.nodes().iter().find(|n| &n.name == name)?;
            Some(Selection::Node(node.id))
        }
        BoxKind::Parameter => {
            let mut keys = graph.parameter_keys().into_iter();
            let key = keys.find(|&k| &graph.parameter_label(k) == name)?;
            Some(Selection::Parameter(key))
        }
        BoxKind::Table => {
            let table = graph.metadata().iter().find(|t| &t.name == name)?;
            Some(Selection::Table(table.id))
        }
    }
}

/// A name for a UI which none other has: when it was made and, natively, a
/// random number.
pub(crate) fn new_ui_id() -> String {
    use std::hash::{BuildHasher, RandomState};
    let now = jiff::Timestamp::now().as_nanosecond();
    format!("{:016x}", RandomState::new().hash_one(now))
}

/// The state of the app as it is stored.
#[derive(Default)]
pub(crate) struct Persistence {
    /// Everything stored, as last read or written.
    entries: BTreeMap<String, String>,
    store: Option<Box<dyn Store>>,
    /// The window of the native app.
    window: Option<Window>,
    /// Something may have changed since the last save.
    dirty: bool,
    last_save: f64,
}

impl PlexureApp {
    /// Restores what `entries` (read from `store`) say, and keeps the store up to
    /// date from now on.
    pub fn with_store(
        mut self,
        entries: BTreeMap<String, String>,
        store: impl Store + 'static,
    ) -> Self {
        self.persistence = Persistence {
            window: Window::load(&entries),
            entries,
            store: Some(Box::new(store)),
            dirty: true,
            last_save: f64::NEG_INFINITY,
        };
        let settings = Settings::load(&self.persistence.entries);
        self.on_change = settings.on_change;
        // As does what it says about browser nodes.
        if self.snapshot.pyodide.is_none() {
            self.pyodide_mode = settings.pyodide;
        }
        self.max_runs = settings.max_runs;
        self.highlighting = settings.highlighting;
        self.highlight_settings = settings.highlight;
        self.hide_parameter_nodes = settings.hide_parameter_nodes;
        self.graph_locked = settings.graph_locked;
        if let Some(items) = settings.row_items {
            self.row_items = items;
        }
        self.hide_pixel_tooltip = settings.hide_pixel_tooltip;
        self.hide_column_types = settings.hide_column_types;
        self.log.filter = settings.log;
        // A session that has a theme already knows better.
        self.theme = self.theme.or(settings.dark);
        if let Some(global) = parse::<Global>(&self.persistence.entries, GLOBAL) {
            if let Some(ui) = global.ui {
                self.ui_id = ui;
            }
            self.sections = global.sections;
            self.statistics.settings = global.statistics;
            self.recent_places = global.recent_places;
            self.note_root();
            if let Some(layout) = global.layout {
                self.docking.load(layout);
            }
        }
        if let Some(root) = self.stored_root() {
            self.files.open = root.browser_open;
            self.files.dirs_open = root.dirs;
            self.files.modules_closed = root.closed_modules;
            self.files.modules = root.browser_modules;
            if let Some((right, width)) = root.browser_place {
                self.docking.files_right = right;
                self.docking.files_width = width;
            }
        }
        self.load_file();
        self.relayout();
        self
    }

    fn root_key(&self) -> Option<String> {
        Some(format!("{ROOT}{}", self.snapshot.root.as_ref()?))
    }

    /// The key of the file the graph comes from.
    fn graph_key(&self) -> Option<String> {
        let file = self.snapshot.graph_file.as_deref()?;
        let key = file_key(self.snapshot.root.as_deref(), file);
        Some(format!("{FILE}{key}"))
    }

    fn stored_root(&self) -> Option<Root> {
        parse(&self.persistence.entries, &self.root_key()?)
    }

    /// Views the file browser of another root as it was last time. It stays open.
    pub(crate) fn load_root(&mut self) {
        let stored = self.stored_root().unwrap_or_default();
        self.files.modules = stored.browser_modules;
        self.files.reset(stored.dirs, stored.closed_modules);
    }

    /// What a new session is to restore.
    pub(crate) fn restore_request(&self) -> Restore {
        let mut selections = BTreeMap::new();
        for key in self.persistence.entries.keys() {
            let Some(file) = key.strip_prefix(FILE) else {
                continue;
            };
            if let Some(stored) = parse::<StoredFile>(&self.persistence.entries, key) {
                selections.insert(file.to_owned(), stored.selections);
            }
        }
        Restore {
            file: self.stored_root().and_then(|r| r.file),
            selections,
            // How the app looks, also when that follows the system.
            dark: self.theme.or(self.dark),
            // Only of interest where browsers compute.
            pyodide: self
                .backend
                .as_ref()
                .is_some_and(|b| b.computes_in_browser())
                .then_some(self.pyodide_mode),
            max_runs: self.max_runs,
        }
    }

    /// Views the file of the current graph as it was last time.
    pub(crate) fn load_file(&mut self) {
        let Some(key) = self.graph_key() else {
            return;
        };
        let Some(stored) = parse::<StoredFile>(&self.persistence.entries, &key) else {
            return;
        };
        self.placed = stored
            .placed
            .into_iter()
            .map(|(identity, [x, y])| (identity, pos2(x, y)))
            .collect();
        self.scene_rect = Rect::ZERO;
        self.restored_view = stored.view;
        let graph = &self.snapshot.graph;
        let find = |s: &(BoxKind, String)| find_selection(graph, s);
        self.selection = GraphSelection::of(stored.selection.iter().filter_map(find))
            .with_primary(stored.primary.as_ref().and_then(find));
        self.tables = stored.tables.into_iter().collect();
        self.images = stored.images.into_iter().collect();
        self.trees = stored.trees.into_iter().collect();
        self.scopes = stored.scopes;
        let mut kept = stored.plugins;
        for plugin in &mut self.plugins {
            plugin.restore(kept.remove(plugin.name()).unwrap_or_default());
        }
        if let Some(layout) = stored.layout {
            self.docking.load(layout);
        }
    }

    /// Writes what changed since the last time; whether anything did.
    pub fn save(&mut self) -> bool {
        let mut entries = Vec::new();
        let settings = Settings {
            on_change: self.on_change,
            pyodide: self.pyodide_mode,
            max_runs: self.max_runs,
            dark: self.theme,
            highlighting: self.highlighting,
            highlight: self.highlight_settings.clone(),
            hide_parameter_nodes: self.hide_parameter_nodes,
            graph_locked: self.graph_locked,
            row_items: Some(self.row_items.clone()),
            hide_pixel_tooltip: self.hide_pixel_tooltip,
            hide_column_types: self.hide_column_types,
            log: self.log.filter.clone(),
        };
        entries.push((SETTINGS_KEY.to_owned(), serde_json::to_string(&settings)));
        let global = Global {
            ui: Some(self.ui_id.clone()),
            sections: self.sections,
            statistics: self.statistics.settings.clone(),
            recent_places: self.recent_places.clone(),
            layout: Some(self.docking.stored(false)),
            window: self.persistence.window,
        };
        entries.push((GLOBAL.to_owned(), serde_json::to_string(&global)));

        // Until the session has restored, it does not show what is to be kept.
        let restored = !self.snapshot.awaiting_restore;
        if let Some(key) = self.root_key() {
            let chosen = self
                .snapshot
                .file
                .clone()
                .filter(|f| restored && !f.starts_with('/'));
            let root = Root {
                file: chosen.or_else(|| self.stored_root().and_then(|r| r.file)),
                browser_open: self.files.open,
                browser_modules: self.files.modules,
                dirs: self.files.dirs_open.clone(),
                closed_modules: self.files.modules_closed.clone(),
                browser_place: Some((self.docking.files_right, self.docking.files_width)),
            };
            entries.push((key, serde_json::to_string(&root)));
        }

        if let Some(key) = self.graph_key() {
            let graph = &self.snapshot.graph;
            let selections = if restored {
                let saved = |selected: &Selected| {
                    Some(SavedSelection {
                        node: graph.node(selected.table.node)?.name.clone(),
                        path: selected.table.path.clone(),
                        stored: selected.table.stored,
                        values: selected.mark.values.clone(),
                    })
                };
                self.snapshot.selected.iter().filter_map(saved).collect()
            } else {
                parse::<StoredFile>(&self.persistence.entries, &key)
                    .map(|f| f.selections)
                    .unwrap_or_default()
            };
            let mut placed: Vec<_> = self
                .placed
                .iter()
                .map(|(identity, p)| (identity.clone(), [p.x, p.y]))
                .collect();
            // The same every time, to tell whether anything changed.
            placed.sort_by(|a, b| a.0.cmp(&b.0));
            let view = self.scene_rect;
            let file = File {
                selections,
                placed,
                view: (view != Rect::ZERO && view.is_finite() && view.width() > 0.0)
                    .then_some([view.min.x, view.min.y, self.graph_to_screen.scaling]),
                selection: self
                    .selection
                    .boxes()
                    .iter()
                    .filter_map(|s| selection_identity(graph, *s))
                    .collect(),
                primary: self
                    .selection
                    .primary()
                    .and_then(|s| selection_identity(graph, s)),
                tables: self.tables.iter().map(|(t, v)| (t.clone(), v)).collect(),
                images: self.images.iter().map(|(t, v)| (t.clone(), v)).collect(),
                trees: self.trees.iter().map(|(n, v)| (n.clone(), v)).collect(),
                plugins: self
                    .plugins
                    .iter()
                    .map(|p| (p.name().to_owned(), p.save()))
                    .filter(|(_, entries)| !entries.is_empty())
                    .collect(),
                layout: Some(self.docking.stored(true)),
                scopes: self.scopes.clone(),
            };
            entries.push((key, serde_json::to_string(&file)));
        }

        let changed: Vec<(String, String)> = entries
            .into_iter()
            .filter_map(|(key, value)| Some((key, value.ok()?)))
            .filter(|(key, value)| self.persistence.entries.get(key) != Some(value))
            .collect();
        if changed.is_empty() {
            return false;
        }
        if let Some(store) = &mut self.persistence.store {
            store.write(&changed);
        }
        self.persistence.entries.extend(changed);
        true
    }

    /// The window of the native app, to be found again.
    fn note_window(&mut self, ctx: &Context) {
        let (maximized, outer) = ctx.input(|i| (i.viewport().maximized, i.viewport().outer_rect));
        let maximized = maximized.unwrap_or(false);
        let size = ctx.content_rect().size() * ctx.zoom_factor();
        // As when minimized.
        if size.x < 1.0 || size.y < 1.0 {
            return;
        }
        let previous = self.persistence.window;
        // A maximized window keeps where it returns to.
        self.persistence.window = Some(match previous {
            Some(window) if maximized => Window {
                maximized,
                ..window
            },
            _ => Window {
                size: vec2(size.x, size.y).into(),
                position: outer.map(|r: Rect| {
                    let min: Pos2 = r.min;
                    [min.x, min.y]
                }),
                maximized,
            },
        });
    }

    /// Saves soon after something changed; called every frame.
    pub(crate) fn autosave(&mut self, ctx: &Context, new_snapshot: bool) {
        if self.persistence.store.is_none() {
            return;
        }
        self.note_window(ctx);
        let (now, input) = ctx.input(|i| (i.time, !i.events.is_empty()));
        self.persistence.dirty |= input || new_snapshot;
        if !self.persistence.dirty {
            return;
        }
        if now - self.persistence.last_save >= SAVE_INTERVAL {
            self.persistence.last_save = now;
            // Once nothing changes any more, there is no need to keep looking.
            self.persistence.dirty = self.save();
        }
        if self.persistence.dirty {
            ctx.request_repaint_after(std::time::Duration::from_secs_f64(SAVE_INTERVAL));
        }
    }
}

/// What changed in the last moment before closing.
impl Drop for PlexureApp {
    fn drop(&mut self) {
        if self.persistence.store.is_some() {
            self.save();
        }
    }
}

/// Serializes maps whose keys cannot be those of JSON objects.
pub(crate) mod pairs {
    use serde::{Deserialize, Deserializer, Serialize, Serializer};
    use std::collections::BTreeMap;

    pub fn serialize<K: Serialize, V: Serialize, S: Serializer>(
        map: &BTreeMap<K, V>,
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        serializer.collect_seq(map)
    }

    pub fn deserialize<'de, K, V, D>(deserializer: D) -> Result<BTreeMap<K, V>, D::Error>
    where
        K: Deserialize<'de> + Ord,
        V: Deserialize<'de>,
        D: Deserializer<'de>,
    {
        Ok(Vec::<(K, V)>::deserialize(deserializer)?
            .into_iter()
            .collect())
    }
}

//! A session: the Python worker for a script, and the [`Engine`] deciding what it
//! computes. Shared by the native app and the web server.

use crate::results_db;
use crate::source::{Fingerprint, Source};
use crate::stats::{self, Gpu};
use plexure_core::command::{self, Answer, Assignment, NodeCommand};
use plexure_core::protocol::{BrowserSources, Event, Failure, Request, RunId};
use plexure_core::{
    ActionRequest, AnnotateRequest, Bundle, DataReply, Demand, DirQuery, DocQuery, Engine, FileDoc,
    FileReply, FolderQuery, Folders, FrameData, Graph, ImageData, ImageQuery, InteractQuery,
    Listing, LogBatch, LogBuffer, NodeAction, NodeState, OpenSession, Page, PageQuery, ParamKey,
    PathListing, PathQuery, Place, PluginAllData, PluginAllQuery, PluginData, PluginQuery,
    PluginReply, PyodideMode, RecentValues, Restore, RowQuery, Run, RunBatch, RunBuffer, RunRecord,
    SavedSelection, SavedValue, Search, SearchQuery, SelectRow, SessionMemory, Snapshot, Stats,
    Storing, UiAction, UiQuery, UiReply, Unselect, ValueData, ValueQuery, doc, file_key, files,
    search,
};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStderr, Command, Stdio};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, Weak};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tokio::sync::watch;

/// How long a reload waits for runs it asked to stop.
const RELOAD_GRACE: Duration = Duration::from_secs(1);
/// How long ending a session does, and exiting.
const SHUTDOWN_GRACE: Duration = Duration::from_secs(10);
/// The client the command line is, among those with demands.
const COMMAND_LINE: u64 = u64::MAX;

/// What a UI has in view and wants the displays of, for the graph of a version.
#[derive(Default)]
struct Wanted {
    version: u64,
    nodes: BTreeSet<String>,
    debug: BTreeSet<String>,
}

/// A running `plexure._worker`. Dropping it kills the process.
struct Worker {
    id: u64,
    child: Child,
    /// Written to the worker by a separate thread, so we never block on it.
    requests: Sender<Request>,
}

impl Drop for Worker {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// A graph and what computes it.
#[derive(Default)]
struct Computed {
    /// The file the graph came from, with where it is; `None` before there is one.
    source: Option<Source>,
    engine: Engine,
    /// `None` if it exited.
    worker: Option<Worker>,
    /// When the runs underway started, and at what time of day that was.
    started: HashMap<u64, (Instant, String)>,
    graph_version: u64,
    /// What browsers need to compute the browser nodes of the graph.
    browser: Option<Box<BrowserSources>>,
    /// Fingerprint of the file when it was loaded.
    fingerprint: Fingerprint,
    /// The database of results, if there are `persist` nodes.
    database: Option<PathBuf>,
    /// Its data storage, if results go into files.
    data_storage: Option<PathBuf>,
    /// What `str()` of the instance of each record says, by table and the key
    /// of [`plexure_core::annotations::Item::describe`]; empty if the worker
    /// could not tell.
    texts: HashMap<(usize, String), String>,
    /// What the worker was asked, which is not answered yet or is.
    described: HashSet<(usize, String)>,
}

impl Computed {
    /// The records of the nodes, with what the worker said of them so far.
    fn annotation_views(
        &self,
    ) -> BTreeMap<plexure_core::graph::NodeId, plexure_core::NodeAnnotations> {
        let mut views = self.engine.annotation_views();
        for (&node, view) in &mut views {
            let tables = self
                .engine
                .graph()
                .node(node)
                .and_then(|n| n.annotate.as_ref());
            let tables = tables.map(|a| a.tables.as_slice()).unwrap_or_default();
            for (table, items) in tables.iter().zip(&mut view.layers) {
                for item in items {
                    let key = (table.0, item.describe().key);
                    item.text = self.texts.get(&key).filter(|t| !t.is_empty()).cloned();
                }
            }
        }
        views
    }

    /// The requests for what `str()` says of the records which were not asked
    /// about, per table.
    fn undescribed(&mut self) -> Vec<(usize, Vec<plexure_core::annotations::Describe>)> {
        let mut wanted: BTreeMap<usize, Vec<_>> = BTreeMap::new();
        for (node, view) in self.engine.annotation_views() {
            let tables = self
                .engine
                .graph()
                .node(node)
                .and_then(|n| n.annotate.as_ref());
            let tables = tables.map(|a| a.tables.as_slice()).unwrap_or_default();
            for (table, items) in tables.iter().zip(&view.layers) {
                for item in items {
                    let describe = item.describe();
                    if self.described.insert((table.0, describe.key.clone())) {
                        wanted.entry(table.0).or_default().push(describe);
                    }
                }
            }
        }
        wanted.into_iter().collect()
    }

    fn path(&self) -> Option<PathBuf> {
        self.source.as_ref()?.file()
    }

    /// The runs which ended since the last call.
    fn ended(&mut self) -> Vec<RunRecord> {
        let ended = self.engine.take_ended().into_iter();
        ended
            .filter_map(|ended| {
                // Nothing to say about what never started.
                let (at, started) = self.started.remove(&ended.run)?;
                Some(RunRecord {
                    node: ended.node,
                    params: ended.params,
                    started,
                    duration_secs: at.elapsed().as_secs_f64(),
                    outcome: ended.outcome,
                })
            })
            .collect()
    }

    /// Sends what the engine wants.
    fn send(&mut self) {
        for request in self.engine.take_requests() {
            if let Request::Run { run, .. } = request {
                let clock = jiff::ZonedDateTime::now().strftime("%H:%M:%S").to_string();
                self.started.insert(run, (Instant::now(), clock));
            }
            if let Some(worker) = &self.worker {
                let _ = worker.requests.send(request);
            }
        }
    }
}

/// A file kept while another one is shown.
struct Parked {
    computed: Computed,
    /// Of the latest load, and why that failed.
    loaded: Fingerprint,
    error: Option<String>,
}

#[derive(Default)]
struct State {
    /// The chosen file.
    source: Source,
    /// What is shown: of the chosen file, unless that has not been loaded (yet).
    shown: Computed,
    /// The other files which were shown, by where they are.
    parked: BTreeMap<PathBuf, Parked>,
    /// A worker that is still importing the chosen file.
    loading: Option<Worker>,
    /// What each UI has in view, and the graph that is of.
    demands: BTreeMap<u64, Wanted>,
    /// How many streams of events each UI of a server has.
    connected: BTreeMap<u64, usize>,
    /// Sessions which were ended, while their runs are stopping.
    retiring: Vec<Computed>,
    /// Fingerprint of the script as of the latest load that was started.
    loaded: Fingerprint,
    /// See [`Snapshot::changed`].
    changed: bool,
    error: Option<String>,
    revision: u64,
    /// Numbers graphs.
    graph_version: u64,
    next_engine: u64,
    next_worker: u64,
    notify: Option<Box<dyn Fn() + Send>>,
    /// Requests for data not answered yet, by id, with the worker asked.
    queries: HashMap<u64, (u64, Pending)>,
    next_query: u64,
    /// Whether a UI still has to say what to restore.
    awaiting_restore: bool,
    /// Whether the dark theme was chosen.
    dark: Option<bool>,
    /// What was chosen for browser nodes.
    pyodide: Option<PyodideMode>,
    /// The parameter values of the files seen, by [`file_key`].
    values: BTreeMap<String, Vec<SavedValue>>,
    /// Their selected rows, likewise.
    selections: BTreeMap<String, Vec<SavedSelection>>,
    /// Tells this session apart from others, see [`Snapshot::session`].
    id: u64,
    /// Which nodes engines compute.
    place: Place,
    /// What the workers of each file logged, with a number telling the logs apart.
    logs: BTreeMap<Option<PathBuf>, (u64, LogBuffer)>,
    next_log: u64,
    /// The runs of each file which ended, likewise.
    runs: BTreeMap<Option<PathBuf>, (u64, RunBuffer)>,
    /// The file whose log subscribers were last told of.
    log_file: Option<PathBuf>,
    /// Who may change the root.
    root_access: RootAccess,
}

/// Who may make another directory the root of a session.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum RootAccess {
    #[default]
    Nobody,
    /// Only requests to the web server which are for this machine.
    Local,
    Anyone,
}

/// A request for data of a result, with what receives the answer.
enum Pending {
    Page(PageQuery, Box<dyn FnOnce(Page) + Send>),
    Image(ImageQuery, Box<dyn FnOnce(ImageData) + Send>),
    Interact(InteractQuery, Box<dyn FnOnce(FrameData) + Send>),
    Value(ValueQuery, Box<dyn FnOnce(ValueData) + Send>),
    Plugin(PluginQuery, Box<dyn FnOnce(PluginData) + Send>),
    /// What a plugin says of one file, one of those it keeps: its payload (the
    /// query says which plugin and what).
    PluginFile(
        PluginQuery,
        Box<dyn FnOnce(Result<serde_json::Value, String>) + Send>,
    ),
    Export(RunId, Box<dyn FnOnce(DataReply) + Send>),
    /// A row which was selected, with the columns wanted.
    Row(RowQuery, Vec<String>),
    /// What `str()` says of records of a table.
    Describe(usize, Vec<plexure_core::annotations::Describe>),
}

impl Pending {
    fn request(&self, id: u64) -> Request {
        match self {
            Self::Page(query, _) => Request::Page {
                id,
                query: query.clone(),
            },
            Self::Image(query, _) => Request::Image {
                id,
                query: query.clone(),
            },
            Self::Interact(query, _) => Request::Interact {
                id,
                query: query.clone(),
            },
            Self::Value(query, _) => Request::Value {
                id,
                query: query.clone(),
            },
            Self::Plugin(query, _) | Self::PluginFile(query, _) => Request::Plugin {
                id,
                plugin: query.plugin.clone(),
                what: query.op.clone(),
                payload: query.payload.clone(),
            },
            Self::Export(run, _) => Request::Export { id, run: *run },
            Self::Row(query, columns) => Request::Row {
                id,
                query: query.clone(),
                columns: columns.clone(),
            },
            Self::Describe(table, items) => Request::Describe {
                id,
                table: *table,
                items: items.clone(),
            },
        }
    }

    /// Answers that there is no data, and why.
    fn fail(self, error: &str) {
        match self {
            Self::Page(query, reply) => reply(Page {
                query,
                rows: Err(error.into()),
                marked: None,
                outdated: Vec::new(),
            }),
            Self::Image(query, reply) => reply(ImageData {
                query,
                content: Err(error.into()),
            }),
            Self::Interact(query, reply) => reply(FrameData::new(&query, Err(error.into()))),
            Self::Value(query, reply) => reply(ValueData {
                query,
                page: Err(error.into()),
            }),
            Self::Plugin(query, reply) => reply(PluginData {
                query,
                reply: PluginReply::failed(error),
            }),
            Self::PluginFile(_, reply) => reply(Err(error.into())),
            Self::Export(_, reply) => reply(DataReply::Gone),
            // Nothing gets selected, and the records are listed without text.
            Self::Row(..) | Self::Describe(..) => {}
        }
    }
}

/// How a file is identified when storing its values.
fn key_of(path: &Path) -> String {
    file_key(None, &path.display().to_string())
}

impl State {
    /// An engine for another file.
    fn new_engine(&mut self) -> Engine {
        let mut engine = Engine::new(self.place);
        // Apart from the runs of the other files, and below those of browsers.
        self.next_engine += 1;
        engine.number_from(self.next_engine << 32);
        if self.awaiting_restore {
            engine.hold();
        }
        self.apply_settings(&mut engine);
        engine
    }

    fn apply_settings(&self, engine: &mut Engine) {
        if let Some(dark) = self.dark {
            engine.set_dark(dark);
        }
        engine.set_without_browsers(self.pyodide == Some(PyodideMode::Off));
    }

    /// The values the file at `path` had.
    fn recalled(&self, path: Option<&Path>) -> Vec<SavedValue> {
        path.and_then(|path| self.values.get(&key_of(path)).cloned())
            .unwrap_or_default()
    }

    /// Stops waiting for a UI to restore: with what it says, or because the user
    /// does something.
    fn release(&mut self) {
        if std::mem::take(&mut self.awaiting_restore) {
            let path = self.shown.path();
            let values = self.recalled(path.as_deref());
            let selections = self.recalled_selections(path.as_deref());
            self.shown.engine.release(&values);
            self.shown.engine.restore_selections(&selections);
        }
    }

    /// What was selected in the file at `path`.
    fn recalled_selections(&self, path: Option<&Path>) -> Vec<SavedSelection> {
        path.and_then(|path| self.selections.get(&key_of(path)).cloned())
            .unwrap_or_default()
    }

    /// Answers every outstanding query of `worker`: it is gone.
    fn drop_queries(&mut self, worker: Option<u64>) {
        let gone: Vec<u64> = self
            .queries
            .iter()
            .filter(|(_, (asked, _))| Some(*asked) == worker)
            .map(|(&id, _)| id)
            .collect();
        for id in gone {
            if let Some((_, query)) = self.queries.remove(&id) {
                query.fail("this result is no longer available");
            }
        }
    }

    /// The reply to query `id`.
    fn answered(&mut self, id: u64) -> Option<Pending> {
        self.queries.remove(&id).map(|(_, query)| query)
    }

    /// Whose log is shown: that of the chosen file, which may still be loading.
    fn log_path(&self) -> Option<PathBuf> {
        self.source.file().or_else(|| self.shown.path())
    }

    fn log_of(&mut self, path: Option<PathBuf>) -> &mut (u64, LogBuffer) {
        let next = &mut self.next_log;
        let id = self.id;
        self.logs.entry(path).or_insert_with(|| {
            *next += 1;
            (id + *next, LogBuffer::default())
        })
    }

    fn runs_of(&mut self, path: Option<PathBuf>) -> &mut (u64, RunBuffer) {
        let next = &mut self.next_log;
        let id = self.id;
        self.runs.entry(path).or_insert_with(|| {
            *next += 1;
            (id + *next, RunBuffer::default())
        })
    }

    /// Puts what is shown aside, if there is something to keep.
    fn park(&mut self) {
        let computed = std::mem::take(&mut self.shown);
        let Some(path) = computed.path().filter(|_| computed.worker.is_some()) else {
            self.drop_queries(computed.worker.as_ref().map(|w| w.id));
            return;
        };
        // What went wrong with it, unless that was about another file.
        let chosen = self.source.file().as_ref() == Some(&path);
        let parked = Parked {
            loaded: if chosen {
                self.loaded
            } else {
                computed.fingerprint
            },
            error: self.error.clone().filter(|_| chosen),
            computed,
        };
        self.parked.insert(path, parked);
    }

    /// Chooses and shows the file at `path` again, if it was put aside.
    fn unpark(&mut self, path: &Path) -> bool {
        let Some(parked) = self.parked.remove(path) else {
            return false;
        };
        self.park();
        let mut computed = parked.computed;
        if let Some(source) = &computed.source {
            // Whichever the root was when it was chosen.
            self.source = source.clone().with_root(self.source.root());
        }
        self.loading = None;
        self.loaded = parked.loaded;
        self.changed = false;
        self.error = parked.error;
        self.apply_settings(&mut computed.engine);
        self.shown = computed;
        true
    }

    /// Tells the engine of the graph shown what the UIs have in view.
    fn apply_demand(&mut self) {
        let version = self.shown.graph_version;
        let of_it = || self.demands.values().filter(|w| w.version == version);
        let demanded = of_it().flat_map(|w| w.nodes.iter().cloned()).collect();
        let debug = of_it().flat_map(|w| w.debug.iter().cloned()).collect();
        self.shown.engine.set_demand(&demanded);
        self.shown.engine.set_debug(&debug);
    }

    /// Whether any run which was asked to stop has not yet.
    /// Asks the worker what `str()` says of the records of the file shown which
    /// it was not asked about.
    fn describe_records(&mut self) {
        let wanted = self.shown.undescribed();
        for (table, items) in wanted {
            self.next_query += 1;
            let id = self.next_query;
            let query = Pending::Describe(table, items);
            match &self.shown.worker {
                Some(worker) if worker.requests.send(query.request(id)).is_ok() => {
                    self.queries.insert(id, (worker.id, query));
                }
                _ => {
                    // Not to be asked again, and listed without text.
                    if let Pending::Describe(table, items) = query {
                        for item in items {
                            self.shown.texts.insert((table, item.key), String::new());
                        }
                    }
                }
            }
        }
    }

    fn stopping(&self) -> bool {
        let parked = self.parked.values().map(|p| &p.computed);
        !self.retiring.is_empty()
            || std::iter::once(&self.shown)
                .chain(parked)
                .any(|c| c.worker.is_some() && c.engine.stopping())
    }

    /// The names and workers of the files kept, ordered by name.
    fn sessions(&self) -> Vec<(String, &Computed)> {
        let parked = self.parked.values().map(|p| &p.computed);
        let mut sessions: Vec<(String, &Computed)> = std::iter::once(&self.shown)
            .chain(parked)
            .filter(|c| c.worker.is_some())
            .filter_map(|c| Some((self.source.name_of(&c.path()?), c)))
            .collect();
        sessions.sort_by(|a, b| a.0.cmp(&b.0));
        sessions
    }
}

struct Inner {
    state: Mutex<State>,
    changed: Condvar,
    /// The revision, for subscribers; `None` once they are to stop.
    revisions: watch::Sender<Option<u64>>,
    /// Counts the changes of the log, for subscribers, likewise.
    log_changes: watch::Sender<Option<u64>>,
}

/// Handle to a session; clones share it.
#[derive(Clone)]
pub struct Session {
    inner: Arc<Inner>,
    gpu: Gpu,
}

/// `$PLEXURE_PYODIDE`, a directory with the whole Pyodide distribution.
fn env_dist() -> Option<PathBuf> {
    std::env::var_os("PLEXURE_PYODIDE")
        .filter(|dir| !dir.is_empty())
        .map(PathBuf::from)
}

impl Session {
    /// Starts loading `source`.
    pub fn new(source: Source) -> Self {
        Self::start(State {
            source,
            root_access: RootAccess::Anyone,
            ..State::default()
        })
    }

    /// The session of the web server: like [`Self::awaiting_restore`], with the
    /// browser nodes left to the browsers.
    pub fn for_web(source: Source) -> Self {
        Self::start(State {
            source,
            place: Place::Server,
            awaiting_restore: true,
            ..State::default()
        })
    }

    /// Like [`Self::new`], for a UI that stores state: nodes with parameters do not
    /// run before it has called [`Self::restore`] (or the user did something), so
    /// they do not run with other values than they had.
    pub fn awaiting_restore(source: Source) -> Self {
        Self::start(State {
            source,
            awaiting_restore: true,
            root_access: RootAccess::Anyone,
            ..State::default()
        })
    }

    fn start(mut state: State) -> Self {
        // The graphs workers send name plugins.
        plexure_ext::register();
        state.id = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            // Exact in a browser's numbers too.
            .map_or(0, |t| t.as_micros() as u64 % (1 << 53));
        state.shown.engine = state.new_engine();
        let session = Self {
            gpu: Gpu::default(),
            inner: Arc::new(Inner {
                state: Mutex::new(state),
                changed: Condvar::new(),
                revisions: watch::Sender::new(Some(0)),
                log_changes: watch::Sender::new(Some(0)),
            }),
        };
        session.reload();
        session
    }

    /// Brings back where an earlier session was. Only the first call does anything,
    /// and only for a session from [`Self::awaiting_restore`].
    pub fn restore(&self, restore: Restore) {
        let mut state = self.lock();
        if !state.awaiting_restore {
            return;
        }
        state.values = restore.values;
        state.selections = restore.selections;
        // Before running what was held back. A theme chosen since counts for more.
        if let (None, Some(dark)) = (state.dark, restore.dark) {
            state.dark = Some(dark);
            state.shown.engine.set_dark(dark);
        }
        if let (None, Some(mode)) = (state.pyodide, restore.pyodide) {
            state.pyodide = Some(mode);
            state
                .shown
                .engine
                .set_without_browsers(mode == PyodideMode::Off);
        }
        let file = restore.file.filter(|_| state.source.file_name().is_none());
        let source = file.and_then(|f| state.source.open(&f).ok());
        // A file that is gone by now is not worth an error.
        let source = source.filter(|s| s.fingerprint().is_some());
        state.release();
        if let Some(source) = source {
            state.source = source;
            state.loading = None;
            self.start_loading(&mut state);
        } else {
            self.inner.publish(&mut state);
        }
    }

    /// Calls `notify` after every change.
    pub fn on_change(&self, notify: impl Fn() + Send + 'static) {
        self.lock().notify = Some(Box::new(notify));
    }

    /// Told of every change like [`Self::on_change`], but any number can subscribe.
    /// It holds the revision, and `None` after [`Self::end_subscriptions`].
    pub fn subscribe(&self) -> watch::Receiver<Option<u64>> {
        self.inner.revisions.subscribe()
    }

    /// Tells subscribers that no more is to come, for a server shutting down.
    pub fn end_subscriptions(&self) {
        self.inner.revisions.send_replace(None);
        self.inner.log_changes.send_replace(None);
    }

    /// Told of changes of the log, like [`Self::subscribe`] of the session.
    pub fn subscribe_logs(&self) -> watch::Receiver<Option<u64>> {
        self.inner.log_changes.subscribe()
    }

    /// The log entries of the file shown after the one numbered `after` (0 for
    /// all).
    pub fn logs(&self, after: u64) -> LogBatch {
        let mut state = self.lock();
        let path = state.log_path();
        let (source, log) = state.log_of(path);
        log.since(*source, after)
    }

    /// Forgets what the file shown logged so far.
    pub fn clear_logs(&self) {
        let mut state = self.lock();
        let path = state.log_path();
        state.log_of(path).1.clear();
        self.inner.logs_changed(&state);
    }

    /// The runs of the file shown which ended, after the one numbered `after` (0
    /// for all); [`Self::subscribe_logs`] tells of new ones too.
    pub fn runs(&self, after: u64) -> RunBatch {
        let mut state = self.lock();
        let path = state.log_path();
        let (source, runs) = state.runs_of(path);
        runs.since(*source, after)
    }

    /// Forgets the runs of the file shown which ended.
    pub fn clear_runs(&self) {
        let mut state = self.lock();
        let path = state.log_path();
        state.runs_of(path).1.clear();
        self.inner.logs_changed(&state);
    }

    /// Imports the script in a new worker, which replaces the current one if that
    /// succeeds. Does nothing while already loading.
    pub fn reload(&self) {
        let mut state = self.lock();
        self.start_loading(&mut state);
    }

    /// Shows the file at `relative` below the root instead, abandoning a load
    /// that is in progress. A file shown before is still as it was left. Else, like
    /// with reloading, the current graph stays if it cannot be imported.
    pub fn open(&self, relative: &str) {
        let mut state = self.lock();
        let source = match state.source.open(relative) {
            Ok(source) => source,
            Err(error) => {
                state.error = Some(error);
                self.inner.publish(&mut state);
                return;
            }
        };
        state.release();
        let path = source.file();
        if path == state.shown.path() {
            // Already there; choosing it again retries what went wrong with it.
            let again = state.source.file() == path;
            let retry = state.shown.worker.is_none() || (again && state.error.is_some());
            state.source = source;
            if !again {
                state.loading = None;
                state.error = None;
                state.loaded = state.shown.fingerprint;
                state.changed = false;
            }
            if retry {
                self.start_loading(&mut state);
            } else {
                self.inner.publish(&mut state);
            }
        } else if path.as_ref().is_some_and(|path| state.unpark(path)) {
            self.inner.publish(&mut state);
        } else {
            state.source = source;
            state.loading = None;
            state.error = None;
            self.start_loading(&mut state);
        }
    }

    /// Ends the Python session of a file, named as in [`Snapshot::sessions`].
    pub fn shutdown(&self, file: &str) {
        let mut state = self.lock();
        let named = |state: &State, path: &Path| state.source.name_of(path) == file;
        let parked = state.parked.keys().find(|p| named(&state, p)).cloned();
        if let Some(path) = parked {
            if let Some(parked) = state.parked.remove(&path) {
                state.drop_queries(parked.computed.worker.as_ref().map(|w| w.id));
                self.retire(&mut state, parked.computed);
            }
            state.runs.remove(&Some(path.clone()));
            state.logs.remove(&Some(path));
        }
        if let Some(path) = state.shown.path().filter(|p| named(&state, p)) {
            let computed = std::mem::take(&mut state.shown);
            state.drop_queries(computed.worker.as_ref().map(|w| w.id));
            self.retire(&mut state, computed);
            state.shown.engine = state.new_engine();
            state.graph_version += 1;
            state.shown.graph_version = state.graph_version;
            state.runs.remove(&Some(path.clone()));
            state.logs.remove(&Some(path));
        }
        // Also if it is only being loaded.
        if state.source.file_name().as_deref() == Some(file) {
            state.source = state.source.without_file();
            state.loading = None;
            state.error = None;
            state.loaded = None;
            state.changed = false;
        }
        self.inner.publish(&mut state);
    }

    /// Ends a session: right away, unless runs which can be told to stop are
    /// underway, which then get [`SHUTDOWN_GRACE`] to do so.
    fn retire(&self, state: &mut State, mut computed: Computed) {
        let Some(id) = computed.worker.as_ref().map(|w| w.id) else {
            return;
        };
        if !computed.engine.cancel_all() {
            return;
        }
        computed.send();
        state.retiring.push(computed);
        let inner = self.inner.clone();
        std::thread::spawn(move || {
            let is = |c: &Computed| c.worker.as_ref().is_some_and(|w| w.id == id);
            let waiting = |s: &mut State| s.retiring.iter().any(|c| is(c) && c.engine.stopping());
            let state = inner.lock();
            let (mut state, _) = inner
                .changed
                .wait_timeout_while(state, SHUTDOWN_GRACE, waiting)
                .unwrap_or_else(|e| e.into_inner());
            state.retiring.retain(|c| !is(c));
            inner.changed.notify_all();
        });
    }

    /// Asks all runs which can be told to stop to do so and waits a while for
    /// them, before the program exits.
    pub fn close(&self) {
        let mut state = self.lock();
        let State { shown, parked, .. } = &mut *state;
        let parked = parked.values_mut().map(|p| &mut p.computed);
        for computed in std::iter::once(shown).chain(parked) {
            computed.engine.cancel_all();
            computed.send();
        }
        let _state = self
            .inner
            .changed
            .wait_timeout_while(state, SHUTDOWN_GRACE, |s| s.stopping())
            .unwrap_or_else(|e| e.into_inner());
    }

    /// Asks a run of the graph shown to stop.
    pub fn cancel(&self, run: RunId) {
        let mut state = self.lock();
        state.shown.engine.cancel(run);
        self.inner.publish(&mut state);
    }

    /// Says which results a UI has in view, for the lazy nodes.
    pub fn demand(&self, demand: Demand) {
        let mut state = self.lock();
        let version = demand.graph_version;
        let wanted = Wanted {
            version,
            nodes: demand.nodes,
            debug: demand.debug,
        };
        state.demands.insert(demand.client, wanted);
        if version == state.shown.graph_version {
            state.apply_demand();
            self.inner.publish(&mut state);
        }
    }

    /// A UI of a server is there.
    pub fn join(&self, client: u64) {
        *self.lock().connected.entry(client).or_default() += 1;
    }

    /// A UI of a server is gone, and with it what it had in view.
    pub fn leave(&self, client: u64) {
        let mut state = self.lock();
        let Some(count) = state.connected.get_mut(&client) else {
            return;
        };
        *count -= 1;
        if *count > 0 {
            return;
        }
        state.connected.remove(&client);
        if let Some(wanted) = state.demands.remove(&client)
            && wanted.version == state.shown.graph_version
        {
            state.apply_demand();
            self.inner.publish(&mut state);
        }
    }

    /// Confirms a call of the graph shown, asked about as `run`.
    pub fn confirm(&self, run: RunId) {
        let mut state = self.lock();
        state.shown.engine.confirm(run);
        self.inner.publish(&mut state);
    }

    /// Runs a node which was stopped after all.
    pub fn resume(&self, action: NodeAction) {
        let mut state = self.lock();
        if action.graph_version == state.shown.graph_version {
            state.shown.engine.resume(action.node);
            self.inner.publish(&mut state);
        }
    }

    /// Decides who may change the root; nobody at first for [`Self::for_web`].
    pub fn set_root_access(&self, access: RootAccess) {
        let mut state = self.lock();
        state.root_access = access;
        self.inner.publish(&mut state);
    }

    pub fn root_access(&self) -> RootAccess {
        self.lock().root_access
    }

    /// Makes `directory` the root, keeping the file shown. Whether the caller may
    /// is for them to check (see [`Self::root_access`]).
    pub fn set_root(&self, directory: &str) -> Result<(), String> {
        let mut state = self.lock();
        state.source.set_root(directory)?;
        self.inner.publish(&mut state);
        Ok(())
    }

    /// What directories there are in one, wherever it is.
    pub fn folders(&self, query: FolderQuery) -> Folders {
        let root = self.lock().source.root().to_owned();
        let home = std::env::var_os("HOME").map(PathBuf::from);
        files::folders(&root, home.as_deref(), query)
    }

    /// What there is to pick paths from in a directory, where the node functions
    /// run: anywhere, or with `confined` only below the root.
    pub fn browse(&self, query: PathQuery, confined: bool) -> PathListing {
        let root = self.lock().source.root().to_owned();
        let home = std::env::var_os("HOME").map(PathBuf::from);
        // The workers run in the directory plexure does.
        let cwd = std::env::current_dir().unwrap_or_else(|_| ".".into());
        let root = confined.then(|| cwd.join(root));
        files::browse(&cwd, home.as_deref(), root.as_deref(), query)
    }

    /// The directories and Python files of a directory below the root.
    pub fn list_dir(&self, query: DirQuery) -> Listing {
        let root = self.lock().source.root().to_owned();
        let entries = files::list(&root, &query.dir);
        Listing { query, entries }
    }

    /// The docstring of a file below the root.
    pub fn file_doc(&self, query: DocQuery) -> FileDoc {
        let root = self.lock().source.root().to_owned();
        doc::file_doc(&root, query)
    }

    /// The Python files below the root. May read all of them, so not for a thread
    /// which has to answer quickly.
    pub fn search(&self, query: SearchQuery) -> Search {
        let root = self.lock().source.root().to_owned();
        let found = search::find(&root, query.nodes_only);
        Search { query, found }
    }

    /// Reloads if the script changed since the last load.
    pub fn reload_if_changed(&self) {
        let mut state = self.lock();
        if state.source.fingerprint() != state.loaded {
            self.start_loading(&mut state);
        }
    }

    /// Notes in [`Snapshot::changed`] whether the script changed since the last
    /// load, without loading it.
    pub fn check_changes(&self) {
        let mut state = self.lock();
        let changed = state.source.fingerprint() != state.loaded;
        if changed != state.changed {
            state.changed = changed;
            self.inner.publish(&mut state);
        }
    }

    /// Gives parameters values by name, all at once, or none of them if one name
    /// or value is wrong.
    pub fn assign(&self, changes: &[Assignment]) -> Result<(), String> {
        let mut state = self.lock();
        // First, as it may bring back what limits the values.
        state.release();
        let engine = &state.shown.engine;
        let changes = changes
            .iter()
            .map(|change| {
                let key = command::resolve_parameter(engine.graph(), &change.name)?;
                engine
                    .check_entry(key, change.value.as_deref())
                    .map_err(|why| format!("{}: {why}", change.name))?;
                Ok((key, change.value.clone()))
            })
            .collect::<Result<Vec<_>, String>>();
        let result = changes.map(|changes| state.shown.engine.set_parameters(changes));
        self.inner.publish(&mut state);
        result
    }

    /// Does something with a node of the graph shown, as a UI does, saying why
    /// it cannot be.
    pub fn act(&self, action: NodeCommand, name: &str) -> Result<(), String> {
        let mut state = self.lock();
        let engine = &state.shown.engine;
        let node = command::resolve_node(engine.graph(), name)?;
        let states = engine.node_states();
        match action {
            NodeCommand::Confirm => {
                let Some(NodeState::Blocked { run, .. }) = states.get(node.0) else {
                    return Err(format!("`{name}` does not wait to be confirmed"));
                };
                let run = *run;
                state.shown.engine.confirm(run);
            }
            NodeCommand::Cancel => {
                let run = engine
                    .active()
                    .find(|a| a.node == node && !a.stale)
                    .map(|a| a.run)
                    .ok_or_else(|| format!("`{name}` is not running"))?;
                if !engine.is_cancellable(run) {
                    return Err(format!(
                        "`{name}` cannot be told to stop: it has no input annotated `plexure.Run` or `plexure.ShouldStop`"
                    ));
                }
                state.shown.engine.cancel(run);
            }
            NodeCommand::Recompute => {
                state.release();
                state.shown.engine.recompute(node);
            }
            NodeCommand::Clear => {
                state.shown.engine.clear_results(node);
            }
            NodeCommand::Resume => {
                let cancelled = NodeState::Cancelled { node };
                if states.get(node.0) != Some(&cancelled) {
                    return Err(format!("`{name}` was not cancelled"));
                }
                state.shown.engine.resume(node);
            }
        }
        self.inner.publish(&mut state);
        Ok(())
    }

    /// Has the lazy node `name` computed, as a UI showing it does; the command
    /// line keeps it that way.
    pub fn want(&self, name: &str) {
        let mut state = self.lock();
        let version = state.shown.graph_version;
        let wanted = state.demands.entry(COMMAND_LINE).or_default();
        if wanted.version != version {
            wanted.version = version;
            wanted.nodes.clear();
        }
        wanted.nodes.insert(name.to_owned());
        state.apply_demand();
        self.inner.publish(&mut state);
    }

    /// Whether a UI of a web server is there.
    pub fn watched(&self) -> bool {
        !self.lock().connected.is_empty()
    }

    /// The file shown, or being loaded to be.
    pub fn file(&self) -> Option<PathBuf> {
        self.lock().source.file()
    }

    /// The interpreter of the workers.
    pub fn python(&self) -> String {
        self.lock().source.python()
    }

    /// The first snapshot `ready` accepts, or the current one after `timeout`.
    pub fn wait_for(&self, timeout: Duration, ready: impl Fn(&Snapshot) -> bool) -> Snapshot {
        let deadline = Instant::now() + timeout;
        loop {
            let snapshot = self.snapshot();
            let left = deadline.saturating_duration_since(Instant::now());
            if ready(&snapshot) || left.is_zero() {
                return snapshot;
            }
            let state = self.lock();
            // Not waiting if it changed since the snapshot.
            let _state = self
                .inner
                .changed
                .wait_timeout_while(state, left, |s| s.revision == snapshot.revision)
                .unwrap_or_else(|e| e.into_inner());
        }
    }

    /// Ends all Python workers, for a process about to exit without dropping the
    /// session: runs which can be told to stop get the time to first.
    pub fn end(&self) {
        self.close();
        let mut state = self.lock();
        state.loading = None;
        state.shown.worker = None;
        state.parked.clear();
        state.retiring.clear();
    }

    /// Gives a parameter a value, `None` to unset it.
    pub fn set_parameter(&self, key: ParamKey, text: Option<String>) {
        let mut state = self.lock();
        state.release();
        state.shown.engine.set_parameter(key, text);
        self.inner.publish(&mut state);
    }

    /// Removes a value from the recent ones of a parameter.
    pub fn forget_recent(&self, key: ParamKey, value: &str) {
        let mut state = self.lock();
        state.shown.engine.forget_recent(key, value);
        self.inner.publish(&mut state);
    }

    /// Selects a row of a data frame, setting what `@select` maps its columns to.
    /// The worker is asked for the row, so that this happens a little later.
    pub fn select(&self, action: SelectRow) {
        let columns = {
            let mut state = self.lock();
            if action.graph_version != state.shown.graph_version {
                return;
            }
            state.release();
            // Stored results are in the database, which the engine reads.
            if action.row.table.stored {
                state.shown.engine.select_stored(&action.row);
                self.inner.publish(&mut state);
                return;
            }
            let node = action.row.table.node;
            let targets = plexure_core::select::targets(state.shown.engine.graph(), node);
            self.inner.publish(&mut state);
            targets
                .into_iter()
                .map(|(column, _)| column)
                .collect::<Vec<_>>()
        };
        if !columns.is_empty() {
            self.ask(Pending::Row(action.row, columns));
        }
    }

    /// Unsets what selecting in a data frame set.
    pub fn unselect(&self, action: Unselect) {
        let mut state = self.lock();
        if action.graph_version == state.shown.graph_version {
            state.release();
            state.shown.engine.unselect(&action.table);
            self.inner.publish(&mut state);
        }
    }

    /// See [`Engine::annotate`].
    pub fn annotate(&self, action: AnnotateRequest) {
        let mut state = self.lock();
        if action.graph_version == state.shown.graph_version {
            state.release();
            state.shown.engine.annotate(&action.edit);
            self.inner.publish(&mut state);
        }
    }

    /// What `plexure metadata` says: the tables of metadata, or what it did to
    /// one.
    pub fn metadata(&self, action: &command::MetadataAction) -> Result<Answer, String> {
        use command::MetadataAction;
        let mut state = self.lock();
        state.release();
        let answer = match action {
            MetadataAction::List => Answer::Metadata(state.shown.engine.metadata_status()),
            MetadataAction::Migrate { model } => {
                Answer::Done(state.shown.engine.migrate_metadata(model)?)
            }
            MetadataAction::Archive { model } => {
                Answer::Done(state.shown.engine.archive_metadata(model)?)
            }
        };
        self.inner.publish(&mut state);
        Ok(answer)
    }

    /// See [`Engine::reset_parameters`].
    pub fn reset_parameters(&self) {
        let mut state = self.lock();
        state.release();
        state.shown.engine.reset_parameters();
        self.inner.publish(&mut state);
    }

    /// Chooses the dark or light theme, which figures are drawn for.
    pub fn set_theme(&self, dark: bool) {
        let mut state = self.lock();
        if state.dark != Some(dark) {
            state.dark = Some(dark);
            state.shown.engine.set_dark(dark);
            self.inner.publish(&mut state);
        }
    }

    /// Chooses how browsers compute browser nodes; if they are not to, the
    /// session of the web server computes them itself.
    pub fn set_pyodide(&self, mode: PyodideMode) {
        let mut state = self.lock();
        if state.pyodide != Some(mode) {
            state.pyodide = Some(mode);
            state
                .shown
                .engine
                .set_without_browsers(mode == PyodideMode::Off);
            self.inner.publish(&mut state);
        }
    }

    /// Computes a node of the graph shown, and what depends on it, again.
    pub fn recompute(&self, action: NodeAction) {
        let mut state = self.lock();
        // Not another node which a reload put there meanwhile.
        if action.graph_version == state.shown.graph_version {
            state.release();
            state.shown.engine.recompute(action.node);
            self.inner.publish(&mut state);
        }
    }

    /// Removes everything stored of a node and what depends on it.
    pub fn clear_results(&self, action: NodeAction) {
        let mut state = self.lock();
        if action.graph_version == state.shown.graph_version {
            state.shown.engine.clear_results(action.node);
            self.inner.publish(&mut state);
        }
    }

    /// Fetches rows of a data frame; `reply` gets them later, from another thread.
    /// It must not call back into the session.
    pub fn page(&self, query: PageQuery, reply: impl FnOnce(Page) + Send + 'static) {
        // Stored results are read here, without the worker.
        if query.stored.is_some() {
            let page = self.lock().shown.engine.stored_page(query);
            reply(page);
            return;
        }
        self.ask(Pending::Page(query, Box::new(reply)));
    }

    /// Fetches an image of a result, like [`Self::page`] does rows.
    pub fn image(&self, query: ImageQuery, reply: impl FnOnce(ImageData) + Send + 'static) {
        self.ask(Pending::Image(query, Box::new(reply)));
    }

    /// Deals with what was done with an interactive plot, answering with what it
    /// then looks like, like [`Self::page`] does with rows.
    pub fn interact(&self, query: InteractQuery, reply: impl FnOnce(FrameData) + Send + 'static) {
        self.ask(Pending::Interact(query, Box::new(reply)));
    }

    /// Fetches part of a structured result, like [`Self::page`] does rows.
    pub fn value(&self, query: ValueQuery, reply: impl FnOnce(ValueData) + Send + 'static) {
        self.ask(Pending::Value(query, Box::new(reply)));
    }

    /// Asks a plugin of the worker of the file shown, like [`Self::page`] does
    /// for rows.
    pub fn plugin(&self, query: PluginQuery, reply: impl FnOnce(PluginData) + Send + 'static) {
        self.ask(Pending::Plugin(query, Box::new(reply)));
    }

    /// Asks a plugin of the workers of all files kept, also those which are not
    /// shown, whose workers go on. The query's `target` is the file which is
    /// sent another payload.
    pub fn plugin_all(
        &self,
        query: PluginAllQuery,
        reply: impl FnOnce(PluginAllData) + Send + 'static,
    ) {
        /// What the answers of the workers add up to.
        struct Gathered {
            files: Vec<FileReply>,
            waiting: usize,
            reply: Option<Box<dyn FnOnce(PluginAllData) + Send>>,
            query: PluginAllQuery,
        }
        impl Gathered {
            fn finish(&mut self) {
                let Some(reply) = self.reply.take() else {
                    return;
                };
                self.files.sort_by(|a, b| a.file.cmp(&b.file));
                let failed = self.files.iter().all(|f| f.content.is_err());
                let content = match self.files.first() {
                    Some(FileReply {
                        content: Err(error),
                        ..
                    }) if failed => Err(error.clone()),
                    _ => Ok(std::mem::take(&mut self.files)),
                };
                reply(PluginAllData {
                    query: self.query.clone(),
                    content,
                });
            }
        }
        let mut state = self.lock();
        let files: Vec<_> = state
            .sessions()
            .into_iter()
            .filter_map(|(name, computed)| {
                let nodes: Vec<String> = computed
                    .engine
                    .graph()
                    .nodes()
                    .iter()
                    .map(|n| n.name.clone())
                    .collect();
                let shown = std::ptr::eq(computed, &state.shown);
                let worker = computed.worker.as_ref()?;
                Some((name, shown, nodes, worker.id, worker.requests.clone()))
            })
            .collect();
        let gathered = Arc::new(Mutex::new(Gathered {
            files: Vec::new(),
            waiting: files.len(),
            reply: Some(Box::new(reply)),
            query: query.clone(),
        }));
        if files.is_empty() {
            gathered.lock().unwrap_or_else(|e| e.into_inner()).finish();
        }
        for (file, shown, nodes, worker, requests) in files {
            let payload = match &query.target {
                Some((named, payload)) if *named == file => payload.clone(),
                _ => query.payload.clone(),
            };
            let gathered = gathered.clone();
            let answer = move |content: Result<serde_json::Value, String>| {
                let mut gathered = gathered.lock().unwrap_or_else(|e| e.into_inner());
                gathered.files.push(FileReply {
                    file,
                    shown,
                    nodes,
                    content,
                });
                gathered.waiting -= 1;
                if gathered.waiting == 0 {
                    gathered.finish();
                }
            };
            state.next_query += 1;
            let id = state.next_query;
            let asked = Pending::PluginFile(
                PluginQuery {
                    plugin: query.plugin.clone(),
                    op: query.op.clone(),
                    payload,
                },
                Box::new(answer),
            );
            if requests.send(asked.request(id)).is_ok() {
                state.queries.insert(id, (worker, asked));
            } else {
                asked.fail("the Python worker is not running");
            }
        }
    }

    /// The encoded result of a run, for a browser to compute with.
    pub fn export(&self, run: RunId, reply: impl FnOnce(DataReply) + Send + 'static) {
        // Only what is current: anything else is about to be replaced.
        let current = self
            .lock()
            .shown
            .engine
            .node_states()
            .iter()
            .any(|state| matches!(state, NodeState::Done { run: done, .. } if *done == run));
        if current {
            self.ask(Pending::Export(run, Box::new(reply)));
        } else {
            reply(DataReply::Gone);
        }
    }

    /// What a browser needs to compute the browser nodes of the graph shown.
    pub fn bundle(&self) -> Bundle {
        let state = self.lock();
        let sources = match &state.shown.browser {
            None => Err("there are no browser nodes".into()),
            Some(_) if self.dist(&state).is_none() => {
                Err("Pyodide is not there: run `plexure pyodide fetch`, or set \
                     PLEXURE_PYODIDE"
                    .into())
            }
            Some(sources) => Ok(BrowserSources {
                // A path of this machine, which browsers have no use for.
                pyodide: None,
                pyodide_files: None,
                ..(**sources).clone()
            }),
        };
        Bundle {
            graph_version: state.shown.graph_version,
            version: plexure_core::version().into(),
            sources,
        }
    }

    /// The file of the Pyodide distribution with this name, from `$PLEXURE_PYODIDE`,
    /// or from what the wheel of the worker's plexure has and what was fetched for it.
    pub fn pyodide_file(&self, name: &str) -> Option<PathBuf> {
        let state = self.lock();
        let dist = self.dist(&state)?;
        let own = dist.join(name);
        let fetched = state.shown.browser.as_ref()?.pyodide_files.as_ref();
        match fetched {
            Some(files) if env_dist().is_none() && !own.exists() => {
                Some(PathBuf::from(files).join(name))
            }
            _ => Some(own),
        }
    }

    fn dist(&self, state: &State) -> Option<PathBuf> {
        env_dist().or_else(|| {
            let browser = state.shown.browser.as_ref()?;
            browser.pyodide.as_ref().map(PathBuf::from)
        })
    }

    /// What the UI of a frontend did: the one entry for all of its actions, which
    /// call the methods above. The root is not checked for access here, as who
    /// may change it is for the frontend to say.
    pub fn apply(&self, request: ActionRequest) {
        let ActionRequest {
            graph_version,
            client,
            action,
        } = request;
        match action {
            UiAction::Reload => self.reload(),
            UiAction::ReloadIfChanged => self.reload_if_changed(),
            UiAction::CheckChanges => self.check_changes(),
            UiAction::Restore(restore) => self.restore(restore),
            UiAction::SetParameter { key, text } => self.set_parameter(key, text),
            UiAction::ForgetRecent { key, value } => self.forget_recent(key, &value),
            UiAction::ResetParameters => self.reset_parameters(),
            UiAction::SelectRow(row) => self.select(SelectRow { graph_version, row }),
            UiAction::Unselect(table) => self.unselect(Unselect {
                graph_version,
                table,
            }),
            UiAction::Annotate(edit) => self.annotate(AnnotateRequest {
                graph_version,
                edit,
            }),
            UiAction::Recompute { node } => self.recompute(NodeAction {
                graph_version,
                node,
            }),
            UiAction::ClearResults { node } => self.clear_results(NodeAction {
                graph_version,
                node,
            }),
            UiAction::Resume { node } => self.resume(NodeAction {
                graph_version,
                node,
            }),
            UiAction::Cancel { run } => self.cancel(run),
            UiAction::Confirm { run } => self.confirm(run),
            UiAction::Demand {
                graph_version,
                nodes,
                debug,
            } => self.demand(Demand {
                client,
                graph_version,
                nodes,
                debug,
            }),
            UiAction::SetTheme { dark } => self.set_theme(dark),
            UiAction::SetPyodide { mode } => self.set_pyodide(mode),
            UiAction::OpenFile { file } => self.open(&file),
            UiAction::ChangeRoot { root } => {
                // One which cannot be used changes nothing, as the snapshot says.
                if let Err(error) = self.set_root(&root) {
                    eprintln!("error: {error}");
                }
            }
            UiAction::Shutdown { file } => self.shutdown(&file),
            UiAction::ClearLogs => self.clear_logs(),
            UiAction::ClearRuns => self.clear_runs(),
        }
    }

    /// What the UI of a frontend asks: `reply` is called once, perhaps on another
    /// thread, perhaps before this returns, and must not call back into the
    /// session. Answering a [`UiQuery::slow`] one may take long, so the caller
    /// keeps it off the thread which has to stay quick. With `confined`, paths may
    /// be browsed below the root only (see [`Self::browse`]).
    pub fn query(
        &self,
        query: UiQuery,
        confined: bool,
        reply: impl FnOnce(UiReply) + Send + 'static,
    ) {
        match query {
            UiQuery::Page(q) => self.page(q, move |r| reply(UiReply::Page(r))),
            UiQuery::Image(q) => self.image(q, move |r| reply(UiReply::Image(r))),
            UiQuery::Frame(q) => self.interact(q, move |r| reply(UiReply::Frame(r))),
            UiQuery::Value(q) => self.value(q, move |r| reply(UiReply::Value(r))),
            UiQuery::Plugin(q) => self.plugin(q, move |r| reply(UiReply::Plugin(r))),
            UiQuery::PluginAll(q) => self.plugin_all(q, move |r| reply(UiReply::PluginAll(r))),
            UiQuery::Stats => reply(UiReply::Stats(self.stats())),
            UiQuery::Dir(q) => reply(UiReply::Dir(self.list_dir(q))),
            UiQuery::Search(q) => reply(UiReply::Search(self.search(q))),
            UiQuery::Doc(q) => reply(UiReply::Doc(self.file_doc(q))),
            UiQuery::Folders(q) => reply(UiReply::Folders(self.folders(q))),
            UiQuery::Paths(q) => reply(UiReply::Paths(self.browse(q, confined))),
        }
    }

    fn ask(&self, query: Pending) {
        let mut state = self.lock();
        state.next_query += 1;
        let id = state.next_query;
        match &state.shown.worker {
            Some(worker) if worker.requests.send(query.request(id)).is_ok() => {
                let worker = worker.id;
                state.queries.insert(id, (worker, query));
            }
            _ => query.fail("the Python worker is not running"),
        }
    }

    /// The memory plexure and its Python workers use now.
    pub fn stats(&self) -> Stats {
        // The workers of each file, one importing to replace another among them.
        let (files, loading) = {
            let state = self.lock();
            let loading = state.loading.as_ref().map(|w| w.child.id());
            let replacing = state.source.file();
            let files: Vec<(String, Vec<u32>)> = state
                .sessions()
                .into_iter()
                .map(|(name, computed)| {
                    let worker = computed.worker.as_ref().map(|w| w.child.id());
                    let same = computed.path() == replacing;
                    let pids = worker.into_iter().chain(loading.filter(|_| same));
                    (name, pids.collect())
                })
                .collect();
            (files, loading)
        };
        let mut pids: Vec<u32> = files.iter().flat_map(|(_, pids)| pids.clone()).collect();
        // Of a file there is no session of yet.
        pids.extend(loading.filter(|pid| !pids.contains(pid)));
        let ram = |pids: &[u32]| {
            pids.iter()
                .filter_map(|pid| stats::ram(&pid.to_string()))
                .reduce(|a, b| a + b)
        };
        Stats {
            app: stats::ram("self"),
            python: ram(&pids),
            vram: self.gpu.used(&pids),
            browser: None,
            pyodide: None,
            pyodide_spare: None,
            sessions: files
                .into_iter()
                .map(|(file, pids)| SessionMemory {
                    python: ram(&pids),
                    file,
                    pyodide: None,
                })
                .collect(),
        }
    }

    /// Blocks until no load is in progress.
    pub fn wait_loaded(&self) {
        let state = self.lock();
        let _state = self
            .inner
            .changed
            .wait_while(state, |s| s.loading.is_some())
            .unwrap_or_else(|e| e.into_inner());
    }

    /// Changes with every change of the session.
    pub fn revision(&self) -> u64 {
        self.lock().revision
    }

    pub fn snapshot(&self) -> Snapshot {
        let state = self.lock();
        let shown = &state.shown;
        Snapshot {
            session: state.id,
            revision: state.revision,
            graph_version: shown.graph_version,
            graph: shown.engine.graph().clone(),
            root: Some(state.source.root_name()),
            can_change_root: state.root_access != RootAccess::Nobody,
            file: state.source.file_name(),
            graph_file: shown.path().map(|p| state.source.name_of(&p)),
            error: state.error.clone(),
            loading: state.loading.is_some(),
            changed: state.changed,
            sessions: state
                .sessions()
                .into_iter()
                .map(|(file, computed)| OpenSession {
                    file,
                    graph_version: computed.graph_version,
                })
                .collect(),
            awaiting_restore: state.awaiting_restore,
            dark: state.dark,
            pyodide: state.pyodide,
            computes_browser_nodes: state.place != Place::Server,
            params: shown.engine.params(),
            selected: shown.engine.selected().to_vec(),
            annotations: shown.annotation_views(),
            displays: shown.engine.displays().clone(),
            nodes: shown.engine.node_states().to_vec(),
            flushes: shown.engine.flushes().clone(),
            storing: Storing {
                database: shown.database.as_ref().map(|p| p.display().to_string()),
                data_storage: shown.data_storage.as_ref().map(|p| p.display().to_string()),
                disabled: shown.engine.disabled(),
                warnings: {
                    let mut warnings = shown.engine.warnings().clone();
                    for (node, why) in shown.engine.selection_warnings() {
                        warnings
                            .entry(node)
                            .and_modify(|old| *old = format!("{old}\n{why}"))
                            .or_insert(why);
                    }
                    warnings
                },
                tables: shown.engine.stored_tables().clone(),
                digests: shown.engine.digests().clone(),
            },
            running: shown
                .engine
                .active()
                .map(|a| {
                    let started = shown.started.get(&a.run);
                    let elapsed_secs = started.map_or(0.0, |(t, _)| t.elapsed().as_secs_f64());
                    Run {
                        id: a.run,
                        node: a.node,
                        elapsed_secs,
                        stale: a.stale,
                        cancellable: shown.engine.is_cancellable(a.run),
                        cancelling: a.cancelling,
                        progress: a.progress.map(|p| p.progress(elapsed_secs)),
                        params: a.params.clone(),
                        started: started.map_or_else(String::new, |(_, clock)| clock.clone()),
                    }
                })
                .collect(),
        }
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.inner.lock()
    }

    fn start_loading(&self, state: &mut State) {
        if state.loading.is_some() {
            return;
        }
        // Taken before loading, so changes made while loading trigger another load.
        state.loaded = state.source.fingerprint();
        state.changed = false;
        state.next_worker += 1;
        // Without a file there is nothing to import: the graph stays empty.
        if let Some(command) = state.source.command() {
            match spawn(&self.inner, command, state.next_worker) {
                Ok(worker) => state.loading = Some(worker),
                Err(error) => {
                    let error = format!("cannot run {}: {error}", state.source.python());
                    eprintln!("error: {error}");
                    state.error = Some(error);
                }
            }
        }
        self.inner.publish(state);
    }
}

impl Inner {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Sends what the engines want and tells everyone about the change.
    fn publish(&self, state: &mut State) {
        state.describe_records();
        // Remembered for when another file is shown and this one again later.
        let mut values = Vec::new();
        let mut selections = Vec::new();
        let mut ended = Vec::new();
        let parked = state.parked.values_mut().map(|p| &mut p.computed);
        for computed in std::iter::once(&mut state.shown).chain(parked) {
            computed.send();
            let path = computed.path();
            ended.extend(computed.ended().into_iter().map(|run| (path.clone(), run)));
            if !state.awaiting_restore
                && let Some(path) = computed.path()
            {
                values.push((key_of(&path), computed.engine.saved_values()));
                selections.push((key_of(&path), computed.engine.saved_selections()));
            }
        }
        state.values.extend(values);
        state.selections.extend(selections);
        let any_ended = !ended.is_empty();
        for (path, run) in ended {
            state.runs_of(path).1.push(run);
        }
        state.revision += 1;
        self.revisions.send_if_modified(|revision| {
            let subscribed = revision.is_some();
            if subscribed {
                *revision = Some(state.revision);
            }
            subscribed
        });
        // Another file's log is shown.
        let log_file = state.log_path();
        if log_file != state.log_file || any_ended {
            state.log_file = log_file;
            self.logs_changed(state);
        }
        if let Some(notify) = &state.notify {
            notify();
        }
        self.changed.notify_all();
    }

    /// Tells everyone that the log changed; nothing a snapshot shows did.
    fn logs_changed(&self, state: &State) {
        self.log_changes.send_if_modified(|count| {
            let subscribed = count.is_some();
            if let Some(count) = count {
                *count += 1;
            }
            subscribed
        });
        if let Some(notify) = &state.notify {
            notify();
        }
    }

    fn loaded(&self, state: &mut State, graph: Graph, browser: Option<Box<BrowserSources>>) {
        let worker = state.loading.take();
        let path = state.source.file();
        state.error = None;
        let opened = path.as_deref().and_then(|path| {
            let source = &state.source;
            results_db::open(&graph, path, source.database(), source.data_storage())
        });
        let (database, database_path, data_storage) = match opened {
            Some(opened) => (Some(opened.database), opened.path, opened.data),
            None => (None, None, None),
        };
        let recent = path
            .as_deref()
            .and_then(|path| results_db::recent(path, state.source.database()));
        let recent = recent.map(|r| Box::new(r) as Box<dyn RecentValues>);
        if state.shown.path() == path {
            // A reload: values are kept by the engine.
            let old = state.shown.worker.as_ref().map(|w| w.id);
            state.drop_queries(old);
            state.graph_version += 1;
            state.shown.engine.set_database(database);
            state.shown.engine.set_recent_values(recent);
            state.shown.engine.set_graph(graph);
        } else {
            state.park();
            state.graph_version += 1;
            let mut engine = state.new_engine();
            engine.set_database(database);
            engine.set_recent_values(recent);
            engine.set_graph_with(graph, &state.recalled(path.as_deref()));
            engine.restore_selections(&state.recalled_selections(path.as_deref()));
            state.shown.engine = engine;
        }
        state.shown.graph_version = state.graph_version;
        state.shown.source = Some(state.source.clone());
        state.shown.fingerprint = state.loaded;
        // Without nodes there is nothing a session would be for: dropping the
        // worker ends it.
        state.shown.worker = worker.filter(|_| !state.shown.engine.graph().nodes().is_empty());
        state.shown.browser = browser;
        state.shown.database = database_path;
        state.shown.data_storage = data_storage;
    }

    fn load_failed(&self, state: &mut State, error: String) {
        eprintln!("error: {error}");
        state.loading = None;
        state.error = Some(error);
    }

    /// Before the graph shown is replaced by that of worker `id`: gives the runs
    /// of the old one which can be told to stop [`RELOAD_GRACE`] to do so.
    fn wind_down<'a>(&self, mut state: MutexGuard<'a, State>, id: u64) -> MutexGuard<'a, State> {
        let reload = state.source.file() == state.shown.path();
        if !reload || state.shown.worker.is_none() || !state.shown.engine.cancel_all() {
            return state;
        }
        self.publish(&mut state);
        // Unless the load is abandoned or another file shown meanwhile.
        let old = state.shown.worker.as_ref().map(|w| w.id);
        let waiting = |s: &mut State| {
            s.loading.as_ref().is_some_and(|w| w.id == id)
                && s.shown.worker.as_ref().map(|w| w.id) == old
                && s.shown.engine.stopping()
        };
        let (state, _) = self
            .changed
            .wait_timeout_while(state, RELOAD_GRACE, waiting)
            .unwrap_or_else(|e| e.into_inner());
        state
    }

    /// What a retired worker says: only that its runs are over matters.
    fn retired(&self, state: &mut State, id: u64, event: Option<Result<Event, String>>) {
        let is = |c: &Computed| c.worker.as_ref().is_some_and(|w| w.id == id);
        let Some(computed) = state.retiring.iter_mut().find(|c| is(c)) else {
            return;
        };
        match event {
            // What the engine then wants is never sent.
            Some(Ok(Event::Done { run, output })) => computed.engine.done(run, output),
            Some(Ok(Event::Failed { run, failure })) => computed.engine.failed(run, failure),
            Some(Ok(Event::Cancelled { run })) => computed.engine.cancelled(run),
            None => state.retiring.retain(|c| !is(c)),
            _ => return,
        }
        self.changed.notify_all();
    }

    /// Handles what worker `id` said; `None` when it closed its output, then with
    /// what it wrote to stderr if it never said anything.
    fn event(&self, id: u64, event: Option<Result<Event, String>>, stderr: &str) {
        let mut state = self.lock();
        if matches!(event, Some(Ok(Event::Loaded { .. })))
            && state.loading.as_ref().is_some_and(|w| w.id == id)
        {
            state = self.wind_down(state, id);
        }
        if state
            .retiring
            .iter()
            .any(|c| c.worker.as_ref().is_some_and(|w| w.id == id))
        {
            return self.retired(&mut state, id, event);
        }
        let is = |worker: &Option<Worker>| worker.as_ref().is_some_and(|w| w.id == id);
        let loading = is(&state.loading);
        let current = is(&state.shown.worker);
        let parked = state
            .parked
            .iter()
            .find(|(_, p)| is(&p.computed.worker))
            .map(|(path, _)| path.clone());
        let running = current || parked.is_some();
        // What computes with this worker.
        fn computed<'a>(state: &'a mut State, parked: &Option<PathBuf>) -> &'a mut Computed {
            match parked.as_ref().and_then(|p| state.parked.get_mut(p)) {
                Some(parked) => &mut parked.computed,
                None => &mut state.shown,
            }
        }
        match event {
            Some(Ok(Event::Log { record })) if running || loading => {
                let path = if loading {
                    state.source.file()
                } else {
                    computed(&mut state, &parked).path()
                };
                state.log_of(path).1.push(record);
                self.logs_changed(&state);
                return;
            }
            Some(Ok(Event::Loaded { graph, browser })) if loading => match graph.build() {
                Ok(graph) => self.loaded(&mut state, graph, browser),
                Err(e) => self.load_failed(&mut state, e.to_string()),
            },
            Some(Ok(Event::Export { id: export, data })) if running => {
                if let Some(Pending::Export(_, reply)) = state.answered(export) {
                    reply(match data {
                        Ok(data) => DataReply::Value(data),
                        Err(error) => DataReply::Error(error),
                    });
                }
                return;
            }
            Some(Ok(Event::LoadError { error })) if loading => {
                self.load_failed(&mut state, error);
            }
            Some(Ok(Event::Done { run, output })) if running => {
                let computed = computed(&mut state, &parked);
                computed.engine.done(run, output);
            }
            Some(Ok(Event::Failed { run, failure })) if running => {
                let computed = computed(&mut state, &parked);
                computed.engine.failed(run, failure);
            }
            Some(Ok(Event::Cancelled { run })) if running => {
                let computed = computed(&mut state, &parked);
                computed.engine.cancelled(run);
            }
            Some(Ok(Event::Debug { run, shown })) if running => {
                let computed = computed(&mut state, &parked);
                computed.engine.displayed(run, shown);
            }
            Some(Ok(Event::Progress { run, n, total })) if running => {
                let computed = computed(&mut state, &parked);
                let Some((started, _)) = computed.started.get(&run) else {
                    return;
                };
                let at = started.elapsed().as_secs_f64();
                computed.engine.progress(run, n, total, at);
            }
            Some(Ok(Event::Described { id: asked, texts })) if running => {
                let Some(Pending::Describe(table, items)) = state.answered(asked) else {
                    return;
                };
                let computed = computed(&mut state, &parked);
                let texts = texts.unwrap_or_default();
                for (i, item) in items.into_iter().enumerate() {
                    let text = texts.get(i).cloned().unwrap_or_default();
                    computed.texts.insert((table, item.key), text);
                }
            }
            Some(Ok(Event::Row { id: asked, row })) if running => {
                let (Some(Pending::Row(query, _)), Ok(row)) = (state.answered(asked), row) else {
                    return;
                };
                let computed = computed(&mut state, &parked);
                computed.engine.select_row(query.table, query.run, row);
            }
            Some(Ok(Event::Page {
                id: page,
                rows,
                marked,
            })) if running => {
                if let Some(Pending::Page(query, reply)) = state.answered(page) {
                    reply(Page {
                        query,
                        rows,
                        marked,
                        outdated: Vec::new(),
                    });
                }
                // Nothing a snapshot shows changed.
                return;
            }
            Some(Ok(Event::Image { id: image, content })) if running => {
                if let Some(Pending::Image(query, reply)) = state.answered(image) {
                    reply(ImageData { query, content });
                }
                return;
            }
            Some(Ok(Event::Frame {
                id: frame,
                mut content,
                ..
            })) if running => {
                let Some(Pending::Interact(query, reply)) = state.answered(frame) else {
                    return;
                };
                // What callbacks set is for the engine, not the UI.
                let set = content
                    .as_mut()
                    .map(|frame| std::mem::take(&mut frame.set))
                    .unwrap_or_default();
                reply(FrameData::new(&query, content));
                if set.is_empty() {
                    return;
                }
                computed(&mut state, &parked)
                    .engine
                    .set_by_plot(query.run, set);
            }
            Some(Ok(Event::Value { id: value, page })) if running => {
                if let Some(Pending::Value(query, reply)) = state.answered(value) {
                    reply(ValueData { query, page });
                }
                return;
            }
            Some(Ok(Event::Plugin {
                id: asked,
                content,
                data,
                ..
            })) if running => {
                match state.answered(asked) {
                    Some(Pending::Plugin(query, reply)) => reply(PluginData {
                        query,
                        reply: PluginReply { content, data },
                    }),
                    Some(Pending::PluginFile(_, reply)) => reply(content),
                    _ => {}
                }
                return;
            }
            Some(Err(error)) if loading => self.load_failed(&mut state, error),
            None if loading => {
                let status = state
                    .loading
                    .as_mut()
                    .and_then(|w| w.child.wait().ok())
                    .map_or_else(String::new, |s| format!(" ({s})"));
                let error = format!(
                    "{}\n\nthe Python worker exited while importing{status}",
                    stderr.trim()
                );
                let error = error.trim_start().to_owned();
                self.load_failed(&mut state, error);
            }
            None if current => {
                state.shown.worker = None;
                state.drop_queries(Some(id));
                let message = "the Python worker exited; reload to restart it".to_owned();
                eprintln!("error: {message}");
                state.error = Some(message.clone());
                state.shown.engine.worker_lost(Failure {
                    details: message.clone(),
                    message,
                });
            }
            // Not worth keeping without its worker.
            None if parked.is_some() => {
                state.drop_queries(Some(id));
                if let Some(path) = parked {
                    state.parked.remove(&path);
                }
            }
            // From a worker that has been replaced.
            _ => return,
        }
        self.publish(&mut state);
    }
}

/// How much of a worker's stderr is kept for error messages.
const STDERR_TAIL: usize = 16 * 1024;

/// Passes a worker's stderr (which includes what the script prints) on to ours.
/// Once it ends, the last part of it is sent to the returned channel.
fn forward(mut from: ChildStderr) -> Receiver<String> {
    let (done, tail) = channel();
    std::thread::spawn(move || {
        let mut kept = Vec::new();
        let mut buffer = [0; 4096];
        while let Ok(n @ 1..) = from.read(&mut buffer) {
            let _ = std::io::stderr().write_all(&buffer[..n]);
            kept.extend_from_slice(&buffer[..n]);
            kept.drain(..kept.len().saturating_sub(STDERR_TAIL));
        }
        let _ = done.send(String::from_utf8_lossy(&kept).into_owned());
    });
    tail
}

/// Starts a worker and the threads talking to it.
fn spawn(inner: &Arc<Inner>, mut command: Command, id: u64) -> std::io::Result<Worker> {
    let mut child = command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    let mut stdin = child.stdin.take().expect("stdin is piped");
    let stdout = child.stdout.take().expect("stdout is piped");
    let stderr = forward(child.stderr.take().expect("stderr is piped"));

    let (requests, queue) = channel::<Request>();
    std::thread::spawn(move || {
        for request in queue {
            let mut line = serde_json::to_string(&request).expect("serializable");
            line.push('\n');
            if stdin.write_all(line.as_bytes()).is_err() {
                break;
            }
        }
    });

    // Weak, so that dropping the last handle ends the session and its workers.
    let session: Weak<Inner> = Arc::downgrade(inner);
    std::thread::spawn(move || {
        let mut spoke = false;
        let mut stdout = BufReader::new(stdout);
        let mut line = String::new();
        loop {
            line.clear();
            if !matches!(stdout.read_line(&mut line), Ok(1..)) {
                break;
            }
            spoke = true;
            let mut event = serde_json::from_str::<Event>(line.trim_end())
                .map_err(|e| format!("unexpected output of the Python worker: {e}"));
            if let Ok(event) = &mut event {
                let length = event.bytes_following();
                if length > 0 {
                    // Not allocated before it arrives: the length could be anything.
                    let mut data = Vec::new();
                    let read = (&mut stdout).take(length).read_to_end(&mut data);
                    if read.ok() != usize::try_from(length).ok() {
                        break;
                    }
                    event.attach(data);
                }
            }
            let Some(inner) = session.upgrade() else {
                return;
            };
            inner.event(id, Some(event), "");
        }
        // Dying without a word, e.g. unable to `import plexure`: what it wrote
        // to stderr says why. (Not waiting for ever: processes it started may
        // keep stderr open.)
        let output = if spoke {
            String::new()
        } else {
            stderr
                .recv_timeout(Duration::from_secs(1))
                .unwrap_or_default()
        };
        if let Some(inner) = session.upgrade() {
            inner.event(id, None, &output);
        }
    });

    Ok(Worker {
        id,
        child,
        requests,
    })
}

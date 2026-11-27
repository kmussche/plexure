//! A session: the Python worker for a script, and the [`Engine`] deciding what it
//! computes. Shared by the native app and the web server.

use crate::source::{Fingerprint, Source};
use crate::stats::{self, Gpu};
use plexure_core::protocol::{BrowserSources, Event, Failure, Request, RunId};
use plexure_core::{
    Bundle, DataReply, DirQuery, Engine, FolderQuery, Folders, Graph, ImageData, ImageQuery, Listing, LogBatch,
    LogBuffer, NodeState, Page, PageQuery, ParamKey, Place, PyodideMode, Restore, Run, SavedValue, Snapshot,
    Stats, ValueData, ValueQuery, file_key, files,
};
use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;
use std::io::{BufRead, BufReader, Read, Write};
use std::process::{Child, ChildStderr, Command, Stdio};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, Weak};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tokio::sync::watch;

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

#[derive(Default)]
struct State {
    /// The chosen file.
    source: Source,
    /// The file the graph came from.
    graph_file: Option<String>,
    engine: Engine,
    /// The worker of the graph shown.
    worker: Option<Worker>,
    /// A worker that is still importing the script.
    loading: Option<Worker>,
    /// Fingerprint of the script as of the latest load that was started.
    loaded: Fingerprint,
    error: Option<String>,
    revision: u64,
    graph_version: u64,
    next_worker: u64,
    started: HashMap<u64, Instant>,
    notify: Option<Box<dyn Fn() + Send>>,
    /// Requests for data the worker has not answered yet, by id.
    queries: HashMap<u64, Query>,
    next_query: u64,
    /// Whether a UI still has to say what to restore.
    awaiting_restore: bool,
    /// Whether the dark theme was chosen.
    dark: Option<bool>,
    /// What was chosen for pyodide nodes.
    pyodide: Option<PyodideMode>,
    /// The parameter values of the files seen, by [`file_key`].
    values: BTreeMap<String, Vec<SavedValue>>,
    /// Tells this session apart from others, see [`Snapshot::session`].
    id: u64,
    /// What browsers need to compute the pyodide nodes of the graph.
    browser: Option<Box<BrowserSources>>,
    /// What the workers logged.
    logs: LogBuffer,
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
enum Query {
    Page(PageQuery, Box<dyn FnOnce(Page) + Send>),
    Image(ImageQuery, Box<dyn FnOnce(ImageData) + Send>),
    Value(ValueQuery, Box<dyn FnOnce(ValueData) + Send>),
    Export(RunId, Box<dyn FnOnce(DataReply) + Send>),
}

impl Query {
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
            Self::Value(query, _) => Request::Value {
                id,
                query: query.clone(),
            },
            Self::Export(run, _) => Request::Export { id, run: *run },
        }
    }

    /// Answers that there is no data, and why.
    fn fail(self, error: &str) {
        match self {
            Self::Page(query, reply) => reply(Page {
                query,
                rows: Err(error.into()),
            }),
            Self::Image(query, reply) => reply(ImageData {
                query,
                content: Err(error.into()),
            }),
            Self::Value(query, reply) => reply(ValueData {
                query,
                page: Err(error.into()),
            }),
            Self::Export(_, reply) => reply(DataReply::Gone),
        }
    }
}

impl State {
    fn graph_key(&self) -> Option<String> {
        let file = self.graph_file.as_deref()?;
        Some(file_key(Some(&self.source.root_name()), file))
    }

    /// The values the current graph's file had.
    fn recalled(&self) -> Vec<SavedValue> {
        self.graph_key()
            .and_then(|key| self.values.get(&key).cloned())
            .unwrap_or_default()
    }

    /// Stops waiting for a UI to restore: with what it says, or because the user
    /// does something.
    fn release(&mut self) {
        if std::mem::take(&mut self.awaiting_restore) {
            let values = self.recalled();
            self.engine.release(&values);
        }
    }

    /// Answers every outstanding query: their worker is gone.
    fn drop_queries(&mut self) {
        for (_, query) in self.queries.drain() {
            query.fail("this result is no longer available");
        }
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
    /// pyodide nodes left to the browsers.
    pub fn for_web(source: Source) -> Self {
        let mut engine = Engine::new(Place::Server);
        engine.hold();
        Self::start(State {
            source,
            engine,
            awaiting_restore: true,
            ..State::default()
        })
    }

    /// Like [`Self::new`], for a UI that stores state: nodes with parameters do not
    /// run before it has called [`Self::restore`] (or the user did something), so
    /// they do not run with other values than they had.
    pub fn awaiting_restore(source: Source) -> Self {
        let mut engine = Engine::default();
        engine.hold();
        Self::start(State {
            source,
            engine,
            awaiting_restore: true,
            root_access: RootAccess::Anyone,
            ..State::default()
        })
    }

    fn start(mut state: State) -> Self {
        state.id = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            // Exact in a browser's numbers too.
            .map_or(0, |t| t.as_micros() as u64 % (1 << 53));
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
        // Before running what was held back. A theme chosen since counts for more.
        if let (None, Some(dark)) = (state.dark, restore.dark) {
            state.dark = Some(dark);
            state.engine.set_dark(dark);
        }
        if let (None, Some(mode)) = (state.pyodide, restore.pyodide) {
            state.pyodide = Some(mode);
            state.engine.set_without_browsers(mode == PyodideMode::Off);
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

    /// The log entries after the one numbered `after` (0 for all).
    pub fn logs(&self, after: u64) -> LogBatch {
        let state = self.lock();
        state.logs.since(state.id, after)
    }

    /// Forgets what was logged so far.
    pub fn clear_logs(&self) {
        let mut state = self.lock();
        state.logs.clear();
        self.inner.logs_changed(&state);
    }

    /// Imports the script in a new worker, which replaces the current one if that
    /// succeeds. Does nothing while already loading.
    pub fn reload(&self) {
        let mut state = self.lock();
        self.start_loading(&mut state);
    }

    /// Shows the file at `relative` below the root instead, abandoning a load
    /// that is in progress. Like with reloading, the current graph stays if it
    /// cannot be imported.
    pub fn open(&self, relative: &str) {
        let mut state = self.lock();
        match state.source.open(relative) {
            Ok(source) => {
                state.release();
                state.source = source;
                state.loading = None;
                state.error = None;
                self.start_loading(&mut state);
            }
            Err(error) => {
                state.error = Some(error);
                self.inner.publish(&mut state);
            }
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
        let old = state.source.root_name();
        state.source.set_root(directory)?;
        let root = state.source.root_name();
        // The file of the graph is named relative to the root.
        if let Some(file) = &state.graph_file {
            let full = PathBuf::from(file_key(Some(&old), file));
            let name = full.strip_prefix(&root).unwrap_or(&full);
            state.graph_file = Some(name.display().to_string());
        }
        self.inner.publish(&mut state);
        Ok(())
    }

    /// What directories there are in one, wherever it is.
    pub fn folders(&self, query: FolderQuery) -> Folders {
        let root = self.lock().source.root().to_owned();
        let home = std::env::var_os("HOME").map(PathBuf::from);
        files::folders(&root, home.as_deref(), query)
    }

    /// The directories and Python files of a directory below the root.
    pub fn list_dir(&self, query: DirQuery) -> Listing {
        let root = self.lock().source.root().to_owned();
        let entries = files::list(&root, &query.dir);
        Listing { query, entries }
    }

    /// Reloads if the script changed since the last load.
    pub fn reload_if_changed(&self) {
        let mut state = self.lock();
        if state.source.fingerprint() != state.loaded {
            self.start_loading(&mut state);
        }
    }

    /// Gives a parameter a value, `None` to unset it.
    pub fn set_parameter(&self, key: ParamKey, text: Option<String>) {
        let mut state = self.lock();
        state.release();
        state.engine.set_parameter(key, text);
        self.inner.publish(&mut state);
    }

    /// Chooses the dark or light theme, which figures are drawn for.
    pub fn set_theme(&self, dark: bool) {
        let mut state = self.lock();
        if state.dark != Some(dark) {
            state.dark = Some(dark);
            state.engine.set_dark(dark);
            self.inner.publish(&mut state);
        }
    }

    /// Chooses how browsers compute pyodide nodes; if they are not to, the
    /// session of the web server computes them itself.
    pub fn set_pyodide(&self, mode: PyodideMode) {
        let mut state = self.lock();
        if state.pyodide != Some(mode) {
            state.pyodide = Some(mode);
            state.engine.set_without_browsers(mode == PyodideMode::Off);
            self.inner.publish(&mut state);
        }
    }

    /// Fetches rows of a data frame; `reply` gets them later, from another thread.
    /// It must not call back into the session.
    pub fn page(&self, query: PageQuery, reply: impl FnOnce(Page) + Send + 'static) {
        self.ask(Query::Page(query, Box::new(reply)));
    }

    /// Fetches an image of a result, like [`Self::page`] does rows.
    pub fn image(&self, query: ImageQuery, reply: impl FnOnce(ImageData) + Send + 'static) {
        self.ask(Query::Image(query, Box::new(reply)));
    }

    /// Fetches part of a structured result, like [`Self::page`] does rows.
    pub fn value(&self, query: ValueQuery, reply: impl FnOnce(ValueData) + Send + 'static) {
        self.ask(Query::Value(query, Box::new(reply)));
    }

    /// The encoded result of a run, for a browser to compute with.
    pub fn export(&self, run: RunId, reply: impl FnOnce(DataReply) + Send + 'static) {
        // Only what is current: anything else is about to be replaced.
        let current = self.lock().engine.node_states().iter().any(
            |state| matches!(state, NodeState::Done { run: done, .. } if *done == run),
        );
        if current {
            self.ask(Query::Export(run, Box::new(reply)));
        } else {
            reply(DataReply::Gone);
        }
    }

    /// What a browser needs to compute the pyodide nodes of the graph shown.
    pub fn bundle(&self) -> Bundle {
        let state = self.lock();
        let sources = match &state.browser {
            None => Err("there are no pyodide nodes".into()),
            Some(_) if self.dist(&state).is_none() => {
                Err("Pyodide is not installed: install `plexure[pyodide]` for the \
                     Python running your files, or set PLEXURE_PYODIDE"
                    .into())
            }
            Some(sources) => Ok(BrowserSources {
                // A path of this machine, which browsers have no use for.
                pyodide: None,
                ..(**sources).clone()
            }),
        };
        Bundle {
            graph_version: state.graph_version,
            version: plexure_core::version().into(),
            sources,
        }
    }

    /// The directory of the Pyodide distribution: `$PLEXURE_PYODIDE`, or that of
    /// the `plexure-pyodide` package the worker found.
    pub fn pyodide_dist(&self) -> Option<PathBuf> {
        self.dist(&self.lock())
    }

    fn dist(&self, state: &State) -> Option<PathBuf> {
        std::env::var_os("PLEXURE_PYODIDE")
            .filter(|dir| !dir.is_empty())
            .map(PathBuf::from)
            .or_else(|| state.browser.as_ref()?.pyodide.as_ref().map(PathBuf::from))
    }

    fn ask(&self, query: Query) {
        let mut state = self.lock();
        state.next_query += 1;
        let id = state.next_query;
        match &state.worker {
            Some(worker) if worker.requests.send(query.request(id)).is_ok() => {
                state.queries.insert(id, query);
            }
            _ => query.fail("the Python worker is not running"),
        }
    }

    /// The memory plexure and its Python workers use now.
    pub fn stats(&self) -> Stats {
        // The worker of the graph shown, and one importing to replace it.
        let pids: Vec<u32> = {
            let state = self.lock();
            let workers = state.worker.iter().chain(&state.loading);
            workers.map(|w| w.child.id()).collect()
        };
        Stats {
            app: stats::ram("self"),
            python: pids
                .iter()
                .filter_map(|pid| stats::ram(&pid.to_string()))
                .reduce(|a, b| a + b),
            vram: self.gpu.used(&pids),
            browser: None,
            pyodide: None,
            pyodide_spare: None,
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
        Snapshot {
            session: state.id,
            revision: state.revision,
            graph_version: state.graph_version,
            graph: state.engine.graph().clone(),
            root: Some(state.source.root_name()),
            can_change_root: state.root_access != RootAccess::Nobody,
            file: state.source.file_name(),
            graph_file: state.graph_file.clone(),
            error: state.error.clone(),
            loading: state.loading.is_some(),
            awaiting_restore: state.awaiting_restore,
            dark: state.dark,
            pyodide: state.pyodide,
            params: state.engine.params(),
            nodes: state.engine.node_states().to_vec(),
            running: state
                .engine
                .active()
                .map(|a| Run {
                    id: a.run,
                    node: a.node,
                    elapsed_secs: state
                        .started
                        .get(&a.run)
                        .map_or(0.0, |t| t.elapsed().as_secs_f64()),
                    stale: a.stale,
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

    /// Sends what the engine wants and tells everyone about the change.
    fn publish(&self, state: &mut State) {
        let requests = state.engine.take_requests();
        for request in requests {
            if let Request::Run { run, .. } = request {
                state.started.insert(run, Instant::now());
            }
            if let Some(worker) = &state.worker {
                let _ = worker.requests.send(request);
            }
        }
        // Remembered for when another file is shown and this one again later.
        if !state.awaiting_restore
            && let Some(key) = state.graph_key()
        {
            let values = state.engine.saved_values();
            state.values.insert(key, values);
        }
        state.revision += 1;
        self.revisions.send_if_modified(|revision| {
            let subscribed = revision.is_some();
            if subscribed {
                *revision = Some(state.revision);
            }
            subscribed
        });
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
        state.worker = state.loading.take();
        state.browser = browser;
        state.drop_queries();
        state.error = None;
        state.graph_version += 1;
        state.started.clear();
        let file = state.source.file_name();
        // Another file's values mean nothing here; it may have had its own.
        if state.graph_file != file {
            state.engine.forget_values();
            state.graph_file = file;
            let values = state.recalled();
            state.engine.set_graph_with(graph, &values);
        } else {
            state.engine.set_graph(graph);
        }
    }

    fn load_failed(&self, state: &mut State, error: String) {
        eprintln!("error: {error}");
        state.loading = None;
        state.error = Some(error);
    }

    /// Handles what worker `id` said; `None` when it closed its output, then with
    /// what it wrote to stderr if it never said anything.
    fn event(&self, id: u64, event: Option<Result<Event, String>>, stderr: &str) {
        let mut state = self.lock();
        let loading = state.loading.as_ref().is_some_and(|w| w.id == id);
        let current = state.worker.as_ref().is_some_and(|w| w.id == id);
        match event {
            Some(Ok(Event::Log { record })) if current || loading => {
                state.logs.push(record);
                self.logs_changed(&state);
                return;
            }
            Some(Ok(Event::Loaded { graph, browser })) if loading => match graph.validate() {
                Ok(()) => self.loaded(&mut state, graph, browser),
                Err(e) => self.load_failed(&mut state, e.to_string()),
            },
            Some(Ok(Event::Export { id: export, data })) if current => {
                if let Some(Query::Export(_, reply)) = state.queries.remove(&export) {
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
            Some(Ok(Event::Done { run, output })) if current => {
                state.started.remove(&run);
                state.engine.done(run, output);
            }
            Some(Ok(Event::Failed { run, failure })) if current => {
                state.started.remove(&run);
                state.engine.failed(run, failure);
            }
            Some(Ok(Event::Page { id: page, rows })) if current => {
                if let Some(Query::Page(query, reply)) = state.queries.remove(&page) {
                    reply(Page { query, rows });
                }
                // Nothing a snapshot shows changed.
                return;
            }
            Some(Ok(Event::Image { id: image, content })) if current => {
                if let Some(Query::Image(query, reply)) = state.queries.remove(&image) {
                    reply(ImageData { query, content });
                }
                return;
            }
            Some(Ok(Event::Value { id: value, page })) if current => {
                if let Some(Query::Value(query, reply)) = state.queries.remove(&value) {
                    reply(ValueData { query, page });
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
                state.worker = None;
                state.drop_queries();
                let message = "the Python worker exited; reload to restart it".to_owned();
                eprintln!("error: {message}");
                state.error = Some(message.clone());
                state.engine.worker_lost(Failure {
                    details: message.clone(),
                    message,
                });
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
        for line in BufReader::new(stdout).lines() {
            let Ok(line) = line else { break };
            spoke = true;
            let event = serde_json::from_str(&line)
                .map_err(|e| format!("unexpected output of the Python worker: {e}"));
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

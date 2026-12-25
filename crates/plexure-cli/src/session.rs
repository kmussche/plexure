//! A session: the Python worker for a script, and the [`Engine`] deciding what it
//! computes. Shared by the native app and the web server.

mod diagnose;

use crate::export;
use crate::results_db;
use crate::source::{Fingerprint, Source};
use crate::stats::{self, Gpu};
use plexure_core::Lane;
use plexure_core::command::{
    self, Answer, Assignment, JobAction, NodeCommand, ScopeAction, ScopeReport,
};
use plexure_core::database::{
    DatabaseQuery, DatabaseReply, Inventory, Shown, TableAction, TableChange,
};
use plexure_core::driver::{self, Asked, Driver, Handled};
use plexure_core::job::{
    Axis, CONFIRM_ABOVE, CodeJob, ExportTask, Held, Rendered, Written, parse_template,
};
use plexure_core::journal::{JournalQuery, JournalReply};
use plexure_core::protocol::{BrowserSources, Event, Failure, Request, RunId};
use plexure_core::{
    ActionRequest, AnnotateRequest, Bundle, Carried, ClientContexts, Confirmation, ContextId,
    ContextSnapshot, DEFAULT_MAX_RUNS, DIRECTORY, DataReply, Demand, DirQuery, DocQuery, Engine,
    FileDoc, FileReply, FileStamps, FrameData, Graph, ImageContent, ImageData, ImageQuery,
    InteractQuery, Job, JobId, JobStatus, Jobs, Listing, LogBatch, LogBuffer, LogRecord,
    NodeAction, NodeState, OpenSession, Outcome, Page, PageQuery, ParamKey, PathListing, PathQuery,
    Place, PluginAllData, PluginAllQuery, PluginData, PluginQuery, PyodideMode, ROOT_CONTEXT,
    RecentValues, Restore, RunBatch, RunBuffer, RunContext, RunRecord, SavedScopes, SavedSelection,
    ScopeId, ScopeTree, Search, SearchQuery, SelectRow, SessionMemory, Snapshot, Stats, Storing,
    UiAction, UiQuery, UiReply, Unselect, ValueData, ValueQuery, doc, file_key, files, search,
};
use std::collections::{BTreeMap, BTreeSet};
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
/// The client the command line is, among those with demands and contexts.
const COMMAND_LINE: u64 = u64::MAX;
/// The client the native app is, the only one of its session.
const NATIVE: u64 = 0;

/// What a UI has in view and wants the displays of, for the graph of a version.
#[derive(Default)]
struct Wanted {
    version: u64,
    nodes: BTreeSet<String>,
    /// Of those, the ones in a tab in front.
    visible: BTreeSet<String>,
}

/// The nodes a UI has in view in a context, by name, and of those the ones in a
/// tab in front.
type InView = (BTreeSet<String>, BTreeSet<String>);

/// A running `plexure._worker`. Dropping it kills the process.
struct Worker {
    id: u64,
    child: Child,
    /// Written to the worker by a separate thread, so we never block on it.
    requests: Sender<Request>,
    /// The last of what it wrote to stderr.
    stderr: Arc<Mutex<diagnose::Stderr>>,
}

impl Drop for Worker {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// How long a reload waits for the old worker to give what is kept in memory.
const HANDOVER_GRACE: Duration = Duration::from_secs(5);

/// The ids of the exports of a handover, apart from those of the driver.
const HANDOVER_IDS: u64 = 1 << 62;

/// What is on its way from the worker being replaced to the next one.
#[derive(Default)]
struct Handover {
    /// Asked of the old worker, by the id of the export.
    asked: BTreeMap<u64, Vec<Carried>>,
    /// Arrived, with the encoded object.
    arrived: Vec<(Vec<Carried>, String)>,
    next: u64,
}

/// How often the files which parameters name are looked at.
const CHECK_FILES_EVERY: Duration = Duration::from_millis(500);

/// Tells files apart by when they were written and how long they are.
struct DiskStamps;

impl FileStamps for DiskStamps {
    fn stamp(&self, path: &str) -> Option<String> {
        let meta = std::fs::metadata(path).ok()?;
        let written = meta.modified().ok()?.duration_since(UNIX_EPOCH).ok()?;
        let written = written.as_nanos();
        match (meta.is_file(), meta.is_dir()) {
            (true, _) => Some(format!("{written}:{}", meta.len())),
            (_, true) => Some(format!("{DIRECTORY}{written}")),
            _ => None,
        }
    }
}

/// What a spare worker imports ahead, see [`Request::Prepare`].
#[derive(Clone, PartialEq)]
struct Preload {
    modules: Vec<String>,
    sources: Vec<PathBuf>,
    imports: Vec<String>,
}

/// A worker which imports libraries ahead of the next load of `path`.
struct Spare {
    path: PathBuf,
    preload: Preload,
    worker: Worker,
}

/// A graph and what computes it.
#[derive(Default)]
struct Computed {
    /// The file the graph came from, with where it is; `None` before there is one.
    source: Option<Source>,
    /// The engine, and what it takes to compute with the worker.
    driver: Driver<Token>,
    /// `None` if it exited.
    worker: Option<Worker>,
    /// The workers nodes name (see [`plexure_core::Node::worker`]), each started
    /// when a run is first for it.
    workers: BTreeMap<String, Worker>,
    graph_version: u64,
    /// What browsers need to compute the browser nodes of the graph.
    browser: Option<Box<BrowserSources>>,
    /// Fingerprint of the file when it was loaded.
    fingerprint: Fingerprint,
    /// The database of results, if there are `persist` nodes.
    database: Option<PathBuf>,
    /// Its data storage, if results go into files.
    data_storage: Option<PathBuf>,
    /// Its scopes, each a context of the engine; the main one (`Default`
    /// when the file was loaded) is the root of every client, and the root of
    /// the engine has no values.
    scopes: ScopeTree,
    /// What the database of results has of them, to tell whether they changed.
    saved_scopes: SavedScopes,
    /// What each client has in view in the scopes, by the context of the
    /// scope: the nodes and those of them in a tab in front.
    scope_demands: BTreeMap<u64, BTreeMap<ContextId, InView>>,
    /// The contexts the UIs and the command line made in its engine.
    contexts: ClientContexts,
    /// Its jobs, which make contexts of their own.
    jobs: Jobs,
}

/// Why a job the file declares is not saved over or deleted.
const IN_THE_CODE: &str = "the job is defined in the code of the file: change it there";

impl Computed {
    fn engine(&self) -> &Engine {
        self.driver.engine()
    }

    fn engine_mut(&mut self) -> &mut Engine {
        self.driver.engine_mut()
    }

    fn path(&self) -> Option<PathBuf> {
        self.source.as_ref()?.file()
    }

    /// Where the database of its results is, which also keeps its jobs.
    fn location(&self) -> Result<results_db::Location, String> {
        let path = self.path().ok_or("no file is shown")?;
        let source = self.source.as_ref().ok_or("no file is shown")?;
        results_db::locate(&path, source.database(), source.data_storage())
    }

    /// Gives the engine another graph of the same file: the scopes, the
    /// contexts of the clients and the jobs are made again for its parameters,
    /// and the rows selected in `Default` selected again.
    fn set_graph(&mut self, graph: Graph) {
        let Computed {
            driver,
            scopes,
            contexts,
            jobs,
            ..
        } = self;
        let engine = driver.engine_mut();
        let selections = engine.saved_selections();
        scopes.pull(engine);
        let kept = contexts.keep(engine);
        engine.set_graph(graph);
        scopes.replace_disallowed(engine);
        apply_scopes(scopes, contexts, engine);
        engine.restore_selections(&selections);
        contexts.set_again(engine, kept);
        jobs.set_graph(engine);
        self.apply_scope_demands();
        // Those of the old graph go with their imports.
        self.workers.clear();
        self.driver.reset_workers();
    }

    /// The context of the scope a path of the command line names, made if it
    /// is missing and `create` says so; without a path that of the main scope
    /// (made if there is none).
    fn scope_context(&mut self, path: Option<&str>, create: bool) -> Result<ContextId, String> {
        let id = self.edit_scopes(|scopes, _, _| match path {
            Some(path) if create => scopes.ensure(path),
            Some(path) => scopes
                .resolve(path)
                .ok_or_else(|| format!("there is no scope `{path}`")),
            None => Ok(scopes.ensure_main()),
        });
        id.map(ScopeTree::context)
    }

    /// Deletes the scopes made since `before` was the set of them, which have
    /// nothing below them but each other.
    fn forget_scopes_made_since(&mut self, before: &BTreeSet<ScopeId>) {
        let _ = self.edit_scopes(|scopes, _, _| {
            let made: Vec<ScopeId> = scopes
                .scopes()
                .iter()
                .map(|s| s.id)
                .filter(|id| !before.contains(id))
                .collect();
            // Each after its parent: the children first.
            for id in made.into_iter().rev() {
                scopes.delete(id, &[])?;
            }
            Ok(())
        });
    }

    /// How its jobs stand, with the paths of their scopes.
    fn job_statuses(&self) -> Vec<JobStatus> {
        let mut statuses = self.jobs.statuses();
        for status in &mut statuses {
            status.scope = status.job.scope.and_then(|id| self.scopes.path(id));
        }
        statuses
    }

    /// Takes the values the engine has in the scopes into the tree, and keeps
    /// the tree in the database of results if it is not what it has: nothing
    /// is made for the tree a session makes itself.
    fn keep_scopes(&mut self) {
        let Computed {
            driver,
            scopes,
            jobs,
            ..
        } = self;
        scopes.pull(driver.engine());
        // Before the jobs advance: automatic ones start over for new values.
        jobs.scopes_changed(scopes);
        // Such as of a new parameter, or what a node now says its default is.
        if scopes.copy_defaults(driver.engine_mut()) {
            scopes.pull(driver.engine());
            jobs.scopes_copied(scopes);
        }
        let tree = scopes.saved();
        if tree == self.saved_scopes {
            return;
        }
        self.saved_scopes = tree.clone();
        let saved = self
            .location()
            .and_then(|l| results_db::save_scopes(&l, &tree));
        if let Err(why) = saved {
            eprintln!("error: the scopes cannot be saved: {why}");
        }
    }

    /// Switches the node called `name` off or on again, and keeps that in the
    /// database of results.
    fn set_disabled(&mut self, name: &str, disabled: bool) -> Result<(), String> {
        let engine = self.driver.engine();
        let graph = engine.graph();
        let node = graph.nodes().iter().find(|n| n.name == name);
        let mut names = engine.disabled_nodes().clone();
        if disabled {
            node.ok_or_else(|| format!("there is no node `{name}`"))?;
            names.insert(name.to_owned());
        } else {
            if node.is_some_and(|n| n.disabled) {
                return Err(format!(
                    "`{name}` is disabled in the code (`@node(disable=True)`)"
                ));
            }
            names.remove(name);
        }
        if &names == engine.disabled_nodes() {
            return Ok(());
        }
        let saved = self
            .location()
            .and_then(|location| results_db::save_disabled(&location, &names));
        if let Err(why) = saved {
            eprintln!("error: what is disabled cannot be saved: {why}");
        }
        self.driver.engine_mut().set_disabled_nodes(names);
        Ok(())
    }

    /// Changes the scopes: `edit` is given the tree, with the values the
    /// engine has in it, the contexts of the clients and the engine (to move
    /// what is below a scope which goes); then the engine is made to have what
    /// the tree says.
    fn edit_scopes<R>(
        &mut self,
        edit: impl FnOnce(&mut ScopeTree, &mut ClientContexts, &mut Engine) -> Result<R, String>,
    ) -> Result<R, String> {
        let Computed {
            driver,
            scopes,
            contexts,
            ..
        } = self;
        let engine = driver.engine_mut();
        scopes.pull(engine);
        let result = edit(scopes, contexts, engine);
        apply_scopes(scopes, contexts, engine);
        self.apply_scope_demands();
        result
    }

    /// What the clients have in view in the scope whose context is `context`.
    fn scope_demand(&self, context: ContextId) -> InView {
        let wanted = self.scope_demands.values().filter_map(|m| m.get(&context));
        let mut nodes = BTreeSet::new();
        let mut visible = BTreeSet::new();
        for (n, v) in wanted {
            nodes.extend(n.iter().cloned());
            visible.extend(v.iter().cloned());
        }
        (nodes, visible)
    }

    /// Tells the engine which nodes keep what they display in each of the
    /// contexts: those a scope has on, in it and below it.
    fn apply_debug(&mut self) {
        self.scopes.apply_debug(self.driver.engine_mut());
    }

    /// Tells the engine what the clients have in view in the scopes, but the
    /// main one, which the state tells with what is in view in the root.
    fn apply_scope_demands(&mut self) {
        self.apply_debug();
        let main = self.contexts.main();
        let scopes = &self.scopes;
        for demands in self.scope_demands.values_mut() {
            demands.retain(|context, _| scopes.scope_of(*context).is_some());
        }
        let contexts: Vec<ContextId> = scopes
            .scopes()
            .iter()
            .map(|s| ScopeTree::context(s.id))
            .filter(|&context| context != main)
            .collect();
        for context in contexts {
            let (nodes, visible) = self.scope_demand(context);
            let engine = self.driver.engine_mut();
            engine.set_demand_in(context, &nodes);
            engine.set_visible_in(context, &visible);
        }
    }

    /// The runs which ended since the last call, as of `now`.
    fn ended(&mut self, now: f64) -> Vec<RunRecord> {
        let jobs = &self.jobs;
        // Kept for every client: only the root can be told apart.
        let main = self.contexts.main();
        let place = |context| match context {
            context if context == main => RunContext::Root,
            _ => RunContext::Other,
        };
        let mut ended =
            self.driver
                .ended_marked(now, |context| jobs.label(context).map(str::to_owned), place);
        for run in &mut ended {
            run.started_ms = instant(run.duration_secs);
        }
        ended
    }

    /// Sends what the engine wants. `start` starts a worker for a file, for
    /// the named ones, which run nothing before they are wanted.
    fn send(&mut self, now: f64, start: &mut Start<'_>) {
        let mut failed: Vec<(String, String)> = Vec::new();
        for (lane, request) in self.driver.take_routed(now) {
            if let Some(name) = &lane
                && self.worker.is_some()
                && !self.workers.contains_key(name)
                && matches!(
                    request,
                    Request::Run { .. } | Request::Load { .. } | Request::Import { .. }
                )
                && !failed.iter().any(|(n, _)| n == name)
                && let Some(source) = &self.source
            {
                match start(source) {
                    Ok(worker) => {
                        self.workers.insert(name.clone(), worker);
                    }
                    Err(error) => failed.push((name.clone(), error.to_string())),
                }
            }
            if let Some(requests) = self.sender(&lane) {
                let _ = requests.send(request);
            }
        }
        for (name, error) in failed {
            let message = format!("cannot start the worker `{name}`: {error}");
            eprintln!("error: {message}");
            self.lose_worker(&name, message.clone(), message);
        }
    }

    /// Where requests for the worker of `lane` go, if it runs.
    fn sender(&self, lane: &Lane) -> Option<Sender<Request>> {
        let worker = match lane {
            None => self.worker.as_ref(),
            Some(name) => self.workers.get(name),
        };
        worker.map(|w| w.requests.clone())
    }

    /// The name of the named worker with this id.
    fn named(&self, id: u64) -> Option<String> {
        let found = self.workers.iter().find(|(_, w)| w.id == id);
        found.map(|(name, _)| name.clone())
    }

    /// Ends the named worker `name` and fails what it had.
    fn lose_worker(&mut self, name: &str, message: String, details: String) {
        self.workers.remove(name);
        let failure = Failure {
            message,
            details,
            ..Default::default()
        };
        for (answer, token) in self.driver.worker_lost(name, failure) {
            token(answer);
        }
    }

    /// Answers every query which waits: the worker is gone or replaced.
    fn drop_queries(&mut self) {
        for (answer, token) in self.driver.drop_queries(GONE) {
            token(answer);
        }
    }
}

/// What delivers the answer to a query of the worker.
type Token = Box<dyn FnOnce(driver::Answer) + Send>;

/// The processes of the session of a file: its name, all of them, and those of
/// the named workers.
type FilePids = (String, Vec<u32>, Vec<(String, u32)>);

/// Starts a worker for the file of a source, see [`Computed::send`].
type Start<'a> = dyn FnMut(&Source) -> std::io::Result<Worker> + 'a;

/// For whoever sends nothing which would start a worker.
fn no_start(_: &Source) -> std::io::Result<Worker> {
    Err(std::io::Error::other("the session is ending"))
}

/// Why queries of a worker which is gone fail.
const GONE: &str = "this result is no longer available";

/// Makes the contexts of `scopes` in `engine` (see [`ScopeTree::apply`]), with
/// the main scope the root of every client, and clients naming the scopes by
/// their contexts.
fn apply_scopes(scopes: &mut ScopeTree, contexts: &mut ClientContexts, engine: &mut Engine) {
    for problem in scopes.apply(engine) {
        eprintln!("warning: {problem}");
    }
    contexts.set_main(engine.main());
    contexts.set_scope_contexts(scopes.scopes().iter().map(|s| ScopeTree::context(s.id)));
}

/// The instant `ago` seconds ago, in milliseconds since the Unix epoch.
fn instant(ago: f64) -> i64 {
    let now = jiff::Timestamp::now().as_millisecond();
    now - (ago.max(0.0) * 1000.0) as i64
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
    /// A worker with libraries imported, for the next load.
    spare: Option<Spare>,
    /// What the last load of each file said a spare is to import.
    preloads: BTreeMap<PathBuf, Preload>,
    handover: Handover,
    /// Whether that load replaced one whose files had changed, which watching
    /// does only once in a row: else saving again and again could keep the
    /// file from ever being loaded.
    replaced_load: bool,
    /// See [`Snapshot::changed`].
    changed: bool,
    error: Option<String>,
    revision: u64,
    /// Numbers graphs.
    graph_version: u64,
    next_engine: u64,
    next_worker: u64,
    notify: Option<Box<dyn Fn() + Send>>,
    /// Whether a UI still has to say what to restore.
    awaiting_restore: bool,
    /// Whether the dark theme was chosen.
    dark: Option<bool>,
    /// What was chosen for browser nodes.
    pyodide: Option<PyodideMode>,
    /// How many runs of node functions are underway at once at the most, if a UI
    /// chose or the command line says.
    max_runs: Option<usize>,
    /// The command line said, and no UI changes it.
    max_runs_fixed: bool,
    /// The selected rows of the files seen, by [`file_key`].
    selections: BTreeMap<String, Vec<SavedSelection>>,
    /// Tells this session apart from others, see [`Snapshot::session`].
    id: u64,
    /// Who waits for a worker to say what it is doing, by the id of the
    /// question; see [`Session::diagnose`].
    diagnoses: BTreeMap<u64, Sender<String>>,
    next_diagnosis: u64,
    /// The last context the command line made.
    command_context: ContextId,
    /// What the clock of the drivers counts from.
    epoch: Epoch,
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

/// The start of the session's clock, which its drivers measure time by.
struct Epoch(Instant);

impl Default for Epoch {
    fn default() -> Self {
        Self(Instant::now())
    }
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

/// How a file is identified when storing its values.
fn key_of(path: &Path) -> String {
    file_key(None, &path.display().to_string())
}

impl State {
    /// The files the latest load found the chosen file to depend on (the
    /// previous ones if that failed).
    fn watched(&self) -> Vec<PathBuf> {
        // Those of another file are not.
        let script = self.source.fingerprint(&[]);
        if self.loaded.first().map(|(path, _)| path) != script.first().map(|(path, _)| path) {
            return Vec::new();
        }
        self.loaded.iter().map(|(path, _)| path.clone()).collect()
    }

    /// Seconds since the session started, by which drivers measure time.
    fn now(&self) -> f64 {
        self.epoch.0.elapsed().as_secs_f64()
    }

    /// An engine for another file.
    fn new_engine(&mut self) -> Engine {
        let mut engine = Engine::new(self.place);
        // Apart from the runs of the other files, and below those of browsers.
        self.next_engine += 1;
        engine.number_from(self.next_engine << 32);
        engine.set_file_stamps(Box::new(DiskStamps));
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
        engine.set_max_runs(self.runs_at_once());
    }

    /// The spare worker of the chosen file, told to import it, if there is one
    /// which still runs.
    fn take_spare(&mut self) -> Option<Worker> {
        let path = self.source.file()?;
        let mut spare = self.spare.take_if(|spare| spare.path == path)?;
        if !matches!(spare.worker.child.try_wait(), Ok(None)) {
            return None;
        }
        spare.worker.requests.send(Request::Begin).ok()?;
        Some(spare.worker)
    }

    /// How many runs of node functions are underway at once at the most.
    fn runs_at_once(&self) -> usize {
        self.max_runs.unwrap_or(DEFAULT_MAX_RUNS)
    }

    /// The scopes saved with the file at `path`, in its database of results;
    /// `None` if there are none.
    fn saved_scopes(&self, path: Option<&Path>) -> Option<SavedScopes> {
        let path = path?;
        let source = &self.source;
        let found = results_db::locate(path, source.database(), source.data_storage())
            .and_then(|location| results_db::load_scopes(&location));
        found.unwrap_or_else(|why| {
            eprintln!("error: the saved scopes cannot be read: {why}");
            None
        })
    }

    /// The names of the nodes switched off of the file at `path`, as its
    /// database of results has them.
    fn saved_disabled(&self, path: Option<&Path>) -> BTreeSet<String> {
        let Some(path) = path else {
            return BTreeSet::new();
        };
        let source = &self.source;
        let found = results_db::locate(path, source.database(), source.data_storage())
            .and_then(|location| results_db::load_disabled(&location));
        found.unwrap_or_else(|why| {
            eprintln!("error: what is disabled cannot be read: {why}");
            BTreeSet::new()
        })
    }

    /// Stops waiting for a UI to restore: with what it says, or because the user
    /// does something.
    fn release(&mut self) {
        if std::mem::take(&mut self.awaiting_restore) {
            let path = self.shown.path();
            let selections = self.recalled_selections(path.as_deref());
            // The values are in the scopes.
            self.shown.engine_mut().release(&[]);
            self.shown.engine_mut().restore_selections(&selections);
        }
    }

    /// `job` with the values of context `freeze` of `client` if there is one (see
    /// [`plexure_core::job::freeze`]).
    fn frozen(&self, client: u64, freeze: Option<ContextId>, mut job: Job) -> Result<Job, String> {
        if let Some(id) = job.scope
            && self.shown.scopes.get(id).is_none()
        {
            return Err(format!("there is no scope {id}"));
        }
        let Some(context) = freeze else {
            return Ok(job);
        };
        let engine = self
            .shown
            .contexts
            .engine_id(client, context)
            .ok_or("the values it was to fix are gone")?;
        job.axes = plexure_core::job::freeze(self.shown.engine(), engine, &job.targets)?;
        Ok(job)
    }

    /// Whether the files of the exports of `job` can be below the root.
    fn check_confined(&self, job: &Job) -> Result<(), String> {
        let root = self.source.root();
        let base = export::base_dir(root, job.base.as_deref());
        if job.base.is_some() {
            export::place(root, job.base.as_deref().unwrap_or(""), Some(root))?;
        }
        for export in &job.exports {
            // Whatever the names of parameters make of it, and the default
            // pattern if there is none.
            let pattern = match export.path.trim() {
                "" => "x.png",
                path => path,
            };
            let parts = parse_template(pattern)?;
            let any = Rendered::new(&parts, &export.node, |_| Some("x".into()));
            export::place(&base, &any.path(0), Some(root))?;
        }
        Ok(())
    }

    /// The files kept, by file.
    fn computed_of(&mut self, file: &Path) -> Option<&mut Computed> {
        if self.shown.path().as_deref() == Some(file) {
            return Some(&mut self.shown);
        }
        self.parked.get_mut(file).map(|p| &mut p.computed)
    }

    /// The automatic jobs saved with the file at `path`, in its database.
    fn saved_jobs(&self, path: Option<&Path>) -> Vec<Job> {
        let Some(path) = path else {
            return Vec::new();
        };
        let source = &self.source;
        let found = results_db::locate(path, source.database(), source.data_storage())
            .and_then(|location| results_db::load_jobs(&location));
        found.unwrap_or_else(|why| {
            eprintln!("error: the saved jobs cannot be read: {why}");
            Vec::new()
        })
    }

    /// Notes which jobs are done with and starts the next ones, of the file
    /// shown only: those of others wait.
    fn advance_jobs(&mut self) {
        let start = !self.awaiting_restore;
        let parked = self.parked.values_mut().map(|p| (&mut p.computed, false));
        for (computed, shown) in std::iter::once((&mut self.shown, true)).chain(parked) {
            let start = start && shown && computed.worker.is_some();
            let Computed { driver, jobs, .. } = computed;
            if !jobs.is_empty() {
                jobs.advance(driver.engine_mut(), start);
            }
        }
    }

    /// What was selected in the file at `path`.
    fn recalled_selections(&self, path: Option<&Path>) -> Vec<SavedSelection> {
        path.and_then(|path| self.selections.get(&key_of(path)).cloned())
            .unwrap_or_default()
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
        let mut computed = std::mem::take(&mut self.shown);
        let Some(path) = computed.path().filter(|_| computed.worker.is_some()) else {
            computed.drop_queries();
            return;
        };
        // What went wrong with it, unless that was about another file.
        let chosen = self.source.file().as_ref() == Some(&path);
        let parked = Parked {
            loaded: if chosen {
                self.loaded.clone()
            } else {
                computed.fingerprint.clone()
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
        self.apply_settings(computed.engine_mut());
        self.shown = computed;
        true
    }

    /// Tells the engine of the graph shown what the UIs have in view.
    fn apply_demand(&mut self) {
        let version = self.shown.graph_version;
        let of_it = || self.demands.values().filter(|w| w.version == version);
        let mut demanded: BTreeSet<String> =
            of_it().flat_map(|w| w.nodes.iter().cloned()).collect();
        let mut visible: BTreeSet<String> =
            of_it().flat_map(|w| w.visible.iter().cloned()).collect();
        // The main scope is the root, and a UI may name it as a scope.
        let (nodes, in_front) = self.shown.scope_demand(self.shown.contexts.main());
        demanded.extend(nodes);
        visible.extend(in_front);
        self.shown.engine_mut().set_demand(&demanded);
        self.shown.engine_mut().set_visible(&visible);
        self.shown.apply_scope_demands();
    }

    /// Asks the worker what `str()` says of the records of the file shown which
    /// it was not asked about.
    fn describe_records(&mut self) {
        let computed = &mut self.shown;
        let worker = computed.worker.as_ref().map(|w| w.requests.clone());
        computed.driver.describe_records(|request| {
            worker
                .as_ref()
                .is_some_and(|requests| requests.send(request).is_ok())
        });
    }

    /// The files kept, the one shown first.
    fn all_computed(&mut self) -> impl Iterator<Item = &mut Computed> {
        let parked = self.parked.values_mut().map(|p| &mut p.computed);
        std::iter::once(&mut self.shown).chain(parked)
    }

    /// Whether `client` may make contexts: those which go once they are gone
    /// (with their stream of events), the native app and the command line.
    fn makes_contexts(&self, client: u64) -> bool {
        matches!(client, NATIVE | COMMAND_LINE) || self.connected.contains_key(&client)
    }

    /// Whether any run which was asked to stop has not yet.
    fn stopping(&self) -> bool {
        let parked = self.parked.values().map(|p| &p.computed);
        !self.retiring.is_empty()
            || std::iter::once(&self.shown)
                .chain(parked)
                .any(|c| c.worker.is_some() && c.engine().stopping())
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
    /// To the thread which writes the files of exports, once there is one.
    exports: Mutex<Option<Sender<ExportWork>>>,
    /// Itself, for that thread, which does not keep it alive.
    me: Weak<Inner>,
}

/// A file of an export to write.
struct ExportWork {
    /// The file whose job it is.
    file: PathBuf,
    /// Where files may go, if only below the root.
    confine: Option<PathBuf>,
    /// The base directory of the job, which its paths are relative to.
    base: PathBuf,
    task: ExportTask,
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
        // What the command line says no UI changes.
        state.max_runs = state.source.max_runs().or(state.max_runs);
        state.max_runs_fixed = state.source.max_runs().is_some();
        state.id = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            // Exact in a browser's numbers too.
            .map_or(0, |t| t.as_micros() as u64 % (1 << 53));
        state.shown.driver = Driver::new(state.new_engine());
        let session = Self {
            gpu: Gpu::default(),
            inner: Arc::new_cyclic(|me| Inner {
                state: Mutex::new(state),
                changed: Condvar::new(),
                revisions: watch::Sender::new(Some(0)),
                log_changes: watch::Sender::new(Some(0)),
                exports: Mutex::new(None),
                me: me.clone(),
            }),
        };
        session.reload();
        session.watch_files();
        session
    }

    /// Computes again what takes a file which changed, for as long as there
    /// is a handle to the session.
    fn watch_files(&self) {
        let session = Arc::downgrade(&self.inner);
        std::thread::spawn(move || {
            loop {
                std::thread::sleep(CHECK_FILES_EVERY);
                let Some(inner) = session.upgrade() else {
                    return;
                };
                let mut state = inner.lock();
                if state.shown.engine_mut().check_files() {
                    inner.publish(&mut state);
                }
            }
        });
    }

    /// Brings back where an earlier session was. Only the first call does anything,
    /// and only for a session from [`Self::awaiting_restore`].
    pub fn restore(&self, restore: Restore) {
        let mut state = self.lock();
        if !state.awaiting_restore {
            return;
        }
        state.selections = restore.selections;
        // Before running what was held back. A theme chosen since counts for more.
        if let (None, Some(dark)) = (state.dark, restore.dark) {
            state.dark = Some(dark);
            state.shown.engine_mut().set_dark(dark);
        }
        // What the command line says, or another UI chose, counts for more.
        if let (None, false, Some(n)) = (state.max_runs, state.max_runs_fixed, restore.max_runs) {
            state.max_runs = Some(n.max(1));
            let runs = state.runs_at_once();
            state.shown.engine_mut().set_max_runs(runs);
        }
        if let (None, Some(mode)) = (state.pyodide, restore.pyodide) {
            state.pyodide = Some(mode);
            state
                .shown
                .engine_mut()
                .set_without_browsers(mode == PyodideMode::Off);
        }
        let file = restore.file.filter(|_| state.source.file_name().is_none());
        let source = file.and_then(|f| state.source.open(&f).ok());
        // A file that is gone by now is not worth an error.
        let source = source.filter(Source::exists);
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
                state.loaded = state.shown.fingerprint.clone();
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
            if let Some(mut parked) = state.parked.remove(&path) {
                parked.computed.drop_queries();
                self.retire(&mut state, parked.computed);
            }
            state.runs.remove(&Some(path.clone()));
            state.logs.remove(&Some(path));
        }
        if let Some(path) = state.shown.path().filter(|p| named(&state, p)) {
            let mut computed = std::mem::take(&mut state.shown);
            computed.drop_queries();
            self.retire(&mut state, computed);
            state.shown.driver = Driver::new(state.new_engine());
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
            state.loaded = Vec::new();
            state.changed = false;
        }
        self.inner.keep_spare(&mut state);
        self.inner.publish(&mut state);
    }

    /// Ends a session: right away, unless runs which can be told to stop are
    /// underway, which then get [`SHUTDOWN_GRACE`] to do so.
    fn retire(&self, state: &mut State, mut computed: Computed) {
        let Some(id) = computed.worker.as_ref().map(|w| w.id) else {
            return;
        };
        if !computed.engine_mut().cancel_all() {
            return;
        }
        computed.send(state.now(), &mut no_start);
        state.retiring.push(computed);
        let inner = self.inner.clone();
        std::thread::spawn(move || {
            let is = |c: &Computed| c.worker.as_ref().is_some_and(|w| w.id == id);
            let waiting = |s: &mut State| s.retiring.iter().any(|c| is(c) && c.engine().stopping());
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
        state.spare = None;
        let now = state.now();
        let State { shown, parked, .. } = &mut *state;
        let parked = parked.values_mut().map(|p| &mut p.computed);
        for computed in std::iter::once(shown).chain(parked) {
            computed.engine_mut().cancel_all();
            computed.send(now, &mut no_start);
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
        state.shown.engine_mut().cancel(run);
        self.inner.publish(&mut state);
    }

    /// Says which results a UI has in view, for the lazy nodes.
    pub fn demand(&self, demand: Demand) {
        let mut state = self.lock();
        let version = demand.graph_version;
        let wanted = Wanted {
            version,
            nodes: demand.nodes,
            visible: demand.visible,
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
        let mut changed = false;
        for computed in state.all_computed() {
            let Computed {
                driver, contexts, ..
            } = computed;
            changed |= contexts.leave(driver.engine_mut(), client);
        }
        let mut left = false;
        for computed in state.all_computed() {
            left |= computed.scope_demands.remove(&client).is_some();
        }
        let wanted = state.demands.remove(&client);
        if left || wanted.is_some_and(|w| w.version == state.shown.graph_version) {
            state.apply_demand();
            changed = true;
        }
        if changed {
            self.inner.publish(&mut state);
        }
    }

    /// Confirms a call of the graph shown, asked about as `run`.
    pub fn confirm(&self, run: RunId) {
        self.confirm_in(NATIVE, ROOT_CONTEXT, run);
    }

    /// Confirms a call asked about as `run` in context `context` of `client`.
    pub fn confirm_in(&self, client: u64, context: ContextId, run: RunId) {
        let mut state = self.lock();
        if let Some(context) = state.shown.contexts.engine_id(client, context) {
            state.shown.engine_mut().confirm_in(context, run);
            self.inner.publish(&mut state);
        }
    }

    /// Runs a node which was stopped after all.
    pub fn resume(&self, action: NodeAction) {
        self.resume_in(NATIVE, ROOT_CONTEXT, action);
    }

    /// Runs a node which was stopped after all, in context `context` of
    /// `client`.
    pub fn resume_in(&self, client: u64, context: ContextId, action: NodeAction) {
        let mut state = self.lock();
        let context = state.shown.contexts.engine_id(client, context);
        if let Some(context) = context.filter(|_| action.graph_version == state.shown.graph_version)
        {
            state.shown.engine_mut().resume_in(context, action.node);
            self.inner.publish(&mut state);
        }
    }

    /// Makes context `id` of `client`, or replaces it (see
    /// [`UiAction::SetContext`]).
    pub fn set_context(
        &self,
        client: u64,
        id: ContextId,
        parent: ContextId,
        values: Vec<(ParamKey, Option<String>)>,
    ) -> Result<(), String> {
        let mut state = self.lock();
        if !state.makes_contexts(client) {
            return Err("only a UI listening to the events makes contexts".into());
        }
        let Computed {
            driver, contexts, ..
        } = &mut state.shown;
        let set = contexts.set(driver.engine_mut(), client, id, parent, values);
        // It keeps the displays of the scope it is below.
        state.shown.apply_debug();
        self.inner.publish(&mut state);
        set.map(|_| ())
    }

    /// Drops context `id` of `client`, and those below it.
    pub fn drop_context(&self, client: u64, id: ContextId) {
        let mut state = self.lock();
        let Computed {
            driver, contexts, ..
        } = &mut state.shown;
        contexts.drop(driver.engine_mut(), client, id);
        self.inner.publish(&mut state);
    }

    /// Says which nodes context `id` of `client` has in view, which are
    /// computed there.
    pub fn demand_in(
        &self,
        client: u64,
        id: ContextId,
        nodes: BTreeSet<String>,
        visible: BTreeSet<String>,
    ) {
        let mut state = self.lock();
        if state.shown.contexts.is_scope(id) {
            // Other UIs may have it in view too.
            let own = state.shown.scope_demands.entry(client).or_default();
            own.insert(id, (nodes, visible));
            state.apply_demand();
        } else {
            let Computed {
                driver, contexts, ..
            } = &mut state.shown;
            contexts.demand(driver.engine_mut(), client, id, nodes, visible);
        }
        self.inner.publish(&mut state);
    }

    /// Makes a scope named `name` below the scope `parent` (`None`: at the
    /// top); its id.
    pub fn create_scope(&self, parent: Option<ScopeId>, name: &str) -> Result<ScopeId, String> {
        self.edit_scopes(|scopes, _, _| scopes.create(parent, name))
    }

    /// See [`UiAction::MakeScope`].
    pub fn make_scope(
        &self,
        graph_version: u64,
        parent: ScopeId,
        values: &[(ParamKey, Option<String>)],
        ui: &str,
        request: &str,
    ) -> Result<(), String> {
        let mut state = self.lock();
        if graph_version != state.shown.graph_version {
            return Ok(());
        }
        let result = state.shown.edit_scopes(|scopes, _, engine| {
            scopes.make(engine, parent, values, ui, request).map(|_| ())
        });
        self.inner.publish(&mut state);
        result
    }

    /// See [`UiAction::UseScopes`].
    pub fn use_scopes(
        &self,
        graph_version: u64,
        ui: &str,
        used: &BTreeSet<ScopeId>,
        released: &BTreeSet<ScopeId>,
    ) {
        let mut state = self.lock();
        if graph_version != state.shown.graph_version {
            return;
        }
        let shown = &mut state.shown;
        let main = shown.scopes.main_scope();
        let with_jobs: BTreeSet<ScopeId> = (shown.scopes.scopes().iter())
            .map(|s| s.id)
            .filter(|&id| !shown.jobs.using(id, main).is_empty())
            .collect();
        let _ = shown.edit_scopes(|scopes, contexts, _| {
            scopes.use_scopes(ui, used, released, |id| {
                with_jobs.contains(&id) || contexts.has_below(ScopeTree::context(id))
            });
            Ok(())
        });
        self.inner.publish(&mut state);
    }

    /// Gives scope `id` another name.
    pub fn rename_scope(&self, id: ScopeId, name: &str) -> Result<(), String> {
        self.edit_scopes(|scopes, _, _| scopes.rename(id, name))
    }

    /// Moves scope `id`, with what is below it, below `parent` (`None`: to the
    /// top).
    pub fn move_scope(&self, id: ScopeId, parent: Option<ScopeId>) -> Result<(), String> {
        self.edit_scopes(|scopes, _, _| scopes.move_to(id, parent))
    }

    /// Turns debug display on or off for the node called `node` in scope `id`
    /// and everything below it.
    pub fn set_debug(&self, id: ScopeId, node: &str, on: bool) -> Result<(), String> {
        self.edit_scopes(|scopes, _, _| scopes.set_debug(id, node, on))
    }

    /// Deletes scope `id`. The scopes and the contexts of the UIs below it move
    /// up to its parent (those of a scope at the top have none, and take the
    /// defaults); refused while a job uses it.
    pub fn delete_scope(&self, id: ScopeId) -> Result<(), String> {
        let mut state = self.lock();
        // Jobs with no scope of their own are in the main one.
        let jobs = state.shown.jobs.using(id, state.shown.scopes.main_scope());
        let result = state.shown.edit_scopes(|scopes, contexts, engine| {
            let parent = scopes
                .get(id)
                .ok_or(format!("there is no scope {id}"))?
                .parent;
            // The tree forgets the main scope with it.
            let main = scopes.main_scope().filter(|&main| main != id);
            scopes.delete(id, &jobs)?;
            // What was below one at the top goes below the main scope, if there
            // is another, else it has the defaults.
            let to = parent.or(main).map_or(ROOT_CONTEXT, ScopeTree::context);
            contexts.reparent(engine, ScopeTree::context(id), to);
            Ok(())
        });
        self.inner.publish(&mut state);
        result
    }

    /// Switches the node called `node` of the file shown off or on again, see
    /// [`UiAction::SetDisabled`].
    pub fn set_disabled(&self, node: &str, disabled: bool) -> Result<(), String> {
        let mut state = self.lock();
        state.release();
        let result = state.shown.set_disabled(node, disabled);
        self.inner.publish(&mut state);
        result
    }

    /// Does `edit` to the scopes of the file shown, publishing the outcome.
    fn edit_scopes<R>(
        &self,
        edit: impl FnOnce(&mut ScopeTree, &mut ClientContexts, &mut Engine) -> Result<R, String>,
    ) -> Result<R, String> {
        let mut state = self.lock();
        let result = state.shown.edit_scopes(edit);
        self.inner.publish(&mut state);
        result
    }

    /// The scopes of the file shown, each after its parent, with the values
    /// they set (those of parameters the graph has are the engine's).
    pub fn scope_reports(&self) -> Vec<ScopeReport> {
        let mut state = self.lock();
        let shown = &mut state.shown;
        shown.scopes.pull(shown.driver.engine());
        let main = shown.scopes.main_scope();
        let report = |scope: &plexure_core::Scope| ScopeReport {
            id: scope.id,
            path: shown.scopes.path(scope.id).unwrap_or_default(),
            main: main == Some(scope.id),
            values: scope
                .values
                .iter()
                .map(|((label, _), text)| (label.clone(), Some(text.clone())))
                .collect(),
        };
        shown.scopes.scopes().into_iter().map(report).collect()
    }

    /// What `plexure scope` asks of the file shown: its scopes, after making,
    /// renaming, moving or deleting one if asked to.
    pub fn scope_command(&self, action: &ScopeAction) -> Result<Answer, String> {
        let find = |scopes: &ScopeTree, path: &str| {
            scopes
                .resolve(path)
                .ok_or_else(|| format!("there is no scope `{path}`"))
        };
        match action {
            ScopeAction::List => {}
            ScopeAction::Create { path } => self.edit_scopes(|scopes, _, _| {
                if scopes.resolve(path).is_some() {
                    return Err(format!("there is a scope `{path}` already"));
                }
                scopes.ensure(path).map(|_| ())
            })?,
            ScopeAction::Rename { path, name } => {
                let id = find(&self.lock().shown.scopes, path)?;
                self.rename_scope(id, name)?;
            }
            ScopeAction::Move { path, to } => {
                let (id, parent) = {
                    let state = self.lock();
                    let scopes = &state.shown.scopes;
                    let top = to.split('/').all(|part| part.trim().is_empty());
                    let parent = if top { None } else { Some(find(scopes, to)?) };
                    (find(scopes, path)?, parent)
                };
                self.move_scope(id, parent)?;
            }
            ScopeAction::Delete { path } => {
                let id = find(&self.lock().shown.scopes, path)?;
                self.delete_scope(id)?;
            }
        }
        Ok(Answer::Scopes(self.scope_reports()))
    }

    /// Saves `job` with the file shown, in its database of results, and runs it
    /// whenever the session is idle; the job as saved (with the id it got), or
    /// why it could not be.
    pub fn save_job(&self, job: Job) -> Result<Job, String> {
        self.save_job_for(NATIVE, None, job)
    }

    /// Like [`Self::save_job`] for `client`; with `freeze` the job's axes
    /// are replaced by the values the context of the client has (see
    /// [`plexure_core::job::freeze`]).
    pub fn save_job_for(
        &self,
        client: u64,
        freeze: Option<ContextId>,
        job: Job,
    ) -> Result<Job, String> {
        let mut state = self.lock();
        if job.from_code || state.shown.jobs.is_code(job.id) {
            return Err(IN_THE_CODE.to_owned());
        }
        let location = state.shown.location()?;
        let job = state.frozen(client, freeze, job)?;
        let Computed { driver, jobs, .. } = &mut state.shown;
        job.resolve(driver.engine().graph(), &driver.engine().params())
            .map_err(|problems| problems.join("\n"))?;
        let saved = jobs.save(driver.engine_mut(), job);
        self.inner.publish(&mut state);
        results_db::save_job(&location, &saved)?;
        Ok(saved)
    }

    /// Forgets the automatic job `id` of the file shown, also in its database;
    /// whether there was one.
    pub fn delete_job(&self, id: JobId) -> Result<bool, String> {
        let mut state = self.lock();
        if state.shown.jobs.is_code(id) {
            return Err(IN_THE_CODE.to_owned());
        }
        let Computed { driver, jobs, .. } = &mut state.shown;
        let automatic = jobs
            .statuses()
            .iter()
            .any(|s| s.job.id == id && s.job.automatic);
        let cancelled = jobs.cancel(driver.engine_mut(), id);
        self.inner.publish(&mut state);
        if automatic {
            results_db::delete_job(&state.shown.location()?, id)?;
        }
        Ok(cancelled)
    }

    /// Runs `job` once in the file shown; its id, or why it cannot.
    pub fn start_job(&self, job: Job) -> Result<JobId, Vec<String>> {
        self.start_job_for(NATIVE, None, false, job)
    }

    /// Like [`Self::start_job`] for `client`, with the values of one of its
    /// contexts if `freeze` says so (see [`Self::save_job_for`]). `confined`:
    /// the client may only write files below the root.
    pub fn start_job_for(
        &self,
        client: u64,
        freeze: Option<ContextId>,
        confined: bool,
        job: Job,
    ) -> Result<JobId, Vec<String>> {
        let mut state = self.lock();
        if job.from_code {
            return Err(vec![IN_THE_CODE.to_owned()]);
        }
        // Else nothing with parameters would run.
        state.release();
        let job = state.frozen(client, freeze, job).map_err(|why| vec![why])?;
        if confined {
            state.check_confined(&job).map_err(|why| vec![why])?;
        }
        let Computed { driver, jobs, .. } = &mut state.shown;
        let scope = job.scope;
        let started = jobs.start_as(driver.engine(), job, confined);
        if let Ok(id) = started {
            // It keeps what its scope has now, whatever it has later.
            let Computed {
                driver,
                scopes,
                jobs,
                ..
            } = &mut state.shown;
            scopes.pull(driver.engine());
            if let Some(scope) = scope.or(scopes.main_scope()) {
                jobs.keep_values(id, scopes.effective(scope));
            }
        }
        self.inner.publish(&mut state);
        started
    }

    /// Runs job `id` of the file shown from its first combination: the way to
    /// start one the file declares, and to run any other again. `confined`:
    /// the client may only write files below the root. Why it cannot, if it
    /// cannot.
    pub fn run_job(&self, id: JobId, confined: bool) -> Result<(), Vec<String>> {
        let mut state = self.lock();
        // Else nothing with parameters would run.
        state.release();
        let found = state
            .shown
            .jobs
            .statuses()
            .into_iter()
            .find(|s| s.job.id == id);
        let Some(found) = found else {
            return Err(vec![format!("there is no job {id}")]);
        };
        if confined {
            state.check_confined(&found.job).map_err(|why| vec![why])?;
        }
        // The jobs of the code run in the main scope, which is made if it is gone.
        if found.job.from_code {
            state
                .shown
                .scope_context(None, true)
                .map_err(|why| vec![why])?;
        }
        let Computed { driver, jobs, .. } = &mut state.shown;
        jobs.run(driver.engine_mut(), id, confined)?;
        if !found.job.automatic {
            // It keeps what its scope has now, whatever it has later.
            let Computed {
                driver,
                scopes,
                jobs,
                ..
            } = &mut state.shown;
            scopes.pull(driver.engine());
            if let Some(scope) = found.job.scope.or(scopes.main_scope()) {
                jobs.keep_values(id, scopes.effective(scope));
            }
        }
        self.inner.publish(&mut state);
        Ok(())
    }

    /// Pauses a job of the file shown, or has it go on.
    pub fn pause_job(&self, id: JobId, paused: bool) {
        let mut state = self.lock();
        if state.shown.jobs.pause(id, paused) {
            self.inner.publish(&mut state);
        }
    }

    /// Ends a job of the file shown; whether there was one. An automatic one
    /// is forgotten (see [`Self::delete_job`]).
    pub fn cancel_job(&self, id: JobId) -> bool {
        // One of the code is only stopped: the file has it.
        let mut state = self.lock();
        if state.shown.jobs.is_code(id) {
            let Computed { driver, jobs, .. } = &mut state.shown;
            jobs.cancel(driver.engine_mut(), id);
            self.inner.publish(&mut state);
            return true;
        }
        drop(state);
        match self.delete_job(id) {
            Ok(found) => found,
            Err(why) => {
                eprintln!("error: job {id}: {why}");
                true
            }
        }
    }

    /// Writes the files of job `id` of the file shown which exist with other
    /// bytes: those of `paths` (relative to its base directory), all if
    /// `None`; how many were found.
    pub fn confirm_exports(&self, id: JobId, paths: Option<&[String]>) -> usize {
        let mut state = self.lock();
        let root = state.source.root().to_owned();
        let confirmed = state.shown.jobs.take_held(id, paths);
        let count = confirmed.len();
        for each in confirmed {
            let confine = each.confined.then_some(root.as_path());
            let result = export::write(&each.file.target, &each.file.bytes, confine, true);
            state.shown.jobs.confirmed(&each, result);
        }
        self.inner.publish(&mut state);
        count
    }

    /// Drops those files instead; how many were found.
    pub fn discard_exports(&self, id: JobId, paths: Option<&[String]>) -> usize {
        let mut state = self.lock();
        let count = state.shown.jobs.discard_held(id, paths);
        self.inner.publish(&mut state);
        count
    }

    /// How the jobs of the file shown stand.
    pub fn jobs(&self) -> Vec<JobStatus> {
        self.lock().shown.job_statuses()
    }

    /// What `plexure job` asks of the file shown: its jobs, after starting
    /// or ending one if asked to.
    pub fn job_command(&self, action: &JobAction) -> Result<Answer, String> {
        match action {
            JobAction::List => {}
            JobAction::Cancel { id } => {
                if !self.cancel_job(*id) {
                    return Err(format!("there is no job {id}"));
                }
            }
            JobAction::Run { id } => {
                self.run_job(*id, false)
                    .map_err(|problems| problems.join("\n"))?;
            }
            JobAction::Pause { id } | JobAction::Resume { id } => {
                if !self
                    .lock()
                    .shown
                    .jobs
                    .statuses()
                    .iter()
                    .any(|s| s.job.id == *id)
                {
                    return Err(format!("there is no job {id}"));
                }
                self.pause_job(*id, matches!(action, JobAction::Pause { .. }));
            }
            JobAction::ConfirmFiles { id, paths } | JobAction::DiscardFiles { id, paths } => {
                let paths = (!paths.is_empty()).then_some(paths.as_slice());
                let confirm = matches!(action, JobAction::ConfirmFiles { .. });
                let found = if confirm {
                    self.confirm_exports(*id, paths)
                } else {
                    self.discard_exports(*id, paths)
                };
                if found == 0 {
                    return Err(format!("job {id} has no such file waiting"));
                }
            }
            JobAction::Start {
                targets,
                axes,
                confirmed,
                parallel,
                yes,
                save,
                scope,
            } => {
                let mut job = {
                    let state = self.lock();
                    let engine = state.shown.engine();
                    let graph = engine.graph();
                    for name in targets.iter().chain(confirmed) {
                        command::resolve_node(graph, name)?;
                    }
                    let axes = axes
                        .iter()
                        .map(|(name, values)| {
                            let key = command::resolve_parameter(graph, name)?;
                            Ok(Axis {
                                label: graph.parameter_label(key),
                                ty: graph.parameter_type(key).to_owned(),
                                values: values.clone(),
                            })
                        })
                        .collect::<Result<Vec<_>, String>>()?;
                    let job = Job {
                        targets: targets.clone(),
                        confirmed: confirmed.clone(),
                        axes,
                        parallel: (*parallel).max(1),
                        ..Job::default()
                    };
                    let count = job
                        .resolve(graph, &engine.params())
                        .map_err(|problems| problems.join("\n"))?
                        .count();
                    if count > CONFIRM_ABOVE && !yes {
                        return Err(format!(
                            "the job has {count} combinations: add --yes to run them all"
                        ));
                    }
                    job
                };
                // Made last: a job which cannot run leaves no scope behind.
                if let Some(path) = scope {
                    let id = self.edit_scopes(|scopes, _, _| scopes.ensure(path))?;
                    job.scope = Some(id);
                }
                if *save {
                    self.save_job(job)?;
                } else {
                    self.start_job(job)
                        .map_err(|problems| problems.join("\n"))?;
                }
            }
        }
        Ok(Answer::Jobs(self.jobs()))
    }

    /// Makes a context for the command line below the scope `scope` (a path
    /// which has to be there; else the main scope), setting the parameters named in
    /// `changes` and showing `node`; its id. Nothing is set unless every name
    /// and value is right.
    pub fn open_context(
        &self,
        scope: Option<&str>,
        changes: &[Assignment],
        node: &str,
    ) -> Result<ContextId, String> {
        let mut state = self.lock();
        // Else nothing with parameters would run.
        state.release();
        let parent = state.shown.scope_context(scope, false)?;
        let engine = state.shown.engine();
        let graph = engine.graph_in(parent).unwrap_or(engine.graph());
        let values = changes
            .iter()
            .map(|change| {
                let key = command::resolve_parameter(graph, &change.name)?;
                engine
                    .check_entry_in(parent, key, Some(&change.value))
                    .map_err(|why| format!("{}: {why}", change.name))?;
                Ok((key, Some(change.value.clone())))
            })
            .collect::<Result<Vec<_>, String>>()?;
        state.command_context += 1;
        let id = state.command_context;
        let Computed {
            driver, contexts, ..
        } = &mut state.shown;
        let engine = driver.engine_mut();
        let opened = contexts.set(engine, COMMAND_LINE, id, parent, values);
        if opened.is_ok() {
            let demand = [node.to_owned()].into();
            contexts.demand(engine, COMMAND_LINE, id, demand, BTreeSet::new());
        }
        self.inner.publish(&mut state);
        opened.map(|_| id)
    }

    /// What context `id` of the command line has, as a snapshot whose graph,
    /// parameters, nodes and selections are those of the context; `None` if
    /// the file shown has no such context (any more).
    pub fn context_snapshot(&self, id: ContextId) -> Option<Snapshot> {
        let state = self.lock();
        let context = state.shown.contexts.engine_id(COMMAND_LINE, id)?;
        let engine = state.shown.engine();
        Some(Snapshot {
            graph: engine.graph_in(context)?.clone(),
            params: engine.params_in(context)?,
            nodes: engine.node_states_in(context)?,
            cached: engine.cached_in(context),
            selected: engine.selected_in(context).to_vec(),
            ..snapshot_of(&state, None)
        })
    }

    /// What the scope whose context is `context` has, as a snapshot whose graph,
    /// parameters, nodes and selections are those of the scope; `None` for the
    /// main scope, whose are those of any snapshot, and for none.
    pub fn scope_snapshot(&self, context: ContextId) -> Option<Snapshot> {
        let state = self.lock();
        if context == state.shown.contexts.main() {
            return None;
        }
        let engine = state.shown.engine();
        Some(Snapshot {
            graph: engine.graph_in(context)?.clone(),
            params: engine.params_in(context)?,
            nodes: engine.node_states_in(context)?,
            cached: engine.cached_in(context),
            selected: engine.selected_in(context).to_vec(),
            ..snapshot_of(&state, None)
        })
    }

    /// Like [`Self::wait_for`], with snapshots of context `id` of the command
    /// line (see [`Self::context_snapshot`]); `None` once that is gone.
    pub fn wait_for_context(
        &self,
        id: ContextId,
        timeout: Duration,
        ready: impl Fn(&Snapshot) -> bool,
    ) -> Option<Snapshot> {
        self.wait_with(timeout, || self.context_snapshot(id), ready)
    }

    /// Drops context `id` of the command line, whichever file it is of.
    pub fn close_context(&self, id: ContextId) {
        let mut state = self.lock();
        for computed in state.all_computed() {
            let Computed {
                driver, contexts, ..
            } = computed;
            contexts.drop(driver.engine_mut(), COMMAND_LINE, id);
        }
        self.inner.publish(&mut state);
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

    /// What there is to pick paths from in a directory, where the node functions
    /// run: anywhere, or with `confined` only below the root.
    pub fn browse(&self, query: PathQuery, confined: bool) -> PathListing {
        let root = self.lock().source.root().to_owned();
        let home = std::env::var_os("HOME").map(PathBuf::from);
        // The workers run in the directory Plexure does.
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

    /// Reloads if the script changed since the last load. A load which is in
    /// progress for what the files no longer say is ended, unless it replaced
    /// one itself.
    pub fn reload_if_changed(&self) {
        let mut state = self.lock();
        if state.source.fingerprint(&state.watched()) == state.loaded {
            return;
        }
        let replaces = state.loading.is_some();
        if replaces {
            if state.replaced_load {
                return;
            }
            // Kills it.
            state.loading = None;
        }
        self.start_loading(&mut state);
        state.replaced_load = replaces;
    }

    /// Notes in [`Snapshot::changed`] whether the script changed since the last
    /// load, without loading it.
    pub fn check_changes(&self) {
        let mut state = self.lock();
        let changed = state.source.fingerprint(&state.watched()) != state.loaded;
        if changed != state.changed {
            state.changed = changed;
            self.inner.publish(&mut state);
        }
    }

    /// Gives parameters values by name, all at once, or none of them if one name
    /// or value is wrong.
    pub fn assign(&self, changes: &[Assignment], scope: Option<&str>) -> Result<ContextId, String> {
        let mut state = self.lock();
        // First, as it may bring back what limits the values.
        state.release();
        let before: BTreeSet<ScopeId> = state.shown.scopes.scopes().iter().map(|s| s.id).collect();
        let context = state.shown.scope_context(scope, true)?;
        let engine = state.shown.engine();
        let graph = engine.graph_in(context).unwrap_or(engine.graph());
        let changes = changes
            .iter()
            .map(|change| {
                let key = command::resolve_parameter(graph, &change.name)?;
                engine
                    .check_entry_in(context, key, Some(&change.value))
                    .map_err(|why| format!("{}: {why}", change.name))?;
                Ok((key, Some(change.value.clone())))
            })
            .collect::<Result<Vec<_>, String>>();
        let result = match changes {
            Ok(changes) => {
                let engine = state.shown.engine_mut();
                engine.set_parameters_in(context, changes);
                Ok(context)
            }
            Err(why) => {
                // Nothing is made if a name or value is wrong.
                state.shown.forget_scopes_made_since(&before);
                Err(why)
            }
        };
        self.inner.publish(&mut state);
        result
    }

    /// Does something with a node of the graph shown, as a UI does, saying why
    /// it cannot be.
    pub fn act(&self, action: NodeCommand, name: &str) -> Result<(), String> {
        let mut state = self.lock();
        let engine = state.shown.engine();
        let node = command::resolve_node(engine.graph(), name)?;
        let states = engine.node_states();
        match action {
            NodeCommand::Confirm => {
                // Its own call, else one an input overriding parameters asks
                // for, which no node shows as its own.
                let main = state.shown.contexts.main();
                let asked = || {
                    let calls = engine.confirmations().into_iter();
                    let here = |c: &Confirmation| c.node == node && c.context == main;
                    calls.into_iter().find(here).map(|c| c.run)
                };
                let run = match states.get(node.0) {
                    Some(NodeState::Blocked { run, .. }) => Some(*run),
                    _ => asked(),
                };
                let Some(run) = run else {
                    return Err(format!("`{name}` does not wait to be confirmed"));
                };
                state.shown.engine_mut().confirm(run);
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
                state.shown.engine_mut().cancel(run);
            }
            NodeCommand::Recompute => {
                state.release();
                state.shown.engine_mut().recompute(node);
            }
            NodeCommand::Clear => {
                state.shown.engine_mut().clear_results(node);
            }
            NodeCommand::Disable | NodeCommand::Enable => {
                let disable = action == NodeCommand::Disable;
                state.release();
                state.shown.set_disabled(name, disable)?;
            }
            NodeCommand::Resume => {
                let cancelled = NodeState::Cancelled { node };
                if states.get(node.0) != Some(&cancelled) {
                    return Err(format!("`{name}` was not cancelled"));
                }
                state.shown.engine_mut().resume(node);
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
        let snapshot = self.wait_with(timeout, || Some(self.snapshot()), ready);
        snapshot.expect("there is always a snapshot")
    }

    /// The first snapshot `take` makes that `ready` accepts, or the one after
    /// `timeout`; `None` as soon as it makes none.
    fn wait_with(
        &self,
        timeout: Duration,
        take: impl Fn() -> Option<Snapshot>,
        ready: impl Fn(&Snapshot) -> bool,
    ) -> Option<Snapshot> {
        let deadline = Instant::now() + timeout;
        loop {
            let snapshot = take()?;
            let left = deadline.saturating_duration_since(Instant::now());
            if ready(&snapshot) || left.is_zero() {
                return Some(snapshot);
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
        state.shown.workers.clear();
        state.parked.clear();
        state.retiring.clear();
    }

    /// Gives a parameter a value, see [`Engine::set_parameter_in`].
    pub fn set_parameter(&self, key: ParamKey, text: Option<String>) {
        self.set_parameter_in(NATIVE, ROOT_CONTEXT, key, text);
    }

    /// Gives a parameter a value in context `context` of `client`.
    pub fn set_parameter_in(
        &self,
        client: u64,
        context: ContextId,
        key: ParamKey,
        text: Option<String>,
    ) {
        let mut state = self.lock();
        state.release();
        if let Some(context) = state.shown.contexts.engine_id(client, context) {
            state
                .shown
                .engine_mut()
                .set_parameter_in(context, key, text);
        }
        self.inner.publish(&mut state);
    }

    /// Has context `context` of `client` take the value of a parameter from its
    /// parent again. Nothing in a top-level scope, which has no parent.
    pub fn unset_parameter(&self, client: u64, context: ContextId, key: ParamKey) {
        let mut state = self.lock();
        let scopes = &state.shown.scopes;
        let top = |context| {
            let scope = scopes.scope_of(context).and_then(|id| scopes.get(id));
            scope.is_some_and(|s| s.parent.is_none())
        };
        if let Some(context) = state.shown.contexts.engine_id(client, context)
            && !top(context)
        {
            state.shown.engine_mut().unset_parameter(context, key);
            self.inner.publish(&mut state);
        }
    }

    /// The notes of the file shown, kept in its database of results, after the
    /// change `query` has if it has one.
    pub fn journal(&self, query: JournalQuery) -> JournalReply {
        let location = self.lock().shown.location();
        let changed = query.change.map(|change| {
            let location = location.as_ref().map_err(String::clone)?;
            let now = jiff::Timestamp::now().as_millisecond();
            results_db::change_notes(location, change, now)
        });
        let notes = location.and_then(|l| results_db::load_notes(&l));
        JournalReply { notes, changed }
    }

    /// Removes a value from the recent ones of a parameter.
    pub fn forget_recent(&self, key: ParamKey, value: &str) {
        let mut state = self.lock();
        state.shown.engine_mut().forget_recent(key, value);
        self.inner.publish(&mut state);
    }

    /// Selects a row of a data frame, setting what `@select` maps its columns to.
    /// The worker is asked for the row, so that this happens a little later.
    pub fn select(&self, action: SelectRow) {
        self.select_in(NATIVE, ROOT_CONTEXT, action);
    }

    /// Selects a row of a data frame in context `context` of `client`.
    pub fn select_in(&self, client: u64, context: ContextId, action: SelectRow) {
        let (columns, context) = {
            let mut state = self.lock();
            if action.graph_version != state.shown.graph_version {
                return;
            }
            let Some(context) = state.shown.contexts.engine_id(client, context) else {
                return;
            };
            state.release();
            // Stored results are in the database, which the engine reads.
            if action.row.table.stored {
                state
                    .shown
                    .engine_mut()
                    .select_stored_in(context, &action.row);
                self.inner.publish(&mut state);
                return;
            }
            let node = action.row.table.node;
            let targets = plexure_core::select::targets(state.shown.engine().graph(), node);
            self.inner.publish(&mut state);
            let columns = targets.into_iter().map(|(column, _)| column);
            (columns.collect::<Vec<_>>(), context)
        };
        if !columns.is_empty() {
            let mut state = self.lock();
            let shown = &mut state.shown;
            let worker = shown.sender(&shown.driver.lane_of_run(action.row.run));
            shown
                .driver
                .ask_row_in(action.row, context, columns, |request| {
                    worker.is_some_and(|requests| requests.send(request).is_ok())
                });
        }
    }

    /// Unsets what selecting in a data frame set.
    pub fn unselect(&self, action: Unselect) {
        self.unselect_in(NATIVE, ROOT_CONTEXT, action);
    }

    /// Likewise in the context `client` calls `context`.
    pub fn unselect_in(&self, client: u64, context: ContextId, action: Unselect) {
        let mut state = self.lock();
        let context = state.shown.contexts.engine_id(client, context);
        if let Some(context) = context.filter(|_| action.graph_version == state.shown.graph_version)
        {
            state.release();
            state.shown.engine_mut().unselect_in(context, &action.table);
            self.inner.publish(&mut state);
        }
    }

    /// See [`Engine::annotate`].
    pub fn annotate(&self, action: AnnotateRequest) {
        self.annotate_in(NATIVE, ROOT_CONTEXT, action);
    }

    /// See [`Engine::annotate_in`]: the records of the key values `context` of
    /// `client` has.
    pub fn annotate_in(&self, client: u64, context: ContextId, action: AnnotateRequest) {
        let mut state = self.lock();
        let context = state.shown.contexts.engine_id(client, context);
        if let Some(context) = context.filter(|_| action.graph_version == state.shown.graph_version)
        {
            state.release();
            state.shown.engine_mut().annotate_in(context, &action.edit);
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
            MetadataAction::List => Answer::Metadata(state.shown.engine_mut().metadata_status()),
            MetadataAction::Migrate { model } => {
                Answer::Done(state.shown.engine_mut().migrate_metadata(model)?)
            }
            MetadataAction::Archive { model } => {
                Answer::Done(state.shown.engine_mut().archive_metadata(model)?)
            }
        };
        self.inner.publish(&mut state);
        Ok(answer)
    }

    /// What the database of results of the file shown has, after the change
    /// `query` asks for, see [`UiQuery::Database`]. With `confined` nothing is
    /// changed: the database holds the tables of other scripts too, so only who
    /// may change the root may change it.
    pub fn database(&self, query: DatabaseQuery, confined: bool) -> DatabaseReply {
        let outcome = query.change.as_ref().map(|change| {
            if confined {
                return Err("the database can only be changed where the root may be".into());
            }
            self.change_table(change)
        });
        let inventory = self.inventory().map(|inventory| Inventory {
            may_change: !confined,
            ..inventory
        });
        DatabaseReply {
            query,
            inventory,
            outcome,
        }
    }

    fn inventory(&self) -> Result<Inventory, String> {
        let (location, shown, _) = self.database_use(&self.lock())?;
        results_db::inventory(&location.path, location.data.as_deref().ok(), Some(&shown))
    }

    /// Where the database of the file shown is, which tables its graph uses, and
    /// which those of the other files kept which share it use.
    fn database_use(
        &self,
        state: &State,
    ) -> Result<(results_db::Location, Shown, Vec<Shown>), String> {
        let locate = |computed: &Computed| {
            let path = computed.path().ok_or("no file is shown")?;
            let source = computed.source.as_ref().ok_or("no file is shown")?;
            results_db::locate(&path, source.database(), source.data_storage())
        };
        let location = locate(&state.shown)?;
        let shown = Shown::of(state.shown.engine().graph(), &location.script);
        let others = state.parked.values().map(|p| &p.computed);
        let others = others
            .filter_map(|computed| {
                let other = locate(computed).ok()?;
                let graph = computed.engine().graph();
                (other.path == location.path).then(|| Shown::of(graph, &other.script))
            })
            .collect();
        Ok((location, shown, others))
    }

    /// Does `change` to a table of the database of the file shown; says what it
    /// did. The tables of metadata of the graph shown are changed by its engine,
    /// which then looks at them again.
    fn change_table(&self, change: &TableChange) -> Result<String, String> {
        let name = &change.table;
        let (location, shown, others) = {
            let mut state = self.lock();
            let (location, shown, others) = self.database_use(&state)?;
            if let Some(model) = shown.metadata.get(name) {
                state.release();
                let engine = state.shown.engine_mut();
                let said = match change.action {
                    TableAction::Archive => engine.archive_metadata(model),
                    TableAction::Migrate => engine.migrate_metadata(model),
                    TableAction::Drop | TableAction::Prune => Err(
                        "what users entered is not deleted: archive the table of metadata, then \
                         its archived copy can be deleted"
                            .into(),
                    ),
                };
                self.inner.publish(&mut state);
                return said;
            }
            (location, shown, others)
        };
        let mut results =
            results_db::SqliteResults::open(&location.path)?.with_data(location.data.ok());
        match change.action {
            TableAction::Prune => {
                let said = results.prune_table(name, &shown, &others)?;
                // There are fewer rows to be shown.
                let mut state = self.lock();
                state.shown.engine_mut().refresh_stored();
                self.inner.publish(&mut state);
                Ok(said)
            }
            TableAction::Drop => results.drop_table(name, Some(&shown), &others),
            TableAction::Archive => results.archive_unused(name, Some(&shown), &others),
            TableAction::Migrate => {
                Err("only the tables of metadata of the file shown can be migrated".into())
            }
        }
    }

    /// See [`Engine::reset_parameters`].
    pub fn reset_parameters(&self) {
        let mut state = self.lock();
        state.release();
        state.shown.engine_mut().reset_parameters();
        self.inner.publish(&mut state);
    }

    /// Chooses the dark or light theme, which figures are drawn for.
    pub fn set_theme(&self, dark: bool) {
        let mut state = self.lock();
        if state.dark != Some(dark) {
            state.dark = Some(dark);
            state.shown.engine_mut().set_dark(dark);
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
                .engine_mut()
                .set_without_browsers(mode == PyodideMode::Off);
            self.inner.publish(&mut state);
        }
    }

    /// Chooses how many runs of node functions are underway at once at the
    /// most (at least one), unless the command line fixed it. Runs underway
    /// are not stopped.
    pub fn set_max_runs(&self, n: usize) {
        let mut state = self.lock();
        let n = n.max(1);
        if state.max_runs_fixed || state.max_runs == Some(n) {
            return;
        }
        state.max_runs = Some(n);
        // For every file kept, as the pyodide mode is.
        for computed in state.all_computed() {
            computed.engine_mut().set_max_runs(n);
        }
        self.inner.publish(&mut state);
    }

    /// Computes a node of the graph shown, and what depends on it, again.
    pub fn recompute(&self, action: NodeAction) {
        self.recompute_in(NATIVE, ROOT_CONTEXT, action);
    }

    /// Computes a node again as context `context` of `client` has it (and so in
    /// every context sharing its instance), with what depends on it.
    pub fn recompute_in(&self, client: u64, context: ContextId, action: NodeAction) {
        let mut state = self.lock();
        let context = state.shown.contexts.engine_id(client, context);
        // Not another node which a reload put there meanwhile.
        if let Some(context) = context.filter(|_| action.graph_version == state.shown.graph_version)
        {
            state.release();
            state.shown.engine_mut().recompute_in(context, action.node);
            self.inner.publish(&mut state);
        }
    }

    /// Removes everything stored of a node and what depends on it.
    pub fn clear_results(&self, action: NodeAction) {
        let mut state = self.lock();
        if action.graph_version == state.shown.graph_version {
            state.shown.engine_mut().clear_results(action.node);
            self.inner.publish(&mut state);
        }
    }

    /// Fetches rows of a data frame; `reply` gets them later, from another thread.
    /// It must not call back into the session.
    pub fn page(&self, query: PageQuery, reply: impl FnOnce(Page) + Send + 'static) {
        // Stored results are read here, without the worker.
        if query.stored.is_some() {
            let page = self.lock().shown.engine_mut().stored_page(query);
            reply(page);
            return;
        }
        self.ask(
            Asked::Page(query),
            Box::new(move |answer| {
                if let driver::Answer::Page(page) = answer {
                    reply(page);
                }
            }),
        );
    }

    /// Fetches an image of a result, like [`Self::page`] does rows.
    pub fn image(&self, query: ImageQuery, reply: impl FnOnce(ImageData) + Send + 'static) {
        self.ask(
            Asked::Image(query),
            Box::new(move |answer| {
                if let driver::Answer::Image(image) = answer {
                    reply(image);
                }
            }),
        );
    }

    /// Deals with what was done with an interactive plot, answering with what it
    /// then looks like, like [`Self::page`] does with rows.
    pub fn interact(&self, query: InteractQuery, reply: impl FnOnce(FrameData) + Send + 'static) {
        self.ask(
            Asked::Interact(query),
            Box::new(move |answer| {
                if let driver::Answer::Frame(frame) = answer {
                    reply(frame);
                }
            }),
        );
    }

    /// Fetches part of a structured result, like [`Self::page`] does rows.
    pub fn value(&self, query: ValueQuery, reply: impl FnOnce(ValueData) + Send + 'static) {
        self.ask(
            Asked::Value(query),
            Box::new(move |answer| {
                if let driver::Answer::Value(value) = answer {
                    reply(value);
                }
            }),
        );
    }

    /// Asks a plugin of the worker of the file shown, like [`Self::page`] does
    /// for rows.
    pub fn plugin(&self, query: PluginQuery, reply: impl FnOnce(PluginData) + Send + 'static) {
        self.ask(
            Asked::Plugin(query),
            Box::new(move |answer| {
                if let driver::Answer::Plugin(data) = answer {
                    reply(data);
                }
            }),
        );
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
        let State {
            shown,
            parked,
            source,
            ..
        } = &mut *state;
        let parked = parked.values_mut().map(|p| &mut p.computed);
        let mut computeds: Vec<(bool, &mut Computed)> = vec![(true, shown)];
        computeds.extend(parked.map(|c| (false, c)));
        // Those with a worker, a file and so a name.
        computeds.retain(|(_, c)| c.worker.is_some() && c.path().is_some());
        let gathered = Arc::new(Mutex::new(Gathered {
            files: Vec::new(),
            waiting: computeds.iter().map(|(_, c)| 1 + c.workers.len()).sum(),
            reply: Some(Box::new(reply)),
            query: query.clone(),
        }));
        if computeds.is_empty() {
            gathered.lock().unwrap_or_else(|e| e.into_inner()).finish();
        }
        for (is_shown, computed) in computeds {
            let Some(path) = computed.path() else {
                continue;
            };
            let file = source.name_of(&path);
            let nodes: Vec<String> = computed
                .engine()
                .graph()
                .nodes()
                .iter()
                .map(|n| n.name.clone())
                .collect();
            // Each of its workers has pipelines and the like of its own.
            let named = computed.workers.keys().cloned().map(Some);
            let lanes: Vec<Lane> = std::iter::once(None).chain(named).collect();
            for lane in lanes {
                let payload = match &query.target {
                    // Of the worker which has the run it is about.
                    Some((named, payload))
                        if *named == file
                            && lane
                                == (payload.get("run").and_then(serde_json::Value::as_u64))
                                    .and_then(|run| computed.driver.lane_of_run(run)) =>
                    {
                        payload.clone()
                    }
                    _ => query.payload.clone(),
                };
                let gathered = gathered.clone();
                let (file, nodes) = (file.clone(), nodes.clone());
                let answer = move |content: Result<serde_json::Value, String>| {
                    let mut gathered = gathered.lock().unwrap_or_else(|e| e.into_inner());
                    gathered.files.push(FileReply {
                        file,
                        shown: is_shown,
                        nodes,
                        content,
                    });
                    gathered.waiting -= 1;
                    if gathered.waiting == 0 {
                        gathered.finish();
                    }
                };
                let token: Token = Box::new(move |answer_of| {
                    if let driver::Answer::PluginFile(content) = answer_of {
                        answer(content);
                    }
                });
                let asked = Asked::PluginFile(PluginQuery {
                    plugin: query.plugin.clone(),
                    op: query.op.clone(),
                    payload,
                });
                let requests = computed.sender(&lane);
                let failed = computed.driver.ask_of(lane, asked, token, |request| {
                    requests.is_some_and(|requests| requests.send(request).is_ok())
                });
                if let Some((answer, token)) = failed {
                    token(answer);
                }
            }
        }
    }

    /// The encoded result of a run, for a browser to compute with.
    pub fn export(&self, run: RunId, reply: impl FnOnce(DataReply) + Send + 'static) {
        // Only what is current: anything else is about to be replaced.
        let current = self
            .lock()
            .shown
            .engine()
            .node_states()
            .iter()
            .any(|state| matches!(state, NodeState::Done { run: done, .. } if *done == run));
        if current {
            self.ask(
                Asked::Export(run),
                Box::new(move |answer| {
                    if let driver::Answer::Export(data) = answer {
                        reply(data);
                    }
                }),
            );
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
    /// or from what the wheel of the worker's Plexure has and what was fetched for it.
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
        self.apply_confined(request, false);
    }

    /// Like [`Self::apply`]; `confined` says that the client may not change the
    /// root, so that it also may only write files below it.
    pub fn apply_confined(&self, request: ActionRequest, confined: bool) {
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
            UiAction::SetParameter { key, text, context } => {
                self.set_parameter_in(client, context, key, text);
            }
            UiAction::UnsetParameter { key, context } => self.unset_parameter(client, context, key),
            UiAction::ForgetRecent { key, value } => self.forget_recent(key, &value),
            UiAction::ResetParameters => self.reset_parameters(),
            UiAction::SelectRow { row, context } => {
                self.select_in(client, context, SelectRow { graph_version, row });
            }
            UiAction::Unselect { table, context } => self.unselect_in(
                client,
                context,
                Unselect {
                    graph_version,
                    table,
                },
            ),
            UiAction::Annotate { edit, context } => self.annotate_in(
                client,
                context,
                AnnotateRequest {
                    graph_version,
                    edit,
                },
            ),
            UiAction::Recompute { node, context } => self.recompute_in(
                client,
                context,
                NodeAction {
                    graph_version,
                    node,
                },
            ),
            UiAction::ClearResults { node } => self.clear_results(NodeAction {
                graph_version,
                node,
            }),
            UiAction::Resume { node, context } => self.resume_in(
                client,
                context,
                NodeAction {
                    graph_version,
                    node,
                },
            ),
            UiAction::Cancel { run } => self.cancel(run),
            UiAction::Confirm { run, context } => self.confirm_in(client, context, run),
            UiAction::Demand {
                graph_version,
                nodes,
                visible,
                context: ROOT_CONTEXT,
            } => self.demand(Demand {
                client,
                graph_version,
                nodes,
                visible,
            }),
            UiAction::Demand {
                nodes,
                visible,
                context,
                ..
            } => self.demand_in(client, context, nodes, visible),
            UiAction::SetContext { id, parent, values } => {
                // One which cannot be made is not in the snapshots.
                if let Err(error) = self.set_context(client, id, parent, values) {
                    eprintln!("error: context {id}: {error}");
                }
            }
            UiAction::DropContext { id } => self.drop_context(client, id),
            UiAction::CreateScope { parent, name } => {
                if let Err(why) = self.create_scope(parent, &name) {
                    eprintln!("error: scope `{name}`: {why}");
                }
            }
            UiAction::MakeScope {
                parent,
                values,
                ui,
                request,
            } => {
                if let Err(why) = self.make_scope(graph_version, parent, &values, &ui, &request) {
                    eprintln!("error: scope: {why}");
                }
            }
            UiAction::UseScopes { ui, used, released } => {
                self.use_scopes(graph_version, &ui, &used, &released);
            }
            UiAction::RenameScope { id, name } => {
                if let Err(why) = self.rename_scope(id, &name) {
                    eprintln!("error: scope {id}: {why}");
                }
            }
            UiAction::MoveScope { id, parent } => {
                if let Err(why) = self.move_scope(id, parent) {
                    eprintln!("error: scope {id}: {why}");
                }
            }
            UiAction::DeleteScope { id } => {
                if let Err(why) = self.delete_scope(id) {
                    eprintln!("error: scope {id}: {why}");
                }
            }
            UiAction::SetDebug { scope, node, on } => {
                if let Err(why) = self.set_debug(scope, &node, on) {
                    eprintln!("error: scope {scope}: {why}");
                }
            }
            UiAction::SetDisabled { node, disabled } => {
                if let Err(why) = self.set_disabled(&node, disabled) {
                    eprintln!("error: {why}");
                }
            }
            UiAction::SaveJob { job, freeze } => {
                if let Err(why) = self.save_job_for(client, freeze, job) {
                    eprintln!("error: job: {why}");
                }
            }
            UiAction::DeleteJob { id } => {
                if let Err(why) = self.delete_job(id) {
                    eprintln!("error: job {id}: {why}");
                }
            }
            UiAction::StartJob { job, freeze } => {
                // One which cannot run is not in the snapshots.
                if let Err(problems) = self.start_job_for(client, freeze, confined, job) {
                    eprintln!("error: job: {}", problems.join("; "));
                }
            }
            UiAction::RunJob { id } => {
                if let Err(problems) = self.run_job(id, confined) {
                    eprintln!("error: job {id}: {}", problems.join("; "));
                }
            }
            UiAction::PauseJob { id } => self.pause_job(id, true),
            UiAction::ResumeJob { id } => self.pause_job(id, false),
            UiAction::CancelJob { id } => {
                self.cancel_job(id);
            }
            UiAction::ConfirmExports { job, paths } => {
                self.confirm_exports(job, paths.as_deref());
            }
            UiAction::DiscardExports { job, paths } => {
                self.discard_exports(job, paths.as_deref());
            }
            UiAction::SetTheme { dark } => self.set_theme(dark),
            UiAction::SetPyodide { mode } => self.set_pyodide(mode),
            UiAction::SetMaxRuns { n } => self.set_max_runs(n),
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
        self.query_for(NATIVE, query, confined, reply);
    }

    /// Like [`Self::query`], for `client` (see [`Self::snapshot_for`]): a plot is
    /// shown in a context it made.
    pub fn query_for(
        &self,
        client: u64,
        query: UiQuery,
        confined: bool,
        reply: impl FnOnce(UiReply) + Send + 'static,
    ) {
        match query {
            UiQuery::Page(q) => self.page(q, move |r| reply(UiReply::Page(r))),
            UiQuery::Image(q) => self.image(q, move |r| reply(UiReply::Image(r))),
            UiQuery::Frame(mut q) => {
                // What its callbacks set is set in the context of the engine.
                let context = self.lock().shown.contexts.engine_id(client, q.context);
                q.context = context.unwrap_or(plexure_core::interact::NO_CONTEXT);
                self.interact(q, move |r| reply(UiReply::Frame(r)));
            }
            UiQuery::Value(q) => self.value(q, move |r| reply(UiReply::Value(r))),
            UiQuery::Plugin(q) => self.plugin(q, move |r| reply(UiReply::Plugin(r))),
            UiQuery::PluginAll(q) => self.plugin_all(q, move |r| reply(UiReply::PluginAll(r))),
            UiQuery::Stats => reply(UiReply::Stats(self.stats())),
            UiQuery::Dir(q) => reply(UiReply::Dir(self.list_dir(q))),
            UiQuery::Search(q) => reply(UiReply::Search(self.search(q))),
            UiQuery::Doc(q) => reply(UiReply::Doc(self.file_doc(q))),
            UiQuery::Paths(q) => reply(UiReply::Paths(self.browse(q, confined))),
            UiQuery::Database(q) => reply(UiReply::Database(self.database(q, confined))),
            UiQuery::Journal(q) => reply(UiReply::Journal(self.journal(q))),
            UiQuery::Diagnose => reply(UiReply::Diagnose(self.diagnose())),
        }
    }

    /// Asks the worker of the file shown; the answer, or why there is none, is
    /// given to `token` later (a failure at once).
    fn ask(&self, asked: Asked, token: Token) {
        let mut state = self.lock();
        let shown = &mut state.shown;
        let worker = shown.sender(&shown.driver.lane_of(&asked));
        let failed = shown.driver.ask(asked, token, |request| {
            worker.is_some_and(|requests| requests.send(request).is_ok())
        });
        if let Some((answer, token)) = failed {
            token(answer);
        }
    }

    /// The memory Plexure and its Python workers use now.
    pub fn stats(&self) -> Stats {
        // The workers of each file, one importing to replace another among them.
        let (files, loading) = {
            let state = self.lock();
            let loading = state.loading.as_ref().map(|w| w.child.id());
            let replacing = state.source.file();
            let files: Vec<FilePids> = state
                .sessions()
                .into_iter()
                .map(|(name, computed)| {
                    let worker = computed.worker.as_ref().map(|w| w.child.id());
                    let same = computed.path() == replacing;
                    let pids = worker.into_iter().chain(loading.filter(|_| same));
                    let named = computed.workers.iter();
                    let named: Vec<(String, u32)> =
                        named.map(|(n, w)| (n.clone(), w.child.id())).collect();
                    let pids = pids.chain(named.iter().map(|(_, pid)| *pid)).collect();
                    (name, pids, named)
                })
                .collect();
            (files, loading)
        };
        let mut pids: Vec<u32> = files.iter().flat_map(|(_, pids, _)| pids.clone()).collect();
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
                .map(|(file, pids, named)| SessionMemory {
                    python: ram(&pids),
                    workers: (named.into_iter())
                        .filter_map(|(name, pid)| Some((name, ram(&[pid])?)))
                        .collect(),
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

    /// How things are, for whoever made no contexts.
    pub fn snapshot(&self) -> Snapshot {
        snapshot_of(&self.lock(), None)
    }

    /// How things are for a UI: with the contexts it made.
    pub fn snapshot_for(&self, client: u64) -> Snapshot {
        snapshot_of(&self.lock(), Some(client))
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.inner.lock()
    }

    fn start_loading(&self, state: &mut State) {
        if state.loading.is_some() {
            return;
        }
        // Taken before loading, so changes made while loading trigger another load.
        state.loaded = state.source.fingerprint(&state.watched());
        state.changed = false;
        state.replaced_load = false;
        state.next_worker += 1;
        // Without a file there is nothing to import: the graph stays empty.
        if let Some(command) = state.source.command() {
            let spare = state.take_spare();
            let worker = match spare {
                Some(worker) => Ok(worker),
                None => spawn(&self.inner, command, state.next_worker),
            };
            match worker {
                Ok(worker) => state.loading = Some(worker),
                Err(error) => {
                    let error = format!("cannot run {}: {error}", state.source.python());
                    eprintln!("error: {error}");
                    state.error = Some(error);
                }
            }
            // For a load which follows before this one is done.
            self.inner.keep_spare(state);
        }
        self.inner.publish(state);
    }
}

/// How things are in a session, with the contexts `client` made, if any.
fn snapshot_of(state: &State, client: Option<u64>) -> Snapshot {
    let shown = &state.shown;
    let now = state.now();
    Snapshot {
        session: state.id,
        revision: state.revision,
        graph_version: shown.graph_version,
        graph: shown.engine().graph().clone(),
        root: Some(state.source.root_name()),
        can_change_root: state.root_access != RootAccess::Nobody,
        file: state.source.file_name(),
        disabled_nodes: shown.engine().disabled_nodes().clone(),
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
        max_runs: state.runs_at_once(),
        max_runs_fixed: state.max_runs_fixed,
        queued: shown.engine().queued(),
        upcoming: shown
            .engine()
            .upcoming()
            .into_iter()
            .map(|(context, mut upcoming)| {
                upcoming.job = shown.jobs.label(context).map(str::to_owned);
                upcoming.context = run_context(shown, client, context);
                upcoming
            })
            .collect(),
        computes_browser_nodes: state.place != Place::Server,
        params: shown.engine().params(),
        selected: shown.engine().selected().to_vec(),
        annotations: shown.driver.annotation_views(),
        displays: shown.engine().displays(),
        nodes: shown.engine().node_states().to_vec(),
        cached: shown.engine().cached(),
        unwatched: shown.engine().unwatched_files(),
        flushes: shown.engine().flushes().clone(),
        storing: Storing {
            database: shown.database.as_ref().map(|p| p.display().to_string()),
            data_storage: shown.data_storage.as_ref().map(|p| p.display().to_string()),
            disabled: shown.engine().disabled(),
            resettable: shown.engine().resettable(),
            warnings: {
                let mut warnings = shown.engine().warnings().clone();
                for (node, why) in shown.engine().selection_warnings() {
                    warnings
                        .entry(node)
                        .and_modify(|old| *old = format!("{old}\n{why}"))
                        .or_insert(why);
                }
                warnings
            },
            tables: shown.engine().stored_tables().clone(),
            digests: shown.engine().digests().clone(),
        },
        running: shown
            .driver
            .running_marked(
                now,
                |context| shown.jobs.label(context).map(str::to_owned),
                |context| run_context(shown, client, context),
            )
            .into_iter()
            .map(|mut run| {
                run.started_ms = instant(run.elapsed_secs);
                run
            })
            .collect(),
        confirmations: confirmations(shown, client),
        contexts: client
            .map(|client| client_contexts(shown, client))
            .unwrap_or_default(),
        jobs: shown.job_statuses(),
        scopes: shown.scopes.snapshots(shown.engine()),
    }
}

/// How `client` can speak of the context of a run.
fn run_context(shown: &Computed, client: Option<u64>, context: ContextId) -> RunContext {
    let own = client.and_then(|c| shown.contexts.client_id(c, context));
    match own {
        _ if context == shown.contexts.main() => RunContext::Root,
        Some(id) => RunContext::Own(id),
        None => RunContext::Other,
    }
}

/// The calls waiting to be confirmed which `client` can name the context of.
fn confirmations(shown: &Computed, client: Option<u64>) -> Vec<Confirmation> {
    let main = shown.contexts.main();
    let calls = shown.engine().confirmations().into_iter();
    calls
        .filter_map(|mut call| {
            call.context = match call.context {
                context if context == main => ROOT_CONTEXT,
                context => shown.contexts.client_id(client?, context)?,
            };
            Some(call)
        })
        .collect()
}

/// The contexts `client` made, with the records of their key values.
fn client_contexts(shown: &Computed, client: u64) -> Vec<ContextSnapshot> {
    let mut contexts = shown.contexts.snapshots(shown.engine(), client);
    let annotated = shown
        .engine()
        .graph()
        .nodes()
        .iter()
        .any(|n| n.annotate.is_some());
    for context in contexts.iter_mut().filter(|_| annotated) {
        if let Some(engine_id) = shown.contexts.engine_id(client, context.id) {
            context.annotations = shown.driver.annotation_views_in(engine_id);
        }
    }
    contexts
}

impl Inner {
    /// Hands the files the jobs want written to the thread which writes them.
    fn send_exports(&self, state: &mut State) {
        let root = state.source.root().to_owned();
        let mut work = Vec::new();
        for computed in state.all_computed() {
            let file = computed.path();
            for task in computed.jobs.take_exports() {
                match &file {
                    Some(file) => work.push(ExportWork {
                        file: file.clone(),
                        confine: task.confined.then(|| root.clone()),
                        base: export::base_dir(&root, task.base.as_deref()),
                        task,
                    }),
                    None => {
                        computed
                            .jobs
                            .exported(task.id, Err("there is no file".into()), Vec::new());
                    }
                }
            }
        }
        if work.is_empty() {
            return;
        }
        let mut sender = self.exports.lock().unwrap_or_else(|e| e.into_inner());
        let sender = sender.get_or_insert_with(|| {
            let (sender, queue) = channel::<ExportWork>();
            let me = self.me.clone();
            std::thread::spawn(move || {
                for work in queue {
                    let Some(inner) = me.upgrade() else {
                        return;
                    };
                    inner.write_export(work);
                }
            });
            sender
        });
        for work in work {
            let _ = sender.send(work);
        }
    }

    /// Asks the worker of `file` for an image and waits for it.
    fn fetch_image(&self, file: &Path, query: ImageQuery) -> Result<ImageData, String> {
        let (reply, wait) = channel::<ImageData>();
        let token: Token = Box::new(move |answer| {
            if let driver::Answer::Image(image) = answer {
                let _ = reply.send(image);
            }
        });
        {
            let mut state = self.lock();
            let Some(computed) = state.computed_of(file) else {
                return Err(GONE.into());
            };
            let worker = computed.sender(&computed.driver.lane_of_run(query.run));
            let failed = computed.driver.ask(Asked::Image(query), token, |request| {
                worker.is_some_and(|requests| requests.send(request).is_ok())
            });
            if let Some((answer, token)) = failed {
                token(answer);
            }
        }
        wait.recv_timeout(Duration::from_secs(600))
            .map_err(|_| GONE.to_owned())
    }

    /// Writes the files of one export of one combination, and tells its job.
    fn write_export(&self, work: ExportWork) {
        let ExportWork {
            file,
            confine,
            base,
            task,
        } = work;
        let (result, held) = match self.export_images(&file, &base, confine.as_deref(), &task) {
            Ok((written, held)) => (Ok(written), held),
            Err(why) => (Err(why), Vec::new()),
        };
        let mut state = self.lock();
        if let Some(computed) = state.computed_of(&file) {
            computed.jobs.exported(task.id, result, held);
        }
        self.publish(&mut state);
    }

    /// Writes the files of `task`, below `base`; those which exist with other
    /// bytes are not written but returned, to wait for the user.
    fn export_images(
        &self,
        file: &Path,
        base: &Path,
        confine: Option<&Path>,
        task: &ExportTask,
    ) -> Result<(Written, Vec<Held>), String> {
        if let Some(source) = task.info.as_ref().and_then(|i| i.source.as_ref()) {
            return Err(format!("it is drawn by `{source}`: it cannot be written"));
        }
        let mut total = Written::default();
        let mut held = Vec::new();
        for index in 0..task.info.as_ref().and_then(|i| i.batch).unwrap_or(1) {
            let relative = task.path.path(index);
            let path = export::place(base, &relative, confine)?;
            let query = ImageQuery {
                run: task.run,
                path: Default::default(),
                index,
                plot: task.plot,
                overlay: false,
                file: task.info.is_none().then_some(task.format),
            };
            let content = self.fetch_image(file, query)?.content?;
            let bytes = match (&task.info, content) {
                (Some(info), content) => export::encode(task.format, &content, info)?,
                // The worker writes the files of tables itself.
                (None, ImageContent::File { data }) => data,
                (None, _) => return Err("the worker sent no file".into()),
            };
            let done = export::write(&path, &bytes, confine, false)?;
            total.written += done.written;
            total.unchanged += done.unchanged;
            total.pending += done.pending;
            if done.pending > 0 {
                held.push(Held {
                    path: relative,
                    target: path,
                    bytes: Arc::new(bytes),
                });
            }
        }
        Ok((total, held))
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Sends what the engines want and tells everyone about the change.
    fn publish(&self, state: &mut State) {
        // First: automatic jobs start over for values which changed.
        let parked = state.parked.values_mut().map(|p| &mut p.computed);
        for computed in std::iter::once(&mut state.shown).chain(parked) {
            computed.keep_scopes();
        }
        state.advance_jobs();
        self.send_exports(state);
        state.describe_records();
        // Remembered for when another file is shown and this one again later.
        let mut selections = Vec::new();
        let mut ended = Vec::new();
        let now = state.now();
        let me = self.me.upgrade();
        let next_worker = &mut state.next_worker;
        let mut start = |source: &Source| {
            let gone = || std::io::Error::other("the session is ending");
            let inner = me.as_ref().ok_or_else(gone)?;
            *next_worker += 1;
            spawn(inner, source.command().ok_or_else(gone)?, *next_worker)
        };
        let parked = state.parked.values_mut().map(|p| &mut p.computed);
        for computed in std::iter::once(&mut state.shown).chain(parked) {
            computed.send(now, &mut start);
            let path = computed.path();
            ended.extend(
                computed
                    .ended(now)
                    .into_iter()
                    .map(|run| (path.clone(), run)),
            );
            if !state.awaiting_restore
                && let Some(path) = computed.path()
            {
                selections.push((key_of(&path), computed.engine().saved_selections()));
            }
        }
        state.selections.extend(selections);
        let any_ended = !ended.is_empty();
        for (path, run) in ended {
            if run.outcome == Outcome::Lost {
                let message = format!(
                    "the run of `{}` was lost: the worker did not know it, so it is computed again",
                    run.node
                );
                warn(
                    &mut state.log_of(path.clone()).1,
                    &message,
                    Some(run.node.clone()),
                );
            }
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

    /// Has a spare worker ready for the next load of the chosen file, once a
    /// load has said what it is to import.
    fn keep_spare(&self, state: &mut State) {
        let path = state.source.file().filter(|_| state.source.spare());
        let wanted = path.and_then(|path| Some((state.preloads.get(&path)?.clone(), path)));
        let Some((preload, path)) = wanted else {
            state.spare = None;
            return;
        };
        let right = |spare: &Spare| spare.path == path && spare.preload == preload;
        if state.spare.as_ref().is_some_and(right) {
            return;
        }
        let Some(mut command) = state.source.command() else {
            return;
        };
        command.arg("--spare");
        state.next_worker += 1;
        let me = self.me.upgrade().expect("a session which is in use");
        // Without one the next load starts a worker as the first did.
        state.spare = spawn(&me, command, state.next_worker)
            .ok()
            .map(|worker| {
                let _ = worker.requests.send(Request::Prepare {
                    modules: preload.modules.clone(),
                    sources: preload.sources.clone(),
                    imports: preload.imports.clone(),
                });
                Spare {
                    path,
                    preload,
                    worker,
                }
            });
    }

    fn loaded(
        &self,
        state: &mut State,
        graph: Graph,
        browser: Option<Box<BrowserSources>>,
        sources: Vec<PathBuf>,
        code_jobs: Vec<CodeJob>,
    ) {
        // The modules it imported now count. Those watched before keep the
        // stamp of when the load started, so a change meanwhile is noticed.
        let before = std::mem::take(&mut state.loaded);
        state.loaded = state.source.fingerprint(&sources);
        for (path, stamp) in &mut state.loaded {
            if let Some((_, old)) = before.iter().find(|(known, _)| known == path) {
                *stamp = *old;
            }
        }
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
            state.shown.drop_queries();
            state.graph_version += 1;
            state.shown.engine_mut().set_database(database);
            state.shown.engine_mut().set_recent_values(recent);
            // The scopes and contexts are set again, for the parameters of the
            // new graph.
            state.shown.set_graph(graph);
            let Computed { driver, jobs, .. } = &mut state.shown;
            jobs.set_code(driver.engine_mut(), code_jobs);
        } else {
            state.park();
            state.graph_version += 1;
            let mut engine = state.new_engine();
            engine.set_database(database);
            engine.set_recent_values(recent);
            // Before the graph, so that nothing of them is run.
            engine.set_disabled_nodes(state.saved_disabled(path.as_deref()));
            let saved = state.saved_scopes(path.as_deref());
            let Computed {
                scopes,
                saved_scopes,
                contexts,
                ..
            } = &mut state.shown;
            *scopes = saved.clone().map(ScopeTree::from_saved).unwrap_or_default();
            scopes.ensure_default();
            // What is not saved yet is the tree made here, with nothing in it.
            *saved_scopes = saved.unwrap_or_else(|| scopes.saved());
            // Before the graph: the root, which has no values, computes nothing.
            engine.set_main(scopes.main_context());
            engine.set_graph(graph);
            scopes.replace_disallowed(&engine);
            apply_scopes(scopes, contexts, &mut engine);
            engine.restore_selections(&state.recalled_selections(path.as_deref()));
            state.shown.driver = Driver::new(engine);
            let jobs = state.saved_jobs(path.as_deref());
            let Computed {
                driver,
                jobs: of_it,
                ..
            } = &mut state.shown;
            of_it.set_automatic(driver.engine_mut(), jobs);
            of_it.set_code(driver.engine_mut(), code_jobs);
        }
        state.shown.graph_version = state.graph_version;
        state.shown.source = Some(state.source.clone());
        state.shown.fingerprint = state.loaded.clone();
        // Without nodes there is nothing a session would be for: dropping the
        // worker ends it.
        state.shown.worker = worker.filter(|_| !state.shown.engine().graph().nodes().is_empty());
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
    /// of the old one which can be told to stop [`RELOAD_GRACE`] to do so. Says
    /// whether the graph is to be replaced still: not if the load was abandoned
    /// or another file shown meanwhile, when the old worker goes on and what was
    /// stopped for it is computed again.
    fn wind_down<'a>(
        &self,
        mut state: MutexGuard<'a, State>,
        id: u64,
    ) -> (MutexGuard<'a, State>, bool) {
        let reload = state.source.file() == state.shown.path();
        if !reload || state.shown.worker.is_none() || !state.shown.engine_mut().cancel_all() {
            return (state, true);
        }
        self.publish(&mut state);
        // Unless the load is abandoned or another file shown meanwhile.
        let old = state.shown.worker.as_ref().map(|w| w.id);
        let still = move |s: &State| {
            s.loading.as_ref().is_some_and(|w| w.id == id)
                && s.shown.worker.as_ref().map(|w| w.id) == old
        };
        let waiting = |s: &mut State| still(s) && s.shown.engine().stopping();
        let (mut state, _) = self
            .changed
            .wait_timeout_while(state, RELOAD_GRACE, waiting)
            .unwrap_or_else(|e| e.into_inner());
        let go_on = still(&state);
        if !go_on && state.shown.worker.as_ref().map(|w| w.id) == old {
            state.shown.engine_mut().reload_abandoned();
            self.publish(&mut state);
        }
        (state, go_on)
    }

    /// Before the graph shown is replaced by `graph`, that of worker `id`:
    /// copies what is kept in memory and holds for `graph` too from the old
    /// worker to that one, taking no longer than [`HANDOVER_GRACE`]. Says, like
    /// [`Self::wind_down`], whether the graph is to be replaced still.
    fn hand_over<'a>(
        &self,
        mut state: MutexGuard<'a, State>,
        id: u64,
        graph: &Graph,
    ) -> (MutexGuard<'a, State>, bool) {
        if state.source.file() != state.shown.path() {
            return (state, true);
        }
        let Some(old) = &state.shown.worker else {
            return (state, true);
        };
        let (old_id, old_requests) = (old.id, old.requests.clone());
        let mut kept: BTreeMap<RunId, Vec<Carried>> = BTreeMap::new();
        for carried in state.shown.engine().kept_for(graph) {
            kept.entry(carried.run()).or_default().push(carried);
        }
        state.handover.arrived.clear();
        state.handover.asked.clear();
        // The most recently computed first, should the time not be enough.
        for (run, carried) in kept.into_iter().rev() {
            state.handover.next += 1;
            let export = HANDOVER_IDS + state.handover.next;
            if old_requests
                .send(Request::Export { id: export, run })
                .is_ok()
            {
                state.handover.asked.insert(export, carried);
            }
        }
        let still = move |s: &State| {
            s.loading.as_ref().is_some_and(|w| w.id == id)
                && s.shown.worker.as_ref().map(|w| w.id) == Some(old_id)
        };
        let waiting = |s: &mut State| still(s) && !s.handover.asked.is_empty();
        let (mut state, _) = self
            .changed
            .wait_timeout_while(state, HANDOVER_GRACE, waiting)
            .unwrap_or_else(|e| e.into_inner());
        let go_on = still(&state);
        state.handover.asked.clear();
        let arrived = std::mem::take(&mut state.handover.arrived);
        if !go_on {
            if state.shown.worker.as_ref().map(|w| w.id) == Some(old_id) {
                state.shown.engine_mut().reload_abandoned();
                self.publish(&mut state);
            }
            return (state, false);
        }
        let mut carried = Vec::new();
        for (entries, data) in arrived {
            let (Some(first), Some(new)) = (entries.first(), &state.loading) else {
                continue;
            };
            let adopt = Request::Adopt {
                run: first.run(),
                node: first.node.0,
                data,
            };
            if new.requests.send(adopt).is_ok() {
                carried.extend(entries);
            }
        }
        state.shown.engine_mut().carry_over(carried);
        (state, true)
    }

    /// What a retired worker says: only that its runs are over matters.
    fn retired(&self, state: &mut State, id: u64, event: Option<Result<Event, String>>) {
        let is = |c: &Computed| c.worker.as_ref().is_some_and(|w| w.id == id);
        let now = state.now();
        let Some(computed) = state.retiring.iter_mut().find(|c| is(c)) else {
            return;
        };
        match event {
            // What the engine then wants is never sent.
            Some(Ok(
                event @ (Event::Done { .. } | Event::Failed { .. } | Event::Cancelled { .. }),
            )) => {
                computed.driver.event(event, now);
            }
            None => state.retiring.retain(|c| !is(c)),
            _ => return,
        }
        self.changed.notify_all();
    }

    /// Handles what the named worker `name`, with id `id`, said.
    fn named_event(
        &self,
        state: &mut State,
        id: u64,
        name: &str,
        event: Option<Result<Event, String>>,
    ) {
        let now = state.now();
        let parked = state.parked.values_mut().map(|p| &mut p.computed);
        let Some(computed) = std::iter::once(&mut state.shown)
            .chain(parked)
            .chain(state.retiring.iter_mut())
            .find(|c| c.named(id).is_some())
        else {
            return;
        };
        let path = computed.path();
        match event {
            Some(Ok(Event::Log { record })) => {
                state.log_of(path).1.push(record);
                self.logs_changed(state);
                return;
            }
            // It imported the file later than the main one did: its nodes have
            // to be those the engine knows, which are named by their places.
            Some(Ok(Event::Loaded { graph, .. })) => {
                let ours = computed.engine().graph().nodes();
                let same = graph.nodes.len() == ours.len()
                    && graph.nodes.iter().zip(ours).all(|(a, b)| {
                        a.name == b.name
                            && (a.inputs.iter().map(|i| &i.name))
                                .eq(b.inputs.iter().map(|i| &i.name))
                    });
                if same {
                    return;
                }
                let message = format!(
                    "the file changed since it was loaded, so the worker `{name}` has other \
                     nodes: reload"
                );
                computed.lose_worker(name, message.clone(), message);
            }
            Some(Ok(Event::LoadError { error })) => {
                let message = format!("the worker `{name}` cannot import the file");
                eprintln!("error: {message}: {error}");
                computed.lose_worker(name, message.clone(), format!("{message}:\n{error}"));
            }
            Some(Ok(event)) => match computed.driver.event(event, now) {
                Handled::Changed => {}
                Handled::Answer {
                    answer,
                    token,
                    changed,
                } => {
                    token(answer);
                    if !changed {
                        return;
                    }
                }
                Handled::Nothing | Handled::Unhandled(_) => return,
            },
            Some(Err(error)) => {
                eprintln!("error: {error}");
                error_log(&mut state.log_of(path).1, &error);
                self.logs_changed(state);
                return;
            }
            None => {
                let status = computed.workers.get_mut(name).and_then(|worker| {
                    // It has ended: this only asks how.
                    let _ = worker.child.kill();
                    worker.child.wait().ok()
                });
                let status = status.map_or_else(String::new, |s| format!(" ({s})"));
                let message =
                    format!("the worker `{name}` exited{status}; recompute to start it again");
                eprintln!("error: {message}");
                computed.lose_worker(name, message.clone(), message.clone());
                error_log(&mut state.log_of(path).1, &message);
                self.logs_changed(state);
            }
        }
        self.publish(state);
    }

    /// Handles what worker `id` said; `None` when it closed its output, then with
    /// what it wrote to stderr if it never said anything.
    fn event(&self, id: u64, event: Option<Result<Event, String>>, stderr: &str) {
        let mut state = self.lock();
        if let Some(Ok(Event::Diagnosed { id, report, .. })) = &event {
            if let Some(waiting) = state.diagnoses.remove(id) {
                let _ = waiting.send(report.clone());
            }
            return;
        }
        if let Some(Ok(Event::Export { id, data })) = &event
            && *id >= HANDOVER_IDS
        {
            // One which cannot be sent is computed again.
            if let Some(carried) = state.handover.asked.remove(id) {
                if let Ok(data) = data {
                    state.handover.arrived.push((carried, data.clone()));
                }
                self.changed.notify_all();
            }
            return;
        }
        // Only a graph which is going to be shown stops what is underway: a
        // reload which fails leaves the old one as it was.
        if matches!(event, Some(Ok(Event::Loaded { .. })))
            && state.loading.as_ref().is_some_and(|w| w.id == id)
        {
            let Some(Ok(Event::Loaded {
                graph,
                browser,
                sources,
                preload,
                imports,
                jobs,
            })) = event
            else {
                return;
            };
            let preload = Preload {
                modules: preload,
                sources: sources.clone(),
                imports,
            };
            match graph.build() {
                Ok(graph) => {
                    let (back, mut go_on) = self.wind_down(state, id);
                    state = back;
                    if go_on {
                        let (back, still) = self.hand_over(state, id, &graph);
                        state = back;
                        go_on = still;
                    }
                    if go_on {
                        self.loaded(&mut state, graph, browser, sources, jobs);
                        if let Some(path) = state.source.file() {
                            state.preloads.insert(path, preload);
                        }
                        self.keep_spare(&mut state);
                    }
                }
                Err(e) => self.load_failed(&mut state, e.to_string()),
            }
            self.publish(&mut state);
            return;
        }
        let parked = state.parked.values().map(|p| &p.computed);
        let named = std::iter::once(&state.shown)
            .chain(parked)
            .chain(&state.retiring)
            .find_map(|c| c.named(id));
        if let Some(name) = named {
            return self.named_event(&mut state, id, &name, event);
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
            Some(Ok(Event::LoadError { error })) if loading => {
                self.load_failed(&mut state, error);
            }
            // What the driver handles, of the worker of a file kept.
            Some(Ok(event)) if running => {
                let now = state.now();
                // While the run which is over still counts as underway, so
                // that what it wrote to a file it takes is told apart.
                if matches!(event, Event::Done { .. } | Event::Failed { .. }) {
                    computed(&mut state, &parked).engine_mut().check_files();
                }
                match computed(&mut state, &parked).driver.event(event, now) {
                    Handled::Changed => {}
                    Handled::Answer {
                        answer,
                        token,
                        changed,
                    } => {
                        token(answer);
                        // What the worker said about a plot may have set parameters.
                        if !changed {
                            return;
                        }
                    }
                    Handled::Nothing | Handled::Unhandled(_) => return,
                }
            }
            Some(Err(error)) if loading => self.load_failed(&mut state, error),
            // A line which cannot be read is an answer which never comes: the
            // run it was of is found lost, and computed again.
            Some(Err(error)) if running => {
                eprintln!("error: {error}");
                let path = computed(&mut state, &parked).path();
                error_log(&mut state.log_of(path).1, &error);
                self.logs_changed(&state);
                return;
            }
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
                state.shown.workers.clear();
                state.shown.drop_queries();
                state.shown.driver.reset_workers();
                let message = "the Python worker exited; reload to restart it".to_owned();
                eprintln!("error: {message}");
                state.error = Some(message.clone());
                state.shown.engine_mut().worker_lost(Failure {
                    details: message.clone(),
                    message,
                    ..Default::default()
                });
            }
            // Not worth keeping without its worker.
            None if parked.is_some() => {
                let gone = parked.and_then(|path| state.parked.remove(&path));
                if let Some(mut gone) = gone {
                    gone.computed.drop_queries();
                }
            }
            // From a worker that has been replaced.
            _ => return,
        }
        self.publish(&mut state);
    }
}

/// A record of the session itself, as the worker's logging has them.
fn session_record(level: u32, level_name: &str, message: &str, node: Option<String>) -> LogRecord {
    LogRecord {
        time_ms: instant(0.0),
        level,
        level_name: level_name.into(),
        logger: "plexure".into(),
        message: message.into(),
        node,
        run: None,
    }
}

/// Notes a warning of the session in a log.
fn warn(log: &mut LogBuffer, message: &str, node: Option<String>) {
    eprintln!("warning: {message}");
    log.push(session_record(30, "WARNING", message, node));
}

/// Notes an error of the session in a log.
fn error_log(log: &mut LogBuffer, message: &str) {
    log.push(session_record(40, "ERROR", message, None));
}

/// How much of a worker's stderr is kept for error messages and reports.
const STDERR_TAIL: usize = 64 * 1024;

/// Passes a worker's stderr (which includes what the script prints) on to ours,
/// keeping the last part of it in `kept`. Once it ends, that is sent to the
/// returned channel.
fn forward(mut from: ChildStderr, kept: Arc<Mutex<diagnose::Stderr>>) -> Receiver<String> {
    let (done, tail) = channel();
    std::thread::spawn(move || {
        let mut buffer = [0; 4096];
        while let Ok(n @ 1..) = from.read(&mut buffer) {
            // Kept first: passing it on blocks if nothing reads ours.
            diagnose::lock(&kept).push(&buffer[..n]);
            let _ = std::io::stderr().write_all(&buffer[..n]);
        }
        let _ = done.send(diagnose::lock(&kept).since(0));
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
    let kept = Arc::<Mutex<diagnose::Stderr>>::default();
    let stderr = forward(
        child.stderr.take().expect("stderr is piped"),
        kept.clone(),
    );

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
        stderr: kept,
    })
}

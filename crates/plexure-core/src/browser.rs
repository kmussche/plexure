//! Computing browser nodes. The server computes the other nodes (see
//! [`Place::Server`]) and every browser runs the pyodide ones on its own, in a
//! Python worker inside Pyodide. A browser node can only be bound to browser
//! nodes, so data only ever goes from the server to the browser.
//!
//! Each file the server keeps a session of keeps its worker here too, so that
//! showing it again is quick.
//!
//! The [`Follower`] decides what happens: it is told the snapshots of the server,
//! the events of the browser's worker and the values it asked for, and emits
//! [`Action`]s. Like the [`Engine`] it does nothing itself.

use crate::driver::{Answer, Asked, Driver, Handled};
use crate::engine::{Engine, NodeState};
use crate::frontend::UiReply;
use crate::graph::{Graph, NodeId};
use crate::history::{MAX_RUN_ENTRIES, RunRecord};
use crate::image::ImageQuery;
use crate::interact::InteractQuery;
use crate::logs::{LogRecord, MAX_LOG_ENTRIES};
use crate::protocol::{Arg, BrowserSources, Event, Failure, Request, RunId};
use crate::state::{PyodideMode, Snapshot};
use crate::table::PageQuery;
use crate::tree::ValueQuery;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeSet, HashMap, VecDeque};

/// Runs of browsers are numbered from here on, and those of servers stay below it.
pub const FIRST_BROWSER_RUN: RunId = 1 << 48;

/// Whether the result of `run` is in the browser.
pub fn is_browser_run(run: RunId) -> bool {
    run >= FIRST_BROWSER_RUN
}

/// What a browser needs to compute browser nodes: the answer to `GET /browser`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Bundle {
    /// The graph the sources are of.
    pub graph_version: u64,
    /// The version of the server, which that of the Plexure in Pyodide has to be.
    pub version: String,
    /// Or why browser nodes cannot be computed.
    pub sources: Result<BrowserSources, String>,
}

/// Asks for the result of a run of the server: the body of `POST /data`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExportQuery {
    pub run: RunId,
}

/// The answer to an [`ExportQuery`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DataReply {
    /// The encoded value (see `plexure/_codec.py`).
    Value(String),
    /// Why it cannot be sent.
    Error(String),
    /// It is not the current result of a node (any more).
    Gone,
}

/// What a [`Follower`] wants done. Workers are told apart by their `generation`.
#[derive(Clone, Debug, PartialEq)]
pub enum Action {
    /// Start a worker which imports the sources of the server's graph: the spare
    /// of [`Action::Prepare`] if there is one, else a new one.
    Start { generation: u64 },
    /// Have a spare worker ready for the next [`Action::Start`], as starting
    /// Python and importing libraries takes long: unless there is one already, a
    /// new one which does that for what the current sources import. Only wanted
    /// with [`PyodideMode::Two`]. One is enough for all files.
    Prepare,
    /// Drop the spare worker, if there is one.
    DropSpare,
    /// Drop a worker.
    Stop { generation: u64 },
    /// Send this to a worker.
    Send { generation: u64, request: Request },
    /// Ask the server for the result of `run`.
    Fetch { generation: u64, run: RunId },
}

impl Action {
    /// The worker it is about.
    fn generation(&self) -> Option<u64> {
        match self {
            Self::Start { generation }
            | Self::Stop { generation }
            | Self::Send { generation, .. }
            | Self::Fetch { generation, .. } => Some(*generation),
            Self::Prepare | Self::DropSpare => None,
        }
    }
}

#[derive(Debug, PartialEq)]
enum Interpreter {
    Starting,
    Ready,
    Failed,
}

/// The state of the browser's computations for one graph.
struct Following {
    /// That of its worker.
    generation: u64,
    graph_version: u64,
    /// The file the graph came from, as the server names it.
    file: Option<String>,
    graph: Graph,
    /// What its worker logged.
    history: VecDeque<LogRecord>,
    /// The runs which ended.
    runs: VecDeque<RunRecord>,
    /// The engine, and the queries and run times of the worker.
    driver: Driver<()>,
    interpreter: Interpreter,
    /// Runs not given to the worker yet.
    queue: VecDeque<Request>,
    /// The run the worker is computing. It does one at a time.
    busy: Option<RunId>,
    /// Results of the server the worker has.
    imported: BTreeSet<RunId>,
    /// Why results of the server cannot be had.
    refused: HashMap<RunId, String>,
    /// The result being asked for.
    fetching: Option<RunId>,
    /// A result was gone: wait for the server to say what replaced it.
    outdated: bool,
    /// The worker is through importing, successfully or not.
    imported_sources: bool,
}

fn keep(runs: &mut VecDeque<RunRecord>, record: RunRecord) {
    runs.push_back(record);
    while runs.len() > MAX_RUN_ENTRIES {
        runs.pop_front();
    }
}

#[derive(Default)]
pub struct Follower {
    /// The latest snapshot of the server.
    server: Snapshot,
    /// When it arrived, in seconds.
    received: f64,
    /// The session and graph `following` is of, and whether browsers compute.
    key: Option<(u64, u64, bool)>,
    /// Of the graph shown.
    following: Option<Following>,
    /// Of the other files, by graph version.
    parked: HashMap<u64, Following>,
    /// Numbers workers.
    generation: u64,
    actions: Vec<Action>,
    /// What the worker answered, not yet taken.
    replies: Vec<UiReply>,
    /// What the shown graph's worker logged, not yet taken.
    logs: Vec<LogRecord>,
    /// `logs` replaces what was taken before, as another file is shown.
    logs_replaced: bool,
    /// Runs of the shown graph which ended, not yet taken, and whether they
    /// replace those taken before.
    runs: Vec<RunRecord>,
    runs_replaced: bool,
    /// [`Self::snapshot`] differs from what it was.
    changed: bool,
    keep_spare: bool,
    /// The nodes in view, see [`Engine::set_demand`].
    demand: BTreeSet<String>,
    /// Of those, the nodes in a tab in front, see [`Engine::set_visible`].
    visible: BTreeSet<String>,
    /// The nodes with debug display, see [`Engine::set_debug`].
    debug: BTreeSet<String>,
}

/// Whether the browser nodes are computed by the server.
fn left_to_server(snapshot: &Snapshot) -> bool {
    snapshot.computes_browser_nodes || snapshot.pyodide == Some(PyodideMode::Off)
}

const GONE: &str = "this result is no longer available";

/// Fails the queries `following` has not had answered.
fn fail_queries(replies: &mut Vec<UiReply>, following: &mut Following) {
    for (answer, ()) in following.driver.drop_queries(GONE) {
        replies.extend(reply_of(answer));
    }
}

/// What the UI is answered with, if it asked.
fn reply_of(answer: Answer) -> Option<UiReply> {
    match answer {
        Answer::Page(page) => Some(UiReply::Page(page)),
        Answer::Image(image) => Some(UiReply::Image(image)),
        Answer::Frame(frame) => Some(UiReply::Frame(frame)),
        Answer::Value(value) => Some(UiReply::Value(value)),
        // Browsers are not asked for the rest.
        Answer::Plugin(_) | Answer::PluginFile(_) | Answer::Export(_) => None,
    }
}

impl Follower {
    /// Takes in what the server says, at `now` seconds.
    pub fn follow(&mut self, snapshot: Snapshot, now: f64) {
        let mode = snapshot.pyodide.unwrap_or_default();
        let off = left_to_server(&snapshot);
        let key = (snapshot.session, snapshot.graph_version, off);
        let newer = snapshot.revision != self.server.revision;
        self.server = snapshot;
        // What nodes display is kept for the main scope, which browsers compute.
        if let Some(main) = self.server.scopes.iter().find(|s| s.main) {
            self.debug.clone_from(&main.debugged);
        }
        self.received = now;
        self.changed = true;
        let session = self.key.map(|(session, ..)| session);
        if off || session != Some(key.0) {
            self.drop_parked(|_| false);
        }
        if self.key != Some(key) {
            let same_session = session == Some(key.0);
            self.key = Some(key);
            self.switch(same_session);
        }
        // The server has ended some sessions, or replaced their graphs.
        let kept: BTreeSet<u64> = self
            .server
            .sessions
            .iter()
            .map(|s| s.graph_version)
            .collect();
        self.drop_parked(|version| kept.contains(&version));
        // The names of files depend on the root.
        for following in self.parked.values_mut().chain(&mut self.following) {
            let version = following.graph_version;
            if let Some(session) = self
                .server
                .sessions
                .iter()
                .find(|s| s.graph_version == version)
            {
                following.file = Some(session.file.clone());
            }
        }
        self.keep_spare(mode == PyodideMode::Two);
        let server = &self.server;
        let Some(following) = &mut self.following else {
            return;
        };
        if newer {
            following.outdated = false;
        }
        following.driver.engine_mut().set_demand(&self.demand);
        following.driver.engine_mut().set_visible(&self.visible);
        following.driver.engine_mut().set_debug(&self.debug);
        following
            .driver
            .engine_mut()
            .follow_digests(&server.storing.digests);
        following
            .driver
            .engine_mut()
            .follow_files(&server.nodes, &server.unwatched);
        following
            .driver
            .engine_mut()
            .set_disabled_nodes(server.disabled_nodes.clone());
        following.driver.engine_mut().follow(
            &server.params,
            &server.nodes,
            server.awaiting_restore,
            server.dark.unwrap_or(false),
            &server.flushes,
        );
    }

    /// Computes a browser node and what depends on it again. `false` if it is not
    /// computed here, but by the server.
    pub fn recompute(&mut self, node: NodeId) -> bool {
        let Some(following) = &mut self.following else {
            return false;
        };
        if !following.driver.engine_mut().owns(node) {
            return false;
        }
        following.driver.engine_mut().recompute(node);
        self.changed = true;
        true
    }

    /// Says which nodes have their results in view in this browser, by name.
    pub fn set_demand(&mut self, demanded: &BTreeSet<String>) {
        self.demand.clone_from(demanded);
        if let Some(following) = &mut self.following {
            following.driver.engine_mut().set_demand(demanded);
            self.changed = true;
        }
    }

    /// Says which nodes have their results in a tab in front in this browser, by
    /// name: what they need runs first.
    pub fn set_visible(&mut self, visible: &BTreeSet<String>) {
        self.visible.clone_from(visible);
        if let Some(following) = &mut self.following {
            following.driver.engine_mut().set_visible(visible);
            self.changed = true;
        }
    }

    /// Says which nodes have debug display in this browser, by name.
    pub fn set_debug(&mut self, debug: &BTreeSet<String>) {
        self.debug.clone_from(debug);
        if let Some(following) = &mut self.following {
            following.driver.engine_mut().set_debug(debug);
            self.changed = true;
        }
    }

    /// Runs a lazy browser node which nothing else would.
    pub fn resume(&mut self, node: NodeId) {
        if let Some(following) = &mut self.following {
            following.driver.engine_mut().resume(node);
            self.changed = true;
        }
    }

    /// Confirms a call of a browser node, asked about as `run`.
    pub fn confirm(&mut self, run: RunId) {
        if let Some(following) = &mut self.following {
            following.driver.engine_mut().confirm(run);
            self.changed = true;
        }
    }

    /// Keeps a spare worker ready from now on, or not (as at first), as the
    /// server's snapshots say.
    fn keep_spare(&mut self, keep: bool) {
        if std::mem::replace(&mut self.keep_spare, keep) == keep {
            return;
        }
        if !keep {
            self.actions.retain(|a| *a != Action::Prepare);
            self.actions.push(Action::DropSpare);
        } else if self.following.as_ref().is_some_and(|f| f.imported_sources) {
            self.actions.push(Action::Prepare);
        }
    }

    /// Drops the workers of other files, but for the graph versions `keep` says.
    fn drop_parked(&mut self, keep: impl Fn(u64) -> bool) {
        let gone: Vec<u64> = self.parked.keys().copied().filter(|&v| !keep(v)).collect();
        if gone.is_empty() {
            return;
        }
        for version in gone {
            if let Some(following) = self.parked.remove(&version) {
                self.stop(following.generation);
            }
        }
        self.drop_unneeded_spare();
    }

    fn stop(&mut self, generation: u64) {
        // Whatever was asked of it is moot.
        self.actions.retain(|a| a.generation() != Some(generation));
        self.actions.push(Action::Stop { generation });
    }

    /// Without any worker, there is no need for another one to be ready.
    fn drop_unneeded_spare(&mut self) {
        if self.following.is_none() && self.parked.is_empty() {
            self.actions.retain(|a| *a != Action::Prepare);
            self.actions.push(Action::DropSpare);
        }
    }

    /// Turns to another graph: of another file, or loaded anew.
    fn switch(&mut self, same_session: bool) {
        let off = left_to_server(&self.server);
        let mut history = VecDeque::new();
        let mut kept_logs = false;
        let mut runs = VecDeque::new();
        // What ends here was not taken yet.
        let now = self.received;
        let had = self.following.take();
        let replaced = had.is_some();
        if let Some(mut following) = had {
            // Whatever was asked of it will not be answered, parked or not.
            fail_queries(&mut self.replies, &mut following);
            let version = following.graph_version;
            let open = self
                .server
                .sessions
                .iter()
                .any(|s| s.graph_version == version);
            // Only once it has the sources: the server only gives those of the
            // graph it shows.
            if same_session && !off && open && following.imported_sources {
                following.fetching = None;
                self.parked.insert(version, following);
            } else {
                // A reload keeps the log and the runs of the file.
                if following.file == self.server.graph_file {
                    following.driver.engine_mut().interrupt();
                    for record in following.driver.ended(now) {
                        keep(&mut following.runs, record.clone());
                        self.runs.push(record);
                    }
                    runs = following.runs;
                    history = following.history;
                    kept_logs = true;
                }
                self.stop(following.generation);
            }
        }
        self.logs.clear();
        let version = self.server.graph_version;
        if !off && let Some(following) = self.parked.remove(&version) {
            self.logs = following.history.iter().cloned().collect();
            self.logs_replaced = true;
            self.runs = following.runs.iter().cloned().collect();
            self.runs_replaced = true;
            if self.keep_spare && following.imported_sources {
                self.actions.push(Action::Prepare);
            }
            self.following = Some(following);
            return;
        }
        self.logs_replaced = !kept_logs;
        if !kept_logs {
            self.runs.clear();
            self.runs_replaced = true;
        }
        if off || !self.server.graph.has_browser_nodes() {
            if replaced {
                self.drop_unneeded_spare();
            }
            return;
        }
        self.generation += 1;
        // Apart from the runs of the other workers.
        let first_run = FIRST_BROWSER_RUN + ((self.generation - 1) << 32);
        self.following = Some(Following {
            generation: self.generation,
            graph_version: version,
            file: self.server.graph_file.clone(),
            graph: self.server.graph.clone(),
            history,
            runs,
            driver: Driver::queuing(Engine::follower(self.server.graph.clone(), first_run)),
            interpreter: Interpreter::Starting,
            queue: VecDeque::new(),
            busy: None,
            imported: BTreeSet::new(),
            refused: HashMap::new(),
            fetching: None,
            outdated: false,
            imported_sources: false,
        });
        self.actions.push(Action::Start {
            generation: self.generation,
        });
    }

    /// The graph version a worker is for, unless it is no longer wanted.
    pub fn graph_version(&self, generation: u64) -> Option<u64> {
        let all = self.following.iter().chain(self.parked.values());
        let mut found = all.filter(|f| f.generation == generation);
        found.next().map(|f| f.graph_version)
    }

    /// The files with a worker, and its generation.
    pub fn workers(&self) -> Vec<(String, u64)> {
        let all = self.following.iter().chain(self.parked.values());
        all.filter_map(|f| Some((f.file.clone()?, f.generation)))
            .collect()
    }

    /// Takes in what the worker of `generation` says; `Err` if it cannot be
    /// started or is gone.
    pub fn event(&mut self, generation: u64, event: Result<Event, String>, now: f64) {
        self.receive(generation, event, now);
        self.collect(now);
    }

    fn receive(&mut self, generation: u64, event: Result<Event, String>, now: f64) {
        let current = self
            .following
            .as_ref()
            .is_some_and(|f| f.generation == generation);
        let parked = self.parked.values_mut();
        let found = self.following.iter_mut().chain(parked);
        let Some(following) = found.into_iter().find(|f| f.generation == generation) else {
            return;
        };
        let event = match event {
            // Changes nothing a snapshot shows.
            Ok(Event::Log { record }) => {
                if current {
                    self.logs.push(record.clone());
                }
                following.history.push_back(record);
                while following.history.len() > MAX_LOG_ENTRIES {
                    following.history.pop_front();
                }
                return;
            }
            other => other,
        };
        self.changed |= current;
        // The worker is through importing, successfully or not: the machine has
        // time to make the next one ready.
        if matches!(event, Ok(Event::Loaded { .. } | Event::LoadError { .. })) {
            following.imported_sources = true;
            if self.keep_spare {
                self.actions.push(Action::Prepare);
            }
        }
        match event {
            Ok(Event::Loaded { graph, .. }) => {
                if graph
                    .build()
                    .is_ok_and(|graph| graph.same_shape(&following.graph))
                {
                    following.interpreter = Interpreter::Ready;
                } else {
                    let error = "the file defines other nodes in the browser than on the server";
                    self.lose(generation, error);
                }
            }
            Ok(Event::LoadError { error }) | Err(error) => self.lose(generation, &error),
            Ok(event) => {
                // It is not busy with a run which is over.
                if let Event::Done { run, .. }
                | Event::Failed { run, .. }
                | Event::Cancelled { run } = &event
                {
                    following.busy = following.busy.filter(|b| b != run);
                }
                let lost = matches!(event, Event::Underway { .. });
                // Browsers have no use for the answers of plugins, rows or records.
                if let Handled::Answer { answer, .. } = following.driver.event(event, now) {
                    self.replies.extend(reply_of(answer));
                }
                // A run it did not know is not what it is busy with.
                if lost && let Some(run) = following.busy {
                    let engine = following.driver.engine();
                    if !engine.underway().contains(&run) {
                        following.busy = None;
                    }
                }
            }
        }
    }

    /// What the worker of the file shown logged since the last call, and whether
    /// that replaces what was told before, as another file is shown; `None` if
    /// there is nothing new.
    pub fn take_logs(&mut self) -> Option<(bool, Vec<LogRecord>)> {
        let replaced = std::mem::take(&mut self.logs_replaced);
        let records = std::mem::take(&mut self.logs);
        (replaced || !records.is_empty()).then_some((replaced, records))
    }

    /// Forgets what was logged so far.
    pub fn clear_logs(&mut self) {
        self.logs.clear();
        if let Some(following) = &mut self.following {
            following.history.clear();
        }
    }

    /// There is no worker (any more): all its browser nodes fail with `error`.
    fn lose(&mut self, generation: u64, error: &str) {
        let found = self.following.iter_mut().chain(self.parked.values_mut());
        let Some(following) = found.into_iter().find(|f| f.generation == generation) else {
            return;
        };
        fail_queries(&mut self.replies, following);
        following.interpreter = Interpreter::Failed;
        following.queue.clear();
        following.busy = None;
        // The last line of a traceback says what is wrong.
        let reason = error.trim().lines().next_back().unwrap_or("unknown error");
        following.driver.engine_mut().worker_lost(Failure {
            message: format!("cannot compute in the browser: {reason}"),
            details: error.to_owned(),
            ..Default::default()
        });
    }

    /// Takes in the answer to [`Action::Fetch`]; `Err` if the server could not be
    /// asked.
    pub fn fetched(&mut self, generation: u64, run: RunId, reply: Result<DataReply, String>) {
        let Some(following) = &mut self.following else {
            return;
        };
        if following.generation != generation {
            return;
        }
        following.fetching = None;
        match reply {
            Ok(DataReply::Value(data)) => {
                following.imported.insert(run);
                self.actions.push(Action::Send {
                    generation,
                    request: Request::Import { run, data },
                });
            }
            Ok(DataReply::Error(error)) | Err(error) => {
                following.refused.insert(run, error);
            }
            Ok(DataReply::Gone) => following.outdated = true,
        }
    }

    /// What is to be done now, at `now` seconds.
    pub fn take_actions(&mut self, now: f64) -> Vec<Action> {
        self.pump(now);
        self.collect(now);
        std::mem::take(&mut self.actions)
    }

    /// Notes the runs which ended, as of `now`.
    fn collect(&mut self, now: f64) {
        if let Some(following) = &mut self.following {
            for record in following.driver.ended(now) {
                keep(&mut following.runs, record.clone());
                self.runs.push(record);
                self.changed = true;
            }
        }
        for following in self.parked.values_mut() {
            for record in following.driver.ended(now) {
                keep(&mut following.runs, record);
            }
        }
    }

    /// Like [`Self::take_logs`], for the runs which ended. When they started is
    /// not filled in.
    pub fn take_runs(&mut self) -> Option<(bool, Vec<RunRecord>)> {
        let replaced = std::mem::take(&mut self.runs_replaced);
        let records = std::mem::take(&mut self.runs);
        (replaced || !records.is_empty()).then_some((replaced, records))
    }

    /// Forgets the runs which ended so far.
    pub fn clear_runs(&mut self) {
        self.runs.clear();
        if let Some(following) = &mut self.following {
            following.runs.clear();
        }
    }

    fn pump(&mut self, now: f64) {
        let Some(following) = &mut self.following else {
            return;
        };
        let ready = following.interpreter == Interpreter::Ready;
        let generation = following.generation;
        loop {
            for request in following.driver.take_requests(now) {
                match request {
                    Request::Run { .. } => following.queue.push_back(request),
                    // Without a worker there is nothing to forget.
                    _ if ready => self.actions.push(Action::Send {
                        generation,
                        request,
                    }),
                    _ => {}
                }
            }
            // Runs whose inputs changed before they started are not started.
            // They had a place, which what replaces them takes.
            let driver = &mut following.driver;
            let changed = &mut self.changed;
            let before = following.queue.len();
            following.queue.retain(|request| match request {
                Request::Run { run, .. } if driver.engine().is_stale(*run) => {
                    driver.abandon(*run);
                    *changed = true;
                    false
                }
                _ => true,
            });
            if following.queue.len() != before {
                continue;
            }
            if !ready || following.busy.is_some() {
                break;
            }
            let Some(Request::Run { run, args, .. }) = following.queue.front() else {
                break;
            };
            let run = *run;
            let missing = args.iter().find_map(|arg| match arg {
                Arg::Result { name, run }
                    if !is_browser_run(*run) && !following.imported.contains(run) =>
                {
                    Some((name.clone(), *run))
                }
                _ => None,
            });
            let Some((name, input)) = missing else {
                following.busy = Some(run);
                following.driver.sent_now(run);
                if let Some(request) = following.queue.pop_front() {
                    self.actions.push(Action::Send {
                        generation,
                        request,
                    });
                }
                break;
            };
            if let Some(error) = following.refused.get(&input) {
                let failure = Failure {
                    message: format!("input `{name}`: {error}"),
                    details: format!("input `{name}` cannot be sent to the browser: {error}"),
                    ..Default::default()
                };
                following.queue.pop_front();
                following.driver.engine_mut().failed(run, failure);
                self.changed = true;
                continue;
            }
            if following.fetching.is_none() && !following.outdated {
                following.fetching = Some(input);
                self.actions.push(Action::Fetch {
                    generation,
                    run: input,
                });
            }
            break;
        }
        // Values of the server which are not current any more.
        if ready {
            let current: BTreeSet<RunId> = following
                .driver
                .engine()
                .node_states()
                .iter()
                .filter_map(|state| match state {
                    NodeState::Done { run, .. } => Some(*run),
                    _ => None,
                })
                .collect();
            let old: Vec<RunId> = following.imported.difference(&current).copied().collect();
            if !old.is_empty() {
                following.imported.retain(|run| current.contains(run));
                self.actions.push(Action::Send {
                    generation,
                    request: Request::Forget { runs: old },
                });
            }
        }
    }

    /// The server's snapshot, with what the browser computes filled in.
    pub fn snapshot(&self, now: f64) -> Snapshot {
        let mut snapshot = self.server.clone();
        let Some(following) = &self.following else {
            return snapshot;
        };
        let engine = following.driver.engine();
        for (i, state) in snapshot.nodes.iter_mut().enumerate() {
            if engine.owns(NodeId(i))
                && let Some(own) = engine.node_states().get(i)
            {
                *state = own.clone();
            }
        }
        snapshot
            .displays
            .extend(engine.displays().iter().map(|(n, d)| (*n, d.clone())));
        // A UI adds the time since it got this snapshot, which is later than when
        // the server's arrived.
        for run in &mut snapshot.running {
            let since = (now - self.received).max(0.0);
            run.elapsed_secs += since;
            run.sent_secs = run.sent_secs.map(|sent| sent + since);
            if let Some(progress) = &mut run.progress {
                progress.remaining_secs = progress.remaining_secs.map(|r| (r - since).max(0.0));
            }
        }
        snapshot
            .running
            .extend(following.driver.running(now).into_iter().map(|mut run| {
                // There is no telling a run in Pyodide.
                run.cancellable = false;
                run.cancelling = false;
                run
            }));
        snapshot
    }

    /// Whether [`Self::snapshot`] changed since the last call.
    pub fn take_changed(&mut self) -> bool {
        std::mem::take(&mut self.changed)
    }

    /// Asks the worker; the answer, or why there is none, comes with
    /// [`Self::take_replies`].
    fn ask(&mut self, asked: Asked) {
        let ready = self
            .following
            .as_mut()
            .filter(|f| f.interpreter == Interpreter::Ready);
        let Some(following) = ready else {
            self.replies.extend(reply_of(asked.fail(GONE)));
            return;
        };
        let generation = following.generation;
        let actions = &mut self.actions;
        let sent = |request| {
            actions.push(Action::Send {
                generation,
                request,
            });
            true
        };
        let failed = following.driver.ask(asked, (), sent);
        self.replies
            .extend(failed.and_then(|(answer, ())| reply_of(answer)));
    }

    /// Asks for rows of a data frame of a browser run.
    pub fn page(&mut self, query: PageQuery) {
        self.ask(Asked::Page(query));
    }

    /// Asks for an image of a browser run.
    pub fn image(&mut self, query: ImageQuery) {
        self.ask(Asked::Image(query));
    }

    /// Asks what an interactive plot of a browser run looks like after what was
    /// done with it.
    pub fn interact(&mut self, query: InteractQuery) {
        self.ask(Asked::Interact(query));
    }

    /// Asks for part of a structured result of a browser run.
    pub fn value(&mut self, query: ValueQuery) {
        self.ask(Asked::Value(query));
    }

    /// What was asked of the workers, answered or failed, in the order of the
    /// answers.
    pub fn take_replies(&mut self) -> Vec<UiReply> {
        std::mem::take(&mut self.replies)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::Place;
    use crate::graph::GraphBuilder;
    use crate::graph::{Binding, Input, ParamId, ParamKey};
    use crate::protocol::Output;
    use crate::state::OpenSession;

    const P: ParamKey = ParamKey::Explicit {
        parameter: ParamId(0),
    };

    /// data(p); in the browser: show(data)
    fn graph() -> Graph {
        let input = |name: &str, binding| Input {
            name: name.into(),
            ty: "int".into(),
            binding,
            default: None,
            choices: None,
            transform: None,
            overrides: Vec::new(),
        };
        let mut g = GraphBuilder::new();
        let p = g.add_parameter("int", None);
        let x = input("x", Binding::Parameter { parameter: p });
        let node = g.add_node("data", None, vec![x], "int").unwrap();
        let data = input("data", Binding::Node { node });
        let show = g.add_node("show", None, vec![data], "int").unwrap();
        g.nodes[show.0].browser = true;
        g.build().unwrap()
    }

    struct Server {
        engine: Engine,
        revision: u64,
        graph_version: u64,
        pyodide: Option<PyodideMode>,
    }

    impl Server {
        fn new() -> Self {
            let mut engine = Engine::new(Place::Server);
            engine.set_graph(graph());
            Self {
                engine,
                revision: 1,
                graph_version: 1,
                pyodide: None,
            }
        }

        /// Computes `data` for a new value; returns its run.
        fn compute(&mut self, value: &str) -> RunId {
            self.engine.set_parameter(P, Some(value.into()));
            let run = self.engine.active().map(|a| a.run).max().unwrap();
            self.engine.done(run, Output::default());
            self.engine.take_requests();
            run
        }

        fn snapshot(&mut self) -> Snapshot {
            self.revision += 1;
            Snapshot {
                revision: self.revision,
                graph_version: self.graph_version,
                graph: self.engine.graph().clone(),
                annotations: Default::default(),
                params: self.engine.params(),
                nodes: self.engine.node_states().to_vec(),
                pyodide: self.pyodide,
                ..Snapshot::default()
            }
        }
    }

    fn loaded() -> Event {
        Event::Loaded {
            preload: Vec::new(),
            imports: Vec::new(),
            graph: graph().to_builder(),
            browser: None,
            sources: Vec::new(),
            jobs: Vec::new(),
        }
    }

    /// Runs and imports sent, and values asked for.
    fn summary(actions: Vec<Action>) -> Vec<String> {
        actions
            .into_iter()
            .map(|action| match action {
                Action::Start { generation } => format!("start {generation}"),
                Action::Stop { generation } => format!("stop {generation}"),
                Action::Prepare => "prepare".into(),
                Action::DropSpare => "drop spare".into(),
                Action::Fetch { run, .. } => format!("fetch {run}"),
                Action::Send { request, .. } => match request {
                    Request::Run { run, .. } => format!("run {}", run - FIRST_BROWSER_RUN),
                    Request::Import { run, .. } => format!("import {run}"),
                    Request::Forget { runs } => format!("forget {runs:?}"),
                    request => format!("{request:?}"),
                },
            })
            .collect()
    }

    fn value() -> Result<DataReply, String> {
        Ok(DataReply::Value("1".into()))
    }

    #[test]
    fn fetches_inputs_and_runs_once_the_worker_is_ready() {
        let mut server = Server::new();
        let mut follower = Follower::default();
        follower.follow(server.snapshot(), 0.0);
        assert_eq!(summary(follower.take_actions(0.0)), ["start 1"]);
        let run = server.compute("1");
        follower.follow(server.snapshot(), 0.0);
        assert!(follower.take_actions(1.0).is_empty()); // still starting
        let shown = follower.snapshot(3.0);
        assert!(matches!(shown.nodes[1], NodeState::Running { .. }));
        assert_eq!(shown.running[0].elapsed_secs, 2.0);

        follower.event(1, Ok(loaded()), 0.0);
        assert_eq!(summary(follower.take_actions(3.0)), ["fetch 0"]);
        assert!(follower.take_actions(3.0).is_empty()); // once
        follower.fetched(1, run, value());
        assert_eq!(summary(follower.take_actions(3.0)), ["import 0", "run 0"]);

        let done = Event::Done {
            run: FIRST_BROWSER_RUN,
            output: Output::default(),
        };
        follower.event(1, Ok(done), 0.0);
        assert!(matches!(
            follower.snapshot(3.0).nodes[1],
            NodeState::Done { .. }
        ));

        // A new value replaces the old one.
        let new = server.compute("2");
        follower.follow(server.snapshot(), 0.0);
        assert_eq!(
            summary(follower.take_actions(4.0)),
            [
                format!("forget [{FIRST_BROWSER_RUN}]"),
                format!("fetch {new}"),
                "forget [0]".into()
            ]
        );
    }

    #[test]
    fn what_browser_nodes_display_is_kept_by_the_browser() {
        let mut server = Server::new();
        let mut follower = Follower::default();
        let run = server.compute("1");
        follower.follow(server.snapshot(), 0.0);
        follower.event(1, Ok(loaded()), 0.0);
        follower.take_actions(0.0);
        follower.fetched(1, run, value());
        follower.take_actions(0.0);
        let done = Event::Done {
            run: FIRST_BROWSER_RUN,
            output: Output::default(),
        };
        follower.event(1, Ok(done), 0.0);

        // The server leaves the node to the browser, which computes it again.
        follower.set_debug(&["show".to_owned()].into());
        let actions = follower.take_actions(1.0);
        let sent: Vec<&Request> = actions
            .iter()
            .filter_map(|a| match a {
                Action::Send { request, .. } => Some(request),
                _ => None,
            })
            .collect();
        let found = sent.iter().find_map(|r| match r {
            Request::Run {
                run,
                debug: Some(tree),
                ..
            } => Some((run, tree)),
            _ => None,
        });
        let Some((run, tree)) = found else {
            panic!("{sent:?}");
        };
        let (run, tree) = (*run, *tree);
        assert!(is_browser_run(tree));
        let shown = crate::protocol::Displayed {
            count: 1,
            text: "x=1".into(),
            ..Default::default()
        };
        follower.event(1, Ok(Event::Debug { run, shown }), 1.0);
        let actions = summary(follower.take_actions(1.0));
        // The worker is told which of its values stands for what is shown.
        assert!(actions[0].starts_with("Alias { run:"), "{actions:?}");
        let displays = follower.snapshot(1.0).displays;
        assert_eq!(displays[&NodeId(1)].shown.text, "x=1");
        assert_eq!(displays[&NodeId(1)].source, tree);
        // What the server computes has none.
        assert!(!displays.contains_key(&NodeId(0)));
    }

    #[test]
    fn queued_runs_with_old_inputs_are_not_started() {
        let mut server = Server::new();
        let mut follower = Follower::default();
        server.compute("1");
        follower.follow(server.snapshot(), 0.0);
        follower.event(1, Ok(loaded()), 0.0);
        assert_eq!(summary(follower.take_actions(0.0)), ["start 1", "fetch 0"]);
        // Gone while asking: wait for the server to say what replaced it.
        follower.fetched(1, 0, Ok(DataReply::Gone));
        assert!(follower.take_actions(0.0).is_empty());
        let new = server.compute("2");
        follower.follow(server.snapshot(), 0.0);
        assert_eq!(
            summary(follower.take_actions(0.0)),
            [format!("fetch {new}")]
        );
        assert_eq!(follower.snapshot(0.0).running.len(), 1);

        // While one runs, newer ones wait, and only the newest runs.
        follower.fetched(1, new, value());
        assert_eq!(summary(follower.take_actions(0.0)), ["import 1", "run 1"]);
        for text in ["3", "4"] {
            server.compute(text);
            follower.follow(server.snapshot(), 0.0);
            follower.take_actions(0.0);
        }
        let running = follower.snapshot(0.0).running;
        // The one which runs keeps the only place, whoever is newer waits for it
        // in the engine, where only the newest will have one.
        assert_eq!(running.iter().filter(|r| r.stale).count(), 1);
        assert_eq!(running.len(), 1);
    }

    #[test]
    fn values_that_cannot_be_sent_fail_the_node() {
        let mut server = Server::new();
        let mut follower = Follower::default();
        let run = server.compute("1");
        follower.follow(server.snapshot(), 0.0);
        follower.event(1, Ok(loaded()), 0.0);
        follower.take_actions(0.0);
        follower.fetched(1, run, Ok(DataReply::Error("no".into())));
        assert!(follower.take_actions(0.0).is_empty());
        let NodeState::Failed { failure } = &follower.snapshot(0.0).nodes[1] else {
            panic!("not failed");
        };
        assert_eq!(failure.message, "input `data`: no");
    }

    #[test]
    fn a_worker_that_cannot_load_fails_the_browser_nodes() {
        let mut server = Server::new();
        let mut follower = Follower::default();
        server.compute("1");
        follower.follow(server.snapshot(), 0.0);
        follower.take_actions(0.0);
        follower.event(1, Err("Traceback\nImportError: nope".into()), 0.0);
        let shown = follower.snapshot(0.0);
        let NodeState::Failed { failure } = &shown.nodes[1] else {
            panic!("not failed");
        };
        assert_eq!(
            failure.message,
            "cannot compute in the browser: ImportError: nope"
        );
        assert!(shown.running.is_empty());
        // The server's nodes are as they were.
        assert!(matches!(shown.nodes[0], NodeState::Done { .. }));

        // Queries have no one to answer them.
        follower.page(PageQuery {
            stored: None,
            run: FIRST_BROWSER_RUN,
            path: Vec::new(),
            sort: None,
            offset: 0,
            limit: 1,
            mark: None,
        });
        assert!(matches!(&follower.take_replies()[0], UiReply::Page(page) if page.rows.is_err()));

        // Another graph gets a new worker, and old events are ignored.
        server.graph_version += 1;
        follower.follow(server.snapshot(), 0.0);
        assert_eq!(summary(follower.take_actions(0.0)), ["stop 1", "start 2"]);
        follower.event(1, Ok(loaded()), 0.0);
        assert!(follower.take_actions(0.0).is_empty());
    }

    #[test]
    fn a_spare_is_prepared_once_a_worker_has_imported() {
        let mut server = Server::new();
        let mut follower = Follower::default();
        server.pyodide = Some(PyodideMode::Two);
        follower.follow(server.snapshot(), 0.0);
        assert_eq!(summary(follower.take_actions(0.0)), ["start 1"]);
        // Also when the sources are wrong: they are likely to be edited.
        let error = "ImportError".into();
        follower.event(1, Ok(Event::LoadError { error }), 0.0);
        assert_eq!(summary(follower.take_actions(0.0)), ["prepare"]);
        // Not when no worker can be had.
        server.graph_version += 1;
        follower.follow(server.snapshot(), 0.0);
        follower.take_actions(0.0);
        follower.event(2, Err("not installed".into()), 0.0);
        assert!(follower.take_actions(0.0).is_empty());

        // Without browser nodes, none is kept.
        let mut snapshot = server.snapshot();
        snapshot.graph_version += 1;
        snapshot.graph = GraphBuilder::new().build().unwrap();
        snapshot.nodes.clear();
        snapshot.params.clear();
        follower.follow(snapshot, 0.0);
        assert_eq!(
            summary(follower.take_actions(0.0)),
            ["stop 2", "drop spare"]
        );
    }

    #[test]
    fn a_spare_is_only_kept_when_wanted() {
        let mut server = Server::new();
        let mut follower = Follower::default();
        follower.follow(server.snapshot(), 0.0);
        follower.take_actions(0.0);
        follower.event(1, Ok(loaded()), 0.0);
        assert!(follower.take_actions(0.0).is_empty());
        // Wanted later: prepared right away, as the worker has imported.
        follower.keep_spare(true);
        follower.keep_spare(true);
        assert_eq!(summary(follower.take_actions(0.0)), ["prepare"]);
        follower.keep_spare(false);
        assert_eq!(summary(follower.take_actions(0.0)), ["drop spare"]);
        // Not dropped with what was asked of the worker before.
        follower.keep_spare(true);
        follower.keep_spare(false);
        server.graph_version += 1;
        follower.follow(server.snapshot(), 0.0);
        assert_eq!(
            summary(follower.take_actions(0.0)),
            ["drop spare", "stop 1", "start 2"]
        );
        // Wanted before the worker has imported: once it has.
        follower.keep_spare(true);
        assert!(follower.take_actions(0.0).is_empty());
        follower.event(2, Ok(loaded()), 0.0);
        assert_eq!(summary(follower.take_actions(0.0)), ["prepare"]);
    }

    #[test]
    fn there_is_no_worker_where_the_server_computes_whatever_is_chosen() {
        let mut server = Server::new();
        let mut follower = Follower::default();
        let mut snapshot = server.snapshot();
        snapshot.pyodide = Some(PyodideMode::Two);
        snapshot.computes_browser_nodes = true;
        follower.follow(snapshot, 0.0);
        assert!(follower.take_actions(0.0).is_empty());
    }

    #[test]
    fn switched_off_there_is_no_worker() {
        let mut server = Server::new();
        let mut follower = Follower::default();
        server.compute("1");
        server.pyodide = Some(PyodideMode::Off);
        follower.follow(server.snapshot(), 0.0);
        assert!(follower.take_actions(0.0).is_empty());
        // What the server says is shown as it is.
        assert_eq!(follower.snapshot(0.0).nodes[1], NodeState::Browser);

        server.pyodide = Some(PyodideMode::One);
        follower.follow(server.snapshot(), 0.0);
        assert_eq!(summary(follower.take_actions(0.0))[0], "start 1");
        server.pyodide = Some(PyodideMode::Off);
        follower.follow(server.snapshot(), 0.0);
        assert_eq!(
            summary(follower.take_actions(0.0)),
            ["stop 1", "drop spare"]
        );
    }

    /// The snapshot showing graph `shown`, with sessions of those `open`.
    fn showing(server: &mut Server, shown: u64, open: &[u64]) -> Snapshot {
        server.graph_version = shown;
        let mut snapshot = server.snapshot();
        snapshot.graph_file = Some(format!("{shown}.py"));
        snapshot.sessions = open
            .iter()
            .map(|&version| OpenSession {
                file: format!("{version}.py"),
                graph_version: version,
            })
            .collect();
        snapshot
    }

    fn logged(message: &str) -> Event {
        Event::Log {
            record: LogRecord {
                message: message.into(),
                ..LogRecord::default()
            },
        }
    }

    fn messages(logs: Option<(bool, Vec<LogRecord>)>) -> (bool, Vec<String>) {
        let (replaced, records) = logs.expect("something new");
        (replaced, records.into_iter().map(|r| r.message).collect())
    }

    #[test]
    fn the_workers_of_other_files_are_kept_with_their_sessions() {
        let mut server = Server::new();
        let mut follower = Follower::default();
        server.compute("1");
        follower.follow(showing(&mut server, 1, &[1]), 0.0);
        follower.take_actions(0.0);
        follower.event(1, Ok(loaded()), 0.0);
        follower.event(1, Ok(logged("one")), 0.0);
        follower.take_actions(0.0);
        follower.fetched(1, 0, value());
        follower.take_actions(0.0);
        let done = Event::Done {
            run: FIRST_BROWSER_RUN,
            output: Output::default(),
        };
        follower.event(1, Ok(done), 0.0);
        assert_eq!(messages(follower.take_logs()), (true, vec!["one".into()]));

        // Another file: the first worker stays.
        follower.follow(showing(&mut server, 2, &[1, 2]), 0.0);
        assert_eq!(summary(follower.take_actions(0.0)), ["start 2"]);
        assert_eq!(messages(follower.take_logs()), (true, vec![]));
        // What it says meanwhile is for later.
        follower.event(1, Ok(logged("meanwhile")), 0.0);
        assert_eq!(follower.take_logs(), None);
        follower.event(2, Ok(loaded()), 0.0);
        assert_eq!(follower.workers(), [("2.py".into(), 2), ("1.py".into(), 1)]);

        // Back: nothing is started, and the result is still there.
        follower.follow(showing(&mut server, 1, &[1, 2]), 0.0);
        let actions = summary(follower.take_actions(0.0));
        assert!(
            !actions.iter().any(|a| a.starts_with("start")),
            "{actions:?}"
        );
        assert!(matches!(
            follower.snapshot(0.0).nodes[1],
            NodeState::Done { .. }
        ));
        assert_eq!(
            messages(follower.take_logs()),
            (true, vec!["one".into(), "meanwhile".into()])
        );

        // Shut down, the other one goes.
        follower.follow(showing(&mut server, 1, &[1]), 0.0);
        assert_eq!(summary(follower.take_actions(0.0)), ["stop 2"]);

        // A reload replaces the worker, keeping the log.
        follower.event(1, Ok(logged("before")), 0.0);
        follower.take_logs();
        let mut reloaded = showing(&mut server, 3, &[3]);
        reloaded.graph_file = Some("1.py".into());
        follower.follow(reloaded, 0.0);
        assert_eq!(summary(follower.take_actions(0.0)), ["stop 1", "start 3"]);
        assert_eq!(follower.take_logs(), None);
    }

    #[test]
    fn a_worker_still_importing_is_not_kept() {
        let mut server = Server::new();
        let mut follower = Follower::default();
        follower.follow(showing(&mut server, 1, &[1]), 0.0);
        follower.take_actions(0.0);
        // The server would give it the sources of the other file.
        follower.follow(showing(&mut server, 2, &[1, 2]), 0.0);
        assert_eq!(summary(follower.take_actions(0.0)), ["stop 1", "start 2"]);
    }

    #[test]
    fn graphs_without_browser_nodes_need_no_worker() {
        let mut follower = Follower::default();
        let mut graph = GraphBuilder::new();
        graph.add_node("a", None, vec![], "int").unwrap();
        let snapshot = Snapshot {
            graph_version: 1,
            graph: graph.build().unwrap(),
            nodes: vec![NodeState::Waiting],
            ..Snapshot::default()
        };
        follower.follow(snapshot, 0.0);
        assert!(follower.take_actions(0.0).is_empty());
        assert_eq!(follower.snapshot(0.0).nodes, [NodeState::Waiting]);
    }

    #[test]
    fn each_browser_keeps_its_own_results() {
        let mut server = Server::new();
        let mut graph = graph().to_builder();
        let storage = crate::graph::Storage {
            cache: true,
            ..Default::default()
        };
        graph.nodes[1].storage = storage;
        let graph = graph.build().unwrap();
        server.engine.set_graph(graph.clone());
        server.engine.take_requests();
        let mut follower = Follower::default();
        let first = server.compute("1");
        follower.follow(server.snapshot(), 0.0);
        let loaded = Event::Loaded {
            preload: Vec::new(),
            imports: Vec::new(),
            graph: graph.to_builder(),
            browser: None,
            sources: Vec::new(),
            jobs: Vec::new(),
        };
        follower.event(1, Ok(loaded), 0.0);
        follower.take_actions(0.0);
        follower.fetched(1, first, value());
        follower.take_actions(0.0);
        let done = |run| Event::Done {
            run: FIRST_BROWSER_RUN + run,
            output: Output::default(),
        };
        follower.event(1, Ok(done(0)), 0.0);

        // Back at an earlier value, while the server still computes for it.
        server.compute("2");
        follower.follow(server.snapshot(), 0.0);
        follower.take_actions(0.0);
        server.engine.set_parameter(P, Some("1".into()));
        follower.follow(server.snapshot(), 0.0);
        let shown = follower.snapshot(0.0);
        assert!(matches!(shown.nodes[0], NodeState::Running { .. }));
        assert!(matches!(
            shown.nodes[1],
            NodeState::Done { run, .. } if run == FIRST_BROWSER_RUN
        ));

        // Recomputing here is not for the server.
        assert!(!follower.recompute(NodeId(0)));
        assert!(follower.recompute(NodeId(1)));
        assert_eq!(follower.snapshot(0.0).nodes[1], NodeState::Pending);
    }
}

//! Computing pyodide nodes in a browser. The server computes the other nodes (see
//! [`Place::Server`]) and every browser runs the pyodide ones on its own, in a
//! Python worker inside Pyodide. A pyodide node can only be bound to pyodide
//! nodes, so data only ever goes from the server to the browser.
//!
//! The [`Follower`] decides what happens: it is told the snapshots of the server,
//! the events of the browser's worker and the values it asked for, and emits
//! [`Action`]s. Like the [`Engine`] it does nothing itself.

use crate::engine::{Engine, NodeState};
use crate::graph::NodeId;
use crate::image::{ImageData, ImageQuery};
use crate::logs::LogRecord;
use crate::protocol::{Arg, BrowserSources, Event, Failure, Request, RunId};
use crate::state::{PyodideMode, Run, Snapshot};
use crate::table::{Page, PageQuery};
use crate::tree::{ValueData, ValueQuery};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeSet, HashMap, VecDeque};

/// Runs of browsers are numbered from here on, and those of servers stay below it.
pub const FIRST_BROWSER_RUN: RunId = 1 << 48;

/// Whether the result of `run` is in the browser.
pub fn is_browser_run(run: RunId) -> bool {
    run >= FIRST_BROWSER_RUN
}

/// What a browser needs to compute pyodide nodes: the answer to `GET /browser`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Bundle {
    /// The graph the sources are of.
    pub graph_version: u64,
    /// The version of the server, which that of the plexure in Pyodide has to be.
    pub version: String,
    /// Or why pyodide nodes cannot be computed.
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

/// What a [`Follower`] wants done.
#[derive(Clone, Debug, PartialEq)]
pub enum Action {
    /// Replace the worker, if there is one, with one which imports the sources of
    /// the server's graph: the spare of [`Action::Prepare`] if there is one, else
    /// a new one. What it says from now on is of this `generation`.
    Start { generation: u64 },
    /// Have a spare worker ready for the next [`Action::Start`], as starting
    /// Python and importing libraries takes long: unless there is one already, a
    /// new one which does that for what the current sources import. Only wanted
    /// with [`PyodideMode::Two`].
    Prepare,
    /// Drop the spare worker, if there is one.
    DropSpare,
    /// There is nothing for a worker to do, nor will there be soon.
    Stop,
    /// Send this to the worker.
    Send(Request),
    /// Ask the server for the result of `run`.
    Fetch { generation: u64, run: RunId },
}

#[derive(Debug, PartialEq)]
enum Interpreter {
    Starting,
    Ready,
    Failed,
}

enum Query {
    Page(PageQuery),
    Image(ImageQuery),
    Value(ValueQuery),
}

/// The state of the browser's computations for one graph.
struct Following {
    engine: Engine,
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
    /// When unfinished runs were started, in seconds.
    started: HashMap<RunId, f64>,
    /// The worker is through importing, successfully or not.
    imported_sources: bool,
}

#[derive(Default)]
pub struct Follower {
    /// The latest snapshot of the server.
    server: Snapshot,
    /// When it arrived, in seconds.
    received: f64,
    /// The session and graph `following` is of, and whether browsers compute.
    key: Option<(u64, u64, bool)>,
    following: Option<Following>,
    /// Numbers workers.
    generation: u64,
    /// Numbers runs; they stay unique across graphs.
    next_run: RunId,
    actions: Vec<Action>,
    /// Queries the worker has not answered, by id.
    queries: HashMap<u64, Query>,
    next_query: u64,
    pages: Vec<Page>,
    images: Vec<ImageData>,
    values: Vec<ValueData>,
    /// What the worker logged, not yet taken.
    logs: Vec<LogRecord>,
    /// [`Self::snapshot`] differs from what it was.
    changed: bool,
    keep_spare: bool,
}

const GONE: &str = "this result is no longer available";

impl Follower {
    /// Takes in what the server says, at `now` seconds.
    pub fn follow(&mut self, snapshot: Snapshot, now: f64) {
        let mode = snapshot.pyodide.unwrap_or_default();
        let off = mode == PyodideMode::Off;
        let key = (snapshot.session, snapshot.graph_version, off);
        let newer = snapshot.revision != self.server.revision;
        self.server = snapshot;
        self.received = now;
        self.changed = true;
        if self.key != Some(key) {
            self.key = Some(key);
            self.restart();
        }
        self.keep_spare(mode == PyodideMode::Two);
        let server = &self.server;
        let Some(following) = &mut self.following else {
            return;
        };
        if newer {
            following.outdated = false;
        }
        following.engine.follow(
            &server.params,
            &server.nodes,
            server.awaiting_restore,
            server.dark.unwrap_or(false),
        );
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

    /// Starts over for another graph.
    fn restart(&mut self) {
        self.drop_queries();
        self.generation += 1;
        let had = self.following.take().is_some();
        let off = self.server.pyodide == Some(PyodideMode::Off);
        if off || !self.server.graph.has_pyodide() {
            if had {
                self.actions.push(Action::Stop);
            }
            return;
        }
        let first_run = self.next_run.max(FIRST_BROWSER_RUN);
        self.following = Some(Following {
            engine: Engine::follower(self.server.graph.clone(), first_run),
            interpreter: Interpreter::Starting,
            queue: VecDeque::new(),
            busy: None,
            imported: BTreeSet::new(),
            refused: HashMap::new(),
            fetching: None,
            outdated: false,
            started: HashMap::new(),
            imported_sources: false,
        });
        // Whatever was asked of the previous worker is moot.
        self.actions.retain(|a| *a == Action::DropSpare);
        self.actions.push(Action::Start {
            generation: self.generation,
        });
    }

    /// Takes in what the worker of `generation` says; `Err` if it cannot be
    /// started or is gone.
    pub fn event(&mut self, generation: u64, event: Result<Event, String>) {
        if generation != self.generation {
            return;
        }
        let Some(following) = &mut self.following else {
            return;
        };
        let event = match event {
            // Changes nothing a snapshot shows.
            Ok(Event::Log { record }) => {
                self.logs.push(record);
                return;
            }
            other => other,
        };
        self.changed = true;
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
                if graph.same_shape(&self.server.graph) {
                    following.interpreter = Interpreter::Ready;
                } else {
                    self.lose("the file defines other nodes in the browser than on the server");
                }
            }
            Ok(Event::LoadError { error }) | Err(error) => self.lose(&error),
            Ok(Event::Done { run, output }) => {
                following.busy = following.busy.filter(|&b| b != run);
                following.started.remove(&run);
                following.engine.done(run, output);
            }
            Ok(Event::Failed { run, failure }) => {
                following.busy = following.busy.filter(|&b| b != run);
                following.started.remove(&run);
                following.engine.failed(run, failure);
            }
            Ok(Event::Page { id, rows }) => {
                if let Some(Query::Page(query)) = self.queries.remove(&id) {
                    self.pages.push(Page { query, rows });
                }
            }
            Ok(Event::Image { id, content }) => {
                if let Some(Query::Image(query)) = self.queries.remove(&id) {
                    self.images.push(ImageData { query, content });
                }
            }
            Ok(Event::Value { id, page }) => {
                if let Some(Query::Value(query)) = self.queries.remove(&id) {
                    self.values.push(ValueData { query, page });
                }
            }
            Ok(Event::Export { .. } | Event::Log { .. }) => {}
        }
    }

    /// What the worker logged since the last call.
    pub fn take_logs(&mut self) -> Vec<LogRecord> {
        std::mem::take(&mut self.logs)
    }

    /// There is no worker (any more): all pyodide nodes fail with `error`.
    fn lose(&mut self, error: &str) {
        self.drop_queries();
        let Some(following) = &mut self.following else {
            return;
        };
        following.interpreter = Interpreter::Failed;
        following.queue.clear();
        following.busy = None;
        following.started.clear();
        // The last line of a traceback says what is wrong.
        let reason = error.trim().lines().next_back().unwrap_or("unknown error");
        following.engine.worker_lost(Failure {
            message: format!("cannot compute in the browser: {reason}"),
            details: error.to_owned(),
        });
    }

    /// Takes in the answer to [`Action::Fetch`]; `Err` if the server could not be
    /// asked.
    pub fn fetched(&mut self, generation: u64, run: RunId, reply: Result<DataReply, String>) {
        if generation != self.generation {
            return;
        }
        let Some(following) = &mut self.following else {
            return;
        };
        following.fetching = None;
        match reply {
            Ok(DataReply::Value(data)) => {
                following.imported.insert(run);
                self.actions
                    .push(Action::Send(Request::Import { run, data }));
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
        std::mem::take(&mut self.actions)
    }

    fn pump(&mut self, now: f64) {
        let Some(following) = &mut self.following else {
            return;
        };
        let ready = following.interpreter == Interpreter::Ready;
        loop {
            for request in following.engine.take_requests() {
                match request {
                    Request::Run { run, .. } => {
                        following.started.insert(run, now);
                        following.queue.push_back(request);
                    }
                    // Without a worker there is nothing to forget.
                    _ if ready => self.actions.push(Action::Send(request)),
                    _ => {}
                }
            }
            self.next_run = following.engine.next_run();
            // Runs whose inputs changed before they started are not started.
            let engine = &mut following.engine;
            let started = &mut following.started;
            let changed = &mut self.changed;
            following.queue.retain(|request| match request {
                Request::Run { run, .. } if engine.is_stale(*run) => {
                    engine.abandon(*run);
                    started.remove(run);
                    *changed = true;
                    false
                }
                _ => true,
            });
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
                if let Some(request) = following.queue.pop_front() {
                    self.actions.push(Action::Send(request));
                }
                break;
            };
            if let Some(error) = following.refused.get(&input) {
                let failure = Failure {
                    message: format!("input `{name}`: {error}"),
                    details: format!("input `{name}` cannot be sent to the browser: {error}"),
                };
                following.queue.pop_front();
                following.started.remove(&run);
                following.engine.failed(run, failure);
                self.changed = true;
                continue;
            }
            if following.fetching.is_none() && !following.outdated {
                following.fetching = Some(input);
                self.actions.push(Action::Fetch {
                    generation: self.generation,
                    run: input,
                });
            }
            break;
        }
        // Values of the server which are not current any more.
        if ready {
            let current: BTreeSet<RunId> = following
                .engine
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
                self.actions
                    .push(Action::Send(Request::Forget { runs: old }));
            }
        }
    }

    /// The server's snapshot, with what the browser computes filled in.
    pub fn snapshot(&self, now: f64) -> Snapshot {
        let mut snapshot = self.server.clone();
        let Some(following) = &self.following else {
            return snapshot;
        };
        let engine = &following.engine;
        for (i, state) in snapshot.nodes.iter_mut().enumerate() {
            if engine.owns(NodeId(i))
                && let Some(own) = engine.node_states().get(i)
            {
                *state = own.clone();
            }
        }
        // A UI adds the time since it got this snapshot, which is later than when
        // the server's arrived.
        for run in &mut snapshot.running {
            run.elapsed_secs += (now - self.received).max(0.0);
        }
        snapshot.running.extend(engine.active().map(|a| Run {
            id: a.run,
            node: a.node,
            elapsed_secs: following
                .started
                .get(&a.run)
                .map_or(0.0, |t| (now - t).max(0.0)),
            stale: a.stale,
        }));
        snapshot
    }

    /// Whether [`Self::snapshot`] changed since the last call.
    pub fn take_changed(&mut self) -> bool {
        std::mem::take(&mut self.changed)
    }

    /// Asks the worker; `None` if there is none to ask.
    fn ask(&mut self, query: Query) -> Option<Query> {
        let ready = self
            .following
            .as_ref()
            .is_some_and(|f| f.interpreter == Interpreter::Ready);
        if !ready {
            return Some(query);
        }
        self.next_query += 1;
        let id = self.next_query;
        let request = match &query {
            Query::Page(query) => Request::Page {
                id,
                query: query.clone(),
            },
            Query::Image(query) => Request::Image {
                id,
                query: query.clone(),
            },
            Query::Value(query) => Request::Value {
                id,
                query: query.clone(),
            },
        };
        self.queries.insert(id, query);
        self.actions.push(Action::Send(request));
        None
    }

    fn fail(&mut self, query: Query) {
        match query {
            Query::Page(query) => self.pages.push(Page {
                query,
                rows: Err(GONE.into()),
            }),
            Query::Image(query) => self.images.push(ImageData {
                query,
                content: Err(GONE.into()),
            }),
            Query::Value(query) => self.values.push(ValueData {
                query,
                page: Err(GONE.into()),
            }),
        }
    }

    fn drop_queries(&mut self) {
        let queries: Vec<Query> = self.queries.drain().map(|(_, q)| q).collect();
        for query in queries {
            self.fail(query);
        }
    }

    /// Asks for rows of a data frame of a browser run.
    pub fn page(&mut self, query: PageQuery) {
        if let Some(query) = self.ask(Query::Page(query)) {
            self.fail(query);
        }
    }

    /// Asks for an image of a browser run.
    pub fn image(&mut self, query: ImageQuery) {
        if let Some(query) = self.ask(Query::Image(query)) {
            self.fail(query);
        }
    }

    /// Asks for part of a structured result of a browser run.
    pub fn value(&mut self, query: ValueQuery) {
        if let Some(query) = self.ask(Query::Value(query)) {
            self.fail(query);
        }
    }

    pub fn take_pages(&mut self) -> Vec<Page> {
        std::mem::take(&mut self.pages)
    }

    pub fn take_images(&mut self) -> Vec<ImageData> {
        std::mem::take(&mut self.images)
    }

    pub fn take_values(&mut self) -> Vec<ValueData> {
        std::mem::take(&mut self.values)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::Place;
    use crate::graph::{Binding, Graph, Input, ParamId, ParamKey};
    use crate::protocol::Output;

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
        };
        let mut g = Graph::new();
        let p = g.add_parameter("int", None);
        let x = input("x", Binding::Parameter { parameter: p });
        let node = g.add_node("data", None, vec![x], "int").unwrap();
        let data = input("data", Binding::Node { node });
        let show = g.add_node("show", None, vec![data], "int").unwrap();
        g.set_pyodide(show).unwrap();
        g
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
                params: self.engine.params(),
                nodes: self.engine.node_states().to_vec(),
                pyodide: self.pyodide,
                ..Snapshot::default()
            }
        }
    }

    fn loaded() -> Event {
        Event::Loaded {
            graph: graph(),
            browser: None,
        }
    }

    /// Runs and imports sent, and values asked for.
    fn summary(actions: Vec<Action>) -> Vec<String> {
        actions
            .into_iter()
            .map(|action| match action {
                Action::Start { generation } => format!("start {generation}"),
                Action::Stop => "stop".into(),
                Action::Prepare => "prepare".into(),
                Action::DropSpare => "drop spare".into(),
                Action::Fetch { run, .. } => format!("fetch {run}"),
                Action::Send(Request::Run { run, .. }) => {
                    format!("run {}", run - FIRST_BROWSER_RUN)
                }
                Action::Send(Request::Import { run, .. }) => format!("import {run}"),
                Action::Send(Request::Forget { runs }) => format!("forget {runs:?}"),
                Action::Send(request) => format!("{request:?}"),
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

        follower.event(1, Ok(loaded()));
        assert_eq!(summary(follower.take_actions(3.0)), ["fetch 0"]);
        assert!(follower.take_actions(3.0).is_empty()); // once
        follower.fetched(1, run, value());
        assert_eq!(summary(follower.take_actions(3.0)), ["import 0", "run 0"]);

        let done = Event::Done {
            run: FIRST_BROWSER_RUN,
            output: Output::default(),
        };
        follower.event(1, Ok(done));
        assert!(matches!(follower.snapshot(3.0).nodes[1], NodeState::Done { .. }));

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
    fn queued_runs_with_old_inputs_are_not_started() {
        let mut server = Server::new();
        let mut follower = Follower::default();
        server.compute("1");
        follower.follow(server.snapshot(), 0.0);
        follower.event(1, Ok(loaded()));
        assert_eq!(summary(follower.take_actions(0.0)), ["start 1", "fetch 0"]);
        // Gone while asking: wait for the server to say what replaced it.
        follower.fetched(1, 0, Ok(DataReply::Gone));
        assert!(follower.take_actions(0.0).is_empty());
        let new = server.compute("2");
        follower.follow(server.snapshot(), 0.0);
        assert_eq!(summary(follower.take_actions(0.0)), [format!("fetch {new}")]);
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
        assert_eq!(running.iter().filter(|r| r.stale).count(), 1);
        assert_eq!(running.len(), 2);
    }

    #[test]
    fn values_that_cannot_be_sent_fail_the_node() {
        let mut server = Server::new();
        let mut follower = Follower::default();
        let run = server.compute("1");
        follower.follow(server.snapshot(), 0.0);
        follower.event(1, Ok(loaded()));
        follower.take_actions(0.0);
        follower.fetched(1, run, Ok(DataReply::Error("no".into())));
        assert!(follower.take_actions(0.0).is_empty());
        let NodeState::Failed { failure } = &follower.snapshot(0.0).nodes[1] else {
            panic!("not failed");
        };
        assert_eq!(failure.message, "input `data`: no");
    }

    #[test]
    fn a_worker_that_cannot_load_fails_the_pyodide_nodes() {
        let mut server = Server::new();
        let mut follower = Follower::default();
        server.compute("1");
        follower.follow(server.snapshot(), 0.0);
        follower.take_actions(0.0);
        follower.event(1, Err("Traceback\nImportError: nope".into()));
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
            run: FIRST_BROWSER_RUN,
            path: Vec::new(),
            sort: None,
            offset: 0,
            limit: 1,
        });
        assert!(follower.take_pages()[0].rows.is_err());

        // Another graph gets a new worker, and old events are ignored.
        server.graph_version += 1;
        follower.follow(server.snapshot(), 0.0);
        assert_eq!(summary(follower.take_actions(0.0)), ["start 2"]);
        follower.event(1, Ok(loaded()));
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
        follower.event(1, Ok(Event::LoadError { error }));
        assert_eq!(summary(follower.take_actions(0.0)), ["prepare"]);
        // Not when no worker can be had.
        server.graph_version += 1;
        follower.follow(server.snapshot(), 0.0);
        follower.take_actions(0.0);
        follower.event(2, Err("not installed".into()));
        assert!(follower.take_actions(0.0).is_empty());

        // Without pyodide nodes, none is kept.
        let mut snapshot = server.snapshot();
        snapshot.graph_version += 1;
        snapshot.graph = Graph::new();
        snapshot.nodes.clear();
        snapshot.params.clear();
        follower.follow(snapshot, 0.0);
        assert_eq!(summary(follower.take_actions(0.0)), ["stop"]);
    }

    #[test]
    fn a_spare_is_only_kept_when_wanted() {
        let mut server = Server::new();
        let mut follower = Follower::default();
        follower.follow(server.snapshot(), 0.0);
        follower.take_actions(0.0);
        follower.event(1, Ok(loaded()));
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
            ["drop spare", "start 2"]
        );
        // Wanted before the worker has imported: once it has.
        follower.keep_spare(true);
        assert!(follower.take_actions(0.0).is_empty());
        follower.event(2, Ok(loaded()));
        assert_eq!(summary(follower.take_actions(0.0)), ["prepare"]);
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
        assert_eq!(summary(follower.take_actions(0.0))[0], "start 2");
        server.pyodide = Some(PyodideMode::Off);
        follower.follow(server.snapshot(), 0.0);
        assert_eq!(summary(follower.take_actions(0.0)), ["stop"]);
    }

    #[test]
    fn graphs_without_pyodide_nodes_need_no_worker() {
        let mut follower = Follower::default();
        let mut graph = Graph::new();
        graph.add_node("a", None, vec![], "int").unwrap();
        let snapshot = Snapshot {
            graph_version: 1,
            graph,
            nodes: vec![NodeState::Waiting],
            ..Snapshot::default()
        };
        follower.follow(snapshot, 0.0);
        assert!(follower.take_actions(0.0).is_empty());
        assert_eq!(follower.snapshot(0.0).nodes, [NodeState::Waiting]);
    }
}

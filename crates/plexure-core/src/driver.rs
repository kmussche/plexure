//! Connecting an [`Engine`] to one worker of the protocol, for whoever drives
//! it: the session of the server (with a process) or the follower of a browser
//! (with a Pyodide worker). Pure, like both: the caller sends the requests and
//! delivers the answers.
//!
//! The driver keeps what is about the worker's side of the engine: when runs
//! started, the queries still waiting for an answer, and what `str()` says of
//! the records of metadata tables. Loading, logs and a worker's exit are for the
//! caller, who handles them differently ([`Handled::Unhandled`]).
//!
//! `T` is what the caller needs to deliver an answer: for the session a callback,
//! for the follower `()`. Time is the caller's own clock in seconds; the driver
//! only takes differences.

use crate::annotations::{Describe, NodeAnnotations};
use crate::browser::DataReply;
use crate::engine::{ContextId, Engine};
use crate::graph::NodeId;
use crate::history::{RunContext, RunRecord};
use crate::image::{ImageData, ImageQuery};
use crate::interact::{FrameData, InteractQuery};
use crate::lanes::{Lane, Lanes, Routed};
use crate::plugin::{PluginData, PluginQuery, PluginReply};
use crate::protocol::{Event, Failure, Request, RunId};
use crate::select::RowQuery;
use crate::state::Run;
use crate::table::{Page, PageQuery};
use crate::tree::{ValueData, ValueQuery};
use serde_json::Value as Json;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

/// What a worker is asked for the caller.
#[derive(Clone, Debug, PartialEq)]
pub enum Asked {
    Page(PageQuery),
    Image(ImageQuery),
    Interact(InteractQuery),
    Value(ValueQuery),
    Plugin(PluginQuery),
    /// What a plugin says of one file, one of those it keeps: only its payload
    /// is answered.
    PluginFile(PluginQuery),
    /// The encoded result of a run, for a browser.
    Export(RunId),
}

/// What the worker answered, or why there is no answer.
#[derive(Clone, Debug, PartialEq)]
pub enum Answer {
    Page(Page),
    Image(ImageData),
    Frame(FrameData),
    Value(ValueData),
    Plugin(PluginData),
    PluginFile(Result<Json, String>),
    Export(DataReply),
}

impl Asked {
    fn request(&self, id: u64) -> Request {
        match self {
            Self::Page(query) => Request::Page {
                id,
                query: query.clone(),
            },
            Self::Image(query) => Request::Image {
                id,
                query: query.clone(),
            },
            Self::Interact(query) => Request::Interact {
                id,
                query: query.clone(),
            },
            Self::Value(query) => Request::Value {
                id,
                query: query.clone(),
            },
            Self::Plugin(query) | Self::PluginFile(query) => Request::Plugin {
                id,
                plugin: query.plugin.clone(),
                what: query.op.clone(),
                payload: query.payload.clone(),
            },
            Self::Export(run) => Request::Export { id, run: *run },
        }
    }

    /// The answer that there is no data, and why.
    pub fn fail(self, error: &str) -> Answer {
        match self {
            Self::Page(query) => Answer::Page(Page {
                query,
                rows: Err(error.into()),
                marked: None,
                outdated: Vec::new(),
            }),
            Self::Image(query) => Answer::Image(ImageData {
                query,
                content: Err(error.into()),
            }),
            Self::Interact(query) => Answer::Frame(FrameData::new(&query, Err(error.into()))),
            Self::Value(query) => Answer::Value(ValueData {
                query,
                page: Err(error.into()),
            }),
            Self::Plugin(query) => Answer::Plugin(PluginData {
                query,
                reply: PluginReply::failed(error),
            }),
            Self::PluginFile(_) => Answer::PluginFile(Err(error.into())),
            Self::Export(_) => Answer::Export(DataReply::Gone),
        }
    }
}

/// What a context is to a client which made it itself, or is the root (the
/// main context of the engine, `main`).
fn own_context(main: ContextId, context: ContextId) -> RunContext {
    match context {
        context if context == main => RunContext::Root,
        context => RunContext::Own(context),
    }
}

/// A query which awaits its answer.
enum Pending<T> {
    Asked(Asked, T),
    /// A row which was selected in a context: the engine selects it there once
    /// the worker says its values.
    Row(RowQuery, ContextId),
    /// What `str()` says of records of a table.
    Describe(usize, Vec<Describe>),
}

/// What the driver made of an event.
#[derive(Debug)]
pub enum Handled<T> {
    /// The engine changed: tell everyone.
    Changed,
    /// An answer to deliver, for the token it was asked with. `changed` if the
    /// engine changed too (a plot whose callbacks set parameters).
    Answer {
        answer: Answer,
        token: T,
        changed: bool,
    },
    /// Nothing changed: an answer nobody waits for any more, or an event which
    /// says nothing new.
    Nothing,
    /// Not the driver's: `Loaded`, `LoadError` and `Log`.
    Unhandled(Event),
}

/// How often, in seconds, a worker is asked which runs it has while some are
/// underway (see [`Request::Underway`]).
pub const UNDERWAY_EVERY: f64 = 5.0;

/// How many questions about the runs of a worker may be unanswered: the oldest
/// is given up. A worker which does not answer is not one to be told apart from
/// one which is busy, which is for the user to see.
const ASKED_AT_MOST: usize = 8;

mod diagnose;

/// An engine and the run times, queries and record texts of its worker.
pub struct Driver<T> {
    engine: Engine,
    /// When the runs which have not been taken by [`Self::ended`] started.
    started: HashMap<RunId, f64>,
    /// The runs which were sent to the worker and are still underway in the
    /// engine, also those which only take a result from the database.
    sent: BTreeSet<RunId>,
    /// The caller keeps runs back and says when it sends them
    /// ([`Self::sent_now`]), as a browser does: one at a time.
    queues: bool,
    /// The time of the last call of [`Self::take_requests`].
    clock: f64,
    /// The questions about the runs of the worker which are not answered, by
    /// id, with the runs which had been sent before it.
    asked: BTreeMap<u64, Vec<RunId>>,
    /// When the worker was asked last.
    asked_at: Option<f64>,
    queries: HashMap<u64, Pending<T>>,
    /// Which worker each query was sent to.
    query_lanes: HashMap<u64, Lane>,
    next_query: u64,
    /// What `str()` of the instance of each record says, by table and the key of
    /// [`Describe`]; empty if the worker could not tell.
    texts: HashMap<(usize, String), String>,
    /// What the worker was asked, which is not answered yet or is.
    described: HashSet<(usize, String)>,
    /// Which worker of the file has what, if nodes name workers.
    lanes: Lanes,
    /// What is to be sent besides what the engine asks next.
    outbox: Vec<(Lane, Request)>,
    /// The last messages to and from the worker, for [`Self::diagnose`].
    trace: diagnose::Trace,
}

impl<T: std::fmt::Debug> std::fmt::Debug for Driver<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Driver")
            .field("queries", &self.queries.len())
            .finish_non_exhaustive()
    }
}

impl<T> Default for Driver<T> {
    fn default() -> Self {
        Self::new(Engine::default())
    }
}

impl<T> Driver<T> {
    pub fn new(engine: Engine) -> Self {
        Self {
            engine,
            started: HashMap::new(),
            sent: BTreeSet::new(),
            queues: false,
            clock: 0.0,
            asked: BTreeMap::new(),
            asked_at: None,
            queries: HashMap::new(),
            query_lanes: HashMap::new(),
            next_query: 0,
            texts: HashMap::new(),
            described: HashSet::new(),
            lanes: Lanes::default(),
            outbox: Vec::new(),
            trace: diagnose::Trace::default(),
        }
    }

    /// A driver whose caller does not send the runs it takes at once, but says
    /// when it does ([`Self::sent_now`]): until it does, the worker is not
    /// expected to know them.
    pub fn queuing(engine: Engine) -> Self {
        Self {
            queues: true,
            ..Self::new(engine)
        }
    }

    /// The caller sends `run` to the worker now, see [`Self::queuing`].
    pub fn sent_now(&mut self, run: RunId) {
        // The first of a time of work is no reason to ask at once.
        if self.sent.is_empty()
            && self
                .asked_at
                .is_none_or(|at| at + UNDERWAY_EVERY < self.clock)
        {
            self.asked_at = Some(self.clock);
        }
        self.sent.insert(run);
    }

    pub fn engine(&self) -> &Engine {
        &self.engine
    }

    pub fn engine_mut(&mut self) -> &mut Engine {
        &mut self.engine
    }

    /// What the worker is to be sent now, see [`Self::take_routed`]: for a
    /// caller with one worker.
    pub fn take_requests(&mut self, now: f64) -> Vec<Request> {
        self.take_routed(now).into_iter().map(|(_, r)| r).collect()
    }

    /// What the workers are to be sent now, each request with the worker it is
    /// for; notes when runs start (`now`). Now and then, while runs are
    /// underway, the workers are asked which they have: see
    /// [`Event::Underway`].
    pub fn take_routed(&mut self, now: f64) -> Vec<(Lane, Request)> {
        self.clock = now;
        let mut send = std::mem::take(&mut self.outbox);
        loop {
            let requests = self.engine.take_requests();
            if requests.is_empty() {
                break;
            }
            for request in &requests {
                if let Request::Run { run, .. } = request {
                    self.started.insert(*run, now);
                }
            }
            let graph = self.engine.graph();
            let next = &mut self.next_query;
            let routed = self.lanes.route(
                requests,
                |node| graph.node(NodeId(node)).and_then(|n| n.worker.clone()),
                || {
                    *next += 1;
                    *next
                },
            );
            self.apply_routed(routed, &mut send);
        }
        for (_, request) in &send {
            match request {
                Request::Run { run, .. } if !self.queues => self.sent_now(*run),
                Request::Load { run, .. } => self.sent_now(*run),
                _ => {}
            }
        }
        // What ended is no longer to be found by anyone.
        let underway: BTreeSet<RunId> = self.engine.underway().into_iter().collect();
        self.sent.retain(|run| underway.contains(run));
        send.extend(self.ask_underway(now));
        for (_, request) in &send {
            self.trace.sent(now, request);
        }
        send
    }

    /// Takes what is to be sent, and tells the engine of the runs which are
    /// not.
    fn apply_routed(&mut self, routed: Routed, send: &mut Vec<(Lane, Request)>) {
        send.extend(routed.send);
        for run in routed.cancelled {
            self.engine.cancelled(run);
        }
        for (run, message) in routed.failed {
            let details = message.clone();
            self.engine.failed(
                run,
                Failure {
                    message,
                    details,
                    ..Default::default()
                },
            );
        }
    }

    /// The worker `name` of the file is gone, with all it had: what it was
    /// computing and what it kept fails, with `failure`. Returns the queries to
    /// it which are not answered, with the answer that there is none.
    pub fn worker_lost(&mut self, name: &str, failure: Failure) -> Vec<(Answer, T)> {
        let lane = Some(name.to_owned());
        let mut ids: Vec<u64> = (self.query_lanes.iter())
            .filter(|(_, of)| **of == lane)
            .map(|(&id, _)| id)
            .collect();
        ids.sort_unstable();
        let mut failed = Vec::new();
        for id in ids {
            if let Some(Pending::Asked(asked, token)) = self.answered(id) {
                failed.push((asked.fail(&failure.message), token));
            }
        }
        self.outbox.retain(|(of, _)| *of != lane);
        self.engine.named_worker_lost(name, failure);
        let routed = self.lanes.lost(&lane);
        let mut send = Vec::new();
        self.apply_routed(routed, &mut send);
        self.outbox.append(&mut send);
        failed
    }

    /// The workers are given up, as another graph replaces theirs.
    pub fn reset_workers(&mut self) {
        self.lanes = Lanes::default();
        self.outbox.clear();
    }

    /// The worker which is asked for `asked`: the one which has what it is
    /// about. A plugin's question says that with a `run` in its payload.
    pub fn lane_of(&self, asked: &Asked) -> Lane {
        let run = match asked {
            Asked::Page(query) => Some(query.run),
            Asked::Image(query) => Some(query.run),
            Asked::Interact(query) => Some(query.run),
            Asked::Value(query) => Some(query.run),
            Asked::Export(run) => Some(*run),
            Asked::Plugin(query) | Asked::PluginFile(query) => {
                query.payload.get("run").and_then(Json::as_u64)
            }
        };
        run.and_then(|run| self.lanes.of(run))
    }

    /// The worker which has the result of `run`.
    pub fn lane_of_run(&self, run: RunId) -> Lane {
        self.lanes.of(run)
    }

    /// The questions to send, if it is time to ask the workers which runs they
    /// have.
    fn ask_underway(&mut self, now: f64) -> Vec<(Lane, Request)> {
        if self.sent.is_empty() || self.asked_at.is_some_and(|at| now - at < UNDERWAY_EVERY) {
            return Vec::new();
        }
        let mut by_lane: BTreeMap<Lane, Vec<RunId>> = BTreeMap::new();
        for &run in &self.sent {
            by_lane.entry(self.lanes.of(run)).or_default().push(run);
        }
        self.asked_at = Some(now);
        let lanes = by_lane.len();
        let mut questions = Vec::new();
        for (lane, sent) in by_lane {
            let id = self.next_id();
            self.asked.insert(id, sent);
            questions.push((lane, Request::Underway { id }));
        }
        while self.asked.len() > ASKED_AT_MOST * lanes {
            self.asked.pop_first();
        }
        questions
    }

    /// The worker says which runs it has: those which were sent to it before it
    /// was asked, and are not among them, are lost.
    fn underway(&mut self, id: u64, has: &[RunId]) -> Handled<T> {
        let Some(sent) = self.asked.remove(&id) else {
            return Handled::Nothing;
        };
        let has: BTreeSet<RunId> = has.iter().copied().collect();
        let underway: BTreeSet<RunId> = self.engine.underway().into_iter().collect();
        let mut found = false;
        for run in sent {
            if underway.contains(&run) && !has.contains(&run) {
                self.engine.lost(run);
                self.sent.remove(&run);
                found = true;
            }
        }
        match found {
            true => Handled::Changed,
            false => Handled::Nothing,
        }
    }

    /// A run which is not sent after all.
    pub fn abandon(&mut self, run: RunId) {
        self.engine.abandon(run);
        self.started.remove(&run);
    }

    fn next_id(&mut self) -> u64 {
        self.next_query += 1;
        self.next_query
    }

    /// Like [`Self::ask`], of the worker of `lane` rather than of the one which
    /// has what `asked` is about: of each in turn, say.
    pub fn ask_of(
        &mut self,
        lane: Lane,
        asked: Asked,
        token: T,
        send: impl FnOnce(Request) -> bool,
    ) -> Option<(Answer, T)> {
        let id = self.next_id();
        let request = asked.request(id);
        self.trace.sent(self.clock, &request);
        if send(request) {
            self.queries.insert(id, Pending::Asked(asked, token));
            self.query_lanes.insert(id, lane);
            None
        } else {
            Some((asked.fail("the Python worker is not running"), token))
        }
    }

    /// Asks the worker. `send` delivers the request and says whether it could; if
    /// not, the answer that there is none is returned for the caller to deliver
    /// at once.
    pub fn ask(
        &mut self,
        asked: Asked,
        token: T,
        send: impl FnOnce(Request) -> bool,
    ) -> Option<(Answer, T)> {
        let lane = self.lane_of(&asked);
        self.ask_of(lane, asked, token, send)
    }

    /// Asks for the selected row, whose values the engine then sets.
    pub fn ask_row(
        &mut self,
        query: RowQuery,
        columns: Vec<String>,
        send: impl FnOnce(Request) -> bool,
    ) {
        let main = self.engine.main();
        self.ask_row_in(query, main, columns, send);
    }

    /// Like [`Self::ask_row`], setting the values in `context`.
    pub fn ask_row_in(
        &mut self,
        query: RowQuery,
        context: ContextId,
        columns: Vec<String>,
        send: impl FnOnce(Request) -> bool,
    ) {
        let id = self.next_id();
        let request = Request::Row {
            id,
            query: query.clone(),
            columns,
        };
        if send(request) {
            let lane = self.lanes.of(query.run);
            self.queries.insert(id, Pending::Row(query, context));
            self.query_lanes.insert(id, lane);
        }
    }

    /// The records of the nodes, with what the worker said of them so far.
    pub fn annotation_views(&self) -> BTreeMap<NodeId, NodeAnnotations> {
        self.with_texts(self.engine.annotation_views())
    }

    /// Likewise, for the key values of `context`.
    pub fn annotation_views_in(&self, context: ContextId) -> BTreeMap<NodeId, NodeAnnotations> {
        self.with_texts(self.engine.annotation_views_in(context))
    }

    fn with_texts(
        &self,
        mut views: BTreeMap<NodeId, NodeAnnotations>,
    ) -> BTreeMap<NodeId, NodeAnnotations> {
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

    /// The records which the worker was not asked about, per table.
    fn undescribed(&mut self) -> Vec<(usize, Vec<Describe>)> {
        let mut wanted: BTreeMap<usize, Vec<_>> = BTreeMap::new();
        // Of the key values of every context: tabs show those of their own.
        let views = (self.engine.context_ids().into_iter())
            .flat_map(|context| self.engine.annotation_views_in(context));
        for (node, view) in views {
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

    /// Asks what `str()` says of the records which were not asked about. A record
    /// whose request cannot be sent is listed without text.
    pub fn describe_records(&mut self, mut send: impl FnMut(Request) -> bool) {
        for (table, items) in self.undescribed() {
            let id = self.next_id();
            let request = Request::Describe {
                id,
                table,
                items: items.clone(),
            };
            if send(request) {
                self.queries.insert(id, Pending::Describe(table, items));
            } else {
                for item in items {
                    self.texts.insert((table, item.key), String::new());
                }
            }
        }
    }

    /// Every query which waits fails with `error`: the worker is gone or replaced.
    pub fn drop_queries(&mut self, error: &str) -> Vec<(Answer, T)> {
        let mut ids: Vec<u64> = self.queries.keys().copied().collect();
        ids.sort_unstable();
        self.query_lanes.clear();
        let mut failed = Vec::new();
        for id in ids {
            // Nothing gets selected by a row which is not answered, and records are
            // listed without text.
            if let Some(Pending::Asked(asked, token)) = self.queries.remove(&id) {
                failed.push((asked.fail(error), token));
            }
        }
        failed
    }

    /// The runs which ended since the last call, as of `now`. `started`, the time
    /// of day, is left empty.
    pub fn ended(&mut self, now: f64) -> Vec<RunRecord> {
        let main = self.engine.main();
        self.ended_marked(now, |_| None, |context| own_context(main, context))
    }

    /// Like [`Self::ended`], with what `job` says the context which
    /// started each was for, and what `context` makes of it for the client.
    pub fn ended_marked(
        &mut self,
        now: f64,
        job: impl Fn(ContextId) -> Option<String>,
        context: impl Fn(ContextId) -> RunContext,
    ) -> Vec<RunRecord> {
        let ended = self.engine.take_ended().into_iter();
        ended
            .filter_map(|ended| {
                // Nothing to say about what never started.
                let started = self.started.remove(&ended.run)?;
                Some(RunRecord {
                    node: ended.node,
                    params: ended.params,
                    started_ms: 0,
                    duration_secs: (now - started).max(0.0),
                    outcome: ended.outcome,
                    job: job(ended.context),
                    context: context(ended.context),
                    hidden: ended.hidden,
                    worker: ended.worker,
                })
            })
            .collect()
    }

    /// The runs underway, as of `now`, for [`crate::Snapshot::running`]. `started`,
    /// the time of day, is left empty.
    pub fn running(&self, now: f64) -> Vec<Run> {
        let main = self.engine.main();
        self.running_marked(now, |_| None, |context| own_context(main, context))
    }

    /// Like [`Self::running`], with what `job` says the context which
    /// started each is for, and what `context` makes of it for the client.
    pub fn running_marked(
        &self,
        now: f64,
        job: impl Fn(ContextId) -> Option<String>,
        context: impl Fn(ContextId) -> RunContext,
    ) -> Vec<Run> {
        self.engine
            .active()
            .map(|a| {
                let started = self.started.get(&a.run);
                let elapsed_secs = started.map_or(0.0, |t| (now - t).max(0.0));
                Run {
                    id: a.run,
                    node: a.node,
                    elapsed_secs,
                    stale: a.stale,
                    cancellable: self.engine.is_cancellable(a.run),
                    cancelling: a.cancelling,
                    progress: a.progress.map(|p| p.progress(elapsed_secs)),
                    params: a.params.clone(),
                    started_ms: 0,
                    job: job(a.context),
                    context: context(a.context),
                    hidden: a.hidden,
                    worker: a.worker,
                    sent_secs: started.map(|_| elapsed_secs),
                }
            })
            .collect()
    }

    /// The answer to query `id`, if it is asked for still.
    fn answered(&mut self, id: u64) -> Option<Pending<T>> {
        self.query_lanes.remove(&id);
        self.queries.remove(&id)
    }

    fn answer(asked: Option<Pending<T>>, make: impl FnOnce(Asked) -> Option<Answer>) -> Handled<T> {
        let Some(Pending::Asked(asked, token)) = asked else {
            return Handled::Nothing;
        };
        match make(asked) {
            Some(answer) => Handled::Answer {
                answer,
                token,
                changed: false,
            },
            None => Handled::Nothing,
        }
    }

    /// Takes in what the worker said, at `now`.
    pub fn event(&mut self, event: Event, now: f64) -> Handled<T> {
        self.trace.got(now, &event);
        match event {
            Event::Done { run, output } => {
                self.engine.done(run, output);
                Handled::Changed
            }
            Event::Failed { run, failure } => {
                self.engine.failed(run, failure);
                Handled::Changed
            }
            Event::Cancelled { run } => {
                self.engine.cancelled(run);
                Handled::Changed
            }
            Event::Underway { id, runs } => self.underway(id, &runs),
            Event::Debug { run, shown } => {
                self.engine.displayed(run, shown);
                Handled::Changed
            }
            Event::Progress { run, n, total } => {
                let Some(started) = self.started.get(&run) else {
                    return Handled::Nothing;
                };
                let at = (now - started).max(0.0);
                self.engine.progress(run, n, total, at);
                Handled::Changed
            }
            Event::Described { id, texts } => {
                let Some(Pending::Describe(table, items)) = self.answered(id) else {
                    return Handled::Nothing;
                };
                let texts = texts.unwrap_or_default();
                for (i, item) in items.into_iter().enumerate() {
                    let text = texts.get(i).cloned().unwrap_or_default();
                    self.texts.insert((table, item.key), text);
                }
                Handled::Changed
            }
            Event::Row { id, row } => {
                let (Some(Pending::Row(query, context)), Ok(row)) = (self.answered(id), row) else {
                    return Handled::Nothing;
                };
                self.engine
                    .select_row_in(context, query.table, query.run, row);
                Handled::Changed
            }
            Event::Export { id, data } if !self.queries.contains_key(&id) => {
                // A result on its way to another worker, or nothing.
                match self.lanes.exported(id, &data) {
                    Some(routed) => {
                        let mut send = Vec::new();
                        self.apply_routed(routed, &mut send);
                        for (_, request) in &send {
                            if let Request::Run { run, .. } = request
                                && !self.queues
                            {
                                self.sent_now(*run);
                            }
                        }
                        self.outbox.append(&mut send);
                        Handled::Changed
                    }
                    None => Handled::Nothing,
                }
            }
            Event::Export { id, data } => Self::answer(self.answered(id), |asked| {
                matches!(asked, Asked::Export(_)).then(|| {
                    Answer::Export(match data {
                        Ok(data) => DataReply::Value(data),
                        Err(error) => DataReply::Error(error),
                    })
                })
            }),
            Event::Page { id, rows, marked } => Self::answer(self.answered(id), |asked| {
                let Asked::Page(query) = asked else {
                    return None;
                };
                Some(Answer::Page(Page {
                    query,
                    rows,
                    marked,
                    outdated: Vec::new(),
                }))
            }),
            Event::Image { id, content } => Self::answer(self.answered(id), |asked| {
                let Asked::Image(query) = asked else {
                    return None;
                };
                Some(Answer::Image(ImageData { query, content }))
            }),
            Event::Value { id, page } => Self::answer(self.answered(id), |asked| {
                let Asked::Value(query) = asked else {
                    return None;
                };
                Some(Answer::Value(ValueData { query, page }))
            }),
            Event::Plugin {
                id, content, data, ..
            } => Self::answer(self.answered(id), |asked| match asked {
                Asked::Plugin(query) => Some(Answer::Plugin(PluginData {
                    query,
                    reply: PluginReply { content, data },
                })),
                Asked::PluginFile(_) => Some(Answer::PluginFile(content)),
                _ => None,
            }),
            Event::Frame {
                id, mut content, ..
            } => {
                let Some(Pending::Asked(Asked::Interact(query), token)) = self.answered(id) else {
                    return Handled::Nothing;
                };
                // What callbacks set is for the engine, not the UI. A browser never
                // has any (a browser node cannot have a setter), and the engine
                // takes nothing from an empty set.
                let set = content
                    .as_mut()
                    .map(|frame| std::mem::take(&mut frame.set))
                    .unwrap_or_default();
                let changed = !set.is_empty();
                let answer = Answer::Frame(FrameData::new(&query, content));
                // In the context the plot is shown in.
                self.engine.set_by_plot_in(query.context, query.run, set);
                Handled::Answer {
                    answer,
                    token,
                    changed,
                }
            }
            Event::NotAdopted { run, .. } => {
                self.engine.not_taken_over(run);
                Handled::Changed
            }
            other @ (Event::Loaded { .. }
            | Event::LoadError { .. }
            | Event::Log { .. }
            | Event::Diagnosed { .. }) => {
                Handled::Unhandled(other)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::Place;
    use crate::graph::{Binding, Graph, GraphBuilder, Input, ParamId, ParamKey};
    use crate::protocol::{Failure, Output};
    use crate::select::{CellValue, PickedRow, TableRef};
    use crate::state::Snapshot;

    const P: ParamKey = ParamKey::Explicit {
        parameter: ParamId(0),
    };

    /// data(p)
    fn graph() -> Graph {
        let mut g = GraphBuilder::new();
        let p = g.add_parameter("int", None);
        let x = Input {
            name: "x".into(),
            ty: "int".into(),
            binding: Binding::Parameter { parameter: p },
            default: None,
            choices: None,
            transform: None,
            overrides: Vec::new(),
        };
        g.add_node("data", None, vec![x], "int").unwrap();
        g.build().unwrap()
    }

    /// A driver whose `data` node is running, for `p = 1`: and that run.
    fn running() -> (Driver<u32>, RunId) {
        let mut engine = Engine::new(Place::All);
        engine.set_graph(graph());
        let mut driver = Driver::new(engine);
        driver.engine_mut().set_parameter(P, Some("1".into()));
        let run = driver.engine().active().map(|a| a.run).max().unwrap();
        (driver, run)
    }

    fn sent() -> impl FnOnce(Request) -> bool {
        |_| true
    }

    fn page_query(run: RunId) -> PageQuery {
        PageQuery {
            run,
            path: Default::default(),
            stored: None,
            sort: None,
            offset: 0,
            limit: 10,
            mark: None,
        }
    }

    fn value_query(run: RunId) -> ValueQuery {
        ValueQuery {
            run,
            path: Default::default(),
            offset: 0,
        }
    }

    /// The id of the query asked last.
    fn id_of(request: &Request) -> u64 {
        match request {
            Request::Page { id, .. }
            | Request::Value { id, .. }
            | Request::Export { id, .. }
            | Request::Plugin { id, .. }
            | Request::Row { id, .. }
            | Request::Describe { id, .. } => *id,
            other => panic!("not a query: {other:?}"),
        }
    }

    /// Asks `asked` of the driver, delivering to nothing: the request.
    fn ask(driver: &mut Driver<u32>, asked: Asked, token: u32) -> Request {
        let mut request = None;
        let failed = driver.ask(asked, token, |r| {
            request = Some(r);
            true
        });
        assert!(failed.is_none());
        request.unwrap()
    }

    #[test]
    fn a_run_notes_its_start_and_ends_with_its_duration() {
        let (mut driver, run) = running();
        let requests = driver.take_requests(10.0);
        assert!(matches!(requests[..], [Request::Run { run: r, .. }] if r == run));
        let shown = driver.running(12.5);
        assert_eq!(shown.len(), 1);
        assert_eq!(shown[0].elapsed_secs, 2.5);
        assert!(shown[0].started_ms == 0);

        let done = Event::Done {
            run,
            output: Output::default(),
        };
        assert!(matches!(driver.event(done, 13.0), Handled::Changed));
        let ended = driver.ended(14.0);
        assert_eq!(ended.len(), 1);
        assert_eq!(ended[0].node, "data");
        assert_eq!(ended[0].duration_secs, 4.0);
        assert!(driver.ended(15.0).is_empty());
    }

    #[test]
    fn runs_which_never_started_say_nothing() {
        let (mut driver, run) = running();
        // Not taken: the caller never sent it.
        driver.abandon(run);
        assert!(driver.ended(1.0).is_empty());
    }

    #[test]
    fn progress_is_the_time_since_the_start() {
        let (mut driver, run) = running();
        let progress = |run, n| Event::Progress {
            run,
            n,
            total: Some(10.0),
        };
        // Not started: nothing to estimate by.
        assert!(matches!(
            driver.event(progress(run, 1.0), 5.0),
            Handled::Nothing
        ));
        driver.take_requests(10.0);
        assert!(matches!(
            driver.event(progress(run, 5.0), 20.0),
            Handled::Changed
        ));
        let shown = driver.running(20.0);
        let progress = shown[0].progress.as_ref().unwrap();
        assert_eq!(progress.n, 5.0);
        assert_eq!(progress.total, Some(10.0));
    }

    #[test]
    fn failures_and_cancels_reach_the_engine() {
        let (mut driver, run) = running();
        driver.take_requests(0.0);
        let failure = Failure {
            message: "no".into(),
            details: "no".into(),
            ..Default::default()
        };
        assert!(matches!(
            driver.event(Event::Failed { run, failure }, 1.0),
            Handled::Changed
        ));
        assert!(driver.engine().active().next().is_none());
    }

    #[test]
    fn answers_are_matched_by_id() {
        let (mut driver, run) = running();
        let request = ask(&mut driver, Asked::Page(page_query(run)), 7);
        let id = id_of(&request);
        let rows = Event::Page {
            id,
            rows: Err("empty".into()),
            marked: Some(3),
        };
        match driver.event(rows, 0.0) {
            Handled::Answer {
                answer: Answer::Page(page),
                token: 7,
                changed: false,
            } => {
                assert_eq!(page.marked, Some(3));
                assert_eq!(page.query, page_query(run));
            }
            other => panic!("{other:?}"),
        }
        // Answered once; nobody waits for it any more.
        let again = Event::Page {
            id,
            rows: Err("empty".into()),
            marked: None,
        };
        assert!(matches!(driver.event(again, 0.0), Handled::Nothing));

        let request = ask(&mut driver, Asked::Value(value_query(run)), 8);
        let value = Event::Value {
            id: id_of(&request),
            page: Err("gone".into()),
        };
        assert!(matches!(
            driver.event(value, 0.0),
            Handled::Answer {
                answer: Answer::Value(_),
                token: 8,
                changed: false
            }
        ));

        let request = ask(&mut driver, Asked::Export(run), 9);
        let export = Event::Export {
            id: id_of(&request),
            data: Ok("1".into()),
        };
        match driver.event(export, 0.0) {
            Handled::Answer {
                answer: Answer::Export(reply),
                token: 9,
                ..
            } => assert_eq!(reply, DataReply::Value("1".into())),
            other => panic!("{other:?}"),
        }

        // An id nobody asked.
        let value = Event::Value {
            id: 99,
            page: Err("x".into()),
        };
        assert!(matches!(driver.event(value, 0.0), Handled::Nothing));
    }

    #[test]
    fn plugins_answer_in_full_or_by_payload() {
        let (mut driver, _) = running();
        let query = PluginQuery {
            plugin: "p".into(),
            op: "look".into(),
            payload: Json::Null,
        };
        let plugin = |id| Event::Plugin {
            id,
            content: Ok(serde_json::json!(1)),
            bytes: 2,
            data: vec![1, 2],
        };
        let request = ask(&mut driver, Asked::Plugin(query.clone()), 1);
        let Handled::Answer {
            answer: Answer::Plugin(data),
            ..
        } = driver.event(plugin(id_of(&request)), 0.0)
        else {
            panic!("no answer");
        };
        assert_eq!(data.reply.data, vec![1, 2]);
        assert_eq!(data.query, query);

        let request = ask(&mut driver, Asked::PluginFile(query), 2);
        let Handled::Answer {
            answer: Answer::PluginFile(content),
            token: 2,
            ..
        } = driver.event(plugin(id_of(&request)), 0.0)
        else {
            panic!("no answer");
        };
        assert_eq!(content, Ok(serde_json::json!(1)));
    }

    #[test]
    fn dropped_queries_fail_with_the_error() {
        let (mut driver, run) = running();
        ask(&mut driver, Asked::Page(page_query(run)), 1);
        ask(&mut driver, Asked::Export(run), 2);
        let query = PluginQuery {
            plugin: "p".into(),
            op: "look".into(),
            payload: Json::Null,
        };
        ask(&mut driver, Asked::PluginFile(query), 3);
        // Not answered to anyone.
        let row = RowQuery {
            table: TableRef {
                node: NodeId(0),
                path: Default::default(),
                stored: false,
            },
            run,
            sort: None,
            position: 0,
        };
        driver.ask_row(row, vec!["a".into()], sent());

        let failed = driver.drop_queries("gone");
        assert_eq!(failed.len(), 3);
        assert!(matches!(
            &failed[0],
            (Answer::Page(Page { rows: Err(e), .. }), 1) if e == "gone"
        ));
        assert!(matches!(&failed[1], (Answer::Export(DataReply::Gone), 2)));
        assert!(matches!(
            &failed[2],
            (Answer::PluginFile(Err(e)), 3) if e == "gone"
        ));
        assert!(driver.drop_queries("again").is_empty());
    }

    #[test]
    fn a_request_which_cannot_be_sent_fails_at_once() {
        let (mut driver, run) = running();
        let failed = driver.ask(Asked::Value(value_query(run)), 5, |_| false);
        let Some((Answer::Value(data), 5)) = failed else {
            panic!("not failed");
        };
        assert!(data.page.is_err());
        // Nothing is waiting.
        assert!(driver.drop_queries("x").is_empty());
    }

    #[test]
    fn a_selected_row_is_answered_to_the_engine() {
        let (mut driver, run) = running();
        let table = TableRef {
            node: NodeId(0),
            path: Default::default(),
            stored: false,
        };
        let query = RowQuery {
            table,
            run,
            sort: None,
            position: 0,
        };
        let mut request = None;
        driver.ask_row(query, vec!["x".into()], |r| {
            request = Some(r);
            true
        });
        let id = id_of(&request.unwrap());
        let row = PickedRow {
            row: 0,
            values: vec![serde_json::json!(1)],
        };
        // The engine finds nothing to select in this graph, but it was asked.
        assert!(matches!(
            driver.event(Event::Row { id, row: Ok(row) }, 0.0),
            Handled::Changed
        ));
        // A failed row selects nothing, and changes nothing.
        let mut request = None;
        let query = RowQuery {
            table: TableRef {
                node: NodeId(0),
                path: Default::default(),
                stored: false,
            },
            run,
            sort: None,
            position: 0,
        };
        driver.ask_row(query, vec![], |r| {
            request = Some(r);
            true
        });
        let id = id_of(&request.unwrap());
        let failed = Event::Row {
            id,
            row: Err("no".into()),
        };
        assert!(matches!(driver.event(failed, 0.0), Handled::Nothing));
    }

    #[test]
    fn what_records_say_is_kept_by_the_driver() {
        // The graph has no records: nothing is asked, and nothing is kept.
        let (mut driver, _) = running();
        let mut asked = Vec::new();
        driver.describe_records(|r| {
            asked.push(r);
            true
        });
        assert!(asked.is_empty());
        assert!(driver.annotation_views().is_empty());

        // Texts are answered by table and key, in the order asked.
        driver.next_query = 4;
        driver.queries.insert(
            5,
            Pending::Describe(
                0,
                vec![
                    Describe {
                        key: "a".into(),
                        shape: None,
                        values: vec![],
                    },
                    Describe {
                        key: "b".into(),
                        shape: None,
                        values: vec![],
                    },
                ],
            ),
        );
        let described = Event::Described {
            id: 5,
            texts: Ok(vec!["A".into()]),
        };
        assert!(matches!(driver.event(described, 0.0), Handled::Changed));
        assert_eq!(driver.texts[&(0, "a".to_string())], "A");
        // Fewer texts than records: the rest is listed without text.
        assert_eq!(driver.texts[&(0, "b".to_string())], "");
        let again = Event::Described {
            id: 5,
            texts: Ok(vec![]),
        };
        assert!(matches!(driver.event(again, 0.0), Handled::Nothing));
    }

    #[test]
    fn frames_lose_what_callbacks_set_and_the_engine_takes_it() {
        let (mut driver, run) = running();
        let query = InteractQuery {
            run,
            path: Default::default(),
            serial: 4,
            width: 10,
            height: 10,
            dpi_percent: 100,
            full: false,
            layout: Default::default(),
            aspect: Default::default(),
            events: Vec::new(),
            held: Json::Null,
            context: crate::engine::ROOT,
        };
        let request = {
            let mut sent = None;
            driver.ask(Asked::Interact(query), 1, |r| {
                sent = Some(r);
                true
            });
            sent.unwrap()
        };
        let Request::Interact { id, .. } = request else {
            panic!("not an interaction");
        };
        let frame = |set: Vec<(ParamId, CellValue)>| {
            Ok(crate::interact::Frame {
                set,
                ..Default::default()
            })
        };
        let event = Event::Frame {
            id,
            content: frame(vec![(ParamId(0), serde_json::json!(2))]),
            bytes: 0,
        };
        let Handled::Answer {
            answer: Answer::Frame(data),
            changed,
            ..
        } = driver.event(event, 0.0)
        else {
            panic!("no answer");
        };
        // What was set is the engine's (which finds no setter for it here).
        assert!(changed);
        assert!(data.content.unwrap().set.is_empty());

        // Without setters nothing changed.
        let query = InteractQuery {
            run,
            path: Default::default(),
            serial: 5,
            width: 10,
            height: 10,
            dpi_percent: 100,
            full: false,
            layout: Default::default(),
            aspect: Default::default(),
            events: Vec::new(),
            held: Json::Null,
            context: crate::engine::ROOT,
        };
        let mut sent = None;
        driver.ask(Asked::Interact(query), 1, |r| {
            sent = Some(r);
            true
        });
        let Some(Request::Interact { id, .. }) = sent else {
            panic!("not an interaction");
        };
        let event = Event::Frame {
            id,
            content: frame(Vec::new()),
            bytes: 0,
        };
        assert!(matches!(
            driver.event(event, 0.0),
            Handled::Answer { changed: false, .. }
        ));
    }

    #[test]
    fn what_callbacks_set_is_set_in_the_context_the_plot_is_shown_in() {
        let mut g = GraphBuilder::new();
        let sample = g.add_parameter("int", Some("sample".into()));
        let setter = Input {
            name: "choose".into(),
            ty: "object".into(),
            binding: Binding::Setter { parameter: sample },
            default: None,
            choices: None,
            transform: None,
            overrides: Vec::new(),
        };
        g.add_node("plot", None, vec![setter], "int").unwrap();
        let mut engine = Engine::new(Place::All);
        engine.set_graph(g.build().unwrap());
        let (context, priority) = (3, crate::engine::Priority::Foreground);
        let values = Default::default();
        (engine.set_context(
            context,
            crate::engine::ROOT,
            values,
            priority,
            Default::default(),
        ))
        .unwrap();
        let mut driver = Driver::new(engine);
        let run = driver.engine().active().map(|a| a.run).max().unwrap();
        driver
            .engine_mut()
            .done(run, crate::protocol::Output::default());
        let query = InteractQuery {
            run,
            path: Default::default(),
            serial: 1,
            width: 10,
            height: 10,
            dpi_percent: 100,
            full: false,
            layout: Default::default(),
            aspect: Default::default(),
            events: Vec::new(),
            held: Json::Null,
            context,
        };
        let mut sent = None;
        driver.ask(Asked::Interact(query), 1, |r| {
            sent = Some(r);
            true
        });
        let Some(Request::Interact { id, .. }) = sent else {
            panic!("not an interaction");
        };
        let content = Ok(crate::interact::Frame {
            set: vec![(sample, serde_json::json!(3))],
            ..Default::default()
        });
        driver.event(
            Event::Frame {
                id,
                content,
                bytes: 0,
            },
            0.0,
        );
        let key = ParamKey::Explicit { parameter: sample };
        let text = |params: Vec<crate::Param>| {
            let param = params.into_iter().find(|p| p.key == key).unwrap();
            param.state.text
        };
        assert_eq!(text(driver.engine().params()), None);
        let there = driver.engine().params_in(context).unwrap();
        assert_eq!(text(there).as_deref(), Some("3"));
    }

    fn underway_id(requests: &[Request]) -> Option<u64> {
        requests.iter().find_map(|r| match r {
            Request::Underway { id } => Some(*id),
            _ => None,
        })
    }

    #[test]
    fn a_run_the_worker_does_not_know_is_lost_and_computed_again() {
        let (mut driver, run) = running();
        // The run was sent with the first requests; nothing is asked at once.
        let first = driver.take_requests(0.0);
        assert!(first.iter().any(|r| matches!(r, Request::Run { .. })));
        assert_eq!(underway_id(&first), None);
        // Later the worker is asked which runs it has, and is not asked again
        // before it had its time.
        let asked = driver.take_requests(UNDERWAY_EVERY + 1.0);
        let id = underway_id(&asked).expect("asked");
        assert_eq!(
            underway_id(&driver.take_requests(UNDERWAY_EVERY + 2.0)),
            None
        );
        // It has nothing: the run is lost, and computed again.
        driver.event(Event::Underway { id, runs: vec![] }, UNDERWAY_EVERY + 3.0);
        let ended = driver.ended(UNDERWAY_EVERY + 3.0);
        assert!(
            ended
                .iter()
                .any(|r| r.node == "data" && r.outcome == crate::history::Outcome::Lost)
        );
        let again = driver.take_requests(UNDERWAY_EVERY + 3.0);
        assert!(
            again
                .iter()
                .any(|r| matches!(r, Request::Run { run: new, .. } if *new != run))
        );
    }

    #[test]
    fn a_run_the_worker_has_is_left_alone() {
        let (mut driver, run) = running();
        driver.take_requests(0.0);
        let id = underway_id(&driver.take_requests(UNDERWAY_EVERY + 1.0)).unwrap();
        driver.event(
            Event::Underway {
                id,
                runs: vec![run],
            },
            UNDERWAY_EVERY + 1.5,
        );
        assert!(driver.engine().underway().contains(&run));
        assert!(driver.ended(UNDERWAY_EVERY + 2.0).is_empty());
    }

    #[test]
    fn a_run_sent_after_the_question_is_not_judged_by_its_answer() {
        let (mut driver, _) = running();
        driver.take_requests(0.0);
        let id = underway_id(&driver.take_requests(UNDERWAY_EVERY + 1.0)).unwrap();
        // The parameter changes while the question is on its way: the new run
        // is sent after it, so the answer cannot have it.
        driver.engine_mut().set_parameter(P, Some("2".into()));
        let sent = driver.take_requests(UNDERWAY_EVERY + 1.5);
        let new = sent
            .iter()
            .find_map(|r| match r {
                Request::Run { run, .. } => Some(*run),
                _ => None,
            })
            .expect("a new run");
        driver.event(Event::Underway { id, runs: vec![] }, UNDERWAY_EVERY + 2.0);
        assert!(driver.engine().underway().contains(&new));
    }

    #[test]
    fn nothing_is_asked_while_nothing_is_underway() {
        let mut engine = Engine::new(Place::All);
        engine.set_graph(graph());
        let mut driver: Driver<u32> = Driver::new(engine);
        assert_eq!(underway_id(&driver.take_requests(100.0)), None);
        assert_eq!(underway_id(&driver.take_requests(200.0)), None);
    }

    #[test]
    fn loading_and_logs_are_left_to_the_caller() {
        let (mut driver, _) = running();
        let error = Event::LoadError { error: "x".into() };
        assert!(matches!(
            driver.event(error, 0.0),
            Handled::Unhandled(Event::LoadError { .. })
        ));
        let _ = Snapshot::default();
    }
}

//! Computation always settles: whatever the user and the worker do, in any
//! order, once the worker has answered all it was sent, nothing is left
//! running or waiting for a run which is gone.
//!
//! The worker is scripted: it takes the requests of the engine as a session
//! hands them over, and answers in any order. A reload replaces it, as the
//! session does it (what the old one says while it winds down still counts,
//! what it says after the swap is lost).

use super::*;
use crate::contexts::{ClientContexts, FIRST_SESSION_CONTEXT};
use crate::driver::Driver;
use crate::graph::Override;
use crate::protocol::{Digest, Displayed, Event};
use std::collections::VecDeque;

const METHOD: ParamKey = ParamKey::Explicit {
    parameter: ParamId(0),
};
const TOLERANCE: ParamKey = ParamKey::Explicit {
    parameter: ParamId(1),
};
const FREQUENCY: ParamKey = ParamKey::Explicit {
    parameter: ParamId(2),
};
const CLIENT: u64 = 1;

/// A generator of numbers which depends on its seed only.
struct Dice(u64);

impl Dice {
    fn next(&mut self) -> u64 {
        // xorshift64*
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D) >> 11
    }

    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }

    fn pick<'a, T>(&mut self, of: &'a [T]) -> &'a T {
        &of[self.below(of.len())]
    }
}

/// `solve(method, tolerance, stop)`, `wave(frequency, stop)` (both can be
/// stopped), `scale(tolerance)`,
/// `compare(exact=override(solve, method="exact"), fast=solve, scale)` and
/// `mix(compare, wave)`, `solve` and `wave` with `cache` if `cache`.
fn graph(cache: bool) -> Graph {
    builder(cache).build().unwrap()
}

fn builder(cache: bool) -> GraphBuilder {
    let mut g = GraphBuilder::new();
    let method = g.add_parameter("str", Some("method".into()));
    let tolerance = g.add_parameter("float", Some("tolerance".into()));
    let frequency = g.add_parameter("float", Some("frequency".into()));
    let one = |name: &str, parameter| input(name, "float", Binding::Parameter { parameter });
    let stop = || input("stop", "object", Binding::Cancel);
    let solve = g
        .add_node(
            "solve",
            None,
            vec![one("method", method), one("tolerance", tolerance), stop()],
            "float",
        )
        .unwrap();
    let wave = g
        .add_node("wave", None, vec![one("f", frequency), stop()], "float")
        .unwrap();
    let scale = g
        .add_node("scale", None, vec![one("t", tolerance)], "float")
        .unwrap();
    g.nodes[solve.0].storage.cache = cache;
    g.nodes[wave.0].storage.cache = cache;
    let from = |name: &str, node| input(name, "float", Binding::Node { node });
    let mut exact = from("exact", solve);
    exact.overrides = vec![Override {
        key: METHOD,
        value: "exact".into(),
    }];
    let compare = g
        .add_node(
            "compare",
            None,
            vec![exact, from("fast", solve), from("s", scale)],
            "float",
        )
        .unwrap();
    let mix = g
        .add_node(
            "mix",
            None,
            vec![from("c", compare), from("w", wave)],
            "float",
        )
        .unwrap();
    // To be confirmed, and one nothing needs until it is asked for.
    let ask = g
        .add_node("ask", None, vec![from("m", mix)], "float")
        .unwrap();
    g.nodes[ask.0].confirm = true;
    let view = g
        .add_node("view", None, vec![from("c", compare)], "float")
        .unwrap();
    g.nodes[view.0].lazy = true;
    g
}

/// The same with results kept of all but `solve` and `scale`, which are tracked by
/// value.
fn tracked() -> Graph {
    let mut g = builder(true);
    for node in &mut g.nodes {
        node.by_value = ["solve", "scale"].contains(&node.name.as_str());
        node.storage.cache = !node.by_value && !node.confirm;
    }
    g.build().unwrap()
}

/// What the scripted worker has been sent and not answered.
#[derive(Default)]
struct Worker {
    runs: BTreeMap<RunId, usize>,
    /// The results it keeps.
    results: BTreeSet<RunId>,
    /// Told to stop.
    told: BTreeSet<RunId>,
    /// The runs which were asked to keep what they display, and may say
    /// something.
    debugging: BTreeSet<RunId>,
    /// What stands for the displays it keeps, as the engine told it.
    trees: BTreeSet<RunId>,
}

/// A file `solve` reads without having it watched; how often it was written.
#[derive(Clone, Debug)]
struct Log(Arc<std::sync::atomic::AtomicU32>);

impl FileStamps for Log {
    fn stamp(&self, _: &str) -> Option<String> {
        Some(
            self.0
                .load(std::sync::atomic::Ordering::Relaxed)
                .to_string(),
        )
    }
}

struct World {
    file: Option<Log>,
    driver: Driver<()>,
    contexts: ClientContexts,
    graph: Graph,
    worker: Worker,
    /// What the worker wrote and the engine has not heard yet, in order.
    pipe: VecDeque<Event>,
    dice: Dice,
    /// The clock of the driver, in seconds.
    now: f64,
    /// How often a request or an answer is lost on the way; 0 for never.
    loss: usize,
    /// Runs the engine asked for, and the worker they were sent to.
    generation: u32,
    sent_to: BTreeMap<RunId, u32>,
    /// What each run was given, as texts by input, and what it returned.
    given: BTreeMap<RunId, BTreeMap<String, String>>,
    returned: BTreeMap<RunId, String>,
    /// How many runs of functions may be underway at once; `usize::MAX` for
    /// no limit (which the cap changes of the steps leave alone).
    cap: usize,
    log: Vec<String>,
}

impl World {
    fn new(seed: u64, cache: bool, loss: usize, cap: usize) -> Self {
        Self::of(graph(cache), seed, loss, cap)
    }

    fn of(graph: Graph, seed: u64, loss: usize, cap: usize) -> Self {
        let mut engine = Engine::default();
        if cap != usize::MAX {
            engine.set_max_runs(cap);
        }
        engine.set_graph(graph.clone());
        let mut world = Self {
            file: None,
            driver: Driver::new(engine),
            contexts: ClientContexts::default(),
            graph,
            worker: Worker::default(),
            pipe: VecDeque::new(),
            dice: Dice(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1),
            now: 0.0,
            loss,
            generation: 0,
            sent_to: BTreeMap::new(),
            given: BTreeMap::new(),
            returned: BTreeMap::new(),
            cap,
            log: Vec::new(),
        };
        world.set_value(METHOD, "fast");
        world.set_value(TOLERANCE, "1");
        world.set_value(FREQUENCY, "1");
        world
    }

    fn engine(&mut self) -> &mut Engine {
        self.driver.engine_mut()
    }

    fn note(&mut self, what: impl Into<String>) {
        self.log.push(what.into());
    }

    fn set_value(&mut self, key: ParamKey, text: &str) {
        self.engine().set_parameter(key, Some(text.into()));
        self.flush();
    }

    /// Whether something is lost on the way now.
    fn lost(&mut self) -> bool {
        self.loss > 0 && self.dice.below(self.loss) == 0
    }

    /// The worker writes an event: the engine hears it in its turn, unless it
    /// is lost.
    fn write(&mut self, event: Event) {
        if !self.lost() {
            self.pipe.push_back(event);
        }
    }

    /// The engine hears the next of what the worker wrote.
    fn hear(&mut self) -> bool {
        let Some(event) = self.pipe.pop_front() else {
            return false;
        };
        self.driver.event(event, self.now);
        self.flush();
        true
    }

    /// Hands what the engine wants to the worker.
    fn flush(&mut self) {
        for request in self.driver.take_requests(self.now) {
            match request {
                Request::Run {
                    run,
                    node,
                    args,
                    debug,
                    ..
                } => {
                    assert!(
                        self.sent_to.insert(run, self.generation).is_none(),
                        "run {run} was sent twice\n{:#?}",
                        self.log
                    );
                    if debug.is_some() {
                        // What a job or an override computes keeps nothing.
                        let context = self.driver.engine().active().find(|a| a.run == run);
                        let context = context.map(|a| a.context);
                        assert!(
                            context.is_none_or(|c| c < FIRST_SESSION_CONTEXT),
                            "run {run} of a context of the session keeps displays\n{:#?}",
                            self.log
                        );
                        self.worker.debugging.insert(run);
                    }
                    // Lost on the way.
                    if self.lost() {
                        continue;
                    }
                    let given = self.given.entry(run).or_default();
                    for arg in args {
                        if let Arg::Value { name, text, .. } = &arg {
                            given.insert(name.clone(), text.clone());
                        }
                        if let Arg::Result { name, run: of } = arg {
                            given.insert(name.clone(), self.returned[&of].clone());
                            assert!(
                                self.worker.results.contains(&of),
                                "run {run} is given `{name}` of run {of}, which the worker does not have\n{:#?}",
                                self.log
                            );
                        }
                    }
                    self.worker.runs.insert(run, node);
                }
                Request::Cancel { runs } => {
                    for run in runs {
                        if self.worker.runs.contains_key(&run) {
                            self.worker.told.insert(run);
                        }
                    }
                }
                Request::Load { run, node, .. } => {
                    self.sent_to.insert(run, self.generation);
                    self.worker.runs.insert(run, node);
                }
                Request::Forget { runs } => {
                    for run in runs {
                        self.worker.results.remove(&run);
                        self.worker.trees.remove(&run);
                    }
                }
                Request::Alias { run, .. } => {
                    self.worker.trees.insert(run);
                }
                Request::Underway { id } => {
                    let runs = self.worker.runs.keys().copied().collect();
                    self.write(Event::Underway { id, runs });
                }
                _ => {}
            }
        }
    }

    /// The worker answers one of the runs it has, if it has any.
    fn answer(&mut self) -> bool {
        if self.worker.runs.is_empty() {
            return false;
        }
        let at = self.dice.below(self.worker.runs.len());
        let (&run, &node) = self.worker.runs.iter().nth(at).unwrap();
        self.worker.runs.remove(&run);
        let told = self.worker.told.remove(&run);
        // What it displayed on the way.
        if self.worker.debugging.remove(&run) && self.dice.below(2) == 0 {
            let shown = Displayed {
                count: 1,
                text: format!("run {run}"),
                ..Displayed::default()
            };
            self.note(format!("displayed by {run}"));
            self.write(Event::Debug { run, shown });
        }
        // Only what has a way to stop does.
        let stops = told && self.driver.engine().is_cancellable(run);
        match (stops, self.dice.below(10)) {
            (true, 0..=7) => {
                self.note(format!("cancelled {run} (node {node})"));
                self.write(Event::Cancelled { run });
            }
            (_, 0) => {
                self.note(format!("failed {run} (node {node})"));
                self.write(Event::Failed {
                    run,
                    failure: failure(),
                });
            }
            _ => {
                self.note(format!("done {run} (node {node})"));
                self.worker.results.insert(run);
                let output = self.computed(run, node);
                self.write(Event::Done { run, output });
            }
        }
        true
    }

    /// What `node` returns for what `run` was given. Nodes tracked by value ask a
    /// server, which often says the same, but not always what it said before, and
    /// sometimes what cannot be compared.
    fn computed(&mut self, run: RunId, node: usize) -> Output {
        let by_value = self.graph.nodes()[node].by_value;
        let hash = crate::database::hash(&format!("{node} {:?}", self.given[&run]));
        let text = match by_value {
            true => self.dice.below(2).to_string(),
            false => hash.to_string(),
        };
        self.returned.insert(run, text.clone());
        let digest = by_value.then(|| match self.dice.below(8) {
            0 => Digest::None("it cannot be".into()),
            _ => Digest::Of(text.clone()),
        });
        let digest = digest.map(Box::new);
        let mut files = Files::new();
        if let Some(file) = &self.file
            && self.graph.nodes()[node].name == "solve"
        {
            files.unwatched.insert("/log".into(), file.stamp("/log"));
        }
        Output {
            files,
            digest,
            ..output(&text)
        }
    }

    /// Every result is what its function returns for what is there of its inputs
    /// in the same context, wherever it was found.
    fn check_results(&self) {
        let engine = self.driver.engine();
        let now = engine.unwatched_files();
        for context in engine.contexts.ids() {
            for node in engine.chosen.graph(context).nodes() {
                // What takes an outdated result is outdated.
                let state = |node| engine.instances.state_in(context, node);
                let done = matches!(state(node.id), NodeState::Done { .. });
                for (from, taken) in engine.taken_from(context, node.id) {
                    let taken = engine.instances.state_in(from, taken);
                    assert!(
                        !done
                            || node.confirm
                            || taken.outdated(&now).is_none()
                            || state(node.id).outdated(&now).is_some(),
                        "`{}` in context {context} is not outdated\n{:#?}",
                        node.name,
                        self.log
                    );
                }
                let NodeState::Done { run, .. } = engine.instances.state_in(context, node.id)
                else {
                    continue;
                };
                for input in node.inputs.iter().filter(|i| i.overrides.is_empty()) {
                    let now = match input.binding {
                        Binding::Node { node } => match engine.instances.state_in(context, node) {
                            NodeState::Done { run, .. } => self.returned[run].clone(),
                            _ => continue,
                        },
                        Binding::Parameter { parameter } => {
                            let key = ParamKey::Explicit { parameter };
                            engine.resolved_in(context, key).expect("a value")
                        }
                        _ => continue,
                    };
                    assert_eq!(
                        self.given[run][&input.name], now,
                        "`{}.{}` of run {run} in context {context}\n{:#?}",
                        node.name, input.name, self.log
                    );
                }
            }
        }
    }

    fn values(&mut self) -> Vec<(ParamKey, Option<String>)> {
        let keys = [METHOD, TOLERANCE, FREQUENCY];
        let texts = [["fast", "exact", "slow"], ["1", "2", "3"], ["1", "2", "3"]];
        let mut values = Vec::new();
        for (key, texts) in keys.into_iter().zip(texts) {
            if self.dice.below(2) == 0 {
                values.push((key, Some(self.dice.pick(&texts).to_string())));
            }
        }
        values
    }

    /// Asks for what is waiting to be confirmed, in the contexts it is in.
    fn confirm(&mut self) {
        for context in self.driver.engine().contexts.ids() {
            if self.driver.engine().contexts.is_hidden(context) {
                continue;
            }
            let states = self.driver.engine_mut().node_states_in(context).unwrap();
            for state in states {
                if let NodeState::Blocked { run, .. } = state {
                    self.note(format!("confirm {run} in {context}"));
                    self.driver.engine_mut().confirm_in(context, run);
                }
            }
        }
        self.flush();
    }

    /// One step, in which no more runs are started than there are places for.
    fn step(&mut self) {
        let before = self.driver.engine().active().count();
        self.step_any();
        self.check_displays();
        let underway = self.driver.engine().active().count();
        let allowed = self.driver.engine().max_runs().max(before);
        assert!(
            underway <= allowed,
            "{underway} runs underway, {} allowed\n{:#?}",
            self.driver.engine().max_runs(),
            self.log
        );
    }

    /// What the engine says contexts have displayed, the worker keeps.
    fn check_displays(&self) {
        let engine = self.driver.engine();
        for context in engine.context_ids() {
            for (node, display) in engine.displays_in(context) {
                assert!(
                    self.worker.trees.contains(&display.run),
                    "context {context} shows {node:?} by {}, which the worker does not keep\n{:#?}",
                    display.run,
                    self.log
                );
            }
        }
    }

    fn step_any(&mut self) {
        match self.dice.below(25) {
            22 => {
                // What is in front changes the order, nothing else.
                let nodes = ["mix", "compare", "wave", "solve", "scale", "ask"];
                let ids: Vec<_> = self.driver.engine().contexts.ids();
                let context = *self.dice.pick(&ids);
                let shown: BTreeSet<String> = nodes
                    .iter()
                    .filter(|_| self.dice.below(3) == 0)
                    .map(|n| n.to_string())
                    .collect();
                self.note(format!("visible in {context}: {shown:?}"));
                self.driver.engine_mut().set_visible_in(context, &shown);
                self.flush();
            }
            23 if self.cap != usize::MAX => {
                // Up starts queued runs, down stops none.
                self.cap = 1 + self.dice.below(4);
                self.note(format!("at most {} runs", self.cap));
                self.driver.engine_mut().set_max_runs(self.cap);
                self.flush();
            }
            23 | 24 => self.step_basic(),
            14 => self.confirm(),
            15 => {
                let node = NodeId(self.dice.below(7));
                let ids: Vec<_> = self.driver.engine().contexts.ids();
                let context = *self.dice.pick(&ids);
                if !self.driver.engine().contexts.is_hidden(context) {
                    self.note(format!("resume {node:?} in {context}"));
                    self.driver.engine_mut().resume_in(context, node);
                    self.flush();
                }
            }
            16 => {
                let dark = self.dice.below(2) == 0;
                self.note(format!("dark {dark}"));
                self.driver.engine_mut().set_dark(dark);
                self.flush();
            }
            17 => {
                let id = 1 + self.dice.below(4) as ContextId;
                let key = *self.dice.pick(&[METHOD, TOLERANCE, FREQUENCY]);
                self.note(format!("unset {key:?} in {id}"));
                if let Some(engine_id) = self.contexts.engine_id(CLIENT, id) {
                    self.driver.engine_mut().unset_parameter(engine_id, key);
                    self.flush();
                }
            }
            18 => {
                let node = NodeId(self.dice.below(7));
                self.note(format!("clear {node:?}"));
                self.driver.engine_mut().clear_results(node);
                self.flush();
            }
            19 => {
                let id = 1 + self.dice.below(4) as ContextId;
                let key = *self.dice.pick(&[METHOD, TOLERANCE, FREQUENCY]);
                let text = self.dice.pick(&["1", "2", "3"]).to_string();
                if let Some(engine_id) = self.contexts.engine_id(CLIENT, id)
                    && key != METHOD
                {
                    self.note(format!("set {key:?} = {text} in {id}"));
                    self.driver.engine_mut().set_parameter_in(engine_id, key, Some(text));
                    self.flush();
                }
            }
            20 => {
                // What a job makes: a context of the session, in the background.
                let id = FIRST_SESSION_CONTEXT + self.dice.below(2) as ContextId;
                let values = self.values().into_iter().collect();
                let confirmed = if self.dice.below(2) == 0 {
                    BTreeSet::from([NodeId(5)])
                } else {
                    BTreeSet::new()
                };
                self.note(format!("job context {id}: {values:?} {confirmed:?}"));
                let _ = self.driver.engine_mut().set_context(
                    id,
                    ROOT,
                    values,
                    Priority::Background,
                    confirmed,
                );
                let shown: BTreeSet<String> = ["mix".to_owned()].into();
                self.driver.engine_mut().set_demand_in(id, &shown);
                self.flush();
            }
            21 => {
                let id = FIRST_SESSION_CONTEXT + self.dice.below(2) as ContextId;
                self.note(format!("drop job context {id}"));
                self.driver.engine_mut().drop_context(id);
                self.flush();
            }
            _ => self.step_basic(),
        }
    }

    fn step_basic(&mut self) {
        if let Some(file) = self.file.clone()
            && self.dice.below(10) == 0
        {
            self.note("the file is written");
            file.0.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            self.driver.engine_mut().check_files();
            self.flush();
        }
        match self.dice.below(16) {
            14 | 15 => {
                // Debug display, in any context there is (the session's own and
                // hidden ones keep none).
                let nodes = ["solve", "wave", "mix", "compare"];
                let ids = self.driver.engine().context_ids();
                let context = *self.dice.pick(&ids);
                let names: BTreeSet<String> = nodes
                    .iter()
                    .filter(|_| self.dice.below(2) == 0)
                    .map(|n| n.to_string())
                    .collect();
                self.note(format!("debug in {context}: {names:?}"));
                self.driver.engine_mut().set_debug_in(context, &names);
                self.flush();
            }
            0 => {
                let (key, text) = match self.dice.below(3) {
                    0 => (METHOD, *self.dice.pick(&["fast", "exact", "slow"])),
                    1 => (TOLERANCE, *self.dice.pick(&["1", "2", "3"])),
                    _ => (FREQUENCY, *self.dice.pick(&["1", "2", "3"])),
                };
                self.note(format!("root {key:?} = {text}"));
                self.set_value(key, text);
            }
            1..=3 => {
                let id = 1 + self.dice.below(4) as ContextId;
                let parent = match self.dice.below(3) {
                    0 if id > 1 => 1 + self.dice.below(id as usize - 1) as ContextId,
                    _ => ROOT,
                };
                let values = self.values();
                self.note(format!("context {id} below {parent}: {values:?}"));
                let _ = self.contexts.set(
                    self.driver.engine_mut(),
                    CLIENT,
                    id,
                    parent,
                    values,
                );
                let nodes = ["mix", "compare", "wave", "solve"];
                let shown: BTreeSet<String> = nodes[..1 + self.dice.below(nodes.len())]
                    .iter()
                    .map(|n| n.to_string())
                    .collect();
                let front = shown.iter().filter(|_| self.dice.below(2) == 0).cloned().collect();
                self.contexts
                    .demand(self.driver.engine_mut(), CLIENT, id, shown, front);
                self.flush();
            }
            4 => {
                let id = 1 + self.dice.below(4) as ContextId;
                self.note(format!("drop context {id}"));
                self.contexts.drop(self.driver.engine_mut(), CLIENT, id);
                self.flush();
            }
            5 => {
                let node = NodeId(self.dice.below(7));
                self.note(format!("recompute {node:?}"));
                self.driver.engine_mut().recompute(node);
                self.flush();
            }
            6 => self.reload(),
            7 | 8 => {
                self.hear();
            }
            9 => {
                // Time passes, so that the engine asks the worker what it has.
                self.now += self.dice.below(8) as f64;
                self.flush();
            }
            _ => {
                self.answer();
            }
        }
    }

    /// As the session does: the runs which can be are told to stop, the old
    /// worker answers for a while (the engine hears everything it says, and
    /// what it wants then goes to it), then the graph is replaced, and what the
    /// engine wants goes to the new worker.
    fn reload(&mut self) {
        self.note("reload");
        let abandoned = self.dice.below(4) == 0;
        if self.driver.engine_mut().cancel_all() {
            self.flush();
            for _ in 0..self.dice.below(6) {
                if !self.answer() {
                    break;
                }
                self.hear();
            }
            if abandoned {
                // The load failed or another file was shown: the worker stays.
                self.note("reload abandoned");
                self.driver.engine_mut().reload_abandoned();
                self.flush();
                return;
            }
        }
        // What the old worker wrote is heard before it is replaced.
        while self.hear() {}
        self.contexts
            .set_graph(self.driver.engine_mut(), self.graph.clone());
        self.generation += 1;
        self.worker = Worker::default();
        self.pipe.clear();
        self.flush();
    }

    /// The worker answers everything and is heard; nothing may be left undone.
    /// With answers or requests lost on the way, the engine finds out by asking
    /// what the worker has.
    fn settle(&mut self) {
        let mut rounds = 0;
        loop {
            let moved = self.answer() | self.hear();
            if !moved {
                if self.driver.engine().active().next().is_none() {
                    break;
                }
                // Nothing moves: time must pass for the engine to ask.
                self.now += 10.0;
                self.flush();
            }
            rounds += 1;
            assert!(rounds < 10_000, "never ends\n{:#?}", self.log);
        }
        self.check_displays();
        self.check_results();
        let engine = self.driver.engine();
        let active: Vec<_> = engine.active().map(|a| (a.run, a.node)).collect();
        let sent: Vec<_> = active.iter().map(|(r, _)| self.sent_to.get(r)).collect();
        assert!(
            active.is_empty(),
            "runs counted as underway which the worker never heard of: {active:?} {sent:?}\n{:#?}",
            self.log
        );
        for context in engine.contexts.ids() {
            if engine.contexts.is_hidden(context) {
                continue;
            }
            for (i, state) in engine.node_states_in(context).unwrap().iter().enumerate() {
                assert!(
                    !matches!(state, NodeState::Running { .. } | NodeState::Pending),
                    "node {i} of context {context} is {state:?}\n{:#?}",
                    self.log
                );
            }
        }
    }
}

fn explore(seeds: std::ops::Range<u64>, steps: usize, cache: bool, loss: usize) {
    explore_with(seeds, steps, cache, loss, usize::MAX);
}

fn explore_with(seeds: std::ops::Range<u64>, steps: usize, cache: bool, loss: usize, cap: usize) {
    for seed in seeds {
        explore_world(World::new(seed, cache, loss, cap), steps);
    }
}

fn explore_tracked(seeds: std::ops::Range<u64>, steps: usize, loss: usize, cap: usize) {
    for seed in seeds {
        explore_world(World::of(tracked(), seed, loss, cap), steps);
    }
}

/// With a file which is not watched.
fn explore_unwatched(seeds: std::ops::Range<u64>, steps: usize, loss: usize) {
    for seed in seeds {
        let mut world = World::new(seed, true, loss, usize::MAX);
        let file = Log(Default::default());
        world.engine().set_file_stamps(Box::new(file.clone()));
        world.file = Some(file);
        explore_world(world, steps);
    }
}

fn explore_world(mut world: World, steps: usize) {
        for _ in 0..steps {
            world.step();
        }
        world.worker.told.clear();
        world.settle();
        // And once more after a reload which comes late.
        world.reload();
        world.settle();
        assert_eq!(world.driver.engine().queued(), 0, "{:#?}", world.log);
}

#[test]
fn computation_settles_whatever_the_order_of_answers_and_reloads() {
    explore(0..150, 60, false, 0);
}

#[test]
fn computation_settles_with_results_kept_in_memory_too() {
    explore(1000..1100, 60, true, 0);
}

#[test]
fn computation_settles_when_requests_and_answers_are_lost_on_the_way() {
    explore(2000..2150, 60, false, 8);
}

#[test]
fn computation_settles_with_results_kept_when_things_are_lost_too() {
    explore(3000..3100, 60, true, 8);
}

#[test]
fn computation_settles_with_debug_display_in_contexts_and_things_lost() {
    explore(8000..8100, 80, true, 8);
    explore_with(9000..9100, 80, false, 0, 2);
}

#[test]
fn computation_settles_with_nodes_tracked_by_value() {
    explore_tracked(10_000..10_150, 60, 0, usize::MAX);
    explore_tracked(11_000..11_060, 80, 0, 2);
}

#[test]
fn computation_settles_with_nodes_tracked_by_value_and_things_lost() {
    explore_tracked(12_000..12_100, 60, 8, usize::MAX);
    explore_tracked(13_000..13_060, 80, 8, 1);
}

#[test]
fn computation_settles_with_results_of_a_file_which_is_not_watched() {
    explore_unwatched(0..50, 120, 0);
    explore_unwatched(1000..1020, 120, 10);
}

#[test]
fn computation_settles_with_at_most_one_run_at_once() {
    explore_with(4000..4100, 60, false, 0, 1);
}

#[test]
fn computation_settles_with_at_most_two_runs_at_once_and_results_kept() {
    explore_with(5000..5100, 60, true, 0, 2);
}

#[test]
fn computation_settles_with_a_cap_when_things_are_lost_and_the_cap_changes() {
    explore_with(6000..6100, 60, false, 8, 2);
    explore_with(7000..7060, 60, true, 8, 1);
}

#[test]
fn an_abandoned_reload_does_not_leave_the_engine_winding_down() {
    let mut world = World::new(7, false, 0, usize::MAX);
    // Whatever can be told to stop is, as a reload starts.
    assert!(world.driver.engine_mut().cancel_all());
    world.flush();
    while world.answer() {
        world.hear();
    }
    // The new graph never comes: the old worker stays, and computes again.
    world.driver.engine_mut().reload_abandoned();
    world.flush();
    world.settle();
    let states = world.driver.engine().node_states().to_vec();
    assert!(
        states
            .iter()
            .all(|s| !matches!(s, NodeState::Cancelled { .. } | NodeState::Waiting)),
        "{states:?}"
    );
}

#[test]
fn runs_know_their_worker_and_a_new_worker_ends_those_of_the_old_one() {
    let mut world = World::new(3, false, 0, usize::MAX);
    let before = world.driver.engine().worker();
    let runs: Vec<_> = world.driver.engine().active().map(|a| a.run).collect();
    assert!(!runs.is_empty());
    assert!(world.driver.engine().active().all(|a| a.worker == before));
    world.driver.engine_mut().worker_replaced();
    assert_ne!(world.driver.engine().worker(), before);
    // What the old one was doing is over, and what it computed is not lost for
    // good: it is asked for again of the new one.
    assert!(
        world
            .driver
            .engine()
            .active()
            .all(|a| !runs.contains(&a.run))
    );
    world.flush();
    world.worker = Worker::default();
    world.settle();
}

#[test]
fn a_lost_run_ends_as_lost_and_is_computed_again() {
    let mut world = World::new(5, false, 0, usize::MAX);
    let run = world.driver.engine().active().next().expect("a run").run;
    world.driver.engine_mut().lost(run);
    let ended = world.driver.engine_mut().take_ended();
    assert!(
        ended
            .iter()
            .any(|e| e.run == run && e.outcome == crate::history::Outcome::Lost)
    );
    // The worker never ran it; once the engine asks again, it does.
    world.worker.runs.remove(&run);
    world.flush();
    world.settle();
}

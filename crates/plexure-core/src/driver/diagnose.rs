//! What a [`Driver`] says of itself for a report of diagnostics (`plexure
//! diagnose`): what the engine has of each node and run, and the last messages to
//! and from the worker. For when something does not finish.

use super::Driver;
use crate::engine::{ContextId, NodeState, ROOT};
use crate::graph::{Graph, NodeId};
use crate::protocol::{Event, Request, RunId};
use std::collections::{BTreeSet, VecDeque};
use std::fmt::Write;

/// How many messages are kept.
const KEPT: usize = 100;

/// The last messages to and from the worker, one line each, with when. Without
/// the questions and answers about runs underway, which come again and again, and
/// what a run says while it runs.
#[derive(Debug, Default)]
pub(super) struct Trace {
    lines: VecDeque<(f64, String)>,
    /// When the worker was last asked which runs it has, and last answered.
    asked: Option<f64>,
    answered: Option<f64>,
}

impl Trace {
    fn push(&mut self, now: f64, line: String) {
        if self.lines.len() == KEPT {
            self.lines.pop_front();
        }
        self.lines.push_back((now, line));
    }

    pub(super) fn sent(&mut self, now: f64, request: &Request) {
        let line = match request {
            Request::Run { run, node, .. } => format!("run {run} of node #{node}"),
            Request::Load { run, node, .. } => format!("load run {run} of node #{node}"),
            Request::Cancel { runs } => format!("cancel runs {runs:?}"),
            Request::Forget { runs } => format!("forget runs {runs:?}"),
            Request::Alias { run, of } => format!("run {run} stands for {of}"),
            Request::Export { id, run } => format!("export of run {run}, query {id}"),
            Request::Import { run, .. } => format!("import of run {run}"),
            Request::Adopt { run, .. } => format!("run {run} of the worker before"),
            Request::Page { id, query } => format!("page of run {}, query {id}", query.run),
            Request::Row { id, query, .. } => format!("row of run {}, query {id}", query.run),
            Request::Image { id, query } => format!("image of run {}, query {id}", query.run),
            Request::Interact { id, query } => {
                format!("event of the plot of run {}, query {id}", query.run)
            }
            Request::Value { id, query } => format!("value of run {}, query {id}", query.run),
            Request::Plugin {
                id, plugin, what, ..
            } => format!("`{what}` of the plugin `{plugin}`, query {id}"),
            Request::Describe { id, .. } => format!("texts of records, query {id}"),
            Request::Underway { .. } => {
                self.asked = Some(now);
                return;
            }
            // The session's, not the driver's.
            Request::Diagnose { .. } | Request::Prepare { .. } | Request::Begin => return,
        };
        self.push(now, format!("to the worker: {line}"));
    }

    pub(super) fn got(&mut self, now: f64, event: &Event) {
        let line = match event {
            Event::Done { run, .. } => format!("run {run} done"),
            Event::Failed { run, failure } => {
                let first = failure.message.lines().next().unwrap_or_default();
                format!("run {run} failed: {first}")
            }
            Event::Cancelled { run } => format!("run {run} cancelled"),
            Event::Export { id, .. }
            | Event::Page { id, .. }
            | Event::Row { id, .. }
            | Event::Described { id, .. }
            | Event::Image { id, .. }
            | Event::Frame { id, .. }
            | Event::Plugin { id, .. }
            | Event::Value { id, .. } => format!("answer of query {id}"),
            Event::NotAdopted { run, .. } => format!("run {run} could not be taken over"),
            Event::Underway { .. } => {
                self.answered = Some(now);
                return;
            }
            Event::Progress { .. }
            | Event::Debug { .. }
            | Event::Log { .. }
            | Event::Loaded { .. }
            | Event::LoadError { .. }
            | Event::Diagnosed { .. } => return,
        };
        self.push(now, format!("from the worker: {line}"));
    }
}

/// `3 s ago`.
fn ago(now: f64, then: f64) -> String {
    format!("{:.1} s ago", (now - then).max(0.0))
}

/// What a node is in, in a word or a few.
fn state(graph: &Graph, state: &NodeState) -> String {
    let name = |id: &NodeId| graph.node(*id).map_or("?", |n| n.name.as_str());
    match state {
        NodeState::Waiting => "waiting for parameters".into(),
        NodeState::Pending => "pending".into(),
        NodeState::Running { run } => format!("running (run {run})"),
        NodeState::Done { run, .. } => format!("done (run {run})"),
        NodeState::Failed { .. } => "failed".into(),
        NodeState::UpstreamFailed { node } => format!("`{}` failed upstream", name(node)),
        NodeState::Browser => "computed by the browser".into(),
        NodeState::Cancelled { node } => format!("cancelled at `{}`", name(node)),
        NodeState::Blocked { node, .. } => format!("`{}` waits to be confirmed", name(node)),
        NodeState::Idle => "not needed".into(),
        NodeState::Disabled { node } => format!("`{}` is disabled", name(node)),
    }
}

impl<T> Driver<T> {
    /// What the engine has and what went to and from the worker, at `now`, as
    /// text. `scope` names a context, if it has a name.
    pub fn diagnose(&self, now: f64, scope: impl Fn(ContextId) -> Option<String>) -> String {
        let engine = &self.engine;
        let graph = engine.graph();
        let context = |id: ContextId| scope(id).unwrap_or_else(|| format!("context {id}"));
        let mut out = String::new();
        let max = match engine.max_runs() {
            usize::MAX => "any number".to_owned(),
            max => format!("at most {max}"),
        };
        let _ = writeln!(out, "runs at once: {max}, {} queued", engine.queued());

        let underway: BTreeSet<RunId> = engine.underway().into_iter().collect();
        out.push_str("runs underway:\n");
        for active in engine.active() {
            let node = graph.node(active.node).map_or("?", |n| n.name.as_str());
            let _ = write!(
                out,
                "  run {}: `{node}` ({})",
                active.run,
                context(active.context)
            );
            match self.started.get(&active.run) {
                Some(&at) => {
                    let _ = write!(out, ", started {}", ago(now, at));
                }
                None => out.push_str(", only a load"),
            }
            match (self.sent.contains(&active.run), self.lanes.of(active.run)) {
                (false, _) => out.push_str(", not sent to a worker yet"),
                (true, Some(name)) => {
                    let _ = write!(out, ", sent to the worker `{name}`");
                }
                (true, None) => out.push_str(", sent to the worker"),
            }
            if active.cancelling {
                out.push_str(", told to stop");
            }
            if active.stale {
                out.push_str(", outdated");
            }
            out.push('\n');
        }
        if underway.is_empty() {
            out.push_str("  none\n");
        }
        if let Some(asked) = self.trace.asked {
            let answered = self.trace.answered.map_or("never".into(), |t| ago(now, t));
            let _ = writeln!(
                out,
                "the worker was asked which runs it has {}; it last answered {answered}",
                ago(now, asked)
            );
        }

        out.push_str("queued, or waiting for what is upstream:\n");
        let upcoming = engine.upcoming();
        for (id, entry) in &upcoming {
            let node = graph.node(entry.node).map_or("?", |n| n.name.as_str());
            let _ = write!(out, "  `{node}` ({})", context(*id));
            if let Some(waits) = entry.waits_for.and_then(|n| graph.node(n)) {
                let _ = write!(out, " waits for `{}`", waits.name);
            }
            out.push('\n');
        }
        if upcoming.is_empty() {
            out.push_str("  none\n");
        }

        out.push_str("nodes:\n");
        for id in engine.context_ids() {
            // It has no values while a scope is the main context.
            if id == ROOT && engine.main() != ROOT {
                continue;
            }
            let (Some(states), Some(graph)) = (engine.node_states_in(id), engine.graph_in(id))
            else {
                continue;
            };
            let _ = writeln!(out, "  {}:", context(id));
            for (node, found) in graph.nodes().iter().zip(&states) {
                let _ = writeln!(out, "    {}: {}", node.name, state(graph, found));
            }
        }

        out.push_str("last messages, the oldest first:\n");
        for (at, line) in &self.trace.lines {
            let _ = writeln!(out, "  {}: {line}", ago(now, *at));
        }
        if self.trace.lines.is_empty() {
            out.push_str("  none\n");
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::{Engine, Place};
    use crate::graph::GraphBuilder;

    #[test]
    fn a_report_says_what_runs_and_what_was_said() {
        let mut g = GraphBuilder::new();
        g.add_node("slow", None, vec![], "int").unwrap();
        let mut engine = Engine::new(Place::All);
        engine.set_graph(g.build().unwrap());
        let mut driver: Driver<()> = Driver::new(engine);
        driver.take_requests(1.0);
        let run = driver.engine().underway()[0];
        let report = driver.diagnose(31.0, |_| None);
        assert!(report.contains(&format!("run {run}: `slow`")), "{report}");
        assert!(report.contains("started 30.0 s ago, sent to the worker"), "{report}");
        assert!(report.contains(&format!("slow: running (run {run})")), "{report}");
        assert!(report.contains(&format!("to the worker: run {run} of node #0")), "{report}");
    }
}

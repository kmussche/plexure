//! Which worker process of a file each request goes to, and how a result gets
//! from one worker to another. Pure, for [`crate::driver::Driver`].
//!
//! A node names its worker ([`crate::graph::Node::worker`]); the others are
//! computed by the main one. The engine knows of one worker only: what it asks
//! is routed here, by the node of a run and then by where the result of a run
//! is. A run which takes the result of another worker is held back until that
//! result was encoded there ([`Request::Export`]) and given to its own
//! ([`Request::Import`]).

use crate::protocol::{Arg, Request, RunId};
use std::collections::{BTreeMap, BTreeSet, HashMap};

/// A worker of a file: `None` is the main one, else the name nodes give.
pub type Lane = Option<String>;

/// A run which waits for results of other workers.
#[derive(Debug)]
struct Held {
    lane: Lane,
    run: RunId,
    request: Request,
    waiting: BTreeSet<RunId>,
}

/// A result on its way, by the id of the [`Request::Export`] for it.
#[derive(Debug)]
struct Transfer {
    run: RunId,
    to: Lane,
}

/// What became of requests.
#[derive(Debug, Default, PartialEq)]
pub struct Routed {
    /// What to send, in order, and to which worker.
    pub send: Vec<(Lane, Request)>,
    /// Runs which were asked to stop before they were sent: they are over.
    pub cancelled: Vec<RunId>,
    /// Runs which cannot be sent, and why.
    pub failed: Vec<(RunId, String)>,
}

#[derive(Debug, Default)]
pub struct Lanes {
    /// The worker which has each run it was sent and was not told to forget.
    home: HashMap<RunId, Lane>,
    /// The other workers a result was copied to.
    copies: HashMap<RunId, BTreeSet<Lane>>,
    held: Vec<Held>,
    transfers: BTreeMap<u64, Transfer>,
    /// What a worker is to forget once it was sent the runs which take it.
    dropped: BTreeSet<(RunId, Lane)>,
}

/// How a worker is called in messages.
pub fn lane_name(lane: &Lane) -> String {
    match lane {
        None => "the main worker".to_owned(),
        Some(name) => format!("worker `{name}`"),
    }
}

/// The runs whose results `request` takes.
fn taken(request: &Request) -> impl Iterator<Item = (&str, RunId)> {
    let args = match request {
        Request::Run { args, .. } => args.as_slice(),
        _ => &[],
    };
    args.iter().filter_map(|arg| match arg {
        Arg::Result { name, run } => Some((name.as_str(), *run)),
        _ => None,
    })
}

impl Lanes {
    /// The worker which has `run`; the main one for a run nothing is known of.
    pub fn of(&self, run: RunId) -> Lane {
        self.home.get(&run).cloned().flatten()
    }

    /// Routes what the engine wants. `lane_of` says which worker computes a
    /// node (by its position in the graph), `id` gives ids for the questions to
    /// workers.
    pub fn route(
        &mut self,
        requests: Vec<Request>,
        lane_of: impl Fn(usize) -> Lane,
        mut id: impl FnMut() -> u64,
    ) -> Routed {
        let mut routed = Routed::default();
        for request in requests {
            match request {
                Request::Run {
                    run, node, debug, ..
                } => {
                    let lane = lane_of(node);
                    self.home.insert(run, lane.clone());
                    if let Some(tree) = debug {
                        self.home.insert(tree, lane.clone());
                    }
                    let waiting: BTreeSet<RunId> = taken(&request)
                        .map(|(_, input)| input)
                        .filter(|&input| !self.is_in(input, &lane))
                        .collect();
                    if waiting.is_empty() {
                        routed.send.push((lane, request));
                        continue;
                    }
                    for &input in &waiting {
                        let coming = self
                            .transfers
                            .values()
                            .any(|t| t.run == input && t.to == lane);
                        if !coming {
                            let id = id();
                            let to = lane.clone();
                            self.transfers.insert(id, Transfer { run: input, to });
                            let export = Request::Export { id, run: input };
                            routed.send.push((self.of(input), export));
                        }
                    }
                    self.held.push(Held {
                        lane,
                        run,
                        request,
                        waiting,
                    });
                }
                Request::Load { run, node, .. } => {
                    let lane = lane_of(node);
                    self.home.insert(run, lane.clone());
                    routed.send.push((lane, request));
                }
                Request::Alias { run, of } => {
                    let lane = self.of(of);
                    self.home.insert(run, lane.clone());
                    routed.send.push((lane, request));
                }
                Request::Cancel { runs } => {
                    let mut by_lane: BTreeMap<Lane, Vec<RunId>> = BTreeMap::new();
                    for run in runs {
                        match self.held.iter().position(|h| h.run == run) {
                            Some(i) => {
                                self.held.remove(i);
                                routed.cancelled.push(run);
                            }
                            None => by_lane.entry(self.of(run)).or_default().push(run),
                        }
                    }
                    for (lane, runs) in by_lane {
                        routed.send.push((lane, Request::Cancel { runs }));
                    }
                }
                Request::Forget { runs } => {
                    let mut by_lane: BTreeMap<Lane, Vec<RunId>> = BTreeMap::new();
                    for run in runs {
                        let mut lanes = self.copies.remove(&run).unwrap_or_default();
                        lanes.insert(self.home.remove(&run).flatten());
                        // Also where it is on its way to.
                        let coming = self.transfers.values().filter(|t| t.run == run);
                        lanes.extend(coming.map(|t| t.to.clone()));
                        for lane in lanes {
                            if self.is_awaited(run, &lane) {
                                self.dropped.insert((run, lane));
                            } else {
                                by_lane.entry(lane).or_default().push(run);
                            }
                        }
                    }
                    for (lane, runs) in by_lane {
                        routed.send.push((lane, Request::Forget { runs }));
                    }
                }
                other => routed.send.push((None, other)),
            }
        }
        // Cancelled runs may have been all which waited for something.
        self.forget_dropped(&mut routed.send);
        routed
    }

    /// Whether the worker of `lane` has the result of `run`, or computes it.
    /// What nothing is known of is taken to be there.
    fn is_in(&self, run: RunId, lane: &Lane) -> bool {
        self.home.get(&run).is_none_or(|home| home == lane)
            || self.copies.get(&run).is_some_and(|c| c.contains(lane))
    }

    /// Whether a run not yet sent to `lane` is to be given the result of `run`.
    fn is_awaited(&self, run: RunId, lane: &Lane) -> bool {
        self.held
            .iter()
            .any(|h| h.lane == *lane && taken(&h.request).any(|(_, input)| input == run))
    }

    fn forget_dropped(&mut self, send: &mut Vec<(Lane, Request)>) {
        let done: Vec<(RunId, Lane)> = (self.dropped.iter())
            .filter(|(run, lane)| !self.is_awaited(*run, lane))
            .cloned()
            .collect();
        for (run, lane) in done {
            self.dropped.remove(&(run, lane.clone()));
            send.push((lane, Request::Forget { runs: vec![run] }));
        }
    }

    /// The answer to a [`Request::Export`]; `None` if it was not one of these.
    pub fn exported(&mut self, id: u64, data: &Result<String, String>) -> Option<Routed> {
        let Transfer { run, to } = self.transfers.remove(&id)?;
        let mut routed = Routed::default();
        match data {
            Ok(data) => {
                if self.home.contains_key(&run) {
                    self.copies.entry(run).or_default().insert(to.clone());
                }
                if self.is_awaited(run, &to) {
                    let data = data.clone();
                    routed
                        .send
                        .push((to.clone(), Request::Import { run, data }));
                }
                for held in self.held.iter_mut().filter(|h| h.lane == to) {
                    held.waiting.remove(&run);
                }
                for held in self.held.extract_if(.., |h| h.waiting.is_empty()) {
                    routed.send.push((held.lane, held.request));
                }
            }
            Err(error) => {
                let from = lane_name(&self.of(run));
                for held in self
                    .held
                    .extract_if(.., |h| h.lane == to && h.waiting.contains(&run))
                {
                    let input = taken(&held.request).find(|(_, input)| *input == run);
                    let input = input.map_or("", |(name, _)| name);
                    let why = format!(
                        "input `{input}` cannot be passed from {from} to {}: {error}. \
                         Give both nodes the same `worker`.",
                        lane_name(&to)
                    );
                    routed.failed.push((held.run, why));
                }
            }
        }
        self.forget_dropped(&mut routed.send);
        Some(routed)
    }

    /// The worker of `lane` is gone, with all it had. Runs sent to it are for
    /// the engine to fail; returned are those which waited for something of
    /// it, and what other workers are to forget.
    pub fn lost(&mut self, lane: &Lane) -> Routed {
        let mut routed = Routed::default();
        self.held.retain(|h| h.lane != *lane);
        self.dropped.retain(|(_, of)| of != lane);
        self.transfers.retain(|_, t| t.to != *lane);
        for copies in self.copies.values_mut() {
            copies.remove(lane);
        }
        let gone: BTreeSet<RunId> = (self.home.iter())
            .filter(|(_, home)| *home == lane)
            .map(|(&run, _)| run)
            .collect();
        for held in self
            .held
            .extract_if(.., |h| h.waiting.iter().any(|run| gone.contains(run)))
        {
            let why = format!("{} exited before its result was copied", lane_name(lane));
            routed.failed.push((held.run, why));
        }
        self.transfers.retain(|_, t| !gone.contains(&t.run));
        let mut forget: BTreeMap<Lane, Vec<RunId>> = BTreeMap::new();
        for &run in &gone {
            self.home.remove(&run);
            for other in self.copies.remove(&run).unwrap_or_default() {
                forget.entry(other).or_default().push(run);
            }
        }
        for (other, mut runs) in forget {
            runs.sort_unstable();
            routed.send.push((other, Request::Forget { runs }));
        }
        self.forget_dropped(&mut routed.send);
        routed
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(run: RunId, node: usize, takes: &[RunId]) -> Request {
        let args = takes.iter().map(|&run| Arg::Result {
            name: format!("x{run}"),
            run,
        });
        Request::Run {
            run,
            node,
            args: args.collect(),
            dark: false,
            store: None,
            debug: None,
        }
    }

    /// Node 0 is in the main worker, node 1 in `a`, node 2 in `b`.
    fn lane(node: usize) -> Lane {
        [None, Some("a".to_owned()), Some("b".to_owned())][node].clone()
    }

    fn route(lanes: &mut Lanes, requests: Vec<Request>) -> Routed {
        let mut next = 100;
        lanes.route(requests, lane, || {
            next += 1;
            next
        })
    }

    #[test]
    fn a_result_of_another_worker_is_copied_before_the_run() {
        let mut lanes = Lanes::default();
        let routed = route(&mut lanes, vec![run(1, 0, &[])]);
        assert_eq!(routed.send, [(None, run(1, 0, &[]))]);
        let routed = route(&mut lanes, vec![run(2, 1, &[1]), run(3, 1, &[1])]);
        // Asked for once, and both wait.
        assert_eq!(routed.send, [(None, Request::Export { id: 101, run: 1 })]);
        let routed = lanes.exported(101, &Ok("data".into())).unwrap();
        let import = Request::Import {
            run: 1,
            data: "data".into(),
        };
        let a = lane(1);
        assert_eq!(
            routed.send,
            [
                (a.clone(), import),
                (a.clone(), run(2, 1, &[1])),
                (a.clone(), run(3, 1, &[1])),
            ]
        );
        // It is there now.
        let routed = route(&mut lanes, vec![run(4, 1, &[1])]);
        assert_eq!(routed.send, [(a.clone(), run(4, 1, &[1]))]);
        // And forgotten in both.
        let forget = Request::Forget { runs: vec![1] };
        let routed = route(&mut lanes, vec![forget.clone()]);
        assert_eq!(routed.send, [(None, forget.clone()), (a, forget)]);
    }

    #[test]
    fn what_is_forgotten_while_copied_is_forgotten_after_the_run() {
        let mut lanes = Lanes::default();
        route(&mut lanes, vec![run(1, 0, &[]), run(2, 1, &[1])]);
        let forget = Request::Forget { runs: vec![1] };
        let routed = route(&mut lanes, vec![forget.clone()]);
        assert_eq!(routed.send, [(None, forget.clone())]);
        let routed = lanes.exported(101, &Ok("data".into())).unwrap();
        let sent: Vec<&Request> = routed.send.iter().map(|(_, r)| r).collect();
        assert!(matches!(sent[0], Request::Import { run: 1, .. }));
        assert_eq!(sent[1], &run(2, 1, &[1]));
        assert_eq!(sent[2], &forget);
    }

    #[test]
    fn what_cannot_be_copied_or_was_cancelled_is_not_sent() {
        let mut lanes = Lanes::default();
        route(&mut lanes, vec![run(1, 1, &[])]);
        route(&mut lanes, vec![run(2, 0, &[1])]);
        let routed = lanes.exported(101, &Err("no".into())).unwrap();
        assert_eq!(routed.failed.len(), 1);
        assert_eq!(routed.failed[0].0, 2);
        assert!(
            routed.failed[0]
                .1
                .starts_with("input `x1` cannot be passed from worker `a` to the main worker: no")
        );
        route(&mut lanes, vec![run(3, 2, &[1])]);
        let routed = route(&mut lanes, vec![Request::Cancel { runs: vec![3, 1] }]);
        assert_eq!(routed.cancelled, [3]);
        assert_eq!(routed.send, [(lane(1), Request::Cancel { runs: vec![1] })]);
    }

    #[test]
    fn a_lost_worker_takes_its_results_along() {
        let mut lanes = Lanes::default();
        route(&mut lanes, vec![run(1, 1, &[]), run(2, 0, &[1])]);
        let routed = lanes.lost(&lane(1));
        assert_eq!(routed.failed.len(), 1);
        assert_eq!(routed.failed[0].0, 2);
        assert_eq!(lanes.of(1), None);
        assert!(lanes.exported(101, &Ok(String::new())).is_none());
    }
}

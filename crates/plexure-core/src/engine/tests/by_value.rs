//! Nodes tracked by value: what is downstream of them is found by what they return.

use super::*;
use crate::graph::{BranchSource, Conditional, Override};
use crate::protocol::Digest;

const Q: ParamKey = ParamKey::Explicit {
    parameter: ParamId(1),
};
const LOAD: usize = 0;
const CLEAN: usize = 1;
const PLOT: usize = 2;

/// `load(x=p)`, tracked by value, `clean(load)` and `plot(clean, y=q)`, which is kept.
fn builder() -> GraphBuilder {
    let mut g = GraphBuilder::new();
    let p = g.add_parameter("float", Some("p".into()));
    let q = g.add_parameter("float", Some("q".into()));
    let param = |name: &str, parameter| input(name, "float", Binding::Parameter { parameter });
    let from = |name: &str, node| input(name, "float", Binding::Node { node });
    let load = g
        .add_node("load", None, vec![param("x", p)], "float")
        .unwrap();
    let clean = g.add_node("clean", None, vec![from("load", load)], "float");
    let inputs = vec![from("clean", clean.unwrap()), param("y", q)];
    let plot = g.add_node("plot", None, inputs, "float").unwrap();
    g.nodes[load.0].by_value = true;
    g.nodes[plot.0].storage.cache = true;
    g
}

fn started(graph: GraphBuilder) -> Engine {
    let mut e = engine(graph.build().unwrap());
    e.set_parameter(P, Some("1".into()));
    e.set_parameter(Q, Some("1".into()));
    e
}

fn returning(text: &str) -> Output {
    Output {
        digest: Some(Box::new(Digest::Of(text.into()))),
        ..output(text)
    }
}

/// Ends what is to run, `load` returning `value`; the nodes which ran, in order.
fn finish(e: &mut Engine, value: &str) -> Vec<usize> {
    let mut ran = Vec::new();
    loop {
        let started = runs(e);
        if started.is_empty() {
            return ran;
        }
        for (run, node) in started {
            ran.push(node);
            e.done(run, returning(if node == LOAD { value } else { "x" }));
        }
    }
}

fn plotted(e: &Engine) -> RunId {
    match e.node_states()[PLOT] {
        NodeState::Done { run, .. } => run,
        ref other => panic!("{other:?}"),
    }
}

#[test]
fn the_same_value_finds_what_was_kept_and_another_does_not() {
    let mut e = started(builder());
    assert_eq!(finish(&mut e, "a"), [LOAD, CLEAN, PLOT]);
    let first = plotted(&e);
    // What is not kept runs again.
    e.set_parameter(P, Some("2".into()));
    assert_eq!(finish(&mut e, "a"), [LOAD, CLEAN]);
    assert_eq!(plotted(&e), first);
    e.set_parameter(P, Some("3".into()));
    assert_eq!(finish(&mut e, "b"), [LOAD, CLEAN, PLOT]);
    // Several are kept side by side.
    e.set_parameter(P, Some("1".into()));
    assert_eq!(finish(&mut e, "a"), [LOAD, CLEAN]);
    assert_eq!(plotted(&e), first);
    // A parameter which does not come through it counts.
    e.set_parameter(Q, Some("2".into()));
    assert_eq!(finish(&mut e, "a"), [PLOT]);
}

#[test]
fn a_parameter_which_also_comes_another_way_counts() {
    let mut g = builder();
    let bound = Binding::Parameter {
        parameter: ParamId(0),
    };
    g.nodes[CLEAN].inputs.push(input("x", "float", bound));
    let mut e = started(g);
    finish(&mut e, "a");
    e.set_parameter(P, Some("2".into()));
    assert_eq!(finish(&mut e, "a"), [LOAD, CLEAN, PLOT]);
}

#[test]
fn recompute_goes_on_downstream_only_with_another_value() {
    let mut e = started(builder());
    finish(&mut e, "a");
    let first = plotted(&e);
    e.recompute(NodeId(LOAD));
    assert_eq!(finish(&mut e, "a"), [LOAD, CLEAN]);
    assert_eq!(plotted(&e), first);
    e.recompute(NodeId(LOAD));
    assert_eq!(finish(&mut e, "b"), [LOAD, CLEAN, PLOT]);
    // Of what is not tracked by value, all downstream.
    e.recompute(NodeId(CLEAN));
    assert_eq!(finish(&mut e, "b"), [CLEAN, PLOT]);
    // And clearing drops it, whatever the value.
    e.clear_results(NodeId(LOAD));
    e.recompute(NodeId(LOAD));
    assert_eq!(finish(&mut e, "b"), [LOAD, CLEAN, PLOT]);
}

#[test]
fn a_result_which_cannot_be_compared_is_a_new_value() {
    let mut e = started(builder());
    for _ in 0..2 {
        let (run, _) = runs(&mut e)[0];
        let why = "it is not of the annotated type float";
        let digest = Some(Box::new(Digest::None(why.into())));
        let output = Output {
            digest,
            mismatch: true,
            ..output("a")
        };
        e.done(run, output);
        let why = "the result counts as a new value: it is not of the annotated type float";
        assert_eq!(e.warnings()[&NodeId(LOAD)], why);
        assert_eq!(finish(&mut e, "a"), [CLEAN, PLOT]);
        e.recompute(NodeId(LOAD));
    }
    // As it is, it stays the value it was.
    finish(&mut e, "a");
    assert!(e.warnings().is_empty());
}

#[test]
fn a_kept_result_waits_for_the_value_it_is_found_by() {
    let mut e = started(builder());
    finish(&mut e, "a");
    e.set_parameter(P, Some("2".into()));
    assert_eq!(e.node_states()[PLOT], NodeState::Pending);
    assert_eq!(
        e.instances.resolved(NodeId(PLOT)),
        Some(&Resolved::Awaiting(NodeId(LOAD)))
    );
    let (run, _) = runs(&mut e)[0];
    e.failed(run, failure());
    let upstream = NodeState::UpstreamFailed { node: NodeId(LOAD) };
    assert_eq!(e.node_states()[PLOT], upstream);
}

#[test]
fn contexts_coming_to_the_same_value_share_what_follows() {
    let mut e = started(builder());
    finish(&mut e, "a");
    let values = BTreeMap::from([(P, Some("2".into()))]);
    e.set_context(1, ROOT, values, Priority::Foreground, BTreeSet::new())
        .unwrap();
    e.set_demand_in(1, &["plot".to_owned()].into());
    // Not even what is between them is needed.
    assert_eq!(finish(&mut e, "a"), [LOAD]);
    let there = &e.node_states_in(1).unwrap()[PLOT];
    assert_eq!(*there, e.node_states()[PLOT]);
}

#[test]
fn only_the_branch_in_use_counts() {
    // `pick(x=conditional({"a": load, "b": other}, which))`
    let mut g = builder();
    let q = ParamId(1);
    let bound = input("x", "float", Binding::Parameter { parameter: q });
    let other = g.add_node("other", None, vec![bound], "float").unwrap();
    let which = g.add_parameter("str", Some("which".into()));
    let branch = |label: &str, node| crate::graph::Branch {
        label: label.into(),
        source: BranchSource::Node { node },
    };
    let conditional = Conditional {
        condition: Some(which),
        by_node: None,
        branches: vec![branch("a", NodeId(LOAD)), branch("b", other)],
        optional: false,
        chosen: None,
    };
    let x = input("x", "float", Binding::Conditional(conditional));
    let pick = g.add_node("pick", None, vec![x], "float").unwrap();
    g.nodes[pick.0].storage.cache = true;
    let mut e = started(g);
    let which = ParamKey::Explicit { parameter: which };
    e.set_parameter(which, Some("a".into()));
    assert!(finish(&mut e, "a").contains(&pick.0));
    let key = |e: &Engine| e.identify(ROOT, pick).1.unwrap();
    assert_eq!(key(&e).params.len(), 1);
    assert_eq!(key(&e).data.len(), 1);
    e.set_parameter(P, Some("2".into()));
    assert!(!finish(&mut e, "a").contains(&pick.0));
    e.set_parameter(which, Some("b".into()));
    assert!(finish(&mut e, "a").contains(&pick.0));
    assert_eq!(key(&e).params.len(), 2);
    assert!(key(&e).data.is_empty());
}

#[test]
fn a_value_taken_with_overrides_is_told_apart() {
    // `compare(exact=override(clean, p="9"), fast=clean)`
    let mut g = builder();
    let from = |name: &str| {
        input(
            name,
            "float",
            Binding::Node {
                node: NodeId(CLEAN),
            },
        )
    };
    let mut exact = from("exact");
    exact.overrides = vec![Override {
        key: P,
        value: "9".into(),
    }];
    let inputs = vec![exact, from("fast")];
    let compare = g.add_node("compare", None, inputs, "float").unwrap();
    g.nodes[compare.0].storage.cache = true;
    let mut e = started(g);
    // `load` returns `nine` for the overridden value.
    let finish = |e: &mut Engine, fast: &str, nine: &str| {
        let mut ran = Vec::new();
        loop {
            let requests = e.take_requests();
            let mut any = false;
            for request in requests {
                let Request::Run {
                    run, node, args, ..
                } = request
                else {
                    continue;
                };
                any = true;
                ran.push(node);
                let is_nine = matches!(&args[0], Arg::Value { text, .. } if text == "9");
                let value = match (node, is_nine) {
                    (LOAD, true) => nine,
                    (LOAD, false) => fast,
                    _ => "x",
                };
                e.done(run, returning(value));
            }
            if !any {
                ran.sort_unstable();
                return ran;
            }
        }
    };
    let ran = finish(&mut e, "a", "b");
    assert_eq!(ran, [LOAD, LOAD, CLEAN, CLEAN, PLOT, compare.0]);
    let key = e.identify(ROOT, compare).1.unwrap();
    assert!(key.params.is_empty());
    let digests: BTreeSet<_> = key.data.iter().map(|(_, digest)| digest.as_str()).collect();
    assert_eq!(digests, ["a", "b"].into());
    // The same value: found, without computing the other one again.
    e.set_parameter(P, Some("2".into()));
    assert_eq!(finish(&mut e, "a", "b"), [LOAD, CLEAN]);
    // The two the other way round are another key.
    e.set_parameter(P, Some("3".into()));
    let ran = finish(&mut e, "b", "b");
    assert!(ran.contains(&compare.0), "{ran:?}");
}

/// No file is there.
#[derive(Debug)]
struct Nothing;

impl FileStamps for Nothing {
    fn stamp(&self, _: &str) -> Option<String> {
        None
    }
}

#[test]
fn files_behind_it_do_not_count_downstream() {
    let mut e = started(builder());
    e.set_file_stamps(Box::new(Nothing));
    let (run, _) = runs(&mut e)[0];
    let files = Files {
        watched: [("/f".into(), None)].into(),
        ..Files::new()
    };
    e.done(
        run,
        Output {
            files: files.clone(),
            ..returning("a")
        },
    );
    finish(&mut e, "a");
    let of = |e: &Engine, node: usize| files_of(&e.node_states()[node]).clone();
    assert_eq!(of(&e, LOAD), files);
    assert!(of(&e, CLEAN).is_empty());
    assert!(of(&e, PLOT).is_empty());
}

#[test]
fn a_reload_keeps_what_follows_whatever_the_code_behind_it() {
    let graph = |load: &str, clean: &str, impure: bool| {
        let mut g = builder();
        let codes = [load, clean, "plot"];
        for (node, code) in g.nodes.iter_mut().zip(codes) {
            node.code = Some(code.to_owned());
        }
        g.nodes[LOAD].impure = impure;
        g
    };
    for impure in [false, true] {
        let mut e = started(graph("1", "1", impure));
        finish(&mut e, "a");
        let mut reload = |load: &str, clean: &str, value: &str| {
            let next = graph(load, clean, impure).build().unwrap();
            let kept = e.kept_for(&next);
            e.carry_over(kept);
            e.set_graph(next);
            finish(&mut e, value)
        };
        assert_eq!(reload("2", "1", "a"), [LOAD, CLEAN]);
        assert_eq!(reload("3", "1", "b"), [LOAD, CLEAN, PLOT]);
        // The code between them counts.
        assert_eq!(reload("3", "2", "b"), [LOAD, CLEAN, PLOT]);
    }
}

//! Inputs overriding parameters: their nodes are computed in hidden contexts
//! below the consumer's, and share what they compute with every other context.

use super::*;
use crate::graph::Override;

const METHOD: ParamKey = ParamKey::Explicit {
    parameter: ParamId(0),
};
const TOLERANCE: ParamKey = ParamKey::Explicit {
    parameter: ParamId(1),
};
const SOLVE: usize = 0;
const COMPARE: usize = 1;

/// `solve(method, tolerance)`, kept with `cache` if `cache`, and
/// `compare(exact=override(solve, method="exact"), fast=solve)`, without the
/// second input unless `fast`. `method` is `method` and `tolerance` 1.
fn solving(cache: bool, fast: bool, method_is: &str) -> Engine {
    let mut g = GraphBuilder::new();
    let method = g.add_parameter("str", Some("method".into()));
    let tolerance = g.add_parameter("float", Some("tolerance".into()));
    let one = |name: &str, parameter| input(name, "float", Binding::Parameter { parameter });
    let solve = g
        .add_node(
            "solve",
            None,
            vec![one("method", method), one("tolerance", tolerance)],
            "float",
        )
        .unwrap();
    g.nodes[solve.0].storage.cache = cache;
    let mut exact = input("exact", "float", Binding::Node { node: solve });
    exact.overrides = vec![Override {
        key: METHOD,
        value: "exact".into(),
    }];
    let mut inputs = vec![exact];
    if fast {
        inputs.push(input("fast", "float", Binding::Node { node: solve }));
    }
    g.add_node("compare", None, inputs, "float").unwrap();
    let mut e = engine(g.build().unwrap());
    e.set_parameters(vec![
        (METHOD, Some(method_is.into())),
        (TOLERANCE, Some("1".into())),
    ]);
    e
}

/// The runs requested: `(run, node, results given by input)`.
fn requested(e: &mut Engine) -> Vec<(RunId, usize, BTreeMap<String, RunId>)> {
    let requests = e.take_requests().into_iter();
    let runs = requests.filter_map(|r| match r {
        Request::Run {
            run, node, args, ..
        } => {
            let given = args.into_iter().filter_map(|arg| match arg {
                Arg::Result { name, run } => Some((name, run)),
                _ => None,
            });
            Some((run, node, given.collect()))
        }
        _ => None,
    });
    runs.collect()
}

/// Finishes every run, with its id as the text; returns `(run, node, results
/// given)` of each.
fn finish(e: &mut Engine) -> Vec<(RunId, usize, BTreeMap<String, RunId>)> {
    let mut ran = Vec::new();
    loop {
        let new = requested(e);
        if new.is_empty() {
            return ran;
        }
        for (run, node, given) in new {
            e.done(run, output(&run.to_string()));
            ran.push((run, node, given));
        }
    }
}

fn nodes(ran: &[(RunId, usize, BTreeMap<String, RunId>)]) -> Vec<usize> {
    ran.iter().map(|&(_, node, _)| node).collect()
}

fn result(e: &Engine, node: usize) -> Option<RunId> {
    match e.node_states()[node] {
        NodeState::Done { run, .. } => Some(run),
        _ => None,
    }
}

/// The hidden contexts the engine has.
fn hidden(e: &Engine) -> Vec<ContextId> {
    let ids = e.contexts.ids().into_iter();
    ids.filter(|&c| e.contexts.is_hidden(c)).collect()
}

#[test]
fn an_overriding_input_takes_the_node_computed_with_its_values() {
    let mut e = solving(false, true, "fast");
    let ran = finish(&mut e);
    // `solve` for the override and for the user's values, then `compare`.
    assert_eq!(nodes(&ran), [SOLVE, SOLVE, COMPARE]);
    let (overridden, root) = (ran[0].0, ran[1].0);
    let given = &ran[2].2;
    assert_eq!(given["fast"], root);
    assert_eq!(given["exact"], overridden);
    assert_eq!(result(&e, SOLVE), Some(root));
    // It is computed in a hidden context, which nobody sees.
    let hidden = hidden(&e);
    assert_eq!(hidden.len(), 1);
    assert!(hidden[0] >= FIRST_HIDDEN_CONTEXT);
    assert!(
        e.set_context(
            hidden[0],
            ROOT,
            BTreeMap::new(),
            Priority::Foreground,
            BTreeSet::new()
        )
        .is_err()
    );
    // With the values it had.
    let params = e.runs.take_ended();
    let exact = params.iter().find(|r| r.run == overridden).unwrap();
    let method = exact.params.iter().find(|p| p.name == "method").unwrap();
    assert_eq!(method.value.as_deref(), Some("exact"));
    assert_eq!(exact.context, ROOT);
}

#[test]
fn what_an_input_overrides_does_not_affect_the_node_through_it() {
    let mut e = solving(false, false, "fast");
    let graph = e.graph();
    assert_eq!(graph.parameter_set(NodeId(COMPARE)), &[TOLERANCE].into());
    let edge = graph
        .incoming(Vertex::Node(NodeId(COMPARE)))
        .next()
        .unwrap();
    assert_eq!(edge.kind, EdgeKind::Override);
    finish(&mut e);
    // Another method in the root: only its own `solve`.
    e.set_parameter(METHOD, Some("slow".into()));
    assert_eq!(nodes(&finish(&mut e)), [SOLVE]);
    // Another tolerance: both, and `compare`.
    e.set_parameter(TOLERANCE, Some("2".into()));
    assert_eq!(nodes(&finish(&mut e)), [SOLVE, SOLVE, COMPARE]);

    // Through another input it does.
    let mut e = solving(false, true, "fast");
    let set = e.graph().parameter_set(NodeId(COMPARE)).clone();
    assert_eq!(set, [METHOD, TOLERANCE].into());
    finish(&mut e);
    e.set_parameter(METHOD, Some("slow".into()));
    assert_eq!(nodes(&finish(&mut e)), [SOLVE, COMPARE]);
}

#[test]
fn what_an_override_computed_is_what_the_root_has_for_the_same_values() {
    for cache in [false, true] {
        let mut e = solving(cache, true, "fast");
        let ran = finish(&mut e);
        let overridden = ran[2].2["exact"];
        // The user's method is the overridden one now: `solve` is there.
        e.set_parameter(METHOD, Some("exact".into()));
        let ran = finish(&mut e);
        assert_eq!(nodes(&ran), [COMPARE], "cache: {cache}");
        assert_eq!(result(&e, SOLVE), Some(overridden));
        assert_eq!(ran[0].2["fast"], overridden);
        assert_eq!(ran[0].2["exact"], overridden);
    }
    // And what the root computed is what an override takes, if kept.
    let mut e = solving(true, false, "exact");
    let ran = finish(&mut e);
    assert_eq!(nodes(&ran), [SOLVE, COMPARE]);
    assert_eq!(ran[1].2["exact"], ran[0].0);
}

#[test]
fn recomputing_the_node_computes_what_takes_it_through_an_override_again() {
    let mut e = solving(false, false, "fast");
    finish(&mut e);
    let before = result(&e, COMPARE);
    // Where `solve` is what the override takes, Recompute reaches the root's
    // `compare` too, which takes it from a hidden context.
    e.set_context(
        1,
        ROOT,
        [(METHOD, Some("exact".into()))].into(),
        Priority::Foreground,
        BTreeSet::new(),
    )
    .unwrap();
    e.set_demand_in(1, &names(&["solve"]));
    assert!(finish(&mut e).is_empty());
    e.recompute_in(1, NodeId(SOLVE));
    let ran = finish(&mut e);
    assert_eq!(nodes(&ran), [SOLVE, COMPARE]);
    assert_eq!(ran[1].2["exact"], ran[0].0);
    assert_ne!(result(&e, COMPARE), before);
}

#[test]
fn hidden_contexts_go_with_what_they_compute_for() {
    let mut e = solving(false, false, "fast");
    finish(&mut e);
    assert_eq!(hidden(&e).len(), 1);
    // A context below the root showing `compare` has one of its own, which
    // shares `solve` with the root's.
    e.set_context(
        1,
        ROOT,
        [(TOLERANCE, Some("1.0".into()))].into(),
        Priority::Foreground,
        BTreeSet::new(),
    )
    .unwrap();
    e.set_demand_in(1, &names(&["compare"]));
    assert!(finish(&mut e).is_empty());
    assert_eq!(hidden(&e).len(), 2);
    assert_eq!(
        e.node_states_in(1).unwrap()[COMPARE],
        e.node_states()[COMPARE]
    );
    e.set_parameter_in(1, TOLERANCE, Some("3".into()));
    assert_eq!(nodes(&finish(&mut e)), [SOLVE, COMPARE]);
    e.drop_context(1);
    assert_eq!(hidden(&e).len(), 1);
    // Nothing is kept for what nothing shows.
    e.set_context(
        2,
        ROOT,
        BTreeMap::new(),
        Priority::Foreground,
        BTreeSet::new(),
    )
    .unwrap();
    assert_eq!(hidden(&e).len(), 1);
}

#[test]
fn a_node_waiting_for_a_confirmation_through_an_override_is_confirmed_from_its_context() {
    let mut g = solving(false, false, "fast").graph.to_builder();
    g.nodes[SOLVE].confirm = true;
    let mut e = engine(g.build().unwrap());
    e.set_parameters(vec![
        (METHOD, Some("fast".into())),
        (TOLERANCE, Some("1".into())),
    ]);
    let NodeState::Blocked { node, run } = e.node_states()[COMPARE].clone() else {
        panic!("{:?}", e.node_states()[COMPARE]);
    };
    assert_eq!(node, NodeId(SOLVE));
    e.confirm(run);
    let ran = finish(&mut e);
    assert_eq!(nodes(&ran), [SOLVE, COMPARE]);
    // The root's own is still to be confirmed.
    assert!(matches!(e.node_states()[SOLVE], NodeState::Blocked { .. }));
}

#[test]
fn an_override_may_choose_the_branch_of_a_conditional_binding() {
    use crate::graph::{Branch, Conditional};
    let mut g = GraphBuilder::new();
    let p = g.add_parameter("int", Some("p".into()));
    let q = g.add_parameter("int", Some("q".into()));
    let which = g.add_parameter("str", Some("which".into()));
    let one = |name: &str, parameter| input(name, "int", Binding::Parameter { parameter });
    let a = g.add_node("a", None, vec![one("p", p)], "int").unwrap();
    let b = g.add_node("b", None, vec![one("q", q)], "int").unwrap();
    let branch = |label: &str, node| Branch {
        label: label.into(),
        source: BranchSource::Node { node },
    };
    let by = Binding::Conditional(Conditional {
        condition: Some(which),
        by_node: None,
        branches: vec![branch("a", a), branch("b", b)],
        optional: false,
        chosen: None,
    });
    let pick = g
        .add_node("pick", None, vec![input("v", "int", by)], "int")
        .unwrap();
    let mut x = input("x", "int", Binding::Node { node: pick });
    let key = |parameter| ParamKey::Explicit { parameter };
    x.overrides = vec![Override {
        key: key(which),
        value: "a".into(),
    }];
    g.add_node("taking", None, vec![x], "int").unwrap();
    let mut e = engine(g.build().unwrap());
    e.set_parameters(vec![
        (key(p), Some("1".into())),
        (key(q), Some("2".into())),
        (key(which), Some("b".into())),
    ]);
    let ran = finish(&mut e);
    let mut ran_nodes = nodes(&ran);
    ran_nodes.sort();
    // `a` and `pick` for the override, `b` and `pick` for the root.
    assert_eq!(ran_nodes, [0, 1, 2, 2, 3]);
    assert_eq!(e.graph().parameter_set(NodeId(3)), &[key(p)].into());
    // Only what the override chooses counts.
    e.set_parameter(key(q), Some("3".into()));
    assert_eq!(nodes(&finish(&mut e)), [1, 2]);
    e.set_parameter(key(p), Some("4".into()));
    assert_eq!(nodes(&finish(&mut e)), [0, 2, 3]);
}

/// `c(method)`, to be confirmed, `b(c)` and `a(override(b, method="exact"))`,
/// with what the override affects, or not (`k`, which only `b` uses).
fn confirming_upstream(overridden: ParamKey) -> Engine {
    let mut g = GraphBuilder::new();
    let method = g.add_parameter("str", Some("method".into()));
    let k = g.add_parameter("str", Some("k".into()));
    let one = |name: &str, parameter| input(name, "float", Binding::Parameter { parameter });
    let c = g
        .add_node("c", None, vec![one("method", method)], "float")
        .unwrap();
    g.nodes[c.0].confirm = true;
    let from = |node| input("x", "float", Binding::Node { node });
    let b = g
        .add_node("b", None, vec![from(c), one("k", k)], "float")
        .unwrap();
    let mut through = from(b);
    through.overrides = vec![Override {
        key: overridden,
        value: "other".into(),
    }];
    g.add_node("a", None, vec![through], "float").unwrap();
    let mut e = engine(g.build().unwrap());
    // `method` and `tolerance` of [`solving`] are `method` and `k` here.
    e.set_parameters(vec![
        (METHOD, Some("own".into())),
        (TOLERANCE, Some("1".into())),
    ]);
    e
}

#[test]
fn a_call_asked_for_by_an_override_is_listed_to_be_confirmed() {
    let mut e = confirming_upstream(METHOD);
    let calls = e.confirmations();
    // The user's own first, then the one of the override.
    let consumers: Vec<_> = calls.iter().map(|c| c.consumer).collect();
    assert_eq!(consumers, [None, Some(NodeId(2))]);
    let [own, asked] = &calls[..] else {
        panic!("{calls:?}");
    };
    assert_eq!((asked.node, asked.context), (NodeId(0), ROOT));
    assert_eq!(asked.overridden[0].value.as_deref(), Some("other"));
    assert_eq!(asked.params[0].value.as_deref(), Some("other"));
    assert_eq!(own.params[0].value.as_deref(), Some("own"));

    // Confirming one does not confirm the other.
    e.confirm(own.run);
    finish(&mut e);
    assert!(matches!(e.node_states()[1], NodeState::Done { .. }));
    let left = e.confirmations();
    assert_eq!(left.len(), 1);
    assert_eq!(left[0].run, asked.run);
    e.confirm(asked.run);
    finish(&mut e);
    assert!(matches!(e.node_states()[2], NodeState::Done { .. }));
    assert!(e.confirmations().is_empty());
}

#[test]
fn an_override_which_does_not_reach_a_confirm_node_shares_its_call() {
    let mut e = confirming_upstream(TOLERANCE);
    let calls = e.confirmations();
    assert_eq!(calls.len(), 1, "{calls:?}");
    assert_eq!(calls[0].consumer, None);
    e.confirm(calls[0].run);
    finish(&mut e);
    assert!(matches!(e.node_states()[2], NodeState::Done { .. }));
}

#[test]
fn what_waits_for_an_overridden_result_says_so() {
    let mut e = solving(false, false, "fast");
    // `solve`, for the override and for the user's values.
    let ran = requested(&mut e);
    assert_eq!(ran.len(), 2);
    // Only the overridden one is what `compare` waits for.
    e.done(ran[1].0, output("x"));
    let listed = e.upcoming();
    assert_eq!(listed.len(), 1);
    let (context, call) = &listed[0];
    assert_eq!((call.node.0, *context), (COMPARE, ROOT));
    assert_eq!(call.waits_for, Some(NodeId(SOLVE)));
}

#[test]
fn what_overrides_a_disabled_node_is_disabled() {
    let mut e = solving(false, false, "fast");
    finish(&mut e);
    e.set_disabled_nodes(["solve".to_owned()].into());
    let by = NodeState::Disabled {
        node: NodeId(SOLVE),
    };
    assert_eq!(e.node_states(), [by.clone(), by]);
    assert!(finish(&mut e).is_empty());
    e.set_disabled_nodes(BTreeSet::new());
    assert!(!finish(&mut e).is_empty());
    assert!(matches!(e.node_states()[COMPARE], NodeState::Done { .. }));
}

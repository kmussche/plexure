//! Nodes which are switched off, by name or in the code.

use super::*;

fn off(e: &mut Engine, names: &[&str]) {
    e.set_disabled_nodes(names.iter().map(|&n| n.to_owned()).collect());
}

fn disabled(node: usize) -> NodeState {
    NodeState::Disabled { node: NodeId(node) }
}

/// Finishes every run which is asked for; returns the nodes run.
fn finish(e: &mut Engine) -> Vec<usize> {
    let mut ran = Vec::new();
    loop {
        let new = runs(e);
        if new.is_empty() {
            return ran;
        }
        for (run, node) in new {
            e.done(run, output("1"));
            ran.push(node);
        }
    }
}

/// compute; bar(p); baz(p, bar); after(baz)
fn ready() -> Engine {
    let mut e = engine(sample());
    e.set_parameter(P, Some("1".into()));
    finish(&mut e);
    e
}

fn done(e: &Engine) -> Vec<bool> {
    let states = e.node_states().iter();
    states
        .map(|s| matches!(s, NodeState::Done { .. }))
        .collect()
}

#[test]
fn what_is_downstream_is_disabled_too_and_computed_again_once_enabled() {
    let mut e = ready();
    off(&mut e, &["bar"]);
    let states = e.node_states();
    assert_eq!(states[1..], [disabled(1), disabled(1), disabled(1)]);
    assert!(done(&e)[0]);
    // Results are let go, and nothing of them is run, also for new values.
    assert!(!forgotten(&e.take_requests()).is_empty());
    e.set_parameter(P, Some("2".into()));
    assert_eq!(finish(&mut e), [0usize; 0]);
    off(&mut e, &["bar", "compute"]);
    assert_eq!(e.node_states()[0], disabled(0));
    off(&mut e, &[]);
    let mut ran = finish(&mut e);
    ran.sort_unstable();
    assert_eq!(ran, [0, 1, 2, 3]);
    assert_eq!(done(&e), [true; 4]);
}

#[test]
fn a_run_underway_of_a_node_which_is_disabled_is_stale() {
    let mut e = engine(sample());
    e.set_parameter(P, Some("1".into()));
    let underway = runs(&mut e);
    let bar = underway.iter().find(|r| r.1 == 1).unwrap().0;
    off(&mut e, &["bar"]);
    assert!(e.is_stale(bar));
    e.done(bar, output("late"));
    assert_eq!(e.node_states()[1], disabled(1));
}

#[test]
fn a_node_disabled_in_the_code_stays_so() {
    let mut graph = GraphBuilder::new();
    let first = graph.add_node("first", None, vec![], "int").unwrap();
    graph
        .add_node(
            "second",
            None,
            vec![input("x", "int", Binding::Node { node: first })],
            "int",
        )
        .unwrap();
    graph.nodes[first.0].disabled = true;
    let mut e = engine(graph.build().unwrap());
    assert_eq!(e.node_states(), [disabled(0), disabled(0)]);
    off(&mut e, &[]);
    assert_eq!(finish(&mut e), [0usize; 0]);
}

#[test]
fn kept_results_are_there_again_once_enabled() {
    let mut e = engine(chain(Some(0), true));
    set(&mut e, "1");
    work(&mut e);
    off(&mut e, &["first"]);
    assert_eq!(e.node_states(), [disabled(0), disabled(0)]);
    off(&mut e, &[]);
    assert_eq!(results(&e)[1], cached("1@1"));
}

#[test]
fn only_the_branch_in_use_disables() {
    // `pick` takes `a` or `b` by a parameter which says `a`.
    let mut e = picking(true, false);
    finish(&mut e);
    let names: Vec<String> = e.graph().nodes().iter().map(|n| n.name.clone()).collect();
    off(&mut e, &[&names[1]]);
    assert_eq!(e.node_states()[1], disabled(1));
    assert!(done(&e)[2], "{:?}", e.node_states());
    off(&mut e, &[&names[0]]);
    assert_eq!(e.node_states()[2], disabled(0));
    e.set_parameter(explicit(2), Some("b".into()));
    finish(&mut e);
    assert!(done(&e)[2], "{:?}", e.node_states());
}

#[test]
fn a_node_with_an_input_not_connected_is_disabled() {
    let mut graph = GraphBuilder::new();
    let open = graph
        .add_node(
            "open",
            None,
            vec![input("data", "int", Binding::Unconnected)],
            "int",
        )
        .unwrap();
    graph
        .add_node(
            "after",
            None,
            vec![input("x", "int", Binding::Node { node: open })],
            "int",
        )
        .unwrap();
    let mut e = engine(graph.build().unwrap());
    assert_eq!(finish(&mut e), [0usize; 0]);
    assert_eq!(e.node_states(), [disabled(0), disabled(0)]);
}

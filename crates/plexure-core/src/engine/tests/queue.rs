//! At most a number of runs of functions are underway at once, and when more
//! are ready, those of what the user looks at come first.

use super::*;

/// `n0` to `n4`, which need nothing.
fn independent() -> Graph {
    let mut g = GraphBuilder::new();
    for i in 0..5 {
        g.add_node(format!("n{i}"), None, vec![], "float").unwrap();
    }
    g.build().unwrap()
}

/// `free` (needs nothing), `up` (needs nothing) and `down(up)`.
fn chain() -> Graph {
    let mut g = GraphBuilder::new();
    g.add_node("free", None, vec![], "float").unwrap();
    let up = g.add_node("up", None, vec![], "float").unwrap();
    let from = input("u", "float", Binding::Node { node: up });
    g.add_node("down", None, vec![from], "float").unwrap();
    g.build().unwrap()
}

/// An engine for `graph`, which may run `max` runs at once; what is `visible`
/// and `demanded` is told before.
fn limited(graph: Graph, max: usize, visible: &[&str], demanded: &[&str]) -> Engine {
    let mut e = Engine::default();
    e.set_max_runs(max);
    e.set_visible(&names(visible));
    e.set_demand(&names(demanded));
    e.set_graph(graph);
    e
}

/// Finishes the oldest run and returns the nodes which start then.
fn next(e: &mut Engine) -> Vec<usize> {
    let run = e.active().next().expect("a run underway").run;
    e.done(run, output("x"));
    runs(e).into_iter().map(|(_, node)| node).collect()
}

#[test]
fn only_as_many_runs_start_as_places_there_are() {
    let mut e = limited(independent(), 2, &[], &[]);
    assert_eq!(runs(&mut e), [(0, 0), (1, 1)]);
    assert_eq!(e.active().count(), 2);
    assert_eq!(e.queued(), 3);
    // The others wait, as pending, without being asked for.
    assert_eq!(e.node_states()[2], NodeState::Pending);
    assert_eq!(next(&mut e), [2]);
    assert_eq!(next(&mut e), [3]);
    assert_eq!(next(&mut e), [4]);
    assert_eq!(e.queued(), 0);
    assert_eq!(next(&mut e), Vec::<usize>::new());
}

#[test]
fn what_is_in_front_comes_first_then_what_is_in_view_then_the_rest() {
    let mut e = limited(independent(), 1, &["n3"], &["n4", "n3"]);
    assert_eq!(runs(&mut e), [(0, 3)]);
    assert_eq!(next(&mut e), [4]);
    // The others by their order, as nothing tells them apart.
    assert_eq!(next(&mut e), [0]);
    assert_eq!(next(&mut e), [1]);
    assert_eq!(next(&mut e), [2]);
}

#[test]
fn what_a_result_in_front_needs_comes_before_unrelated_nodes() {
    let mut e = limited(chain(), 1, &["down"], &[]);
    // `up` is later in the graph than `free`, but `down` is in front.
    assert_eq!(runs(&mut e), [(0, 1)]);
    assert_eq!(next(&mut e), [2]);
    assert_eq!(next(&mut e), [0]);
}

#[test]
fn what_has_waited_longer_goes_first_among_equals() {
    let mut e = limited(independent(), 1, &[], &[]);
    assert_eq!(runs(&mut e), [(0, 0)]);
    // Told to compute again, in the order the user chose.
    e.recompute(NodeId(3));
    e.recompute(NodeId(2));
    e.take_requests();
    let mut order = Vec::new();
    for _ in 0..4 {
        order.extend(next(&mut e));
    }
    // 1 and 4 were ready first; those recomputed wait behind in their order.
    assert_eq!(order, [1, 2, 3, 4]);
}

#[test]
fn a_run_which_is_stale_has_its_place_until_it_ends() {
    let mut e = Engine::default();
    e.set_max_runs(1);
    e.set_graph(sample());
    assert_eq!(runs(&mut e), [(0, 0)]);
    e.done(0, output("0"));
    e.set_parameter(P, Some("1".into()));
    assert_eq!(runs(&mut e), [(1, 1)]);
    e.set_parameter(P, Some("2".into()));
    assert!(e.is_stale(1));
    // Not started: its place is taken.
    assert!(runs(&mut e).is_empty());
    assert_eq!(e.node_states()[1], NodeState::Pending);
    assert_eq!(e.queued(), 1);
    e.done(1, output("old"));
    assert_eq!(runs(&mut e).len(), 1);
}

#[test]
fn background_waits_for_the_foreground_and_comes_last() {
    let mut e = limited(sample(), 2, &[], &[]);
    assert_eq!(runs(&mut e), [(0, 0)]);
    e.set_parameter(P, Some("1".into()));
    // A job's combination wants what the root wants for another value.
    let values = BTreeMap::from([(P, Some("2".to_owned()))]);
    e.set_context(1, ROOT, values, Priority::Background, BTreeSet::new())
        .unwrap();
    e.set_demand_in(1, &names(&["after"]));
    // There is a place for it, but the root has work.
    assert_eq!(runs(&mut e), [(1, 1)]);
    assert_eq!(e.active().count(), 2);
    e.done(0, output("0"));
    assert!(runs(&mut e).is_empty());
    e.done(1, output("1"));
    assert_eq!(runs(&mut e), [(2, 2)]);
    e.done(2, output("2"));
    assert_eq!(runs(&mut e), [(3, 3)]);
    assert!(e.foreground_busy());
    e.done(3, output("3"));
    // The child at last.
    assert_eq!(runs(&mut e), [(4, 1)]);
}

#[test]
fn what_is_in_front_of_a_context_below_the_root_counts() {
    let mut e = limited(independent(), 1, &[], &[]);
    let setting = BTreeMap::new();
    e.set_context(1, ROOT, setting, Priority::Foreground, BTreeSet::new())
        .unwrap();
    // The root's own order, until what the context has in front says more.
    let first = runs(&mut e);
    assert_eq!(first, [(0, 0)]);
    e.set_demand_in(1, &names(&["n4"]));
    e.set_visible_in(1, &names(&["n4"]));
    assert_eq!(next(&mut e), [4]);
}

#[test]
fn changing_what_is_in_front_orders_the_queue_and_stops_nothing() {
    let mut e = limited(independent(), 1, &[], &[]);
    assert_eq!(runs(&mut e), [(0, 0)]);
    e.set_visible(&names(&["n2"]));
    let requests = e.take_requests();
    assert!(requests.is_empty(), "{requests:?}");
    assert!(!e.is_stale(0));
    assert_eq!(next(&mut e), [2]);
    e.set_visible(&names(&["n4"]));
    assert_eq!(next(&mut e), [4]);
    assert_eq!(next(&mut e), [1]);
}

#[test]
fn a_higher_cap_starts_what_waits_and_a_lower_one_stops_nothing() {
    let mut e = limited(independent(), 1, &[], &[]);
    assert_eq!(runs(&mut e), [(0, 0)]);
    e.set_max_runs(3);
    assert_eq!(runs(&mut e), [(1, 1), (2, 2)]);
    e.set_max_runs(1);
    assert!(e.take_requests().is_empty());
    assert_eq!(e.active().count(), 3);
    // Nothing more until the runs are down to the cap.
    assert!(next(&mut e).is_empty());
    assert!(next(&mut e).is_empty());
    assert_eq!(next(&mut e), [3]);
    // Never none.
    e.set_max_runs(0);
    assert_eq!(e.max_runs(), 1);
}

#[test]
fn loading_stored_results_takes_no_place() {
    let mut e = limited(independent(), 1, &[], &[]);
    runs(&mut e);
    assert_eq!(e.active().count(), 1);
    assert_eq!(e.underway().len(), 1);
}

#[test]
fn a_call_which_was_confirmed_is_not_asked_about_again_while_it_waits() {
    let mut g = GraphBuilder::new();
    g.add_node("busy", None, vec![], "float").unwrap();
    let ask = g.add_node("ask", None, vec![], "float").unwrap();
    g.nodes[ask.0].confirm = true;
    let mut e = Engine::default();
    e.set_max_runs(1);
    e.set_graph(g.build().unwrap());
    // The ticket of the call took the first number.
    assert_eq!(runs(&mut e), [(1, 0)]);
    let NodeState::Blocked { run: ticket, .. } = e.node_states()[1] else {
        panic!("it asks");
    };
    e.confirm(ticket);
    // Waiting for a place, not asking again.
    assert_eq!(e.node_states()[1], NodeState::Pending);
    e.set_visible(&names(&["busy"]));
    assert_eq!(e.node_states()[1], NodeState::Pending);
    assert_eq!(next(&mut e), [1]);
}

#[test]
fn the_engine_of_a_browser_runs_one_at_a_time() {
    let e = Engine::follower(independent(), 100);
    assert_eq!(e.max_runs(), 1);
    assert!(Engine::default().max_runs() > DEFAULT_MAX_RUNS);
}

/// What is still to start: `(node, waits for)`.
fn upcoming(e: &Engine) -> Vec<(usize, Option<usize>)> {
    let entries = e.upcoming().into_iter();
    entries
        .map(|(_, call)| (call.node.0, call.waits_for.map(|n| n.0)))
        .collect()
}

#[test]
fn what_is_queued_and_what_waits_upstream_is_listed() {
    let mut e = limited(chain(), 1, &[], &[]);
    assert_eq!(runs(&mut e), [(0, 0)]);
    // `up` waits for a place, `down` for `up`.
    assert_eq!(upcoming(&e), [(1, None), (2, Some(1))]);
    assert_eq!(next(&mut e), [1]);
    assert_eq!(upcoming(&e), [(2, Some(1))]);
    assert_eq!(next(&mut e), [2]);
    assert_eq!(upcoming(&e), []);
}

#[test]
fn what_is_queued_is_listed_in_the_order_it_starts() {
    let mut e = limited(independent(), 1, &["n3"], &["n4", "n3"]);
    assert_eq!(runs(&mut e), [(0, 3)]);
    let listed: Vec<usize> = upcoming(&e).into_iter().map(|(node, _)| node).collect();
    let mut started = Vec::new();
    for _ in 0..listed.len() {
        started.extend(next(&mut e));
    }
    assert_eq!(listed, started);
    assert_eq!(listed, [4, 0, 1, 2]);
}

#[test]
fn what_waits_for_a_confirmation_upstream_is_listed_but_not_the_call_itself() {
    let mut g = GraphBuilder::new();
    let up = g.add_node("up", None, vec![], "float").unwrap();
    let from = input("u", "float", Binding::Node { node: up });
    g.add_node("down", None, vec![from], "float").unwrap();
    g.nodes[up.0].confirm = true;
    let e = limited(g.build().unwrap(), 1, &[], &[]);
    // `up` is among the confirmations.
    assert_eq!(e.confirmations().len(), 1);
    assert_eq!(upcoming(&e), [(1, Some(0))]);
}

#[test]
fn what_is_missing_a_value_is_not_listed() {
    let mut g = GraphBuilder::new();
    let x = input("x", "float", Binding::Implicit);
    let up = g.add_node("up", None, vec![x], "float").unwrap();
    let from = input("u", "float", Binding::Node { node: up });
    g.add_node("down", None, vec![from], "float").unwrap();
    let e = limited(g.build().unwrap(), 1, &[], &[]);
    assert_eq!(upcoming(&e), []);
}

#[test]
fn contexts_sharing_a_call_list_it_once() {
    let mut e = limited(chain(), 1, &[], &[]);
    e.set_context(
        1,
        ROOT,
        BTreeMap::new(),
        Priority::Foreground,
        BTreeSet::new(),
    )
    .unwrap();
    e.set_demand_in(1, &names(&["down"]));
    assert_eq!(upcoming(&e), [(1, None), (2, Some(1))]);
}

use super::*;
use crate::database::{Cell, Results, Stored, Table};
use crate::graph::GraphBuilder;
use crate::graph::ResultKind;
use crate::graph::{DefaultValue, Input, Storage};
use crate::table::{Column, TableInfo};
use crate::value::Choices;
use std::sync::{Arc, Mutex};

fn input(name: &str, ty: &str, binding: Binding) -> Input {
    Input {
        name: name.into(),
        ty: ty.into(),
        binding,
        default: None,
        choices: None,
        transform: None,
        overrides: Vec::new(),
    }
}

const P: ParamKey = ParamKey::Explicit {
    parameter: ParamId(0),
};

/// compute; bar(p); baz(p, bar); after(baz)
fn sample() -> Graph {
    let mut g = GraphBuilder::new();
    g.add_node("compute", None, vec![], "int").unwrap();
    let p = g.add_parameter("float", None);
    let bound = Binding::Parameter { parameter: p };
    let bar = g
        .add_node(
            "bar",
            None,
            vec![input("x", "float", bound.clone())],
            "float",
        )
        .unwrap();
    let baz = g
        .add_node(
            "baz",
            None,
            vec![
                input("y", "float", bound),
                input("z", "float", Binding::Node { node: bar }),
            ],
            "float",
        )
        .unwrap();
    g.add_node(
        "after",
        None,
        vec![input("v", "float", Binding::Node { node: baz })],
        "float",
    )
    .unwrap();
    g.build().unwrap()
}

fn engine(graph: Graph) -> Engine {
    let mut e = Engine::default();
    e.set_graph(graph);
    e
}

fn output(text: &str) -> Output {
    Output {
        text: text.into(),
        ty: "float".into(),
        mismatch: false,
        ..Output::default()
    }
}

fn failure() -> Failure {
    Failure {
        message: "boom".into(),
        details: "trace".into(),
        ..Default::default()
    }
}

/// `(run, node)` of the run requests.
fn runs(e: &mut Engine) -> Vec<(RunId, usize)> {
    e.take_requests()
        .into_iter()
        .filter_map(|r| match r {
            Request::Run { run, node, .. } => Some((run, node)),
            _ => None,
        })
        .collect()
}

#[test]
fn runs_nodes_in_dependency_order_once_values_are_there() {
    let mut e = engine(sample());
    assert_eq!(runs(&mut e), [(0, 0)]); // no parameters: runs on load
    assert_eq!(e.node_states()[1], NodeState::Waiting);
    assert_eq!(e.node_states()[3], NodeState::Waiting);

    e.set_parameter(P, Some("2".into()));
    assert_eq!(runs(&mut e), [(1, 1)]);
    assert_eq!(e.node_states()[2], NodeState::Pending);
    assert_eq!(e.node_states()[3], NodeState::Pending);

    e.done(1, output("4.0"));
    assert_eq!(
        e.take_requests(),
        [Request::Run {
            run: 2,
            node: 2,
            args: vec![
                Arg::Value {
                    name: "y".into(),
                    ty: "float".into(),
                    text: "2".into()
                },
                Arg::Result {
                    name: "z".into(),
                    run: 1
                },
            ],
            dark: false,
            store: None,
            debug: None,
        }]
    );
    // Entering the same value again changes nothing.
    e.set_parameter(P, Some("2".into()));
    assert!(e.take_requests().is_empty());
}

#[test]
fn changed_input_makes_runs_stale_and_discards_their_results() {
    let mut e = engine(sample());
    e.set_parameter(P, Some("1".into()));
    runs(&mut e);
    e.set_parameter(P, Some("2".into()));
    assert_eq!(runs(&mut e), [(2, 1)]);
    let stale: Vec<_> = e.active().filter(|a| a.stale).map(|a| a.run).collect();
    assert_eq!(stale, [1]);

    e.done(1, output("old"));
    assert_eq!(e.take_requests(), [Request::Forget { runs: vec![1] }]);
    assert_eq!(e.node_states()[1], NodeState::Running { run: 2 });
    assert_eq!(e.node_states()[2], NodeState::Pending);
}

#[test]
fn failures_stop_downstream_nodes() {
    let mut e = engine(sample());
    e.set_parameter(P, Some("1".into()));
    runs(&mut e);
    e.failed(1, failure());
    assert!(runs(&mut e).is_empty());
    let upstream = NodeState::UpstreamFailed { node: NodeId(1) };
    assert_eq!(e.node_states()[2], upstream);
    assert_eq!(e.node_states()[3], upstream);
    // A new value tries again.
    e.set_parameter(P, Some("3".into()));
    assert_eq!(runs(&mut e), [(2, 1)]);
    assert_eq!(e.node_states()[3], NodeState::Pending);
}

#[test]
fn invalid_values_clear_the_outputs_and_an_empty_field_enters_nothing() {
    let mut e = engine(sample());
    e.set_parameter(P, Some("1".into()));
    runs(&mut e);
    e.done(1, output("2.0"));
    e.set_parameter(P, Some("abc".into()));
    assert!(e.params()[0].state.error.is_some());
    assert_eq!(e.node_states()[1], NodeState::Waiting);
    assert_eq!(e.node_states()[3], NodeState::Waiting);
    let invalid = e.params()[0].state.clone();
    for nothing in [Some("".into()), None] {
        e.set_parameter(P, nothing);
        assert_eq!(e.params()[0].state, invalid);
    }
}

#[test]
fn lost_worker_fails_running_and_later_nodes() {
    let mut e = engine(sample());
    e.set_parameter(P, Some("1".into()));
    e.worker_lost(failure());
    assert!(matches!(e.node_states()[0], NodeState::Failed { .. }));
    assert_eq!(e.active().count(), 0);
    e.set_parameter(P, Some("2".into()));
    assert!(matches!(e.node_states()[1], NodeState::Failed { .. }));
    assert!(e.take_requests().is_empty());
}

fn with_default(ty: &str, texts: &[Option<&str>]) -> Graph {
    let mut g = GraphBuilder::new();
    let p = g.add_parameter(ty, Some("p".into()));
    for (i, text) in texts.iter().enumerate() {
        let mut x = input("x", ty, Binding::Parameter { parameter: p });
        x.default = Some(DefaultValue {
            text: text.map(str::to_owned),
            repr: None,
        });
        g.add_node(format!("n{i}"), None, vec![x], ty).unwrap();
    }
    g.build().unwrap()
}

#[test]
fn defaults_prefill_when_they_agree() {
    let e = engine(with_default("int", &[Some("3"), Some("3")]));
    assert_eq!(e.params()[0].state.text.as_deref(), Some("3"));
    let e = engine(with_default("int", &[Some("3"), Some("4")]));
    assert_eq!(e.params()[0].state.text, None);
    let e = engine(with_default("str", &[Some("")]));
    assert_eq!(e.params()[0].state.text.as_deref(), Some(""));
    assert!(matches!(e.node_states()[0], NodeState::Running { .. }));
}

#[test]
fn unsupported_parameters_rely_on_python_defaults() {
    let mut e = engine(with_default("list", &[None]));
    assert_eq!(
        e.take_requests(),
        [Request::Run {
            run: 0,
            node: 0,
            args: vec![],
            dark: false,
            store: None,
            debug: None,
        }]
    );
    let mut g = GraphBuilder::new();
    g.add_node(
        "n",
        None,
        vec![input("x", "list", Binding::Implicit)],
        "int",
    )
    .unwrap();
    assert_eq!(
        engine(g.build().unwrap()).node_states(),
        [NodeState::Waiting]
    );
}

fn with_choices(options: &[&str], multiple: bool) -> Graph {
    let mut g = GraphBuilder::new();
    let p = g.add_parameter("Color", Some("p".into()));
    g.parameters[p.0].choices = Some(Choices {
        options: options.iter().map(|&o| o.to_owned()).collect(),
        multiple,
    });
    let x = input("x", "Color", Binding::Parameter { parameter: p });
    g.add_node("n", None, vec![x], "int").unwrap();
    g.build().unwrap()
}

#[test]
fn choices_are_sent_as_indices() {
    let mut e = engine(with_choices(&["R", "G", "B"], false));
    assert!(runs(&mut e).is_empty());
    e.set_parameter(P, Some("G".into()));
    let choice = |indices: &[u32], multiple| Request::Run {
        run: 0,
        node: 0,
        args: vec![Arg::Choice {
            name: "x".into(),
            indices: indices.to_vec(),
            multiple,
        }],
        dark: false,
        store: None,
        debug: None,
    };
    assert_eq!(e.take_requests(), [choice(&[1], false)]);
    e.set_parameter(P, Some("X".into()));
    assert!(e.params()[0].state.error.is_some());

    // For flags, choosing none is a value.
    let mut e = engine(with_choices(&["R", "W"], true));
    e.set_parameter(P, Some("".into()));
    assert_eq!(e.take_requests(), [choice(&[], true)]);
    e.set_parameter(P, None);
    assert_eq!(e.params()[0].state.text.as_deref(), Some(""));
}

#[test]
fn reload_drops_choices_that_are_gone() {
    let mut e = engine(with_choices(&["R", "G"], false));
    e.set_parameter(P, Some("G".into()));
    e.set_graph(with_choices(&["G", "B"], false));
    assert_eq!(e.params()[0].state.text.as_deref(), Some("G"));
    e.set_graph(with_choices(&["B"], false));
    assert_eq!(e.params()[0].state, ParamState::default());
}

#[test]
fn forgotten_values_are_not_carried_over_and_run_ids_stay_unique() {
    let mut e = engine(sample());
    e.set_parameter(P, Some("5".into()));
    let before = runs(&mut e);
    e.forget_values();
    e.set_graph(sample());
    assert_eq!(e.params()[0].state.text, None);
    let after = runs(&mut e);
    assert!(after[0].0 > before.last().unwrap().0);
}

fn saved(label: &str, ty: &str, text: Option<&str>) -> SavedValue {
    SavedValue {
        label: label.into(),
        ty: ty.into(),
        text: text.map(str::to_owned),
        entered: true,
        limits: None,
    }
}

#[test]
fn saved_values_replace_defaults_of_a_new_graph() {
    let graph = || with_default("int", &[Some("3")]);
    let mut e = Engine::default();
    e.set_graph_with(graph(), &[saved("p", "int", Some("7"))]);
    assert_eq!(e.saved_values(), [saved("p", "int", Some("7"))]);
    assert_eq!(runs(&mut e), [(0, 0)]);

    // Unset stays unset, invalid stays invalid, another type does not apply.
    for (text, ty, expected) in [
        (None, "int", None),
        (Some("x"), "int", Some("x")),
        (Some("9"), "float", Some("3")),
    ] {
        let mut e = Engine::default();
        e.set_graph_with(graph(), &[saved("p", ty, text)]);
        assert_eq!(e.params()[0].state.text.as_deref(), expected);
        assert_eq!(e.params()[0].state.error.is_some(), text == Some("x"));
    }
}

#[test]
fn nodes_with_parameters_are_held_until_released() {
    let mut e = Engine::default();
    e.hold();
    e.set_graph(sample());
    assert_eq!(runs(&mut e), [(0, 0)]); // no parameters
    e.release(&[saved("scale", "float", Some("1"))]);
    assert!(runs(&mut e).is_empty()); // no parameter of that name

    let mut e = Engine::default();
    e.hold();
    e.set_graph(with_default("int", &[Some("3")]));
    assert!(runs(&mut e).is_empty());
    assert_eq!(e.node_states(), [NodeState::Pending]);
    e.release(&[saved("p", "int", Some("5"))]);
    assert!(matches!(
        e.take_requests().as_slice(),
        [Request::Run { args, .. }]
            if matches!(args.as_slice(), [Arg::Value { text, .. }] if text == "5")
    ));
    // Only the first release restores.
    e.release(&[saved("p", "int", Some("6"))]);
    assert_eq!(e.params()[0].state.text.as_deref(), Some("5"));
}

#[test]
fn reload_keeps_values_of_matching_parameters() {
    let mut e = engine(sample());
    e.set_parameter(P, Some("5".into()));
    e.set_graph(sample());
    assert_eq!(e.params()[0].state.text.as_deref(), Some("5"));
    assert!(matches!(e.node_states()[1], NodeState::Running { .. }));

    let mut other_type = GraphBuilder::new();
    other_type.add_parameter("int", None);
    e.set_graph(other_type.build().unwrap());
    assert_eq!(e.params()[0].state.text, None);
}

#[test]
fn figures_are_drawn_again_in_other_colors() {
    let mut e = engine(sample());
    e.set_parameter(P, Some("2".into()));
    let figures = |text: &str| Output {
        figures: true,
        ..output(text)
    };
    assert_eq!(runs(&mut e), [(0, 0), (1, 1)]);
    e.done(0, output("42"));
    e.done(1, figures("plot"));
    assert_eq!(runs(&mut e), [(2, 2)]);
    e.done(2, output("1.0"));
    assert_eq!(runs(&mut e), [(3, 3)]);

    // The node with the figure and what depends on it, not the others.
    e.set_dark(true);
    let requests = e.take_requests();
    assert!(matches!(
        requests[..],
        [
            Request::Forget { .. },
            Request::Run {
                node: 1,
                dark: true,
                ..
            }
        ]
    ));
    assert!(matches!(e.node_states()[0], NodeState::Done { .. }));
    assert_eq!(e.node_states()[2], NodeState::Pending);
    assert!(e.active().any(|a| a.node == NodeId(3) && a.stale));
    e.set_dark(true);
    assert!(e.take_requests().is_empty());

    // Colors changing while drawing: drawn again.
    e.set_dark(false);
    e.done(4, figures("plot"));
    assert!(matches!(
        e.take_requests()[..],
        [
            Request::Forget { .. },
            Request::Run {
                node: 1,
                dark: false,
                ..
            }
        ]
    ));
}

/// compute; bar(p); and in the browser: show(bar, p); more(show); free()
fn browser_sample() -> Graph {
    let mut g = GraphBuilder::new();
    let p = g.add_parameter("float", None);
    let bound = Binding::Parameter { parameter: p };
    g.add_node("compute", None, vec![], "int").unwrap();
    let bar = g
        .add_node(
            "bar",
            None,
            vec![input("x", "float", bound.clone())],
            "float",
        )
        .unwrap();
    let show = g
        .add_node(
            "show",
            None,
            vec![
                input("a", "float", Binding::Node { node: bar }),
                input("b", "float", bound),
            ],
            "float",
        )
        .unwrap();
    g.nodes[show.0].browser = true;
    let more = input("v", "float", Binding::Node { node: show });
    let more = g.add_node("more", None, vec![more], "float");
    g.nodes[more.unwrap().0].browser = true;
    let free = g.add_node("free", None, vec![], "float").unwrap();
    g.nodes[free.0].browser = true;
    g.build().unwrap()
}

#[test]
fn the_server_leaves_browser_nodes_to_browsers() {
    let mut e = Engine::new(Place::Server);
    e.set_graph(browser_sample());
    assert_eq!(runs(&mut e), [(0, 0)]);
    assert_eq!(e.node_states()[2..], [const { NodeState::Browser }; 3]);
    e.set_parameter(P, Some("1".into()));
    assert_eq!(runs(&mut e), [(1, 1)]);
    e.done(1, output("1"));
    assert!(runs(&mut e).is_empty());
    e.worker_lost(failure());
    assert_eq!(e.node_states()[2], NodeState::Browser);

    // Without browsers, as in the native UI, all run in one place.
    let mut e = engine(browser_sample());
    assert_eq!(runs(&mut e), [(0, 4), (1, 0)]);
}

#[test]
fn a_browser_computes_browser_nodes_from_what_the_server_says() {
    let mut server = Engine::new(Place::Server);
    server.set_graph(browser_sample());
    let mut e = Engine::follower(browser_sample(), 100);
    // Browsers have one place; it is the order which this is about.
    e.set_max_runs(8);
    assert!(runs(&mut e).is_empty());
    let follow = |e: &mut Engine, server: &Engine, held| {
        e.follow(
            &server.params(),
            server.node_states(),
            held,
            false,
            server.flushes(),
        );
    };

    follow(&mut e, &server, false);
    assert_eq!(runs(&mut e), [(100, 4)]); // without inputs
    assert_eq!(e.node_states()[2], NodeState::Waiting);

    server.set_parameter(P, Some("1".into()));
    follow(&mut e, &server, false);
    assert_eq!(e.node_states()[2], NodeState::Pending);
    assert!(runs(&mut e).is_empty());
    server.done(1, output("2"));
    follow(&mut e, &server, false);
    let requests = e.take_requests();
    assert!(matches!(
        requests.as_slice(),
        [Request::Run { run: 101, node: 2, args, .. }]
            if matches!(args[0], Arg::Result { run: 1, .. })
    ));
    e.done(101, output("3"));
    assert_eq!(runs(&mut e), [(102, 3)]);
    // Nothing changed.
    follow(&mut e, &server, false);
    assert!(e.take_requests().is_empty());

    // A new value: what depends on it is dropped, and stale runs can be too.
    server.set_parameter(P, Some("5".into()));
    follow(&mut e, &server, false);
    assert_eq!(e.take_requests(), [Request::Forget { runs: vec![101] }]);
    assert_eq!(e.node_states()[2], NodeState::Pending);
    assert!(e.is_stale(102) && !e.is_stale(100));
    e.abandon(102);
    assert_eq!(e.active().count(), 1);

    // Held back as long as the server is.
    let mut held = Engine::follower(browser_sample(), 0);
    follow(&mut held, &engine_with_value(), true);
    assert_eq!(runs(&mut held), [(0, 4)]);
}

fn engine_with_value() -> Engine {
    let mut e = Engine::new(Place::Server);
    e.set_graph(browser_sample());
    e.set_parameter(P, Some("1".into()));
    e.done(1, output("2"));
    e
}

#[test]
fn a_server_computes_browser_nodes_only_without_browsers() {
    let mut graph = GraphBuilder::new();
    let data = graph.add_node("data", None, vec![], "int").unwrap();
    let input = crate::graph::Input {
        name: "data".into(),
        ty: "int".into(),
        binding: Binding::Node { node: data },
        default: None,
        choices: None,
        transform: None,
        overrides: Vec::new(),
    };
    let show = graph.add_node("show", None, vec![input], "int").unwrap();
    graph.nodes[show.0].browser = true;
    let mut engine = Engine::new(Place::Server);
    engine.set_graph(graph.build().unwrap());
    engine.done(0, Output::default());
    engine.take_requests();
    assert_eq!(engine.node_states()[1], NodeState::Browser);

    engine.set_without_browsers(true);
    let run = match engine.node_states()[1] {
        NodeState::Running { run } => run,
        ref other => panic!("{other:?}"),
    };
    assert!(matches!(engine.take_requests()[..], [Request::Run { .. }]));
    engine.done(run, Output::default());
    assert!(matches!(engine.node_states()[1], NodeState::Done { .. }));

    // Back to the browsers: the server forgets its result.
    engine.set_without_browsers(false);
    assert_eq!(engine.node_states()[1], NodeState::Browser);
    assert_eq!(
        engine.take_requests(),
        [Request::Forget { runs: vec![run] }]
    );
    assert!(matches!(engine.node_states()[0], NodeState::Done { .. }));
}

/// `first(x)` and `second(first)`, keeping results as said.
fn chain(first: Option<usize>, second: bool) -> Graph {
    let mut g = GraphBuilder::new();
    let x = input("x", "float", Binding::Implicit);
    let a = g.add_node("first", None, vec![x], "float").unwrap();
    let v = input("v", "float", Binding::Node { node: a });
    let b = g.add_node("second", None, vec![v], "float").unwrap();
    let storage = |cache, cache_size| Storage {
        cache,
        cache_size,
        ..Storage::default()
    };
    g.nodes[a.0].storage = storage(first.is_some(), first.filter(|&n| n > 0));
    g.nodes[b.0].storage = storage(second, None);
    g.build().unwrap()
}

const X: ParamKey = ParamKey::Implicit {
    node: NodeId(0),
    input: 0,
};

fn set(e: &mut Engine, text: &str) {
    e.set_parameter(X, Some(text.into()));
}

/// Where each node's result came from, with its text; `None` if not done.
fn results(e: &Engine) -> Vec<Option<(Origin, String)>> {
    e.node_states()
        .iter()
        .map(|state| match state {
            NodeState::Done { output, origin, .. } => Some((*origin, output.text.clone())),
            _ => None,
        })
        .collect()
}

fn computed(text: &str) -> Option<(Origin, String)> {
    Some((Origin::Computed, text.into()))
}

fn cached(text: &str) -> Option<(Origin, String)> {
    Some((Origin::Cache, text.into()))
}

/// Finishes every run, with the node and value as the text; returns the nodes
/// which ran.
fn work(e: &mut Engine) -> Vec<usize> {
    let mut ran = Vec::new();
    loop {
        let new = runs(e);
        if new.is_empty() {
            return ran;
        }
        for (run, node) in new {
            let x = e.params()[0].state.text.clone().unwrap_or_default();
            e.done(run, output(&format!("{node}@{x}")));
            ran.push(node);
        }
    }
}

fn forgotten(requests: &[Request]) -> Vec<RunId> {
    let runs = requests.iter().filter_map(|r| match r {
        Request::Forget { runs } => Some(runs.clone()),
        _ => None,
    });
    runs.flatten().collect()
}

#[test]
fn kept_results_are_used_instead_of_calling_the_function() {
    let mut e = engine(chain(Some(0), false));
    set(&mut e, "1");
    assert_eq!(work(&mut e), [0, 1]);
    set(&mut e, "2");
    // What is kept is not forgotten.
    assert_eq!(forgotten(&e.take_requests()), [1]);
    set(&mut e, "3");
    assert_eq!(runs(&mut e).len(), 1);
    set(&mut e, "1.0");
    // The same value; what depends on it is computed all the same.
    assert_eq!(results(&e), [cached("0@1"), None]);
    assert_eq!(work(&mut e), [1]);
    assert_eq!(results(&e), [cached("0@1"), computed("1@1.0")]);

    // A reload empties the cache.
    e.set_graph(chain(Some(0), false));
    assert_eq!(work(&mut e), [0, 1]);
}

#[test]
fn a_kept_result_does_not_wait_for_what_is_upstream() {
    let mut e = engine(chain(None, true));
    set(&mut e, "1");
    work(&mut e);
    set(&mut e, "2");
    work(&mut e);
    set(&mut e, "1");
    // Not lazy: the first node runs again.
    assert_eq!(results(&e), [None, cached("1@1")]);
    let first = runs(&mut e);
    assert_eq!(first.len(), 1);
    e.failed(first[0].0, failure());
    assert_eq!(results(&e), [None, cached("1@1")]);
}

#[test]
fn stale_results_are_kept_and_failures_are_not() {
    let mut e = engine(chain(Some(0), true));
    set(&mut e, "1");
    let one = runs(&mut e)[0].0;
    set(&mut e, "2");
    let two = runs(&mut e)[0].0;
    e.done(one, output("one"));
    assert!(forgotten(&e.take_requests()).is_empty());
    e.failed(two, failure());
    set(&mut e, "1");
    assert_eq!(results(&e)[0], cached("one"));
    set(&mut e, "2");
    assert_eq!(results(&e)[0], None);

    // One for the current values, computed for them before.
    let mut e = engine(chain(None, true));
    set(&mut e, "1");
    work(&mut e);
    set(&mut e, "2");
    let first = runs(&mut e)[0].0;
    e.done(first, output("a"));
    let second = runs(&mut e)[0].0;
    set(&mut e, "3");
    assert_eq!(results(&e), [None, None]);
    e.done(second, output("b"));
    set(&mut e, "2");
    assert_eq!(results(&e), [None, cached("b")]);
}

#[test]
fn only_the_last_used_are_kept() {
    let mut e = engine(chain(Some(2), false));
    for x in ["1", "2", "1", "3"] {
        set(&mut e, x);
        work(&mut e);
    }
    set(&mut e, "1");
    assert_eq!(results(&e)[0], cached("0@1"));
    set(&mut e, "2");
    assert_eq!(results(&e)[0], None);
}

#[test]
fn recomputing_does_not_use_what_is_kept() {
    let mut e = engine(chain(Some(0), true));
    set(&mut e, "1");
    work(&mut e);
    set(&mut e, "2");
    work(&mut e);
    e.recompute(NodeId(0));
    assert_eq!(e.flushes().recomputed.len(), 2);
    assert_eq!(results(&e), [None, None]);
    assert_eq!(work(&mut e), [0, 1]);
    // The other values are still there.
    set(&mut e, "1");
    assert_eq!(results(&e), [cached("0@1"), cached("1@1")]);

    // Only from the node on.
    e.recompute(NodeId(1));
    assert_eq!(work(&mut e), [1]);
    assert_eq!(results(&e), [cached("0@1"), computed("1@1")]);

    // Neither after failing.
    e.recompute(NodeId(0));
    let run = runs(&mut e)[0].0;
    e.failed(run, failure());
    set(&mut e, "2");
    set(&mut e, "1");
    assert_eq!(results(&e)[0], None);
}

#[test]
fn a_run_from_before_recomputing_is_not_kept() {
    let mut e = engine(chain(Some(0), false));
    set(&mut e, "1");
    let old = runs(&mut e)[0].0;
    e.recompute(NodeId(0));
    let new = runs(&mut e)[0].0;
    e.done(new, output("new"));
    e.done(old, output("old"));
    set(&mut e, "2");
    set(&mut e, "1");
    assert_eq!(results(&e)[0], cached("new"));
}

#[test]
fn clearing_removes_what_is_kept_but_not_what_is_shown() {
    let mut e = engine(chain(Some(0), true));
    set(&mut e, "1");
    work(&mut e);
    set(&mut e, "2");
    work(&mut e);
    e.take_requests();
    e.clear_results(NodeId(0));
    // Those not shown.
    assert_eq!(forgotten(&e.take_requests()), [0, 1]);
    assert_eq!(results(&e), [computed("0@2"), computed("1@2")]);
    set(&mut e, "1");
    assert_eq!(forgotten(&e.take_requests()), [2, 3]);
    assert_eq!(results(&e), [None, None]);
}

#[test]
fn figures_are_kept_for_both_themes() {
    let mut e = engine(chain(Some(0), false));
    set(&mut e, "1");
    let draw = |e: &mut Engine, text: &str| {
        let (run, node) = runs(e)[0];
        assert_eq!(node, 0);
        let figures = Output {
            figures: true,
            ..output(text)
        };
        e.done(run, figures);
        runs(e);
    };
    draw(&mut e, "light");
    e.set_dark(true);
    draw(&mut e, "dark");
    e.set_dark(false);
    assert_eq!(results(&e)[0], cached("light"));
    e.set_dark(true);
    assert_eq!(results(&e)[0], cached("dark"));
}

#[test]
fn a_lost_worker_loses_what_it_kept() {
    let mut e = engine(chain(Some(0), false));
    set(&mut e, "1");
    work(&mut e);
    e.worker_lost(failure());
    set(&mut e, "2");
    set(&mut e, "1");
    assert!(matches!(e.node_states()[0], NodeState::Failed { .. }));
}

#[test]
fn nothing_kept_is_used_while_held() {
    let mut e = Engine::default();
    e.hold();
    e.set_graph(chain(Some(0), false));
    assert_eq!(e.node_states()[0], NodeState::Waiting);
    e.release(&[]);
    set(&mut e, "1");
    assert_eq!(work(&mut e), [0, 1]);
}

#[test]
fn a_browser_follows_what_the_server_was_told_to_drop() {
    let mut graph = browser_sample().to_builder();
    graph.nodes[4].storage = Storage {
        cache: true,
        ..Storage::default()
    };
    let mut server = Engine::new(Place::Server);
    server.set_graph(graph.clone().build().unwrap());
    let mut e = Engine::follower(graph.build().unwrap(), 100);
    let follow = |e: &mut Engine, server: &Engine| {
        e.follow(
            &server.params(),
            server.node_states(),
            false,
            false,
            server.flushes(),
        );
    };
    follow(&mut e, &server);
    let run = runs(&mut e)[0].0;
    e.done(run, output("free"));

    server.recompute(NodeId(4));
    follow(&mut e, &server);
    let again = runs(&mut e)[0].0;
    assert_ne!(again, run);
    assert!(forgotten(&e.take_requests()).is_empty());
    e.done(again, output("again"));
    // Only once.
    follow(&mut e, &server);
    assert!(runs(&mut e).is_empty());

    // A browser computing again does not count.
    e.recompute(NodeId(4));
    assert_eq!(e.flushes(), server.flushes());
    let third = runs(&mut e)[0].0;
    e.done(third, output("third"));
    e.take_requests();
    server.clear_results(NodeId(4));
    follow(&mut e, &server);
    assert!(runs(&mut e).is_empty());
}

/// A database in memory, by table name and row.
#[derive(Clone, Debug, Default)]
struct Fake(Arc<Mutex<FakeState>>);

#[derive(Debug, Default)]
struct FakeState {
    rows: Vec<(String, Vec<Cell>, Stored)>,
    /// Of the rows of tables which have them, by table name and row.
    files: BTreeMap<(String, String), Files>,
    /// Results whose files were to be removed.
    discarded: Vec<Stored>,
    loads: usize,
    broken: bool,
    memory: crate::annotations::Memory,
}

impl Fake {
    fn check(&self) -> Result<std::sync::MutexGuard<'_, FakeState>, String> {
        let state = self.0.lock().unwrap();
        if state.broken {
            return Err("broken".into());
        }
        Ok(state)
    }
}

impl Results for Fake {
    fn annotations(
        &mut self,
        _: &crate::annotations::Table,
    ) -> Result<Vec<crate::annotations::Row>, String> {
        Ok(self.0.lock().unwrap().memory.saved.clone())
    }

    fn drafts(
        &mut self,
        _: &crate::annotations::Table,
    ) -> Result<Vec<crate::annotations::Draft>, String> {
        Ok(self.0.lock().unwrap().memory.drafts.clone())
    }

    fn put_draft(
        &mut self,
        _: &crate::annotations::Table,
        draft: &crate::annotations::Draft,
    ) -> Result<i64, String> {
        Ok(self.0.lock().unwrap().memory.put_draft(draft))
    }

    fn remove_draft(&mut self, _: &crate::annotations::Table, id: i64) -> Result<(), String> {
        self.0.lock().unwrap().memory.remove_draft(id);
        Ok(())
    }

    fn save_drafts(
        &mut self,
        _: &crate::annotations::Table,
    ) -> Result<Vec<crate::annotations::Row>, String> {
        Ok(self.0.lock().unwrap().memory.save_drafts())
    }

    fn revert_drafts(&mut self, _: &crate::annotations::Table) -> Result<(), String> {
        self.0.lock().unwrap().memory.drafts.clear();
        Ok(())
    }

    fn load(&mut self, table: &Table, row: &[Cell]) -> Result<Option<(Stored, Files)>, String> {
        self.0.lock().unwrap().loads += 1;
        let state = self.check()?;
        let mut rows = state.rows.iter();
        let found = rows.find(|(name, r, _)| *name == table.name && r == row);
        let files = state.files.get(&(table.name.clone(), format!("{row:?}")));
        Ok(found.map(|(.., result)| (result.clone(), files.cloned().unwrap_or_default())))
    }

    fn save(
        &mut self,
        table: &Table,
        row: &[Cell],
        result: &Stored,
        files: &Files,
    ) -> Result<(), String> {
        let mut state = self.check()?;
        if table.files {
            let at = (table.name.clone(), format!("{row:?}"));
            state.files.insert(at, files.clone());
        }
        state
            .rows
            .retain(|(name, r, _)| *name != table.name || r != row);
        let name = table.name.clone();
        state.rows.push((name, row.to_vec(), result.clone()));
        Ok(())
    }

    fn discard(&mut self, _: &Table, result: &Stored) {
        self.0.lock().unwrap().discarded.push(result.clone());
    }

    fn count(&mut self, table: &Table) -> Result<u64, String> {
        let state = self.check()?;
        let rows = state.rows.iter().filter(|(name, ..)| *name == table.name);
        Ok(rows.count() as u64)
    }

    fn read(
        &mut self,
        table: &Table,
        _: Option<(usize, bool)>,
        offset: u64,
        limit: Option<u64>,
    ) -> Result<Vec<Vec<Cell>>, String> {
        let state = self.check()?;
        let rows = state.rows.iter().filter(|(name, ..)| *name == table.name);
        let rows = rows.filter_map(|(_, row, result)| {
            let Stored::Value(cell) = result else {
                return None;
            };
            Some(row.iter().chain([cell]).cloned().collect())
        });
        let limit = limit.map_or(usize::MAX, |l| l as usize);
        Ok(rows.skip(offset as usize).take(limit).collect())
    }

    fn read_keys(
        &mut self,
        table: &Table,
        _: Option<(usize, bool)>,
        offset: u64,
        limit: Option<u64>,
    ) -> Result<Vec<Vec<Cell>>, String> {
        let state = self.check()?;
        let rows = state.rows.iter().filter(|(name, ..)| *name == table.name);
        let rows = rows.map(|(_, row, _)| row.clone());
        let limit = limit.map_or(usize::MAX, |l| l as usize);
        Ok(rows.skip(offset as usize).take(limit).collect())
    }

    fn clear(&mut self, table: &Table) -> Result<(), String> {
        self.check()?.rows.retain(|(name, ..)| *name != table.name);
        Ok(())
    }

    fn replace(&mut self, table: &Table) -> Result<u64, String> {
        let mut state = self.check()?;
        let before = state.rows.len();
        state.rows.retain(|(name, ..)| *name != table.name);
        Ok((before - state.rows.len()) as u64)
    }
}

/// `first(x)` and `second(first)`, the second one kept in `fake`.
fn persisted(fake: &Fake, cache: bool) -> Engine {
    let mut g = chain(None, false).to_builder();
    let storage = Storage {
        cache,
        persist: true,
        version: Some("1".into()),
        ..Storage::default()
    };
    g.nodes[1].storage = storage;
    let g = g.build().unwrap();
    let table = crate::database::table(&g, NodeId(1), "a.py").unwrap();
    let mut e = Engine::default();
    e.set_database(Some(Database {
        annotations: Default::default(),
        disabled: Default::default(),
        results: Box::new(fake.clone()),
        tables: [(NodeId(1), Ok(table))].into(),
        mismatched: Default::default(),
        data: None,
    }));
    e.set_graph(g);
    e
}

/// As the worker answers for the second node.
fn stored(value: &str) -> Output {
    Output {
        value: Some(Written::Value(value.into())),
        ..output(value)
    }
}

/// The value the database gave for the second node, with its run.
fn loaded(e: &mut Engine) -> Option<(RunId, Written)> {
    e.take_requests().into_iter().find_map(|r| match r {
        Request::Load {
            run,
            node: 1,
            value,
            ..
        } => Some((run, value)),
        _ => None,
    })
}

/// Computes both nodes, the second one to `value`.
fn both(e: &mut Engine, value: &str) {
    let first = runs(e);
    e.done(first[0].0, output("first"));
    let second = runs(e);
    e.done(second[0].0, stored(value));
}

/// `experiment(x)`, kept in `fake`; `summary`, which queries it and keeps its
/// own results in memory and there; and `report(summary)`, cached.
fn queried(fake: &Fake) -> Engine {
    let mut g = GraphBuilder::new();
    let x = input("x", "float", Binding::Implicit);
    let experiment = g.add_node("experiment", None, vec![x], "float").unwrap();
    let all = input(
        "all",
        "polars.DataFrame",
        Binding::Query {
            node: experiment,
            what: Query::History,
        },
    );
    let summary = g.add_node("summary", None, vec![all], "float").unwrap();
    let s = input("s", "float", Binding::Node { node: summary });
    let report = g.add_node("report", None, vec![s], "float").unwrap();
    let storage = |cache, persist: bool| Storage {
        cache,
        persist,
        version: persist.then(|| "1".into()),
        ..Storage::default()
    };
    g.nodes[experiment.0].storage = storage(false, true);
    g.nodes[summary.0].storage = storage(true, true);
    g.nodes[report.0].storage = storage(true, false);
    let tables = [experiment, summary].map(|n| {
        (
            n,
            Ok(crate::database::table(&g.clone().build().unwrap(), n, "a.py").unwrap()),
        )
    });
    let mut e = Engine::default();
    e.set_database(Some(Database {
        annotations: Default::default(),
        disabled: Default::default(),
        results: Box::new(fake.clone()),
        tables: tables.into(),
        mismatched: Default::default(),
        data: None,
    }));
    e.set_graph(g.build().unwrap());
    e
}

/// The runs asked for, by node, with how many rows a query gave each; loads
/// are `None`.
fn asked(e: &mut Engine) -> BTreeMap<usize, (RunId, Option<usize>)> {
    let requests = e.take_requests().into_iter();
    requests
        .filter_map(|request| match request {
            Request::Run {
                run, node, args, ..
            } => {
                let rows = args.iter().find_map(|arg| match arg {
                    Arg::History { data, .. } => Some(data.values[0].len()),
                    _ => None,
                });
                Some((node, (run, Some(rows.unwrap_or_default()))))
            }
            Request::Load { run, node, .. } => Some((node, (run, None))),
            _ => None,
        })
        .collect()
}

fn answer(e: &mut Engine, run: RunId, value: &str) {
    e.done(run, stored(value));
}

#[test]
fn queries_do_not_wait_and_run_again_when_the_data_changes() {
    let fake = Fake::default();
    let mut e = queried(&fake);
    // Without a value for `x`, with nothing stored.
    let first = asked(&mut e);
    assert_eq!(first.keys().collect::<Vec<_>>(), [&1]);
    assert_eq!(first[&1].1, Some(0));
    answer(&mut e, first[&1].0, "0.0");
    let report = asked(&mut e);
    answer(&mut e, report[&2].0, "0.0");

    // Not while it is computed.
    set(&mut e, "1");
    let experiment = asked(&mut e);
    assert_eq!(experiment.keys().collect::<Vec<_>>(), [&0]);
    assert!(matches!(e.node_states()[1], NodeState::Done { .. }));
    answer(&mut e, experiment[&0].0, "10.0");
    assert!(matches!(e.node_states()[2], NodeState::Pending));
    let summary = asked(&mut e);
    assert_eq!(summary[&1].1, Some(1));
    answer(&mut e, summary[&1].0, "1.0");
    let report = asked(&mut e);
    answer(&mut e, report[&2].0, "1.0");

    // The same result again: what is computed from it stays.
    set(&mut e, "2");
    set(&mut e, "1");
    let again = asked(&mut e);
    assert!(!again.contains_key(&1), "{again:?}");
    assert!(matches!(e.node_states()[1], NodeState::Done { .. }));
    assert_eq!(e.digests().len(), 1);
}

#[test]
fn results_computed_from_data_are_kept_by_it() {
    let fake = Fake::default();
    let mut e = queried(&fake);
    let first = asked(&mut e);
    answer(&mut e, first[&1].0, "0.0");
    let report = asked(&mut e);
    answer(&mut e, report[&2].0, "0.0");
    set(&mut e, "1");
    let experiment = asked(&mut e);
    answer(&mut e, experiment[&0].0, "10.0");
    let summary = asked(&mut e);
    answer(&mut e, summary[&1].0, "1.0");
    let report = asked(&mut e);
    answer(&mut e, report[&2].0, "1.0");

    // Clearing the queried node brings back the data there was at first, and
    // with it what was kept in memory, also downstream. Summary's own
    // stored results are cleared only with itself.
    e.clear_results(NodeId(0));
    assert_eq!(
        results(&e)[1..],
        [cached("0.0"), cached("0.0")],
        "{:?}",
        e.node_states()
    );
    assert!(asked(&mut e).is_empty());

    // And the database finds them across graphs.
    let mut e = queried(&fake);
    let loaded = asked(&mut e);
    assert_eq!(loaded[&1].1, None);
}

#[test]
fn a_node_which_cannot_be_queried_fails_the_query() {
    let fake = Fake::default();
    let mut e = queried(&fake);
    let graph = e.graph().clone();
    e.set_database(Some(Database {
        annotations: Default::default(),
        disabled: Default::default(),
        results: Box::new(fake.clone()),
        tables: [(NodeId(0), Err("no".into()))].into(),
        mismatched: Default::default(),
        data: None,
    }));
    e.set_graph(graph);
    let NodeState::Failed { failure } = &e.node_states()[1] else {
        panic!("{:?}", e.node_states());
    };
    assert_eq!(failure.message, "cannot query `experiment`: no");
    assert!(matches!(
        e.node_states()[2],
        NodeState::UpstreamFailed { .. }
    ));
}

#[test]
fn the_database_keeps_results_across_graphs() {
    let fake = Fake::default();
    let mut e = persisted(&fake, false);
    set(&mut e, "1");
    both(&mut e, "10.0");
    assert_eq!(fake.0.lock().unwrap().rows.len(), 1);
    // The value is not shown to UIs.
    assert!(matches!(
        &e.node_states()[1],
        NodeState::Done { output, .. } if output.value.is_none()
    ));

    let mut e = persisted(&fake, false);
    set(&mut e, "1.0");
    let (run, value) = loaded(&mut e).unwrap();
    assert_eq!(value, Written::Value("10.0".into()));
    // Loading is not running a function.
    assert_eq!(e.active().count(), 1);
    assert!(matches!(e.node_states()[1], NodeState::Running { .. }));
    e.done(run, output("10.0"));
    assert_eq!(results(&e)[1], Some((Origin::Database, "10.0".into())));
    assert!(e.warnings().is_empty());
    // Without a cache it is read again.
    set(&mut e, "2");
    set(&mut e, "1");
    assert!(loaded(&mut e).is_some());
}

#[test]
fn what_the_database_had_is_cached_and_it_is_asked_once() {
    let fake = Fake::default();
    both(
        &mut {
            let mut e = persisted(&fake, false);
            set(&mut e, "1");
            e
        },
        "10.0",
    );
    let mut e = persisted(&fake, true);
    set(&mut e, "1");
    let (run, _) = loaded(&mut e).unwrap();
    e.done(run, output("10.0"));
    set(&mut e, "2");
    let asked = fake.0.lock().unwrap().loads;
    // Not again while nothing changes.
    e.set_dark(true);
    e.set_dark(false);
    assert_eq!(fake.0.lock().unwrap().loads, asked);
    set(&mut e, "1");
    assert_eq!(results(&e)[1], cached("10.0"));
    assert_eq!(fake.0.lock().unwrap().loads, asked);
}

#[test]
fn recomputing_replaces_and_clearing_removes_rows() {
    let fake = Fake::default();
    let mut e = persisted(&fake, false);
    set(&mut e, "1");
    both(&mut e, "10.0");
    e.recompute(NodeId(1));
    let again = runs(&mut e);
    assert_eq!(again.len(), 1);
    e.done(again[0].0, stored("11.0"));
    assert_eq!(
        fake.0.lock().unwrap().rows[0].2,
        Stored::Value(Cell::Real(11.0))
    );
    e.clear_results(NodeId(0));
    assert!(fake.0.lock().unwrap().rows.is_empty());
}

#[test]
fn clearing_a_table_which_no_longer_fits_makes_it_again() {
    let fake = Fake::default();
    let mut e = persisted(&fake, false);
    set(&mut e, "1");
    both(&mut e, "10.0");
    // The graph changed since: the table there no longer fits.
    let graph = e.graph().clone();
    fake.0.lock().unwrap().loads = 0;
    let table = crate::database::table(&graph, NodeId(1), "a.py").unwrap();
    let mismatched = crate::database::Mismatched { table, rows: 1 };
    let mut e = Engine::default();
    e.set_database(Some(Database {
        annotations: Default::default(),
        disabled: Default::default(),
        results: Box::new(fake.clone()),
        tables: [(NodeId(1), Err("other columns".into()))].into(),
        mismatched: [(NodeId(1), mismatched)].into(),
        data: None,
    }));
    e.set_graph(graph);
    set(&mut e, "1");
    both(&mut e, "20.0");
    // Computed, but neither read nor stored.
    assert_eq!(fake.0.lock().unwrap().loads, 0);
    assert_eq!(
        fake.0.lock().unwrap().rows[0].2,
        Stored::Value(Cell::Real(10.0))
    );
    assert_eq!(e.resettable(), [(NodeId(1), 1)].into());
    assert_eq!(e.disabled().len(), 1);

    // Clearing the node upstream clears it too.
    e.clear_results(NodeId(0));
    assert!(e.resettable().is_empty() && e.disabled().is_empty());
    assert!(fake.0.lock().unwrap().rows.is_empty());
    assert!(e.warnings().is_empty(), "{:?}", e.warnings());
    // It is computed again, only it, and kept.
    assert_eq!(results(&e)[0], computed("first"));
    let again = runs(&mut e);
    assert_eq!(again.iter().map(|r| r.1).collect::<Vec<_>>(), [1]);
    e.done(again[0].0, stored("20.0"));
    assert_eq!(
        fake.0.lock().unwrap().rows[0].2,
        Stored::Value(Cell::Real(20.0))
    );
    // Clearing again only empties the table.
    e.clear_results(NodeId(1));
    assert!(fake.0.lock().unwrap().rows.is_empty());
    assert!(runs(&mut e).is_empty());
}

#[test]
fn a_table_which_cannot_be_made_again_says_why() {
    let fake = Fake::default();
    let graph = persisted(&fake, false).graph().clone();
    let table = crate::database::table(&graph, NodeId(1), "a.py").unwrap();
    let mut e = Engine::default();
    e.set_database(Some(Database {
        annotations: Default::default(),
        disabled: Default::default(),
        results: Box::new(fake.clone()),
        tables: [(NodeId(1), Err("other columns".into()))].into(),
        mismatched: [(NodeId(1), crate::database::Mismatched { table, rows: 3 })].into(),
        data: None,
    }));
    e.set_graph(graph);
    fake.0.lock().unwrap().broken = true;
    e.clear_results(NodeId(1));
    let warning = e.warnings().get(&NodeId(1)).cloned().unwrap_or_default();
    assert!(warning.contains("cannot clear"), "{warning}");
    assert_eq!(e.resettable(), [(NodeId(1), 3)].into());
}

#[test]
fn results_which_cannot_be_stored_say_why() {
    let fake = Fake::default();
    let mut e = persisted(&fake, true);
    let warning = |e: &Engine| e.warnings().get(&NodeId(1)).cloned().unwrap_or_default();
    set(&mut e, "nan");
    assert!(warning(&e).contains("NaN"), "{}", warning(&e));
    both(&mut e, "1.0");
    assert!(warning(&e).contains("NaN"), "{}", warning(&e));
    set(&mut e, "1");
    assert_eq!(warning(&e), "");
    let first = runs(&mut e);
    e.done(first[0].0, output("first"));
    let second = runs(&mut e);
    let mismatch = Output {
        mismatch: true,
        ..output("x")
    };
    e.done(second[0].0, mismatch);
    assert!(warning(&e).contains("annotation"), "{}", warning(&e));
    // Said again with the result from the cache.
    set(&mut e, "2");
    set(&mut e, "1");
    assert!(warning(&e).contains("annotation"), "{}", warning(&e));
    assert!(fake.0.lock().unwrap().rows.is_empty());

    fake.0.lock().unwrap().broken = true;
    runs(&mut e);
    set(&mut e, "3");
    assert!(warning(&e).contains("cannot read"), "{}", warning(&e));
    both(&mut e, "3.0");
    assert!(warning(&e).contains("cannot write"), "{}", warning(&e));
    e.clear_results(NodeId(1));
    assert!(warning(&e).contains("cannot clear"), "{}", warning(&e));
}

#[test]
fn a_stale_run_is_stored_for_its_values() {
    let fake = Fake::default();
    let mut e = persisted(&fake, false);
    set(&mut e, "1");
    let first = runs(&mut e);
    e.done(first[0].0, output("first"));
    let slow = runs(&mut e)[0].0;
    set(&mut e, "2");
    runs(&mut e);
    set(&mut e, "1");
    runs(&mut e);
    // It is what the node is waiting for.
    e.done(slow, stored("10.0"));
    let (run, value) = loaded(&mut e).unwrap();
    assert_eq!(value, Written::Value("10.0".into()));
    e.done(run, output("10.0"));
    assert!(results(&e)[1].is_some());
}

/// `first(x)` and `second(first)`, the second one an array kept in `fake`.
fn persisted_array(fake: &Fake) -> Engine {
    let mut g = chain(None, false).to_builder();
    g.nodes[1].returns = "numpy.ndarray".into();
    g.nodes[1].stored_as = Some(ResultKind::Array);
    let storage = Storage {
        persist: true,
        version: Some("1".into()),
        ..Storage::default()
    };
    g.nodes[1].storage = storage;
    let g = g.build().unwrap();
    let table = crate::database::table(&g, NodeId(1), "a.py").unwrap();
    let mut e = Engine::default();
    e.set_database(Some(Database {
        annotations: Default::default(),
        disabled: Default::default(),
        results: Box::new(fake.clone()),
        tables: [(NodeId(1), Ok(table))].into(),
        mismatched: Default::default(),
        data: Some("/data".into()),
    }));
    e.set_graph(g);
    e
}

fn written(value: Written) -> Output {
    Output {
        value: Some(value),
        ..output("array")
    }
}

/// Runs the first node and returns the run of the second and where it is to
/// write.
fn run_second(e: &mut Engine) -> (RunId, Option<StoreTo>) {
    let first = runs(e);
    e.done(first[0].0, output("first"));
    e.take_requests()
        .into_iter()
        .find_map(|r| match r {
            Request::Run {
                run,
                node: 1,
                store,
                ..
            } => Some((run, store)),
            _ => None,
        })
        .unwrap()
}

#[test]
fn other_types_are_written_by_the_worker() {
    let fake = Fake::default();
    let mut e = persisted_array(&fake);
    set(&mut e, "1");
    let (run, store) = run_second(&mut e);
    let store = store.unwrap();
    assert_eq!(store.data, "/data");
    assert!(store.folder.starts_with("second@1-"), "{}", store.folder);
    e.done(run, written(Written::File("x".into())));
    assert_eq!(fake.0.lock().unwrap().rows[0].2, Stored::File("x".into()));

    let mut e = persisted_array(&fake);
    set(&mut e, "1");
    let load = e.take_requests().into_iter().find_map(|r| match r {
        Request::Load { value, data, .. } => Some((value, data)),
        _ => None,
    });
    assert_eq!(
        load,
        Some((Written::File("x".into()), Some("/data".into())))
    );
}

#[test]
fn a_result_which_cannot_be_loaded_is_computed_instead() {
    let fake = Fake::default();
    let mut e = persisted_array(&fake);
    set(&mut e, "1");
    let (run, _) = run_second(&mut e);
    e.done(run, written(Written::File("old".into())));

    let mut e = persisted_array(&fake);
    set(&mut e, "1");
    let requests = e.take_requests();
    let load = requests.iter().find_map(|r| match r {
        Request::Load { run, .. } => Some(*run),
        _ => None,
    });
    e.failed(load.unwrap(), failure());
    // The first node was already running.
    let first = requests.iter().find_map(|r| match r {
        Request::Run { run, node: 0, .. } => Some(*run),
        _ => None,
    });
    assert_eq!(e.node_states()[1], NodeState::Pending);
    let warning = &e.warnings()[&NodeId(1)];
    assert!(warning.contains("cannot load") && warning.contains("boom"));
    e.done(first.unwrap(), output("first"));
    let again = runs(&mut e);
    assert_eq!(again[0].1, 1);
    e.done(again[0].0, written(Written::File("new".into())));
    assert_eq!(fake.0.lock().unwrap().rows[0].2, Stored::File("new".into()));
    // Said until the values change.
    assert!(e.warnings().contains_key(&NodeId(1)));
}

#[test]
fn files_of_results_which_are_not_stored_are_discarded() {
    let fake = Fake::default();
    let mut e = persisted_array(&fake);
    set(&mut e, "1");
    let (run, _) = run_second(&mut e);
    // Computed again meanwhile: the run's result is not wanted.
    e.recompute(NodeId(1));
    e.done(run, written(Written::File("early".into())));
    assert_eq!(
        fake.0.lock().unwrap().discarded,
        [Stored::File("early".into())]
    );
    let (run, _) = runs(&mut e).pop().unwrap();
    e.done(run, written(Written::Error("too odd".into())));
    assert_eq!(e.warnings()[&NodeId(1)], "not stored: too odd");

    e.recompute(NodeId(1));
    let (run, _) = runs(&mut e).pop().unwrap();
    fake.0.lock().unwrap().broken = true;
    e.done(run, written(Written::File("late".into())));
    let state = fake.0.lock().unwrap();
    assert_eq!(state.discarded.last(), Some(&Stored::File("late".into())));
    assert!(state.rows.is_empty());
}

/// load(); bounds(load) -> Parameter[float]; select(t: bounds); show(select)
fn defined(cache: bool) -> Graph {
    let mut g = GraphBuilder::new();
    let load = g.add_node("load", None, vec![], "float").unwrap();
    let x = input("x", "float", Binding::Node { node: load });
    let bounds = g
        .add_node("bounds", None, vec![x], "Parameter[float]")
        .unwrap();
    let p = g.add_parameter("float", Some("bounds".into()));
    g.parameters[p.0].source = Some(bounds);
    let t = input("t", "float", Binding::Parameter { parameter: p });
    let select = g.add_node("select", None, vec![t], "float").unwrap();
    g.nodes[select.0].storage = Storage {
        cache,
        ..Storage::default()
    };
    let v = input("v", "float", Binding::Node { node: select });
    g.add_node("show", None, vec![v], "float").unwrap();
    g.build().unwrap()
}

/// Finishes the run of a node defining a parameter.
fn bounds(e: &mut Engine, run: RunId, max: &str, default: Option<&str>) {
    let limits = Limits {
        min: Some("0.0".into()),
        max: Some(max.into()),
        default: default.map(str::to_owned),
        ..Limits::default()
    };
    let output = Output {
        parameter: Some(Box::new(limits)),
        ..Output::default()
    };
    e.done(run, output);
}

/// Runs `load` and `bounds` (anew); returns the run of `bounds`.
fn run_bounds(e: &mut Engine) -> RunId {
    let [(load, 0)] = runs(e)[..] else {
        panic!("load runs first");
    };
    e.done(load, Output::default());
    let [(run, 1)] = runs(e)[..] else {
        panic!("then bounds");
    };
    run
}

#[test]
fn a_value_waits_for_the_node_saying_what_it_may_be() {
    let mut e = engine(defined(false));
    e.set_parameter(P, Some("2".into()));
    assert!(e.params()[0].pending);
    assert_eq!(e.node_states()[2], NodeState::Pending);
    let run = run_bounds(&mut e);
    bounds(&mut e, run, "3.0", None);
    assert!(!e.params()[0].pending);
    let [(select, 2)] = runs(&mut e)[..] else {
        panic!("select runs");
    };
    e.done(select, Output::default());
    let [(_, 3)] = runs(&mut e)[..] else {
        panic!("show runs");
    };

    // The node runs again: the result of the same value stays.
    e.recompute(NodeId(0));
    assert!(e.params()[0].pending);
    assert!(matches!(e.node_states()[2], NodeState::Done { .. }));
    let run = run_bounds(&mut e);
    bounds(&mut e, run, "5.0", None);
    assert!(runs(&mut e).is_empty());
    assert!(matches!(e.node_states()[2], NodeState::Done { .. }));

    // Until the value is not allowed any more, and again once it is.
    e.recompute(NodeId(0));
    let run = run_bounds(&mut e);
    bounds(&mut e, run, "1.0", None);
    assert!(e.params()[0].state.error.is_some());
    assert_eq!(e.node_states()[2], NodeState::Waiting);
    assert_eq!(e.node_states()[3], NodeState::Waiting);
    e.recompute(NodeId(0));
    let run = run_bounds(&mut e);
    bounds(&mut e, run, "2.0", None);
    assert_eq!(e.params()[0].state.error, None);
    assert!(matches!(runs(&mut e)[..], [(_, 2)]));
}

#[test]
fn a_default_is_followed_until_a_value_is_entered() {
    let mut e = engine(defined(false));
    let run = run_bounds(&mut e);
    bounds(&mut e, run, "9.0", Some("4.0"));
    assert_eq!(e.params()[0].state.text.as_deref(), Some("4.0"));
    e.take_requests();
    e.recompute(NodeId(0));
    let run = run_bounds(&mut e);
    bounds(&mut e, run, "9.0", Some("5.0"));
    assert_eq!(e.params()[0].state.text.as_deref(), Some("5.0"));
    e.take_requests();

    e.set_parameter(P, Some("1".into()));
    e.take_requests();
    e.recompute(NodeId(0));
    let run = run_bounds(&mut e);
    bounds(&mut e, run, "9.0", Some("6.0"));
    assert_eq!(e.params()[0].state.text.as_deref(), Some("1"));

    // What is saved restores both.
    let saved = e.saved_values();
    let mut e = Engine::default();
    e.set_graph_with(defined(false), &saved);
    assert_eq!(e.params()[0].state.text.as_deref(), Some("1"));
    assert!(e.params()[0].limits.is_some() && e.params()[0].pending);
}

#[test]
fn kept_results_do_not_wait_for_the_limits() {
    let mut e = engine(defined(true));
    e.set_parameter(P, Some("2".into()));
    let run = run_bounds(&mut e);
    bounds(&mut e, run, "3.0", None);
    let [(select, 2)] = runs(&mut e)[..] else {
        panic!("select runs");
    };
    e.done(select, Output::default());
    e.take_requests();
    e.set_parameter(P, Some("1".into()));
    e.take_requests();
    // The limits are being found again: what was kept is still shown.
    e.recompute(NodeId(0));
    e.set_parameter(P, Some("2".into()));
    assert!(e.params()[0].pending);
    assert!(matches!(
        e.node_states()[2],
        NodeState::Done {
            origin: Origin::Cache,
            ..
        }
    ));
}

#[test]
fn a_failed_node_defining_a_parameter_fails_what_needs_it() {
    let mut e = engine(defined(false));
    e.set_parameter(P, Some("2".into()));
    let run = run_bounds(&mut e);
    e.failed(run, failure());
    assert_eq!(
        e.node_states()[2],
        NodeState::UpstreamFailed { node: NodeId(1) }
    );
}

/// `frame`, whose column `id` sets `sample`, and `detail` computed from that.
fn selecting() -> Engine {
    let mut graph = GraphBuilder::new();
    let sample = graph.add_parameter("int", Some("sample".into()));
    let frame = graph
        .add_node("frame", None, vec![], "polars.DataFrame")
        .unwrap();
    let selector = crate::graph::Selector {
        column: "id".into(),
        parameter: sample,
    };
    graph.nodes[frame.0].select = vec![selector];
    let which = input("which", "int", Binding::Parameter { parameter: sample });
    graph.add_node("detail", None, vec![which], "int").unwrap();
    engine(graph.build().unwrap())
}

fn table_of(column: &str, dtype: &str) -> Output {
    Output {
        table: Some(TableInfo {
            rows: 3,
            array: false,
            columns: [Column {
                name: column.into(),
                dtype: dtype.into(),
            }]
            .into(),
        }),
        ..Output::default()
    }
}

/// Recent values kept in a list shared with the test.
#[derive(Debug, Default)]
struct Recents(Arc<Mutex<Vec<String>>>);

impl crate::recent::RecentValues for Recents {
    fn values(&mut self, _: &str, _: &str) -> Result<Vec<String>, String> {
        Ok(self.0.lock().unwrap().clone())
    }

    fn used(&mut self, _: &str, _: &str, value: &str, keep: u32) -> Result<(), String> {
        crate::recent::add(&mut self.0.lock().unwrap(), value, keep);
        Ok(())
    }

    fn forget(&mut self, _: &str, _: &str, value: &str) -> Result<(), String> {
        self.0.lock().unwrap().retain(|v| v != value);
        Ok(())
    }
}

#[test]
fn values_used_are_remembered() {
    let mut graph = GraphBuilder::new();
    let p = graph.add_parameter("str", Some("p".into()));
    graph
        .add_node(
            "a",
            None,
            vec![input("x", "str", Binding::Parameter { parameter: p })],
            "int",
        )
        .unwrap();
    graph.parameters[p.0].limits = Limits {
        keep_recent: Some(2),
        max_length: Some(3),
        ..Limits::default()
    };
    let graph = graph.build().unwrap();
    let stored = Arc::new(Mutex::new(vec!["old".to_owned()]));
    let mut e = Engine::default();
    e.set_recent_values(Some(Box::new(Recents(stored.clone()))));
    e.set_graph(graph.clone());
    let key = e.graph().parameter_keys()[0];
    assert_eq!(e.params()[0].recent, ["old"]);
    // What cannot be used is not, nor the empty text or unsetting.
    for text in [Some("long text"), Some(""), None, Some("a"), Some("b")] {
        e.set_parameter(key, text.map(str::to_owned));
    }
    assert_eq!(e.params()[0].recent, ["b", "a"]);
    e.set_parameters(vec![(key, Some("a".into()))]);
    assert_eq!(*stored.lock().unwrap(), ["a", "b"]);
    e.forget_recent(key, "a");
    assert_eq!(e.params()[0].recent, ["b"]);
    // Another engine reads them.
    let mut other = Engine::default();
    other.set_recent_values(Some(Box::new(Recents(stored))));
    other.set_graph(graph.clone());
    assert_eq!(other.params()[0].recent, ["b"]);
    // Without a database they last as long as the engine.
    let mut e = engine(graph.clone());
    e.set_parameter(key, Some("c".into()));
    e.set_graph(graph);
    assert_eq!(e.params()[0].recent, ["c"]);
}

#[test]
fn reset_gives_the_defaults_again_which_are_followed() {
    let mut e = engine(with_default("int", &[Some("3")]));
    let p = e.graph().parameter_keys()[0];
    let first = runs(&mut e)[0].0;
    e.set_parameter(p, Some("4".into()));
    runs(&mut e);
    e.reset_parameters();
    assert_eq!(e.params()[0].state.text.as_deref(), Some("3"));
    assert!(!e.params()[0].state.entered);
    let again = runs(&mut e);
    assert_eq!(again.len(), 1);
    assert!(again[0].0 > first);
    // Nothing to compute for what had the default already.
    e.reset_parameters();
    assert!(runs(&mut e).is_empty());
    // Which counts when the default changes.
    let saved = e.saved_values();
    let mut e = Engine::default();
    e.set_graph_with(with_default("int", &[Some("5")]), &saved);
    assert_eq!(e.params()[0].state.text.as_deref(), Some("5"));
}

#[test]
fn runs_which_end_say_what_they_were_of() {
    let mut e = engine(with_default("int", &[Some("3")]));
    let p = e.graph().parameter_keys()[0];
    let first = runs(&mut e)[0].0;
    e.set_parameter(p, Some("4".into()));
    let second = runs(&mut e)[0].0;
    assert!(e.take_ended().is_empty());
    // Its input changed while it ran.
    e.done(first, output("a"));
    e.failed(
        second,
        Failure {
            message: "no".into(),
            details: String::new(),
            ..Default::default()
        },
    );
    let ended = e.take_ended();
    let value = |i: usize| ended[i].params[0].value.as_deref();
    assert_eq!((ended[0].run, value(0)), (first, Some("3")));
    assert_eq!(ended[0].outcome, Outcome::Discarded);
    assert_eq!((ended[1].run, value(1)), (second, Some("4")));
    assert!(matches!(ended[1].outcome, Outcome::Failed { .. }));
    assert_eq!(ended[1].node, "n0");

    // A new graph ends what is underway.
    e.set_parameter(p, Some("5".into()));
    e.set_graph(with_default("int", &[Some("3")]));
    assert_eq!(e.take_ended()[0].outcome, Outcome::Interrupted);
}

#[test]
fn reset_clears_selections() {
    let mut e = selecting();
    let table = TableRef {
        node: NodeId(0),
        path: Vec::new(),
        stored: false,
    };
    let frame = runs(&mut e)[0].0;
    e.done(frame, table_of("id", "Int64"));
    let picked = PickedRow {
        row: 1,
        values: vec![5u64.into()],
    };
    e.select_row(table, frame, picked);
    e.reset_parameters();
    assert!(e.selected().is_empty());
    assert_eq!(e.params()[0].state.text, None);
}

#[test]
fn selecting_a_row_sets_parameters_until_they_change() {
    let mut e = selecting();
    let sample = ParamKey::Explicit {
        parameter: ParamId(0),
    };
    let table = TableRef {
        node: NodeId(0),
        path: Vec::new(),
        stored: false,
    };
    let frame = runs(&mut e)[0].0;
    e.done(frame, table_of("id", "Int64"));
    assert!(e.selection_warnings().is_empty());
    let picked = |row: u64, value: u64| PickedRow {
        row,
        values: vec![value.into()],
    };
    e.select_row(table.clone(), frame, picked(1, 5));
    let detail = runs(&mut e);
    assert_eq!(detail.iter().map(|r| r.1).collect::<Vec<_>>(), [1]);
    assert_eq!(e.params()[0].state.text.as_deref(), Some("5"));
    assert_eq!(e.selected()[0].mark.row, Some(1));

    // The same value by hand keeps it, another one does not.
    e.set_parameter(sample, Some("5".into()));
    assert_eq!(e.selected().len(), 1);
    let saved = e.saved_selections();
    let values = e.saved_values();
    e.set_parameter(sample, Some("6".into()));
    assert!(e.selected().is_empty());

    // A new session selects it again if the values are still those.
    let mut again = selecting();
    again.restore_selections(&saved);
    assert!(again.selected().is_empty());
    again.set_graph_with(again.graph().clone(), &values);
    again.restore_selections(&saved);
    assert_eq!(again.selected()[0].mark.row, None);

    e.select_row(table.clone(), frame, picked(2, 7));
    e.unselect(&table);
    assert_eq!(e.params()[0].state.text.as_deref(), Some("7"));
    assert!(e.selected().is_empty());
    // Of a run which is gone.
    e.select_row(table, frame + 100, picked(0, 1));
    assert!(e.selected().is_empty());
}

#[test]
fn columns_which_cannot_set_their_parameter_are_warned_about() {
    for (output, warning) in [
        (table_of("name", "Int64"), "no column `id`"),
        (table_of("id", "String"), "does not fit"),
    ] {
        let mut e = selecting();
        let frame = runs(&mut e)[0].0;
        e.done(frame, output);
        assert!(e.selection_warnings()[&NodeId(0)].contains(warning));
    }
}

#[test]
fn stored_results_restore_their_parameters_and_set_what_is_mapped() {
    let fake = Fake::default();
    let mut graph = GraphBuilder::new();
    let baseline = graph.add_parameter("float", Some("baseline".into()));
    let x = input("x", "float", Binding::Implicit);
    let node = graph
        .add_node("experiment", None, vec![x], "float")
        .unwrap();
    graph.nodes[node.0].storage = Storage {
        persist: true,
        version: Some("1".into()),
        ..Storage::default()
    };
    let selector = crate::graph::Selector {
        column: "result".into(),
        parameter: baseline,
    };
    graph.nodes[node.0].select = vec![selector];
    let table = crate::database::table(&graph.clone().build().unwrap(), node, "a.py").unwrap();
    let mut e = Engine::default();
    e.set_database(Some(Database {
        annotations: Default::default(),
        disabled: Default::default(),
        results: Box::new(fake.clone()),
        tables: [(node, Ok(table))].into(),
        mismatched: Default::default(),
        data: None,
    }));
    e.set_graph(graph.build().unwrap());
    let x = ParamKey::Implicit { node, input: 0 };
    for (value, result) in [("1.0", "10.0"), ("2.0", "20.0")] {
        e.set_parameter(x, Some(value.into()));
        let run = runs(&mut e)[0].0;
        e.done(run, stored(result));
    }
    let table = TableRef {
        node,
        path: Vec::new(),
        stored: true,
    };
    let revision = e.stored_tables()[&node].revision;
    let query = RowQuery {
        table: table.clone(),
        run: revision,
        sort: None,
        position: 0,
    };
    e.select_stored(&query);
    let texts = |e: &Engine| {
        e.params()
            .into_iter()
            .map(|p| p.state.text)
            .collect::<Vec<_>>()
    };
    // `baseline` gets the result of the row, and `x` is restored.
    assert_eq!(texts(&e), [Some("10.0".into()), Some("1.0".into())]);
    let page = e.stored_page(PageQuery {
        run: revision,
        path: Vec::new(),
        stored: Some(node),
        sort: None,
        offset: 0,
        limit: 10,
        mark: Some(e.selected()[0].mark.clone()),
    });
    assert_eq!(page.marked, Some(0));
    assert!(page.outdated.is_empty());
    e.unselect(&table);
    assert_eq!(texts(&e), [Some("10.0".into()), Some("1.0".into())]);
    assert!(e.selected().is_empty());
    // Of rows which changed meanwhile.
    e.select_stored(&RowQuery {
        run: revision + 100,
        ..query
    });
    assert!(e.selected().is_empty());
}

#[test]
fn setters_set_parameters_for_the_plot_of_a_current_result() {
    let mut graph = GraphBuilder::new();
    let sample = graph.add_parameter("int", Some("sample".into()));
    let setter = input("choose", "object", Binding::Setter { parameter: sample });
    graph.add_node("plot", None, vec![setter], "int").unwrap();
    let which = input("which", "int", Binding::Parameter { parameter: sample });
    graph.add_node("detail", None, vec![which], "int").unwrap();
    let mut e = engine(graph.build().unwrap());
    // It does not wait for the value of what it sets.
    let requests = e.take_requests();
    let [Request::Run { run, args, .. }] = &requests[..] else {
        panic!("{requests:?}");
    };
    assert!(matches!(&args[..], [Arg::Setter { ty, .. }] if ty == "int"));
    let run = *run;
    e.done(run, output("plot"));
    e.set_by_plot(run + 100, vec![(sample, 3.into())]);
    assert_eq!(e.params()[0].state.text, None);
    e.set_by_plot(run, vec![(sample, 3.into())]);
    assert_eq!(e.params()[0].state.text.as_deref(), Some("3"));
    // Only what depends on it runs.
    assert_eq!(runs(&mut e).iter().map(|r| r.1).collect::<Vec<_>>(), [1]);
    // `None` takes no value away.
    e.set_by_plot(run, vec![(sample, CellValue::Null)]);
    assert_eq!(e.params()[0].state.text.as_deref(), Some("3"));
}

/// slow(x, progress, cancel); after(slow)
fn long_running() -> Engine {
    let mut graph = GraphBuilder::new();
    let x = input("x", "int", Binding::Implicit);
    let report = input("report", "object", Binding::Progress);
    let stop = input("stop", "object", Binding::Cancel);
    let slow = graph
        .add_node("slow", None, vec![x, report, stop], "int")
        .unwrap();
    let from = input("slow", "int", Binding::Node { node: slow });
    graph.add_node("after", None, vec![from], "int").unwrap();
    engine(graph.build().unwrap())
}

const SLOW_X: ParamKey = ParamKey::Implicit {
    node: NodeId(0),
    input: 0,
};

fn started(e: &mut Engine) -> RunId {
    let requests = e.take_requests();
    let Some(Request::Run { run, args, .. }) = requests.last() else {
        panic!("{requests:?}");
    };
    assert!(matches!(args[1], Arg::Progress { .. }), "{args:?}");
    assert!(matches!(args[2], Arg::Cancel { .. }), "{args:?}");
    *run
}

#[test]
fn stale_runs_are_told_to_stop() {
    let mut e = long_running();
    e.set_parameter(SLOW_X, Some("1".into()));
    let first = started(&mut e);
    e.set_parameter(SLOW_X, Some("2".into()));
    let requests = e.take_requests();
    assert_eq!(requests[0], Request::Cancel { runs: vec![first] });
    e.cancelled(first);
    // That a stale run stopped says nothing about the node.
    assert!(matches!(e.node_states()[0], NodeState::Running { .. }));
}

#[test]
fn cancelled_nodes_do_not_run_again_on_their_own() {
    let mut e = long_running();
    e.set_parameter(SLOW_X, Some("1".into()));
    let run = started(&mut e);
    e.cancel(run);
    // Told once.
    e.cancel(run);
    assert_eq!(e.take_requests(), [Request::Cancel { runs: vec![run] }]);
    assert!(e.stopping());
    e.cancelled(run);
    assert!(!e.stopping());
    let cancelled = NodeState::Cancelled { node: NodeId(0) };
    assert_eq!(e.node_states(), [cancelled.clone(), cancelled.clone()]);
    e.set_dark(true);
    assert_eq!(e.node_states()[0], cancelled);
    assert!(e.take_requests().is_empty());

    e.resume(NodeId(0));
    let run = started(&mut e);
    assert_eq!(e.node_states()[1], NodeState::Pending);
    e.cancel(run);
    e.cancelled(run);
    // Another value is another computation.
    e.take_requests();
    e.set_parameter(SLOW_X, Some("2".into()));
    started(&mut e);
}

#[test]
fn a_run_which_does_not_stop_keeps_its_result() {
    let mut e = long_running();
    e.set_parameter(SLOW_X, Some("1".into()));
    let run = started(&mut e);
    e.cancel(run);
    e.done(run, output("1"));
    assert!(matches!(e.node_states()[0], NodeState::Done { .. }));
}

#[test]
fn progress_is_kept_by_run() {
    let mut e = long_running();
    e.set_parameter(SLOW_X, Some("1".into()));
    let run = started(&mut e);
    e.progress(run, 1.0, Some(4.0), 1.0);
    e.progress(run, 2.0, Some(4.0), 2.0);
    let active = e.active().next().unwrap();
    let progress = active.progress.unwrap().progress(2.0);
    assert_eq!(progress.remaining_secs, Some(2.0));
}

#[test]
fn only_cancellable_runs_are_waited_for() {
    let mut e = engine(sample());
    assert!(!e.cancel_all());
    let mut e = long_running();
    e.set_parameter(SLOW_X, Some("1".into()));
    assert!(e.cancel_all());
}

/// costly(x), which is to be confirmed; after(costly)
fn confirming() -> Engine {
    let mut graph = GraphBuilder::new();
    let x = input("x", "int", Binding::Implicit);
    let costly = graph.add_node("costly", None, vec![x], "int").unwrap();
    graph.nodes[costly.0].confirm = true;
    let from = input("costly", "int", Binding::Node { node: costly });
    graph.add_node("after", None, vec![from], "int").unwrap();
    engine(graph.build().unwrap())
}

#[test]
fn an_action_runs_once_confirmed_and_asks_again() {
    let mut graph = GraphBuilder::new();
    let x = input("x", "int", Binding::Implicit);
    let act = graph.add_node("act", None, vec![x], "None").unwrap();
    graph.nodes[act.0].confirm = true;
    let from = input("done", "None", Binding::Node { node: act });
    graph.add_node("after", None, vec![from], "str").unwrap();
    let mut e = engine(graph.build().unwrap());
    e.set_parameter(SLOW_X, Some("1".into()));
    for again in [false, true] {
        if again {
            e.recompute(NodeId(0));
        }
        assert_eq!(runs(&mut e), [], "it waits to be confirmed");
        e.confirm(ticket(&e));
        let [(run, 0)] = runs(&mut e)[..] else {
            panic!("the action runs");
        };
        e.done(run, output("None"));
        let [(after, 1)] = runs(&mut e)[..] else {
            panic!("what is bound to it runs after it");
        };
        e.done(after, output("after"));
        assert!(matches!(e.node_states()[0], NodeState::Done { .. }));
    }
    e.set_parameter(SLOW_X, Some("2".into()));
    assert_eq!(runs(&mut e), [], "new inputs are confirmed again");
    ticket(&e);
}

fn ticket(e: &Engine) -> RunId {
    let NodeState::Blocked { node, run } = e.node_states()[0] else {
        panic!("{:?}", e.node_states());
    };
    assert_eq!(node, NodeId(0));
    // What is downstream waits with it.
    assert_eq!(e.node_states()[1], NodeState::Blocked { node, run });
    run
}

#[test]
fn calls_wait_until_confirmed() {
    let mut e = confirming();
    e.set_parameter(SLOW_X, Some("1".into()));
    let first = ticket(&e);
    assert!(e.take_requests().is_empty());
    // Nothing about the inputs changed, so the question is the same.
    e.set_dark(true);
    assert_eq!(ticket(&e), first);

    e.confirm(first);
    let run = runs(&mut e)[0].0;
    e.done(run, output("1"));
    assert!(matches!(e.node_states()[0], NodeState::Done { .. }));
    // What is downstream runs, being none to ask about.
    assert_eq!(runs(&mut e).len(), 1);
    // Every call is asked about.
    e.recompute(NodeId(0));
    ticket(&e);
    assert!(runs(&mut e).is_empty());
}

#[test]
fn a_confirmation_is_of_the_inputs_asked_about() {
    let mut e = confirming();
    e.set_parameter(SLOW_X, Some("1".into()));
    let old = ticket(&e);
    e.set_parameter(SLOW_X, Some("2".into()));
    assert_ne!(ticket(&e), old);
    e.confirm(old);
    assert!(runs(&mut e).is_empty());
}

/// a(x), lazy; b(a), lazy unless `eager`
fn lazy(eager: bool) -> Engine {
    let mut graph = GraphBuilder::new();
    let x = input("x", "int", Binding::Implicit);
    let a = graph.add_node("a", None, vec![x], "int").unwrap();
    graph.nodes[a.0].lazy = true;
    let from = input("a", "int", Binding::Node { node: a });
    let b = graph.add_node("b", None, vec![from], "int").unwrap();
    if !eager {
        graph.nodes[b.0].lazy = true;
    }
    engine(graph.build().unwrap())
}

fn demand(e: &mut Engine, names: &[&str]) {
    e.set_demand(&names.iter().map(|&n| n.to_owned()).collect());
}

fn started_nodes(e: &mut Engine) -> Vec<usize> {
    runs(e).into_iter().map(|(_, node)| node).collect()
}

#[test]
fn lazy_nodes_wait_until_in_view() {
    let mut e = lazy(false);
    e.set_parameter(SLOW_X, Some("1".into()));
    assert_eq!(e.node_states(), [NodeState::Idle, NodeState::Idle]);
    assert!(runs(&mut e).is_empty());

    // What is needed for what is in view too.
    demand(&mut e, &["b"]);
    assert_eq!(e.node_states()[1], NodeState::Pending);
    let run = runs(&mut e)[0].0;
    e.done(run, output("1"));
    let run = runs(&mut e)[0].0;
    // No longer in view: what is underway finishes, what is not stays.
    demand(&mut e, &[]);
    e.done(run, output("2"));
    assert!(matches!(e.node_states()[1], NodeState::Done { .. }));
    e.set_parameter(SLOW_X, Some("2".into()));
    assert_eq!(e.node_states(), [NodeState::Idle, NodeState::Idle]);
    assert!(started_nodes(&mut e).is_empty());
}

#[test]
fn overlays_are_needed_by_what_is_in_view_and_not_waited_for() {
    let mut graph = GraphBuilder::new();
    let boxes = graph.add_node("boxes", None, vec![], "list").unwrap();
    graph.nodes[boxes.0].lazy = true;
    let img = graph.add_node("img", None, vec![], "ndarray").unwrap();
    graph.nodes[img.0].overlays = vec![boxes];
    let graph = graph.build().unwrap();
    assert_eq!(graph.upstream_nodes(img), Default::default());
    let mut e = engine(graph);
    assert_eq!(started_nodes(&mut e), [1]);
    demand(&mut e, &["img"]);
    assert_eq!(started_nodes(&mut e), [0]);
}

#[test]
fn a_node_which_is_not_lazy_needs_what_it_is_bound_to() {
    let mut e = lazy(true);
    e.set_parameter(SLOW_X, Some("1".into()));
    assert_eq!(started_nodes(&mut e), [0]);
}

#[test]
fn lazy_nodes_can_be_computed_once() {
    let mut e = lazy(false);
    e.set_parameter(SLOW_X, Some("1".into()));
    e.resume(NodeId(0));
    let run = runs(&mut e)[0].0;
    e.done(run, output("1"));
    assert_eq!(e.node_states()[1], NodeState::Idle);
    e.recompute(NodeId(0));
    assert_eq!(started_nodes(&mut e), [0]);
    e.set_parameter(SLOW_X, Some("2".into()));
    assert_eq!(e.node_states()[0], NodeState::Idle);
}

#[test]
fn kept_results_of_lazy_nodes_are_shown_unasked() {
    let mut graph = GraphBuilder::new();
    let x = input("x", "int", Binding::Implicit);
    let a = graph.add_node("a", None, vec![x], "int").unwrap();
    graph.nodes[a.0].lazy = true;
    let storage = crate::graph::Storage {
        cache: true,
        ..Default::default()
    };
    graph.nodes[a.0].storage = storage;
    let mut e = engine(graph.build().unwrap());
    e.set_parameter(SLOW_X, Some("1".into()));
    demand(&mut e, &["a"]);
    let run = runs(&mut e)[0].0;
    e.done(run, output("1"));
    demand(&mut e, &[]);
    e.set_parameter(SLOW_X, Some("2".into()));
    assert_eq!(e.node_states(), [NodeState::Idle]);
    e.set_parameter(SLOW_X, Some("1".into()));
    assert!(matches!(e.node_states()[0], NodeState::Done { .. }));
}

#[test]
fn an_idle_node_with_a_kept_result_is_known_to_have_it() {
    let mut graph = GraphBuilder::new();
    let x = input("x", "int", Binding::Implicit);
    let a = graph.add_node("a", None, vec![x], "int").unwrap();
    graph.nodes[a.0].lazy = true;
    graph.nodes[a.0].storage.cache = true;
    let mut e = engine(graph.build().unwrap());
    e.set_parameter(SLOW_X, Some("1".into()));
    demand(&mut e, &["a"]);
    let run = runs(&mut e)[0].0;
    e.done(run, output("1"));
    demand(&mut e, &[]);
    // Not looked for in what is not idle, nor with other values.
    assert!(e.cached().is_empty());
    e.set_parameter(SLOW_X, Some("2".into()));
    assert!(e.cached().is_empty());
    // A context nothing is shown in: idle, but with the values of the result.
    let values = BTreeMap::from([(SLOW_X, Some("1".to_owned()))]);
    e.set_context(5, ROOT, values, Priority::Foreground, BTreeSet::new())
        .unwrap();
    assert_eq!(e.node_states_in(5).unwrap(), [NodeState::Idle]);
    assert_eq!(e.cached_in(5), BTreeSet::from([a]));
    e.clear_results(a);
    assert!(e.cached_in(5).is_empty());
}

#[test]
fn a_lazy_node_without_its_value_is_waiting() {
    let e = lazy(true);
    assert_eq!(e.node_states()[0], NodeState::Waiting);
}

/// `a(p)`, `b(q)` and `pick(v)`, which takes one of them by `which`, where
/// `all` says whether both are branches.
fn picking(all: bool, optional: bool) -> Engine {
    let g = picking_graph(all, optional);
    let mut e = engine(g.build().unwrap());
    let key = |parameter| ParamKey::Explicit { parameter };
    e.set_parameter(key(ParamId(0)), Some("1".into()));
    e.set_parameter(key(ParamId(1)), Some("2".into()));
    e.set_parameter(key(ParamId(2)), Some("a".into()));
    e
}

fn picking_graph(all: bool, optional: bool) -> GraphBuilder {
    use crate::graph::{Branch, BranchSource, Conditional};
    let mut g = GraphBuilder::new();
    let p = g.add_parameter("int", Some("p".into()));
    let q = g.add_parameter("int", Some("q".into()));
    let which = g.add_parameter("str", Some("which".into()));
    g.parameters[which.0].choices = Some(Choices {
        options: vec!["a".into(), "b".into()],
        multiple: false,
    });
    let a = g
        .add_node(
            "a",
            None,
            vec![input("p", "int", Binding::Parameter { parameter: p })],
            "int",
        )
        .unwrap();
    let b = g
        .add_node(
            "b",
            None,
            vec![input("q", "int", Binding::Parameter { parameter: q })],
            "int",
        )
        .unwrap();
    let branch = |label: &str, node| Branch {
        label: label.into(),
        source: BranchSource::Node { node },
    };
    let mut branches = vec![branch("a", a)];
    branches.extend(all.then(|| branch("b", b)));
    let by = Binding::Conditional(Conditional {
        condition: Some(which),
        by_node: None,
        branches,
        optional,
        chosen: None,
    });
    let pick = g
        .add_node("pick", None, vec![input("v", "int", by)], "int")
        .unwrap();
    g.nodes[pick.0].storage.cache = true;
    g
}

fn explicit(parameter: usize) -> ParamKey {
    ParamKey::Explicit {
        parameter: ParamId(parameter),
    }
}

/// The arguments of the next run of `node`.
fn args_of(e: &mut Engine, node: usize) -> Vec<Arg> {
    let found = e.take_requests().into_iter().find_map(|r| match r {
        Request::Run { node: n, args, .. } if n == node => Some(args),
        _ => None,
    });
    found.unwrap_or_else(|| panic!("node {node} was not run"))
}

#[test]
fn only_the_branch_in_use_is_computed_and_given() {
    let mut e = picking(true, false);
    // `b` is only taken as a branch which is not in use.
    assert_eq!(e.node_states()[1], NodeState::Idle);
    let started = runs(&mut e);
    assert_eq!(started.iter().map(|r| r.1).collect::<Vec<_>>(), [0]);
    e.done(started[0].0, output("1"));
    let args = args_of(&mut e, 2);
    assert!(
        matches!(args[..], [Arg::Result { run, .. }] if run == started[0].0),
        "{args:?}"
    );
}

#[test]
fn what_only_another_branch_has_changes_nothing() {
    let mut e = picking(true, false);
    let a = runs(&mut e)[0].0;
    e.done(a, output("1"));
    let pick = runs(&mut e)[0].0;
    e.done(pick, output("1"));
    assert!(matches!(e.node_states()[2], NodeState::Done { .. }));
    // `q` is for the branch which is not in use.
    e.set_parameter(explicit(1), Some("5".into()));
    assert!(runs(&mut e).is_empty());
    assert!(matches!(e.node_states()[2], NodeState::Done { .. }));
    // `p` is for the one in use.
    e.set_parameter(explicit(0), Some("7".into()));
    assert_eq!(e.node_states()[2], NodeState::Pending);
    assert_eq!(started_nodes(&mut e), [0]);
}

#[test]
fn choosing_another_branch_computes_it_and_the_old_one_is_not_in_use() {
    let mut e = picking(true, false);
    let a = runs(&mut e)[0].0;
    e.done(a, output("1"));
    let pick = runs(&mut e)[0].0;
    e.done(pick, output("1"));

    e.set_parameter(explicit(2), Some("b".into()));
    assert_eq!(started_nodes(&mut e), [1]);
    assert_eq!(e.node_states()[2], NodeState::Pending);
    let b = e.take_requests();
    assert!(b.is_empty());
    // `a` is not in use now.
    assert!(e.graph().inactive(NodeId(0)));
}

#[test]
fn a_kept_result_is_found_by_the_branch_and_not_by_the_parameters_alone() {
    let mut e = picking(true, false);
    let a = runs(&mut e)[0].0;
    e.done(a, output("1"));
    let pick = runs(&mut e)[0].0;
    e.done(pick, output("from a"));
    e.set_parameter(explicit(2), Some("b".into()));
    let b = runs(&mut e)[0].0;
    e.done(b, output("2"));
    let second = runs(&mut e)[0].0;
    e.done(second, output("from b"));
    // Back: what was kept for `a`, not what `b` gave.
    e.set_parameter(explicit(2), Some("a".into()));
    assert!(runs(&mut e).is_empty());
    let NodeState::Done { output, .. } = &e.node_states()[2] else {
        panic!("{:?}", e.node_states());
    };
    assert_eq!(output.text, "from a");
}

#[test]
fn without_a_branch_the_input_does_without_or_it_is_an_error() {
    let mut e = picking(false, true);
    e.set_parameter(explicit(2), Some("b".into()));
    let args = args_of(&mut e, 2);
    assert!(matches!(args[..], [Arg::Absent { .. }]), "{args:?}");

    let mut e = picking(false, false);
    e.set_parameter(explicit(2), Some("b".into()));
    let NodeState::Failed { failure } = &e.node_states()[2] else {
        panic!("{:?}", e.node_states());
    };
    assert!(
        failure
            .message
            .contains("`pick.v` has no source when `which` is `b`"),
        "{failure:?}"
    );
}

#[test]
fn stored_results_of_conditional_bindings_restore_only_what_counted() {
    let fake = Fake::default();
    let mut g = picking_graph(true, false);
    let pick = NodeId(2);
    g.nodes[pick.0].storage = Storage {
        persist: true,
        version: Some("1".into()),
        ..Storage::default()
    };
    let table = crate::database::table(&g.clone().build().unwrap(), pick, "a.py").unwrap();
    let mut e = Engine::default();
    e.set_database(Some(Database {
        annotations: Default::default(),
        disabled: Default::default(),
        results: Box::new(fake.clone()),
        tables: [(pick, Ok(table))].into(),
        mismatched: Default::default(),
        data: None,
    }));
    e.set_graph(g.build().unwrap());
    let (p, q, which) = (explicit(0), explicit(1), explicit(2));
    for (choice, value, other, result) in [("a", p, q, "7"), ("b", q, p, "8")] {
        e.set_parameter(which, Some(choice.into()));
        e.set_parameter(value, Some("4".into()));
        // The one which is not in use counts for nothing.
        e.set_parameter(other, Some("99".into()));
        for run in runs(&mut e) {
            e.done(run.0, output("4"));
        }
        for run in runs(&mut e) {
            e.done(run.0, stored(result));
        }
    }
    let rows = fake.0.lock().unwrap().rows.clone();
    assert_eq!(rows.len(), 2, "{rows:?}");
    assert!(rows.iter().all(|(_, row, _)| row.contains(&Cell::Null)));

    e.set_parameter(p, Some("1".into()));
    e.set_parameter(q, Some("2".into()));
    e.set_parameter(which, Some("a".into()));
    let table = TableRef {
        node: pick,
        path: Vec::new(),
        stored: true,
    };
    let revision = e.stored_tables()[&pick].revision;
    let query = |position| RowQuery {
        table: table.clone(),
        run: revision,
        sort: None,
        position,
    };
    let texts = |e: &Engine| {
        e.params()
            .into_iter()
            .map(|p| p.state.text)
            .collect::<Vec<_>>()
    };
    // The row of `b`: `q` and the condition come back, `p` stays as it was.
    e.select_stored(&query(1));
    assert_eq!(
        texts(&e)[..3],
        [Some("1".into()), Some("4".into()), Some("b".into())]
    );
    e.select_stored(&query(0));
    assert_eq!(
        texts(&e)[..3],
        [Some("4".into()), Some("4".into()), Some("a".into())]
    );
}

/// `decide(r)`, `a(p)`, `b(q)` and `pick(v)` taking `a` or `b` by what
/// `decide` returns; `optional` if `pick` does without.
fn deciding(optional: bool) -> Engine {
    use crate::graph::{Branch, BranchSource, Conditional};
    let mut g = GraphBuilder::new();
    let r = g.add_parameter("int", Some("r".into()));
    let p = g.add_parameter("int", Some("p".into()));
    let q = g.add_parameter("int", Some("q".into()));
    let one = |name: &str, parameter| input(name, "int", Binding::Parameter { parameter });
    let decide = g
        .add_node("decide", None, vec![one("r", r)], "str")
        .unwrap();
    let a = g.add_node("a", None, vec![one("p", p)], "int").unwrap();
    let b = g.add_node("b", None, vec![one("q", q)], "int").unwrap();
    let branch = |label: &str, node| Branch {
        label: label.into(),
        source: BranchSource::Node { node },
    };
    let by = Binding::Conditional(Conditional {
        condition: None,
        by_node: Some(decide),
        branches: vec![branch("a", a), branch("b", b)],
        optional,
        chosen: None,
    });
    let pick = g
        .add_node("pick", None, vec![input("v", "int", by)], "int")
        .unwrap();
    g.nodes[pick.0].storage.cache = true;
    let mut e = engine(g.build().unwrap());
    for (parameter, value) in [(r, "1"), (p, "10"), (q, "20")] {
        e.set_parameter(ParamKey::Explicit { parameter }, Some(value.into()));
    }
    e
}

fn decided(label: &str) -> Output {
    Output {
        decision: Some(label.into()),
        ..output(label)
    }
}

#[test]
fn a_node_waits_for_the_result_which_decides_and_takes_the_branch_it_chooses() {
    let mut e = deciding(false);
    // Only what decides is computed first.
    let started = runs(&mut e);
    assert_eq!(started.iter().map(|r| r.1).collect::<Vec<_>>(), [0]);
    assert!(!matches!(e.node_states()[3], NodeState::Done { .. }));
    e.done(started[0].0, decided("b"));
    // Not `a`, which is not in use.
    let started = runs(&mut e);
    assert_eq!(started.iter().map(|r| r.1).collect::<Vec<_>>(), [2]);
    assert!(e.graph().inactive(NodeId(1)) && !e.graph().inactive(NodeId(2)));
    e.done(started[0].0, output("20"));
    let args = args_of(&mut e, 3);
    assert!(
        matches!(args[..], [Arg::Result { run, .. }] if run == started[0].0),
        "{args:?}"
    );
}

#[test]
fn what_only_the_other_branch_has_changes_nothing_for_what_a_result_decides() {
    let mut e = deciding(false);
    let decide = runs(&mut e)[0].0;
    e.done(decide, decided("a"));
    let a = runs(&mut e)[0].0;
    e.done(a, output("10"));
    let pick = runs(&mut e)[0].0;
    e.done(pick, output("10"));
    // `q` is of the branch which is not in use.
    e.set_parameter(explicit(2), Some("5".into()));
    assert!(runs(&mut e).is_empty());
    assert!(matches!(e.node_states()[3], NodeState::Done { .. }));
    // What decides, and its parameters, count: it decides again.
    e.set_parameter(explicit(0), Some("2".into()));
    assert_eq!(started_nodes(&mut e), [0]);
    assert!(!matches!(e.node_states()[3], NodeState::Done { .. }));
}

#[test]
fn another_result_takes_another_branch_and_the_first_is_found_again() {
    let mut e = deciding(false);
    let decide = runs(&mut e)[0].0;
    e.done(decide, decided("a"));
    let a = runs(&mut e)[0].0;
    e.done(a, output("10"));
    let pick = runs(&mut e)[0].0;
    e.done(pick, output("from a"));

    e.set_parameter(explicit(0), Some("2".into()));
    let decide = runs(&mut e)[0].0;
    e.done(decide, decided("b"));
    let b = runs(&mut e)[0].0;
    e.done(b, output("20"));
    let pick = runs(&mut e)[0].0;
    e.done(pick, output("from b"));

    // Back to what decided for `a`: what was kept for it.
    e.set_parameter(explicit(0), Some("1".into()));
    let decide = runs(&mut e)[0].0;
    e.done(decide, decided("a"));
    assert!(runs(&mut e).is_empty());
    let NodeState::Done { output, .. } = &e.node_states()[3] else {
        panic!("{:?}", e.node_states());
    };
    assert_eq!(output.text, "from a");
}

#[test]
fn a_result_which_chooses_no_branch_leaves_the_input_without_or_fails() {
    let mut e = deciding(true);
    let decide = runs(&mut e)[0].0;
    e.done(
        decide,
        Output {
            decision: None,
            ..output("c")
        },
    );
    let args = args_of(&mut e, 3);
    assert!(matches!(args[..], [Arg::Absent { .. }]), "{args:?}");

    let mut e = deciding(false);
    let decide = runs(&mut e)[0].0;
    e.done(
        decide,
        Output {
            decision: None,
            ..output("c")
        },
    );
    let NodeState::Failed { failure } = &e.node_states()[3] else {
        panic!("{:?}", e.node_states());
    };
    assert!(
        failure
            .message
            .contains("`pick.v` has no source when `decide` is `c`"),
        "{failure:?}"
    );
}

#[test]
fn a_node_is_no_instance_while_a_value_or_its_decision_is_missing() {
    let mut e = deciding(false);
    let (decide, pick) = (NodeId(0), NodeId(3));
    let resolved = |e: &Engine, node| e.instances.resolved(node).cloned();
    assert!(matches!(resolved(&e, decide), Some(Resolved::Is(_))));
    assert_eq!(resolved(&e, pick), Some(Resolved::Deciding(decide)));
    assert_eq!(e.node_states()[3], NodeState::Pending);
    let run = runs(&mut e)[0].0;
    e.done(run, decided("b"));
    let Some(Resolved::Is(instance)) = resolved(&e, pick) else {
        panic!("{:?}", resolved(&e, pick));
    };
    // With the parameters of what decides and of the branch it chose.
    let keys: Vec<_> = instance.key.params.iter().map(|(key, _)| *key).collect();
    assert_eq!(keys, [explicit(0), explicit(2)]);

    e.set_parameter(explicit(0), Some("x".into()));
    assert_eq!(
        resolved(&e, decide),
        Some(Resolved::Missing(vec![explicit(0)]))
    );
    assert!(matches!(resolved(&e, pick), Some(Resolved::Missing(_))));
    assert_eq!(e.node_states()[3], NodeState::Waiting);
}

#[test]
fn a_failing_node_which_decides_fails_what_waits_for_it() {
    let mut e = deciding(false);
    let decide = runs(&mut e)[0].0;
    e.failed(decide, failure());
    assert!(matches!(e.node_states()[3], NodeState::UpstreamFailed { node } if node == NodeId(0)));
    // Nothing of the branches is computed.
    assert!(runs(&mut e).is_empty());
}

#[test]
fn a_node_waits_for_the_value_which_chooses() {
    let mut e = picking(true, false);
    e.set_parameter(explicit(2), Some("zzz".into()));
    assert_eq!(e.node_states()[2], NodeState::Waiting);
}

fn names(names: &[&str]) -> BTreeSet<String> {
    names.iter().map(|&n| n.to_owned()).collect()
}

fn shown(count: u64) -> Displayed {
    Displayed {
        count,
        text: format!("{count} things"),
        figures: false,
        dropped: 0,
    }
}

/// The `debug` of the run requests, with the run.
fn debugs(requests: &[Request]) -> Vec<(RunId, Option<RunId>)> {
    let found = requests.iter().filter_map(|r| match r {
        Request::Run { run, debug, .. } => Some((*run, *debug)),
        _ => None,
    });
    found.collect()
}

#[test]
fn debug_display_computes_the_node_again_with_a_place_for_what_it_displays() {
    let mut e = engine(chain(None, false));
    set(&mut e, "1");
    work(&mut e);
    assert!(e.take_requests().is_empty());

    e.set_debug(&names(&["first"]));
    let requests = e.take_requests();
    // Without debug display, runs ask for none.
    let (run, tree) = debugs(&requests)[0];
    assert!(tree.is_some_and(|tree| tree > run));
    // And what depends on it is computed with its new result.
    assert_eq!(e.node_states()[1], NodeState::Pending);
    assert!(e.displays().is_empty());

    // Nothing changes for a node which is not debugged.
    e.done(run, output("0@1"));
    assert_eq!(runs(&mut e).len(), 1);
    assert!(debugs(&e.take_requests()).is_empty());
}

#[test]
fn what_a_run_displays_is_asked_for_by_a_run_of_its_own_each_time() {
    let mut e = engine(chain(None, false));
    set(&mut e, "1");
    work(&mut e);
    e.set_debug(&names(&["first"]));
    let (run, tree) = debugs(&e.take_requests())[0];
    let tree = tree.unwrap();

    e.displayed(run, shown(1));
    let first = e.displays()[&NodeId(0)].clone();
    assert_eq!((first.source, first.of), (tree, run));
    assert_eq!(
        e.take_requests(),
        [Request::Alias {
            run: first.run,
            of: tree
        }]
    );

    // Another report is asked for by another run, and the former is forgotten.
    e.displayed(run, shown(2));
    let second = e.displays()[&NodeId(0)].clone();
    assert_ne!(second.run, first.run);
    assert_eq!(second.shown.count, 2);
    assert_eq!(
        e.take_requests(),
        [
            Request::Alias {
                run: second.run,
                of: tree
            },
            Request::Forget {
                runs: vec![first.run]
            }
        ]
    );

    // It is there when the run is over, and when it fails.
    e.done(run, output("0@1"));
    assert_eq!(e.displays()[&NodeId(0)], second);
    assert!(forgotten(&e.take_requests()).is_empty());
    e.recompute(NodeId(0));
    let (again, new_tree) = debugs(&e.take_requests())[0];
    e.displayed(again, shown(1));
    e.failed(again, failure());
    assert_eq!(e.displays()[&NodeId(0)].source, new_tree.unwrap());
    assert_eq!(e.displays()[&NodeId(0)].of, again);
    // What the former run displayed went with its replacement.
    let gone = forgotten(&e.take_requests());
    assert!(gone.contains(&second.run) && gone.contains(&tree));
}

#[test]
fn a_run_which_displays_nothing_replaces_what_the_one_before_did() {
    let mut e = engine(chain(None, false));
    set(&mut e, "1");
    work(&mut e);
    e.set_debug(&names(&["first"]));
    let (run, tree) = debugs(&e.take_requests())[0];
    e.displayed(run, shown(1));
    e.done(run, output("0@1"));
    let shown_run = e.displays()[&NodeId(0)].run;
    e.take_requests();

    e.recompute(NodeId(0));
    let (again, new_tree) = debugs(&e.take_requests())[0];
    // Until it displays something, what there was stays.
    assert_eq!(e.displays()[&NodeId(0)].run, shown_run);
    e.done(again, output("0@1"));
    assert!(e.displays().is_empty());
    let gone = forgotten(&e.take_requests());
    for run in [shown_run, tree.unwrap(), new_tree.unwrap()] {
        assert!(gone.contains(&run), "{run} {gone:?}");
    }
}

#[test]
fn displays_of_stale_runs_and_of_nodes_without_debug_display_are_dropped() {
    let mut e = engine(chain(None, false));
    set(&mut e, "1");
    work(&mut e);
    e.set_debug(&names(&["first"]));
    let (old, old_tree) = debugs(&e.take_requests())[0];
    // The inputs change while it runs.
    set(&mut e, "2");
    e.displayed(old, shown(1));
    assert!(e.displays().is_empty());
    e.done(old, output("old"));
    assert!(forgotten(&e.take_requests()).contains(&old_tree.unwrap()));

    let (run, _) = debugs(&e.take_requests())
        .first()
        .copied()
        .unwrap_or_else(|| (runs_of(&e), None));
    e.displayed(run, shown(1));
    assert_eq!(e.displays().len(), 1);
    let shown_run = e.displays()[&NodeId(0)].run;
    e.take_requests();

    // Turning it off drops them, and does not compute anything again.
    e.set_debug(&names(&[]));
    assert!(e.displays().is_empty());
    let gone = forgotten(&e.take_requests());
    assert!(gone.contains(&shown_run));
    // Reports of a run still going are not kept.
    e.displayed(run, shown(2));
    assert!(e.displays().is_empty());
}

/// The run of the first node, which is running.
fn runs_of(e: &Engine) -> RunId {
    match e.node_states()[0] {
        NodeState::Running { run } => run,
        ref other => panic!("{other:?}"),
    }
}

#[test]
fn nodes_with_debug_display_neither_use_nor_make_kept_results() {
    let mut e = engine(chain(Some(0), false));
    set(&mut e, "1");
    work(&mut e);
    set(&mut e, "2");
    work(&mut e);
    set(&mut e, "1");
    // The first value is kept.
    assert_eq!(results(&e)[0], cached("0@1"));
    work(&mut e);

    e.set_debug(&names(&["first"]));
    assert_eq!(work(&mut e), [0, 1]);
    assert_eq!(results(&e)[0], computed("0@1"));
    set(&mut e, "2");
    // Not from the cache, which had it.
    assert_eq!(work(&mut e), [0, 1]);
    assert_eq!(results(&e)[0], computed("0@2"));

    // What was kept before is used again once it is off.
    e.set_debug(&names(&[]));
    set(&mut e, "1");
    assert_eq!(results(&e)[0], cached("0@1"));
}

#[test]
fn figures_displayed_are_drawn_again_when_the_colors_change() {
    let mut e = engine(chain(None, false));
    set(&mut e, "1");
    work(&mut e);
    e.set_debug(&names(&["first"]));
    let (run, _) = debugs(&e.take_requests())[0];
    e.displayed(
        run,
        Displayed {
            figures: true,
            ..shown(1)
        },
    );
    e.done(run, output("0@1"));
    runs(&mut e);
    e.set_dark(true);
    assert_eq!(debugs(&e.take_requests()).len(), 1);
    assert_eq!(e.node_states()[0], NodeState::Running { run: runs_of(&e) });
}

#[test]
fn a_new_graph_has_no_displays() {
    let mut e = engine(chain(None, false));
    set(&mut e, "1");
    work(&mut e);
    e.set_debug(&names(&["first"]));
    let (run, _) = debugs(&e.take_requests())[0];
    e.displayed(run, shown(1));
    e.set_graph(chain(None, false));
    assert!(e.displays().is_empty());
    // The names stay, as the user chose them.
    set(&mut e, "1");
    assert!(debugs(&e.take_requests())[0].1.is_some());
}

#[test]
fn nodes_with_debug_display_neither_load_nor_store_results() {
    let fake = Fake::default();
    let mut e = persisted(&fake, false);
    set(&mut e, "1");
    both(&mut e, "10.0");
    assert_eq!(fake.0.lock().unwrap().rows.len(), 1);

    let mut e = persisted(&fake, false);
    e.set_debug(&names(&["second"]));
    set(&mut e, "1.0");
    let first = runs(&mut e);
    e.done(first[0].0, output("first"));
    // What the database has is not loaded: the function is called.
    let requests = e.take_requests();
    assert!(requests.iter().all(|r| !matches!(r, Request::Load { .. })));
    let (run, tree) = debugs(&requests)[0];
    assert!(tree.is_some());
    e.done(run, stored("20.0"));
    assert_eq!(results(&e)[1], computed("20.0"));
    // Nor is the result stored.
    assert_eq!(fake.0.lock().unwrap().rows.len(), 1);
}

/// `load()`, `channels(load) -> Parameter[int] | None`, `gain` and
/// `pick(c=channels, g=gain)`, which keeps its results as `storage` says.
fn channels_graph(storage: Storage) -> GraphBuilder {
    let mut g = GraphBuilder::new();
    let load = g.add_node("load", None, vec![], "int").unwrap();
    let x = input("x", "int", Binding::Node { node: load });
    let channels = g
        .add_node("channels", None, vec![x], "Parameter[int] | None")
        .unwrap();
    let p = g.add_parameter("int", Some("channels".into()));
    g.parameters[p.0].source = Some(channels);
    g.parameters[p.0].optional = true;
    let gain = g.add_parameter("int", Some("gain".into()));
    let c = input("c", "int | None", Binding::Parameter { parameter: p });
    let gained = input("g", "int", Binding::Parameter { parameter: gain });
    let pick = g.add_node("pick", None, vec![c, gained], "int").unwrap();
    g.nodes[pick.0].storage = storage;
    g
}

/// Runs `load` and `channels` (anew), which returns `None`, or a parameter of
/// at most `max`.
fn run_channels(e: &mut Engine, max: Option<&str>) {
    let run = run_bounds(e);
    let limits = max.map(|max| {
        Box::new(Limits {
            min: Some("0".into()),
            max: Some(max.into()),
            ..Limits::default()
        })
    });
    let output = Output {
        parameter: limits,
        ..Output::default()
    };
    e.done(run, output);
}

#[test]
fn a_parameter_its_node_returns_none_for_is_not_used_and_gives_nothing() {
    let cache = Storage {
        cache: true,
        ..Storage::default()
    };
    let mut e = engine(channels_graph(cache).build().unwrap());
    let (channels, gain) = (explicit(0), explicit(1));
    e.set_parameter(channels, Some("2".into()));
    e.set_parameter(gain, Some("5".into()));
    run_channels(&mut e, Some("3"));
    let args = args_of(&mut e, 2);
    assert!(
        matches!(&args[..], [Arg::Value { text, .. }, Arg::Value { .. }] if text == "2"),
        "{args:?}"
    );
    let pick = e.active().next().unwrap().run;
    e.done(pick, output("with 2"));
    assert!(e.graph().parameter_in_use(channels));

    // `None`: as a conditional which chose nothing.
    e.recompute(NodeId(0));
    run_channels(&mut e, None);
    assert!(!e.graph().parameter_in_use(channels));
    assert_eq!(e.graph().unused_parameter(channels), Some(NodeId(1)));
    assert!(e.params()[0].unused);
    assert_eq!(*e.graph().parameter_set(NodeId(2)), BTreeSet::from([gain]));
    let args = args_of(&mut e, 2);
    assert!(
        matches!(&args[..], [Arg::Absent { name }, Arg::Value { .. }] if name == "c"),
        "{args:?}"
    );
    let pick = e.active().next().unwrap().run;
    e.done(pick, output("without"));
    // What is entered stays, and changes nothing meanwhile.
    assert_eq!(e.params()[0].state.text.as_deref(), Some("2"));
    e.set_parameter(channels, Some("1".into()));
    assert!(runs(&mut e).is_empty());
    e.set_parameter(channels, Some("2".into()));
    assert!(runs(&mut e).is_empty());

    // A parameter again: the value entered, and the result kept for it.
    e.recompute(NodeId(0));
    run_channels(&mut e, Some("3"));
    assert!(e.graph().parameter_in_use(channels) && !e.params()[0].unused);
    assert!(runs(&mut e).is_empty());
    let NodeState::Done { output, .. } = &e.node_states()[2] else {
        panic!("{:?}", e.node_states());
    };
    assert_eq!(output.text, "with 2");
    // And back: the key is that of nothing given again.
    e.recompute(NodeId(0));
    run_channels(&mut e, None);
    assert!(runs(&mut e).is_empty());
    let NodeState::Done { output, .. } = &e.node_states()[2] else {
        panic!("{:?}", e.node_states());
    };
    assert_eq!(output.text, "without");
}

#[test]
fn what_is_bound_to_an_unused_parameter_waits_while_its_node_runs_again() {
    let mut e = engine(channels_graph(Storage::default()).build().unwrap());
    e.set_parameter(explicit(1), Some("5".into()));
    run_channels(&mut e, None);
    let pick = runs(&mut e)[0].0;
    e.done(pick, output("without"));
    e.recompute(NodeId(0));
    // The result stays while it is not known whether the parameter is used.
    assert!(e.params()[0].unused && e.params()[0].pending);
    assert!(matches!(e.node_states()[2], NodeState::Done { .. }));
    // Asked anew, it waits.
    e.recompute(NodeId(2));
    assert_eq!(e.node_states()[2], NodeState::Pending);
    run_channels(&mut e, None);
    assert!(matches!(args_of(&mut e, 2)[..], [Arg::Absent { .. }, _]));
}

#[test]
fn stored_results_of_an_unused_parameter_have_no_value_and_restore_none() {
    let fake = Fake::default();
    let persist = Storage {
        persist: true,
        version: Some("1".into()),
        ..Storage::default()
    };
    let g = channels_graph(persist);
    let pick = NodeId(2);
    let table = crate::database::table(&g.clone().build().unwrap(), pick, "a.py").unwrap();
    let optional: Vec<_> = table.columns.iter().map(|c| c.optional).collect();
    assert_eq!(optional, [true, false]);
    let mut e = Engine::default();
    e.set_database(Some(Database {
        annotations: Default::default(),
        disabled: Default::default(),
        results: Box::new(fake.clone()),
        tables: [(pick, Ok(table))].into(),
        mismatched: Default::default(),
        data: None,
    }));
    e.set_graph(g.build().unwrap());
    let (channels, gain) = (explicit(0), explicit(1));
    e.set_parameter(channels, Some("2".into()));
    e.set_parameter(gain, Some("5".into()));
    run_channels(&mut e, Some("3"));
    let run = runs(&mut e)[0].0;
    e.done(run, stored("7"));
    e.recompute(NodeId(0));
    run_channels(&mut e, None);
    let run = runs(&mut e)[0].0;
    e.done(run, stored("8"));
    let rows: Vec<_> = fake.0.lock().unwrap().rows.clone();
    let cells: Vec<_> = rows.iter().map(|(_, row, _)| row[..2].to_vec()).collect();
    assert_eq!(
        cells,
        [
            vec![Cell::Int(2), Cell::Int(5)],
            vec![Cell::Null, Cell::Int(5)]
        ]
    );

    // The row of no value leaves the value entered as it is.
    e.set_parameter(channels, Some("1".into()));
    e.set_parameter(gain, Some("9".into()));
    let revision = e.stored_tables()[&pick].revision;
    let query = |position| RowQuery {
        table: TableRef {
            node: pick,
            path: Vec::new(),
            stored: true,
        },
        run: revision,
        sort: None,
        position,
    };
    let texts = |e: &Engine| {
        e.params()
            .into_iter()
            .map(|p| p.state.text)
            .collect::<Vec<_>>()
    };
    e.select_stored(&query(1));
    assert_eq!(texts(&e), [Some("1".into()), Some("5".into())]);
    e.select_stored(&query(0));
    assert_eq!(texts(&e), [Some("2".into()), Some("5".into())]);
}

#[test]
fn a_branch_of_an_unused_parameter_gives_nothing_too() {
    use crate::graph::{Branch, BranchSource, Conditional};
    let mut g = channels_graph(Storage::default());
    let flag = g.add_parameter("bool", Some("flag".into()));
    let pick = &mut g.nodes[2];
    pick.inputs[0].binding = Binding::Conditional(Conditional {
        condition: Some(flag),
        by_node: None,
        branches: vec![Branch {
            label: "true".into(),
            source: BranchSource::Parameter {
                parameter: ParamId(0),
            },
        }],
        optional: true,
        chosen: None,
    });
    let mut e = engine(g.build().unwrap());
    e.set_parameter(explicit(0), Some("2".into()));
    e.set_parameter(explicit(1), Some("5".into()));
    e.set_parameter(explicit(2), Some("true".into()));
    run_channels(&mut e, None);
    assert_eq!(
        *e.graph().parameter_set(NodeId(2)),
        BTreeSet::from([explicit(1), explicit(2)])
    );
    assert!(matches!(args_of(&mut e, 2)[..], [Arg::Absent { .. }, _]));
    e.recompute(NodeId(0));
    run_channels(&mut e, Some("3"));
    let args = args_of(&mut e, 2);
    assert!(
        matches!(&args[..], [Arg::Value { text, .. }, _] if text == "2"),
        "{args:?}"
    );
}

mod contexts;
mod disabled;
mod files;
mod overrides;
mod by_value;
mod parameters;
mod queue;
mod scopes;
mod settling;

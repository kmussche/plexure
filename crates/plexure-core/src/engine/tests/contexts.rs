//! Contexts below the root: what they share with it and with each other.

use super::*;

pub(super) const FREQUENCY: ParamKey = ParamKey::Explicit {
    parameter: ParamId(0),
};
pub(super) const GAIN: ParamKey = ParamKey::Explicit {
    parameter: ParamId(1),
};
pub(super) const WAVE: usize = 0;
pub(super) const SCALE: usize = 1;
pub(super) const MIX: usize = 2;

/// `wave(frequency)` (which can be stopped), `scale(gain)` and
/// `mix(wave, scale)`, with `frequency` and `gain` 1. `wave` keeps its results
/// with `cache`.
fn waves(cache: bool) -> Engine {
    let mut e = engine(wave_graph(cache));
    e.set_parameter(FREQUENCY, Some("1".into()));
    e.set_parameter(GAIN, Some("1".into()));
    e
}

/// The graph of [`waves`], whose parameters have no values.
pub(super) fn wave_graph(cache: bool) -> Graph {
    let mut g = GraphBuilder::new();
    let frequency = g.add_parameter("float", Some("frequency".into()));
    let gain = g.add_parameter("float", Some("gain".into()));
    let one = |name: &str, parameter| input(name, "float", Binding::Parameter { parameter });
    let stop = input("stop", "object", Binding::Cancel);
    let wave = g
        .add_node("wave", None, vec![one("f", frequency), stop], "float")
        .unwrap();
    g.nodes[wave.0].storage.cache = cache;
    let scale = g
        .add_node("scale", None, vec![one("g", gain)], "float")
        .unwrap();
    let from = |name: &str, node| input(name, "float", Binding::Node { node });
    g.add_node(
        "mix",
        None,
        vec![from("w", wave), from("s", scale)],
        "float",
    )
    .unwrap();
    g.build().unwrap()
}

pub(super) fn values(values: &[(ParamKey, &str)]) -> BTreeMap<ParamKey, Option<String>> {
    let value = |&(key, text): &(ParamKey, &str)| (key, Some(text.to_owned()));
    values.iter().map(value).collect()
}

/// Makes `id` a context below the root with `values`, showing `mix`.
fn child(e: &mut Engine, id: ContextId, values: &[(ParamKey, &str)], priority: Priority) {
    let values = super::contexts::values(values);
    e.set_context(id, ROOT, values, priority, BTreeSet::new())
        .unwrap();
    e.set_demand_in(id, &names(&["mix"]));
}

/// Finishes every run, with its id as the text; returns the nodes which ran.
pub(super) fn finish(e: &mut Engine) -> Vec<usize> {
    let mut ran = Vec::new();
    loop {
        let new = runs(e);
        if new.is_empty() {
            return ran;
        }
        for (run, node) in new {
            e.done(run, output(&run.to_string()));
            ran.push(node);
        }
    }
}

/// The run whose result `node` has in `context`.
pub(super) fn result(e: &Engine, context: ContextId, node: usize) -> Option<RunId> {
    match e.node_states_in(context)?[node] {
        NodeState::Done { run, .. } => Some(run),
        _ => None,
    }
}

#[test]
fn a_child_shares_what_does_not_depend_on_what_it_sets() {
    let mut e = waves(false);
    assert_eq!(finish(&mut e), [WAVE, SCALE, MIX]);
    child(&mut e, 1, &[(FREQUENCY, "2")], Priority::Foreground);
    // `scale` is the root's: one run.
    assert_eq!(finish(&mut e), [WAVE, MIX]);
    assert_eq!(result(&e, 1, SCALE), result(&e, ROOT, SCALE));
    assert_ne!(result(&e, 1, WAVE), result(&e, ROOT, WAVE));
    assert_ne!(result(&e, 1, MIX), result(&e, ROOT, MIX));
    // What it sets is its own; the rest it takes from the root.
    let params = e.params_in(1).unwrap();
    assert_eq!(params[0].state.text.as_deref(), Some("2"));
    assert_eq!(params[1].state.text.as_deref(), Some("1"));
    assert_eq!(e.params()[0].state.text.as_deref(), Some("1"));
}

#[test]
fn siblings_with_the_same_values_share_everything() {
    let mut e = waves(false);
    finish(&mut e);
    child(&mut e, 1, &[(FREQUENCY, "2")], Priority::Foreground);
    child(&mut e, 2, &[(FREQUENCY, "2.0")], Priority::Foreground);
    assert_eq!(finish(&mut e), [WAVE, MIX]);
    assert_eq!(e.node_states_in(1), e.node_states_in(2));
    // Nothing is shown in a context which shows nothing.
    e.set_demand_in(2, &BTreeSet::new());
    e.set_context(
        3,
        ROOT,
        values(&[(FREQUENCY, "3")]),
        Priority::Foreground,
        BTreeSet::new(),
    )
    .unwrap();
    assert!(finish(&mut e).is_empty());
    assert_eq!(e.node_states_in(3).unwrap()[WAVE], NodeState::Idle);
}

#[test]
fn a_value_of_the_root_reaches_a_child_which_does_not_set_it() {
    let mut e = waves(false);
    finish(&mut e);
    child(&mut e, 1, &[(FREQUENCY, "2")], Priority::Foreground);
    finish(&mut e);
    e.set_parameter(GAIN, Some("3".into()));
    // `scale` once for both, `mix` in each.
    assert_eq!(finish(&mut e), [SCALE, MIX, MIX]);
    assert_eq!(e.params_in(1).unwrap()[1].state.text.as_deref(), Some("3"));
    assert_eq!(result(&e, 1, SCALE), result(&e, ROOT, SCALE));
    // Unless it sets it, which it may stop doing.
    e.set_parameter_in(1, GAIN, Some("4".into()));
    assert_eq!(finish(&mut e), [SCALE, MIX]);
    assert_ne!(result(&e, 1, SCALE), result(&e, ROOT, SCALE));
    e.unset_parameter(1, GAIN);
    assert_eq!(finish(&mut e), [MIX]);
    assert_eq!(result(&e, 1, SCALE), result(&e, ROOT, SCALE));
}

#[test]
fn a_child_setting_a_condition_chooses_another_branch_only_there() {
    let mut e = picking(true, false);
    assert_eq!(finish(&mut e), [0, 2]);
    let which = explicit(2);
    e.set_context(
        1,
        ROOT,
        values(&[(which, "b")]),
        Priority::Foreground,
        BTreeSet::new(),
    )
    .unwrap();
    e.set_demand_in(1, &names(&["pick"]));
    assert_eq!(finish(&mut e), [1, 2]);
    let child = e.graph_in(1).unwrap();
    assert!(child.inactive(NodeId(0)) && !child.inactive(NodeId(1)));
    assert!(e.graph().inactive(NodeId(1)) && !e.graph().inactive(NodeId(0)));
    assert_ne!(result(&e, 1, 2), result(&e, ROOT, 2));
}

#[test]
fn a_result_which_decides_in_a_child_decides_for_that_child() {
    let mut e = deciding(false);
    let decide = runs(&mut e)[0].0;
    e.done(decide, decided("a"));
    assert_eq!(finish(&mut e), [1, 3]);
    let r = explicit(0);
    e.set_context(
        1,
        ROOT,
        values(&[(r, "2")]),
        Priority::Foreground,
        BTreeSet::new(),
    )
    .unwrap();
    e.set_demand_in(1, &names(&["pick"]));
    // Only what decides first, then the branch it chooses there.
    let [(run, 0)] = runs(&mut e)[..] else {
        panic!("decide runs in the child");
    };
    assert!(matches!(
        e.node_states_in(1).unwrap()[3],
        NodeState::Pending
    ));
    e.done(run, decided("b"));
    assert_eq!(finish(&mut e), [2, 3]);
    assert!(e.graph_in(1).unwrap().inactive(NodeId(1)));
    assert!(e.graph().inactive(NodeId(2)));
    assert!(result(&e, 1, 3).is_some());
}

#[test]
fn recomputing_in_a_child_also_recomputes_what_the_root_shares() {
    let mut e = waves(false);
    finish(&mut e);
    child(&mut e, 1, &[(FREQUENCY, "2")], Priority::Foreground);
    finish(&mut e);
    e.recompute_in(1, NodeId(SCALE));
    assert!(matches!(e.node_states()[SCALE], NodeState::Running { .. }));
    // Once, and then what takes it in each context.
    assert_eq!(finish(&mut e), [SCALE, MIX, MIX]);
    assert_eq!(result(&e, 1, SCALE), result(&e, ROOT, SCALE));
    // What only the child has is its own.
    e.recompute_in(1, NodeId(WAVE));
    assert_eq!(finish(&mut e), [WAVE, MIX]);
}

#[test]
fn a_background_context_runs_only_while_the_foreground_has_no_work() {
    let mut e = waves(false);
    assert_eq!(started_nodes(&mut e), [WAVE, SCALE]);
    child(&mut e, 1, &[(FREQUENCY, "2")], Priority::Background);
    // The root has work.
    assert!(e.foreground_busy());
    assert!(runs(&mut e).is_empty());
    assert_eq!(e.node_states_in(1).unwrap()[WAVE], NodeState::Pending);
    let [(wave, _), (scale, _)] = e.active().map(|a| (a.run, a.node)).collect::<Vec<_>>()[..]
    else {
        panic!("both run");
    };
    e.done(wave, output("w"));
    e.done(scale, output("s"));
    // The root's `mix` before anything of the child.
    assert_eq!(started_nodes(&mut e), [MIX]);
    let mix = e.active().next().unwrap().run;
    e.done(mix, output("m"));
    assert!(!e.foreground_busy());
    let [(background, WAVE)] = runs(&mut e)[..] else {
        panic!("the child's wave runs");
    };
    assert!(!e.foreground_busy());

    // Work for the root does not stop it, but nothing more starts.
    e.set_parameter(FREQUENCY, Some("3".into()));
    let requests = e.take_requests();
    let cancels = |r: &Request| matches!(r, Request::Cancel { .. });
    assert!(!requests.iter().any(cancels), "{requests:?}");
    let wave = requests.iter().find_map(|r| match r {
        Request::Run {
            run, node: WAVE, ..
        } => Some(*run),
        _ => None,
    });
    let wave = wave.expect("the root's wave runs");
    assert!(!e.is_stale(background) && e.foreground_busy());
    e.done(background, output("b"));
    assert!(runs(&mut e).is_empty());
    assert_eq!(e.node_states_in(1).unwrap()[MIX], NodeState::Pending);
    // The root first, then the child.
    e.done(wave, output("w"));
    assert_eq!(finish(&mut e), [MIX, MIX]);
    assert!(result(&e, 1, MIX).is_some());
}

#[test]
fn what_a_foreground_context_needs_is_no_background_work() {
    let mut e = waves(false);
    finish(&mut e);
    child(&mut e, 1, &[(FREQUENCY, "2")], Priority::Background);
    let [(run, WAVE)] = runs(&mut e)[..] else {
        panic!("the child's wave runs");
    };
    assert!(!e.foreground_busy());
    // The root comes to need the same.
    child(&mut e, 2, &[(FREQUENCY, "2")], Priority::Foreground);
    assert!(e.foreground_busy());
    assert!(runs(&mut e).is_empty());
    e.done(run, output("w"));
    assert_eq!(result(&e, 1, WAVE), result(&e, 2, WAVE));
}

#[test]
fn dropping_a_child_keeps_what_the_root_shares_and_forgets_the_rest() {
    let mut e = waves(false);
    finish(&mut e);
    child(&mut e, 1, &[(FREQUENCY, "2")], Priority::Foreground);
    finish(&mut e);
    let (wave, mix) = (result(&e, 1, WAVE).unwrap(), result(&e, 1, MIX).unwrap());
    let scale = result(&e, ROOT, SCALE).unwrap();
    e.take_requests();
    e.drop_context(1);
    assert_eq!(forgotten(&e.take_requests()), [wave, mix]);
    assert_eq!(result(&e, ROOT, SCALE), Some(scale));
    assert!(!e.has_context(1) && e.node_states_in(1).is_none());

    // What is underway is stopped.
    child(&mut e, 1, &[(FREQUENCY, "3")], Priority::Foreground);
    let [(run, WAVE)] = runs(&mut e)[..] else {
        panic!("the child's wave runs");
    };
    e.drop_context(1);
    assert!(e.is_stale(run));
    assert!(
        e.take_requests()
            .contains(&Request::Cancel { runs: vec![run] })
    );
}

#[test]
fn a_context_below_a_child_takes_its_values() {
    let mut e = waves(false);
    finish(&mut e);
    child(&mut e, 1, &[(FREQUENCY, "2")], Priority::Foreground);
    finish(&mut e);
    e.set_context(
        2,
        1,
        values(&[(GAIN, "5")]),
        Priority::Foreground,
        BTreeSet::new(),
    )
    .unwrap();
    e.set_demand_in(2, &names(&["mix"]));
    assert_eq!(finish(&mut e), [SCALE, MIX]);
    assert_eq!(result(&e, 2, WAVE), result(&e, 1, WAVE));
    // No cycles, and the root is not set.
    assert!(
        e.set_context(1, 2, BTreeMap::new(), Priority::Foreground, BTreeSet::new())
            .is_err()
    );
    assert!(
        e.set_context(
            ROOT,
            1,
            BTreeMap::new(),
            Priority::Foreground,
            BTreeSet::new()
        )
        .is_err()
    );
    // Dropped with its parent.
    e.drop_context(1);
    assert!(!e.has_context(2));
}

#[test]
fn clearing_drops_what_is_kept_of_every_context() {
    let mut e = waves(true);
    finish(&mut e);
    child(&mut e, 1, &[(FREQUENCY, "2")], Priority::Foreground);
    finish(&mut e);
    let wave = result(&e, 1, WAVE).unwrap();
    e.clear_results(NodeId(WAVE));
    // What is shown stays.
    assert_eq!(result(&e, 1, WAVE), Some(wave));
    e.take_requests();
    // But is not kept any more.
    e.drop_context(1);
    assert!(forgotten(&e.take_requests()).contains(&wave));
    e.set_parameter(FREQUENCY, Some("2".into()));
    assert_eq!(finish(&mut e), [WAVE, MIX]);

    // Without clearing, it would have been found again.
    let mut e = waves(true);
    finish(&mut e);
    child(&mut e, 1, &[(FREQUENCY, "2")], Priority::Foreground);
    finish(&mut e);
    e.drop_context(1);
    e.set_parameter(FREQUENCY, Some("2".into()));
    assert_eq!(finish(&mut e), [MIX]);
}

/// `load(n)`, `bounds(load)` defining `p`, and `select(p)`.
fn defined_by(n: &str) -> Engine {
    let mut g = GraphBuilder::new();
    let n_input = input("n", "int", Binding::Implicit);
    let load = g.add_node("load", None, vec![n_input], "float").unwrap();
    let x = input("x", "float", Binding::Node { node: load });
    let bounds = g
        .add_node("bounds", None, vec![x], "Parameter[float]")
        .unwrap();
    let p = g.add_parameter("float", Some("p".into()));
    g.parameters[p.0].source = Some(bounds);
    let t = input("t", "float", Binding::Parameter { parameter: p });
    g.add_node("select", None, vec![t], "float").unwrap();
    let mut e = engine(g.build().unwrap());
    e.set_parameter(N, Some(n.into()));
    e
}

const N: ParamKey = ParamKey::Implicit {
    node: NodeId(0),
    input: 0,
};

/// Finishes `load` and then `bounds` with the maximum `max`, in whichever
/// context they run.
fn define(e: &mut Engine, max: &str) {
    let [(load, 0)] = runs(e)[..] else {
        panic!("load runs first");
    };
    e.done(load, Output::default());
    let [(run, 1)] = runs(e)[..] else {
        panic!("then bounds");
    };
    bounds(e, run, max, None);
}

#[test]
fn a_parameter_a_node_defines_has_what_that_node_says_in_each_context() {
    let mut e = defined_by("1");
    define(&mut e, "9.0");
    e.set_parameter(P, Some("5".into()));
    let [(_, 2)] = runs(&mut e)[..] else {
        panic!("select runs");
    };
    let set = |e: &mut Engine, id, n: &str| {
        e.set_context(
            id,
            ROOT,
            values(&[(N, n)]),
            Priority::Foreground,
            BTreeSet::new(),
        )
        .unwrap();
        e.set_demand_in(id, &names(&["select"]));
    };
    // The same `bounds`: the same limits.
    set(&mut e, 1, "1");
    assert_eq!(e.params_in(1).unwrap()[0].limits, e.params()[0].limits);
    // Another one: its own, and the value the root has is too large there.
    set(&mut e, 2, "2");
    assert!(e.params_in(2).unwrap()[0].pending);
    define(&mut e, "3.0");
    let params = e.params_in(2).unwrap();
    assert_eq!(
        params[0].limits.as_ref().unwrap().max.as_deref(),
        Some("3.0")
    );
    assert!(params[0].state.error.is_some());
    assert_eq!(e.node_states_in(2).unwrap()[2], NodeState::Waiting);
    assert!(runs(&mut e).is_empty());
    // Only there: the root keeps its value.
    assert_eq!(e.params()[0].state.error, None);
    assert!(matches!(e.node_states()[2], NodeState::Running { .. }));
}

#[test]
fn a_value_a_child_sets_which_its_limits_refuse_is_missing_there_only() {
    let mut e = defined_by("1");
    define(&mut e, "9.0");
    e.set_parameter(P, Some("5".into()));
    finish(&mut e);
    let values = values(&[(N, "2"), (P, "4")]);
    e.set_context(1, ROOT, values, Priority::Foreground, BTreeSet::new())
        .unwrap();
    e.set_demand_in(1, &names(&["select"]));
    define(&mut e, "3.0");
    // Not the largest it may be, nor what the root has.
    assert!(runs(&mut e).is_empty());
    let params = e.params_in(1).unwrap();
    assert_eq!(params[0].state.text.as_deref(), Some("4"));
    assert!(params[0].state.error.is_some());
    assert_eq!(e.node_states_in(1).unwrap()[2], NodeState::Waiting);
    assert!(matches!(e.node_states()[2], NodeState::Done { .. }));
    // A value it allows is used.
    e.set_parameter_in(1, P, Some("2".into()));
    assert_eq!(started_nodes(&mut e), [2]);
}

#[test]
fn a_context_confirms_what_it_was_told_to() {
    let mut e = confirming();
    e.set_parameter(SLOW_X, Some("1".into()));
    let ticket = ticket(&e);
    let confirmed = BTreeSet::from([NodeId(0)]);
    let values = values(&[(SLOW_X, "2")]);
    e.set_context(1, ROOT, values, Priority::Foreground, confirmed)
        .unwrap();
    e.set_demand_in(1, &names(&["after"]));
    // Runs there, while the root still asks.
    assert_eq!(started_nodes(&mut e), [0]);
    assert_eq!(
        e.node_states()[0],
        NodeState::Blocked {
            node: NodeId(0),
            run: ticket
        }
    );
    // Confirming in the root runs only the root's.
    e.confirm_in(1, ticket);
    assert!(runs(&mut e).is_empty());
    e.confirm(ticket);
    assert_eq!(started_nodes(&mut e), [0]);
}

#[test]
fn rows_selected_in_a_child_set_its_values() {
    let mut e = selecting();
    let run = runs(&mut e)[0].0;
    e.done(run, table_of("id", "Int64"));
    e.set_context(
        1,
        ROOT,
        BTreeMap::new(),
        Priority::Foreground,
        BTreeSet::new(),
    )
    .unwrap();
    let table = TableRef {
        node: NodeId(0),
        path: Vec::new(),
        stored: false,
    };
    let row = PickedRow {
        row: 3,
        values: vec![7u64.into()],
    };
    e.select_row_in(1, table.clone(), run, row);
    assert_eq!(e.selected_in(1).len(), 1);
    assert!(e.selected().is_empty());
    let p = e.params_in(1).unwrap()[0].clone();
    assert_eq!(p.state.text.as_deref(), Some("7"));
    assert_eq!(e.params()[0].state.text, None);
    // Kept while the child has what it set.
    e.set_parameter_in(1, p.key, Some("8".into()));
    assert!(e.selected_in(1).is_empty());
}

/// The runs of `node` asked for with a place for what they display.
fn debug_runs(e: &mut Engine, node: usize) -> Vec<RunId> {
    let requests = e.take_requests();
    let found = requests.iter().filter_map(|r| match r {
        Request::Run {
            run,
            node: n,
            debug: Some(_),
            ..
        } if *n == node => Some(*run),
        _ => None,
    });
    found.collect()
}

/// A context below `parent`, showing `mix`.
fn below(e: &mut Engine, id: ContextId, parent: ContextId, values: &[(ParamKey, &str)]) {
    let values = super::contexts::values(values);
    let set = e.set_context(id, parent, values, Priority::Foreground, BTreeSet::new());
    set.unwrap();
    e.set_demand_in(id, &names(&["mix"]));
}

#[test]
fn debug_in_a_context_runs_the_node_there_and_below_it_without_a_cache_key() {
    let mut e = waves(true);
    finish(&mut e);
    child(&mut e, 1, &[], Priority::Foreground);
    child(&mut e, 2, &[], Priority::Foreground);
    below(&mut e, 3, 1, &[]);
    // Everyone shares the root's results.
    assert!(finish(&mut e).is_empty());

    // The scope says it for the context and for what is below it.
    e.set_debug_in(1, &names(&["wave"]));
    e.set_debug_in(3, &names(&["wave"]));
    let runs = debug_runs(&mut e, WAVE);
    // Where they agree on the values they share the run.
    assert_eq!(runs.len(), 1);
    e.displayed(runs[0], shown(1));
    e.done(runs[0], output("w"));
    finish(&mut e);
    let (one, three) = (e.displays_in(1), e.displays_in(3));
    assert_eq!(one[&NodeId(WAVE)].of, runs[0]);
    assert_eq!(one, three);
    // The sibling and the root keep nothing.
    assert!(e.displays_in(2).is_empty());
    assert!(e.displays().is_empty());
    assert_eq!(e.debug_in(1), names(&["wave"]));

    // Where it is on, results are not found again: the function is called.
    e.set_parameter_in(1, FREQUENCY, Some("2".into()));
    finish(&mut e);
    e.set_parameter_in(1, FREQUENCY, Some("1".into()));
    assert!(finish(&mut e).contains(&WAVE));
    // Where it is not, they are taken from the cache.
    e.set_parameter_in(2, FREQUENCY, Some("2".into()));
    finish(&mut e);
    e.set_parameter_in(2, FREQUENCY, Some("1".into()));
    assert!(!finish(&mut e).contains(&WAVE));
}

#[test]
fn a_context_joining_a_debugged_result_has_its_display_without_a_run() {
    let mut e = waves(true);
    finish(&mut e);
    child(&mut e, 1, &[], Priority::Foreground);
    e.set_debug_in(1, &names(&["wave"]));
    let runs = debug_runs(&mut e, WAVE);
    assert_eq!(runs.len(), 1);
    e.displayed(runs[0], shown(1));
    e.done(runs[0], output("w"));
    finish(&mut e);
    e.take_requests();

    // A tab opened below it, which says it debugs too: nothing is computed.
    below(&mut e, 2, 1, &[]);
    e.set_debug_in(2, &names(&["wave"]));
    assert!(debug_runs(&mut e, WAVE).is_empty());
    assert_eq!(e.displays_in(2), e.displays_in(1));
    assert_eq!(e.displays_in(2)[&NodeId(WAVE)].of, runs[0]);
    // The display is not forgotten while one of them has it.
    let source = e.displays_in(2)[&NodeId(WAVE)].source;
    e.set_debug_in(1, &names(&[]));
    assert!(e.displays_in(1).is_empty());
    let forgotten = e.take_requests().into_iter().any(|r| match r {
        Request::Forget { runs } => runs.contains(&source),
        _ => false,
    });
    assert!(!forgotten);
}

#[test]
fn contexts_with_other_values_keep_displays_of_their_own() {
    let mut e = waves(false);
    finish(&mut e);
    child(&mut e, 1, &[(FREQUENCY, "2")], Priority::Foreground);
    child(&mut e, 2, &[(FREQUENCY, "3")], Priority::Foreground);
    finish(&mut e);
    e.set_debug_in(1, &names(&["wave"]));
    e.set_debug_in(2, &names(&["wave"]));
    let runs = debug_runs(&mut e, WAVE);
    assert_eq!(runs.len(), 2);
    for &run in &runs {
        e.displayed(run, shown(1));
        e.done(run, output("w"));
    }
    finish(&mut e);
    e.take_requests();
    let (one, two) = (
        e.displays_in(1)[&NodeId(WAVE)].clone(),
        e.displays_in(2)[&NodeId(WAVE)].clone(),
    );
    assert_ne!(one.of, two.of);

    // Turning it off in one drops only what that one displayed.
    e.set_debug_in(1, &names(&[]));
    assert!(e.displays_in(1).is_empty());
    assert_eq!(e.displays_in(2)[&NodeId(WAVE)], two);
    let forgotten: Vec<RunId> = e
        .take_requests()
        .into_iter()
        .flat_map(|r| match r {
            Request::Forget { runs } => runs,
            _ => Vec::new(),
        })
        .collect();
    assert!(forgotten.contains(&one.run) && forgotten.contains(&one.source));
    assert!(!forgotten.contains(&two.run) && !forgotten.contains(&two.source));

    // A context which is dropped takes its displays with it.
    e.drop_context(2);
    assert!(e.displays_in(2).is_empty());
    let forgotten: Vec<RunId> = e
        .take_requests()
        .into_iter()
        .flat_map(|r| match r {
            Request::Forget { runs } => runs,
            _ => Vec::new(),
        })
        .collect();
    assert!(forgotten.contains(&two.run) && forgotten.contains(&two.source));
}

#[test]
fn the_contexts_of_jobs_never_keep_displays() {
    let mut e = waves(true);
    finish(&mut e);
    child(&mut e, 1, &[], Priority::Foreground);
    e.set_debug_in(1, &names(&["wave"]));
    let own = debug_runs(&mut e, WAVE);
    e.done(own[0], output("w"));
    finish(&mut e);
    // A combination of a job below it, with other values, as the session makes
    // it: it is told to keep displays, and does not.
    let job = crate::FIRST_SESSION_CONTEXT;
    let values = super::contexts::values(&[(FREQUENCY, "5")]);
    e.set_context(job, 1, values, Priority::Background, BTreeSet::new())
        .unwrap();
    e.set_demand_in(job, &names(&["mix"]));
    e.set_debug_in(job, &names(&["wave"]));
    assert!(e.debug_in(job).is_empty());
    let requests = e.take_requests();
    let ran = requests
        .iter()
        .any(|r| matches!(r, Request::Run { node, debug: None, .. } if *node == WAVE));
    assert!(ran);
    assert!(
        !requests
            .iter()
            .any(|r| matches!(r, Request::Run { debug: Some(_), .. }))
    );
}

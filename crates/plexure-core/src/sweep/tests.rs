use super::*;
use crate::graph::{Binding, Branch, BranchSource, Conditional, GraphBuilder, Input, ParamId};
use crate::protocol::{Output, Request, RunId};
use crate::value::Choices;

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
const Q: ParamKey = ParamKey::Explicit {
    parameter: ParamId(1),
};
const MODE: ParamKey = ParamKey::Explicit {
    parameter: ParamId(2),
};

/// `p: int` (at most 10), `q: float`, `mode: bool`; `load(p)` with `confirm`,
/// `fit(load, q)` with `persist`, `slow(p)` with `confirm`, which `pick`
/// takes when `mode` is true and `fit` otherwise; `pick` with `cache`, and
/// `plain(p)` keeping nothing.
fn graph() -> Graph {
    let mut g = GraphBuilder::new();
    let p = g.add_parameter("int", Some("p".into()));
    g.parameters[p.0].limits.max = Some("10".into());
    let q = g.add_parameter("float", Some("q".into()));
    let mode = g.add_parameter("bool", Some("mode".into()));
    let param = |name: &str, ty: &str, parameter| input(name, ty, Binding::Parameter { parameter });
    let load = g
        .add_node("load", None, vec![param("p", "int", p)], "int")
        .unwrap();
    g.nodes[load.0].confirm = true;
    let fit = g
        .add_node(
            "fit",
            None,
            vec![
                input("data", "int", Binding::Node { node: load }),
                param("q", "float", q),
            ],
            "float",
        )
        .unwrap();
    g.nodes[fit.0].storage.persist = true;
    let slow = g
        .add_node("slow", None, vec![param("p", "int", p)], "float")
        .unwrap();
    g.nodes[slow.0].confirm = true;
    let branch = |label: &str, node| Branch {
        label: label.into(),
        source: BranchSource::Node { node },
    };
    let by = Binding::Conditional(Conditional {
        condition: Some(mode),
        by_node: None,
        branches: vec![branch("true", slow), branch("false", fit)],
        optional: false,
        chosen: None,
    });
    let pick = g
        .add_node("pick", None, vec![input("v", "float", by)], "float")
        .unwrap();
    g.nodes[pick.0].storage.cache = true;
    g.add_node("plain", None, vec![param("p", "int", p)], "int")
        .unwrap();
    g.build().unwrap()
}

const LOAD: NodeId = NodeId(0);
const FIT: NodeId = NodeId(1);
const SLOW: NodeId = NodeId(2);
const PICK: NodeId = NodeId(3);

fn axis(label: &str, ty: &str, values: Values) -> Axis {
    Axis {
        label: label.into(),
        ty: ty.into(),
        values,
    }
}

fn list(values: &[&str]) -> Values {
    Values::List {
        values: values.iter().map(|v| v.to_string()).collect(),
    }
}

fn texts(values: &[&str]) -> Vec<String> {
    values.iter().map(|v| v.to_string()).collect()
}

fn sweep(targets: &[&str], confirmed: &[&str], axes: Vec<Axis>) -> Sweep {
    Sweep {
        id: 1,
        targets: texts(targets),
        confirmed: texts(confirmed),
        axes,
        ..Sweep::default()
    }
}

fn resolve(sweep: &Sweep) -> Result<ResolvedSweep, Vec<String>> {
    sweep.resolve(&graph(), &[])
}

#[test]
fn the_last_axis_changes_fastest() {
    let sweep = sweep(
        &["fit"],
        &["load"],
        vec![
            axis("p", "int", list(&["1", "2", "3"])),
            axis("q", "float", list(&["0.5", "1"])),
        ],
    );
    let resolved = resolve(&sweep).unwrap();
    assert_eq!(resolved.count(), 6);
    let all: Vec<Vec<(ParamKey, String)>> = resolved.combinations().collect();
    let pair = |p: &str, q: &str| vec![(P, p.to_owned()), (Q, q.to_owned())];
    assert_eq!(
        all,
        [
            pair("1", "0.5"),
            pair("1", "1"),
            pair("2", "0.5"),
            pair("2", "1"),
            pair("3", "0.5"),
            pair("3", "1"),
        ]
    );
    assert_eq!(resolved.describe(3), "p=2, q=1");
    // Without axes there is one: the values of the inputs.
    let resolved = resolve(&self::sweep(&["fit"], &["load"], Vec::new())).unwrap();
    assert_eq!(resolved.count(), 1);
    assert!(resolved.combination(0).is_empty());
}

#[test]
fn ranges_do_not_drift_and_include_the_end_if_hit() {
    let tenths = range(ValueType::Float, "0", "1", "0.1").unwrap();
    assert_eq!(
        tenths,
        texts(&[
            "0", "0.1", "0.2", "0.3", "0.4", "0.5", "0.6", "0.7", "0.8", "0.9", "1"
        ])
    );
    assert_eq!(
        range(ValueType::Float, "0", "1", "0.25").unwrap(),
        texts(&["0", "0.25", "0.5", "0.75", "1"])
    );
    assert_eq!(
        range(ValueType::Float, "1", "0", "-0.5").unwrap(),
        texts(&["1", "0.5", "0"])
    );
    assert_eq!(
        range(ValueType::Int, "0", "10", "4").unwrap(),
        texts(&["0", "4", "8"])
    );
    assert_eq!(
        range(ValueType::Int, "3", "-3", "-3").unwrap(),
        texts(&["3", "0", "-3"])
    );
    assert!(range(ValueType::Int, "0", "3", "0").is_err());
    assert!(range(ValueType::Int, "0", "3", "-1").is_err());
    assert!(range(ValueType::Float, "0", "1e9", "1e-3").is_err());
    assert!(range(ValueType::Int, "a", "3", "1").is_err());
}

#[test]
fn values_the_limits_refuse_are_reported() {
    let refused = sweep(
        &["fit"],
        &["load"],
        vec![axis("p", "int", list(&["1", "11", "x"]))],
    );
    let problems = resolve(&refused).unwrap_err();
    assert_eq!(problems.len(), 1, "{problems:?}");
    assert!(problems[0].starts_with("p: "), "{problems:?}");
    assert!(problems[0].contains("11"), "{problems:?}");
    assert!(problems[0].contains("`x`"), "{problems:?}");
    // A range of something else than numbers.
    let not_numbers = sweep(
        &["pick"],
        &["load", "slow"],
        vec![axis(
            "mode",
            "bool",
            Values::Range {
                start: "0".into(),
                stop: "1".into(),
                step: "1".into(),
            },
        )],
    );
    assert!(resolve(&not_numbers).is_err());
    // Values are taken once.
    let twice = sweep(
        &["fit"],
        &["load"],
        vec![axis("p", "int", list(&["1", "01", "1"]))],
    );
    assert_eq!(resolve(&twice).unwrap().count(), 2);
}

#[test]
fn all_choices_are_those_of_a_bool_an_enum_or_the_limits() {
    let mut g = GraphBuilder::new();
    let flag = g.add_parameter("bool", Some("flag".into()));
    let color = g.add_parameter("Color", Some("color".into()));
    g.parameters[color.0].choices = Some(Choices {
        options: texts(&["RED", "GREEN"]),
        multiple: false,
    });
    let size = g.add_parameter("int", Some("size".into()));
    g.parameters[size.0].limits.choices = Some(vec![
        crate::value::ValueChoice {
            label: "small".into(),
            value: "1".into(),
        },
        crate::value::ValueChoice {
            label: "large".into(),
            value: "9".into(),
        },
    ]);
    let param = |name: &str, ty: &str, parameter| input(name, ty, Binding::Parameter { parameter });
    let node = g
        .add_node(
            "f",
            None,
            vec![
                param("a", "bool", flag),
                param("b", "Color", color),
                param("c", "int", size),
            ],
            "int",
        )
        .unwrap();
    g.nodes[node.0].storage.cache = true;
    let graph = g.build().unwrap();
    let mut engine = Engine::default();
    engine.set_graph(graph.clone());
    let all = vec![
        axis("flag", "bool", Values::AllChoices),
        axis("color", "Color", Values::AllChoices),
        axis("size", "int", Values::AllChoices),
    ];
    let resolved = sweep(&["f"], &[], all)
        .resolve(&graph, &engine.params())
        .unwrap();
    let values: Vec<&Vec<String>> = resolved.axes.iter().map(|(_, v)| v).collect();
    assert_eq!(
        values,
        [
            &texts(&["false", "true"]),
            &texts(&["RED", "GREEN"]),
            &texts(&["small", "large"])
        ]
    );
    // Numbers have none.
    let none = sweep(
        &["fit"],
        &["load"],
        vec![axis("p", "int", Values::AllChoices)],
    );
    assert!(resolve(&none).is_err());
}

#[test]
fn what_is_gone_is_dropped_with_a_warning() {
    let old = sweep(
        &["fit", "gone", "plain"],
        &["load"],
        vec![
            axis("p", "int", list(&["1", "2"])),
            axis("r", "int", list(&["1", "2"])),
            // Not of this type any more.
            axis("q", "int", list(&["1", "2"])),
        ],
    );
    let resolved = resolve(&old).unwrap();
    assert_eq!(resolved.targets, [FIT]);
    assert_eq!(resolved.count(), 2);
    assert_eq!(resolved.warnings.len(), 4, "{:?}", resolved.warnings);
    // With no node left, nothing can run.
    assert!(resolve(&sweep(&["gone"], &[], Vec::new())).is_err());
}

#[test]
fn confirm_nodes_on_any_branch_need_to_be_included() {
    let graph = graph();
    // `mode` is not set: no branch is in use, and `slow` still counts.
    let all = sweep(&["pick"], &[], Vec::new());
    assert_eq!(all.needs_confirming(&graph), [LOAD, SLOW]);
    assert_eq!(
        sweep(&["fit"], &[], Vec::new()).needs_confirming(&graph),
        [LOAD]
    );
    let problems = resolve(&sweep(&["pick"], &["load"], Vec::new())).unwrap_err();
    assert_eq!(problems.len(), 1, "{problems:?}");
    assert!(problems[0].contains("`slow`"), "{problems:?}");
    let resolved = resolve(&sweep(&["pick"], &["load", "slow"], Vec::new())).unwrap();
    assert_eq!(resolved.confirmed, [LOAD, SLOW].into());
    // The parameters of every branch are offered.
    assert_eq!(offered_parameters(&graph, &[PICK]), [P, Q, MODE]);
    assert_eq!(candidates(&graph), [FIT, PICK]);
}

/// The engine of [`graph`] with `p` 1, `q` 1 and `mode` false.
fn engine() -> Engine {
    let mut engine = Engine::default();
    engine.set_graph(graph());
    for (key, text) in [(P, "1"), (Q, "1"), (MODE, "false")] {
        engine.set_parameter(key, Some(text.into()));
    }
    engine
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

fn output(text: &str) -> Output {
    Output {
        text: text.into(),
        ty: "float".into(),
        ..Output::default()
    }
}

/// Confirms what the root waits for and finishes every run, then advances.
fn settle(e: &mut Engine, sweeps: &mut Sweeps) -> usize {
    let mut count = 0;
    loop {
        sweeps.advance(e, true);
        for state in e.node_states().to_vec() {
            if let NodeState::Blocked { run, .. } = state {
                e.confirm(run);
            }
        }
        let new = runs(e);
        if new.is_empty() {
            sweeps.advance(e, true);
            return count;
        }
        for (run, _) in new {
            e.done(run, output(&run.to_string()));
            count += 1;
        }
    }
}

fn status(sweeps: &Sweeps) -> SweepStatus {
    sweeps.statuses().remove(0)
}

#[test]
fn a_sweep_computes_every_combination_without_asking_and_drops_its_contexts() {
    let mut e = engine();
    let mut sweeps = Sweeps::default();
    settle(&mut e, &mut sweeps);
    let started = sweeps.start(
        &e,
        sweep(
            &["fit"],
            &["load"],
            vec![
                axis("p", "int", list(&["1", "2", "3"])),
                axis("q", "float", list(&["1", "2"])),
            ],
        ),
    );
    assert!(started.is_ok(), "{started:?}");
    // `fit` for the 5 combinations the root has not, and `load` for each
    // of those with another `p`: it keeps nothing, so it goes with the
    // combination.
    assert_eq!(settle(&mut e, &mut sweeps), 9);
    let status = status(&sweeps);
    assert_eq!((status.total, status.done, status.failed), (6, 6, 0));
    assert!(status.finished() && status.current.is_empty());
    assert!(!e.has_context(FIRST_SESSION_CONTEXT));
    // The root is as it was.
    assert_eq!(e.params()[0].state.text.as_deref(), Some("1"));
    // A sweep which cannot run is not started.
    assert!(sweeps.start(&e, sweep(&["fit"], &[], Vec::new())).is_err());
}

#[test]
fn at_most_parallel_combinations_run_at_once_and_none_start_while_the_root_computes() {
    let mut e = engine();
    let mut sweeps = Sweeps::default();
    settle(&mut e, &mut sweeps);
    let mut many = sweep(
        &["fit"],
        &["load"],
        vec![axis("p", "int", list(&["2", "3", "4", "5"]))],
    );
    many.parallel = 2;
    sweeps.start(&e, many).unwrap();
    sweeps.advance(&mut e, true);
    let first = runs(&mut e);
    assert_eq!(first.len(), 2, "{first:?}");
    assert_eq!(status(&sweeps).current, ["p=2", "p=3"]);
    // The user changes a value: the root computes first.
    e.set_parameter(Q, Some("5".into()));
    let root = runs(&mut e);
    assert_eq!(root.iter().map(|r| r.1).collect::<Vec<_>>(), [FIT.0]);
    assert!(e.foreground_busy());
    // What was started finishes, nothing new starts.
    for (run, _) in &first {
        e.done(*run, output("loaded"));
    }
    sweeps.advance(&mut e, true);
    assert!(runs(&mut e).is_empty());
    assert_eq!(status(&sweeps).done, 0);
    // Once the root is done, the sweep goes on.
    e.done(root[0].0, output("fit"));
    let pick = runs(&mut e);
    assert_eq!(pick.iter().map(|r| r.1).collect::<Vec<_>>(), [PICK.0]);
    sweeps.advance(&mut e, true);
    assert!(runs(&mut e).is_empty());
    e.done(pick[0].0, output("pick"));
    sweeps.advance(&mut e, true);
    let fits = runs(&mut e);
    assert_eq!(fits.len(), 2, "{fits:?}");
    for (run, _) in fits {
        e.done(run, output("fit"));
    }
    sweeps.advance(&mut e, true);
    assert_eq!(status(&sweeps).done, 2);
    assert_eq!(runs(&mut e).len(), 2);
}

#[test]
fn failures_are_counted_and_told() {
    let mut e = engine();
    let mut sweeps = Sweeps::default();
    settle(&mut e, &mut sweeps);
    sweeps
        .start(
            &e,
            sweep(&["fit"], &["load"], vec![axis("p", "int", list(&["2"]))]),
        )
        .unwrap();
    sweeps.advance(&mut e, true);
    let (run, _) = runs(&mut e)[0];
    let failure = crate::protocol::Failure {
        message: "ValueError: no".into(),
        details: String::new(),
    };
    e.failed(run, failure);
    sweeps.advance(&mut e, true);
    let status = status(&sweeps);
    assert_eq!((status.done, status.failed), (1, 1));
    assert_eq!(status.failures[0].values, "p=2");
    assert_eq!(status.failures[0].message, "fit: `load` failed");
}

#[test]
fn automatic_sweeps_go_over_their_combinations_again_after_a_change() {
    let mut e = engine();
    let mut sweeps = Sweeps::default();
    settle(&mut e, &mut sweeps);
    let mut automatic = sweep(
        &["fit"],
        &["load"],
        vec![axis("q", "float", list(&["2", "3"]))],
    );
    automatic.automatic = true;
    sweeps.set_automatic(&mut e, vec![automatic.clone()]);
    assert_eq!(settle(&mut e, &mut sweeps), 2);
    assert!(status(&sweeps).finished());
    // The same again changes nothing.
    sweeps.set_automatic(&mut e, vec![automatic.clone()]);
    assert_eq!(settle(&mut e, &mut sweeps), 0);
    assert_eq!(status(&sweeps).done, 2);
    // A Clear of a node it does not need changes nothing.
    e.clear_results(PICK);
    assert_eq!(settle(&mut e, &mut sweeps), 0);
    assert_eq!(status(&sweeps).done, 2);
    // A Clear drops what was stored: it is computed again.
    e.clear_results(FIT);
    assert_eq!(settle(&mut e, &mut sweeps), 2);
    assert!(status(&sweeps).finished());
    // As after a reload of the same graph, with nothing kept in the engine.
    e.set_graph(graph());
    sweeps.set_graph(&e);
    assert_eq!(status(&sweeps).done, 0);
    settle(&mut e, &mut sweeps);
    assert!(status(&sweeps).finished());
    assert_eq!(sweeps.automatic(), [automatic]);
    // Paused, it starts nothing; dropped, it is gone.
    e.clear_results(FIT);
    sweeps.pause(1, true);
    assert_eq!(settle(&mut e, &mut sweeps), 0);
    assert!(status(&sweeps).paused);
    sweeps.set_automatic(&mut e, Vec::new());
    assert!(sweeps.is_empty());
}

#[test]
fn runs_are_labelled_with_their_sweep_and_combination() {
    let mut e = engine();
    let mut sweeps = Sweeps::default();
    settle(&mut e, &mut sweeps);
    let mut named = sweep(&["fit"], &["load"], vec![axis("p", "int", list(&["2"]))]);
    named.name = "grid".into();
    e.take_ended();
    sweeps.start(&e, named).unwrap();
    settle(&mut e, &mut sweeps);
    let ended = e.take_ended();
    let of_sweep: Vec<Option<&str>> = ended.iter().map(|r| sweeps.label(r.context)).collect();
    assert_eq!(of_sweep, [Some("grid: p=2"), Some("grid: p=2")]);
}

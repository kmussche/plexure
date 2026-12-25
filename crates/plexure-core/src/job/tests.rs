use super::*;
use crate::graph::{
    Binding, Branch, BranchSource, Conditional, GraphBuilder, Input, ParamId, ViewKind,
};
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

fn job(targets: &[&str], confirmed: &[&str], axes: Vec<Axis>) -> Job {
    Job {
        id: 1,
        targets: texts(targets),
        confirmed: texts(confirmed),
        axes,
        ..Job::default()
    }
}

fn resolve(job: &Job) -> Result<ResolvedJob, Vec<String>> {
    job.resolve(&graph(), &[])
}

#[test]
fn the_last_axis_changes_fastest() {
    let job = job(
        &["fit"],
        &["load"],
        vec![
            axis("p", "int", list(&["1", "2", "3"])),
            axis("q", "float", list(&["0.5", "1"])),
        ],
    );
    let resolved = resolve(&job).unwrap();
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
    let resolved = resolve(&self::job(&["fit"], &["load"], Vec::new())).unwrap();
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
    let refused = job(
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
    let not_numbers = job(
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
    let twice = job(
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
    let resolved = job(&["f"], &[], all)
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
    let none = job(
        &["fit"],
        &["load"],
        vec![axis("p", "int", Values::AllChoices)],
    );
    assert!(resolve(&none).is_err());
}

#[test]
fn what_is_gone_is_dropped_with_a_warning() {
    let old = job(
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
    assert!(resolve(&job(&["gone"], &[], Vec::new())).is_err());
}

#[test]
fn confirm_nodes_on_any_branch_need_to_be_included() {
    let graph = graph();
    // `mode` is not set: no branch is in use, and `slow` still counts.
    let all = job(&["pick"], &[], Vec::new());
    assert_eq!(all.needs_confirming(&graph), [LOAD, SLOW]);
    assert_eq!(
        job(&["fit"], &[], Vec::new()).needs_confirming(&graph),
        [LOAD]
    );
    let problems = resolve(&job(&["pick"], &["load"], Vec::new())).unwrap_err();
    assert_eq!(problems.len(), 1, "{problems:?}");
    assert!(problems[0].contains("`slow`"), "{problems:?}");
    let resolved = resolve(&job(&["pick"], &["load", "slow"], Vec::new())).unwrap();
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
fn settle(e: &mut Engine, jobs: &mut Jobs) -> usize {
    let mut count = 0;
    loop {
        jobs.advance(e, true);
        for state in e.node_states().to_vec() {
            if let NodeState::Blocked { run, .. } = state {
                e.confirm(run);
            }
        }
        let new = runs(e);
        if new.is_empty() {
            jobs.advance(e, true);
            return count;
        }
        for (run, _) in new {
            e.done(run, output(&run.to_string()));
            count += 1;
        }
    }
}

fn status(jobs: &Jobs) -> JobStatus {
    jobs.statuses().remove(0)
}

#[test]
fn a_job_computes_every_combination_without_asking_and_drops_its_contexts() {
    let mut e = engine();
    let mut jobs = Jobs::default();
    settle(&mut e, &mut jobs);
    let started = jobs.start(
        &e,
        job(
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
    assert_eq!(settle(&mut e, &mut jobs), 9);
    let status = status(&jobs);
    assert_eq!((status.total, status.done, status.failed), (6, 6, 0));
    assert!(status.finished() && status.current.is_empty());
    assert!(!e.has_context(FIRST_SESSION_CONTEXT));
    // The root is as it was.
    assert_eq!(e.params()[0].state.text.as_deref(), Some("1"));
    // A job which cannot run is not started.
    assert!(jobs.start(&e, job(&["fit"], &[], Vec::new())).is_err());
}

#[test]
fn at_most_parallel_combinations_run_at_once_and_none_start_while_the_root_computes() {
    let mut e = engine();
    let mut jobs = Jobs::default();
    settle(&mut e, &mut jobs);
    let mut many = job(
        &["fit"],
        &["load"],
        vec![axis("p", "int", list(&["2", "3", "4", "5"]))],
    );
    many.parallel = 2;
    jobs.start(&e, many).unwrap();
    jobs.advance(&mut e, true);
    let first = runs(&mut e);
    assert_eq!(first.len(), 2, "{first:?}");
    assert_eq!(status(&jobs).current, ["p=2", "p=3"]);
    // The user changes a value: the root computes first.
    e.set_parameter(Q, Some("5".into()));
    let root = runs(&mut e);
    assert_eq!(root.iter().map(|r| r.1).collect::<Vec<_>>(), [FIT.0]);
    assert!(e.foreground_busy());
    // What was started finishes, nothing new starts.
    for (run, _) in &first {
        e.done(*run, output("loaded"));
    }
    jobs.advance(&mut e, true);
    assert!(runs(&mut e).is_empty());
    assert_eq!(status(&jobs).done, 0);
    // Once the root is done, the job goes on.
    e.done(root[0].0, output("fit"));
    let pick = runs(&mut e);
    assert_eq!(pick.iter().map(|r| r.1).collect::<Vec<_>>(), [PICK.0]);
    jobs.advance(&mut e, true);
    assert!(runs(&mut e).is_empty());
    e.done(pick[0].0, output("pick"));
    jobs.advance(&mut e, true);
    let fits = runs(&mut e);
    assert_eq!(fits.len(), 2, "{fits:?}");
    for (run, _) in fits {
        e.done(run, output("fit"));
    }
    jobs.advance(&mut e, true);
    assert_eq!(status(&jobs).done, 2);
    assert_eq!(runs(&mut e).len(), 2);
}

#[test]
fn failures_are_counted_and_told() {
    let mut e = engine();
    let mut jobs = Jobs::default();
    settle(&mut e, &mut jobs);
    jobs
        .start(
            &e,
            job(&["fit"], &["load"], vec![axis("p", "int", list(&["2"]))]),
        )
        .unwrap();
    jobs.advance(&mut e, true);
    let (run, _) = runs(&mut e)[0];
    let failure = crate::protocol::Failure {
        message: "ValueError: no".into(),
        details: String::new(),
        ..Default::default()
    };
    e.failed(run, failure);
    jobs.advance(&mut e, true);
    let status = status(&jobs);
    assert_eq!((status.done, status.failed), (1, 1));
    assert_eq!(status.failures[0].values, "p=2");
    assert_eq!(status.failures[0].message, "fit: `load` failed");
}

#[test]
fn automatic_jobs_go_over_their_combinations_again_after_a_change() {
    let mut e = engine();
    let mut jobs = Jobs::default();
    settle(&mut e, &mut jobs);
    let mut automatic = job(
        &["fit"],
        &["load"],
        vec![axis("q", "float", list(&["2", "3"]))],
    );
    automatic.automatic = true;
    jobs.set_automatic(&mut e, vec![automatic.clone()]);
    assert_eq!(settle(&mut e, &mut jobs), 2);
    assert!(status(&jobs).finished());
    // The same again changes nothing.
    jobs.set_automatic(&mut e, vec![automatic.clone()]);
    assert_eq!(settle(&mut e, &mut jobs), 0);
    assert_eq!(status(&jobs).done, 2);
    // A Clear of a node it does not need changes nothing.
    e.clear_results(PICK);
    assert_eq!(settle(&mut e, &mut jobs), 0);
    assert_eq!(status(&jobs).done, 2);
    // A Clear drops what was stored: it is computed again.
    e.clear_results(FIT);
    assert_eq!(settle(&mut e, &mut jobs), 2);
    assert!(status(&jobs).finished());
    // As after a reload of the same graph, with nothing kept in the engine.
    e.set_graph(graph());
    jobs.set_graph(&e);
    assert_eq!(status(&jobs).done, 0);
    settle(&mut e, &mut jobs);
    assert!(status(&jobs).finished());
    assert_eq!(jobs.automatic(), [automatic]);
    // Paused, it starts nothing; dropped, it is gone.
    e.clear_results(FIT);
    jobs.pause(1, true);
    assert_eq!(settle(&mut e, &mut jobs), 0);
    assert!(status(&jobs).paused);
    jobs.set_automatic(&mut e, Vec::new());
    assert!(jobs.is_empty());
}

#[test]
fn runs_are_labelled_with_their_job_and_combination() {
    let mut e = engine();
    let mut jobs = Jobs::default();
    settle(&mut e, &mut jobs);
    let mut named = job(&["fit"], &["load"], vec![axis("p", "int", list(&["2"]))]);
    named.name = "grid".into();
    e.take_ended();
    jobs.start(&e, named).unwrap();
    settle(&mut e, &mut jobs);
    let ended = e.take_ended();
    let of_job: Vec<Option<&str>> = ended.iter().map(|r| jobs.label(r.context)).collect();
    assert_eq!(of_job, [Some("grid: p=2"), Some("grid: p=2")]);
}

// --- Scopes ---------------------------------------------------------------------

fn identity(label: &str, ty: &str) -> Identity {
    (label.into(), ty.into())
}

/// `Default` with `q` 1 and `Default/tuning` with `p` 4, in the engine of
/// [`graph`] (`p` and `q` as above, `mode` false in the main scope).
fn scoped() -> (Engine, ScopeTree, ScopeId, ScopeId) {
    let mut tree = ScopeTree::default();
    let default = tree.ensure_default();
    let tuning = tree.create(Some(default), "tuning").unwrap();
    for (id, label, ty, text) in [
        (default, "q", "float", "1"),
        (default, "mode", "bool", "false"),
        (default, "p", "int", "1"),
        (tuning, "p", "int", "4"),
    ] {
        tree.set_value(id, identity(label, ty), text.into())
            .unwrap();
    }
    let mut engine = Engine::default();
    engine.set_main(tree.main_context());
    engine.set_graph(graph());
    assert!(tree.apply(&mut engine).is_empty());
    (engine, tree, default, tuning)
}

#[test]
fn combinations_are_below_the_scope_of_the_job_and_take_its_values() {
    let (mut e, tree, default, tuning) = scoped();
    let mut jobs = Jobs::default();
    settle(&mut e, &mut jobs);
    // Without a scope: the main one.
    let mut main = job(&["fit"], &["load"], vec![axis("q", "float", list(&["2"]))]);
    main.scope = None;
    jobs.start(&e, main).unwrap();
    jobs.advance(&mut e, true);
    let context = FIRST_SESSION_CONTEXT;
    assert_eq!(e.context_parent(context), Some(ScopeTree::context(default)));
    jobs.cancel(&mut e, 1);
    // In `tuning`: `p` is 4 there, and `q` comes from the scope above.
    let mut scoped_job = job(&["fit"], &["load"], vec![axis("q", "float", list(&["2"]))]);
    scoped_job.scope = Some(tuning);
    jobs.start(&e, scoped_job).unwrap();
    jobs.advance(&mut e, true);
    let context = FIRST_SESSION_CONTEXT + 1;
    assert_eq!(e.context_parent(context), Some(ScopeTree::context(tuning)));
    let text = |key| {
        let params = e.params_in(context).unwrap();
        params.iter().find(|p| p.key == key).unwrap().state.text.clone()
    };
    assert_eq!((text(P).as_deref(), text(Q).as_deref()), (Some("4"), Some("2")));
    // Nothing was told of the tree: it names what jobs use.
    assert_eq!(jobs.using(tuning, tree.main_scope()), ["fit"]);
    assert_eq!(jobs.using(default, tree.main_scope()), Vec::<String>::new());
}

#[test]
fn a_job_without_a_scope_uses_the_main_scope() {
    let (mut e, tree, default, tuning) = scoped();
    let mut jobs = Jobs::default();
    jobs.start(&e, job(&["fit"], &["load"], vec![axis("q", "float", list(&["2"]))]))
        .unwrap();
    assert_eq!(jobs.using(default, tree.main_scope()), ["fit"]);
    assert!(jobs.using(tuning, tree.main_scope()).is_empty());
    jobs.cancel(&mut e, 1);
    assert!(jobs.using(default, tree.main_scope()).is_empty());
}

#[test]
fn an_automatic_job_starts_over_when_its_scope_or_one_above_changes() {
    let (mut e, mut tree, default, tuning) = scoped();
    let mut jobs = Jobs::default();
    settle(&mut e, &mut jobs);
    let mut automatic = job(&["fit"], &["load"], vec![axis("q", "float", list(&["2", "3"]))]);
    automatic.scope = Some(tuning);
    jobs.set_automatic(&mut e, vec![automatic]);
    jobs.scopes_changed(&tree);
    assert_eq!(settle(&mut e, &mut jobs), 3);
    assert!(status(&jobs).finished());
    // Nothing changed: nothing starts over.
    jobs.scopes_changed(&tree);
    assert_eq!(settle(&mut e, &mut jobs), 0);
    // What the axes set does not count.
    tree.set_value(tuning, identity("q", "float"), "9".into())
        .unwrap();
    jobs.scopes_changed(&tree);
    assert_eq!(status(&jobs).done, 2);
    // A value in the scope, or above it, does: `mode` is above.
    tree.set_value(default, identity("mode", "bool"), "true".into())
        .unwrap();
    assert!(tree.apply(&mut e).is_empty());
    jobs.scopes_changed(&tree);
    assert_eq!(status(&jobs).done, 0);
    settle(&mut e, &mut jobs);
    assert!(status(&jobs).finished());
    // Not what another scope has, below or beside.
    let other = tree.create(None, "other").unwrap();
    tree.set_value(other, identity("p", "int"), "7".into())
        .unwrap();
    jobs.scopes_changed(&tree);
    assert_eq!(status(&jobs).done, 2);
    // Moving it below `other` changes what it inherits.
    tree.move_to(tuning, Some(other)).unwrap();
    jobs.scopes_changed(&tree);
    assert_eq!(status(&jobs).done, 0);
}

#[test]
fn a_job_run_once_keeps_the_values_its_scope_had_when_it_started() {
    let (mut e, mut tree, _, tuning) = scoped();
    let mut jobs = Jobs::default();
    settle(&mut e, &mut jobs);
    let mut once = job(&["fit"], &["load"], vec![axis("q", "float", list(&["2", "3"]))]);
    once.scope = Some(tuning);
    let id = jobs.start(&e, once).unwrap();
    assert!(jobs.keep_values(id, tree.effective(tuning)));
    // The scope changes before the first combination starts.
    tree.set_value(tuning, identity("p", "int"), "6".into())
        .unwrap();
    assert!(tree.apply(&mut e).is_empty());
    jobs.advance(&mut e, true);
    let context = FIRST_SESSION_CONTEXT;
    let p = e.params_in(context).unwrap();
    let p = p.iter().find(|p| p.key == P).unwrap();
    assert_eq!(p.state.text.as_deref(), Some("4"));
    // An automatic job would follow it, which `scopes_changed` is for.
    assert!(!status(&jobs).job.automatic);
}

// --- Exports --------------------------------------------------------------------

/// `p: int`; `shot(p)` returns an image, `chart(p)` a plot, `frames(p)` a batch
/// of images, `plain(p)` an int, and `kept(p)` an image which keeps its results.
fn pictures() -> Graph {
    let mut g = GraphBuilder::new();
    let p = g.add_parameter("int", Some("p".into()));
    let param = |name: &str, ty: &str, parameter| input(name, ty, Binding::Parameter { parameter });
    let mut add = |name: &str, view: Option<ViewKind>| {
        let id = g
            .add_node(name, None, vec![param("p", "int", p)], "PIL.Image.Image")
            .unwrap();
        g.nodes[id.0].view = view;
        id
    };
    add("shot", Some(ViewKind::Image));
    add("chart", Some(ViewKind::Plot));
    let frames = add("frames", Some(ViewKind::Image));
    add("plain", None);
    add("grid", Some(ViewKind::Table));
    let kept = add("kept", Some(ViewKind::Image));
    g.nodes[frames.0].image = Some(crate::image::ImageSpec::new("BxHxW", None, None).unwrap());
    g.nodes[kept.0].storage.cache = true;
    g.build().unwrap()
}

fn export(node: &str, path: &str) -> Export {
    Export {
        node: node.into(),
        path: path.into(),
        plot: None,
    }
}

fn exporting(node: &str, path: &str) -> Job {
    Job {
        id: 1,
        targets: texts(&[node]),
        axes: vec![axis("p", "int", list(&["1", "2"]))],
        exports: vec![export(node, path)],
        ..Job::default()
    }
}

fn resolved(job: &Job) -> Result<ResolvedJob, Vec<String>> {
    job.resolve(&pictures(), &[])
}

fn refused(job: &Job) -> String {
    resolved(job).expect_err("it is refused").join("; ")
}

#[test]
fn exports_make_a_file_for_every_combination_by_the_template() {
    let job = exporting("shot", "exports/{node}_p{p}.png");
    let resolved = resolved(&job).unwrap();
    let graph = pictures();
    let paths: Vec<String> = (0..resolved.count())
        .map(|i| resolved.path(&graph, &resolved.exports[0], i).path(0))
        .collect();
    assert_eq!(paths, ["exports/shot_p1.png", "exports/shot_p2.png"]);
    // A plot may be an SVG; a result which keeps nothing may be a target.
    let mut chart = exporting("chart", "{node}.svg");
    chart.axes.clear();
    assert!(resolved_ok(&chart));
    assert!(resolved_ok(&exporting("shot", "{p}.TIFF")));
}

fn resolved_ok(job: &Job) -> bool {
    match resolved(job) {
        Ok(resolved) => resolved.warnings.is_empty(),
        Err(_) => false,
    }
}

#[test]
fn what_an_export_cannot_be_is_refused_with_the_reason() {
    assert!(refused(&exporting("shot", "{p}.svg")).contains("cannot be written as SVG"));
    assert!(refused(&exporting("shot", "{p}.jpg")).contains("has to end in"));
    assert!(refused(&exporting("shot", "{q}.png")).contains("`{q}`"));
    assert!(refused(&exporting("plain", "{p}.png")).contains("returns no image, plot or table"));
    assert!(refused(&exporting("grid", "{p}.png")).contains("returns a table"));
    assert!(refused(&exporting("shot", "{p}.csv")).contains("returns no table"));
    for extension in Format::TABLES {
        assert!(resolved_ok(&exporting("grid", &format!("{{p}}.{extension}"))));
    }
    assert!(refused(&exporting("frames", "{p}.png")).contains("`{index}`"));
    assert!(resolved_ok(&exporting("frames", "{p}_{index}.png")));
    // Two combinations would write the same file.
    assert!(refused(&exporting("shot", "all.png")).contains("the same file"));
    assert!(refused(&exporting("shot", "{p}.png").tap(|j| j.exports.push(export("shot", "{p}.png"))))
        .contains("write the same file"));
    // It is not computed.
    let mut other = exporting("shot", "{p}.png");
    other.targets = texts(&["kept"]);
    assert!(refused(&other).contains("one of the targets"));
    // A plot size is for plots.
    let mut sized = exporting("shot", "{p}.png");
    sized.exports[0].plot = Some(crate::image::PlotRender {
        backend: crate::image::PlotBackend::Agg,
        size: None,
    });
    assert!(refused(&sized).contains("no plot size"));
}

trait Tap: Sized {
    fn tap(mut self, f: impl FnOnce(&mut Self)) -> Self {
        f(&mut self);
        self
    }
}
impl Tap for Job {}

#[test]
fn targets_without_exports_still_have_to_keep_results() {
    let job = Job {
        targets: texts(&["shot"]),
        ..Job::default()
    };
    let why = refused(&job);
    assert!(why.contains("there is no node to compute"), "{why}");
    let kept = Job {
        targets: texts(&["kept"]),
        ..Job::default()
    };
    assert!(resolved(&kept).is_ok());
}

fn picture(figure: bool) -> Output {
    Output {
        ty: "PIL.Image.Image".into(),
        image: Some(Box::new(crate::image::ImageInfo {
            dims: None,
            batch: None,
            width: 2,
            height: 2,
            channels: 3,
            dtype: "uint8".into(),
            note: None,
            vmin: None,
            vmax: None,
            figure,
            source: None,
        })),
        ..Output::default()
    }
}

fn picture_engine() -> Engine {
    let mut engine = Engine::default();
    engine.set_graph(pictures());
    engine.set_parameter(P, Some("1".into()));
    engine
}

/// Finishes the runs of the engine with pictures; how many.
fn finish_pictures(e: &mut Engine) -> usize {
    let new = runs(e);
    for &(run, _) in &new {
        e.done(run, picture(false));
    }
    new.len()
}

#[test]
fn a_combination_waits_for_its_files_before_its_context_goes() {
    let mut e = picture_engine();
    let mut jobs = Jobs::default();
    finish_pictures(&mut e);
    // The root has `p` 1 already.
    let mut job = exporting("shot", "{node}_{p}.png");
    job.axes = vec![axis("p", "int", list(&["2", "3"]))];
    jobs.start(&e, job).unwrap();
    jobs.advance(&mut e, true);
    assert_eq!(finish_pictures(&mut e), 1);
    jobs.advance(&mut e, true);
    // The result is kept for the session to ask the worker for.
    let tasks = jobs.take_exports();
    assert_eq!(tasks.len(), 1);
    let task = &tasks[0];
    assert_eq!((task.node.as_str(), task.format), ("shot", Format::Png));
    assert_eq!(task.path.path(0), "shot_2.png");
    assert!(e.has_context(FIRST_SESSION_CONTEXT));
    let waiting = status(&jobs);
    assert_eq!(waiting.done, 0);
    jobs.advance(&mut e, true);
    assert!(e.has_context(FIRST_SESSION_CONTEXT), "it waits");
    // Written, the next combination starts.
    jobs.exported(
        task.id,
        Ok(Written {
            written: 1,
            ..Written::default()
        }),
        Vec::new(),
    );
    jobs.advance(&mut e, true);
    assert!(!e.has_context(FIRST_SESSION_CONTEXT));
    assert_eq!(status(&jobs).done, 1);
    finish_pictures(&mut e);
    jobs.advance(&mut e, true);
    let tasks = jobs.take_exports();
    assert_eq!(tasks[0].path.path(0), "shot_3.png");
    jobs.exported(tasks[0].id, Err("disk full".into()), Vec::new());
    jobs.advance(&mut e, true);
    let status = status(&jobs);
    assert!(status.finished(), "{status:?}");
    // A failed file fails that export of that combination, not the job.
    assert_eq!((status.total, status.done, status.failed), (2, 2, 0));
    assert_eq!(
        (status.exports[0].written, status.exports[0].failed),
        (1, 1)
    );
    assert_eq!(status.export_failures.len(), 1);
    assert!(status.export_failures[0].message.contains("disk full"));
    assert_eq!(status.export_failures[0].values, "p=3");
}

#[test]
fn a_table_is_asked_for_in_the_format_of_its_file() {
    let mut e = picture_engine();
    let mut jobs = Jobs::default();
    finish_pictures(&mut e);
    let mut job = exporting("grid", "");
    job.axes = vec![axis("p", "int", list(&["2"]))];
    jobs.start(&e, job).unwrap();
    jobs.advance(&mut e, true);
    for (run, _) in runs(&mut e) {
        e.done(
            run,
            Output {
                table: Some(crate::table::TableInfo {
                    rows: 3,
                    columns: Vec::new().into(),
                    array: false,
                }),
                ..Output::default()
            },
        );
    }
    jobs.advance(&mut e, true);
    let tasks = jobs.take_exports();
    assert_eq!(tasks.len(), 1);
    assert_eq!((tasks[0].format, &tasks[0].info), (Format::Csv, &None));
    // One combination: just the node.
    assert_eq!(tasks[0].path.path(0), "grid.csv");
}

#[test]
fn a_result_which_is_no_image_fails_its_export_at_once() {
    let mut e = picture_engine();
    let mut jobs = Jobs::default();
    finish_pictures(&mut e);
    let mut job = exporting("shot", "{p}.png");
    job.axes = vec![axis("p", "int", list(&["2"]))];
    jobs.start(&e, job).unwrap();
    jobs.advance(&mut e, true);
    for (run, _) in runs(&mut e) {
        e.done(
            run,
            Output {
                image_error: Some("not an image".into()),
                ..Output::default()
            },
        );
    }
    jobs.advance(&mut e, true);
    jobs.advance(&mut e, true);
    assert!(jobs.take_exports().is_empty());
    let status = status(&jobs);
    assert!(status.finished());
    assert_eq!(status.exports[0].failed, 1);
    assert!(status.export_failures[0].message.contains("not an image"));
}

#[test]
fn plots_are_asked_for_as_the_extension_says() {
    use crate::image::{PlotBackend, PlotRender, RenderSize};
    let size = RenderSize {
        width: 300,
        height: 200,
        dpi_percent: 100,
    };
    let wanted = Some(PlotRender {
        backend: PlotBackend::Agg,
        size: Some(size),
    });
    assert_eq!(Format::Png.plot_render(None), None);
    assert_eq!(
        Format::Tiff.plot_render(wanted),
        Some(PlotRender {
            backend: PlotBackend::Agg,
            size: Some(size)
        })
    );
    assert_eq!(
        Format::Svg.plot_render(wanted),
        Some(PlotRender {
            backend: PlotBackend::Svg,
            size: None
        })
    );
}

#[test]
fn an_empty_path_means_the_default_pattern_which_follows_the_axes() {
    let graph = pictures();
    let mut job = exporting("shot", "");
    // Two values of `p`.
    assert_eq!(job.default_pattern(&graph, &[], "shot"), "{node}_{p}.png");
    let resolved = resolved(&job).unwrap();
    assert_eq!(resolved.exports[0].pattern, "{node}_{p}.png");
    assert_eq!(
        resolved.path(&graph, &resolved.exports[0], 1).path(0),
        "shot_2.png"
    );
    // One value, or none: nothing to tell apart.
    job.axes = vec![axis("p", "int", list(&["7"]))];
    assert_eq!(job.default_pattern(&graph, &[], "shot"), "{node}.png");
    job.axes.clear();
    assert_eq!(job.default_pattern(&graph, &[], "shot"), "{node}.png");
    assert!(resolved_ok(&job));
    // A batch has its images told apart too.
    let mut batch = exporting("frames", "");
    batch.axes.clear();
    assert_eq!(batch.default_pattern(&graph, &[], "frames"), "{node}_{index}.png");
    assert!(resolved_ok(&batch));
    batch.axes = vec![axis("p", "int", list(&["1", "2"]))];
    assert_eq!(
        batch.default_pattern(&graph, &[], "frames"),
        "{node}_{p}_{index}.png"
    );
}

#[test]
fn a_path_has_to_have_every_parameter_which_varies() {
    let why = refused(&exporting("shot", "{node}.png"));
    assert!(why.contains("`{p}` is missing") && why.contains("2 values of p"), "{why}");
    // In a directory it does; directories are fine.
    assert!(resolved_ok(&exporting("shot", "p{p}/{node}.png")));
    // A parameter with one value needs none.
    let mut one = exporting("shot", "{node}.png");
    one.axes = vec![axis("p", "int", list(&["1"]))];
    assert!(resolved_ok(&one));
    for bad in ["../{p}.png", "/{p}.png", "a/../{p}.png"] {
        let why = refused(&exporting("shot", bad));
        assert!(why.contains("base directory"), "{bad}: {why}");
    }
}

fn held(path: &str, bytes: &[u8]) -> Held {
    Held {
        path: path.into(),
        target: std::path::PathBuf::from("/base").join(path),
        bytes: std::sync::Arc::new(bytes.to_vec()),
    }
}

/// A job writing `{node}_{p}.png` whose first file is reported as `held`.
fn job_with_pending(held_files: Vec<Held>) -> (Engine, Jobs) {
    let mut e = picture_engine();
    let mut jobs = Jobs::default();
    finish_pictures(&mut e);
    let mut job = exporting("shot", "{node}_{p}.png");
    job.axes = vec![axis("p", "int", list(&["2", "3"]))];
    jobs.start(&e, job).unwrap();
    jobs.advance(&mut e, true);
    finish_pictures(&mut e);
    jobs.advance(&mut e, true);
    let task = jobs.take_exports().remove(0);
    let result = Written {
        pending: held_files.len() as u64,
        ..Written::default()
    };
    jobs.exported(task.id, Ok(result), held_files);
    jobs.advance(&mut e, true);
    (e, jobs)
}

#[test]
fn files_which_would_change_wait_until_confirmed_or_discarded() {
    let (_, mut jobs) = job_with_pending(vec![held("shot_2.png", b"new")]);
    let now = status(&jobs);
    assert_eq!(now.exports[0].pending, 1);
    assert_eq!(
        now.pending,
        [PendingFile {
            node: "shot".into(),
            path: "shot_2.png".into(),
            combination: "p=2".into()
        }]
    );
    // One of them, by path: others stay.
    assert!(jobs.take_held(1, Some(&["other.png".into()])).is_empty());
    let taken = jobs.take_held(1, Some(&["shot_2.png".into()]));
    assert_eq!(taken.len(), 1);
    assert_eq!(taken[0].file.bytes.as_slice(), b"new");
    assert!(status_pending(&jobs).is_empty());
    jobs.confirmed(
        &taken[0],
        Ok(Written {
            written: 1,
            ..Written::default()
        }),
    );
    let now = status(&jobs);
    assert_eq!((now.exports[0].written, now.exports[0].pending), (1, 0));
    // A failure is told like any other of the export.
    jobs.confirmed(&taken[0], Err("read only".into()));
    let now = status(&jobs);
    assert_eq!(now.exports[0].failed, 1);
    assert!(now.export_failures[0].message.contains("read only"));
}

fn status_pending(jobs: &Jobs) -> Vec<PendingFile> {
    status(jobs).pending
}

#[test]
fn a_newer_file_for_the_same_path_replaces_the_waiting_one() {
    let (_, mut jobs) = job_with_pending(vec![held("shot_2.png", b"old")]);
    // The same combination again, as an automatic job going over them.
    let again = held("shot_2.png", b"newer");
    let running = &mut jobs.list[0];
    running.held.retain(|h| h.file.target != again.target);
    running.held.push(HeldFile {
        export: 0,
        combination: "p=2".into(),
        file: again,
    });
    assert_eq!(status_pending(&jobs).len(), 1);
    let taken = jobs.take_held(1, None);
    assert_eq!(taken.len(), 1);
    assert_eq!(taken[0].file.bytes.as_slice(), b"newer");
}

#[test]
fn waiting_files_can_be_discarded_and_go_with_the_pass() {
    let (mut e, mut jobs) = job_with_pending(vec![held("shot_2.png", b"x")]);
    assert_eq!(jobs.discard_held(1, Some(&["nope".into()])), 0);
    assert_eq!(jobs.discard_held(1, None), 1);
    assert!(status_pending(&jobs).is_empty());
    // A new pass.
    jobs.list[0].held.push(HeldFile {
        export: 0,
        combination: "p=2".into(),
        file: held("shot_2.png", b"x"),
    });
    jobs.list[0].restart();
    assert!(status_pending(&jobs).is_empty());
    // And when the job goes.
    jobs.list[0].held.push(HeldFile {
        export: 0,
        combination: "p=2".into(),
        file: held("shot_2.png", b"x"),
    });
    jobs.cancel(&mut e, 1);
    assert!(jobs.take_held(1, None).is_empty());
}

/// A job as the file declares it: by name, without an id.
fn declared(name: &str, targets: &[&str], axes: Vec<Axis>) -> CodeJob {
    CodeJob {
        job: Job {
            id: 0,
            name: name.into(),
            targets: texts(targets),
            confirmed: texts(&["load"]),
            axes,
            ..Job::default()
        },
        problems: Vec::new(),
    }
}

fn by_name<'a>(statuses: &'a [JobStatus], name: &str) -> &'a JobStatus {
    statuses.iter().find(|s| s.job.name == name).unwrap()
}

#[test]
fn a_job_of_the_code_waits_until_it_is_run() {
    let mut e = engine();
    let mut jobs = Jobs::default();
    settle(&mut e, &mut jobs);
    let sweep = declared("sweep", &["fit"], vec![axis("p", "int", list(&["2", "3"]))]);
    jobs.set_code(&mut e, vec![sweep]);
    let id = {
        let status = status(&jobs);
        assert!(status.job.from_code && status.idle && !status.finished());
        assert_eq!((status.total, status.done), (2, 0));
        status.job.id
    };
    // Nothing starts by itself, whatever is advanced.
    assert_eq!(settle(&mut e, &mut jobs), 0);
    assert_eq!(status(&jobs).done, 0);
    assert!(jobs.run(&mut e, id, false).is_ok());
    assert!(!status(&jobs).idle);
    settle(&mut e, &mut jobs);
    let done = status(&jobs);
    assert!(done.finished() && done.done == 2, "{done:?}");
    // It stays, and can be run again.
    assert!(jobs.run(&mut e, id, false).is_ok());
    assert_eq!(status(&jobs).done, 0);
    // Cancelling stops it but the file has it: it waits again.
    assert!(jobs.cancel(&mut e, id));
    let waiting = status(&jobs);
    assert!(waiting.idle && waiting.done == 0 && waiting.current.is_empty());
    assert!(!e.has_context(FIRST_SESSION_CONTEXT));
    assert!(jobs.is_code(id));
    assert!(jobs.run(&mut e, id + 1, false).is_err());
}

#[test]
fn automatic_jobs_of_the_code_start_like_saved_ones_and_are_not_saved() {
    let mut e = engine();
    let mut jobs = Jobs::default();
    settle(&mut e, &mut jobs);
    let mut sweep = declared("sweep", &["fit"], vec![axis("p", "int", list(&["2", "3"]))]);
    sweep.job.automatic = true;
    jobs.set_code(&mut e, vec![sweep]);
    assert!(!status(&jobs).idle);
    settle(&mut e, &mut jobs);
    assert!(status(&jobs).finished());
    // Those which are saved with the file are the user's only.
    assert!(jobs.automatic().is_empty());
    let saved = jobs.save(&mut e, job(&["fit"], &["load"], Vec::new()));
    assert_ne!(saved.id, status_of(&jobs, "sweep").job.id);
    assert_eq!(jobs.automatic().len(), 1);
    // Saving and resetting the saved ones leaves the code's alone.
    jobs.set_automatic(&mut e, Vec::new());
    assert_eq!(jobs.statuses().len(), 1);
}

fn status_of(jobs: &Jobs, name: &str) -> JobStatus {
    by_name(&jobs.statuses(), name).clone()
}

#[test]
fn a_reload_keeps_what_did_not_change_and_ends_what_is_gone() {
    let mut e = engine();
    let mut jobs = Jobs::default();
    settle(&mut e, &mut jobs);
    let one = declared("one", &["fit"], vec![axis("p", "int", list(&["2", "3"]))]);
    let two = declared("two", &["fit"], vec![axis("p", "int", list(&["4"]))]);
    jobs.set_code(&mut e, vec![one.clone(), two.clone()]);
    let (id_one, id_two) = (
        status_of(&jobs, "one").job.id,
        status_of(&jobs, "two").job.id,
    );
    assert_ne!(id_one, id_two);
    jobs.run(&mut e, id_one, false).unwrap();
    jobs.run(&mut e, id_two, false).unwrap();
    settle(&mut e, &mut jobs);
    assert!(status_of(&jobs, "one").finished());
    // Loaded again: `one` as it was goes on where it is, `two` changed and
    // starts over, keeping its id; `three` is new.
    let mut changed = two.clone();
    changed.job.axes = vec![axis("p", "int", list(&["4", "5"]))];
    let three = declared("three", &["fit"], Vec::new());
    jobs.set_code(&mut e, vec![one, changed, three]);
    let now = jobs.statuses();
    assert_eq!(by_name(&now, "one").job.id, id_one);
    assert!(by_name(&now, "one").finished());
    assert_eq!(by_name(&now, "two").job.id, id_two);
    assert!(by_name(&now, "two").idle);
    assert_eq!(by_name(&now, "two").total, 2);
    let id_three = by_name(&now, "three").job.id;
    assert!(![id_one, id_two].contains(&id_three));
    // `two` goes from the file, and its id is not given to the next one.
    jobs.set_code(&mut e, vec![declared("four", &["fit"], Vec::new())]);
    let now = jobs.statuses();
    assert_eq!(now.len(), 1);
    assert!(![id_one, id_two, id_three].contains(&now[0].job.id));
}

#[test]
fn a_job_with_problems_is_listed_and_cannot_run() {
    let mut e = engine();
    let mut jobs = Jobs::default();
    settle(&mut e, &mut jobs);
    let mut broken = declared("broken", &["fit"], Vec::new());
    broken.problems = vec!["targets: 5 is not a node".into()];
    jobs.set_code(&mut e, vec![broken.clone()]);
    let status = status(&jobs);
    assert!(status.broken && status.idle);
    assert_eq!(status.problems[0], "targets: 5 is not a node");
    let id = status.job.id;
    let refused = jobs.run(&mut e, id, false).unwrap_err();
    assert!(refused[0].contains("is not a node"), "{refused:?}");
    // What the graph says is added after what the file says.
    let mut gone = declared("gone", &["nowhere"], Vec::new());
    gone.problems = vec!["first".into()];
    jobs.set_code(&mut e, vec![gone]);
    let problems = &status_of(&jobs, "gone").problems;
    assert_eq!(problems[0], "first");
    assert!(problems.iter().any(|p| p.contains("`nowhere`")), "{problems:?}");
    // Reloaded with the problem gone, it can be run.
    jobs.set_code(&mut e, vec![declared("gone", &["fit"], Vec::new())]);
    let id = status_of(&jobs, "gone").job.id;
    assert!(jobs.run(&mut e, id, false).is_ok());
}

#[test]
fn jobs_of_the_code_do_not_hold_the_scope_they_run_in() {
    let mut e = engine();
    let mut jobs = Jobs::default();
    jobs.set_code(&mut e, vec![declared("sweep", &["fit"], Vec::new())]);
    assert!(jobs.using(0, Some(0)).is_empty());
    jobs.start(&e, job(&["fit"], &["load"], Vec::new())).unwrap();
    assert_eq!(jobs.using(0, Some(0)), ["fit"]);
}

#[test]
fn code_jobs_travel_in_the_protocol() {
    let sweep = declared("sweep", &["fit"], vec![axis("p", "int", list(&["2"]))]);
    let json = CodeJob::list_json(std::slice::from_ref(&sweep));
    // No id, no marks and no problems are written.
    assert!(!json.contains("from_code") && !json.contains("problems"), "{json}");
    let back: Vec<CodeJob> = serde_json::from_str(&json).unwrap();
    assert_eq!(back, [sweep]);
}

#[test]
fn a_job_which_needs_a_disabled_node_does_not_run_and_says_why() {
    let mut engine = engine();
    engine.set_disabled_nodes(["load".to_owned()].into());
    let mut jobs = Jobs::default();
    settle(&mut engine, &mut jobs);
    let id = jobs
        .start(&engine, job(&["fit"], &["load"], Vec::new()))
        .unwrap();
    jobs.advance(&mut engine, true);
    assert!(runs(&mut engine).is_empty());
    let status = jobs.statuses().into_iter().find(|s| s.job.id == id).unwrap();
    let why = format!("{:?}", status);
    assert!(why.contains("`load` is disabled"), "{why}");
}

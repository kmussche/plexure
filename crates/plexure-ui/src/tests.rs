use super::*;
use crate::icons;
use crate::testing::*;
use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use plexure_core::Entry;
use plexure_core::ItemState;
use plexure_core::Sort;
use plexure_core::protocol::{Failure, Output, Request};
use plexure_core::{Binding, Column, Input, NodeId, ParamId, TableInfo};
use plexure_core::{EdgeGroup, GraphBuilder};
use plexure_core::{ImageInfo, ImageSpec, Shape};
use plexure_core::{Limits, ValueChoice};
use plexure_core::{Outcome, RunRecord};
use plexure_core::{
    PlotAspect, PlotBackend, PlotLayout, PlotRender, PlotSettings, PyodideMode, RenderSize,
};
use plexure_core::{PlotEvent, ToolMode};
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;

#[test]
fn hovering_the_version_shows_the_commit() {
    let mut harness = harness(PlexureApp::default());
    let commit = format!("commit {}", plexure_core::COMMIT);
    assert!(!has(&harness, &commit));
    harness
        .get_by_label(&format!("v{}", plexure_core::version()))
        .hover();
    steps(&mut harness);
    assert!(has(&harness, &commit));
}

#[test]
fn hovering_the_name_shows_what_the_word_means() {
    let mut harness = harness(PlexureApp::default());
    assert!(!has(&harness, "weaving together"));
    harness.get_by_label("Plexure").hover();
    steps(&mut harness);
    assert!(has(&harness, "weaving together"));
}

#[test]
fn the_title_names_the_file() {
    let mut snapshot = Snapshot::default();
    assert_eq!(window_title(&snapshot), "Plexure");
    for file in ["model.py", "examples/model.py", "/elsewhere/model.py"] {
        snapshot.file = Some(file.into());
        assert_eq!(window_title(&snapshot), "Plexure - model.py");
    }
}

#[test]
fn the_window_is_given_the_title() {
    let mut harness = harness(PlexureApp::default());
    let commands = |harness: &Harness<'_, PlexureApp>| {
        harness.output().viewport_output[&egui::ViewportId::ROOT]
            .commands
            .clone()
    };
    let title = egui::ViewportCommand::Title("Plexure - model.py".into());
    harness.state_mut().snapshot.file = Some("examples/model.py".into());
    harness.step();
    assert!(commands(&harness).contains(&title));
    // Only when it changes.
    harness.step();
    assert!(!commands(&harness).contains(&title));
}

#[test]
fn the_help_menu_shows_the_licenses() {
    let mut harness = harness(PlexureApp::default());
    harness.get_by_label("Help").click();
    steps(&mut harness);
    harness.get_by_label("About Plexure").click();
    steps(&mut harness);
    harness.get_by_label(&format!("Plexure {}", plexure_core::version()));
    harness.get_by_label("MIT License");
    harness.get_by_label("Third-party licenses").click();
    steps(&mut harness);
    harness.get_by_label("Third-party software in Plexure");
    harness.get_by_label("Close").click();
    steps(&mut harness);
    assert!(harness.query_by_label("Third-party licenses").is_none());
}

#[test]
fn the_help_menu_opens_the_documentation_as_a_tab() {
    let (_, mut harness) = connected(sample());
    for _ in 0..2 {
        harness.get_by_label("Help").click();
        steps(&mut harness);
        // The menu entry: the tab has the same name.
        harness
            .get_by_role_and_label(Role::Button, "Documentation")
            .click();
        steps(&mut harness);
    }
    // Once, in front of the graph.
    assert_eq!(
        harness
            .query_all_by_role_and_label(Role::Tab, "Documentation")
            .count(),
        1
    );
    harness.get_by_label("Plexure reference");
    // A heading, and mentioned in the text.
    assert!(harness.query_all_by_label("@node()").next().is_some());
    click_tab(&mut harness, "Graph");
    assert!(harness.query_by_label("Plexure reference").is_none());
}

fn open_documentation() -> Harness<'static, PlexureApp> {
    let (_, mut harness) = connected(sample());
    harness.get_by_label("Help").click();
    steps(&mut harness);
    harness
        .get_by_role_and_label(Role::Button, "Documentation")
        .click();
    steps(&mut harness);
    harness
}

/// How far down the heading of the text is; its entry in the contents is a
/// button.
fn heading_y(harness: &Harness<'static, PlexureApp>, title: &str) -> f32 {
    harness
        .get_all_by_role_and_label(Role::Label, title)
        .next()
        .unwrap()
        .rect()
        .top()
}

#[test]
fn the_contents_scroll_the_documentation_to_a_section_and_stay() {
    let mut harness = open_documentation();
    let below = heading_y(&harness, "Command line");
    let entry = harness.get_by_role_and_label(Role::Button, "Idea").rect();
    harness
        .get_by_role_and_label(Role::Button, "Data types and views")
        .click();
    harness.run_steps(30);
    assert!(heading_y(&harness, "Command line") < below);
    let top = harness
        .get_by_role_and_label(Role::TextInput, "Search the documentation")
        .rect()
        .top();
    let at = heading_y(&harness, "Data types and views");
    assert!((top..top + 100.0).contains(&at), "{at} {top}");
    assert_eq!(
        harness.get_by_role_and_label(Role::Button, "Idea").rect(),
        entry
    );
}

#[test]
fn ctrl_f_searches_the_documentation() {
    let mut harness = open_documentation();
    let field = |harness: &Harness<'static, PlexureApp>| {
        let field = harness.get_by_role_and_label(Role::TextInput, "Search the documentation");
        (field.is_focused(), field.value().unwrap_or_default())
    };
    assert!(!field(&harness).0);
    harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::F);
    steps(&mut harness);
    assert!(field(&harness).0);
    harness
        .get_by_role_and_label(Role::TextInput, "Search the documentation")
        .type_text("lazy node");
    harness.run_steps(30);
    let count = |harness: &Harness<'static, PlexureApp>| {
        let label = harness.get_by_label_contains(" matches");
        label.value().unwrap()
    };
    let first = count(&harness);
    assert!(first.starts_with("1 of "), "{first}");
    // The sections with it are listed instead of the contents.
    assert!(
        harness
            .query_by_role_and_label(Role::Button, "Idea")
            .is_none()
    );
    harness.get_by_role_and_label(Role::Button, "Lazy nodes: @node(lazy=True)");
    harness.key_press(egui::Key::Enter);
    harness.run_steps(30);
    assert!(count(&harness).starts_with("2 of "));
    assert!(field(&harness).0);
    harness.key_press_modifiers(egui::Modifiers::SHIFT, egui::Key::Enter);
    harness.run_steps(30);
    assert_eq!(count(&harness), first);
    harness.key_press(egui::Key::Escape);
    steps(&mut harness);
    assert_eq!(field(&harness), (true, String::new()));
    harness.get_by_role_and_label(Role::Button, "Idea");
}

#[test]
fn the_toolbar_shows_frame_rate_and_memory() {
    let mock = Mock::new(sample());
    mock.0.borrow_mut().stats = plexure_core::Stats {
        app: Some(100 << 20),
        python: Some(2 << 30),
        vram: Some(512 << 20),
        browser: None,
        pyodide: None,
        pyodide_spare: None,
        sessions: Vec::new(),
    };
    let app = PlexureApp::from_snapshot(mock.snapshot()).with_backend(mock.clone());
    let mut harness = harness(app);
    steps(&mut harness);
    assert!(has(&harness, " fps"));
    // Right of everything else.
    let fps = harness.get_by_label_contains(" fps").rect();
    let total = harness.get_by_label("2.1 GB");
    assert!(total.rect().right() <= fps.left());
    assert!(fps.right() > 1180.0, "{fps:?}");

    total.hover();
    harness.run_steps(40);
    for line in [
        "Plexure (Rust): 100 MB",
        "Python session: 2.0 GB",
        "Python VRAM: 512 MB",
    ] {
        harness.get_by_label(line);
    }
    // Asked about once a second, not every frame.
    let before = mock.0.borrow().stats_asked;
    harness.run_steps(120);
    let asked = mock.0.borrow().stats_asked - before;
    assert!((1..=40).contains(&asked), "{asked}");
}

#[test]
fn spinners_do_not_ask_for_every_frame() {
    let (_, mut harness) = connected(sample());
    harness.run_steps(20);
    // `compute` is running.
    assert!(has(&harness, "computing…"));
    let delay = harness.output().viewport_output[&egui::ViewportId::ROOT].repaint_delay;
    let wanted = std::time::Duration::from_millis(1)..=std::time::Duration::from_millis(50);
    assert!(wanted.contains(&delay), "{delay:?}");
}

#[test]
fn empty_graph_shows_hint() {
    let harness = harness(PlexureApp::default());
    harness.get_by_label_contains("No compute graph");
    harness.get_by_label("0 nodes · 0 edges · 0 explicit and 0 implicit parameters");
}

#[test]
fn shows_graph_structure_and_tables() {
    let (_, harness) = connected(sample());
    harness.get_by_label("4 nodes · 1 edges · 1 explicit and 2 implicit parameters");
    harness.get_by_label("Some very complex computation");
    harness.get_by_label("value: int");
    harness.get_by_label("y: str  · parameter");
    for name in ["compute", "answer", "bar", "odd", "scale", "bar.y"] {
        harness.get_by_role_and_label(Role::Button, name);
    }
    harness.get_by_label("value of scale");
    harness.get_by_label("value of bar.y");
    harness.get_by_label("unsupported data type: list");
    harness.get_by_label("unsupported data type: dict");
}

#[test]
fn the_graph_view_says_what_transforms_an_input() {
    let mut g = GraphBuilder::new();
    let rows = g.add_node("rows", None, vec![], "list").unwrap();
    let mut count = input("count", "int", Binding::Node { node: rows });
    count.transform = Some(plexure_core::graph::Transform { text: "len".into() });
    g.add_node("summary", None, vec![count], "str").unwrap();
    let (_, harness) = connected(g.build().unwrap());
    harness.get_by_label("count: int  · via len");
}

#[test]
fn the_graph_view_says_what_an_input_overrides() {
    let mut g = GraphBuilder::new();
    let method = g.add_parameter("str", Some("method".into()));
    let by = input("method", "str", Binding::Parameter { parameter: method });
    let solve = g.add_node("solve", None, vec![by], "float").unwrap();
    let mut exact = input("exact", "float", Binding::Node { node: solve });
    exact.overrides = vec![plexure_core::graph::Override {
        key: ParamKey::Explicit { parameter: method },
        value: "exact".into(),
    }];
    let fast = input("fast", "float", Binding::Node { node: solve });
    g.add_node("compare", None, vec![exact, fast], "float")
        .unwrap();
    let (_, harness) = connected(g.build().unwrap());
    harness.get_by_label("exact: float  · method=exact");
    harness.get_by_label("fast: float");
}

#[test]
fn values_are_committed_on_enter_and_computations_are_shown() {
    let (mock, mut harness) = connected(sample());
    let compute = mock.run_of(0);
    assert!(has(&harness, "computing…"));
    harness.get_by_label("compute: running");

    type_into(&mut harness, "scale", "2.5");
    assert_eq!(mock.calls(), ["set scale Some(\"2.5\")"]);

    mock.update(|s| {
        s.engine.done(
            compute,
            Output {
                text: "42".into(),
                ty: "int".into(),
                mismatch: false,
                ..Output::default()
            },
        )
    });
    steps(&mut harness);
    assert!(
        harness
            .state()
            .output_texts()
            .contains(&("compute".into(), "42".into()))
    );
    harness.get_by_label("42");
}

#[test]
fn leaving_a_field_untouched_sets_nothing_but_enter_gives_the_empty_string() {
    let (mock, mut harness) = connected(sample());
    harness.get_by_label("value of bar.y").focus();
    steps(&mut harness);
    harness.get_by_label("value of scale").focus();
    steps(&mut harness);
    assert!(mock.calls().is_empty());

    harness.get_by_label("value of bar.y").focus();
    steps(&mut harness);
    harness.key_press(egui::Key::Enter);
    steps(&mut harness);
    assert_eq!(mock.calls(), ["set bar.y Some(\"\")"]);
    // A top-level scope has no parent: nothing to choose but the value.
    assert!(harness.query_by_label("state of bar.y").is_none());
}

#[test]
fn invalid_input_is_marked() {
    let (_, mut harness) = connected(sample());
    type_into(&mut harness, "scale", "abc");
    harness.get_by_label("invalid");
    assert!(harness.state().snapshot().params[0].state.error.is_some());
}

#[test]
fn reset_gives_all_parameters_their_defaults_again() {
    let (mock, mut harness) = connected(limited());
    let disabled = |harness: &Harness<'static, PlexureApp>| {
        let button = harness.get_by_label("Reset parameters");
        button.accesskit_node().is_disabled()
    };
    assert!(disabled(&harness));
    tick(&mut harness, "k");
    harness.get_by_label("increase k").click();
    steps(&mut harness);
    assert!(!disabled(&harness));
    harness.get_by_label("Reset parameters").click();
    steps(&mut harness);
    assert_eq!(value_of(&mock, "k").as_deref(), Some("3"));
    assert_eq!(mock.calls().last().map(String::as_str), Some("reset"));
    assert!(disabled(&harness));
}

#[test]
fn nodes_defining_parameters_can_be_left_out_of_the_outputs() {
    let (mock, mut harness) = connected(limited());
    // The row of a node has the button of its menu.
    let rows = |harness: &Harness<'static, PlexureApp>| {
        ["n", "bounds", "select"].map(|n| has(harness, &format!("details of {n}")))
    };
    assert_eq!(rows(&harness), [true, true, true]);
    harness.get_by_label("Show parameter nodes").click();
    steps(&mut harness);
    assert_eq!(rows(&harness), [true, false, true]);

    // But not what there is to see to.
    mock.update(|s| {
        s.engine
            .set_parameter(s.engine.graph().parameter_keys()[1], Some("Fast".into()))
    });
    steps(&mut harness);
    let n = mock.run_of(0);
    mock.update(|s| s.engine.done(n, Output::default()));
    let bounds = mock.run_of(1);
    mock.update(|s| {
        let failure = Failure {
            message: "no bounds".into(),
            details: String::new(),
            ..Default::default()
        };
        s.engine.failed(bounds, failure);
    });
    steps(&mut harness);
    assert_eq!(rows(&harness), [true, true, true]);

    harness.get_by_label("Show parameter nodes").click();
    steps(&mut harness);
    assert!(!harness.state().hide_parameter_nodes);
}

/// `a(p)` and `b(q)`, and `pick(c)`, which chooses between them itself.
fn choosing_between() -> Graph {
    use plexure_core::graph::{Branch, BranchSource, Conditional};
    let mut g = GraphBuilder::new();
    let p = g.add_parameter("int", Some("p".into()));
    let q = g.add_parameter("int", Some("q".into()));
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
    let by = Binding::Conditional(Conditional {
        condition: None,
        by_node: None,
        branches: vec![branch("a", a), branch("b", b)],
        optional: false,
        chosen: None,
    });
    let mut c = input("c", "int", by);
    c.choices = Some(plexure_core::Choices {
        options: vec!["a".into(), "b".into()],
        multiple: false,
    });
    g.add_node("pick", None, vec![c], "int").unwrap();
    g.build().unwrap()
}

#[test]
fn an_input_choosing_its_branch_is_a_parameter_and_what_is_not_in_use_is_known() {
    let (mock, mut harness) = connected(choosing_between());
    // The choice is offered, and the first option is the one in use.
    harness.get_by_label("pick.c");
    let in_use = |mock: &Mock, label: &str| {
        let state = mock.0.borrow();
        let graph = state.engine.graph();
        let key = graph
            .parameter_keys()
            .into_iter()
            .find(|&k| graph.parameter_label(k) == label);
        graph.parameter_in_use(key.expect("there is such a parameter"))
    };
    assert!(in_use(&mock, "p") && !in_use(&mock, "q"));
    mock.update(|s| {
        let key = s
            .engine
            .graph()
            .parameter_keys()
            .into_iter()
            .last()
            .unwrap();
        s.engine.set_parameter(key, Some("b".into()));
    });
    steps(&mut harness);
    assert!(!in_use(&mock, "p") && in_use(&mock, "q"));
    // Both are still there to be given values.
    assert!(harness.query_all_by_label("p").count() > 0);
    assert!(harness.query_all_by_label("q").count() > 0);
}

/// What the control of a parameter says it is: "a value" or "use parent".
fn state_of(harness: &Harness<'static, PlexureApp>, label: &str) -> String {
    let name = format!("state of {label}");
    let button = harness.get_by_label(&name);
    button.accesskit_node().value().unwrap_or_default()
}

fn field(harness: &Harness<'static, PlexureApp>, label: &str) -> (bool, String) {
    let name = format!("value of {label}");
    let node = harness.get_by_label(&name);
    let node = node.accesskit_node();
    (!node.is_disabled(), node.value().unwrap_or_default())
}

#[test]
fn a_top_level_scope_has_the_default_as_a_value_it_can_be_reset_to() {
    let (mock, mut harness) = connected(limited());
    assert!(harness.query_by_label("state of k").is_none());
    assert_eq!(field(&harness, "k"), (true, "3".into()));
    assert!(harness.query_by_label("reset k to default").is_none());

    // Typed after what is there.
    type_into(&mut harness, "k", "5");
    assert_eq!(field(&harness, "k"), (true, "35".into()));
    harness.get_by_label("reset k to default").click();
    steps(&mut harness);
    assert_eq!(field(&harness, "k"), (true, "3".into()));
    assert_eq!(mock.calls(), ["set k Some(\"35\")", "set k Some(\"3\")"]);
    assert!(harness.query_by_label("reset k to default").is_none());
}

#[test]
fn a_scope_below_takes_the_parents_value_or_has_one_of_its_own() {
    let (mock, mut harness) = connected(limited());
    new_scope(&mut harness);
    // The parent's value is shown, and cannot be changed.
    assert_eq!(state_of(&harness, "k"), "use parent");
    assert_eq!(field(&harness, "k"), (false, "3".into()));

    choose_state(&mut harness, "k", "set a value");
    assert_eq!(state_of(&harness, "k"), "a value");
    assert_eq!(field(&harness, "k"), (true, "3".into()));
    type_into(&mut harness, "k", "5");

    choose_state(&mut harness, "k", "use parent");
    assert_eq!(field(&harness, "k"), (false, "3".into()));
    assert!(mock.calls().last().unwrap().starts_with("unset k in "));
    // What was entered is there again.
    choose_state(&mut harness, "k", "set a value");
    assert_eq!(field(&harness, "k"), (true, "35".into()));
}

#[test]
fn bool_parameters_are_a_dropdown_with_the_parent_below_the_top() {
    let mut g = GraphBuilder::new();
    g.add_node(
        "n",
        None,
        vec![input("flag", "bool", Binding::Implicit)],
        "bool",
    )
    .unwrap();
    let (mock, mut harness) = connected(g.build().unwrap());
    harness.get_by_label("value of n.flag").click();
    steps(&mut harness);
    assert!(harness.query_by_label("n.flag: use parent").is_none());
    harness.get_by_label("n.flag: true").click();
    steps(&mut harness);
    new_scope(&mut harness);
    for entry in ["false", "use parent"] {
        harness.get_by_label("value of n.flag").click();
        steps(&mut harness);
        harness.get_by_label(&format!("n.flag: {entry}")).click();
        steps(&mut harness);
    }
    let calls = mock.calls();
    let calls: Vec<&str> = (calls.iter())
        .filter(|c| c.starts_with("set n") || c.starts_with("unset n"))
        .map(|c| c.split(" in ").next().unwrap())
        .collect();
    assert_eq!(
        calls,
        [
            "set n.flag Some(\"true\")",
            "set n.flag Some(\"false\")",
            "unset n.flag"
        ]
    );
}

#[test]
fn failures_and_unexpected_types_are_shown() {
    let (mock, mut harness) = connected(sample());
    let compute = mock.run_of(0);
    mock.update(|s| {
        s.engine.failed(
            compute,
            Failure {
                message: "ValueError: boom".into(),
                details: "Traceback ...".into(),
                ..Default::default()
            },
        )
    });
    steps(&mut harness);
    harness.get_by_label("ValueError: boom");
    harness.get_by_label("upstream failed: compute");

    let (mock, mut harness) = connected(sample());
    let compute = mock.run_of(0);
    mock.update(|s| {
        s.engine.done(
            compute,
            Output {
                text: "four".into(),
                ty: "str".into(),
                mismatch: true,
                ..Output::default()
            },
        )
    });
    steps(&mut harness);
    harness.get_by_label("four");
    assert!(harness.query_by_label("warning").is_none());
    open_details(&mut harness, "compute, with warnings");
    harness.get_by_label("warning");
    harness.get_by_label_contains("The type is not as expected");
}

#[test]
fn runs_which_ended_stay_listed_until_cleared() {
    let (mock, mut harness) = connected(sample());
    let compute = mock.run_of(0);
    assert!(!has(&harness, "Clear the runs"));
    mock.update(|s| s.engine.done(compute, Output::default()));
    steps(&mut harness);
    harness.get_by_label("compute: done");
    assert!(!has(&harness, "compute: running"));
    harness.get_by_label("14:00:00");
    harness.get_by_label("1.5 s");

    harness.get_by_label("Clear the runs").click();
    steps(&mut harness);
    assert!(!has(&harness, "compute: done"));
    assert_eq!(mock.calls(), ["clear runs"]);
}

#[test]
fn a_report_of_diagnostics_is_asked_for_and_shown() {
    let (mock, mut harness) = connected(sample());
    harness.get_by_label("Diagnose").click();
    steps(&mut harness);
    assert_eq!(mock.0.borrow().diagnoses_asked, 1);
    harness.get_by_label("asking…");

    mock.0.borrow_mut().diagnoses.push("run 1: `compute`".into());
    steps(&mut harness);
    harness.get_by_label("run 1: `compute`");
    harness.get_by_label("Copy report");
    harness.get_by_label("Ask again").click();
    steps(&mut harness);
    assert_eq!(mock.0.borrow().diagnoses_asked, 2);
}

#[test]
fn a_lost_run_is_listed_as_lost() {
    let (mock, mut harness) = connected(sample());
    mock.update(|s| {
        s.runs.push(RunRecord {
            node: "compute".into(),
            outcome: Outcome::Lost,
            worker: 2,
            ..RunRecord::default()
        })
    });
    steps(&mut harness);
    harness.get_by_label("compute: lost");
    // Where it was, for whoever looks into why it never ended.
    assert!(has(&harness, "lost"));
}

/// The height of the row of a node in the Statistics tab.
fn statistics_row(harness: &Harness<'static, PlexureApp>, node: &str) -> f32 {
    harness.get_by_label(&format!("select {node}")).rect().top()
}

#[test]
fn statistics_list_what_runs_took_per_node() {
    let (mock, mut harness) = connected(sample());
    toggle_view(&mut harness, "Statistics");
    harness.state_mut().docking.fullscreen = Some(crate::dock::Tab::Statistics);
    steps(&mut harness);
    harness.get_by_label("no runs yet");
    let run = |node: &str, secs: f64| RunRecord {
        node: node.into(),
        duration_secs: secs,
        outcome: Outcome::Done,
        ..RunRecord::default()
    };
    mock.update(|s| {
        s.runs.extend([
            run("compute", 1.0),
            run("compute", 3.0),
            run("answer", 1.0),
            run("gone", 5.0),
            RunRecord {
                node: "answer".into(),
                outcome: Outcome::Cancelled,
                ..RunRecord::default()
            },
        ])
    });
    steps(&mut harness);
    // Compute: two runs, 1 and 3 s, in the table's duration format.
    let formats = plexure_core::table::TimeFormats::default();
    let duration = plexure_core::table::Temporal::Duration {
        unit: plexure_core::table::TimeUnit::Micro,
    };
    for micros in ["2000000", "4000000", "5000000"] {
        assert!(has(&harness, &formats.apply(&duration, micros, &plexure_core::TimeZone::UTC)));
    }
    assert!(!has(&harness, "Discarded"));
    // By name, then by the mean, the least first, then the largest.
    assert!(statistics_row(&harness, "answer") < statistics_row(&harness, "compute"));
    harness.get_by_label("sort by Mean").click();
    steps(&mut harness);
    assert!(statistics_row(&harness, "answer") < statistics_row(&harness, "compute"));
    assert!(statistics_row(&harness, "compute") < statistics_row(&harness, "gone"));
    harness.get_by_label("sort by Mean (ascending)").click();
    steps(&mut harness);
    assert!(statistics_row(&harness, "gone") < statistics_row(&harness, "compute"));
    assert!(statistics_row(&harness, "compute") < statistics_row(&harness, "answer"));
    harness.get_by_label("sort by Mean (descending)").click();
    steps(&mut harness);
    assert!(statistics_row(&harness, "answer") < statistics_row(&harness, "gone"));

    // A row selects the node, and a node in the outputs its row.
    harness.get_by_label("select compute").click();
    steps(&mut harness);
    assert_eq!(harness.state().selection.primary(), Some(Selection::Node(NodeId(0))));
    harness.state_mut().docking.fullscreen = None;
    steps(&mut harness);
    harness
        .get_by_role_and_label(Role::Button, "answer")
        .click();
    steps(&mut harness);
    assert_eq!(harness.state().selection.primary(), Some(Selection::Node(NodeId(1))));
    harness.state_mut().docking.fullscreen = Some(crate::dock::Tab::Statistics);
    steps(&mut harness);
    // Not one which is no longer in the graph.
    harness.get_by_label("select gone").click();
    steps(&mut harness);
    assert_eq!(harness.state().selection.primary(), Some(Selection::Node(NodeId(1))));

    // Forgetting the runs listed does not change them.
    harness.state_mut().docking.fullscreen = None;
    steps(&mut harness);
    let tab = |harness: &mut Harness<'static, PlexureApp>, title: &str| {
        let title = titled(title);
        harness.get_by_role_and_label(Role::Tab, &title).click();
        steps(harness);
    };
    tab(&mut harness, "Runs");
    harness.get_by_label("Clear the runs").click();
    steps(&mut harness);
    tab(&mut harness, "Statistics");
    harness.state_mut().docking.fullscreen = Some(crate::dock::Tab::Statistics);
    steps(&mut harness);
    assert!(has(&harness, "select compute"));
    harness.get_by_label("Reset statistics").click();
    steps(&mut harness);
    harness.get_by_label("no runs yet");
}

/// Statistics with runs of two nodes, shown.
fn with_statistics() -> (Mock, Harness<'static, PlexureApp>) {
    let (mock, mut harness) = connected(sample());
    toggle_view(&mut harness, "Statistics");
    // The panel is small; the table is scrolled by row.
    harness.state_mut().docking.fullscreen = Some(crate::dock::Tab::Statistics);
    let run = |node: &str, secs: f64| RunRecord {
        node: node.into(),
        duration_secs: secs,
        outcome: Outcome::Done,
        ..RunRecord::default()
    };
    mock.update(|s| {
        s.runs
            .extend([run("compute", 1.0), run("compute", 3.0), run("answer", 1.0)])
    });
    steps(&mut harness);
    (mock, harness)
}

fn statistics_widths(harness: &Harness<'static, PlexureApp>) -> Vec<(String, f32)> {
    harness.state().statistics.shown().unwrap().widths.clone()
}

#[test]
fn statistics_columns_can_be_hidden_and_the_last_is_no_wider_than_its_contents() {
    let (_, mut harness) = with_statistics();
    let widths = statistics_widths(&harness);
    let names: Vec<&str> = widths.iter().map(|(n, _)| n.as_str()).collect();
    assert_eq!(
        names,
        [
            "Node",
            "Done",
            "Failed",
            "Cancelled",
            "Last",
            "Mean",
            "Median",
            "Min",
            "Max",
            "Total"
        ]
    );
    // Where the old table gave the last column all the space left.
    assert!(widths.last().unwrap().1 < 130.0, "{widths:?}");
    // The widths are those of the contents, not of one default.
    assert!(widths.iter().any(|w| w.1 != widths[0].1), "{widths:?}");

    harness.get_by_label("Columns").click();
    steps(&mut harness);
    harness.get_by_label("column Failed").click();
    steps(&mut harness);
    assert!(harness.query_by_label("sort by Failed").is_none());
    harness.get_by_label("sort by Done");
    harness.get_by_label_contains("Columns (1 hidden)");
    assert_eq!(statistics_widths(&harness).len(), 9);
    // The row numbers are not asked for.
    assert!(!harness.state().statistics.shown().unwrap().row_numbers);
}

#[test]
fn statistics_are_sorted_by_a_header_both_ways() {
    let (_, mut harness) = with_statistics();
    harness.get_by_label("sort by Done").click();
    steps(&mut harness);
    // One run against two.
    assert!(statistics_row(&harness, "answer") < statistics_row(&harness, "compute"));
    harness.get_by_label("sort by Done (ascending)").click();
    steps(&mut harness);
    assert!(statistics_row(&harness, "compute") < statistics_row(&harness, "answer"));
    // A third click is the order of the names again.
    harness.get_by_label("sort by Done (descending)").click();
    steps(&mut harness);
    assert!(statistics_row(&harness, "answer") < statistics_row(&harness, "compute"));
    assert_eq!(harness.state().statistics.settings.sort, None);
}

#[test]
fn a_selected_node_is_a_selected_row_of_the_statistics() {
    let (_, mut harness) = with_statistics();
    let selected = |harness: &Harness<'static, PlexureApp>| {
        harness.state().statistics.shown().unwrap().selected
    };
    assert_eq!(selected(&harness), None);
    harness.get_by_label("select compute").click();
    steps(&mut harness);
    assert_eq!(harness.state().selection.primary(), Some(Selection::Node(NodeId(0))));
    // Rows are in the order of the names: answer, compute.
    assert_eq!(selected(&harness), Some(1));
    harness.get_by_label("select compute").click();
    steps(&mut harness);
    assert_eq!(harness.state().selection.primary(), None);
    assert_eq!(selected(&harness), None);
}

#[test]
fn the_statistics_settings_survive_a_restart() {
    let memory = Memory::default();
    let mock = of_file(sample());
    let mut harness = started(&mock, &memory);
    toggle_view(&mut harness, "Statistics");
    mock.update(|s| {
        s.runs.push(RunRecord {
            node: "compute".into(),
            duration_secs: 2.0,
            outcome: Outcome::Done,
            ..RunRecord::default()
        })
    });
    steps(&mut harness);
    harness.get_by_label("sort by Mean").click();
    harness.get_by_label("Columns").click();
    steps(&mut harness);
    harness.get_by_label("column Failed").click();
    steps(&mut harness);
    let settings = harness.state().statistics.settings.clone();
    assert_eq!(settings.sort, Some(("Mean".into(), false)));
    assert!(settings.hidden.contains("Failed"));
    harness.state_mut().save();
    drop(harness);

    let harness = started(&mock, &memory);
    assert_eq!(harness.state().statistics.settings, settings);
}

#[test]
fn replaced_runs_are_listed_as_stale() {
    let mut g = GraphBuilder::new();
    g.add_node(
        "slow",
        None,
        vec![input("x", "int", Binding::Implicit)],
        "int",
    )
    .unwrap();
    let (_, mut harness) = connected(g.build().unwrap());
    type_into(&mut harness, "slow.x", "1");
    type_into(&mut harness, "slow.x", "2");
    harness.get_by_label("slow: stale");
}

fn toggle(harness: &mut Harness<'static, PlexureApp>, label: &str) {
    // The first of the toggles, of which every bar has its own.
    harness.query_all_by_label(label).next().unwrap().click();
    steps(harness);
}

fn highlighted(params: &[(ParamKey, Relation)], nodes: &[(usize, Relation)]) -> Highlight {
    Highlight {
        params: params.iter().copied().collect(),
        nodes: nodes.iter().map(|&(n, r)| (NodeId(n), r)).collect(),
        ..Highlight::default()
    }
}

#[test]
fn clicking_names_selects_only_that_and_clicking_again_clears() {
    let (_, mut harness) = connected(sample());
    click_name(&mut harness, "scale");
    assert_eq!(
        harness.state().highlight(),
        highlighted(&[(SCALE, Relation::Selected)], &[])
    );

    click_name(&mut harness, "bar");
    assert_eq!(
        harness.state().highlight(),
        highlighted(&[], &[(2, Relation::Selected)])
    );

    click_name(&mut harness, "bar");
    assert_eq!(harness.state().highlight(), Highlight::default());
}

/// Opens the highlight settings, clicks `label` in them and closes them.
fn choose_highlight(harness: &mut Harness<'static, PlexureApp>, label: &str) {
    toggle(harness, "Highlight settings");
    // The tables have headings of the same names.
    harness
        .query_all_by_label(label)
        .find(|n| {
            matches!(
                n.accesskit_node().role(),
                Role::CheckBox | Role::RadioButton
            )
        })
        .unwrap()
        .click();
    steps(harness);
    toggle(harness, "Highlight settings");
}

#[test]
fn what_is_related_is_highlighted_when_toggled_on() {
    use Relation::{Downstream, Selected, Upstream};
    let (_, mut harness) = connected(sample());
    let y = ParamKey::Implicit {
        node: NodeId(2),
        input: 1,
    };
    click_name(&mut harness, "answer");
    assert_eq!(
        harness.state().highlight(),
        highlighted(&[], &[(1, Selected)])
    );
    toggle(&mut harness, "Highlight related");
    assert_eq!(
        harness.state().highlight(),
        highlighted(&[], &[(0, Upstream), (1, Selected)])
    );

    click_name(&mut harness, "compute");
    assert_eq!(
        harness.state().highlight(),
        highlighted(&[], &[(0, Selected), (1, Downstream)])
    );

    click_name(&mut harness, "bar");
    assert_eq!(
        harness.state().highlight(),
        highlighted(&[(SCALE, Upstream), (y, Upstream)], &[(2, Selected)])
    );

    click_name(&mut harness, "scale");
    assert_eq!(
        harness.state().highlight(),
        highlighted(&[(SCALE, Selected)], &[(2, Downstream)])
    );

    // Only one way.
    choose_highlight(&mut harness, "Upstream");
    assert_eq!(
        harness.state().highlight(),
        highlighted(&[(SCALE, Selected)], &[])
    );
    click_name(&mut harness, "compute");
    assert_eq!(
        harness.state().highlight(),
        highlighted(&[], &[(0, Selected)])
    );
    choose_highlight(&mut harness, "Downstream");
    assert_eq!(
        harness.state().highlight(),
        highlighted(&[], &[(0, Selected), (1, Downstream)])
    );

    // Only the chosen types of edges.
    choose_highlight(&mut harness, "Data");
    assert_eq!(
        harness.state().highlight(),
        highlighted(&[], &[(0, Selected)])
    );
    click_name(&mut harness, "scale");
    choose_highlight(&mut harness, "Parameters");
    assert_eq!(
        harness.state().highlight(),
        highlighted(&[(SCALE, Selected)], &[])
    );
}

#[test]
fn what_is_drawn_as_highlighted_follows_the_selection_toggles_and_graph() {
    let (mock, mut harness) = connected(sample());
    let drawn = |harness: &Harness<'static, PlexureApp>| {
        let (_, drawn) = harness.state().highlighted.clone().expect("drawn");
        assert_eq!(*drawn, harness.state().highlight());
        drawn
    };
    click_name(&mut harness, "compute");
    let selected = drawn(&harness);
    // Kept from frame to frame.
    steps(&mut harness);
    assert!(std::rc::Rc::ptr_eq(&selected, &drawn(&harness)));
    toggle(&mut harness, "Highlight related");
    assert_eq!(drawn(&harness).nodes.len(), 2);

    // Nodes of a new graph may depend on each other differently.
    let mut graph = GraphBuilder::new();
    graph.add_node("compute", None, vec![], "int").unwrap();
    mock.update(|state| state.set_graph(graph.build().unwrap()));
    steps(&mut harness);
    assert_eq!(*drawn(&harness), Highlight::default());
}

#[test]
fn resizing_the_graph_keeps_the_zoom_and_the_top_left_corner() {
    let (_, mut harness) = connected(sample());
    harness.set_size(egui::vec2(1000.0, 700.0));
    steps(&mut harness);
    harness.state_mut().scene_rect =
        Rect::from_min_max(egui::pos2(-20.0, -30.0), egui::pos2(400.0, 300.0));
    steps(&mut harness);
    let scale = harness.state().graph_to_screen().scaling;
    let corner = harness.state().scene_rect.min;
    let wide = harness.state().scene_rect.width();

    harness.set_size(egui::vec2(1400.0, 900.0));
    steps(&mut harness);
    let app = harness.state();
    assert!((app.graph_to_screen().scaling - scale).abs() < 1e-3);
    assert!((app.scene_rect.min - corner).length() < 1e-2);
    assert!(app.scene_rect.width() > wide);

    harness.set_size(egui::vec2(800.0, 500.0));
    steps(&mut harness);
    let app = harness.state();
    assert!((app.graph_to_screen().scaling - scale).abs() < 1e-3);
    assert!((app.scene_rect.min - corner).length() < 1e-2);
    assert!(app.scene_rect.width() < wide);

    // A saved view is a corner and a zoom: in another window it is the same.
    let app = harness.state_mut();
    app.restored_view = Some([corner.x, corner.y, scale]);
    app.keep_top_left(egui::vec2(1200.0, 800.0));
    assert!((app.scene_rect.width() * scale - 1200.0).abs() < 1e-2);
    assert_eq!(app.scene_rect.min, corner);

    // Reset view fits the whole graph again after a resize.
    harness.state_mut().scene_rect = Rect::ZERO;
    steps(&mut harness);
    let first = harness.state().layout().nodes[0].min;
    let shown = harness.state().scene_rect;
    assert!(shown != Rect::ZERO && shown.contains(first));
}

#[test]
fn the_view_of_the_graph_is_reset_below_it() {
    let (_, mut harness) = connected(sample());
    steps(&mut harness);
    let initial = harness.state().graph_to_screen();
    harness.state_mut().scene_rect =
        Rect::from_min_max(egui::pos2(300.0, 300.0), egui::pos2(900.0, 700.0));
    steps(&mut harness);
    assert_ne!(harness.state().graph_to_screen(), initial);

    // Next to the highlight buttons of the graph, and only there.
    let button = harness.get_by_label("Reset view");
    let rects: BTreeMap<String, Rect> = harness
        .state()
        .highlight_button_rects()
        .iter()
        .cloned()
        .collect();
    assert!(button.rect().left() > rects["graph settings"].right());
    assert_eq!(button.rect().center().y, rects["graph settings"].center().y);
    button.click();
    steps(&mut harness);
    assert_eq!(harness.state().graph_to_screen(), initial);
}

#[test]
fn the_graph_and_the_tables_have_linked_highlight_toggles() {
    let (_, mut harness) = connected(sample());
    steps(&mut harness);
    let rects: BTreeMap<String, Rect> = harness
        .state()
        .highlight_button_rects()
        .iter()
        .cloned()
        .collect();
    let live = tab_rect(&harness, "Control");
    // One bar in each of the two panels, at their bottom.
    for button in ["highlight", "settings"] {
        assert!(rects[&format!("graph {button}")].right() < live.left());
        let outputs = rects[&format!("outputs {button}")];
        assert!(
            outputs.left() >= live.left() && outputs.bottom() > 650.0,
            "{outputs:?}"
        );
    }
    for (index, expected) in [(0, true), (1, false)] {
        harness
            .query_all_by_label("Highlight related")
            .nth(index)
            .unwrap()
            .click();
        steps(&mut harness);
        assert_eq!(harness.state().highlighting(), expected);
        let pressed = harness
            .query_all_by_label("Highlight related")
            .map(|t| t.accesskit_node().toggled())
            .collect::<Vec<_>>();
        assert_eq!(pressed.len(), 2);
        assert_eq!(pressed[0], pressed[1]);
    }
}

#[test]
fn the_log_is_shown_filtered_and_cleared() {
    let (mock, mut harness) = connected(sample());
    // Behind the running computations by default.
    assert_eq!(
        tab_rect(&harness, "Logging").top(),
        tab_rect(&harness, "Runs").top()
    );
    click_tab(&mut harness, "Logging");
    harness.get_by_label("nothing logged");
    let entry = |seq, level: u32, name: &str, message: &str| plexure_core::LogEntry {
        seq,
        record: plexure_core::LogRecord {
            time_ms: 43_200_000,
            level,
            level_name: if level < 30 { "INFO" } else { "WARNING" }.into(),
            logger: name.into(),
            message: message.into(),
            node: Some("compute".into()),
            run: None,
        },
    };
    mock.update(|s| {
        s.logs.push(LogUpdate::Server(plexure_core::LogBatch {
            source: 1,
            first: 0,
            entries: vec![
                entry(1, 20, "model", "loading"),
                entry(2, 30, "other", "careful"),
            ],
        }));
    });
    steps(&mut harness);
    let first = "12:00:00.000 INFO     model [compute]: loading";
    let second = "12:00:00.000 WARNING  other [compute]: careful";
    harness.get_by_label(first);
    harness.get_by_label(second);
    harness.get_by_label("Showing all levels from all nodes");

    open_log_settings(&mut harness);
    harness.get_by_label("Info").click();
    steps(&mut harness);
    assert!(harness.query_by_label(first).is_none());
    harness.get_by_label(second);
    harness.get_by_label("Info").click();
    steps(&mut harness);

    harness.get_by_label("filter by logger").focus();
    steps(&mut harness);
    harness.get_by_label("filter by logger").type_text("mod");
    steps(&mut harness);
    harness.get_by_label(first);
    assert!(harness.query_by_label(second).is_none());
    harness.get_by_label("Showing all levels from all nodes, loggers with “mod”");

    // A click outside closes the popup.
    harness.get_by_label("Clear the log").click();
    steps(&mut harness);
    assert!(harness.query_by_label("filter by logger").is_none());
    steps(&mut harness);
    harness.get_by_label("nothing logged");
    assert_eq!(mock.calls(), ["clear logs"]);
}

#[test]
fn the_log_follows_the_selected_node_and_its_settings_survive_a_restart() {
    let memory = Memory::default();
    let mock = of_file(sample());
    let mut harness = started(&mock, &memory);
    click_tab(&mut harness, "Logging");
    let entry = |seq, node: &str, message: &str| plexure_core::LogEntry {
        seq,
        record: plexure_core::LogRecord {
            time_ms: 43_200_000,
            level: 20,
            level_name: "INFO".into(),
            logger: "model".into(),
            message: message.into(),
            node: Some(node.into()),
            run: None,
        },
    };
    mock.update(|s| {
        s.logs.push(LogUpdate::Server(plexure_core::LogBatch {
            source: 1,
            first: 0,
            entries: vec![entry(1, "compute", "from compute"), entry(2, "answer", "from answer")],
        }));
    });
    steps(&mut harness);
    harness.get_by_label_contains("[compute]: from compute");
    harness.get_by_label_contains("[answer]: from answer");

    // Selecting a node narrows the log down to it.
    let compute = harness.state().layout().nodes[0].center();
    click_graph(&mut harness, compute, egui::Modifiers::NONE);
    harness.get_by_label("Showing all levels from compute");
    harness.get_by_label_contains("[compute]: from compute");
    assert!(harness.query_by_label_contains("[answer]: from answer").is_none());

    // Without following the selection everything is shown again.
    open_log_settings(&mut harness);
    harness.get_by_label("Follow selection").click();
    steps(&mut harness);
    harness.get_by_label_contains("[answer]: from answer");
    harness.get_by_label("Showing all levels from all nodes");

    harness.get_by_label("Follow selection").click();
    steps(&mut harness);
    harness.get_by_label("upstream").click();
    steps(&mut harness);
    let filter = harness.state().log.filter.clone();
    harness.state_mut().save();
    drop(harness);

    let harness = started(&mock, &memory);
    assert_eq!(harness.state().log.filter, filter);
}

#[test]
fn clicking_in_the_graph_selects_like_clicking_the_name() {
    let (_, mut harness) = connected(sample());
    let click = |harness: &mut Harness<'static, PlexureApp>, pos: egui::Pos2| {
        let pos = harness.state().graph_to_screen() * pos;
        harness.hover_at(pos);
        harness.drag_at(pos);
        harness.drop_at(pos);
        steps(harness);
    };
    let selected = |harness: &Harness<'static, PlexureApp>, name: &str| {
        let node = harness.get_by_role_and_label(Role::Button, name);
        node.accesskit_node().toggled() == Some(egui::accesskit::Toggled::True)
    };

    let compute = harness.state().layout().nodes[0].center();
    click(&mut harness, compute);
    assert_eq!(
        harness.state().highlight(),
        highlighted(&[], &[(0, Relation::Selected)])
    );
    assert!(selected(&harness, "compute"));

    let scale = harness.state().layout().parameters[0].center();
    click(&mut harness, scale);
    assert_eq!(
        harness.state().highlight(),
        highlighted(&[(SCALE, Relation::Selected)], &[])
    );
    assert!(selected(&harness, "scale") && !selected(&harness, "compute"));

    // The last row of `bar` is its implicit parameter `y`.
    let bar = harness.state().layout().nodes[2];
    let row = egui::pos2(bar.center().x, bar.bottom() - layout::ROW_HEIGHT / 2.0);
    click(&mut harness, row);
    assert!(selected(&harness, "bar.y"));
    click(&mut harness, row);
    assert_eq!(harness.state().highlight(), Highlight::default());
}

#[test]
fn boxes_can_be_dragged_and_stay_there_after_a_reload() {
    let (mock, mut harness) = connected(sample());
    let before = harness.state().layout().nodes[0].min;
    let start = harness.state().graph_to_screen() * harness.state().layout().nodes[0].center();
    harness.drag_at(start);
    harness.step();
    harness.hover_at(start + egui::vec2(30.0, 40.0));
    harness.step();
    harness.drop_at(start + egui::vec2(30.0, 40.0));
    steps(&mut harness);
    let after = harness.state().layout().nodes[0].min;
    assert!(
        after.y > before.y && after.x > before.x,
        "{before:?} {after:?}"
    );

    // A changed graph that still has the node keeps its position.
    let mut bigger = sample().to_builder();
    bigger.add_node("new", None, vec![], "int").unwrap();
    mock.update(|s| s.set_graph(bigger.build().unwrap()));
    steps(&mut harness);
    assert_eq!(harness.state().layout().nodes[0].min, after);
}

#[test]
fn reload_button_reloads() {
    let (mock, mut harness) = connected(GraphBuilder::new().build().unwrap());
    harness.get_by_label("Reload").click();
    harness.run();
    assert_eq!(mock.calls(), ["reload"]);

    mock.update(|s| s.set_graph(sample()));
    steps(&mut harness);
    assert!(has(&harness, "answer"));
}

fn open_session_settings(harness: &mut Harness<'static, PlexureApp>) {
    harness
        .get_by_role_and_label(Role::Button, "Session settings")
        .click();
    harness.run_steps(4);
}

#[test]
fn the_session_settings_open_and_close_with_their_button() {
    let (mock, mut harness) = connected(GraphBuilder::new().build().unwrap());
    harness.run_steps(4);
    assert!(harness.query_by_label("Do nothing").is_none());
    open_session_settings(&mut harness);
    harness.get_by_label("Do nothing");
    // The native UI has no browser to compute in.
    assert!(!has(&harness, "Browser nodes"));
    assert!(mock.calls().is_empty());
    open_session_settings(&mut harness);
    assert!(harness.query_by_label("Do nothing").is_none());
}

#[test]
fn how_browsers_compute_browser_nodes_is_chosen_for_the_session() {
    let mock = Mock::new(GraphBuilder::new().build().unwrap());
    mock.0.borrow_mut().in_browser = true;
    let app = PlexureApp::from_snapshot(mock.snapshot()).with_backend(mock.clone());
    let mut harness = harness(app);
    open_session_settings(&mut harness);
    // One worker unless chosen otherwise, which needs no telling.
    assert_eq!(harness.state().pyodide_mode(), PyodideMode::One);
    assert!(mock.calls().is_empty());
    for (label, mode) in [
        ("Off: compute on the server", PyodideMode::Off),
        ("Two workers: one spare", PyodideMode::Two),
        ("One worker in the browser", PyodideMode::One),
    ] {
        harness.get_by_label(label).click();
        harness.run_steps(4);
        assert_eq!(harness.state().pyodide_mode(), mode);
        assert_eq!(mock.calls().last(), Some(&format!("pyodide {mode:?}")));
    }
    assert_eq!(mock.calls().len(), 3);
    // Another tab chose.
    mock.update(|s| s.pyodide = Some(PyodideMode::Off));
    steps(&mut harness);
    assert_eq!(harness.state().pyodide_mode(), PyodideMode::Off);
    assert_eq!(mock.calls().len(), 3);
}

#[test]
fn nothing_is_reloaded_by_default() {
    let (mock, mut harness) = connected(GraphBuilder::new().build().unwrap());
    harness.run_steps(20);
    assert!(mock.calls().is_empty());
    assert_eq!(harness.state().on_change(), OnChange::Ignore);
}

#[test]
fn watching_checks_for_changes_and_disables_reload() {
    let (mock, mut harness) = connected(GraphBuilder::new().build().unwrap());
    open_session_settings(&mut harness);
    harness.get_by_label("Reload automatically").click();
    harness.run_steps(20);
    assert_eq!(harness.state().on_change(), OnChange::Reload);
    assert_eq!(mock.calls(), ["watch Reload"]);
    assert!(
        harness
            .get_by_label("Reload")
            .accesskit_node()
            .is_disabled()
    );
}

#[test]
fn a_change_can_highlight_the_reload_button_instead() {
    let (mock, mut harness) = connected(GraphBuilder::new().build().unwrap());
    open_session_settings(&mut harness);
    harness.get_by_label("Highlight the Reload button").click();
    harness.run_steps(20);
    assert_eq!(mock.calls(), ["watch Highlight"]);
    assert!(!harness.state().reload_needed());

    mock.update(|s| s.file_changed = true);
    steps(&mut harness);
    assert!(harness.state().reload_needed());
    let reload = harness.get_by_label("Reload");
    assert!(!reload.accesskit_node().is_disabled());
    reload.click();
    harness.run_steps(4);
    assert!(mock.calls().iter().any(|c| c == "reload"));

    // Only highlighted where that was chosen.
    harness.get_by_label("Do nothing").click();
    harness.run_steps(4);
    assert!(!harness.state().reload_needed());
}

#[test]
fn watching_does_not_keep_the_ui_from_idling() {
    let (mock, mut harness) = connected(GraphBuilder::new().build().unwrap());
    open_session_settings(&mut harness);
    harness.get_by_label("Highlight the Reload button").click();
    harness.run_steps(40);
    assert_eq!(mock.calls(), ["watch Highlight"]);
    let output = &harness.output().viewport_output[&egui::ViewportId::ROOT];
    let delay = output.repaint_delay;
    assert!(delay > std::time::Duration::from_millis(500), "{delay:?}");
}

#[test]
fn without_a_backend_reloading_is_disabled() {
    let mut harness = harness(PlexureApp::default());
    open_session_settings(&mut harness);
    // Nor is there a browser to compute in.
    assert!(harness.query_by_label("Browser nodes").is_none());
    for label in [
        "Reload",
        "Highlight the Reload button",
        "Reload automatically",
    ] {
        assert!(harness.get_by_label(label).accesskit_node().is_disabled());
    }
}

#[test]
fn failed_load_shows_the_complete_error_and_keeps_the_graph() {
    let (mock, mut harness) = connected(sample());
    let traceback =
        "Traceback (most recent call last):\n  File \"nodebook.py\", line 3\nRuntimeError: boom";
    mock.update(|s| s.error = Some(traceback.into()));
    steps(&mut harness);
    harness.get_by_label("Failed to load the graph");
    harness.get_by_label_contains("RuntimeError: boom");
    harness.get_by_label_contains("nodebook.py");
    assert!(has(&harness, "answer")); // still the previous graph

    mock.update(|s| s.error = None);
    steps(&mut harness);
    assert!(harness.query_by_label("Failed to load the graph").is_none());
}

#[test]
fn starts_from_a_snapshot_with_an_error() {
    let app = PlexureApp::from_snapshot(Snapshot {
        error: Some("SyntaxError: nope".into()),
        ..Snapshot::default()
    });
    let harness = harness(app);
    harness.get_by_label_contains("SyntaxError: nope");
}

#[test]
fn the_initial_view_shows_every_box() {
    let (_, mut harness) = connected(sample());
    steps(&mut harness);
    let app = harness.state();
    let screen = harness.ctx.content_rect();
    for &rect in &app.layout().nodes {
        let shown = app.graph_to_screen() * rect;
        assert!(screen.contains_rect(shown), "{shown:?} not in {screen:?}");
    }
}

/// A session with a computed data frame of [`ROWS`] rows, its table open.
fn with_table() -> (Mock, Harness<'static, PlexureApp>) {
    with_table_of(false)
}

/// Like [`with_table`], of an array if `array`.
fn with_table_of(array: bool) -> (Mock, Harness<'static, PlexureApp>) {
    with_columns_of(array, ["Int64", "Int64"], None)
}

/// A table with columns `a` and `b` of the dtypes, whose cells are `cells` if given.
fn with_columns_of(
    array: bool,
    dtypes: [&str; 2],
    cells: Option<fn(usize, u64) -> String>,
) -> (Mock, Harness<'static, PlexureApp>) {
    let mut g = GraphBuilder::new();
    g.add_node("frame", None, vec![], "polars.DataFrame")
        .unwrap();
    let (mock, mut harness) = connected(g.build().unwrap());
    let run = mock.run_of(0);
    let column = |name: &str, dtype: &str| Column {
        name: name.into(),
        dtype: dtype.into(),
    };
    mock.0.borrow_mut().cells = cells;
    mock.update(|s| {
        s.engine.done(
            run,
            Output {
                text: format!("{ROWS} rows × 2 columns"),
                ty: "DataFrame".into(),
                mismatch: false,
                table: Some(TableInfo {
                    rows: ROWS,
                    array,
                    columns: [column("a", dtypes[0]), column("b", dtypes[1])].into(),
                }),
                ..Output::default()
            },
        )
    });
    steps(&mut harness);
    harness.get_by_label("show table of frame").click();
    steps(&mut harness);
    (mock, harness)
}

#[test]
fn dates_and_times_are_written_in_the_format_chosen_for_the_tab() {
    let (_, mut harness) = with_columns_of(
        false,
        ["Datetime(time_unit='ms', time_zone='UTC')", "Int64"],
        Some(|c, _| match c {
            0 => "1709296496123".to_owned(),
            _ => "7".to_owned(),
        }),
    );
    let first =
        |harness: &Harness<'static, PlexureApp>| harness.state().shown_tables()[0].rows[0].clone();
    assert_eq!(first(&harness), ["2024-03-01 12:34:56.123 UTC", "7"]);
    harness.get_by_label("Times").click();
    steps(&mut harness);
    harness.get_by_label("Datetime format Unix ms").click();
    steps(&mut harness);
    assert_eq!(first(&harness), ["1709296496123", "7"]);
}

#[test]
fn totals_of_durations_have_the_decimals_chosen() {
    let (_, mut harness) = with_columns_of(
        false,
        ["Duration(time_unit='ms')", "Int64"],
        Some(|c, _| match c {
            0 => "1500".to_owned(),
            _ => "7".to_owned(),
        }),
    );
    let first =
        |harness: &Harness<'static, PlexureApp>| harness.state().shown_tables()[0].rows[0].clone();
    harness.get_by_label("Times").click();
    steps(&mut harness);
    // Only the totals have a number of decimals.
    assert!(
        harness
            .query_by_label("duration decimals fixed")
            .is_none()
    );
    harness.get_by_label("Duration format Total s").click();
    steps(&mut harness);
    assert_eq!(first(&harness), ["1.5", "7"]);
    harness.get_by_label("duration decimals fixed").click();
    steps(&mut harness);
    assert_eq!(first(&harness), ["1.500", "7"]);
}

#[test]
fn column_types_can_be_hidden_for_every_table_and_stay_so() {
    let long = "Datetime(time_unit='ms', time_zone='UTC')";
    let (_, mut harness) = with_columns_of(false, [long, "Int64"], None);
    harness.get_by_label("Int64");
    let width = |harness: &Harness<'static, PlexureApp>| harness.state().shown_tables()[0].widths[0].1;
    let wide = width(&harness);
    harness.get_by_label("Columns").click();
    steps(&mut harness);
    harness
        .get_by_role_and_label(Role::CheckBox, "show column types")
        .click();
    steps(&mut harness);
    steps(&mut harness);
    assert!(harness.state().hide_column_types);
    assert!(harness.query_by_label("Int64").is_none());
    assert!(width(&harness) < wide);

    // It is saved with the other global settings, and the View menu has it too.
    let memory = Memory::default();
    let mock = of_file(sample());
    let mut harness = started(&mock, &memory);
    toggle_view(&mut harness, "Column types in tables");
    assert!(harness.state().hide_column_types);
    steps(&mut harness);
    drop(harness);
    let harness = started(&mock, &memory);
    assert!(harness.state().hide_column_types);
}

#[test]
fn the_columns_of_arrays_cannot_be_sorted() {
    let (mock, mut harness) = with_table_of(true);
    harness.get_by_label("c0 r0");
    assert!(disabled(&harness, "sort by b"));
    harness.get_by_label("sort by b").click();
    steps(&mut harness);
    assert_eq!(mock.0.borrow().queries.last().unwrap().sort, None);
}

#[test]
fn data_frames_are_shown_as_tables_fetching_only_what_is_in_view() {
    let (mock, harness) = with_table();
    // In the window; the output table has only the button.
    harness.get_by_label("10000000 rows × 2 columns");
    harness.get_by_label("c0 r0");
    harness.get_by_label("c1 r5");
    assert!(harness.query_by_label("c0 r500").is_none());
    let queries = mock.0.borrow().queries.clone();
    assert_eq!(queries.len(), 1, "{queries:?}");
    assert_eq!((queries[0].offset, queries[0].limit), (0, 100));
}

#[test]
fn the_scroll_bar_reaches_the_last_row() {
    let (mock, mut harness) = with_table();
    let bar = harness.get_by_label("scroll table of frame").rect();
    harness.drag_at(bar.center_top() + egui::vec2(0.0, 2.0));
    harness.step();
    harness.hover_at(bar.center_bottom() + egui::vec2(0.0, 50.0));
    harness.step();
    harness.drop_at(bar.center_bottom() + egui::vec2(0.0, 50.0));
    steps(&mut harness);
    harness.get_by_label("c0 r9999999");
    let last = mock.0.borrow().queries.last().unwrap().clone();
    assert!(last.offset >= ROWS - 200, "{last:?}");
}

#[test]
fn clicking_a_column_header_cycles_the_sort_order() {
    let (mock, mut harness) = with_table();
    let sort = |mock: &Mock| mock.0.borrow().queries.last().unwrap().sort;
    harness.get_by_label("sort by b").click();
    steps(&mut harness);
    assert_eq!(
        sort(&mock),
        Some(Sort {
            column: 1,
            descending: false
        })
    );
    harness.get_by_label("sort by b (ascending)").click();
    steps(&mut harness);
    assert!(sort(&mock).unwrap().descending);
    harness.get_by_label("c0 r9999999");
    harness.get_by_label("sort by b (descending)").click();
    steps(&mut harness);
    assert_eq!(sort(&mock), None);
    harness.get_by_label("c0 r0");
}

#[test]
fn columns_can_be_hidden_and_unhidden() {
    let (_, mut harness) = with_table();
    harness.get_by_label("Columns").click();
    steps(&mut harness);
    harness.get_by_label("column a").click();
    steps(&mut harness);
    assert!(harness.query_by_label("c0 r0").is_none());
    harness.get_by_label("c1 r0");
    harness.get_by_label_contains("Columns (1 hidden)");

    harness.get_by_label("column a").click();
    steps(&mut harness);
    harness.get_by_label("c0 r0");

    harness.get_by_label("Hide all").click();
    steps(&mut harness);
    harness.get_by_label("all columns are hidden");
    harness.get_by_label("Show all").click();
    steps(&mut harness);
    harness.get_by_label("c1 r0");
}

fn widths_of(harness: &Harness<'static, PlexureApp>) -> Vec<f32> {
    let shown = harness.state().shown_tables();
    shown[0].widths.iter().map(|(_, w)| *w).collect()
}

/// Drags the right edge of the header of the column `name` by `dx`.
fn drag_edge(harness: &mut Harness<'static, PlexureApp>, name: &str, dx: f32) {
    let edge = harness
        .get_by_label(&format!("resize column {name}"))
        .rect()
        .center();
    harness.drag_at(edge);
    harness.step();
    harness.hover_at(edge + egui::vec2(dx / 2.0, 0.0));
    harness.step();
    harness.hover_at(edge + egui::vec2(dx, 0.0));
    harness.step();
    harness.drop_at(edge + egui::vec2(dx, 0.0));
    steps(harness);
}

#[test]
fn columns_are_resized_by_dragging_the_edge_of_the_header() {
    let (_, mut harness) = with_table();
    let before = widths_of(&harness);
    drag_edge(&mut harness, "a", 60.0);
    let after = widths_of(&harness);
    assert!(
        (after[0] - before[0] - 60.0).abs() < 2.0,
        "{before:?} {after:?}"
    );
    assert_eq!(after[1], before[1]);
    drag_edge(&mut harness, "a", -1000.0);
    assert_eq!(widths_of(&harness)[0], 30.0);
}

#[test]
fn columns_are_fitted_to_their_contents() {
    let (_, mut harness) = with_table();
    let before = widths_of(&harness);
    drag_edge(&mut harness, "a", 300.0);
    harness.get_by_label("Columns").click();
    steps(&mut harness);
    harness.get_by_label("Fit columns").click();
    steps(&mut harness);
    let fitted = widths_of(&harness);
    // The short texts of the cells need less than the default.
    assert!(
        fitted[0] < before[0] && fitted[1] < before[1],
        "{before:?} {fitted:?}"
    );
    assert!(fitted.iter().all(|w| *w >= 30.0));
}

#[test]
fn row_numbers_can_be_hidden() {
    let (mock, mut harness) = with_table();
    let first = |harness: &Harness<'static, PlexureApp>| {
        harness.state().shown_tables()[0].headers[0].1.left()
    };
    let with = first(&harness);
    assert!(harness.state().shown_tables()[0].row_numbers);
    harness.get_by_label("Columns").click();
    steps(&mut harness);
    harness.get_by_label("hide row numbers").click();
    steps(&mut harness);
    let shown = harness.state().shown_tables()[0].clone();
    assert!(!shown.row_numbers);
    assert!(shown.headers[0].1.left() < with - 20.0);
    assert!(harness.query_by_label("1").is_none());
    let _ = mock;
}

#[test]
fn data_frame_parameters_are_unsupported() {
    let mut g = GraphBuilder::new();
    g.add_node(
        "n",
        None,
        vec![input("frame", "polars.DataFrame", Binding::Implicit)],
        "int",
    )
    .unwrap();
    let (_, harness) = connected(g.build().unwrap());
    harness.get_by_label("unsupported data type: polars.DataFrame");
}

fn batch_info() -> ImageInfo {
    ImageInfo {
        source: None,
        dims: Some("BxHxWx3".into()),
        batch: Some(5),
        width: 4,
        height: 2,
        channels: 3,
        dtype: "uint8".into(),
        note: None,
        vmin: None,
        vmax: None,
        figure: false,
    }
}

/// A node `img` with `@image`, computed with the given result.
fn with_image(output: Output) -> (Mock, Harness<'static, PlexureApp>) {
    let mut g = GraphBuilder::new();
    let node = g.add_node("img", None, vec![], "ndarray").unwrap();
    g.nodes[node.0].image = Some(ImageSpec::new("BxHxWx3", None, None).unwrap());
    let (mock, mut harness) = connected(g.build().unwrap());
    let run = mock.run_of(0);
    mock.update(|s| s.engine.done(run, output));
    steps(&mut harness);
    (mock, harness)
}

fn with_open_image() -> (Mock, Harness<'static, PlexureApp>) {
    let (mock, mut harness) = with_image(Output {
        text: "batch of 5 images".into(),
        ty: "ndarray".into(),
        image: Some(Box::new(batch_info())),
        ..Output::default()
    });
    harness.get_by_label("show image of img").click();
    steps(&mut harness);
    (mock, harness)
}

#[test]
fn large_images_are_converted_over_several_frames() {
    let (mock, mut harness) = with_image(Output {
        text: "batch of 5 images".into(),
        ty: "ndarray".into(),
        image: Some(Box::new(ImageInfo {
            source: None,
            width: 2500,
            height: 1100,
            ..batch_info()
        })),
        ..Output::default()
    });
    mock.0.borrow_mut().image_size = Some((2500, 1100));
    harness.get_by_label("show image of img").click();
    // Frames until an image with `index` is shown.
    let frames_until = |harness: &mut Harness<'static, PlexureApp>, index| {
        for frames in 1..30 {
            harness.step();
            let shown = harness.state().shown_images();
            if shown.first().is_some_and(|s| s.index == index) {
                assert_eq!(shown[0].size, [2500, 1100]);
                return frames;
            }
            // What was there before stays meanwhile.
            if index > 0 {
                assert_eq!(shown[0].index, index - 1);
            }
        }
        panic!("image {index} is not shown");
    };
    // At least a frame per megapixel.
    assert!(frames_until(&mut harness, 0) >= 3);
    harness.get_by_label("next image of img").click();
    assert!(frames_until(&mut harness, 1) >= 3);
    let queries = mock.0.borrow().image_queries.len();
    assert_eq!(queries, 2);
}

#[test]
fn overlays_of_nodes_are_drawn_on_images_and_can_be_hidden() {
    let mut g = GraphBuilder::new();
    let boxes = g.add_node("boxes", None, vec![], "list").unwrap();
    let img = g.add_node("img", None, vec![], "ndarray").unwrap();
    g.nodes[img.0].image = Some(ImageSpec::new("BxHxWx3", None, None).unwrap());
    g.nodes[img.0].overlays = vec![boxes];
    let (mock, mut harness) = connected(g.build().unwrap());
    let requests = mock.0.borrow_mut().engine.take_requests();
    let run_of = |node| {
        let found = requests.iter().find_map(|r| match r {
            Request::Run { run, node: n, .. } if *n == node => Some(*run),
            _ => None,
        });
        found.expect("a run was requested")
    };
    let (boxes, img) = (run_of(0), run_of(1));
    mock.update(|s| {
        s.engine.done(
            img,
            Output {
                image: Some(Box::new(batch_info())),
                ..Output::default()
            },
        )
    });
    steps(&mut harness);
    harness.get_by_label("show image of img").click();
    steps(&mut harness);
    // The image does not wait for its overlays.
    assert!(shown_image(&harness).shapes.is_empty());

    mock.update(|s| s.engine.done(boxes, Output::default()));
    steps(&mut harness);
    let shown = shown_image(&harness);
    let [(rect, label)] = &shown.shapes[..] else {
        panic!("{:?}", shown.shapes);
    };
    assert_eq!(label.as_deref(), Some("box"));
    let scale = shown.image_rect.width() / 4.0;
    assert!((rect.min - shown.image_rect.min).length() < 0.1);
    assert!((rect.size() - egui::vec2(2.0, 1.0) * scale).length() < 0.1);
    harness.hover_at(rect.center());
    steps(&mut harness);
    assert!(shown_image(&harness).hover.unwrap().ends_with("⬜ box"));

    // Also for the next image of the batch.
    harness.get_by_label("next image of img").click();
    steps(&mut harness);
    assert_eq!(shown_image(&harness).shapes.len(), 1);
    let queries = mock.0.borrow().image_queries.clone();
    let overlays: Vec<u64> = queries
        .iter()
        .filter(|q| q.overlay)
        .map(|q| q.index)
        .collect();
    assert_eq!(overlays, [0, 1]);

    harness.get_by_label("overlays of img").click();
    steps(&mut harness);
    assert!(shown_image(&harness).shapes.is_empty());
}

#[test]
fn rectangles_are_drawn_moved_removed_and_listed_on_annotated_images() {
    use plexure_core::annotations::{Item, NodeAnnotations};
    use plexure_core::graph::{Annotate, Metadata, Region, ShapeKind};
    use plexure_core::{Change, Edit};

    let mut g = GraphBuilder::new();
    let img = g.add_node("img", None, vec![], "ndarray").unwrap();
    g.nodes[img.0].image = Some(ImageSpec::new("HxWx3", None, None).unwrap());
    let mut table = Metadata::new("Rectangle", Vec::new(), true);
    table.region = Some(Region {
        field: "area".into(),
        shape: ShapeKind::Rectangle,
    });
    let table = g.push_table(table);
    g.nodes[img.0].annotate = Some(Annotate {
        tables: vec![table],
    });
    let (mock, mut harness) = connected(g.build().unwrap());
    let run = mock.run_of(0);
    mock.update(|s| {
        let image = Some(Box::new(ImageInfo {
            source: None,
            batch: None,
            dims: Some("HxWx3".into()),
            width: 100,
            height: 50,
            ..batch_info()
        }));
        s.engine.done(
            run,
            Output {
                image,
                ..Output::default()
            },
        )
    });
    mock.0.borrow_mut().image_size = Some((100, 50));
    let show = |mock: &Mock, items: Vec<Item>| {
        let annotations = NodeAnnotations {
            at: Some("here".into()),
            layers: vec![items],
            undo: true,
            ..NodeAnnotations::default()
        };
        mock.update(|s| s.annotations = [(img, annotations)].into());
    };
    show(&mock, Vec::new());
    steps(&mut harness);
    harness.get_by_label("show image of img").click();
    steps(&mut harness);

    let edits = |mock: &Mock| -> Vec<Change> {
        let edits: Vec<Edit> = std::mem::take(&mut mock.0.borrow_mut().edits);
        assert!(edits.iter().all(|e| e.at == "here" && e.node == img));
        edits.into_iter().map(|e| e.change).collect()
    };
    // The middle of image pixel coordinates on the screen.
    let at = |harness: &Harness<'static, PlexureApp>, x: f32, y: f32| {
        let shown = shown_image(harness);
        shown.image_rect.min + egui::vec2(x, y) * shown.image_rect.width() / 100.0
    };
    let drag = |harness: &mut Harness<'static, PlexureApp>, from, to| {
        harness.drag_at(from);
        harness.step();
        harness.hover_at(to);
        harness.step();
        harness.drop_at(to);
        steps(harness);
    };
    let rectangle = |x: f64, y: f64, w: f64, h: f64| Shape::Rectangle {
        x,
        y,
        w,
        h,
        label: None,
        color: None,
    };

    let (from, to) = (at(&harness, 10.0, 10.0), at(&harness, 40.0, 30.0));
    drag(&mut harness, from, to);
    let added = rectangle(10.0, 10.0, 30.0, 20.0);
    let expected = Change::Add {
        layer: 0,
        index: Some(0),
        values: Vec::new(),
        shape: Some(added.clone()),
    };
    assert_eq!(edits(&mock), [expected]);
    // Shown before it is there.
    assert_eq!(shown_image(&harness).annotations.len(), 1);

    show(
        &mock,
        vec![Item {
            id: 7,
            index: None,
            values: Vec::new(),
            shape: Some(added),
            ..Item::default()
        }],
    );
    steps(&mut harness);
    // The new one is selected: the arrows move it.
    harness.hover_at(at(&harness, 80.0, 40.0));
    harness.key_press(egui::Key::ArrowRight);
    steps(&mut harness);
    let moved = Change::Update {
        layer: 0,
        id: 7,
        shape: Some(rectangle(11.0, 10.0, 30.0, 20.0)),
        values: Vec::new(),
    };
    assert_eq!(edits(&mock), [moved]);

    // Dragging its inside moves it, its corner resizes it.
    let original = |harness: &mut Harness<'static, PlexureApp>| {
        // Another one first, as after the change was made and taken back.
        for x in [11.0, 10.0] {
            let shape = rectangle(x, 10.0, 30.0, 20.0);
            show(
                &mock,
                vec![Item {
                    id: 7,
                    index: None,
                    values: Vec::new(),
                    shape: Some(shape),
                    ..Item::default()
                }],
            );
            steps(harness);
        }
    };
    original(&mut harness);
    let (from, to) = (at(&harness, 25.0, 20.0), at(&harness, 35.0, 25.0));
    drag(&mut harness, from, to);
    original(&mut harness);
    let (from, to) = (at(&harness, 40.0, 30.0), at(&harness, 50.0, 45.0));
    drag(&mut harness, from, to);
    let update = |shape| Change::Update {
        layer: 0,
        id: 7,
        shape: Some(shape),
        values: Vec::new(),
    };
    assert_eq!(
        edits(&mock),
        [
            update(rectangle(20.0, 15.0, 30.0, 20.0)),
            update(rectangle(10.0, 10.0, 40.0, 35.0)),
        ]
    );

    harness.hover_at(at(&harness, 80.0, 40.0));
    harness.key_press(egui::Key::Delete);
    steps(&mut harness);
    assert_eq!(edits(&mock), [Change::Remove { layer: 0, id: 7 }]);
    // Its form is where the list's line is selected.
    harness
        .get_by_label("selection of annotation 1 of img")
        .click();
    steps(&mut harness);
    harness
        .get_by_label("removal of annotation 1 of img")
        .click();
    steps(&mut harness);
    harness.get_by_label("undo of img").click();
    steps(&mut harness);
    assert_eq!(
        edits(&mock),
        [Change::Remove { layer: 0, id: 7 }, Change::Undo]
    );

    // Panning draws nothing.
    harness.get_by_label("pan tool of img").click();
    steps(&mut harness);
    let (from, to) = (at(&harness, 60.0, 10.0), at(&harness, 70.0, 20.0));
    drag(&mut harness, from, to);
    assert_eq!(edits(&mock), []);
}

#[test]
fn points_are_clicked_and_polygons_drawn_corner_by_corner() {
    use plexure_core::Change;
    use plexure_core::annotations::NodeAnnotations;
    use plexure_core::graph::{Annotate, Metadata, Region, ShapeKind};

    let mut g = GraphBuilder::new();
    let img = g.add_node("img", None, vec![], "ndarray").unwrap();
    g.nodes[img.0].image = Some(ImageSpec::new("HxWx3", None, None).unwrap());
    let mut layer = |name: &str, shape| {
        let mut table = Metadata::new(name, Vec::new(), true);
        table.region = Some(Region {
            field: "where".into(),
            shape,
        });
        g.push_table(table)
    };
    let tables = vec![
        layer("Point", ShapeKind::Point),
        layer("Polygon", ShapeKind::Polygon),
    ];
    g.nodes[img.0].annotate = Some(Annotate { tables });
    let (mock, mut harness) = connected(g.build().unwrap());
    let run = mock.run_of(0);
    mock.update(|s| {
        let image = Some(Box::new(ImageInfo {
            source: None,
            batch: None,
            dims: Some("HxWx3".into()),
            width: 100,
            height: 50,
            ..batch_info()
        }));
        s.engine.done(
            run,
            Output {
                image,
                ..Output::default()
            },
        )
    });
    mock.0.borrow_mut().image_size = Some((100, 50));
    mock.update(|s| {
        let annotations = NodeAnnotations {
            at: Some("here".into()),
            layers: vec![Vec::new(), Vec::new()],
            ..NodeAnnotations::default()
        };
        s.annotations = [(img, annotations)].into();
    });
    steps(&mut harness);
    harness.get_by_label("show image of img").click();
    steps(&mut harness);

    let click = |harness: &mut Harness<'static, PlexureApp>, x: f32, y: f32| {
        let shown = shown_image(harness);
        let at = shown.image_rect.min + egui::vec2(x, y) * shown.image_rect.width() / 100.0;
        harness.hover_at(at);
        harness.step();
        harness.drag_at(at);
        harness.step();
        harness.drop_at(at);
        // Long enough for the next click not to be a double one.
        for _ in 0..30 {
            harness.step();
        }
    };
    let changes = |mock: &Mock| -> Vec<Change> {
        let edits = std::mem::take(&mut mock.0.borrow_mut().edits);
        edits.into_iter().map(|e| e.change).collect()
    };

    click(&mut harness, 20.0, 10.0);
    let point = Shape::Point {
        x: 20.0,
        y: 10.0,
        label: None,
        color: None,
    };
    assert_eq!(
        changes(&mock),
        [Change::Add {
            layer: 0,
            index: Some(0),
            values: Vec::new(),
            shape: Some(point)
        }]
    );

    harness.get_by_label("polygon tool of img").click();
    steps(&mut harness);
    click(&mut harness, 40.0, 10.0);
    click(&mut harness, 80.0, 10.0);
    click(&mut harness, 90.0, 20.0);
    // The last one is taken back again.
    harness.key_press(egui::Key::Backspace);
    steps(&mut harness);
    click(&mut harness, 60.0, 40.0);
    assert_eq!(changes(&mock), []);
    // The first corner closes it.
    click(&mut harness, 40.0, 10.0);
    let polygon = Shape::Polygon {
        points: vec![[40.0, 10.0], [80.0, 10.0], [60.0, 40.0]],
        label: None,
        color: None,
    };
    assert_eq!(
        changes(&mock),
        [Change::Add {
            layer: 1,
            index: Some(0),
            values: Vec::new(),
            shape: Some(polygon)
        }]
    );
    harness.get_by_label("point tool of img");
}

#[test]
fn annotations_of_models_have_widgets_for_their_fields() {
    use plexure_core::annotations::{Item, NodeAnnotations};
    use plexure_core::graph::{Annotate, LayerField, Metadata, Region, ShapeKind};
    use plexure_core::{Change, Choices};

    let mut g = GraphBuilder::new();
    let img = g.add_node("img", None, vec![], "ndarray").unwrap();
    g.nodes[img.0].image = Some(ImageSpec::new("HxWx3", None, None).unwrap());
    let field = |name: &str, ty: &str, choices: Option<&[&str]>, default: &str| LayerField {
        name: name.into(),
        ty: ty.into(),
        choices: choices.map(|c| Choices {
            options: c.iter().map(|&o| o.to_owned()).collect(),
            multiple: false,
        }),
        default: default.into(),
    };
    let mut table = Metadata::new("Defect", Vec::new(), true);
    table.region = Some(Region {
        field: "where".into(),
        shape: ShapeKind::Point,
    });
    table.fields = vec![
        field("verdict", "Verdict", Some(&["GOOD", "BAD"]), "GOOD"),
        field("seen", "bool", None, "false"),
    ];
    let table = g.push_table(table);
    g.nodes[img.0].annotate = Some(Annotate {
        tables: vec![table],
    });
    let (mock, mut harness) = connected(g.build().unwrap());
    let run = mock.run_of(0);
    mock.update(|s| {
        let image = Some(Box::new(ImageInfo {
            source: None,
            batch: None,
            dims: Some("HxWx3".into()),
            ..batch_info()
        }));
        s.engine.done(
            run,
            Output {
                image,
                ..Output::default()
            },
        )
    });
    let shape = Shape::Point {
        x: 1.0,
        y: 1.0,
        label: None,
        color: None,
    };
    mock.update(|s| {
        let item = Item {
            id: 3,
            index: None,
            shape: Some(shape.clone()),
            values: vec!["BAD".into(), "false".into()],
            ..Item::default()
        };
        let annotations = NodeAnnotations {
            at: Some("here".into()),
            layers: vec![vec![item]],
            ..NodeAnnotations::default()
        };
        s.annotations = [(img, annotations)].into();
    });
    steps(&mut harness);
    harness.get_by_label("show image of img").click();
    steps(&mut harness);

    // Without a label, the first choice is shown.
    harness.get_by_label("new verdict of img");
    // Selecting a record shows its form where the one for a new one was.
    harness
        .get_by_label("selection of annotation 1 of img")
        .click();
    steps(&mut harness);
    assert!(harness.query_by_label("new verdict of img").is_none());
    harness.get_by_label("seen of annotation 1 of img").click();
    steps(&mut harness);
    let changes: Vec<Change> = std::mem::take(&mut mock.0.borrow_mut().edits)
        .into_iter()
        .map(|e| e.change)
        .collect();
    assert_eq!(
        changes,
        [Change::Update {
            layer: 0,
            id: 3,
            shape: Some(shape),
            values: vec!["BAD".into(), "true".into()],
        }]
    );
}

/// An app showing the annotated image of a node `img` whose tables are the
/// first of `tables` (each made with `table`), with an overlay node `boxes` if
/// asked, and a function which says what the session says of its records.
fn annotated(
    tables: Vec<plexure_core::graph::Metadata>,
    overlay: bool,
) -> (Mock, Harness<'static, PlexureApp>, NodeId) {
    use plexure_core::graph::Annotate;
    let mut g = GraphBuilder::new();
    let boxes = overlay.then(|| g.add_node("boxes", None, vec![], "list").unwrap());
    let img = g.add_node("img", None, vec![], "ndarray").unwrap();
    g.nodes[img.0].image = Some(ImageSpec::new("HxWx3", None, None).unwrap());
    g.nodes[img.0].overlays = boxes.into_iter().collect();
    let tables = tables.into_iter().map(|t| g.push_table(t)).collect();
    g.nodes[img.0].annotate = Some(Annotate { tables });
    let (mock, harness) = connected(g.build().unwrap());
    let requests = mock.0.borrow_mut().engine.take_requests();
    let run_of = |node: usize| {
        requests.iter().find_map(|r| match r {
            Request::Run { run, node: n, .. } if *n == node => Some(*run),
            _ => None,
        })
    };
    let run = run_of(img.0).expect("the image is computed");
    mock.update(|s| {
        let image = Some(Box::new(ImageInfo {
            source: None,
            batch: None,
            dims: Some("HxWx3".into()),
            width: 100,
            height: 50,
            ..batch_info()
        }));
        s.engine.done(
            run,
            Output {
                image,
                ..Output::default()
            },
        )
    });
    if let Some(boxes) = boxes.and_then(|b| run_of(b.0)) {
        mock.update(|s| s.engine.done(boxes, Output::default()));
    }
    mock.0.borrow_mut().image_size = Some((100, 50));
    (mock, harness, img)
}

fn rectangles_table(name: &str, many: bool) -> plexure_core::graph::Metadata {
    use plexure_core::graph::{Metadata, Region, ShapeKind};
    let mut table = Metadata::new(name, Vec::new(), many);
    table.region = Some(Region {
        field: "area".into(),
        shape: ShapeKind::Rectangle,
    });
    table
}

fn taken_edits(mock: &Mock) -> Vec<plexure_core::Change> {
    let edits = std::mem::take(&mut mock.0.borrow_mut().edits);
    edits.into_iter().map(|e| e.change).collect()
}

#[test]
fn what_is_not_saved_is_marked_and_saved_or_dropped_by_the_user() {
    use plexure_core::Change;
    use plexure_core::annotations::{Item, NodeAnnotations};

    let (mock, mut harness, img) = annotated(vec![rectangles_table("Box", true)], false);
    let rectangle = Shape::Rectangle {
        x: 1.0,
        y: 1.0,
        w: 4.0,
        h: 3.0,
        label: None,
        color: None,
    };
    let show = |mock: &Mock, unsaved: usize| {
        let item = Item {
            id: if unsaved > 0 { -1 } else { 4 },
            index: None,
            shape: Some(rectangle.clone()),
            values: Vec::new(),
            state: if unsaved > 0 {
                ItemState::New
            } else {
                ItemState::Saved
            },
            ..Item::default()
        };
        let annotations = NodeAnnotations {
            at: Some("here".into()),
            layers: vec![vec![item]],
            unsaved: vec![unsaved],
            unusable: vec![None],
            ..NodeAnnotations::default()
        };
        mock.update(|s| s.annotations = [(img, annotations)].into());
    };
    show(&mock, 0);
    steps(&mut harness);
    harness.get_by_label("show image of img").click();
    steps(&mut harness);
    // Nothing to save.
    assert!(disabled(&harness, "save of img"));
    assert!(disabled(&harness, "revert of img"));
    assert!(harness.query_by_label("unsaved of img").is_none());

    show(&mock, 2);
    steps(&mut harness);
    assert!(!disabled(&harness, "save of img"));
    assert!(!disabled(&harness, "revert of img"));
    harness.get_by_label("unsaved of img");
    harness.get_by_label("save of img").click();
    steps(&mut harness);
    harness.get_by_label("revert of img").click();
    steps(&mut harness);
    assert_eq!(taken_edits(&mock), [Change::Save, Change::Revert]);

    // Also with the keyboard, over the image.
    let shown = shown_image(&harness);
    harness.hover_at(shown.image_rect.center());
    steps(&mut harness);
    harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::S);
    steps(&mut harness);
    assert_eq!(taken_edits(&mock), [Change::Save]);

    // Without values for the parameters nothing can be drawn, but it can be saved.
    let annotations = NodeAnnotations {
        at: None,
        problem: Some("editing needs values for the parameters".into()),
        layers: vec![Vec::new()],
        unsaved: vec![1],
        unusable: vec![Some("editing needs values for the parameters".into())],
        ..NodeAnnotations::default()
    };
    mock.update(|s| s.annotations = [(img, annotations)].into());
    steps(&mut harness);
    harness.get_by_label("save of img").click();
    steps(&mut harness);
    assert_eq!(taken_edits(&mock), [Change::Save]);
    let edit = mock.0.borrow().edits.len();
    assert_eq!(edit, 0);
}

#[test]
fn a_table_which_cannot_be_used_says_why_and_is_not_edited() {
    use plexure_core::annotations::NodeAnnotations;

    let (mock, mut harness, img) = annotated(vec![rectangles_table("Box", true)], false);
    let why = "the records in the database were made for another model (added: kind)";
    let annotations = NodeAnnotations {
        at: Some("here".into()),
        layers: vec![Vec::new()],
        unsaved: vec![0],
        unusable: vec![Some(why.into())],
        ..NodeAnnotations::default()
    };
    mock.update(|s| s.annotations = [(img, annotations)].into());
    steps(&mut harness);
    harness.get_by_label("show image of img").click();
    steps(&mut harness);
    harness.get_by_label_contains("Box: cannot be used: the records in the database");
    // Nothing is drawn on it, and no list of records is there.
    let shown = shown_image(&harness);
    let (from, to) = (
        shown.image_rect.min + egui::vec2(5.0, 5.0),
        shown.image_rect.center(),
    );
    harness.drag_at(from);
    harness.step();
    harness.hover_at(to);
    harness.step();
    harness.drop_at(to);
    steps(&mut harness);
    assert_eq!(taken_edits(&mock), []);
    assert!(harness.query_by_label("add box of img").is_none());
}

#[test]
fn what_is_drawn_on_the_image_can_be_selected_and_copied_into_records() {
    use plexure_core::Change;
    use plexure_core::annotations::{Item, NodeAnnotations};

    let (mock, mut harness, img) = annotated(vec![rectangles_table("Box", true)], true);
    let annotations = NodeAnnotations {
        at: Some("here".into()),
        layers: vec![Vec::new()],
        unsaved: vec![0],
        unusable: vec![None],
        ..NodeAnnotations::default()
    };
    mock.update(|s| s.annotations = [(img, annotations.clone())].into());
    steps(&mut harness);
    harness.get_by_label("show image of img").click();
    steps(&mut harness);
    steps(&mut harness);
    // What the overlay draws is listed, and a form for a new record is shown.
    harness.get_by_label_contains("Overlays (1)");
    harness.get_by_label("new label of img");
    assert!(harness.query_by_label("copy overlay 1 of img").is_none());
    // Selecting it takes the place of that form.
    harness.get_by_label("overlay 1 of img").click();
    steps(&mut harness);
    assert!(harness.query_by_label("new label of img").is_none());
    harness.get_by_label("copy overlay 1 of img").click();
    steps(&mut harness);
    let taken = Shape::Rectangle {
        x: 0.0,
        y: 0.0,
        w: 2.0,
        h: 1.0,
        label: Some("box".into()),
        color: None,
    };
    let add = Change::Add {
        layer: 0,
        index: Some(0),
        shape: Some(taken.clone()),
        values: Vec::new(),
    };
    assert_eq!(taken_edits(&mock), std::slice::from_ref(&add));

    // Once there is a record of it, the overlay is still there, and drawn.
    let record = Item {
        id: -1,
        index: None,
        shape: Some(taken),
        values: Vec::new(),
        state: ItemState::New,
        ..Item::default()
    };
    let annotations = NodeAnnotations {
        layers: vec![vec![record]],
        unsaved: vec![1],
        ..annotations
    };
    mock.update(|s| s.annotations = [(img, annotations)].into());
    steps(&mut harness);
    harness.get_by_label("overlay 1 of img");
    assert_eq!(shown_image(&harness).shapes.len(), 1);
    assert_eq!(shown_image(&harness).annotations.len(), 1);
    // Either an overlay or a record is selected, not both.
    harness
        .get_by_label("selection of annotation 1 of img")
        .click();
    steps(&mut harness);
    assert!(harness.query_by_label("copy overlay 1 of img").is_none());
    harness.get_by_label("removal of annotation 1 of img");
    harness.get_by_label("overlay 1 of img").click();
    steps(&mut harness);
    assert!(
        harness
            .query_by_label("removal of annotation 1 of img")
            .is_none()
    );
    harness.get_by_label("copy overlay 1 of img");
}

#[test]
fn annotations_and_the_sidebar_can_be_hidden() {
    use plexure_core::annotations::{Item, NodeAnnotations};

    let (mock, mut harness, img) = annotated(vec![rectangles_table("Box", true)], true);
    let rectangle = Shape::Rectangle {
        x: 1.0,
        y: 1.0,
        w: 4.0,
        h: 3.0,
        label: None,
        color: None,
    };
    let annotations = NodeAnnotations {
        at: Some("here".into()),
        layers: vec![vec![Item {
            id: 4,
            shape: Some(rectangle),
            ..Item::default()
        }]],
        unsaved: vec![0],
        unusable: vec![None],
        ..NodeAnnotations::default()
    };
    mock.update(|s| s.annotations = [(img, annotations)].into());
    steps(&mut harness);
    harness.get_by_label("show image of img").click();
    steps(&mut harness);
    steps(&mut harness);
    assert_eq!(shown_image(&harness).annotations.len(), 1);
    harness.get_by_label("overlay 1 of img");

    harness.get_by_label("annotations of img").click();
    steps(&mut harness);
    // The records are not on the image, the overlays and the list still are.
    assert!(shown_image(&harness).annotations.is_empty());
    assert_eq!(shown_image(&harness).shapes.len(), 1);
    harness.get_by_label("overlay 1 of img");

    harness.get_by_label("sidebar of img").click();
    steps(&mut harness);
    assert!(harness.query_by_label("overlay 1 of img").is_none());
    assert!(
        harness
            .query_by_label("selection of annotation 1 of img")
            .is_none()
    );
    harness.get_by_label("sidebar of img").click();
    harness.get_by_label("annotations of img").click();
    steps(&mut harness);
    assert_eq!(shown_image(&harness).annotations.len(), 1);
    harness.get_by_label("selection of annotation 1 of img");
}

#[test]
fn an_overlay_is_only_copied_into_a_table_of_its_own_kind() {
    use plexure_core::annotations::NodeAnnotations;
    use plexure_core::graph::{Metadata, Region, ShapeKind};

    let mut points = Metadata::new("Spot", Vec::new(), true);
    points.region = Some(Region {
        field: "at".into(),
        shape: ShapeKind::Point,
    });
    let (mock, mut harness, img) = annotated(vec![points], true);
    let annotations = NodeAnnotations {
        at: Some("here".into()),
        layers: vec![Vec::new()],
        unsaved: vec![0],
        unusable: vec![None],
        ..NodeAnnotations::default()
    };
    mock.update(|s| s.annotations = [(img, annotations)].into());
    steps(&mut harness);
    harness.get_by_label("show image of img").click();
    steps(&mut harness);
    steps(&mut harness);
    // The overlay is a rectangle, and the table has points.
    harness.get_by_label("overlay 1 of img").click();
    steps(&mut harness);
    assert!(disabled(&harness, "copy overlay 1 of img"));
    assert!(taken_edits(&mock).is_empty());
}

#[test]
fn changes_are_listed_and_drawn_where_they_are_until_they_are_saved() {
    use plexure_core::annotations::{Item, NodeAnnotations};

    let (mock, mut harness, img) = annotated(vec![rectangles_table("Box", true)], false);
    let rectangle = |x: f64| Shape::Rectangle {
        x,
        y: 1.0,
        w: 4.0,
        h: 3.0,
        label: None,
        color: None,
    };
    let item = |id, x, state, text: Option<&str>| Item {
        id,
        shape: Some(rectangle(x)),
        state,
        was: (state == ItemState::Changed).then(|| rectangle(x + 10.0)),
        text: text.map(str::to_owned),
        ..Item::default()
    };
    let annotations = NodeAnnotations {
        at: Some("here".into()),
        layers: vec![vec![
            item(1, 1.0, ItemState::Saved, Some("Box(part 1)")),
            item(2, 2.0, ItemState::Changed, Some("Box(part 2)")),
            item(-1, 3.0, ItemState::New, None),
            item(4, 4.0, ItemState::Deleted, Some("Box(part 4)")),
        ]],
        unsaved: vec![3],
        unusable: vec![None],
        ..NodeAnnotations::default()
    };
    mock.update(|s| s.annotations = [(img, annotations)].into());
    steps(&mut harness);
    harness.get_by_label("show image of img").click();
    steps(&mut harness);
    for number in 1..=4 {
        harness.get_by_label(&format!("selection of annotation {number} of img"));
    }
    // A removed one is selected to be looked at, not edited.
    harness
        .get_by_label("selection of annotation 4 of img")
        .click();
    steps(&mut harness);
    harness.get_by_label_contains("Removed: it is deleted when you save");
    assert!(
        harness
            .query_by_label("removal of annotation 4 of img")
            .is_none()
    );
    // All of them are on the image, and so is where the changed one was.
    assert_eq!(shown_image(&harness).annotations.len(), 4);
}

#[test]
fn a_table_without_a_shape_has_records_made_in_a_list_and_one_has_a_form() {
    use plexure_core::Change;
    use plexure_core::annotations::{Item, NodeAnnotations};
    use plexure_core::graph::{LayerField, Metadata};

    let field = LayerField {
        name: "remark".into(),
        ty: "str".into(),
        choices: None,
        default: "none".into(),
    };
    let mut once = Metadata::new("Label", Vec::new(), false);
    once.fields = vec![field.clone()];
    let mut many = Metadata::new("Note", Vec::new(), true);
    many.fields = vec![field];
    let (mock, mut harness, img) = annotated(vec![once, many], false);
    let show = |mock: &Mock, label: Vec<Item>, notes: Vec<Item>| {
        let annotations = NodeAnnotations {
            at: Some("here".into()),
            layers: vec![label, notes],
            unsaved: vec![0, 0],
            unusable: vec![None, None],
            ..NodeAnnotations::default()
        };
        mock.update(|s| s.annotations = [(img, annotations)].into());
    };
    show(&mock, Vec::new(), Vec::new());
    steps(&mut harness);
    harness.get_by_label("show image of img").click();
    steps(&mut harness);
    // No shape: nothing to draw or pan.
    assert!(harness.query_by_label("pan tool of img").is_none());
    harness.get_by_label("add label of img").click();
    steps(&mut harness);
    let add = Change::Add {
        layer: 0,
        index: Some(0),
        shape: None,
        values: vec!["none".into()],
    };
    assert_eq!(taken_edits(&mock), [add]);

    // With a record, no other is added to that table: it is changed.
    let record = |id| Item {
        id,
        index: None,
        shape: None,
        values: vec!["fine".into()],
        ..Item::default()
    };
    show(&mock, vec![record(3)], Vec::new());
    steps(&mut harness);
    assert!(harness.query_by_label("add label of img").is_none());
    // Its form is shown once it is selected.
    harness
        .get_by_label("selection of annotation 1 of img")
        .click();
    steps(&mut harness);
    harness.get_by_label("removal of annotation 1 of img");
    harness.get_by_label("remark of annotation 1 of img");

    // The records of the other are a list.
    harness.get_by_label("note tool of img").click();
    steps(&mut harness);
    harness.get_by_label("add note of img").click();
    steps(&mut harness);
    show(&mock, vec![record(3)], vec![record(5)]);
    steps(&mut harness);
    // The new record is selected, to be corrected; the tool is for another.
    harness.get_by_label("remark of annotation 1 of img");
    harness.get_by_label("note tool of img").click();
    steps(&mut harness);
    harness.get_by_label("add note of img").click();
    steps(&mut harness);
    let added: Vec<_> = taken_edits(&mock);
    assert_eq!(added.len(), 2);
    assert!(added.iter().all(|c| matches!(
        c,
        Change::Add {
            layer: 1,
            shape: None,
            ..
        }
    )));
}

fn disabled(harness: &Harness<'static, PlexureApp>, label: &str) -> bool {
    harness.get_by_label(label).accesskit_node().is_disabled()
}

fn shown_image(harness: &Harness<'static, PlexureApp>) -> ShownImage {
    harness.state().shown_images().remove(0)
}

#[test]
fn batches_are_stepped_through_fetching_one_image_at_a_time() {
    let (mock, mut harness) = with_open_image();
    let indices = |mock: &Mock| -> Vec<u64> {
        let state = mock.0.borrow();
        state.image_queries.iter().map(|q| q.index).collect()
    };
    harness.get_by_label("4 × 2 pixels · RGB · uint8 · values 0 to 255");
    assert_eq!(indices(&mock), [0]);
    assert!(disabled(&harness, "previous image of img"));

    harness.get_by_label("next image of img").click();
    steps(&mut harness);
    harness.get_by_label("next image of img").click();
    steps(&mut harness);
    harness.get_by_label("previous image of img").click();
    steps(&mut harness);
    assert_eq!(indices(&mock), [0, 1, 2, 1]);
    assert_eq!(shown_image(&harness).index, 1);

    // Typing an index; one beyond the batch is clamped.
    harness.get_by_label("image index of img").click();
    steps(&mut harness);
    harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    harness.event(egui::Event::Text("40".into()));
    steps(&mut harness);
    harness.key_press(egui::Key::Enter);
    steps(&mut harness);
    assert_eq!(indices(&mock), [0, 1, 2, 1, 4]);
    assert!(disabled(&harness, "next image of img"));
}

#[test]
fn hovering_a_pixel_shows_its_index_and_exact_values() {
    let (_, mut harness) = with_open_image();
    harness.get_by_label("next image of img").click();
    steps(&mut harness);
    let shown = shown_image(&harness);
    assert_eq!(shown.size, [4, 2]);
    let scale = shown.image_rect.width() / 4.0;
    // The middle of the pixel at x 2, y 1.
    harness.hover_at(shown.image_rect.min + egui::vec2(2.5, 1.5) * scale);
    steps(&mut harness);
    let expected = "x 2, y 1 · index [1, 1, 2, :]\nR: 60   G: 1   B: 255";
    assert_eq!(shown_image(&harness).hover.as_deref(), Some(expected));
    harness.get_by_label(expected);

    // Outside the image there is nothing to tell.
    harness.hover_at(egui::pos2(1.0, 1.0));
    steps(&mut harness);
    assert_eq!(shown_image(&harness).hover, None);
}

#[test]
fn documents_have_the_whole_window_with_the_button_or_the_f_key() {
    let (_, mut harness) = with_open_image();
    let shown = shown_image(&harness);
    harness.get_by_label("Help");
    // The key, with the pointer over the document.
    harness.hover_at(shown.view.center());
    steps(&mut harness);
    harness.key_press(egui::Key::F);
    steps(&mut harness);
    assert!(harness.query_by_label("Help").is_none());
    assert!(harness.query_by_label("Graph").is_none());
    let full = shown_image(&harness);
    assert!(full.view.width() > shown.view.width());
    // The button, which is not there without the pointer.
    harness.get_by_label("🗕").click();
    steps(&mut harness);
    harness.get_by_label("Help");
    // Escape ends it too.
    harness.hover_at(shown_image(&harness).view.center());
    steps(&mut harness);
    harness.get_by_label("⛶").click();
    steps(&mut harness);
    assert!(harness.query_by_label("Help").is_none());
    harness.key_press(egui::Key::Escape);
    steps(&mut harness);
    harness.get_by_label("Help");
}

#[test]
fn the_pixel_tooltip_can_be_turned_off_for_all_images() {
    let (_, mut harness) = with_open_image();
    let shown = shown_image(&harness);
    harness.hover_at(shown.image_rect.center());
    steps(&mut harness);
    assert!(shown_image(&harness).hover.is_some());
    harness.get_by_label_contains("index [");
    harness.get_by_label("pixel tooltip of img").click();
    steps(&mut harness);
    assert!(harness.state().hide_pixel_tooltip);
    harness.hover_at(shown_image(&harness).image_rect.center());
    steps(&mut harness);
    assert!(harness.query_by_label_contains("index [").is_none());
}

#[test]
fn images_can_be_zoomed_panned_and_fitted_again() {
    let (_, mut harness) = with_open_image();
    let fitted = shown_image(&harness);
    assert!(fitted.view.expand(0.5).contains_rect(fitted.image_rect));

    // Zooming keeps the point under the pointer where it is.
    let pointer = fitted.image_rect.center() + egui::vec2(40.0, 10.0);
    let point = |s: &ShownImage| (pointer - s.image_rect.min) / s.image_rect.width();
    harness.hover_at(pointer);
    harness.event(egui::Event::Zoom(2.0));
    steps(&mut harness);
    let zoomed = shown_image(&harness);
    assert!((zoomed.image_rect.width() - 2.0 * fitted.image_rect.width()).abs() < 0.1);
    assert!((point(&zoomed) - point(&fitted)).length() < 0.001);

    let from = zoomed.view.center();
    harness.drag_at(from);
    harness.step();
    harness.hover_at(from + egui::vec2(30.0, 20.0));
    harness.step();
    harness.drop_at(from + egui::vec2(30.0, 20.0));
    steps(&mut harness);
    let panned = shown_image(&harness);
    let moved = panned.image_rect.min - zoomed.image_rect.min;
    assert!((moved - egui::vec2(30.0, 20.0)).length() < 1.0, "{moved:?}");

    harness.get_by_label("Fit").click();
    steps(&mut harness);
    assert_eq!(shown_image(&harness).image_rect, fitted.image_rect);
}

#[test]
fn arrays_that_cannot_be_shown_as_images_say_why() {
    let (_, harness) = with_image(Output {
        text: "[1 2 3]".into(),
        ty: "ndarray".into(),
        image_error: Some("ValueError: wrong shape".into()),
        ..Output::default()
    });
    harness.get_by_label("[1 2 3]");
    assert!(harness.query_by_label("show image of img").is_none());
    let mut harness = harness;
    open_details(&mut harness, "img, with warnings");
    harness.get_by_label_contains("Cannot show this as an image: ValueError: wrong shape");
}

#[test]
fn text_which_does_not_fit_can_be_opened_in_a_tab() {
    let mut g = GraphBuilder::new();
    for name in ["short", "long", "lines"] {
        g.add_node(name, None, vec![], "str").unwrap();
    }
    let long = "a long text ".repeat(30);
    let (mock, mut harness) = connected(g.build().unwrap());
    let requests = mock.0.borrow_mut().engine.take_requests();
    mock.update(|s| {
        for request in requests {
            let Request::Run { run, node, .. } = request else {
                continue;
            };
            let output = Output {
                text: ["brief", &long, "first\nsecond"][node].into(),
                ty: "str".into(),
                ..Output::default()
            };
            s.engine.done(run, output);
        }
    });
    steps(&mut harness);
    assert!(harness.query_by_label("show text of short").is_none());
    harness.get_by_label("show text of lines");

    // The buttons are right of the values, however long these are.
    let rect =
        |harness: &Harness<'static, PlexureApp>, label: &str| harness.get_by_label(label).rect();
    let open = rect(&harness, "show text of long");
    let menu = rect(&harness, "details of long");
    assert!(open.right() <= menu.left());
    assert_eq!(menu.left(), rect(&harness, "details of short").left());
    assert!(menu.right() <= 1200.0);

    harness.get_by_label("show text of lines").click();
    steps(&mut harness);
    assert!(has_tab(&harness, &format!("{} lines", icons::OPEN)));
    harness.get_by_label("first\nsecond");
}

/// Opens the menu of a node in the output table; `of` is its name, followed by
/// ", with warnings" if it has any.
fn open_details(harness: &mut Harness<'static, PlexureApp>, of: &str) {
    harness.get_by_label(&format!("details of {of}")).click();
    harness.run_steps(3);
}

/// Ticks or unticks an entry of the "View" menu.
/// The bottom area, where the Jobs and Database panels open, is a fifth of the window (see
/// `BOTTOM_HEIGHT`): a window this tall gives them room for their editors and rows.
fn tall_window(harness: &mut Harness<'static, PlexureApp>) {
    harness.set_size(egui::vec2(1200.0, 3200.0));
}

fn toggle_view(harness: &mut Harness<'static, PlexureApp>, entry: &str) {
    harness.get_by_label("View").click();
    steps(harness);
    harness.get_by_role_and_label(Role::CheckBox, entry).click();
    steps(harness);
}

/// A session without a file, offering `top.py` and `sub/inner.py`.
fn browsing() -> (Mock, Harness<'static, PlexureApp>) {
    let mock = Mock::new(GraphBuilder::new().build().unwrap());
    let entry = |name: &str, is_dir| Entry {
        name: name.into(),
        is_dir,
    };
    mock.update(|s| {
        s.root = Some("/project".into());
        s.dirs.insert(
            String::new(),
            vec![entry("sub", true), entry("top.py", false)],
        );
        s.dirs.insert("sub".into(), vec![entry("inner.py", false)]);
    });
    let app = PlexureApp::from_snapshot(mock.snapshot()).with_backend(mock.clone());
    (mock, harness(app))
}

#[test]
fn without_a_file_the_browser_is_open_and_a_file_can_be_chosen() {
    let (mock, mut harness) = browsing();
    steps(&mut harness);
    assert!(has(&harness, "No file loaded"));
    harness.get_by_label("/project");
    // Only the root is listed so far.
    assert_eq!(mock.calls(), ["list \"\""]);
    assert!(!has(&harness, "open sub/inner.py"));

    harness.get_by_label("sub/").click();
    steps(&mut harness);
    assert_eq!(mock.calls()[1], "list \"sub\"");
    harness.get_by_label("open sub/inner.py").click();
    steps(&mut harness);
    assert_eq!(mock.calls()[2], "open sub/inner.py");
    // The browser stays; the toolbar names the file.
    harness.get_by_label("open top.py");
    harness.get_by_label("sub/inner.py");

    // Closing and reopening lists anew, with the way to the file opened.
    toggle_view(&mut harness, "File browser");
    assert!(!has(&harness, "open top.py"));
    toggle_view(&mut harness, "File browser");
    harness.get_by_label("open sub/inner.py");
    harness.get_by_label("open top.py");
    assert_eq!(mock.calls()[3..], ["list \"\"", "list \"sub\""]);
}

/// Opens the entry `label` of the picker: selected by a click, opened by Enter.
fn open_entry<S>(harness: &mut Harness<'static, S>, label: &str) {
    harness.get_by_label(label).click();
    steps_of(harness);
    harness.key_press(egui::Key::Enter);
    steps_of(harness);
}

#[test]
fn the_root_can_be_changed_and_is_remembered() {
    let memory = Memory::default();
    let (mock, _) = browsing();
    mock.update(|s| s.can_change_root = true);
    let mut harness = started(&mock, &memory);
    let change = |harness: &mut Harness<'static, PlexureApp>| {
        harness.get_by_label("Change root folder").click();
        steps(harness);
    };
    change(&mut harness);
    // Browsing to a folder in it.
    open_entry(&mut harness, "pick a/");
    harness.get_by_label("Pick folder").click();
    steps(&mut harness);
    assert!(mock.calls().contains(&"root /project/a".to_owned()));
    assert!(!has(&harness, "Pick folder"));
    // The browser shows it, listed anew.
    harness.get_by_label("/project/a");
    assert_eq!(harness.state().recent_roots(), ["/project/a", "/project"]);
    drop(harness);

    // After a restart the history is still there.
    let mut harness = started(&mock, &memory);
    change(&mut harness);
    harness.get_by_label("Recent");
    harness
        .get_by_label("remove /project from the history")
        .click();
    steps(&mut harness);
    assert_eq!(harness.state().recent_roots(), ["/project/a"]);
    assert!(!has(&harness, "remove /project/a from the history"));
}

#[test]
fn the_history_of_roots_leads_back() {
    let (mock, _) = browsing();
    mock.update(|s| s.can_change_root = true);
    let mut harness = started(&mock, &Memory::default());
    mock.update(|s| s.root = Some("/other".into()));
    steps(&mut harness);
    harness.get_by_label("Change root folder").click();
    steps(&mut harness);
    harness.get_by_label("/project").click();
    steps(&mut harness);
    harness.get_by_label("folder project");
    harness.get_by_label("Pick folder").click();
    steps(&mut harness);
    assert!(mock.calls().contains(&"root /project".to_owned()));
}

#[test]
fn the_root_cannot_always_be_changed() {
    let (_, mut harness) = browsing();
    steps(&mut harness);
    assert!(!has(&harness, "Change root folder"));
}

#[test]
fn files_show_their_docstring_on_hover() {
    let (mock, mut harness) = browsing();
    mock.update(|s| {
        let doc = "What **top** does.".to_owned();
        s.file_docs.insert("top.py".into(), doc);
    });
    steps(&mut harness);
    harness.get_by_label("open top.py").hover();
    harness.run_steps(60);
    harness.get_by_label_contains("What");
    assert_eq!(mock.0.borrow().docs_asked, ["top.py"]);
}

#[test]
fn names_show_their_documentation_on_hover_and_long_ones_in_a_window() {
    let mut g = GraphBuilder::new();
    let long = format!(
        "First part.\n\nMore to know.\n\n{}\nThe very end.",
        "More.\n\n".repeat(30)
    );
    g.add_node("long", Some(long), vec![], "int").unwrap();
    g.add_node(
        "brief",
        Some("Brief.\n\nBriefly said.".into()),
        vec![],
        "int",
    )
    .unwrap();
    let p = g.add_parameter("int", Some("count".into()));
    g.parameters[p.0].limits = Limits {
        description: Some("How many.".into()),
        ..Limits::default()
    };
    let x = input("x", "int", Binding::Parameter { parameter: p });
    g.add_node("uses", None, vec![x], "int").unwrap();
    let (_, mut harness) = connected(g.build().unwrap());

    harness.get_by_role_and_label(Role::Button, "count").hover();
    harness.run_steps(60);
    harness.get_by_label("How many.");
    assert!(harness.query_all_by_label("int").next().is_some());

    harness.get_by_role_and_label(Role::Button, "brief").hover();
    harness.run_steps(60);
    harness.get_by_label("Briefly said.");
    assert!(!has(&harness, "Read more…"));

    harness.get_by_role_and_label(Role::Button, "long").hover();
    harness.run_steps(60);
    harness.get_by_label("More to know.");
    assert!(!has(&harness, "The very end."));
    // Over to the button, which the tooltip stays open for.
    harness.get_by_label("Read more…").hover();
    steps(&mut harness);
    harness.get_by_label("Read more…").click();
    steps(&mut harness);
    harness.get_by_label("The very end.");
    harness.get_by_label("Close").click();
    steps(&mut harness);
    assert!(!has(&harness, "The very end."));
}

#[test]
fn files_with_a_session_can_be_shut_down() {
    let (mock, mut harness) = browsing();
    mock.update(|s| {
        s.sessions = ["top.py", "/elsewhere/model.py"]
            .map(|file| plexure_core::OpenSession {
                file: file.into(),
                graph_version: 1,
            })
            .into();
        s.stats.sessions = vec![plexure_core::SessionMemory {
            workers: Vec::new(),
            file: "top.py".into(),
            python: Some(85 << 20),
            pyodide: Some(12 << 20),
        }];
    });
    steps(&mut harness);
    // In front of its name.
    let name = harness.get_by_label("open top.py").rect();
    let button = harness.get_by_label("shut down top.py").rect();
    assert!(button.right() <= name.left(), "{name:?} {button:?}");
    assert!(!has(&harness, "shut down sub/inner.py"));

    harness.get_by_label("shut down top.py").hover();
    harness.run_steps(40);
    harness.get_by_label("Python session: 85 MB");
    harness.get_by_label("Pyodide worker of this tab: 12 MB");

    harness.get_by_label("shut down top.py").click();
    steps(&mut harness);
    assert!(!has(&harness, "shut down top.py"));
    // Also of a file which is not below the root.
    harness.get_by_label("Running outside this folder");
    harness
        .get_by_label("shut down /elsewhere/model.py")
        .click();
    steps(&mut harness);
    let calls = mock.calls();
    assert_eq!(
        calls[calls.len() - 2..],
        ["shutdown top.py", "shutdown /elsewhere/model.py"]
    );
}

#[test]
fn the_shutdown_button_is_in_front_of_the_name_and_names_line_up() {
    let (mock, mut harness) = browsing();
    // A file of the root without a session, to compare with the one having one.
    mock.update(|s| {
        s.dirs.get_mut("").unwrap().push(plexure_core::Entry {
            name: "plain.py".into(),
            is_dir: false,
        });
        s.sessions = vec![plexure_core::OpenSession {
            file: "top.py".into(),
            graph_version: 1,
        }];
    });
    harness.get_by_label("Refresh").click();
    steps(&mut harness);
    let name = harness.get_by_label("open top.py").rect();
    let button = harness.get_by_label("shut down top.py").rect();
    assert!(button.right() <= name.left(), "{name:?} {button:?}");
    // Without a session the name starts at the same x, after an empty slot.
    let plain = harness.get_by_label("open plain.py").rect();
    assert_eq!(plain.left(), name.left());
    assert!(!has(&harness, "shut down plain.py"));

    harness.get_by_label("shut down top.py").click();
    steps(&mut harness);
    let calls = mock.calls();
    assert_eq!(calls.last().map(String::as_str), Some("shutdown top.py"));
}

#[test]
fn only_the_files_with_nodes_can_be_listed() {
    let memory = Memory::default();
    let (mock, _) = browsing();
    mock.update(|s| s.node_files = vec!["sub/inner.py".into()]);
    let mut harness = started(&mock, &memory);
    harness.get_by_label("open top.py");
    assert!(!mock.calls().contains(&"search".to_owned()));

    harness.get_by_label("Modules").click();
    steps(&mut harness);
    assert!(!has(&harness, "open top.py"));
    harness.get_by_label("open sub/inner.py").click();
    steps(&mut harness);
    assert!(mock.calls().contains(&"open sub/inner.py".to_owned()));

    // Refreshing searches again.
    mock.update(|s| s.node_files.clear());
    harness.get_by_label("Refresh").click();
    steps(&mut harness);
    assert!(has(&harness, "no files with Plexure nodes"));
    // A file with a session stays, so that it can be shut down.
    mock.update(|s| {
        s.sessions = vec![plexure_core::OpenSession {
            file: "top.py".into(),
            graph_version: 1,
        }];
    });
    steps(&mut harness);
    harness.get_by_label("shut down top.py");
    drop(harness);

    // The choice is remembered.
    let mut harness = started(&mock, &memory);
    steps(&mut harness);
    assert!(has(&harness, "no files with Plexure nodes") || has(&harness, "open top.py"));
    harness.get_by_label("Files").click();
    steps(&mut harness);
    harness.get_by_label("sub/");
}

#[test]
fn modules_are_grouped_by_directory_under_headings_which_fold() {
    let memory = Memory::default();
    let (mock, _) = browsing();
    mock.update(|s| {
        s.node_files = vec!["sub/inner.py".into(), "top.py".into(), "sub/a.py".into()];
    });
    let mut harness = started(&mock, &memory);
    harness.get_by_label("Modules").click();
    steps(&mut harness);
    // In the order they are drawn: the root's own files first, under no heading, then
    // the directories sorted by path, the files by name below each.
    let shown = |harness: &Harness<'static, PlexureApp>| {
        let mut rows = harness.state().file_rows().to_vec();
        rows.sort_by(|a, b| a.1.top().total_cmp(&b.1.top()));
        rows.into_iter().map(|(path, _)| path).collect::<Vec<_>>()
    };
    let all = ["top.py", "sub/", "sub/a.py", "sub/inner.py"];
    assert_eq!(shown(&harness), all);
    // A heading closes its directory, which is kept, apart from the tree's.
    harness.get_by_label("sub/").click();
    steps(&mut harness);
    assert_eq!(shown(&harness), ["top.py", "sub/"]);
    drop(harness);
    let mut harness = started(&mock, &memory);
    steps(&mut harness);
    assert_eq!(shown(&harness), ["top.py", "sub/"]);
    harness.get_by_label("Files").click();
    steps(&mut harness);
    assert!(!has(&harness, "open sub/inner.py"));
    harness.get_by_label("Modules").click();
    steps(&mut harness);
    assert_eq!(shown(&harness), ["top.py", "sub/"]);
    harness.get_by_label("sub/").click();
    steps(&mut harness);
    assert_eq!(shown(&harness), all);
    // Closed, a filter still finds what is in it.
    harness.get_by_label("sub/").click();
    steps(&mut harness);

    // With a filter the list is flat and ranked, without headings.
    harness.get_by_label("Filter files").focus();
    harness.run_steps(1);
    harness.get_by_label("Filter files").type_text("inner");
    steps(&mut harness);
    harness.get_by_label("open sub/inner.py");
    assert!(harness.query_by_label("sub/").is_none());
    assert!(!has(&harness, "open top.py"));
}

#[test]
fn files_can_be_filtered_by_name() {
    let (mock, mut harness) = browsing();
    mock.update(|s| {
        s.all_files = vec!["sub/inner.py".into(), "top.py".into()];
        s.node_files = vec!["sub/inner.py".into()];
    });
    steps(&mut harness);
    let filter = |harness: &mut Harness<'static, PlexureApp>, text: &str| {
        harness.get_by_label("Filter files").focus();
        harness.run_steps(1);
        harness.get_by_label("Filter files").type_text(text);
        steps(harness);
    };
    let clear = |harness: &mut Harness<'static, PlexureApp>| {
        harness.get_by_label("Clear the filter").click();
        steps(harness);
    };

    // Also files in directories which were not opened. The field keeps the focus.
    filter(&mut harness, "s");
    harness.get_by_label("Filter files").type_text("nr");
    steps(&mut harness);
    harness.get_by_label("open sub/inner.py");
    assert!(!has(&harness, "open top.py"));
    assert!(harness.query_by_label("sub/").is_none());
    assert_eq!(mock.calls()[1..], ["search all"]);
    // Enter chooses the best match.
    harness.key_press(egui::Key::Enter);
    steps(&mut harness);
    assert_eq!(mock.calls().last().unwrap(), "open sub/inner.py");
    clear(&mut harness);
    harness.get_by_label("sub/");

    // Among the modules only those are searched.
    harness.get_by_label("Modules").click();
    steps(&mut harness);
    filter(&mut harness, "top");
    assert!(has(&harness, "no matching files"));
    clear(&mut harness);
    harness.get_by_label("open sub/inner.py");
}

#[test]
fn with_a_file_the_browser_starts_closed() {
    let mock = Mock::new(sample());
    mock.update(|s| {
        s.root = Some("/project".into());
        s.file = Some("top.py".into());
    });
    let app = PlexureApp::from_snapshot(mock.snapshot()).with_backend(mock.clone());
    let mut harness = harness(app);
    steps(&mut harness);
    assert!(!has_tab(&harness, "Files"));
    assert!(!has(&harness, "Refresh"));
    assert!(mock.calls().is_empty());
}

#[test]
fn a_listing_that_fails_is_shown() {
    let (mock, mut harness) = browsing();
    mock.update(|s| s.dirs.clear());
    harness.get_by_label("Refresh").click();
    steps(&mut harness);
    harness.get_by_label("no such directory");
    mock.update(|s| {
        s.dirs.insert(String::new(), Vec::new());
    });
    harness.get_by_label("Refresh").click();
    steps(&mut harness);
    harness.get_by_label("no Python files");
}

#[test]
fn another_file_resets_where_boxes_were_moved_to() {
    let mock = Mock::new(sample());
    mock.update(|s| s.graph_file = Some("a.py".into()));
    let mut app = PlexureApp::from_snapshot(mock.snapshot());
    let at = app.layout.nodes[0].min;
    let identity = node_identity(&app.snapshot.graph, 0);
    app.placed.insert(identity.clone(), at + egui::vec2(50.0, 0.0));
    app.apply(mock.snapshot());
    assert_eq!(app.placed[&identity], at + egui::vec2(50.0, 0.0));
    mock.update(|s| s.graph_file = Some("b.py".into()));
    app.apply(mock.snapshot());
    assert_eq!(app.placed[&identity], at);
    assert_eq!(app.layout.nodes[0].min, at);
}

#[test]
fn structured_results_are_shown_as_a_tree_fetched_as_it_is_opened() {
    let (mock, mut harness, _) = structured();
    harness.get_by_label("dict · 5 items");
    harness.get_by_label("'count'");
    // Small values near the result start out open; large ones and deep ones not.
    assert_eq!(paths(&mock), [vec![], vec![3], vec![3, 0]]);
    let rows = harness.state().shown_values()[0].rows.clone();
    assert!(rows.contains(&"config['count']: 3".into()), "{rows:?}");
    assert!(
        rows.contains(&"config['inner']['deeper']['deepest']: 1 item".into()),
        "{rows:?}"
    );
    assert!(!has(&harness, "True"));

    harness
        .get_by_label("toggle config['inner']['deeper']['deepest']")
        .click();
    steps(&mut harness);
    harness.get_by_label("True");

    harness.get_by_label("toggle config['many']").click();
    steps(&mut harness);
    assert_eq!(paths(&mock)[4..], [vec![4]]);
    let more = harness.get_by_label("show more of config['many']");
    more.scroll_to_me();
    steps(&mut harness);
    harness.get_by_label("show more of config['many']").click();
    steps(&mut harness);
    let offsets: Vec<u64> = mock
        .0
        .borrow()
        .value_queries
        .iter()
        .map(|q| q.offset)
        .collect();
    assert_eq!(offsets[5..], [100]);

    // Only the rows in view are drawn.
    let rows =
        |harness: &Harness<'static, PlexureApp>| harness.state().shown_values()[0].rows.clone();
    let drawn = |harness: &Harness<'static, PlexureApp>, key: &str| {
        let row = format!("config{key}: ");
        rows(harness).iter().any(|r| r.starts_with(&row))
    };
    assert!(rows(&harness).len() < 50, "{:?}", rows(&harness));
    assert!(!drawn(&harness, "['many'][199]"));
    let scroll = |harness: &mut Harness<'static, PlexureApp>, y: f32| {
        // In the tree, below its summary.
        let summary = harness.get_by_label("dict · 5 items").rect();
        harness.hover_at(summary.left_bottom() + egui::vec2(20.0, 60.0));
        harness.event(egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            delta: egui::vec2(0.0, y),
            phase: egui::TouchPhase::Move,
            modifiers: egui::Modifiers::NONE,
            source: egui::MouseWheelSource::Unknown,
        });
        harness.run_steps(30);
    };
    scroll(&mut harness, -10_000.0);
    assert!(drawn(&harness, "['many'][199]"), "{:?}", rows(&harness));
    assert!(!drawn(&harness, "['count']"));
    // Rows keep their place, and work, when they were not drawn.
    let before = harness.get_by_label("show more of config['many']").rect();
    harness.run_steps(2);
    assert_eq!(
        harness.get_by_label("show more of config['many']").rect(),
        before
    );
    scroll(&mut harness, 10_000.0);
    assert!(drawn(&harness, "['count']"));
    harness.get_by_label("toggle config['many']").click();
    steps(&mut harness);
    harness.run_steps(30);
    assert!(!drawn(&harness, "['many'][0]"));

    // Closing the tree again.
    harness.get_by_label("show value of config").click();
    steps(&mut harness);
    assert!(harness.state().shown_values().is_empty());
}

#[test]
fn data_frames_and_images_in_a_tree_open_windows_of_their_own() {
    let (mock, mut harness, run) = structured();
    harness
        .get_by_label("show table of config['frame']")
        .click();
    steps(&mut harness);
    // Shown from a context of its own, which the session makes first.
    steps(&mut harness);
    let table_shown = harness.state().shown_tables();
    assert_eq!(table_shown[0].node, "config['frame']");
    assert_eq!(table_shown[0].rows[0], ["c0 r0", "c1 r0"]);
    // The table is in front of the tree now.
    assert!(harness.state().shown_values().is_empty());
    click_tab(&mut harness, "🔍 config");
    harness
        .get_by_label("show image of config['picture']")
        .click();
    steps(&mut harness);
    steps(&mut harness);

    let state = mock.0.borrow();
    let table = state.queries.last().unwrap();
    assert_eq!((table.run, table.path.clone()), (run, vec![1]));
    let image = state.image_queries.last().unwrap();
    assert_eq!((image.run, image.path.clone()), (run, vec![2]));
    drop(state);
    assert_eq!(harness.state().shown_images()[0].node, "config['picture']");
}

#[test]
fn a_tree_is_fetched_again_for_a_new_result() {
    let (mock, mut harness, run) = structured();
    harness
        .get_by_label("show table of config['frame']")
        .click();
    steps(&mut harness);
    // The same node, computed again.
    mock.update(|s| {
        let graph = s.engine.graph().clone();
        s.set_graph(graph);
    });
    steps(&mut harness);
    assert!(has_tab(&harness, "🔍 config"));
    // What there was stays while it is computed.
    assert_eq!(
        harness.state().shown_tables()[0].rows[0],
        ["c0 r0", "c1 r0"]
    );
    harness.get_by_label("updating config['frame']");
    let next = mock.run_of(0);
    assert_ne!(next, run);
    mock.0.borrow_mut().value_queries.clear();
    finish(&mock, next, true);
    steps(&mut harness);
    let state = mock.0.borrow();
    assert!(state.value_queries.iter().all(|q| q.run == next));
    assert_eq!(state.queries.last().unwrap().run, next);
    drop(state);
    click_tab(&mut harness, "🔍 config");
    harness.get_by_label("'count'");

    // A result that is no longer structured says so instead.
    mock.update(|s| {
        let graph = s.engine.graph().clone();
        s.set_graph(graph);
    });
    let last = mock.run_of(0);
    finish(&mock, last, false);
    steps(&mut harness);
    assert!(!has(&harness, "toggle config['inner']"));
    click_tab(&mut harness, "📋 config['frame']");
    assert!(has(&harness, "there is no such value in the result"));
}

/// A node with a `Colour` input and a `Mode` (flags) input.
fn choosing() -> (Mock, Harness<'static, PlexureApp>) {
    let choices = |options: &[&str], multiple| {
        Some(plexure_core::Choices {
            options: options.iter().map(|&o| o.to_owned()).collect(),
            multiple,
        })
    };
    let mut g = GraphBuilder::new();
    let mut colour = input("colour", "Colour", Binding::Implicit);
    colour.choices = choices(&["RED", "GREEN"], false);
    let mut mode = input("mode", "Mode", Binding::Implicit);
    mode.choices = choices(&["READ", "WRITE"], true);
    let node = g.add_node("n", None, vec![colour, mode], "Colour").unwrap();
    g.nodes[node.0].displayable = true;
    connected(g.build().unwrap())
}

#[test]
fn choices_are_made_in_a_dropdown() {
    let (mock, mut harness) = choosing();
    assert!(!has(&harness, "unsupported"));
    tick(&mut harness, "n.colour");
    harness.get_by_label("value of n.colour").click();
    steps(&mut harness);
    harness.get_by_label("n.colour: GREEN").click();
    steps(&mut harness);
    assert_eq!(mock.calls(), ["set n.colour Some(\"GREEN\")"]);
    // Choosing closed the dropdown.
    assert!(!has(&harness, "n.colour: RED"));
    assert!(harness.state().choice_rects().is_empty());

    // Nothing takes a value away.
    harness.get_by_label("value of n.colour").click();
    steps(&mut harness);
    assert!(harness.query_by_label("n.colour: unset").is_none());
}

#[test]
fn any_number_of_flags_can_be_ticked() {
    let (mock, mut harness) = choosing();
    tick(&mut harness, "n.mode");
    harness.get_by_label("value of n.mode").click();
    steps(&mut harness);
    // The dropdown stays open while ticking.
    for flag in ["WRITE", "READ", "WRITE", "READ"] {
        harness.get_by_label(&format!("n.mode: {flag}")).click();
        steps(&mut harness);
    }
    assert_eq!(
        mock.calls(),
        [
            "set n.mode Some(\"WRITE\")",
            "set n.mode Some(\"READ|WRITE\")",
            "set n.mode Some(\"READ\")",
            // Nothing ticked is a value too: no flags.
            "set n.mode Some(\"\")",
        ]
    );
    assert!(harness.query_by_label("n.mode: unset").is_none());
}

#[test]
fn types_of_inputs_are_in_the_tooltip_of_their_name() {
    let ty = "Literal['alpha', 'beta', 'gamma', 'delta']";
    let mut g = GraphBuilder::new();
    g.add_node("n", None, vec![input("x", ty, Binding::Implicit)], "int")
        .unwrap();
    let (_, mut harness) = connected(g.build().unwrap());
    assert!(harness.query_by_label(ty).is_none());
    harness.get_by_role_and_label(Role::Button, "n.x").hover();
    harness.run_steps(60);
    harness.get_by_label(ty);
}

fn plot_graph() -> Graph {
    let mut g = GraphBuilder::new();
    g.add_node("plot", None, vec![], plexure_core::FIGURE)
        .unwrap();
    g.build().unwrap()
}

fn finish_plot(mock: &Mock, run: u64) {
    mock.update(|s| {
        s.engine.done(
            run,
            Output {
                text: "plot · 4 × 2 pixels".into(),
                ty: "Figure".into(),
                image: Some(Box::new(ImageInfo {
                    source: None,
                    dims: None,
                    batch: None,
                    width: 4,
                    height: 2,
                    channels: 4,
                    dtype: "uint8".into(),
                    note: None,
                    vmin: None,
                    vmax: None,
                    figure: true,
                })),
                ..Output::default()
            },
        )
    });
}

/// A computed plot, its tab open.
/// A plot whose node says it is a picture.
fn picture_graph() -> Graph {
    let mut graph = plot_graph().to_builder();
    let picture = PlotSettings {
        interactive: false,
        ..PlotSettings::default()
    };
    graph.nodes[0].plot = Some(picture);
    graph.build().unwrap()
}

fn with_plot() -> (Mock, Harness<'static, PlexureApp>) {
    with_plot_of(picture_graph())
}

fn with_plot_of(graph: Graph) -> (Mock, Harness<'static, PlexureApp>) {
    let (mock, mut harness) = connected(graph);
    let run = mock.run_of(0);
    finish_plot(&mock, run);
    steps(&mut harness);
    harness.get_by_label("show plot of plot").click();
    steps(&mut harness);
    (mock, harness)
}

#[test]
fn plots_have_their_own_button_and_no_pixel_tooltip() {
    let (mock, mut harness) = with_plot();
    assert!(!has(&harness, "show image of plot"));
    // The size it happens to be drawn at is not said.
    assert!(!has(&harness, "plot drawn"));
    // By default, as drawn when the node ran.
    assert_eq!(mock.0.borrow().image_queries.last().unwrap().plot, None);
    assert!(!has(&harness, "pixel tooltip of plot"));
    let shown = harness.state().shown_images()[0].clone();
    harness.hover_at(shown.image_rect.center());
    steps(&mut harness);
    assert_eq!(harness.state().shown_images()[0].hover, None);
}

fn choose(harness: &mut Harness<'static, PlexureApp>, label: &str) {
    harness.get_by_label(label).click();
    steps(harness);
}

fn last_plot(mock: &Mock) -> Option<PlotRender> {
    mock.0.borrow().image_queries.last().unwrap().plot
}

#[test]
fn plot_settings_choose_how_the_plot_is_drawn() {
    let (mock, mut harness) = with_plot();
    choose(&mut harness, "resolution fixed plot");
    let fixed = PlotRender {
        backend: PlotBackend::Agg,
        size: Some(RenderSize {
            width: 1280,
            height: 960,
            dpi_percent: 200,
        }),
    };
    assert_eq!(last_plot(&mock), Some(fixed));
    assert_eq!(harness.state().shown_images()[0].size, [1280, 960]);

    choose(&mut harness, "resolution area plot");
    let size = last_plot(&mock).unwrap().size.unwrap();
    let view = harness.state().shown_images()[0].view;
    let ppp = harness.ctx.pixels_per_point();
    assert_eq!(size.width, (view.width() * ppp).round() as u32);
    assert_eq!(size.height, (view.height() * ppp).round() as u32);
    assert_eq!(size.dpi_percent, (ppp * 100.0).round() as u32);
    // Resizing draws it again.
    harness.set_size(egui::vec2(900.0, 700.0));
    steps(&mut harness);
    steps(&mut harness);
    assert_ne!(last_plot(&mock).unwrap().size.unwrap(), size);

    choose(&mut harness, "backend svg plot");
    assert_eq!(
        last_plot(&mock),
        Some(PlotRender {
            backend: PlotBackend::Svg,
            size: None
        })
    );
    let shown = harness.state().shown_images()[0].clone();
    assert_eq!(shown.size, [40, 20]);
    // Rendered at the size it is seen.
    let [width, _] = shown.svg.unwrap();
    let ppp = harness.ctx.pixels_per_point();
    assert!((width as f32 - shown.image_rect.width() * ppp).abs() <= 2.0);

    choose(&mut harness, "backend agg plot");
    choose(&mut harness, "resolution figure plot");
    assert_eq!(last_plot(&mock), None);
}

#[test]
fn plots_are_drawn_as_the_node_says_until_chosen() {
    let mut graph = plot_graph().to_builder();
    let svg = PlotSettings {
        backend: PlotBackend::Svg,
        interactive: false,
        ..PlotSettings::default()
    };
    graph.nodes[0].plot = Some(svg);
    let graph = graph.build().unwrap();
    let (mock, mut harness) = with_plot_of(graph);
    assert_eq!(last_plot(&mock).map(|p| p.backend), Some(PlotBackend::Svg));

    assert!(disabled(&harness, "defaults plot"));
    choose(&mut harness, "backend agg plot");
    // Agg at the figure's size: as drawn when the node ran.
    assert_eq!(harness.state().shown_images()[0].svg, None);
    choose(&mut harness, "defaults plot");
    assert!(harness.state().shown_images()[0].svg.is_some());
}

#[test]
fn images_have_no_plot_settings() {
    let (_mock, harness) = with_open_image();
    assert!(!has(&harness, "interactive img"));
    assert!(!has(&harness, "backend svg img"));
}

#[test]
fn plot_settings_are_as_they_were_after_a_restart() {
    let mock = of_file(picture_graph());
    let memory = Memory::default();
    let mut harness = started(&mock, &memory);
    let run = mock.run_of(0);
    finish_plot(&mock, run);
    steps(&mut harness);
    harness.get_by_label("show plot of plot").click();
    steps(&mut harness);
    choose(&mut harness, "backend svg plot");
    drop(harness);

    mock.0.borrow_mut().image_queries.clear();
    let mut harness = started(&mock, &memory);
    steps(&mut harness);
    assert_eq!(last_plot(&mock).map(|p| p.backend), Some(PlotBackend::Svg));
}

/// Computes node `node` of the same graph again, as on a reload; returns its run.
fn compute_again(mock: &Mock, harness: &mut Harness<'static, PlexureApp>) -> u64 {
    mock.update(|s| {
        let graph = s.engine.graph().clone();
        s.set_graph(graph);
    });
    let run = mock.run_of(0);
    steps(harness);
    run
}

#[test]
fn an_image_stays_until_the_new_one_is_there() {
    let (mock, mut harness) = with_plot();
    let run = compute_again(&mock, &mut harness);
    let shown = shown_image(&harness);
    assert!(shown.updating);
    assert_eq!(shown.size, [4, 2]);
    harness.get_by_label("updating plot");
    let asked = mock.0.borrow().image_queries.len();

    finish_plot(&mock, run);
    steps(&mut harness);
    assert!(!shown_image(&harness).updating);
    assert!(!has(&harness, "updating plot"));
    let state = mock.0.borrow();
    assert_eq!(state.image_queries.len(), asked + 1);
    assert_eq!(state.image_queries.last().unwrap().run, run);
}

#[test]
fn a_failure_replaces_what_was_shown() {
    let (mock, mut harness) = with_plot();
    let run = compute_again(&mock, &mut harness);
    mock.update(|s| {
        s.engine.failed(
            run,
            Failure {
                message: "ValueError: boom".into(),
                details: "trace".into(),
                ..Default::default()
            },
        )
    });
    steps(&mut harness);
    assert!(harness.state().shown_images().is_empty());
}

#[test]
fn rows_stay_until_the_new_ones_are_there() {
    let (mock, mut harness) = with_table();
    let run = compute_again(&mock, &mut harness);
    harness.get_by_label("updating frame");
    assert_eq!(
        harness.state().shown_tables()[0].rows[0],
        ["c0 r0", "c1 r0"]
    );
    // Nothing is asked of a result that is not there.
    assert!(mock.0.borrow().queries.iter().all(|q| q.run != run));

    mock.update(|s| {
        s.engine.done(
            run,
            Output {
                table: Some(TableInfo {
                    rows: 3,
                    array: false,
                    columns: [Column {
                        name: "a".into(),
                        dtype: "Int64".into(),
                    }]
                    .into(),
                }),
                ..Output::default()
            },
        )
    });
    steps(&mut harness);
    assert!(!has(&harness, "updating frame"));
    harness.get_by_label("3 rows × 1 columns");
    assert_eq!(mock.0.borrow().queries.last().unwrap().run, run);
}

#[test]
fn a_tree_stays_until_the_new_one_is_there() {
    let (mock, mut harness, _) = structured();
    let before = harness.state().shown_values()[0].rows.clone();
    mock.0.borrow_mut().value_queries.clear();
    let run = compute_again(&mock, &mut harness);
    harness.get_by_label("updating config");
    assert_eq!(harness.state().shown_values()[0].rows, before);
    assert!(mock.0.borrow().value_queries.is_empty());

    finish(&mock, run, true);
    steps(&mut harness);
    steps(&mut harness);
    steps(&mut harness);
    assert!(!has(&harness, "updating config"));
    assert_eq!(harness.state().shown_values()[0].rows, before);
    assert!(mock.0.borrow().value_queries.iter().all(|q| q.run == run));
}

// --- Keeping state -----------------------------------------------------------

/// A store in memory, which outlives the app as a database would.
#[derive(Clone, Default)]
struct Memory(Rc<RefCell<BTreeMap<String, String>>>);

impl Store for Memory {
    fn write(&mut self, entries: &[(String, String)]) {
        self.0.borrow_mut().extend(entries.iter().cloned());
    }
}

impl Memory {
    fn write_settings(&self, json: &str) {
        self.clone()
            .write(&[(plexure_core::SETTINGS_KEY.into(), json.into())]);
    }
}

/// The app as it starts with `memory`, showing the session of `mock`.
fn started(mock: &Mock, memory: &Memory) -> Harness<'static, PlexureApp> {
    let entries = memory.0.borrow().clone();
    let app = PlexureApp::from_snapshot(mock.snapshot())
        .with_backend(mock.clone())
        .with_store(entries, memory.clone());
    let mut harness = harness(app);
    steps(&mut harness);
    harness
}

/// A session showing `graph` of the file `a.py`.
fn of_file(graph: Graph) -> Mock {
    let mock = Mock::new(graph);
    mock.update(|s| {
        s.root = Some("/project".into());
        s.file = Some("a.py".into());
        s.graph_file = Some("a.py".into());
    });
    mock
}

#[test]
fn toggles_values_and_layout_are_as_they_were_after_a_restart() {
    let memory = Memory::default();
    let mock = of_file(sample());
    mock.0.borrow_mut().in_browser = true;
    let mut harness = started(&mock, &memory);
    open_session_settings(&mut harness);
    for label in [
        "Highlight the Reload button",
        "Two workers: one spare",
        "Highlight related",
    ] {
        harness.query_all_by_label(label).next().unwrap().click();
        steps(&mut harness);
    }
    harness
        .get_by_role_and_label(Role::SpinButton, "Runs at once")
        .set_value_accesskit(5.0);
    steps(&mut harness);
    choose_highlight(&mut harness, "Downstream");
    choose_highlight(&mut harness, "Overlays");
    mock.update(|s| s.engine.set_parameter(SCALE, Some("2.5".into())));
    let app = harness.state_mut();
    app.hide_pixel_tooltip = true;
    app.placed
        .insert(node_identity(&sample(), 0), egui::pos2(-40.0, 300.0));
    app.relayout();
    app.toggle_selection(Selection::Node(NodeId(1)));
    app.scene_rect = Rect::from_min_max(egui::pos2(-100.0, 0.0), egui::pos2(700.0, 500.0));
    steps(&mut harness);
    let before = harness.state().highlight();
    let view = harness.state().graph_to_screen();
    drop(harness);

    // A new session knows nothing, and awaits what to restore.
    let mock = of_file(sample());
    mock.0.borrow_mut().in_browser = true;
    mock.update(|s| s.awaiting_restore = true);
    let harness = started(&mock, &memory);
    let app = harness.state();
    assert_eq!(app.on_change(), OnChange::Highlight);
    assert_eq!(app.pyodide_mode(), PyodideMode::Two);
    assert_eq!(mock.0.borrow().restores[0].pyodide, Some(PyodideMode::Two));
    // What the session is to have at once, when the command line does not say.
    assert_eq!(mock.0.borrow().restores[0].max_runs, Some(5));
    assert!(app.highlighting());
    assert!(app.hide_pixel_tooltip);
    assert_eq!(app.highlight_settings().directions, Directions::Downstream);
    assert!(app.highlight_settings().edges.contains(&EdgeGroup::Overlay));
    assert_eq!(app.highlight(), before);
    assert_eq!(app.layout().nodes[0].min, egui::pos2(-40.0, 300.0));
    assert!((app.graph_to_screen().scaling - view.scaling).abs() < 1e-3);

    let restore = mock.0.borrow().restores[0].clone();
    assert_eq!(restore.file.as_deref(), Some("a.py"));
    assert!(restore.selections.contains_key("/project/a.py"));
    // What the new session shows before restoring is not kept.
    drop(harness);
    let harness = started(&mock, &memory);
    assert_eq!(mock.0.borrow().restores.last(), Some(&restore));
    drop(harness);
}

#[test]
fn settings_are_read_field_by_field() {
    let memory = Memory::default();
    let settings = r#"{"on_change":"reload","max_runs":"many","of_another_version":1,
                       "hide_column_types":true}"#;
    memory.write_settings(settings);
    let harness = started(&of_file(sample()), &memory);
    let app = harness.state();
    assert_eq!(app.on_change(), OnChange::Reload);
    assert!(app.hide_column_types);
    assert_eq!(app.max_runs, None);
}

/// Ticks or unticks an entry of the menu of the title "Outputs".
fn toggle_row_item(harness: &mut Harness<'static, PlexureApp>, entry: &str) {
    // The menu stays open while choosing.
    if harness
        .query_by_role_and_label(Role::CheckBox, entry)
        .is_none()
    {
        harness
            .get_by_label("configure the rows of outputs")
            .click();
        steps(harness);
    }
    harness.get_by_role_and_label(Role::CheckBox, entry).click();
    steps(harness);
}

/// `sample` with a cache on `answer` (node 1) and a database on `compute`.
fn keeping_sample() -> Graph {
    let mut graph = sample().to_builder();
    graph.nodes[1].storage = plexure_core::Storage {
        cache: true,
        ..plexure_core::Storage::default()
    };
    graph.nodes[0].storage = plexure_core::Storage {
        persist: true,
        ..plexure_core::Storage::default()
    };
    graph.build().unwrap()
}

#[test]
fn the_rows_of_outputs_have_the_buttons_and_icons_which_were_chosen() {
    let memory = Memory::default();
    let mock = of_file(keeping_sample());
    let mut harness = started(&mock, &memory);
    // Only the button showing results, so the others are in the menu.
    assert!(harness.query_by_label("recompute answer").is_none());
    assert!(harness.query_by_label("answer: cached").is_none());
    open_details(&mut harness, "answer");
    harness.get_by_label("recompute answer");
    drop(harness);

    let mut harness = started(&mock, &memory);
    toggle_row_item(&mut harness, "🔄 Recompute");
    toggle_row_item(&mut harness, "⚡ Cache state");
    toggle_row_item(&mut harness, "🗄 Database state");
    // In the rows now, with the state icons only where it applies.
    harness.get_by_label("recompute answer");
    harness.get_by_label("recompute compute");
    harness.get_by_label("answer: cached");
    harness.get_by_label("compute: in the database");
    assert_eq!(harness.query_all_by_label_contains(": cached").count(), 1);
    // The menu of the node no longer has what the row has.
    harness.key_press(egui::Key::Escape);
    steps(&mut harness);
    harness.get_by_label("details of answer").click();
    steps(&mut harness);
    assert_eq!(harness.query_all_by_label("recompute answer").count(), 1);
    harness.state_mut().save();
    drop(harness);

    // Debug display ends both, as results are neither cached nor stored.
    let mut harness = started(&mock, &memory);
    debug_in_main(&mock, "answer", true);
    steps(&mut harness);
    assert!(harness.query_by_label("answer: cached").is_none());
    debug_in_main(&mock, "answer", false);
    steps(&mut harness);
    harness.get_by_label("answer: cached");

    // What was chosen is as it was after a restart.
    drop(harness);
    let mock = of_file(keeping_sample());
    let mut harness = started(&mock, &memory);
    harness.get_by_label("recompute answer");
    harness.get_by_label("answer: cached");
    toggle_row_item(&mut harness, "🔄 Recompute");
    assert!(harness.query_by_label("recompute answer").is_none());
}

#[test]
fn each_file_keeps_its_own_layout() {
    let memory = Memory::default();
    let mock = of_file(sample());
    let mut harness = started(&mock, &memory);
    let moved = egui::pos2(-40.0, 300.0);
    let app = harness.state_mut();
    app.placed.insert(node_identity(&sample(), 0), moved);
    app.relayout();
    let show = |mock: &Mock, file: &str| {
        mock.update(|s| {
            s.file = Some(file.into());
            s.graph_file = Some(file.into());
        });
    };
    show(&mock, "b.py");
    steps(&mut harness);
    assert_ne!(harness.state().layout().nodes[0].min, moved);
    show(&mock, "a.py");
    steps(&mut harness);
    assert_eq!(harness.state().layout().nodes[0].min, moved);
}

fn is_dark(harness: &Harness<'static, PlexureApp>) -> bool {
    harness.ctx.global_style().visuals.dark_mode
}

#[test]
fn the_theme_can_be_switched_and_the_session_is_told() {
    let (mock, mut harness) = connected(sample());
    steps(&mut harness);
    // Without a preference of the system, egui is dark.
    assert!(is_dark(&harness));
    assert_eq!(mock.0.borrow().themes, [true]);

    toggle(&mut harness, "Dark mode");
    assert!(!is_dark(&harness));
    assert_eq!(mock.0.borrow().themes, [true, false]);
    toggle(&mut harness, "Dark mode");
    assert!(is_dark(&harness));
    assert_eq!(mock.0.borrow().themes, [true, false, true]);

    // Chosen elsewhere (another browser tab): followed, not sent back.
    mock.update(|s| s.dark = Some(false));
    steps(&mut harness);
    assert!(!is_dark(&harness));
    assert_eq!(mock.0.borrow().themes.len(), 3);
}

#[test]
fn the_theme_is_as_it_was_after_a_restart() {
    let memory = Memory::default();
    let mock = of_file(sample());
    let mut harness = started(&mock, &memory);
    toggle(&mut harness, "Dark mode");
    assert!(!is_dark(&harness));
    drop(harness);

    // A new session is told with what it restores.
    let mock = of_file(sample());
    mock.update(|s| s.awaiting_restore = true);
    let harness = started(&mock, &memory);
    assert!(!is_dark(&harness));
    assert_eq!(mock.0.borrow().restores[0].dark, Some(false));
}

/// A session with a computed data frame of the file `a.py`.
fn frame_of_file() -> Mock {
    let mut graph = GraphBuilder::new();
    graph
        .add_node("frame", None, vec![], "polars.DataFrame")
        .unwrap();
    let mock = of_file(graph.build().unwrap());
    let run = mock.run_of(0);
    let column = Column {
        name: "n".into(),
        dtype: "Int64".into(),
    };
    mock.update(|s| {
        s.engine.done(
            run,
            Output {
                text: "a table".into(),
                ty: "DataFrame".into(),
                table: Some(TableInfo {
                    rows: 1000,
                    array: false,
                    columns: [column].into(),
                }),
                ..Output::default()
            },
        );
    });
    mock
}

/// The title of the tab of a panel or document, given without its icon.
fn titled(name: &str) -> String {
    let icon = match name {
        "Graph" => icons::GRAPH,
        "Files" => icons::FILES,
        "Control" => icons::LIVE,
        "Runs" => icons::RUNS,
        "Statistics" => icons::STATISTICS,
        "Jobs" => icons::JOB,
        "Logging" => icons::LOGGING,
        _ => return name.to_owned(),
    };
    format!("{icon} {name}")
}

fn has_tab(harness: &Harness<'static, PlexureApp>, title: &str) -> bool {
    tabs_titled(harness, title) > 0
}

/// How many tabs have `title`.
fn tabs_titled(harness: &Harness<'static, PlexureApp>, title: &str) -> usize {
    let title = titled(title);
    harness
        .query_all_by_role_and_label(Role::Tab, &title)
        .count()
}

fn tab_rect(harness: &Harness<'static, PlexureApp>, title: &str) -> Rect {
    harness
        .get_by_role_and_label(Role::Tab, &titled(title))
        .rect()
}

/// Drags a tab by its title to `to`.
fn drag_tab(harness: &mut Harness<'static, PlexureApp>, title: &str, to: egui::Pos2) {
    let from = tab_rect(harness, title).center();
    harness.hover_at(from);
    harness.drag_at(from);
    harness.step();
    harness.hover_at(from + (to - from) / 2.0);
    harness.step();
    harness.hover_at(to);
    // The drop targets appear after a moment.
    harness.run_steps(30);
    harness.drop_at(to);
    steps(harness);
}

#[test]
fn documents_open_as_tabs_of_the_main_area() {
    let mock = frame_of_file();
    let mut harness = started(&mock, &Memory::default());
    harness.get_by_label("show table of frame").click();
    steps(&mut harness);
    let graph = tab_rect(&harness, "Graph");
    let table = tab_rect(&harness, "📋 frame");
    assert_eq!(graph.top(), table.top());
    assert_eq!(harness.state().shown_tables().len(), 1);

    // Hidden behind the graph, the button brings it back instead of closing it.
    click_tab(&mut harness, "Graph");
    assert!(harness.state().shown_tables().is_empty());
    harness.get_by_label("show table of frame").click();
    steps(&mut harness);
    assert_eq!(harness.state().shown_tables().len(), 1);
    harness.get_by_label("show table of frame").click();
    steps(&mut harness);
    assert!(!has_tab(&harness, "📋 frame"));

    // Closing the tab itself.
    harness.get_by_label("show table of frame").click();
    steps(&mut harness);
    let tab = tab_rect(&harness, "📋 frame");
    harness
        .query_all_by_label("Close tab")
        .find(|close| tab.contains(close.rect().center()))
        .expect("the tab can be closed")
        .click();
    steps(&mut harness);
    assert!(!has_tab(&harness, "📋 frame"));
    assert!(!harness.state().tables.values().any(|t| t.open));
}

#[test]
fn panels_can_be_closed_and_shown_again() {
    let (_, mut harness) = connected(sample());
    let panels = ["Graph", "Control", "Runs", "Logging"];
    for title in panels {
        assert!(has_tab(&harness, title), "{title}");
    }
    // Down to nothing, and back.
    for title in panels {
        toggle_view(&mut harness, title);
        assert!(!has_tab(&harness, title), "{title}");
    }
    assert!(
        harness
            .query_by_label("Some very complex computation")
            .is_none()
    );
    for title in panels {
        toggle_view(&mut harness, title);
        assert!(has_tab(&harness, title), "{title}");
    }
    toggle_view(&mut harness, "Graph");
    harness.get_by_label("View").click();
    steps(&mut harness);
    harness.get_by_label("Reset tab layout").click();
    steps(&mut harness);
    assert!(has_tab(&harness, "Graph"));
}

#[test]
fn documents_open_without_the_graph_and_it_stays_hidden_after_a_restart() {
    let memory = Memory::default();
    let mock = frame_of_file();
    let mut harness = started(&mock, &memory);
    toggle_view(&mut harness, "Graph");
    harness.get_by_label("show table of frame").click();
    steps(&mut harness);
    assert_eq!(harness.state().shown_tables().len(), 1);
    drop(harness);

    let mock = frame_of_file();
    let harness = started(&mock, &memory);
    assert!(!has_tab(&harness, "Graph"));
    assert!(has_tab(&harness, "📋 frame"));
}

#[test]
fn the_file_browser_can_only_be_moved_to_the_left_or_right() {
    let (_, mut harness) = browsing();
    steps(&mut harness);
    assert_eq!(harness.state().docking.files_side(), Some(false));
    let width = harness.ctx.content_rect().width();

    // Into the group of the graph, and below it: it stays where it was.
    let graph = tab_rect(&harness, "Graph");
    for to in [
        graph.center_bottom() + egui::vec2(100.0, 200.0),
        tab_rect(&harness, "Runs").center() + egui::vec2(0.0, 60.0),
    ] {
        drag_tab(&mut harness, "Files", to);
        assert_eq!(harness.state().docking.files_side(), Some(false), "{to:?}");
    }

    // Into the group of the inputs, on the right.
    let inputs = tab_rect(&harness, "Control");
    drag_tab(
        &mut harness,
        "Files",
        egui::pos2(width - 100.0, inputs.center().y),
    );
    assert_eq!(harness.state().docking.files_side(), Some(true));
}

#[test]
fn the_layout_is_as_it_was_after_restarts() {
    let memory = Memory::default();
    let mock = frame_of_file();
    let mut harness = started(&mock, &memory);
    harness.get_by_label("show table of frame").click();
    steps(&mut harness);
    // The running computations join the group of the inputs, the table floats.
    let inputs = tab_rect(&harness, "Control");
    drag_tab(
        &mut harness,
        "Runs",
        inputs.right_center() + egui::vec2(40.0, 0.0),
    );
    let running = tab_rect(&harness, "Runs");
    assert_eq!(running.top(), inputs.top());
    let surface = harness
        .state_mut()
        .docking
        .state()
        .find_tab(&Tab::Table(value_view::Target::result("frame")))
        .unwrap();
    harness.state_mut().docking.state().detach_tab(
        surface,
        Rect::from_min_size(egui::pos2(60.0, 120.0), egui::vec2(500.0, 400.0)),
    );
    steps(&mut harness);
    harness.get_by_label("sort by n").click();
    steps(&mut harness);
    let titles = ["Graph", "Control", "Runs", "📋 frame"];
    let places = |harness: &Harness<'static, PlexureApp>| titles.map(|t| tab_rect(harness, t));
    let before = places(&harness);
    drop(harness);

    // Several restarts, so that nothing creeps.
    for _ in 0..3 {
        let mock = frame_of_file();
        let mut harness = started(&mock, &memory);
        steps(&mut harness);
        assert_eq!(places(&harness), before);
        harness.get_by_label("sort by n (ascending)");
        drop(harness);
    }
}

#[test]
fn icon_buttons_say_what_they_do_on_hover() {
    let (_mock, mut harness) = with_plot();
    let hover = |harness: &mut Harness<'static, PlexureApp>, label: &str| {
        harness.get_by_label(label).hover();
        // The tooltip comes after the pointer rests.
        for _ in 0..30 {
            harness.step();
        }
    };
    hover(&mut harness, "show plot of plot");
    harness.get_by_label("Show plot");
    choose(&mut harness, "interactive plot");
    hover(&mut harness, "pan plot");
    harness.get_by_label_contains("Pan: drag to pan");
    hover(&mut harness, "Dark mode");
    harness.get_by_label_contains("Dark mode: switch");
}

/// The icons are in egui's fonts, which have only some symbols.
#[test]
fn every_icon_has_a_glyph() {
    let harness = harness(PlexureApp::default());
    harness.ctx.fonts_mut(|fonts| {
        let font = egui::FontId::proportional(14.0);
        let others = [crate::LOGO, "🌙", "⟳", "🔃"];
        for &icon in others.iter().chain(icons::ALL) {
            assert!(fonts.has_glyphs(&font, icon), "{icon}");
        }
    });
}

#[test]
fn browser_nodes_are_marked_in_the_graph() {
    let mut graph = sample().to_builder();
    let last = graph.nodes.last().unwrap().id;
    let name = graph.nodes[last.0].name.clone();
    graph.nodes[last.0].browser = true;
    let graph = graph.build().unwrap();
    let (_, mut harness) = connected(graph.clone());
    steps(&mut harness);
    harness.get_by_label(&format!("{name} is a browser node"));
    let marks = harness.query_all_by_label_contains("is a browser node");
    assert_eq!(marks.count(), 1);
}

/// A snapshot of `keeping_sample` with a confirmed third node, `states` for
/// every node.
fn marked_app(states: Vec<NodeState>) -> Harness<'static, PlexureApp> {
    let mut graph = keeping_sample().to_builder();
    graph.nodes[2].confirm = true;
    let graph = graph.build().unwrap();
    let mut states = states;
    states.resize(graph.nodes().len(), NodeState::Waiting);
    let app = PlexureApp::from_snapshot(Snapshot {
        graph,
        nodes: states,
        ..Snapshot::default()
    });
    let mut harness = harness(app);
    steps(&mut harness);
    harness
}

fn done_from(origin: plexure_core::Origin) -> NodeState {
    NodeState::Done {
        run: 1,
        output: Output::default(),
        origin,
    }
}

#[test]
fn the_graph_marks_what_nodes_keep_and_ask() {
    let harness = marked_app(vec![NodeState::Waiting; 3]);
    harness.get_by_label("answer: cache=True: results are kept in memory");
    harness.get_by_label("compute: persist=True: results are kept in the database");
    harness.get_by_label_contains("confirm=True");
    assert_eq!(harness.query_all_by_label_contains("cache=True").count(), 1);
    assert_eq!(
        harness.query_all_by_label_contains("persist=True").count(),
        1
    );
    // Without a result there is no dot.
    assert!(
        harness
            .query_by_label_contains("A result for the current values")
            .is_none()
    );
    assert!(
        harness
            .state()
            .node_marks()
            .iter()
            .all(|m| m.result.is_none())
    );
}

#[test]
fn the_graph_marks_nodes_with_a_result_and_where_it_came_from() {
    use plexure_core::Origin;
    let harness = marked_app(vec![
        done_from(Origin::Database),
        done_from(Origin::Cache),
        done_from(Origin::Computed),
    ]);
    harness.get_by_label(
        "answer: cache=True: results are kept in memory · the current result came from the cache",
    );
    harness.get_by_label("compute: persist=True: results are kept in the database · the current result came from the database");
    assert_eq!(
        harness
            .query_all_by_label_contains("A result for the current values is there")
            .count(),
        3
    );
    harness
        .get_by_label("answer: A result for the current values is there; it came from the cache");
    let harness = marked_app(vec![
        done_from(Origin::Computed),
        done_from(Origin::Computed),
        NodeState::Pending,
    ]);
    harness.get_by_label("answer: cache=True: results are kept in memory · the current result did not come from the cache");
    assert_eq!(
        harness
            .query_all_by_label_contains("A result for the current values is there")
            .count(),
        2
    );
}

#[test]
fn the_graph_marks_an_idle_node_whose_result_is_in_the_cache() {
    let mut graph = keeping_sample().to_builder();
    graph.nodes[1].lazy = true;
    let graph = graph.build().unwrap();
    let app = PlexureApp::from_snapshot(Snapshot {
        nodes: vec![NodeState::Idle; graph.nodes().len()],
        cached: [NodeId(1)].into(),
        graph,
        ..Snapshot::default()
    });
    let mut harness = harness(app);
    steps(&mut harness);
    harness.get_by_label("answer: cache=True: results are kept in memory · a result is kept, showing it costs nothing");
    assert!(harness.state().node_marks()[1].cached_idle);
    assert!(harness.state().node_marks()[1].result.is_none());
}

#[test]
fn the_marks_of_the_graph_follow_the_scope_of_the_outputs() {
    let (_mock, mut harness) = tab_values_graph();
    assert!(harness.state().node_marks()[0].result.is_some());
    new_scope(&mut harness);
    // Sharing the values of the root, it shares the result.
    assert!(harness.state().node_marks()[0].result.is_some());
    type_into(&mut harness, "frequency", "2");
    // The scope is computing, whatever the root has.
    assert!(harness.state().node_marks()[0].result.is_none());
}

#[test]
fn kept_results_say_where_they_are_from_and_can_be_cleared() {
    let mut graph = sample().to_builder();
    let storage = plexure_core::Storage {
        cache: true,
        ..plexure_core::Storage::default()
    };
    graph.nodes[1].storage = storage;
    let graph = graph.build().unwrap();
    let mock = Mock::new(graph);
    let run = mock.run_of(0);
    mock.update(|s| s.engine.done(run, Output::default()));
    let run = mock.run_of(1);
    mock.update(|s| s.engine.done(run, Output::default()));
    let app = PlexureApp::from_snapshot(mock.snapshot()).with_backend(mock.clone());
    let mut harness = harness(app);
    harness.run();
    let origin = |harness: &Harness<'static, PlexureApp>, node| {
        live_view::origin_text(harness.state(), NodeId(node))
    };
    // Only of nodes which keep results.
    assert_eq!(origin(&harness, 0), None);
    assert_eq!(origin(&harness, 1), Some("computed"));
    // Said by the menu, not in the row.
    assert!(harness.query_by_label_contains("computed").is_none());
    assert!(harness.query_by_label("recompute answer").is_none());
    let info = live_view::results_info(harness.state(), NodeId(1)).unwrap();
    assert!(info.starts_with("computed\n"), "{info}");
    open_details(&mut harness, "answer");
    harness.get_by_label(&info);

    // The buttons of the menus are at the right, one below the other.
    let left = |label: &str| harness.get_by_label(label).rect().left();
    assert_eq!(left("details of bar"), left("details of compute"));
    assert_eq!(left("details of answer"), left("details of compute"));

    // Clearing is for these and what is upstream of them, after asking.
    open_details(&mut harness, "bar");
    assert!(harness.query_by_label("clear bar").is_none());
    open_details(&mut harness, "compute");
    harness.get_by_label("clear compute").click();
    harness.run();
    harness.get_by_label("Remove all stored results of answer? What is shown stays.");
    harness.get_by_label("Cancel").click();
    harness.run();
    assert!(mock.calls().is_empty());
    open_details(&mut harness, "answer");
    harness.get_by_label("clear answer").click();
    harness.run();
    harness.get_by_label("Clear results").click();
    harness.run();
    assert_eq!(mock.calls(), ["clear 1"]);
    assert!(harness.query_by_label("Cancel").is_none());
    assert_eq!(origin(&harness, 1), Some("computed"));

    // Any node with values can be computed again.
    open_details(&mut harness, "bar");
    assert!(
        harness
            .get_by_label("recompute bar")
            .accesskit_node()
            .is_disabled()
    );
    open_details(&mut harness, "compute");
    harness.get_by_label("recompute compute").click();
    harness.run_steps(3);
    assert_eq!(mock.calls(), ["clear 1", "recompute 0"]);
    assert_eq!(origin(&harness, 1), None);
}

#[test]
fn db_nodes_say_how_they_are_kept() {
    let mut graph = sample().to_builder();
    let storage = plexure_core::Storage {
        persist: true,
        version: Some("3".into()),
        ..plexure_core::Storage::default()
    };
    graph.nodes[1].storage = storage;
    let graph = graph.build().unwrap();
    // Not of a type the database takes.
    let why = "the return annotation is `str`";
    let mock = Mock::new(graph);
    mock.update(|s| {
        s.database = Some("/data/results.sqlite3".into());
        s.engine.set_database(Some(plexure_core::Database {
            annotations: Default::default(),
            disabled: Default::default(),
            results: Box::new(NoResults),
            tables: [(NodeId(1), Err(why.to_owned()))].into(),
            mismatched: Default::default(),
            data: None,
        }));
        let graph = s.engine.graph().clone();
        s.set_graph(graph);
    });
    let app = PlexureApp::from_snapshot(mock.snapshot()).with_backend(mock.clone());
    let mut harness = harness(app);
    harness.run_steps(3);
    assert!(harness.query_by_label_contains("results.sqlite3").is_none());
    open_details(&mut harness, "answer, with warnings");
    harness.get_by_label_contains("Database: /data/results.sqlite3");
    harness.get_by_label("warning");
    harness.get_by_label_contains("Results are not kept in the database: the return");
    assert_eq!(
        live_view::database_info(harness.state(), NodeId(1)).unwrap(),
        "Results are kept in the database, version \"3\". Changes to the code of these \
         unversioned nodes upstream are not noticed: compute."
    );
}

#[test]
fn a_table_which_no_longer_fits_can_be_cleared() {
    let mut graph = sample().to_builder();
    graph.nodes[1].storage = plexure_core::Storage {
        persist: true,
        version: Some("3".into()),
        ..plexure_core::Storage::default()
    };
    let graph = graph.build().unwrap();
    let table = plexure_core::database::table(&graph, NodeId(1), "a.py").unwrap();
    let why = "its table in the database has other columns: change the version of the \
               node, or clear its stored results";
    let mock = Mock::new(graph);
    mock.update(|s| {
        s.engine.set_database(Some(plexure_core::Database {
            annotations: Default::default(),
            disabled: Default::default(),
            results: Box::new(NoResults),
            tables: [(NodeId(1), Err(why.to_owned()))].into(),
            mismatched: [(
                NodeId(1),
                plexure_core::database::Mismatched { table, rows: 2 },
            )]
            .into(),
            data: None,
        }));
        let graph = s.engine.graph().clone();
        s.set_graph(graph);
    });
    let app = PlexureApp::from_snapshot(mock.snapshot()).with_backend(mock.clone());
    let mut harness = harness(app);
    harness.run_steps(3);
    open_details(&mut harness, "answer, with warnings");
    harness.get_by_label_contains(
        "or clear its stored results. Clear its stored results to start a new table \
         (this deletes its 2 rows).",
    );
    let clear = harness.get_by_label("clear answer");
    assert!(!clear.accesskit_node().is_disabled());
    clear.hover();
    harness.run_steps(40);
    harness.get_by_label_contains("no longer fits and start a new one");
    harness.get_by_label("clear answer").click();
    harness.run_steps(3);
    harness.get_by_label_contains(
        "The table of this version of answer no longer fits; clearing deletes its 2 rows \
         and makes a new one.",
    );
    harness.get_by_label("Clear results").click();
    harness.run();
    assert_eq!(mock.calls(), ["clear 1"]);
}

#[test]
fn db_nodes_with_files_say_where_they_are() {
    let mut graph = sample().to_builder();
    let storage = plexure_core::Storage {
        persist: true,
        version: Some("1".into()),
        ..plexure_core::Storage::default()
    };
    graph.nodes[1].storage = storage;
    graph.nodes[1].stored_as = Some(plexure_core::ResultKind::Array);
    let graph = graph.build().unwrap();
    let mock = Mock::new(graph);
    mock.update(|s| s.data_storage = Some("/data/files".into()));
    let app = PlexureApp::from_snapshot(mock.snapshot()).with_backend(mock.clone());
    let mut harness = harness(app);
    harness.run_steps(3);
    open_details(&mut harness, "answer");
    harness.get_by_label_contains("Data storage: /data/files");
    harness.get_by_label("clear answer").click();
    harness.run_steps(3);
    harness.get_by_label_contains("removed for all who share it, with their files.");
}

#[derive(Debug)]
struct NoResults;

impl plexure_core::Results for NoResults {
    fn annotations(
        &mut self,
        _: &plexure_core::annotations::Table,
    ) -> Result<Vec<plexure_core::annotations::Row>, String> {
        Ok(Vec::new())
    }

    fn drafts(
        &mut self,
        _: &plexure_core::annotations::Table,
    ) -> Result<Vec<plexure_core::annotations::Draft>, String> {
        Ok(Vec::new())
    }

    fn put_draft(
        &mut self,
        _: &plexure_core::annotations::Table,
        _: &plexure_core::annotations::Draft,
    ) -> Result<i64, String> {
        Ok(1)
    }

    fn remove_draft(&mut self, _: &plexure_core::annotations::Table, _: i64) -> Result<(), String> {
        Ok(())
    }

    fn save_drafts(
        &mut self,
        _: &plexure_core::annotations::Table,
    ) -> Result<Vec<plexure_core::annotations::Row>, String> {
        Ok(Vec::new())
    }

    fn revert_drafts(&mut self, _: &plexure_core::annotations::Table) -> Result<(), String> {
        Ok(())
    }

    fn load(
        &mut self,
        _: &plexure_core::database::Table,
        _: &[plexure_core::database::Cell],
    ) -> Result<
        Option<(
            plexure_core::database::Stored,
            plexure_core::protocol::Files,
        )>,
        String,
    > {
        Ok(None)
    }
    fn save(
        &mut self,
        _: &plexure_core::database::Table,
        _: &[plexure_core::database::Cell],
        _: &plexure_core::database::Stored,
        _: &plexure_core::protocol::Files,
    ) -> Result<(), String> {
        Ok(())
    }
    fn discard(&mut self, _: &plexure_core::database::Table, _: &plexure_core::database::Stored) {}
    fn clear(&mut self, _: &plexure_core::database::Table) -> Result<(), String> {
        Ok(())
    }
    fn count(&mut self, _: &plexure_core::database::Table) -> Result<u64, String> {
        Ok(0)
    }
    fn read(
        &mut self,
        _: &plexure_core::database::Table,
        _: Option<(usize, bool)>,
        _: u64,
        _: Option<u64>,
    ) -> Result<Vec<Vec<plexure_core::database::Cell>>, String> {
        Ok(Vec::new())
    }
    fn read_keys(
        &mut self,
        _: &plexure_core::database::Table,
        _: Option<(usize, bool)>,
        _: u64,
        _: Option<u64>,
    ) -> Result<Vec<Vec<plexure_core::database::Cell>>, String> {
        Ok(Vec::new())
    }
}

/// A database with two rows of whatever table, until it is cleared.
#[derive(Debug, Default)]
struct TwoRows {
    cleared: bool,
}

impl plexure_core::Results for TwoRows {
    fn annotations(
        &mut self,
        _: &plexure_core::annotations::Table,
    ) -> Result<Vec<plexure_core::annotations::Row>, String> {
        Ok(Vec::new())
    }

    fn drafts(
        &mut self,
        _: &plexure_core::annotations::Table,
    ) -> Result<Vec<plexure_core::annotations::Draft>, String> {
        Ok(Vec::new())
    }

    fn put_draft(
        &mut self,
        _: &plexure_core::annotations::Table,
        _: &plexure_core::annotations::Draft,
    ) -> Result<i64, String> {
        Ok(1)
    }

    fn remove_draft(&mut self, _: &plexure_core::annotations::Table, _: i64) -> Result<(), String> {
        Ok(())
    }

    fn save_drafts(
        &mut self,
        _: &plexure_core::annotations::Table,
    ) -> Result<Vec<plexure_core::annotations::Row>, String> {
        Ok(Vec::new())
    }

    fn revert_drafts(&mut self, _: &plexure_core::annotations::Table) -> Result<(), String> {
        Ok(())
    }

    fn load(
        &mut self,
        _: &plexure_core::database::Table,
        _: &[plexure_core::database::Cell],
    ) -> Result<
        Option<(
            plexure_core::database::Stored,
            plexure_core::protocol::Files,
        )>,
        String,
    > {
        Ok(None)
    }
    fn save(
        &mut self,
        _: &plexure_core::database::Table,
        _: &[plexure_core::database::Cell],
        _: &plexure_core::database::Stored,
        _: &plexure_core::protocol::Files,
    ) -> Result<(), String> {
        Ok(())
    }
    fn discard(&mut self, _: &plexure_core::database::Table, _: &plexure_core::database::Stored) {}
    fn read_keys(
        &mut self,
        table: &plexure_core::database::Table,
        sort: Option<(usize, bool)>,
        offset: u64,
        limit: Option<u64>,
    ) -> Result<Vec<Vec<plexure_core::database::Cell>>, String> {
        let rows = self.read(table, sort, offset, limit)?;
        // The fields but the result, which is all there is to these.
        Ok(rows
            .into_iter()
            .map(|mut row| {
                row.truncate(table.columns.len());
                row
            })
            .collect())
    }

    fn clear(&mut self, _: &plexure_core::database::Table) -> Result<(), String> {
        self.cleared = true;
        Ok(())
    }
    fn count(&mut self, _: &plexure_core::database::Table) -> Result<u64, String> {
        Ok(if self.cleared { 0 } else { 2 })
    }
    fn read(
        &mut self,
        table: &plexure_core::database::Table,
        _: Option<(usize, bool)>,
        offset: u64,
        _: Option<u64>,
    ) -> Result<Vec<Vec<plexure_core::database::Cell>>, String> {
        use plexure_core::ValueType;
        use plexure_core::database::Cell;
        let rows = if self.cleared { 0 } else { 2 };
        Ok((offset..rows)
            .map(|row| {
                let cell = |ty| match ty {
                    ValueType::Float => Cell::Real(row as f64 + 0.5),
                    ValueType::Int | ValueType::Bool => Cell::Int(row as i64),
                    ValueType::Str | ValueType::Path => Cell::Text(format!("row {row}")),
                };
                table.fields.iter().map(|f| cell(f.ty)).collect()
            })
            .collect())
    }
}

#[test]
fn the_float_format_of_a_table_tab_applies_to_float_columns_only() {
    let mut graph = sample().to_builder();
    let node = NodeId(1);
    graph.nodes[node.0].storage = plexure_core::Storage {
        persist: true,
        version: Some("1".into()),
        ..plexure_core::Storage::default()
    };
    graph.nodes[1].returns = "float".into();
    graph.nodes[1]
        .inputs
        .push(input("which", "int", Binding::Implicit));
    let graph = graph.build().unwrap();
    let table = plexure_core::database::table(&graph, node, "a.py").unwrap();
    let mock = Mock::new(graph);
    mock.update(|s| {
        s.engine.set_database(Some(plexure_core::Database {
            annotations: Default::default(),
            disabled: Default::default(),
            results: Box::<TwoRows>::default(),
            tables: [(node, Ok(table))].into(),
            mismatched: Default::default(),
            data: None,
        }));
        let graph = s.engine.graph().clone();
        s.set_graph(graph);
    });
    let app = PlexureApp::from_snapshot(mock.snapshot()).with_backend(mock.clone());
    let mut harness = harness(app);
    steps(&mut harness);
    open_details(&mut harness, "answer");
    harness
        .get_by_label("show stored results of answer")
        .click();
    steps(&mut harness);
    steps(&mut harness);
    let row =
        |harness: &Harness<'static, PlexureApp>| harness.state().shown_tables()[0].rows[1].clone();
    let before = row(&harness);
    assert_eq!(before.last().unwrap(), "1.5");
    harness.get_by_label("Floats").click();
    steps(&mut harness);
    harness.get_by_label("float format Fixed decimals").click();
    steps(&mut harness);
    let after = row(&harness);
    assert_eq!(after.last().unwrap(), "1.50");
    // The integer column (the parameter) is as it was.
    assert_eq!(after[..after.len() - 1], before[..before.len() - 1]);
}

#[test]
fn the_stored_results_of_db_nodes_are_shown_as_tables() {
    let mut graph = sample().to_builder();
    let storage = plexure_core::Storage {
        persist: true,
        version: Some("1".into()),
        ..plexure_core::Storage::default()
    };
    let node = NodeId(1);
    graph.nodes[node.0].storage = storage;
    graph.nodes[1].returns = "int".into();
    graph.nodes[1]
        .inputs
        .push(input("which", "int", Binding::Implicit));
    let graph = graph.build().unwrap();
    let table = plexure_core::database::table(&graph, node, "a.py").unwrap();
    let columns: Vec<String> = table.fields.iter().map(|f| f.name.clone()).collect();
    let mock = Mock::new(graph);
    mock.update(|s| {
        s.engine.set_database(Some(plexure_core::Database {
            annotations: Default::default(),
            disabled: Default::default(),
            results: Box::<TwoRows>::default(),
            tables: [(node, Ok(table))].into(),
            mismatched: Default::default(),
            data: None,
        }));
        let graph = s.engine.graph().clone();
        s.set_graph(graph);
    });
    let app = PlexureApp::from_snapshot(mock.snapshot()).with_backend(mock.clone());
    let mut harness = harness(app);
    steps(&mut harness);
    open_details(&mut harness, "answer");
    harness
        .get_by_label("show stored results of answer")
        .click();
    // Its rows can be selected without `select`: they restore the parameters.
    steps(&mut harness);
    steps(&mut harness);
    let shown = harness.state().shown_tables();
    assert_eq!(shown[0].node, "answer (stored)");
    let headers: Vec<&str> = shown[0].headers.iter().map(|(n, _)| n.as_str()).collect();
    assert_eq!(headers, columns);
    assert_eq!(shown[0].rows.len(), 2);
    assert_eq!(shown[0].rows[1].last().unwrap(), "1");

    harness.get_by_label("row 2 of answer (stored)").click();
    steps(&mut harness);
    steps(&mut harness);
    assert!(mock.calls().contains(&"select 1".to_owned()));
    assert_eq!(harness.state().shown_tables()[0].selected, Some(1));
    harness
        .get_by_label("unselect row of answer (stored)")
        .click();
    steps(&mut harness);
    steps(&mut harness);
    assert_eq!(harness.state().shown_tables()[0].selected, None);

    // Clearing empties it.
    mock.update(|s| s.engine.clear_results(node));
    steps(&mut harness);
    steps(&mut harness);
    harness.get_by_label_contains("0 rows");
}

/// A plot of a node which says nothing: interactive.
fn with_interactive_plot() -> (Mock, Harness<'static, PlexureApp>) {
    with_plot_of(plot_graph())
}

fn plot_events(mock: &Mock) -> Vec<PlotEvent> {
    let state = mock.0.borrow();
    state
        .frame_queries
        .iter()
        .flat_map(|q| q.events.clone())
        .collect()
}

#[test]
fn interactive_plots_are_drawn_at_the_size_of_their_tab() {
    let (mock, harness) = with_interactive_plot();
    let shown = harness.state().shown_images()[0].clone();
    let state = mock.0.borrow();
    assert!(state.image_queries.is_empty());
    let query = &state.frame_queries[0];
    assert!(query.full);
    let ppp = harness.ctx.pixels_per_point();
    assert!((query.width as f32 - shown.view.width() * ppp).abs() <= 1.0);
    assert!((query.height as f32 - shown.view.height() * ppp).abs() <= 1.0);
    // Once it has the picture, nothing more is asked.
    assert_eq!(state.frame_queries.len(), 1);
    assert_eq!(shown.plot.unwrap().frames, 1);
}

#[test]
fn the_mouse_and_toolbar_go_to_an_interactive_plot() {
    let (mock, mut harness) = with_interactive_plot();
    harness.get_by_label("pan plot").click();
    steps(&mut harness);
    assert_eq!(plot_events(&mock), [PlotEvent::Pan]);
    let shown = harness.state().shown_images()[0].clone();
    assert_eq!(shown.plot.unwrap().mode, ToolMode::Pan);

    let from = shown.view.center();
    let to = from + egui::vec2(40.0, 10.0);
    harness.drag_at(from);
    harness.step();
    harness.hover_at(to);
    harness.step();
    harness.drop_at(to);
    steps(&mut harness);
    let at = |pos: egui::Pos2| pos - shown.view.min;
    let events = plot_events(&mock);
    let press = events
        .iter()
        .position(|e| matches!(e, PlotEvent::Press { button: 1, .. }))
        .unwrap();
    let PlotEvent::Press { x, y, .. } = events[press] else {
        unreachable!()
    };
    assert_eq!((x, y), (at(from).x, at(from).y));
    assert!(events[press..].contains(&PlotEvent::Release {
        x: at(to).x,
        y: at(to).y,
        button: 1
    }));

    harness.hover_at(from);
    harness.event(egui::Event::Text("a".into()));
    steps(&mut harness);
    let down = |e: &PlotEvent| matches!(e, PlotEvent::Key { key, down: true, .. } if key == "a");
    assert!(plot_events(&mock).iter().any(down));
}

#[test]
fn panning_is_previewed_and_events_wait_for_the_answer() {
    let (mock, mut harness) = with_interactive_plot();
    harness.get_by_label("pan plot").click();
    steps(&mut harness);
    let before = mock.0.borrow().frame_queries.len();
    mock.0.borrow_mut().hold_frames = true;
    let from = harness.state().shown_images()[0].view.center();
    harness.drag_at(from);
    harness.step();
    for i in 1..5 {
        harness.hover_at(from + egui::vec2(10.0 * i as f32, 0.0));
        harness.step();
    }
    // One request until it is answered, and the picture moves meanwhile.
    assert_eq!(mock.0.borrow().frame_queries.len(), before + 1);
    assert!(
        harness.state().shown_images()[0]
            .plot
            .as_ref()
            .unwrap()
            .preview
    );
    mock.0.borrow_mut().hold_frames = false;
    harness.drop_at(from + egui::vec2(40.0, 0.0));
    steps(&mut harness);
    // The motions meanwhile were merged.
    let state = mock.0.borrow();
    let next = &state.frame_queries[before + 1].events;
    let motions = next
        .iter()
        .filter(|e| matches!(e, PlotEvent::Motion { .. }));
    assert_eq!(motions.count(), 1);
    drop(state);
    assert!(
        !harness.state().shown_images()[0]
            .plot
            .as_ref()
            .unwrap()
            .preview
    );
}

#[test]
fn the_bar_switches_between_interactive_and_picture() {
    let (mock, mut harness) = with_interactive_plot();
    assert!(has(&harness, "home plot"));
    // The choices of a picture are not for interactive plots.
    assert!(!has(&harness, "backend svg plot"));
    assert!(disabled(&harness, "defaults plot"));

    choose(&mut harness, "interactive plot");
    assert!(!has(&harness, "home plot"));
    assert_eq!(mock.0.borrow().image_queries.len(), 1);
    choose(&mut harness, "resolution fixed plot");
    assert!(has(&harness, "plot width"));
    // SVG has no resolution.
    choose(&mut harness, "backend svg plot");
    assert!(!has(&harness, "resolution fixed plot"));

    choose(&mut harness, "defaults plot");
    assert!(has(&harness, "home plot"));
    assert!(!has(&harness, "backend svg plot"));
}

#[test]
fn layout_and_aspect_are_chosen_in_the_bar_of_an_interactive_plot_only() {
    let (mock, mut harness) = with_interactive_plot();
    assert!(has(&harness, "Layout: As drawn"));
    assert!(has(&harness, "Aspect: As drawn"));
    {
        let state = mock.0.borrow();
        let last = state.frame_queries.last().unwrap();
        assert_eq!((last.layout, last.aspect), Default::default());
    }
    let asked = mock.0.borrow().frame_queries.len();
    choose(&mut harness, "Aspect: As drawn");
    choose(&mut harness, "aspect EqualFill plot");
    choose(&mut harness, "Layout: As drawn");
    choose(&mut harness, "layout Tight plot");
    {
        let state = mock.0.borrow();
        assert!(state.frame_queries.len() > asked);
        let last = state.frame_queries.last().unwrap();
        assert_eq!(last.layout, PlotLayout::Tight);
        assert_eq!(last.aspect, PlotAspect::EqualFill);
        assert!(last.full);
    }
    // A picture takes none of it, and keeps the choice for later.
    choose(&mut harness, "interactive plot");
    assert!(!has(&harness, "Layout: Tight"));
    assert!(!has(&harness, "Aspect: Equal, filling the area"));
    choose(&mut harness, "interactive plot");
    assert!(has(&harness, "Layout: Tight"));
    assert!(has(&harness, "Aspect: Equal, filling the area"));
}

#[test]
fn plotnine_lays_out_its_plots_itself() {
    let (mock, mut harness) = with_interactive_plot();
    mock.0.borrow_mut().own_layout = true;
    choose(&mut harness, "home plot");
    assert!(disabled(&harness, "Layout: As drawn"));
    assert!(!disabled(&harness, "Aspect: As drawn"));
}

#[test]
fn layout_and_aspect_are_as_they_were_after_a_restart() {
    let mock = of_file(plot_graph());
    let memory = Memory::default();
    let mut harness = started(&mock, &memory);
    let run = mock.run_of(0);
    finish_plot(&mock, run);
    steps(&mut harness);
    harness.get_by_label("show plot of plot").click();
    steps(&mut harness);
    choose(&mut harness, "Aspect: As drawn");
    choose(&mut harness, "aspect Free plot");
    drop(harness);

    mock.0.borrow_mut().frame_queries.clear();
    let mut harness = started(&mock, &memory);
    steps(&mut harness);
    assert!(has(&harness, "Aspect: Free"));
    let state = mock.0.borrow();
    assert_eq!(state.frame_queries.last().unwrap().aspect, PlotAspect::Free);
}

#[test]
fn back_and_forward_need_somewhere_to_go() {
    let (mock, mut harness) = with_interactive_plot();
    assert!(disabled(&harness, "back plot"));
    assert!(disabled(&harness, "forward plot"));
    mock.0.borrow_mut().history = (true, false);
    choose(&mut harness, "home plot");
    assert!(!disabled(&harness, "back plot"));
    assert!(disabled(&harness, "forward plot"));
}

#[test]
fn failing_callbacks_and_timers_of_interactive_plots() {
    let (mock, mut harness) = with_interactive_plot();
    mock.0.borrow_mut().frame_error = Some("ValueError: in a callback".into());
    mock.0.borrow_mut().timer_ms = Some(1);
    harness.get_by_label("home plot").click();
    steps(&mut harness);
    // Time passes with the steps, so ticks are asked for.
    assert!(plot_events(&mock).contains(&PlotEvent::Tick));
    assert!(has(&harness, "ValueError: in a callback"));
    mock.0.borrow_mut().frame_error = None;
    mock.0.borrow_mut().timer_ms = None;
    steps(&mut harness);
    // Kept until dismissed.
    harness.get_by_label("dismiss the error of plot").click();
    steps(&mut harness);
    assert!(!has(&harness, "ValueError: in a callback"));
}

/// k (an int with a step), mode (choices of floats); n(k, mode); bounds(n)
/// -> Parameter[float]; select(bounds)
fn limited() -> Graph {
    let mut g = GraphBuilder::new();
    let k = g.add_parameter("int", Some("k".into()));
    g.parameters[k.0].limits = Limits {
        min: Some("1".into()),
        max: Some("9".into()),
        step: Some("2".into()),
        default: Some("3".into()),
        ..Limits::default()
    };
    let mode = g.add_parameter("float", Some("mode".into()));
    g.parameters[mode.0].limits = Limits {
        choices: Some(vec![
            ValueChoice {
                label: "Fast".into(),
                value: "0.1".into(),
            },
            ValueChoice {
                label: "Exact".into(),
                value: "0.001".into(),
            },
        ]),
        ..Limits::default()
    };
    let n = g
        .add_node(
            "n",
            None,
            vec![
                input("k", "int", Binding::Parameter { parameter: k }),
                input("mode", "float", Binding::Parameter { parameter: mode }),
            ],
            "int",
        )
        .unwrap();
    let x = input("x", "int", Binding::Node { node: n });
    let bounds = g
        .add_node("bounds", None, vec![x], "Parameter[str]")
        .unwrap();
    let p = g.add_parameter("str", Some("bounds".into()));
    g.parameters[p.0].source = Some(bounds);
    let t = input("t", "str", Binding::Parameter { parameter: p });
    g.add_node("select", None, vec![t], "int").unwrap();
    g.build().unwrap()
}

fn value_of(mock: &Mock, label: &str) -> Option<String> {
    let state = mock.0.borrow();
    let graph = state.engine.graph();
    let params = state.engine.params();
    let param = params
        .iter()
        .find(|p| graph.parameter_label(p.key) == label);
    param.expect("there is such a parameter").state.text.clone()
}

#[test]
fn a_step_has_arrows_as_buttons_and_keys() {
    let (mock, mut harness) = connected(limited());
    assert_eq!(value_of(&mock, "k").as_deref(), Some("3"));
    tick(&mut harness, "k");
    harness.get_by_label("increase k").click();
    steps(&mut harness);
    assert_eq!(value_of(&mock, "k").as_deref(), Some("5"));
    harness.get_by_label("decrease k").click();
    steps(&mut harness);
    assert_eq!(value_of(&mock, "k").as_deref(), Some("3"));
    // Only a step gives arrows.
    assert!(!has(&harness, "increase mode"));

    harness.get_by_label("value of k").focus();
    steps(&mut harness);
    for expected in ["5", "7", "9", "9"] {
        harness.key_press(egui::Key::ArrowUp);
        steps(&mut harness);
        assert_eq!(value_of(&mock, "k").as_deref(), Some(expected));
        let field = harness.get_by_label("value of k");
        assert_eq!(field.accesskit_node().value().as_deref(), Some(expected));
        assert!(field.accesskit_node().is_focused());
    }
    harness.key_press(egui::Key::ArrowDown);
    steps(&mut harness);
    assert_eq!(value_of(&mock, "k").as_deref(), Some("7"));
}

#[test]
fn what_is_not_a_multiple_of_the_step_can_be_typed() {
    let (mock, mut harness) = connected(limited());
    tick(&mut harness, "k");
    harness.get_by_label("value of k").focus();
    steps(&mut harness);
    harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    harness.get_by_label("value of k").type_text("4");
    steps(&mut harness);
    // An arrow steps from what is typed.
    harness.key_press(egui::Key::ArrowUp);
    steps(&mut harness);
    assert_eq!(value_of(&mock, "k").as_deref(), Some("6"));
}

#[test]
fn value_choices_are_made_in_a_dropdown_by_their_labels() {
    let (mock, mut harness) = connected(limited());
    tick(&mut harness, "mode");
    harness.get_by_label("value of mode").click();
    steps(&mut harness);
    harness.get_by_label("mode: Exact").click();
    steps(&mut harness);
    assert_eq!(mock.calls(), ["set mode Some(\"Exact\")"]);
}

#[test]
fn a_defined_parameter_waits_for_its_node() {
    let (mock, mut harness) = connected(limited());
    let disabled = |harness: &Harness<'static, PlexureApp>| {
        let field = harness.get_by_label("value of bounds");
        field.accesskit_node().is_disabled()
    };
    assert!(disabled(&harness));
    tick(&mut harness, "mode");
    harness.get_by_label("value of mode").click();
    steps(&mut harness);
    harness.get_by_label("mode: Fast").click();
    steps(&mut harness);
    let run = mock.run_of(0);
    mock.update(|s| s.engine.done(run, Output::default()));
    let run = mock.run_of(1);
    let limits = Limits {
        max_length: Some(3),
        ..Limits::default()
    };
    mock.update(|s| {
        let output = Output {
            parameter: Some(Box::new(limits)),
            ..Output::default()
        };
        s.engine.done(run, output);
    });
    steps(&mut harness);
    tick(&mut harness, "bounds");
    assert!(!disabled(&harness));
    assert!(!has(&harness, "invalid"));
    type_into(&mut harness, "bounds", "long");
    assert!(has(&harness, "invalid"));
}

/// `channels() -> Parameter[int] | None` and `pick(c=channels)`.
fn optional_channels() -> Graph {
    let mut g = GraphBuilder::new();
    let channels = g
        .add_node("channels", None, vec![], "Parameter[int] | None")
        .unwrap();
    let p = g.add_parameter("int", Some("channels".into()));
    g.parameters[p.0].source = Some(channels);
    g.parameters[p.0].optional = true;
    let c = input("c", "int | None", Binding::Parameter { parameter: p });
    g.add_node("pick", None, vec![c], "int").unwrap();
    g.build().unwrap()
}

#[test]
fn a_parameter_its_node_returned_none_for_is_grayed_and_cannot_be_entered() {
    let (mock, mut harness) = connected(optional_channels());
    let disabled = |harness: &Harness<'static, PlexureApp>| {
        let field = harness.get_by_label("value of channels");
        field.accesskit_node().is_disabled()
    };
    let in_use = |mock: &Mock| {
        let state = mock.0.borrow();
        let key = ParamKey::Explicit {
            parameter: ParamId(0),
        };
        state.engine.graph().parameter_in_use(key)
    };
    let run = mock.run_of(0);
    mock.update(|s| s.engine.done(run, Output::default()));
    steps(&mut harness);
    // Still there, so that nothing moves.
    assert!(disabled(&harness) && !in_use(&mock));

    mock.update(|s| s.engine.recompute(NodeId(0)));
    let run = mock.run_of(0);
    mock.update(|s| {
        let output = Output {
            parameter: Some(Box::default()),
            ..Output::default()
        };
        s.engine.done(run, output);
    });
    steps(&mut harness);
    tick(&mut harness, "channels");
    assert!(!disabled(&harness) && in_use(&mock));
}

#[test]
fn highlighting_follows_definitions_when_chosen() {
    use Relation::{Selected, Upstream};
    let (_, mut harness) = connected(limited());
    click_name(&mut harness, "select");
    toggle(&mut harness, "Highlight related");
    let bounds = ParamKey::Explicit {
        parameter: ParamId(2),
    };
    assert_eq!(
        harness.state().highlight(),
        highlighted(&[(bounds, Upstream)], &[(2, Selected)])
    );
    choose_highlight(&mut harness, "Parameter definitions");
    let explicit = |i| ParamKey::Explicit {
        parameter: ParamId(i),
    };
    assert_eq!(
        harness.state().highlight(),
        highlighted(
            &[
                (explicit(0), Upstream),
                (explicit(1), Upstream),
                (bounds, Upstream)
            ],
            &[(0, Upstream), (1, Upstream), (2, Selected)]
        )
    );
}

/// A node whose rows set `sample` (column `a`) and `other` (column `b`).
fn with_selectable_table() -> (Mock, Harness<'static, PlexureApp>) {
    let mut g = GraphBuilder::new();
    let frame = g
        .add_node("frame", None, vec![], "polars.DataFrame")
        .unwrap();
    let selectors = ["a", "b"].map(|column| plexure_core::Selector {
        column: column.into(),
        parameter: g.add_parameter("int", Some(format!("sample {column}"))),
    });
    g.nodes[frame.0].select = selectors.into();
    let (mock, mut harness) = connected(g.build().unwrap());
    let run = mock.run_of(0);
    let column = |name: &str| Column {
        name: name.into(),
        dtype: "Int64".into(),
    };
    mock.update(|s| {
        s.engine.done(
            run,
            Output {
                text: format!("{ROWS} rows × 2 columns"),
                ty: "DataFrame".into(),
                table: Some(TableInfo {
                    rows: ROWS,
                    array: false,
                    columns: [column("a"), column("b")].into(),
                }),
                ..Output::default()
            },
        )
    });
    steps(&mut harness);
    harness.get_by_label("show table of frame").click();
    steps(&mut harness);
    (mock, harness)
}

/// The values of the parameters in the tab of the data frame, which is a scope
/// of its own: what selecting a row sets goes there.
fn values(mock: &Mock) -> Vec<Option<String>> {
    let snapshot = mock.snapshot();
    let params = match snapshot.contexts.first() {
        Some(tab) => tab.params.clone(),
        None => snapshot.params,
    };
    params.into_iter().map(|p| p.state.text).collect()
}

fn selected_row(harness: &Harness<'static, PlexureApp>) -> Option<usize> {
    harness.state().shown_tables()[0].selected
}

#[test]
fn selecting_a_row_sets_its_parameters_and_highlights_it() {
    let (mock, mut harness) = with_selectable_table();
    assert_eq!(selected_row(&harness), None);
    harness.get_by_label("row 3 of frame").click();
    steps(&mut harness);
    assert_eq!(values(&mock), [Some("2".into()), Some("2".into())]);
    assert_eq!(selected_row(&harness), Some(2));

    // Clicking it again does nothing.
    harness.get_by_label("row 3 of frame").click();
    steps(&mut harness);
    assert_eq!(calls_starting(&mock, "select"), ["select 2"]);

    harness.get_by_label("row 5 of frame").click();
    steps(&mut harness);
    assert_eq!(values(&mock), [Some("4".into()), Some("4".into())]);
    assert_eq!(selected_row(&harness), Some(4));

    // The values stay.
    harness.get_by_label("unselect row of frame").click();
    steps(&mut harness);
    assert_eq!(values(&mock), [Some("4".into()), Some("4".into())]);
    assert_eq!(selected_row(&harness), None);
}

#[test]
fn typing_another_value_removes_the_highlight() {
    let (mock, mut harness) = with_selectable_table();
    harness.get_by_label("row 3 of frame").click();
    steps(&mut harness);
    // The tab follows the scope shown: the row was selected there.
    type_into(&mut harness, "sample a", "7");
    assert_eq!(values(&mock), [Some("27".into()), Some("2".into())]);
    assert_eq!(selected_row(&harness), None);
}

#[test]
fn tables_of_nodes_without_select_cannot_be_selected_in() {
    let (_, harness) = with_table();
    assert!(harness.query_by_label("row 1 of frame").is_none());
    assert!(harness.query_by_label("unselect row of frame").is_none());
}

#[test]
fn long_runs_show_progress_and_can_be_cancelled() {
    let mut g = GraphBuilder::new();
    let input = |name: &str, binding| Input {
        name: name.into(),
        ty: "object".into(),
        binding,
        default: None,
        choices: None,
        transform: None,
        overrides: Vec::new(),
    };
    let inputs = vec![
        input("report", Binding::Progress),
        input("stop", Binding::Cancel),
    ];
    g.add_node("slow", None, inputs, "int").unwrap();
    let (mock, mut harness) = connected(g.build().unwrap());
    let run = mock.run_of(0);
    mock.update(|s| s.engine.progress(run, 1.0, Some(4.0), 1.0));
    steps(&mut harness);
    // In the Runs panel and the output table.
    assert_eq!(harness.query_all_by_label_contains("25% (1/4)").count(), 2);

    // Both places have a button; this is that of the output table.
    harness.get_by_label("cancel slow").click();
    steps(&mut harness);
    assert!(has(&harness, "cancelling…"));
    mock.update(|s| s.engine.cancelled(run));
    steps(&mut harness);
    assert!(has(&harness, "cancelled"));

    harness.get_by_label("run slow again").click();
    steps(&mut harness);
    harness.get_by_label("cancel running slow").click();
    steps(&mut harness);
    assert!(has(&harness, "cancelling…"));
}

/// Every file, written that many times.
struct Written(std::sync::Arc<std::sync::atomic::AtomicU32>);

impl plexure_core::FileStamps for Written {
    fn stamp(&self, _: &str) -> Option<String> {
        Some(
            self.0
                .load(std::sync::atomic::Ordering::Relaxed)
                .to_string(),
        )
    }
}

#[test]
fn a_result_older_than_a_file_which_is_not_watched_is_marked_as_outdated() {
    let mut g = GraphBuilder::new();
    let slow = g.add_node("slow", None, vec![], "dict").unwrap();
    g.nodes[slow.0].displayable = true;
    let (mock, mut harness) = connected(g.build().unwrap());
    let written = std::sync::Arc::new(std::sync::atomic::AtomicU32::new(0));
    let run = mock.run_of(0);
    mock.update(|s| {
        s.engine.set_file_stamps(Box::new(Written(written.clone())));
        let output = Output {
            text: "{}".into(),
            ty: "dict".into(),
            tree: true,
            files: plexure_core::protocol::Files {
                unwatched: [("/log".into(), Some("0".into()))].into(),
                ..Default::default()
            },
            ..Output::default()
        };
        s.engine.done(run, output);
    });
    steps(&mut harness);
    harness.get_by_label("show value of slow").click();
    steps(&mut harness);
    steps(&mut harness);
    let outdated = "`/log` changed since";
    assert!(!has(&harness, "details of slow, with warnings"));
    harness.get_by_label("recompute in slow").hover();
    steps(&mut harness);
    assert!(harness.query_by_label_contains(outdated).is_none());

    written.store(1, std::sync::atomic::Ordering::Relaxed);
    mock.update(|s| assert!(s.engine.check_files()));
    steps(&mut harness);
    // In the tab, whose result stays.
    harness.get_by_label_contains(outdated);
    // And in the outputs.
    open_details(&mut harness, "slow, with warnings");
    assert!(harness.query_all_by_label_contains(outdated).count() > 0);
    harness.get_by_label("recompute slow").click();
    steps(&mut harness);
    assert_eq!(mock.calls().last().unwrap(), "recompute 0");
}

#[test]
fn a_tab_without_values_has_recompute_and_confirm() {
    let mut g = GraphBuilder::new();
    let costly = g.add_node("costly", None, vec![], "dict").unwrap();
    g.nodes[costly.0].displayable = true;
    g.nodes[costly.0].confirm = true;
    let (mock, mut harness) = connected(g.build().unwrap());
    harness.get_by_label("confirm running costly").click();
    steps(&mut harness);
    let run = mock.run_of(0);
    finish(&mock, run, true);
    steps(&mut harness);
    harness.get_by_label("show value of costly").click();
    steps(&mut harness);
    steps(&mut harness);
    // Computed again: blocked, so the tab has Confirm.
    mock.update(|s| s.engine.recompute(NodeId(0)));
    steps(&mut harness);
    harness.get_by_label("confirm in costly").click();
    steps(&mut harness);
    mock.run_of(0);
    harness.get_by_label("recompute in costly").click();
    steps(&mut harness);
    assert_eq!(mock.calls().last().unwrap(), "recompute 0");
}

#[test]
fn calls_are_confirmed_in_the_runs_panel_or_the_row() {
    let mut g = GraphBuilder::new();
    let costly = g.add_node("costly", None, vec![], "dict").unwrap();
    g.nodes[costly.0].displayable = true;
    g.nodes[costly.0].confirm = true;
    let (mock, mut harness) = connected(g.build().unwrap());
    assert!(has(&harness, "needs confirmation"));
    harness.get_by_label("costly: blocked");

    harness.get_by_label("confirm running costly").click();
    steps(&mut harness);
    let run = mock.run_of(0);
    finish(&mock, run, true);
    steps(&mut harness);
    harness.get_by_label("show value of costly").click();
    steps(&mut harness);
    steps(&mut harness);

    // The previous result stays, said to be outdated.
    mock.update(|s| s.engine.recompute(NodeId(0)));
    steps(&mut harness);
    assert!(has(
        &harness,
        "costly is outdated: waiting for confirmation"
    ));
    harness.get_by_label("confirm costly").click();
    steps(&mut harness);
    assert!(!has(&harness, "needs confirmation"));
    mock.run_of(0);
}

#[test]
fn an_action_is_done_once_confirmed_and_has_no_tab() {
    let mut g = GraphBuilder::new();
    let upload = g.add_node("upload", None, vec![], "None").unwrap();
    g.nodes[upload.0].confirm = true;
    let (mock, mut harness) = connected(g.build().unwrap());
    harness.get_by_label("confirm upload").click();
    steps(&mut harness);
    let run = mock.run_of(0);
    mock.update(|s| {
        let output = Output {
            text: "None".into(),
            ty: "NoneType".into(),
            ..Output::default()
        };
        s.engine.done(run, output)
    });
    steps(&mut harness);
    assert!(has(&harness, "done"));
    assert!(!has(&harness, "unsupported data type: None"));
    assert_eq!(count_of(&harness, "show value of upload"), 0);
}

#[test]
fn a_call_asked_for_by_an_override_can_be_confirmed() {
    let mut g = GraphBuilder::new();
    let method = g.add_parameter("str", Some("method".into()));
    let input = |name: &str, binding| plexure_core::Input {
        name: name.into(),
        ty: "str".into(),
        binding,
        default: None,
        choices: None,
        transform: None,
        overrides: Vec::new(),
    };
    let own = input("method", Binding::Parameter { parameter: method });
    let c = g.add_node("c", None, vec![own], "int").unwrap();
    g.nodes[c.0].confirm = true;
    let mut through = input("x", Binding::Node { node: c });
    through.overrides = vec![plexure_core::Override {
        key: ParamKey::Explicit { parameter: method },
        value: "exact".into(),
    }];
    g.add_node("a", None, vec![through], "int").unwrap();
    let (mock, mut harness) = connected(g.build().unwrap());
    let key = ParamKey::Explicit { parameter: method };
    mock.update(|s| s.engine.set_parameter(key, Some("fast".into())));
    steps(&mut harness);

    // The user's own call.
    harness.get_by_label("confirm c").click();
    steps(&mut harness);
    finish(&mock, mock.run_of(0), true);
    steps(&mut harness);
    // The one of the override: on the rows of both, and in Runs.
    assert!(has(&harness, "waiting for confirmation of c"));
    harness.get_by_label("confirm running c for a");
    harness.get_by_label("confirm a");
    harness.get_by_label("confirm c for a").click();
    steps(&mut harness);
    mock.run_of(0);
    assert!(!has(&harness, "waiting for confirmation of c"));
}

#[test]
fn the_runs_tab_lists_what_is_still_to_start() {
    let mut g = GraphBuilder::new();
    let up = g.add_node("up", None, vec![], "int").unwrap();
    let from = plexure_core::graph::Input {
        name: "u".into(),
        ty: "int".into(),
        binding: plexure_core::graph::Binding::Node { node: up },
        default: None,
        choices: None,
        transform: None,
        overrides: Vec::new(),
    };
    g.add_node("down", None, vec![from], "int").unwrap();
    g.add_node("other", None, vec![], "int").unwrap();
    let graph = g.build().unwrap();
    let (mock, mut harness) = connected(graph.clone());
    // As after a reload, with one place from the start.
    mock.update(|state| {
        state.engine.set_max_runs(1);
        state.set_graph(graph);
    });
    steps(&mut harness);
    click_tab(&mut harness, "Runs");
    steps(&mut harness);
    harness.get_by_label("up: running");
    harness.get_by_label("other: queued");
    harness.get_by_label("down: waiting for up");
    let run = mock.run_of(0);
    finish(&mock, run, true);
    steps(&mut harness);
    harness.get_by_label("up: done");
    assert!(!has(&harness, "down: waiting for up"));
}

#[test]
fn runs_start_at_the_time_of_day_of_the_zone_shown_in() {
    let mut g = GraphBuilder::new();
    g.add_node("n", None, vec![], "int").unwrap();
    let (mock, mut harness) = connected(g.build().unwrap());
    let run = mock.run_of(0);
    finish(&mock, run, true);
    let record = plexure_core::RunRecord {
        node: "n".into(),
        started_ms: 1_709_296_496_000,
        ..Default::default()
    };
    harness.state_mut().runs.receive(crate::runs_view::RunUpdate::Browser {
        records: vec![record],
        replaces: false,
    });
    let zone = plexure_core::TimeZone::get("Asia/Kathmandu").unwrap();
    harness.state_mut().zone = zone;
    steps(&mut harness);
    let ours = ("n".to_owned(), "18:19:56".to_owned());
    assert!(harness.state().run_times().contains(&ours));
}

#[test]
fn lazy_nodes_are_computed_for_their_tabs_or_on_request() {
    let mut g = GraphBuilder::new();
    let config = g.add_node("config", None, vec![], "dict").unwrap();
    g.nodes[config.0].displayable = true;
    g.nodes[config.0].view = Some(plexure_core::ViewKind::Value);
    g.nodes[config.0].lazy = true;
    let number = g.add_node("number", None, vec![], "int").unwrap();
    g.nodes[number.0].lazy = true;
    let (mock, mut harness) = connected(g.build().unwrap());
    let running = || mock.0.borrow().engine.active().count();
    assert_eq!(running(), 0);
    assert!(has(&harness, "not computed"));

    // The button is there before the result, going by the annotation.
    harness.get_by_label("show value of config").click();
    steps(&mut harness);
    assert_eq!(running(), 1);
    let run = mock.run_of(0);
    finish(&mock, run, true);
    steps(&mut harness);
    steps(&mut harness);

    // Closed, nothing shows it any more.
    harness.get_by_label("show value of config").click();
    steps(&mut harness);
    mock.update(|s| s.engine.recompute(NodeId(0)));
    steps(&mut harness);
    mock.update(|s| s.engine.recompute(NodeId(0)));
    steps(&mut harness);

    harness.get_by_label("compute number").click();
    steps(&mut harness);
    mock.run_of(1);
}

fn set_offline(mock: &Mock, harness: &mut Harness<'static, PlexureApp>, offline: bool) {
    mock.0.borrow_mut().offline = offline;
    steps(harness);
}

#[test]
fn what_needs_the_server_is_disabled_while_it_is_offline() {
    let (mock, mut harness) = connected(sample());
    steps(&mut harness);
    assert!(!has(&harness, "OFFLINE"));
    let needing = ["Reload", "value of scale"];
    for label in needing {
        assert!(!disabled(&harness, label), "{label}");
    }

    set_offline(&mock, &mut harness, true);
    harness.get_by_label_contains("OFFLINE");
    for label in needing {
        assert!(disabled(&harness, label), "{label}");
    }
    // What the page can do by itself.
    assert!(!disabled(&harness, "Dark mode"));
    assert!(!disabled(&harness, "Reset view"));

    set_offline(&mock, &mut harness, false);
    assert!(!has(&harness, "OFFLINE"));
    for label in needing {
        assert!(!disabled(&harness, label), "{label}");
    }
}

#[test]
fn an_offline_table_keeps_its_rows_and_is_fetched_anew_afterwards() {
    let (mock, mut harness) = with_table();
    let queries = || mock.0.borrow().queries.len();
    assert_eq!(queries(), 1);

    set_offline(&mock, &mut harness, true);
    harness.get_by_label("c0 r0");
    assert!(disabled(&harness, "sort by b"));
    // Nothing is asked, also for rows which are not there.
    let bar = harness.get_by_label("scroll table of frame").rect();
    harness.drag_at(bar.center_top() + egui::vec2(0.0, 2.0));
    harness.step();
    harness.hover_at(bar.center_bottom());
    harness.step();
    harness.drop_at(bar.center_bottom());
    steps(&mut harness);
    assert_eq!(queries(), 1);

    set_offline(&mock, &mut harness, false);
    assert_eq!(queries(), 2);
    assert!(!disabled(&harness, "sort by b"));
}

#[test]
fn rows_cannot_be_selected_offline() {
    let (mock, mut harness) = with_selectable_table();
    set_offline(&mock, &mut harness, true);
    harness.get_by_label("c0 r2");
    assert!(harness.query_by_label("row 3 of frame").is_none());
    set_offline(&mock, &mut harness, false);
    harness.get_by_label("row 3 of frame");
}

/// data (a csv file), name (searched recent values), size (searched choices);
/// n(data, name, size)
fn picking() -> Graph {
    let mut g = GraphBuilder::new();
    let data = g.add_parameter("pathlib.Path", Some("data".into()));
    g.parameters[data.0].limits = Limits {
        extensions: vec![".csv".into()],
        ..Limits::default()
    };
    let name = g.add_parameter("str", Some("name".into()));
    g.parameters[name.0].limits = Limits {
        keep_recent: Some(5),
        enable_search: true,
        ..Limits::default()
    };
    let size = g.add_parameter("str", Some("size".into()));
    let choice = |label: &str| ValueChoice {
        label: label.into(),
        value: label.into(),
    };
    g.parameters[size.0].limits = Limits {
        choices: Some(["small", "medium", "large"].map(choice).into()),
        enable_search: true,
        ..Limits::default()
    };
    let inputs = [
        (data, "data", "pathlib.Path"),
        (name, "name", "str"),
        (size, "size", "str"),
    ]
    .map(|(parameter, n, ty)| input(n, ty, Binding::Parameter { parameter }));
    g.add_node("n", None, inputs.into(), "int").unwrap();
    g.build().unwrap()
}

#[test]
fn a_path_is_picked_among_the_files_it_may_be() {
    let (mock, mut harness) = connected(picking());
    tick(&mut harness, "data");
    harness.get_by_label("pick data").click();
    steps(&mut harness);
    assert!(has(&harness, "pick b.csv"));
    open_entry(&mut harness, "pick data/");
    // Only what the parameter takes.
    assert!(!has(&harness, "notes.txt"));
    // A click selects, the button picks.
    harness.get_by_label("pick a.csv").click();
    steps(&mut harness);
    assert_eq!(value_of(&mock, "data"), None);
    harness.get_by_label("Pick file").click();
    steps(&mut harness);
    assert_eq!(value_of(&mock, "data").as_deref(), Some("data/a.csv"));
    assert!(!has(&harness, "pick a.csv"));
    // Where the value is, the next time.
    harness.get_by_label("pick data").click();
    steps(&mut harness);
    assert!(has(&harness, "pick a.csv"));
}

/// A picker of a file below `/work`, in a harness of its own.
fn picker_harness(
    picker: crate::file_picker::FilePicker,
    confined: Option<&str>,
) -> (
    Mock,
    Harness<
        'static,
        (
            crate::file_picker::FilePicker,
            Option<crate::file_picker::Picked>,
        ),
    >,
) {
    let mock = Mock::new(GraphBuilder::new().build().unwrap());
    mock.update(|s| s.confined = confined.map(str::to_owned));
    let free = confined.is_none();
    let mut backend = mock.clone();
    let mut harness = Harness::builder()
        .with_size(egui::vec2(900.0, 700.0))
        .with_accessibility_check(false)
        .with_step_dt(0.01)
        .build_ui_state(
            move |ui, (picker, done): &mut (_, Option<_>)| {
                let ctx = &ui.ctx().clone();
                let around = crate::file_picker::Around {
                    root: Some("/work"),
                    free,
                    recent: &[],
                    offline: false,
                };
                let step = picker.ui(ctx, &around);
                if let Some(query) = step.ask {
                    Backend::ask(&mut backend, ctx, UiQuery::Paths(query));
                }
                for reply in Backend::poll_replies(&mut backend, ctx) {
                    if let UiReply::Paths(listing) = reply {
                        picker.receive(listing);
                    }
                }
                if let Some(Some(picked)) = step.done {
                    *done = Some(picked);
                }
            },
            (picker, None),
        );
    steps_of(&mut harness);
    (mock, harness)
}

fn steps_of<S>(harness: &mut Harness<'static, S>) {
    for _ in 0..4 {
        harness.step();
    }
}

fn file_picker(mode_limits: Limits) -> crate::file_picker::FilePicker {
    let key = ParamKey::Explicit {
        parameter: ParamId(0),
    };
    crate::file_picker::FilePicker::for_parameter(
        key,
        1,
        "data",
        mode_limits,
        None,
    )
}

#[test]
fn typing_a_folder_lists_it_and_tab_completes() {
    let (_, mut harness) = picker_harness(file_picker(Limits::default()), None);
    assert!(has(&harness, "pick data/"));
    assert!(has(&harness, "pick b.csv"));
    let path = harness.get_by_label("path");
    path.focus();
    steps_of(&mut harness);
    harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    harness.get_by_label("path").type_text("/work/da");
    steps_of(&mut harness);
    harness.key_press(egui::Key::Tab);
    steps_of(&mut harness);
    // The folder is entered: listed.
    assert_eq!(
        harness.get_by_label("path").value().as_deref(),
        Some("/work/data/")
    );
    assert!(has(&harness, "pick notes.txt"));
    assert!(has(&harness, "pick a.csv"));
}

#[test]
fn the_filter_narrows_the_listing() {
    let (_, mut harness) = picker_harness(file_picker(Limits::default()), None);
    harness.get_by_label("filter by name").type_text("b.c");
    steps_of(&mut harness);
    assert!(has(&harness, "pick b.csv"));
    assert!(!has(&harness, "pick data/"));
}

#[test]
fn arrow_keys_and_enter_pick() {
    let (_, mut harness) = picker_harness(file_picker(Limits::default()), None);
    // Folders first, so down twice is the file; the filter has the cursor.
    harness.key_press(egui::Key::ArrowDown);
    steps_of(&mut harness);
    harness.key_press(egui::Key::ArrowDown);
    steps_of(&mut harness);
    harness.key_press(egui::Key::Enter);
    steps_of(&mut harness);
    let picked = harness.state().1.clone().expect("picked");
    assert_eq!(picked.path, "b.csv");
    assert_eq!(picked.folder, "/work");
}

#[test]
fn a_double_click_enters_a_folder_and_the_breadcrumb_goes_up() {
    let (_, mut harness) = picker_harness(file_picker(Limits::default()), None);
    // Each event is a frame of its own: they have to be quick.
    let row = harness.get_by_label("pick data/");
    row.click();
    row.click();
    steps_of(&mut harness);
    assert!(has(&harness, "pick notes.txt"));
    assert_eq!(
        harness.get_by_label("path").value().as_deref(),
        Some("/work/data/")
    );
    harness.get_by_label("folder work").click();
    steps_of(&mut harness);
    assert!(has(&harness, "pick b.csv"));
    harness.get_by_label("parent folder").click();
    steps_of(&mut harness);
    assert!(has(&harness, "pick work/"));
    assert_eq!(harness.get_by_label("path").value().as_deref(), Some("/"));
}

#[test]
fn saving_gives_a_folder_and_a_name() {
    let picker = crate::file_picker::FilePicker::for_saving(
        crate::file_picker::Purpose::Root,
        "Save the picture",
        "/work",
        &[".png", ".svg"],
    );
    let (_, mut harness) = picker_harness(picker, None);
    // Files of other kinds are not listed.
    assert!(has(&harness, "pick data/"));
    assert!(!has(&harness, "pick b.csv"));
    harness.get_by_label("name of the file").focus();
    steps_of(&mut harness);
    harness.get_by_label("name of the file").type_text("figure");
    steps_of(&mut harness);
    harness.get_by_label("Save").click();
    steps_of(&mut harness);
    let picked = harness.state().1.clone().expect("picked");
    assert_eq!(picked.path, "/work");
    assert_eq!(picked.name.as_deref(), Some("figure.png"));
}

#[test]
fn a_confined_client_cannot_go_above_the_root() {
    let (_, mut harness) = picker_harness(file_picker(Limits::default()), Some("/work"));
    // At the top: no way up, no parts above it.
    assert!(
        harness
            .get_by_label("parent folder")
            .accesskit_node()
            .is_disabled()
    );
    assert!(!has(&harness, "folder /"));
    harness.get_by_label("path").focus();
    steps_of(&mut harness);
    harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    harness.get_by_label("path").type_text("/project");
    harness.key_press(egui::Key::Enter);
    steps_of(&mut harness);
    // As the server answers: refused, and nothing is listed.
    assert!(!has(&harness, "pick main.py"));
    harness.get_by_label_contains("outside the root");
}

#[test]
fn recent_values_are_searched_picked_and_forgotten() {
    let (mock, mut harness) = connected(picking());
    for text in ["alpha", "beta", "gamma"] {
        harness.get_by_label("value of name").focus();
        steps(&mut harness);
        harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
        type_into(&mut harness, "name", text);
    }
    harness.get_by_label("recent values of name").click();
    steps(&mut harness);
    assert!(has(&harness, "name: alpha"));
    harness.get_by_label("search name").type_text("bt");
    steps(&mut harness);
    assert!(!has(&harness, "name: alpha"));
    harness.get_by_label("name: beta").click();
    steps(&mut harness);
    assert_eq!(value_of(&mock, "name").as_deref(), Some("beta"));

    // Opened again, the search starts anew.
    harness.get_by_label("recent values of name").click();
    steps(&mut harness);
    harness.get_by_label("forget alpha of name").click();
    steps(&mut harness);
    assert!(!has(&harness, "name: alpha"));
    assert!(has(&harness, "name: gamma"));
    assert_eq!(
        mock.calls().last().map(String::as_str),
        Some("forget alpha")
    );
}

#[test]
fn choices_are_searched() {
    let (mock, mut harness) = connected(picking());
    tick(&mut harness, "size");
    harness.get_by_label("value of size").click();
    steps(&mut harness);
    harness.get_by_label("search size").type_text("md");
    steps(&mut harness);
    assert!(has(&harness, "size: medium"));
    assert!(!has(&harness, "size: small"));
    // Enter takes the best match.
    harness.key_press(egui::Key::Enter);
    steps(&mut harness);
    assert_eq!(value_of(&mock, "size").as_deref(), Some("medium"));
    assert!(!has(&harness, "size: medium"));

    harness.get_by_label("value of size").click();
    steps(&mut harness);
    harness.get_by_label("size: large").click();
    steps(&mut harness);
    assert_eq!(value_of(&mock, "size").as_deref(), Some("large"));
}

/// A node returning [`structure`], with its "Show value" button clicked.
fn structured() -> (Mock, Harness<'static, PlexureApp>, u64) {
    let mut g = GraphBuilder::new();
    let node = g.add_node("config", None, vec![], "dict").unwrap();
    g.nodes[node.0].displayable = true;
    let (mock, mut harness) = connected(g.build().unwrap());
    let run = mock.run_of(0);
    finish(&mock, run, true);
    steps(&mut harness);
    harness.get_by_label("show value of config").click();
    // The tab appears, after which the levels arrive one after the other.
    steps(&mut harness);
    steps(&mut harness);
    (mock, harness, run)
}

fn click_tab(harness: &mut Harness<'static, PlexureApp>, title: &str) {
    harness
        .get_by_role_and_label(Role::Tab, &titled(title))
        .click();
    steps(harness);
}

fn finish(mock: &Mock, run: u64, tree: bool) {
    mock.update(|s| {
        s.engine.done(
            run,
            Output {
                text: "{'count': 3, …}".into(),
                ty: "dict".into(),
                tree,
                ..Output::default()
            },
        )
    });
}

fn paths(mock: &Mock) -> Vec<Vec<u64>> {
    let state = mock.0.borrow();
    state.value_queries.iter().map(|q| q.path.clone()).collect()
}

// --- Debug display -----------------------------------------------------------

/// `work`, a node which displays things, with its run done.
fn displaying() -> (Mock, Harness<'static, PlexureApp>) {
    let mut g = GraphBuilder::new();
    g.add_node("work", None, vec![], "int").unwrap();
    let (mock, mut harness) = connected(g.build().unwrap());
    let run = mock.run_of(0);
    mock.update(|s| {
        let output = Output {
            text: "5".into(),
            ty: "int".into(),
            ..Output::default()
        };
        s.engine.done(run, output);
    });
    steps(&mut harness);
    (mock, harness)
}

fn say(mock: &Mock, run: u64, count: u64, text: &str) {
    let shown = plexure_core::Displayed {
        count,
        text: text.into(),
        figures: false,
        dropped: 0,
    };
    mock.update(|s| s.engine.displayed(run, shown));
}

/// Clicks "Debug display" in the menu of `work`, and checks what it came to in
/// the scope shown.
fn turn_debug(harness: &mut Harness<'static, PlexureApp>, of: &str, on: bool) {
    open_details(harness, of);
    harness.get_by_label("debug display of work").click();
    harness.run_steps(3);
    let scope = harness.state().selected_scope().expect("a scope").clone();
    assert_eq!(scope.debug.contains("work"), on);
}

/// Has debug display on for `work` in the main scope, as the session would.
fn debug_in_main(mock: &Mock, name: &str, on: bool) {
    mock.update(|s| {
        let id = s.scopes.main_scope().expect("a main scope");
        s.scopes.set_debug(id, name, on).unwrap();
        s.scopes.apply_debug(&mut s.engine);
    });
}

#[test]
fn what_a_node_displays_is_listed_per_value_under_the_node_and_opened_in_a_tab() {
    let (mock, mut harness) = displaying();
    assert!(!has(&harness, "🐞 displays (0)"));
    turn_debug(&mut harness, "work", true);
    harness.get_by_label("🐞 displays (0)");
    // The node runs again, to display.
    let run = mock.run_of(0);
    harness.get_by_label("Waiting for the node to run…");
    assert!(harness.query_by_label("show displays of work").is_none());

    say(&mock, run, 2, "loss=1.5, steps=[1, 2]");
    steps(&mut harness);
    steps(&mut harness);
    // A row for each value, with the button of its kind.
    harness.get_by_label("🐞 displays (2)");
    harness.get_by_label("'count'");
    harness.get_by_label("1000 rows × 2 columns");
    harness.get_by_label("show table of debug:work['frame']");
    harness.get_by_label("show image of debug:work['picture']");
    assert!(harness.query_by_label("show table of debug:work['count']").is_none());
    // The row of the tree has the button for all of it.
    harness.get_by_label("show displays of work").click();
    steps(&mut harness);
    steps(&mut harness);
    harness.get_by_label("dict · 5 items");
    let shown = mock.0.borrow().engine.displays()[&NodeId(0)].run;
    assert!(mock.0.borrow().value_queries.iter().all(|q| q.run == shown));
    assert_eq!(harness.state().shown_values()[0].node, "debug:work");
    click_tab(&mut harness, "🐞 work displays");

    // Displaying more asks for it again, as another run.
    mock.0.borrow_mut().value_queries.clear();
    say(&mock, run, 3, "loss=1.2");
    steps(&mut harness);
    steps(&mut harness);
    let next = mock.0.borrow().engine.displays()[&NodeId(0)].run;
    assert_ne!(next, shown);
    assert!(mock.0.borrow().value_queries.iter().all(|q| q.run == next));
    harness.get_by_label("🐞 displays (3)");

    // A table in the tree opens its tab, from the row under the node as from
    // the tab of the tree.
    let buttons: Vec<_> = harness
        .query_all_by_label("show table of debug:work['frame']")
        .collect();
    assert_eq!(buttons.len(), 2);
    buttons[0].click();
    steps(&mut harness);
    assert_eq!(
        harness.state().shown_tables()[0].rows[0],
        ["c0 r0", "c1 r0"]
    );
    let query = mock.0.borrow().queries.last().cloned().unwrap();
    assert_eq!((query.run, query.path), (next, vec![1]));

    // Off, it is not listed.
    turn_debug(&mut harness, "work", false);
    assert!(!has(&harness, "🐞 displays (3)"));
}

#[test]
fn values_not_kept_are_counted_at_the_end_of_the_rows() {
    let (mock, mut harness) = displaying();
    turn_debug(&mut harness, "work", true);
    let run = mock.run_of(0);
    let shown = plexure_core::Displayed {
        count: 2,
        text: "a=1".into(),
        figures: false,
        dropped: 3,
    };
    mock.update(|s| s.engine.displayed(run, shown));
    steps(&mut harness);
    steps(&mut harness);
    harness.get_by_label("(+3 not kept)");
}

#[test]
fn a_tab_of_displays_says_why_there_is_nothing_to_show() {
    let (mock, mut harness) = displaying();
    mock.update(|_| {});
    harness.state_mut().requests.push(crate::Request {
        tab: Tab::Value(("debug:work".into(), 0)),
        fixed: None,
        figure: false,
    });
    steps(&mut harness);
    harness.get_by_label("Debug display is off for this node here.");
    turn_debug(&mut harness, "work", true);
    steps(&mut harness);
    assert!(has(&harness, "Waiting for the node to run…"));
    let run = mock.run_of(0);
    mock.update(|s| {
        s.engine.done(run, Output::default());
    });
    steps(&mut harness);
    assert!(has(&harness, "The node has not displayed anything."));
}

#[test]
fn debug_display_says_what_it_does_to_stored_results() {
    let mut g = GraphBuilder::new();
    let node = g.add_node("work", None, vec![], "int").unwrap();
    g.nodes[node.0].storage = plexure_core::Storage {
        cache: true,
        ..plexure_core::Storage::default()
    };
    let (mock, mut harness) = connected(g.build().unwrap());
    assert!(!has(&harness, "details of work, with warnings"));
    turn_debug(&mut harness, "work", true);
    // Told to the session, which runs the node again with a place for it.
    assert!(mock.0.borrow().engine.displays().is_empty());
    open_details(&mut harness, "work, with warnings");
    harness.get_by_label_contains("neither taken from the cache");
}

#[test]
fn debug_display_is_turned_on_in_the_scope_shown_and_holds_below_it() {
    let (mock, mut harness) = displaying();
    new_scope(&mut harness);
    // In the scope below, for it and what is below it, not for the one above.
    turn_debug(&mut harness, "work", true);
    let snapshot = harness.state().snapshot().clone();
    let named = |name: &str| snapshot.scopes.iter().find(|s| s.name == name).unwrap().clone();
    assert!(named("scope 2").debug.contains("work"));
    assert!(named("Default").debug.is_empty() && named("Default").debugged.is_empty());
    assert!(named("scope 2").debugged.contains("work"));
    assert_eq!(
        calls_starting(&mock, "debug"),
        ["debug work true in 1"]
    );
    // It runs there, as the scope shows it: its own instance of the node.
    let run = mock.run_of(0);
    say(&mock, run, 1, "x=1");
    steps(&mut harness);
    steps(&mut harness);
    harness.get_by_label("🐞 displays (1)");
    // The tab of what it displayed is a leaf of the scope shown, and reads from it.
    harness.get_by_label("show displays of work").click();
    steps(&mut harness);
    steps(&mut harness);
    assert!(!has(&harness, "Debug display is off for this node here."));
    let scope = harness.state().selected_scope().unwrap().clone();
    let tab = (crate::value_view::debug_key("work"), 0);
    let fixed = harness.state().trees[&tab].fixed.clone();
    assert_eq!(fixed.scope, None);
    assert_eq!(fixed.context(), Some(scope.context));
    // Not in the scope above, which keeps using what it computed.
    harness.get_by_label("go to Default").click();
    steps(&mut harness);
    assert!(!has(&harness, "🐞 displays (1)"));
    assert!(mock.0.borrow().engine.displays().is_empty());
}

#[test]
fn where_a_scope_above_has_debug_display_on_it_is_on_and_disabled_below() {
    let (mock, mut harness) = displaying();
    harness
        .state_mut()
        .row_items
        .insert(crate::row_items::RowItem::Debug);
    steps(&mut harness);
    assert!(enabled(&harness, "debug display of work"));
    debug_in_main(&mock, "work", true);
    steps(&mut harness);
    // On where it was turned on, and it is turned off there.
    assert!(enabled(&harness, "debug display of work"));
    new_scope(&mut harness);
    assert!(!enabled(&harness, "debug display of work"));
    let scope = harness.state().selected_scope().unwrap().clone();
    assert!(scope.debug.is_empty() && scope.debugged.contains("work"));
    harness.get_by_label("🐞 displays (0)");
    harness.get_by_label("go to Default").click();
    steps(&mut harness);
    assert!(enabled(&harness, "debug display of work"));
}

#[test]
fn hovering_an_edge_says_what_it_is_and_clicking_keeps_it() {
    let (_, mut harness) = connected(sample());
    let layout = harness.state().layout().clone();
    let from = egui::pos2(
        layout.nodes[0].right(),
        layout.nodes[0].top() + layout::HEADER_HEIGHT / 2.0,
    );
    let row = layout.nodes[1].top() + layout::HEADER_HEIGHT + layout::ROW_HEIGHT / 2.0;
    let to = egui::pos2(layout.nodes[1].left(), row);
    let middle = harness.state().graph_to_screen() * from.lerp(to, 0.5);
    harness.hover_at(middle);
    steps(&mut harness);
    harness.get_by_label_contains("data edge");
    harness.get_by_label_contains("compute -> answer (input value)");

    // Clicking keeps it where the pointer is not.
    harness.drag_at(middle);
    harness.drop_at(middle);
    steps(&mut harness);
    let away = harness.state().graph_to_screen() * egui::pos2(275.0, 150.0);
    harness.hover_at(away);
    steps(&mut harness);
    harness.get_by_label_contains("compute -> answer (input value)");

    // Clicking where nothing is takes it away.
    harness.drag_at(away);
    harness.drop_at(away);
    steps(&mut harness);
    assert!(
        harness
            .query_by_label_contains("compute -> answer (input value)")
            .is_none()
    );
}

#[test]
fn the_database_panel_lists_the_tables_and_asks_before_deleting() {
    use plexure_core::database::{Inventory, TableAction, TableEntry, TableKind, Usage};
    let (mock, mut harness) = connected(sample());
    tall_window(&mut harness);
    let entry = |name: &str, kind, usage, rows| TableEntry {
        prunable: false,
        name: name.into(),
        kind,
        script: Some("a.py".into()),
        node: Some("f".into()),
        version: Some("1".into()),
        rows,
        bytes: Some(2048),
        usage,
    };
    let archived = "a.py@metadata@Box@archived@1";
    mock.update(|s| {
        s.inventory = Inventory {
            path: "/db/a.sqlite3".into(),
            data: None,
            bytes: 8192,
            tables: vec![
                entry("a.py@f@2", TableKind::Results, Usage::Current, 3),
                entry("a.py@f@1", TableKind::Results, Usage::OtherVersion, 5),
                entry(archived, TableKind::Archived, Usage::Unused, 1),
            ],
            may_change: true,
        };
    });
    let asked = |mock: &Mock| mock.0.borrow().database_queries.clone();
    assert!(asked(&mock).is_empty());
    // In the bottom area, beside Runs and not the graph.
    toggle_view(&mut harness, "Database");
    steps(&mut harness);
    let state = harness.state_mut().docking.state();
    let node = |tab: &dock::Tab| state.find_tab(tab).map(|path| path.node_path());
    assert_eq!(node(&dock::Tab::Database), node(&dock::Tab::Runs));
    assert_ne!(node(&dock::Tab::Database), node(&dock::Tab::Graph));
    assert_eq!(asked(&mock).len(), 1);
    harness.get_by_label("/db/a.sqlite3 (8.0 kB)");
    harness.get_by_label("a.py@f@1");
    harness.get_by_label("other version");
    // That of the file is cleared through its node.
    assert!(harness.query_by_label("drop a.py@f@2").is_none());

    harness.get_by_label("drop a.py@f@1").click();
    steps(&mut harness);
    let question = "Delete the table `a.py@f@1` with its 5 rows and 2.0 kB of files? This \
                    cannot be undone.";
    harness.get_by_label(question);
    harness.get_by_label("Cancel").click();
    steps(&mut harness);
    assert!(!has(&harness, question));
    assert_eq!(asked(&mock).len(), 1);
    harness.get_by_label("drop a.py@f@1").click();
    steps(&mut harness);
    harness.get_by_label("Delete").click();
    steps(&mut harness);
    let change = asked(&mock).last().unwrap().change.clone().unwrap();
    assert_eq!(
        (change.action, change.table.as_str()),
        (TableAction::Drop, "a.py@f@1")
    );
    harness.get_by_label("deleted `a.py@f@1`");
    assert!(harness.query_by_label("drop a.py@f@1").is_none());

    // An archived copy is deleted with a confirmation that says it holds records.
    harness.get_by_label(&format!("drop {archived}")).click();
    steps(&mut harness);
    assert!(has(&harness, "It holds records users entered."));
    harness.get_by_label("Delete").click();
    steps(&mut harness);
    assert_eq!(asked(&mock).len(), 3);
    assert!(
        harness
            .query_by_label(&format!("drop {archived}"))
            .is_none()
    );
}

#[test]
fn jobs_and_database_open_in_the_bottom_area() {
    let (_mock, mut harness) = connected(sample());
    let node = |harness: &mut Harness<'static, PlexureApp>, tab: &dock::Tab| {
        harness
            .state_mut()
            .docking
            .state()
            .find_tab(tab)
            .map(|path| path.node_path())
    };
    for (entry, tab) in [("Jobs", dock::Tab::Jobs), ("Database", dock::Tab::Database)] {
        toggle_view(&mut harness, entry);
        steps(&mut harness);
        assert_eq!(
            node(&mut harness, &tab),
            node(&mut harness, &dock::Tab::Runs),
            "{entry} beside Runs"
        );
        assert_ne!(node(&mut harness, &tab), node(&mut harness, &dock::Tab::Graph));
    }
    // A tab the user moved to the main area is brought to the front where it is.
    harness.state_mut().docking.remove(&dock::Tab::Jobs);
    harness.state_mut().docking.open_in_main(dock::Tab::Jobs);
    assert_eq!(
        node(&mut harness, &dock::Tab::Jobs),
        node(&mut harness, &dock::Tab::Graph)
    );
    harness
        .state_mut()
        .requests
        .push(crate::Request::new(dock::Tab::Jobs, false));
    steps(&mut harness);
    assert_eq!(
        node(&mut harness, &dock::Tab::Jobs),
        node(&mut harness, &dock::Tab::Graph)
    );
    // Closed and opened again, it returns to the bottom area.
    toggle_view(&mut harness, "Jobs");
    toggle_view(&mut harness, "Jobs");
    assert_eq!(
        node(&mut harness, &dock::Tab::Jobs),
        node(&mut harness, &dock::Tab::Runs)
    );
}

#[test]
fn the_database_cannot_be_changed_by_who_may_not() {
    use plexure_core::database::{Inventory, TableEntry, TableKind, Usage};
    let (mock, mut harness) = connected(sample());
    mock.update(|s| {
        s.inventory = Inventory {
            path: "/db/a.sqlite3".into(),
            tables: vec![TableEntry {
                prunable: false,
                name: "b.py@f@1".into(),
                kind: TableKind::Results,
                script: Some("b.py".into()),
                node: Some("f".into()),
                version: Some("1".into()),
                rows: 1,
                bytes: None,
                usage: Usage::OtherScript,
            }],
            ..Inventory::default()
        };
    });
    toggle_view(&mut harness, "Database");
    steps(&mut harness);
    harness.get_by_label("This server does not let you change the database.");
    assert!(
        harness
            .get_by_label("drop b.py@f@1")
            .accesskit_node()
            .is_disabled()
    );
}

#[test]
fn snapshots_bring_the_contexts_the_app_made() {
    let (mock, mut harness) = connected(sample());
    let ctx = harness.ctx.clone();
    let mut backend = mock.clone();
    // Nothing in the app makes them yet: as the backend would answer it.
    backend.send(
        &ctx,
        UiAction::SetContext {
            id: 1,
            parent: ROOT_CONTEXT,
            values: vec![(SCALE, Some("2".into()))],
        },
    );
    backend.send(
        &ctx,
        UiAction::Demand {
            graph_version: 0,
            nodes: ["bar".to_owned()].into(),
            visible: Default::default(),
            context: 1,
        },
    );
    steps(&mut harness);
    let snapshot = harness.state().snapshot().clone();
    assert_eq!(snapshot.contexts.len(), 1);
    let context = &snapshot.contexts[0];
    assert_eq!((context.id, context.parent), (1, ROOT_CONTEXT));
    assert_eq!(context.values, [(SCALE, Some("2".into()))]);
    let scale = |params: &[plexure_core::Param]| {
        let param = params.iter().find(|p| p.key == SCALE).unwrap();
        param.state.text.clone()
    };
    assert_eq!(scale(&context.params), Some("2".into()));
    assert_eq!(context.nodes.len(), snapshot.nodes.len());
    // The inputs are those of the root.
    assert_eq!(scale(&snapshot.params), None);

    backend.send(&ctx, UiAction::DropContext { id: 1 });
    steps(&mut harness);
    assert!(harness.state().snapshot().contexts.is_empty());
    assert!(mock.calls().contains(&"drop context 1".to_owned()));
}

/// `p: int` (at most 10) and `q: float`; `load(p)` to be confirmed,
/// `fit(load, q)` with `persist`, `plain(p)` keeping nothing and `other(q)`
/// with `cache`.
fn jobable() -> Graph {
    let mut g = GraphBuilder::new();
    let p = g.add_parameter("int", Some("p".into()));
    g.parameters[p.0].limits.max = Some("10".into());
    let q = g.add_parameter("float", Some("q".into()));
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
    g.add_node("plain", None, vec![param("p", "int", p)], "int")
        .unwrap();
    let other = g
        .add_node("other", None, vec![param("q", "float", q)], "float")
        .unwrap();
    g.nodes[other.0].storage.cache = true;
    g.build().unwrap()
}

fn type_in_field(harness: &mut Harness<'static, PlexureApp>, label: &str, text: &str) {
    harness.get_by_label(label).focus();
    steps(harness);
    harness.get_by_label(label).type_text(text);
    steps(harness);
}

fn enabled(harness: &Harness<'static, PlexureApp>, label: &str) -> bool {
    !harness.get_by_label(label).accesskit_node().is_disabled()
}

#[test]
fn the_job_editor_offers_what_keeps_results_and_asks_for_confirm_nodes() {
    let (mock, mut harness) = connected(jobable());
    tall_window(&mut harness);
    steps(&mut harness);
    harness.get_by_label("details of fit").click();
    steps(&mut harness);
    harness
        .get_by_role_and_label(Role::Button, "job fit")
        .click();
    steps(&mut harness);
    assert!(has_tab(&harness, "Jobs"));
    // Only nodes which keep results, the one chosen ticked.
    let ticked = |harness: &Harness<'static, PlexureApp>, label: &str| {
        harness.get_by_label(label).accesskit_node().toggled()
            == Some(egui::accesskit::Toggled::True)
    };
    assert!(ticked(&harness, "compute fit"));
    assert!(!ticked(&harness, "compute other"));
    assert!(!has(&harness, "compute plain"));
    assert!(!has(&harness, "compute load"));
    // The parameters of `fit`, and `load` to be included.
    assert!(has(&harness, "vary p") && has(&harness, "vary q"));
    assert!(has(&harness, "include load"));
    assert!(!enabled(&harness, "start job"));

    harness.get_by_label("vary p").click();
    steps(&mut harness);
    type_in_field(&mut harness, "values of p", "1, 2, 3");
    assert!(has(&harness, "3 combinations"));
    harness.get_by_label("vary q").click();
    steps(&mut harness);
    harness.get_by_label("range for q").click();
    steps(&mut harness);
    type_in_field(&mut harness, "from of q", "0");
    type_in_field(&mut harness, "to of q", "1");
    type_in_field(&mut harness, "step of q", "0.5");
    assert!(has(&harness, "9 combinations"));
    // Values the limits refuse are told.
    type_in_field(&mut harness, "values of p", ", 11");
    assert!(has(&harness, "is not at most 10"));
    harness.get_by_label("values of p").focus();
    steps(&mut harness);
    for _ in 0..4 {
        harness.key_press(egui::Key::Backspace);
    }
    steps(&mut harness);
    assert!(has(&harness, "9 combinations"));
    assert!(!enabled(&harness, "start job"));

    harness.get_by_label("include load").click();
    steps(&mut harness);
    assert!(enabled(&harness, "start job"));
    // Automatic, it is saved.
    harness.get_by_label("Automatic").click();
    steps(&mut harness);
    harness.get_by_label("save job").click();
    steps(&mut harness);
    let state = mock.0.borrow();
    assert!(
        state
            .calls
            .contains(&"save job of fit freeze None".to_owned()),
        "{:?}",
        state.calls
    );
    let saved = state.jobs.automatic();
    assert_eq!(saved.len(), 1);
    assert_eq!(saved[0].targets, ["fit"]);
    assert_eq!(saved[0].confirmed, ["load"]);
    assert_eq!(saved[0].axes.len(), 2);
    drop(state);
    steps(&mut harness);
    // It is listed.
    assert!(has(&harness, "fit: 0/9 done"));
}

/// Opens the job editor for `fit`, ticks what a job needs and saves it as an
/// automatic one.
fn save_job_of_fit(mock: &Mock, harness: &mut Harness<'static, PlexureApp>) {
    harness.get_by_label("details of fit").click();
    steps(harness);
    harness
        .get_by_role_and_label(Role::Button, "job fit")
        .click();
    steps(harness);
    harness.get_by_label("vary p").click();
    steps(harness);
    type_in_field(harness, "values of p", "1, 2");
    harness.get_by_label("include load").click();
    steps(harness);
    harness.get_by_label("Automatic").click();
    steps(harness);
    harness.get_by_label("save job").click();
    steps(harness);
    assert_eq!(mock.0.borrow().jobs.automatic().len(), 1);
}

#[test]
fn a_job_is_in_the_scope_shown_when_it_is_made_and_the_scope_can_be_changed() {
    let (mock, mut harness) = connected(jobable());
    tall_window(&mut harness);
    steps(&mut harness);
    // Alone, the scope needs no saying; with several, the editor has a choice.
    new_scope(&mut harness);
    let shown = harness.state().selected_scope().map(|s| s.id).unwrap();
    assert_ne!(Some(shown), harness.state().main_scope().map(|s| s.id));
    harness.get_by_label("details of fit").click();
    steps(&mut harness);
    harness
        .get_by_role_and_label(Role::Button, "job fit")
        .click();
    steps(&mut harness);
    assert!(has(&harness, "scope of the job"));
    harness.get_by_label("scope of the job").click();
    steps(&mut harness);
    harness.get_by_label("job in scope Default").click();
    steps(&mut harness);
    harness.get_by_label("vary p").click();
    steps(&mut harness);
    type_in_field(&mut harness, "values of p", "1, 2");
    harness.get_by_label("include load").click();
    steps(&mut harness);
    harness.get_by_label("Automatic").click();
    steps(&mut harness);
    harness.get_by_label("save job").click();
    steps(&mut harness);
    let main = harness.state().main_scope().map(|s| s.id);
    let saved = mock.0.borrow().jobs.automatic();
    assert_eq!(saved.len(), 1);
    assert_eq!(saved[0].scope, main);
    assert_ne!(saved[0].scope, Some(shown));
}

#[test]
fn a_scope_a_job_uses_cannot_be_deleted_from_the_menu() {
    let (mock, mut harness) = connected(jobable());
    tall_window(&mut harness);
    steps(&mut harness);
    new_scope(&mut harness);
    let shown = harness.state().selected_scope().map(|s| s.id).unwrap();
    save_job_of_fit(&mock, &mut harness);
    assert_eq!(mock.0.borrow().jobs.automatic()[0].scope, Some(shown));
    assert_eq!(harness.state().jobs_in(shown), ["fit"]);
    open_scopes(&mut harness);
    scope_menu(&mut harness);
    assert!(!enabled(&harness, "delete scope"));
    // The main scope, which the other has no job in, can still go.
    let main = harness.state().main_scope().map(|s| s.id).unwrap();
    assert!(harness.state().jobs_in(main).is_empty());
}

/// A job `name` of `fit` for `p` = 1, 2, as the file declares it.
fn code_job(name: &str) -> plexure_core::CodeJob {
    plexure_core::CodeJob {
        job: plexure_core::Job {
            name: name.into(),
            targets: vec!["fit".into()],
            confirmed: vec!["load".into()],
            axes: vec![plexure_core::Axis {
                label: "p".into(),
                ty: "int".into(),
                values: plexure_core::JobValues::List {
                    values: vec!["1".into(), "2".into()],
                },
            }],
            ..plexure_core::Job::default()
        },
        problems: Vec::new(),
    }
}

/// Declares `jobs` in the mock the way a loaded file does, and opens the Jobs tab.
fn open_jobs_with(
    mock: &Mock,
    harness: &mut Harness<'static, PlexureApp>,
    jobs: Vec<plexure_core::CodeJob>,
) {
    mock.update(|s| {
        let MockState { engine, jobs: list, .. } = s;
        list.set_code(engine, jobs);
    });
    harness.get_by_label("details of fit").click();
    steps(harness);
    harness
        .get_by_role_and_label(Role::Button, "job fit")
        .click();
    steps(harness);
    harness.get_by_label("Close").click();
    steps(harness);
}

#[test]
fn a_job_of_the_code_is_marked_run_and_stopped_but_not_changed_or_deleted() {
    let (mock, mut harness) = connected(jobable());
    tall_window(&mut harness);
    steps(&mut harness);
    mock.update(|s| s.graph_file = Some("/work/sweeps.py".into()));
    open_jobs_with(&mock, &mut harness, vec![code_job("sweep")]);
    assert!(has(&harness, "sweep: 0/2 done, not started"));
    // Marked, with where it is defined; its definition is written out.
    harness.get_by_label("defined in the code");
    assert!(has(&harness, "computes fit"));
    assert!(has(&harness, "p: 1, 2"));
    // Neither changed nor deleted there, nor dismissed: the file has it.
    assert!(harness.query_by_label("Edit").is_none());
    assert!(!has(&harness, "Delete") && !has(&harness, "Dismiss"));
    assert!(!has(&harness, "Pause"), "nothing to pause before it runs");
    // Started, it can be paused, resumed and stopped.
    harness.get_by_label("▶ Start").click();
    steps(&mut harness);
    let id = mock.0.borrow().jobs.statuses()[0].job.id;
    assert!(mock.calls().contains(&format!("run job {id}")));
    assert!(has(&harness, "sweep: 0/2 done, waiting") || has(&harness, "computing"));
    harness.get_by_label("⏸ Pause").click();
    steps(&mut harness);
    assert!(has(&harness, "paused"));
    harness.get_by_label("▶ Resume").click();
    steps(&mut harness);
    assert!(!has(&harness, "paused"));
    harness.get_by_label("⏹ Cancel").click();
    steps(&mut harness);
    assert!(mock.calls().contains(&format!("cancel job {id}")));
    // Stopped, it is still there, and waits to be started.
    assert!(has(&harness, "sweep: 0/2 done, not started"));
    assert!(mock.0.borrow().jobs.is_code(id));
}

#[test]
fn duplicating_a_job_of_the_code_opens_the_editor_on_a_saved_copy() {
    let (mock, mut harness) = connected(jobable());
    tall_window(&mut harness);
    steps(&mut harness);
    open_jobs_with(&mock, &mut harness, vec![code_job("sweep")]);
    harness.get_by_label("🗐 Duplicate").click();
    steps(&mut harness);
    // A new job, not a change of the one of the file.
    assert!(has(&harness, "New job") && !has(&harness, "Change the job"));
    assert!(enabled(&harness, "start job"));
    harness.get_by_label("Automatic").click();
    steps(&mut harness);
    harness.get_by_label("save job").click();
    steps(&mut harness);
    let state = mock.0.borrow();
    let saved = state.jobs.automatic();
    assert_eq!(saved.len(), 1);
    assert_eq!(saved[0].name, "sweep (copy)");
    assert!(!saved[0].from_code);
    assert_eq!(saved[0].axes.len(), 1);
    // The one of the file is as it was.
    let code: Vec<_> = state.jobs.statuses().into_iter().filter(|s| s.job.from_code).collect();
    assert_eq!(code.len(), 1);
    assert_eq!(code[0].job.name, "sweep");
    assert!(code[0].idle);
}

#[test]
fn a_saved_job_with_the_name_of_one_of_the_code_is_listed_beside_it() {
    let (mock, mut harness) = connected(jobable());
    tall_window(&mut harness);
    steps(&mut harness);
    save_job_of_fit(&mock, &mut harness);
    mock.update(|s| {
        let MockState { engine, jobs, .. } = s;
        jobs.set_code(engine, vec![code_job("fit")]);
    });
    steps(&mut harness);
    // Both are called `fit`; only one is from the code.
    assert_eq!(harness.query_all_by_label_contains("fit: 0/2 done").count(), 2);
    assert_eq!(harness.query_all_by_label("defined in the code").count(), 1);
    assert_eq!(harness.query_all_by_label("▶ Start").count(), 1);
    // The saved one can still be changed and deleted.
    harness.get_by_label("Edit");
    harness.get_by_label("🗑 Delete");
}

#[test]
fn a_job_of_the_code_with_problems_is_listed_with_them_and_cannot_start() {
    let (mock, mut harness) = connected(jobable());
    steps(&mut harness);
    let mut broken = code_job("broken");
    broken.problems = vec!["axes: no parameter `nothing`".into()];
    open_jobs_with(&mock, &mut harness, vec![broken]);
    assert!(has(&harness, "no parameter `nothing`"));
    assert!(!has(&harness, "Start"));
    // It can still be copied, to be put right.
    harness.get_by_label("🗐 Duplicate");
}

// --- The Control tab ---------------------------------------------------------------

/// Drags the widget labelled `from` onto the one labelled `to`.
fn drag_onto(harness: &mut Harness<'static, PlexureApp>, from: &str, to: &str) {
    let start = harness.get_by_label(from).rect().center();
    let end = harness.get_by_label(to).rect().center();
    harness.hover_at(start);
    harness.step();
    harness.drag_at(start);
    harness.step();
    for t in [0.25, 0.5, 1.0] {
        harness.hover_at(start + (end - start) * t);
        harness.step();
    }
    harness.drop_at(end);
    steps(harness);
}

#[test]
fn the_control_tab_has_scopes_parameters_and_nodes() {
    let (_mock, mut harness) = tab_values_graph();
    assert!(has_tab(&harness, "☰ Control"));
    assert!(!has_tab(&harness, "☰ Inputs & Outputs"));
    // Parameters and Nodes are open, Scopes is closed with the scope in its title.
    harness.get_by_label_contains("Scopes");
    harness.get_by_role_and_label(Role::Button, "Parameters");
    harness.get_by_role_and_label(Role::Button, "Nodes");
    let shown = harness.query_all_by_label("sample a").count();
    assert!(shown > 1);
    harness.get_by_label("show table of curves");
    harness.get_by_label_contains("Scopes · Default");
    assert!(harness.query_by_label("go to Default").is_none());
    // Opening it shows the tree.
    harness.get_by_label_contains("Scopes").click();
    steps(&mut harness);
    harness.get_by_label("go to Default");
    // Closing Parameters hides the fields.
    harness.get_by_role_and_label(Role::Button, "Parameters").click();
    steps(&mut harness);
    assert_eq!(harness.query_all_by_label("sample a").count(), shown - 1);
    harness.get_by_label("show table of curves");
}

#[test]
fn the_tree_has_all_scopes() {
    let (_mock, mut harness) = tab_values_graph();
    harness.get_by_label("show table of curves").click();
    steps(&mut harness);
    new_scope(&mut harness);
    new_scope(&mut harness);
    // scope 3 is below scope 2; the tab is below Default, the first scope.
    harness.get_by_label("go to Default").click();
    steps(&mut harness);
    new_scope(&mut harness);
    harness.get_by_label("go to scope 2");
    harness.get_by_label("go to scope 3");
    harness.get_by_label("go to scope 4");
    // The header names the selected scope while the section is closed.
    harness.get_by_label_contains("Scopes · Default/scope 4");
    harness.get_by_label("go to scope 3").click();
    steps(&mut harness);
    harness.get_by_label_contains("Scopes · Default/scope 2/scope 3");
    harness.get_by_label_contains("Scopes").click();
    steps(&mut harness);
    assert!(harness.query_by_label("go to scope 3").is_none());
    harness.get_by_label_contains("Scopes · Default/scope 2/scope 3");
}

#[test]
fn the_sections_are_as_they_were_after_a_restart() {
    let memory = Memory::default();
    let mock = of_file(sample());
    let mut harness = started(&mock, &memory);
    harness.get_by_label_contains("Scopes").click();
    steps(&mut harness);
    harness.get_by_role_and_label(Role::Button, "Nodes").click();
    steps(&mut harness);
    let sections = harness.state().sections;
    assert!(sections.scopes && sections.parameters && !sections.nodes);
    harness.state_mut().save();
    drop(harness);
    let harness = started(&mock, &memory);
    assert_eq!(harness.state().sections, sections);
}

#[test]
fn a_tab_is_dragged_from_the_tabs_section_to_a_scope() {
    let (mock, mut harness) = tab_values_graph();
    harness.get_by_label("show table of curves").click();
    steps(&mut harness);
    pin(&mut harness, "curves");
    harness.get_by_label("go to tab 📋 curves 📌");
    new_scope(&mut harness);
    let tab = Tab::Table(Target::result("curves"));
    assert_eq!(scope_of_tab(&harness, &tab), "Default");
    drag_onto(&mut harness, "go to tab 📋 curves · Default", "go to scope 2");
    assert_eq!(scope_of_tab(&harness, &tab), "scope 2");
    assert_eq!(
        calls_starting(&mock, "set context").last().unwrap(),
        "set context 1 below 1073741825"
    );
    // A drop on the scope it is in changes nothing.
    let before = calls_starting(&mock, "set context").len();
    drag_onto(&mut harness, "go to tab 📋 curves · scope 2", "go to scope 2");
    assert_eq!(calls_starting(&mock, "set context").len(), before);
}

#[test]
fn a_click_in_the_tabs_section_brings_the_tab_to_the_front() {
    let (_mock, mut harness) = tab_values_graph();
    harness.get_by_label("show table of curves").click();
    steps(&mut harness);
    pin(&mut harness, "curves");
    let tab = Tab::Table(Target::result("curves"));
    harness
        .get_by_role_and_label(Role::Tab, &titled("Graph"))
        .click();
    steps(&mut harness);
    assert!(!harness.state().docking.visible(&tab));
    harness.get_by_label("go to tab 📋 curves 📌").click();
    steps(&mut harness);
    assert!(harness.state().docking.visible(&tab));
    assert!(harness.state().docking.was_in_front(&tab));
}

#[test]
fn the_titles_of_the_sections_are_beside_their_triangles() {
    let (_mock, mut harness) = tab_values_graph();
    steps(&mut harness);
    // What a section shows starts where its header does, at the triangle.
    let left = harness.get_by_label("No pinned tabs").rect().left();
    let indent = harness.ctx.global_style().spacing.indent;
    for name in ["Scopes · Default", "Parameters", "Nodes", "Tabs"] {
        let title = harness.get_by_role_and_label(Role::Button, name);
        assert!(title.rect().left() >= left + indent - 0.5, "{name}");
    }
}

#[test]
fn a_tab_is_moved_and_closed_from_its_row_in_the_tabs_section() {
    let (_mock, mut harness) = tab_values_graph();
    harness.get_by_label("show table of curves").click();
    steps(&mut harness);
    pin(&mut harness, "curves");
    new_scope(&mut harness);
    let tab = Tab::Table(Target::result("curves"));
    harness
        .get_by_label("go to tab 📋 curves · Default")
        .click_secondary();
    steps(&mut harness);
    harness.get_by_label_contains("Move to scope…").click();
    steps(&mut harness);
    harness.get_by_label("move tab to Default/scope 2").click();
    steps(&mut harness);
    assert_eq!(scope_of_tab(&harness, &tab), "scope 2");
    harness
        .get_by_label("go to tab 📋 curves · scope 2")
        .click_secondary();
    steps(&mut harness);
    harness.get_by_label("close tab").click();
    steps(&mut harness);
    assert!(harness.query_by_label_contains("go to tab").is_none());
    harness.get_by_label("No pinned tabs");
}

#[test]
fn a_scope_is_dragged_onto_another_in_the_tree() {
    let (mock, mut harness) = tab_values_graph();
    new_scope(&mut harness);
    harness.get_by_label("go to Default").click();
    steps(&mut harness);
    scope_menu(&mut harness);
    harness.get_by_label("new scope below").click();
    steps(&mut harness);
    harness.get_by_label("name of new scope").type_text("other");
    steps(&mut harness);
    harness.key_press(egui::Key::Enter);
    steps(&mut harness);
    drag_onto(&mut harness, "go to other", "go to scope 2");
    assert_eq!(calls_starting(&mock, "move"), ["move scope 2 below Some(1)"]);
    // Not onto itself or one of its own: nothing is sent.
    drag_onto(&mut harness, "go to scope 2", "go to other");
    assert_eq!(calls_starting(&mock, "move").len(), 1);
}

#[test]
fn inherited_values_say_where_they_come_from() {
    let (_mock, mut harness) = tab_values_graph();
    new_scope(&mut harness);
    harness.get_by_label("from Default");
    harness.get_by_label("Values of Default/scope 2");
    type_into(&mut harness, "frequency", "2");
    assert_eq!(state_of(&harness, "frequency"), "a value");
    new_scope(&mut harness);
    harness.get_by_label("from Default/scope 2");
}

#[test]
fn the_gear_of_the_nodes_stays_in_view_beside_wide_parameter_rows() {
    let (_mock, mut harness) = tab_values_graph();
    // Rows below Default end in where their value is from, which is long this
    // deep: wider than the panel.
    for _ in 0..6 {
        new_scope(&mut harness);
    }
    harness.set_size(egui::vec2(700.0, 700.0));
    steps(&mut harness);
    let right = |label| harness.get_by_label(label).rect().right();
    // The header of Parameters is above the rows, so its buttons are in view.
    assert_eq!(right("configure the rows of outputs"), right("Reset parameters"));
}

// --- Values per tab ------------------------------------------------------------

/// `frequency: int` and `curves(f=frequency) -> polars.DataFrame`, whose rows set
/// `sample a` (column `a`). `frequency` is 1, and `curves` done for it with
/// [`ROWS`] rows.
fn tab_values_graph() -> (Mock, Harness<'static, PlexureApp>) {
    let mut g = GraphBuilder::new();
    let frequency = g.add_parameter("int", Some("frequency".into()));
    let curves = g
        .add_node(
            "curves",
            None,
            vec![input(
                "f",
                "int",
                Binding::Parameter {
                    parameter: frequency,
                },
            )],
            "polars.DataFrame",
        )
        .unwrap();
    g.nodes[curves.0].select = vec![plexure_core::Selector {
        column: "a".into(),
        parameter: g.add_parameter("int", Some("sample a".into())),
    }];
    let (mock, mut harness) = connected(g.build().unwrap());
    mock.update(|s| s.engine.set_parameter(FREQUENCY, Some("1".into())));
    let run = mock.run_of(0);
    finish_table(&mock, run, ROWS);
    steps(&mut harness);
    (mock, harness)
}

const FREQUENCY: ParamKey = ParamKey::Explicit {
    parameter: ParamId(0),
};

const SAMPLE: ParamKey = ParamKey::Explicit {
    parameter: ParamId(1),
};

/// Has run `run` give a data frame of `rows` rows.
fn finish_table(mock: &Mock, run: u64, rows: u64) {
    let column = |name: &str| Column {
        name: name.into(),
        dtype: "Int64".into(),
    };
    mock.update(|s| {
        s.engine.done(
            run,
            Output {
                text: format!("{rows} rows × 1 columns"),
                ty: "DataFrame".into(),
                table: Some(TableInfo {
                    rows,
                    array: false,
                    columns: [column("a")].into(),
                }),
                ..Output::default()
            },
        )
    });
}

/// Pins the tab called `name` to values of its own.
fn pin_values(harness: &mut Harness<'static, PlexureApp>, name: &str) {
    harness.get_by_label(&format!("values of {name}")).click();
    steps(harness);
}

fn contexts(harness: &Harness<'static, PlexureApp>) -> Vec<(u32, Vec<Option<String>>)> {
    let snapshot = harness.state().snapshot();
    let each = snapshot.contexts.iter();
    each.map(|c| (c.id, c.values.iter().map(|(_, v)| v.clone()).collect()))
        .collect()
}

/// The names of the scopes there are.
fn all_scopes(harness: &Harness<'static, PlexureApp>) -> Vec<String> {
    scope_names(harness).into_iter().map(|(n, _)| n).collect()
}

#[test]
fn pinning_values_makes_a_scope_which_the_tab_is_pinned_to() {
    let (mock, mut harness) = tab_values_graph();
    harness.get_by_label("show table of curves").click();
    steps(&mut harness);
    harness.get_by_label(&format!("{ROWS} rows × 1 columns"));
    assert_eq!(
        mock.calls(),
        ["set context 1 below 0", "demand curves in 1"]
    );

    pin_values(&mut harness, "curves");
    assert_eq!(calls_starting(&mock, "make scope"), ["make scope below 0"]);
    assert_eq!(all_scopes(&harness), ["Default", "pinned 1"]);
    assert_eq!(
        scope_values(&harness, "pinned 1"),
        [(FREQUENCY, Some("1".into()))]
    );
    let tab = Tab::Table(Target::result("curves"));
    assert_eq!(scope_of_tab(&harness, &tab), "pinned 1");
    assert!(has_tab(&harness, "📋 curves · pinned 1"));
    // The tab's context sets nothing: the scope does.
    assert_eq!(contexts(&harness), [(1, vec![])]);
    // The scope the inputs show stays, and it is what they change.
    type_into(&mut harness, "frequency", "2");
    let snapshot = harness.state().snapshot();
    assert_eq!(
        snapshot.contexts[0].params[0].state.text.as_deref(),
        Some("1")
    );

    // Its values are edited like those of any scope.
    harness.get_by_label("edit values of curves").click();
    steps(&mut harness);
    assert_eq!(
        harness.state().selected_scope().map(|s| s.name.as_str()),
        Some("pinned 1")
    );
    type_into(&mut harness, "frequency", "3");
    assert_eq!(
        scope_values(&harness, "pinned 1"),
        [(FREQUENCY, Some("13".into()))]
    );
}

#[test]
fn a_tab_with_values_of_its_own_releases_its_scope_when_it_is_closed_or_moved() {
    let (mock, mut harness) = tab_values_graph();
    harness.get_by_label("show table of curves").click();
    steps(&mut harness);
    pin_values(&mut harness, "curves");
    // Unpinned, it follows again and the scope goes.
    pin(&mut harness, "curves");
    assert_eq!(all_scopes(&harness), ["Default"]);

    pin_values(&mut harness, "curves");
    let tab = Tab::Table(Target::result("curves"));
    harness.state_mut().close(&tab);
    steps(&mut harness);
    assert_eq!(all_scopes(&harness), ["Default"]);
    assert_eq!(harness.state().fixed(&tab).unwrap().scope, None);
    assert!(contexts(&harness).is_empty());

    // A renamed one is kept.
    harness.get_by_label("show table of curves").click();
    steps(&mut harness);
    pin_values(&mut harness, "curves");
    let id = harness.state().fixed(&tab).unwrap().scope.unwrap();
    mock.update(|s| {
        s.scopes.rename(id, "mine").unwrap();
        s.apply_scopes();
    });
    steps(&mut harness);
    assert!(harness.query_by_label("edit values of curves").is_none());
    harness.state_mut().close(&tab);
    steps(&mut harness);
    assert_eq!(all_scopes(&harness), ["Default", "mine"]);
}

#[test]
fn one_node_can_be_open_in_tabs_with_other_values() {
    let (mock, mut harness) = tab_values_graph();
    harness.get_by_label("show table of curves").click();
    steps(&mut harness);
    harness.get_by_label("duplicate curves").click();
    steps(&mut harness);
    assert!(has_tab(&harness, "📋 curves · pinned 1"));
    assert!(has_tab(&harness, "📋 curves"));
    assert_eq!(contexts(&harness), [(1, vec![]), (2, vec![])]);

    // A duplicate of that one has a scope of its own beside the first.
    let tab = tab_of_curves(1);
    harness.state_mut().duplicate_later(tab);
    steps(&mut harness);
    let names = harness.state().scope_tree();
    let names: Vec<(String, usize)> = (names.into_iter())
        .map(|(s, d)| (s.name.clone(), d))
        .collect();
    let expected = [("Default", 0), ("pinned 1", 1), ("pinned 2", 1)];
    assert_eq!(names, expected.map(|(n, d)| (n.to_owned(), d)));
    let instances: Vec<u32> = harness.state().tables.keys().map(|t| t.instance).collect();
    assert_eq!(instances, [0, 1, 2]);
    assert!(calls_starting(&mock, "drop").is_empty());

    harness.state_mut().close(&tab_of_curves(1));
    steps(&mut harness);
    assert_eq!(all_scopes(&harness), ["Default", "pinned 2"]);
}

#[test]
fn unpinning_does_not_leave_two_tabs_which_follow() {
    let (_mock, mut harness) = tab_values_graph();
    harness.get_by_label("show table of curves").click();
    steps(&mut harness);
    harness.get_by_label("duplicate curves").click();
    steps(&mut harness);
    click_tab(&mut harness, "📋 curves · pinned 1");
    harness.state_mut().place(&tab_of_curves(1), None);
    steps(&mut harness);
    let open: Vec<bool> = harness.state().tables.values().map(|v| v.open).collect();
    assert_eq!(open, [true]);
    assert_eq!(all_scopes(&harness), ["Default"]);
    assert!(harness.state().docking.visible(&tab_of_curves(0)));
}

/// What the app last said is in view and in front in `context`.
fn last_demand(mock: &Mock, context: u32) -> Option<(Vec<String>, Vec<String>)> {
    let state = mock.0.borrow();
    let found = state.demands.iter().rev().find(|d| d.0 == context);
    found.map(|(_, nodes, visible)| (nodes.clone(), visible.clone()))
}

#[test]
fn the_tab_in_front_of_each_dock_node_has_its_nodes_told_as_visible() {
    let (mock, mut harness) = tab_values_graph();
    // Nothing is open, nothing to say.
    assert_eq!(last_demand(&mock, 0), None);
    harness.get_by_label("show table of curves").click();
    steps(&mut harness);
    let front = Some((vec!["curves".to_owned()], vec!["curves".to_owned()]));
    assert_eq!(last_demand(&mock, 1), front);
    // Behind the graph, it is not in front.
    click_tab(&mut harness, "Graph");
    assert_eq!(
        last_demand(&mock, 1),
        Some((vec!["curves".to_owned()], vec![]))
    );
    click_tab(&mut harness, "📋 curves");
    let both = Some((vec!["curves".to_owned()], vec!["curves".to_owned()]));
    assert_eq!(last_demand(&mock, 1), both);

    // In a window of its own it is in front whatever else is open.
    click_tab(&mut harness, "Graph");
    assert_eq!(
        last_demand(&mock, 1),
        Some((vec!["curves".to_owned()], vec![]))
    );
    let surface = harness
        .state_mut()
        .docking
        .state()
        .find_tab(&Tab::Table(value_view::Target::result("curves")))
        .unwrap();
    harness.state_mut().docking.state().detach_tab(
        surface,
        Rect::from_min_size(egui::pos2(60.0, 120.0), egui::vec2(400.0, 300.0)),
    );
    steps(&mut harness);
    assert_eq!(last_demand(&mock, 1), both);
}

#[test]
fn a_tab_with_values_of_its_own_is_in_front_in_its_context() {
    let (mock, mut harness) = tab_values_graph();
    harness.get_by_label("show table of curves").click();
    steps(&mut harness);
    pin_values(&mut harness, "curves");
    // Shown from its own context: the main scope has nothing of it in front.
    assert!(last_demand(&mock, 0).is_none_or(|(_, front)| front.is_empty()));
    let both = Some((vec!["curves".to_owned()], vec!["curves".to_owned()]));
    assert_eq!(last_demand(&mock, 1), both);
    click_tab(&mut harness, "Graph");
    assert_eq!(
        last_demand(&mock, 1),
        Some((vec!["curves".to_owned()], vec![]))
    );
}

#[test]
fn the_session_settings_have_how_many_runs_there_are_at_once() {
    let (mock, mut harness) = connected(GraphBuilder::new().build().unwrap());
    open_session_settings(&mut harness);
    // The default, which needs no telling.
    assert_eq!(harness.state().max_runs(), plexure_core::DEFAULT_MAX_RUNS);
    assert!(mock.calls().is_empty());
    harness
        .get_by_role_and_label(Role::SpinButton, "Runs at once")
        .set_value_accesskit(4.0);
    steps(&mut harness);
    assert_eq!(mock.calls(), ["max runs 4"]);
    assert_eq!(harness.state().max_runs(), 4);

    // Another UI chose, or the command line fixed it.
    mock.update(|s| s.max_runs = 3);
    steps(&mut harness);
    assert_eq!(harness.state().max_runs(), 3);
    assert_eq!(mock.calls().len(), 1);
    mock.update(|s| s.max_runs_fixed = true);
    steps(&mut harness);
    assert!(
        harness
            .get_by_role_and_label(Role::SpinButton, "Runs at once")
            .accesskit_node()
            .is_disabled()
    );
}

#[test]
fn a_row_selected_in_a_pinned_tab_is_selected_in_its_scope() {
    let (_mock, mut harness) = tab_values_graph();
    harness.get_by_label("show table of curves").click();
    steps(&mut harness);
    pin_values(&mut harness, "curves");
    harness.get_by_label("row 3 of curves").click();
    steps(&mut harness);
    assert!(scope_values(&harness, "pinned 1").contains(&(SAMPLE, Some("2".into()))));
    // Not in the inputs.
    assert_eq!(harness.state().snapshot().params[1].state.text, None);
    assert_eq!(contexts(&harness), [(1, vec![])]);
}
#[test]
fn made_scopes_are_kept_over_a_restart_and_released_after_it() {
    let memory = Memory::default();
    let mock = of_file(tab_values_graph_only());
    let mut harness = started(&mock, &memory);
    mock.update(|s| s.engine.set_parameter(FREQUENCY, Some("1".into())));
    let run = mock.run_of(0);
    finish_table(&mock, run, ROWS);
    steps(&mut harness);
    harness.get_by_label("show table of curves").click();
    steps(&mut harness);
    pin_values(&mut harness, "curves");
    assert!(has_tab(&harness, "📋 curves · pinned 1"));
    let saved = mock.0.borrow().scopes.saved();
    drop(harness);
    // Quitting releases nothing.
    assert_eq!(mock.0.borrow().scopes.saved(), saved);

    let mock = of_file(tab_values_graph_only());
    mock.update(|s| {
        s.scopes = plexure_core::ScopeTree::from_saved(saved);
        s.apply_scopes();
    });
    let mut harness = started(&mock, &memory);
    assert!(has_tab(&harness, "📋 curves · pinned 1"));
    let tab = Tab::Table(Target::result("curves"));
    harness.state_mut().close(&tab);
    steps(&mut harness);
    assert_eq!(all_scopes(&harness), ["Default"]);
}
/// The graph of [`tab_values_graph`], without a session.
fn tab_values_graph_only() -> Graph {
    let (mock, _) = tab_values_graph();
    mock.0.borrow().engine.graph().clone()
}

#[test]
fn metadata_and_debug_display_are_not_of_tabs_with_values() {
    // Debug tabs have no values to fix.
    let key = (crate::value_view::debug_key("curves"), 0);
    assert!(crate::tab_values::tab_node(&Tab::Value(key)).is_none());
    assert!(crate::tab_values::tab_node(&Tab::Table(Target::stored("curves"))).is_none());
    assert_eq!(
        crate::tab_values::tab_node(&Tab::Value(("curves".into(), 1))),
        Some("curves")
    );
}

// --- Scopes -----------------------------------------------------------------------

/// Makes a scope below the one the parameters show, with the name proposed, and
/// shows it.
fn new_scope(harness: &mut Harness<'static, PlexureApp>) {
    open_scopes(harness);
    scope_menu(harness);
    harness.get_by_label("new scope below").click();
    steps(harness);
    harness.get_by_label("create scope").click();
    steps(harness);
}

/// Opens the Scopes section of the Control tab, if it is not.
fn open_log_settings(harness: &mut Harness<'static, PlexureApp>) {
    harness.get_by_label("choose what the log shows").click();
    steps(harness);
}

fn open_scopes(harness: &mut Harness<'static, PlexureApp>) {
    if !harness.state().sections.scopes {
        harness.get_by_label_contains("Scopes").click();
        steps(harness);
    }
}

/// Opens the context menu of the scope shown, in the tree.
fn scope_menu(harness: &mut Harness<'static, PlexureApp>) {
    let name = harness.state().selected_scope().unwrap().name.clone();
    harness
        .get_by_label(&format!("go to {name}"))
        .click_secondary();
    steps(harness);
}

#[test]
fn a_plot_in_a_tab_sets_values_in_the_scope_the_tab_is_below() {
    let (mock, mut harness) = with_interactive_plot();
    // One scope: the main one, which clients call the root.
    let context = mock.0.borrow().frame_queries[0].context;
    assert_eq!(context, 0);

    new_scope(&mut harness);
    // Opened anew, in the scope now shown.
    harness.get_by_label("show plot of plot").click();
    steps(&mut harness);
    harness.get_by_label("show plot of plot").click();
    steps(&mut harness);
    // The tab below the new scope sets in the context of that scope, which is
    // not that of the tab.
    let scope = harness.state().selected_scope().unwrap().context;
    let queries = mock.0.borrow().frame_queries.clone();
    let last = queries.last().unwrap();
    assert_eq!(last.context, scope);
    let tab = Tab::Image(Target::result("plot"));
    let own = harness.state().fixed(&tab).and_then(|f| f.context());
    assert!(own.is_some_and(|own| own != scope));
}

fn calls_starting(mock: &Mock, start: &str) -> Vec<String> {
    let calls = mock.calls().into_iter();
    calls.filter(|c| c.starts_with(start)).collect()
}

/// What the scope called `name` sets itself.
fn scope_values(
    harness: &Harness<'static, PlexureApp>,
    name: &str,
) -> Vec<(ParamKey, Option<String>)> {
    let snapshot = harness.state().snapshot();
    let scope = snapshot.scopes.iter().find(|s| s.name == name);
    scope.expect("a scope of that name").values.clone()
}

/// The names of the scopes the session has, with their depth.
fn scope_names(harness: &Harness<'static, PlexureApp>) -> Vec<(String, usize)> {
    let tree = harness.state().scope_tree();
    tree.into_iter().map(|(s, d)| (s.name.clone(), d)).collect()
}

/// The scope a tab is in, by name.
fn scope_of_tab(harness: &Harness<'static, PlexureApp>, tab: &Tab) -> String {
    let scope = harness.state().fixed(tab).and_then(|f| f.scope);
    harness.state().scope_name(scope)
}

#[test]
fn a_scope_sets_values_of_its_own_and_takes_the_others_from_above() {
    let (mock, mut harness) = tab_values_graph();
    // With one scope, the inputs are as they were.
    assert_eq!(scope_names(&harness), [("Default".to_owned(), 0)]);
    assert!(!has(&harness, "go to Default"));
    assert!(!has(&harness, "from Default"));
    new_scope(&mut harness);
    harness.get_by_label("go to scope 2");
    // The value comes from the scope above it.
    assert_eq!(harness.query_all_by_label("from Default").count(), 1);
    assert_eq!(
        calls_starting(&mock, "create"),
        ["create scope scope 2 below Some(0)"]
    );
    assert!(scope_values(&harness, "scope 2").is_empty());
    // The outputs of the scope are computed there, and are those of the one
    // above while the values are the same.
    assert!(mock.calls().contains(&"demand curves in 1073741825".to_owned()));
    assert!(!has(&harness, "computing…"));

    type_into(&mut harness, "frequency", "2");
    assert_eq!(scope_values(&harness, "scope 2"), [(FREQUENCY, Some("12".into()))]);
    assert_eq!(harness.query_all_by_label("from Default").count(), 0);
    assert_eq!(state_of(&harness, "frequency"), "a value");
    // The scope above is as it was.
    assert_eq!(scope_values(&harness, "Default"), [(FREQUENCY, Some("1".into()))]);
    // The outputs are those of the scope: computing, while the one above is done.
    assert!(has(&harness, "computing…"));

    // A scope below it takes the value from there.
    new_scope(&mut harness);
    harness.get_by_label("from Default/scope 2");
    harness.get_by_label("go to scope 3");
    assert_eq!(
        scope_names(&harness),
        [("Default".to_owned(), 0), ("scope 2".to_owned(), 1), ("scope 3".to_owned(), 2)]
    );
    type_into(&mut harness, "sample a", "5");
    assert_eq!(scope_values(&harness, "scope 3").len(), 1);
    let snapshot = harness.state().snapshot();
    let below = snapshot.scopes.iter().find(|s| s.name == "scope 3").unwrap();
    assert_eq!(below.params[0].state.text.as_deref(), Some("12"));

    // It can be taken from above again.
    choose_state(&mut harness, "sample a", "use parent");
    assert!(scope_values(&harness, "scope 3").is_empty());
    assert!(calls_starting(&mock, "unset").len() == 1);

    // The inputs of the main scope are still those of the snapshot.
    harness.get_by_label("go to Default").click();
    steps(&mut harness);
    assert_eq!(
        harness.state().snapshot().params[0].state.text.as_deref(),
        Some("1")
    );
    assert!(!has(&harness, "computing…"));
}

#[test]
fn a_new_scope_is_named_before_it_is_made() {
    let (mock, mut harness) = tab_values_graph();
    open_scopes(&mut harness);
    scope_menu(&mut harness);
    harness.get_by_label("new scope below").click();
    steps(&mut harness);
    // Nothing is made while the name is asked for.
    assert!(calls_starting(&mock, "create").is_empty());
    harness.get_by_label("cancel new scope").click();
    steps(&mut harness);
    assert!(calls_starting(&mock, "create").is_empty());
    assert!(!has(&harness, "name of new scope"));

    // The field has the focus: Enter makes the scope with the name typed.
    scope_menu(&mut harness);
    harness.get_by_label("new scope below").click();
    steps(&mut harness);
    harness
        .get_by_label("name of new scope")
        .type_text("tuning");
    steps(&mut harness);
    harness.key_press(egui::Key::Enter);
    steps(&mut harness);
    assert_eq!(calls_starting(&mock, "create"), ["create scope tuning below Some(0)"]);
    harness.get_by_label("go to tuning");
    assert_eq!(
        harness.state().selected_scope().map(|s| s.name.as_str()),
        Some("tuning")
    );

    // A name taken by a scope next to it makes nothing.
    harness.get_by_label("go to Default").click();
    steps(&mut harness);
    scope_menu(&mut harness);
    harness.get_by_label("new scope below").click();
    steps(&mut harness);
    harness
        .get_by_label("name of new scope")
        .type_text("tuning");
    steps(&mut harness);
    assert!(
        harness
            .get_by_label("create scope")
            .accesskit_node()
            .is_disabled()
    );
    harness.get_by_label("name of new scope").type_text(" fine");
    steps(&mut harness);
    harness.get_by_label("create scope").click();
    steps(&mut harness);
    harness.get_by_label("go to tuning fine");
    let names = scope_names(&harness);
    assert_eq!(names[2], ("tuning fine".to_owned(), 1));
}

#[test]
fn a_scope_is_renamed_moved_and_deleted_through_the_menu() {
    let (mock, mut harness) = tab_values_graph();
    new_scope(&mut harness);
    new_scope(&mut harness);
    // scope 3 is below scope 2, which is below Default.
    scope_menu(&mut harness);
    harness.get_by_label("rename scope").click();
    steps(&mut harness);
    harness.get_by_label("name of scope").type_text("!");
    steps(&mut harness);
    harness.key_press(egui::Key::Enter);
    steps(&mut harness);
    assert_eq!(calls_starting(&mock, "rename"), ["rename scope 2 to scope 3!"]);
    harness.get_by_label("go to scope 3!");

    scope_menu(&mut harness);
    harness.get_by_label_contains("Move to…").click();
    steps(&mut harness);
    harness.get_by_label("move scope to Default").click();
    steps(&mut harness);
    assert_eq!(calls_starting(&mock, "move"), ["move scope 2 below Some(0)"]);
    assert_eq!(
        scope_names(&harness),
        [("Default".to_owned(), 0), ("scope 2".to_owned(), 1), ("scope 3!".to_owned(), 1)]
    );

    // The scope above it is shown again once it is deleted.
    scope_menu(&mut harness);
    harness.get_by_label("delete scope").click();
    steps(&mut harness);
    assert_eq!(calls_starting(&mock, "delete"), ["delete scope 2"]);
    assert_eq!(scope_names(&harness).len(), 2);
    assert_eq!(
        harness.state().selected_scope().map(|s| s.name.as_str()),
        Some("Default")
    );
}

#[test]
fn a_following_tab_shows_the_selected_scope_and_a_pinned_one_stays() {
    let (mock, mut harness) = tab_values_graph();
    harness.get_by_label("show table of curves").click();
    steps(&mut harness);
    let tab = Tab::Table(Target::result("curves"));
    new_scope(&mut harness);
    // Its own context, below whichever scope is shown.
    assert_eq!(harness.state().fixed(&tab).unwrap().scope, None);
    assert!(has_tab(&harness, "📋 curves"));
    assert_eq!(
        calls_starting(&mock, "set context"),
        ["set context 1 below 0", "set context 1 below 1073741825"]
    );
    assert!(harness.query_by_label_contains("go to tab").is_none());

    // Pinned, it stays; the outputs open another one, which follows.
    pin(&mut harness, "curves");
    harness.get_by_label("go to Default").click();
    steps(&mut harness);
    assert_eq!(scope_of_tab(&harness, &tab), "scope 2");
    assert!(has_tab(&harness, "📋 curves · scope 2"));
    harness.get_by_label("go to tab 📋 curves · scope 2");
    harness.get_by_label("show table of curves").click();
    steps(&mut harness);
    let second = tab_of_curves(1);
    assert_eq!(harness.state().fixed(&second).unwrap().scope, None);
    assert!(has_tab(&harness, "📋 curves"));
    assert_eq!(
        calls_starting(&mock, "set context").last().unwrap(),
        "set context 2 below 0"
    );
    // The values of the scope shown are those of the following tab.
    harness.get_by_label("go to scope 2").click();
    steps(&mut harness);
    type_into(&mut harness, "frequency", "2");
    harness.get_by_label("go to Default").click();
    steps(&mut harness);
    let snapshot = harness.state().snapshot();
    let first = snapshot.contexts.iter().find(|c| c.id == 1).unwrap();
    assert_eq!(first.params[0].state.text.as_deref(), Some("12"));
    let other = snapshot.contexts.iter().find(|c| c.id == 2).unwrap();
    assert_eq!(other.params[0].state.text.as_deref(), Some("1"));

    // Unpinned, it would follow beside the one which follows already: that
    // one is shown instead.
    click_tab(&mut harness, "📋 curves · scope 2");
    pin(&mut harness, "curves");
    assert!(harness.query_by_label_contains("go to tab").is_none());
    assert!(!harness.state().tables[&Target::result("curves")].open);
    assert!(harness.state().docking.visible(&second));
}

#[test]
fn what_is_done_in_a_following_tab_is_done_in_the_selected_scope() {
    let (_mock, mut harness) = tab_values_graph();
    new_scope(&mut harness);
    harness.get_by_label("show table of curves").click();
    steps(&mut harness);
    harness.get_by_label("row 3 of curves").click();
    steps(&mut harness);
    assert!(
        scope_values(&harness, "scope 2").contains(&(SAMPLE, Some("2".into()))),
        "{:?}",
        scope_values(&harness, "scope 2")
    );
    assert_eq!(contexts(&harness), [(1, vec![])]);
}

#[test]
fn pins_are_kept_after_a_restart() {
    let memory = Memory::default();
    let mock = of_file(tab_values_graph_only());
    let mut harness = started(&mock, &memory);
    mock.update(|s| s.engine.set_parameter(FREQUENCY, Some("1".into())));
    let run = mock.run_of(0);
    finish_table(&mock, run, ROWS);
    steps(&mut harness);
    harness.get_by_label("show table of curves").click();
    steps(&mut harness);
    pin(&mut harness, "curves");
    harness.get_by_label("show table of curves").click();
    steps(&mut harness);
    drop(harness);

    let mock = of_file(tab_values_graph_only());
    let harness = started(&mock, &memory);
    let scopes: Vec<_> = [0, 1]
        .map(|i| harness.state().fixed(&tab_of_curves(i)).unwrap().scope)
        .into();
    assert_eq!(scopes, [Some(0), None]);
}

#[test]
fn a_tab_is_moved_to_another_scope_from_its_menu() {
    let (mock, mut harness) = tab_values_graph();
    harness.get_by_label("show table of curves").click();
    steps(&mut harness);
    pin(&mut harness, "curves");
    new_scope(&mut harness);
    let tab = Tab::Table(Target::result("curves"));
    assert_eq!(scope_of_tab(&harness, &tab), "Default");
    tab_menu(&mut harness, "📋 curves · Default");
    harness.get_by_label_contains("Move to scope…").click();
    steps(&mut harness);
    harness.get_by_label("move tab to Default/scope 2").click();
    steps(&mut harness);
    assert_eq!(scope_of_tab(&harness, &tab), "scope 2");
    assert!(has_tab(&harness, "📋 curves · scope 2"));
    let moved = calls_starting(&mock, "set context");
    assert_eq!(moved.last().unwrap(), "set context 1 below 1073741825");
    // Its values are now those of the new scope.
    type_into(&mut harness, "frequency", "7");
    let snapshot = harness.state().snapshot();
    let context = snapshot.contexts.iter().find(|c| c.id == 1).unwrap();
    assert_eq!(context.params[0].state.text.as_deref(), Some("17"));
}

#[test]
fn a_tab_whose_scope_is_deleted_goes_below_the_scope_above_it() {
    let (mock, mut harness) = tab_values_graph();
    new_scope(&mut harness);
    new_scope(&mut harness);
    harness.get_by_label("show table of curves").click();
    steps(&mut harness);
    pin(&mut harness, "curves");
    let tab = Tab::Table(Target::result("curves"));
    assert_eq!(scope_of_tab(&harness, &tab), "scope 3");
    scope_menu(&mut harness);
    harness.get_by_label("delete scope").click();
    steps(&mut harness);
    assert_eq!(calls_starting(&mock, "delete"), ["delete scope 2"]);
    assert_eq!(scope_of_tab(&harness, &tab), "scope 2");
    // Nothing was lost on the way: the context is still there.
    assert_eq!(contexts(&harness), [(1, vec![])]);
    assert!(calls_starting(&mock, "drop").is_empty());
}

#[test]
fn a_tab_whose_scope_is_not_there_goes_below_the_one_shown() {
    let (_mock, mut harness) = tab_values_graph();
    harness.get_by_label("show table of curves").click();
    steps(&mut harness);
    let tab = Tab::Table(Target::result("curves"));
    harness.state_mut().fixed_mut(&tab).unwrap().scope = Some(77);
    harness.state_mut().fixed_mut(&tab).unwrap().id = None;
    steps(&mut harness);
    assert_eq!(scope_of_tab(&harness, &tab), "Default");
}

#[test]
fn closing_a_tab_drops_its_pin() {
    let (_mock, mut harness) = tab_values_graph();
    harness.get_by_label("show table of curves").click();
    steps(&mut harness);
    pin(&mut harness, "curves");
    let tab = Tab::Table(Target::result("curves"));
    harness.state_mut().close(&tab);
    steps(&mut harness);
    assert_eq!(harness.state().fixed(&tab).unwrap().scope, None);
    // Gone from the session too.
    assert!(contexts(&harness).is_empty());
    harness.get_by_label("show table of curves").click();
    steps(&mut harness);
    assert!(has_tab(&harness, "📋 curves"));
    assert_eq!(contexts(&harness), [(2, vec![])]);
}
#[test]
fn the_selected_scope_is_kept_with_the_file() {
    let memory = Memory::default();
    let mock = of_file(tab_values_graph_only());
    let mut harness = started(&mock, &memory);
    mock.update(|s| s.engine.set_parameter(FREQUENCY, Some("1".into())));
    let run = mock.run_of(0);
    finish_table(&mock, run, ROWS);
    steps(&mut harness);
    new_scope(&mut harness);
    harness.get_by_label("show table of curves").click();
    steps(&mut harness);
    pin(&mut harness, "curves");
    drop(harness);

    // The session has no scope 2 in this test, as its database is not kept.
    let mock = of_file(tab_values_graph_only());
    mock.update(|s| {
        s.scopes.create(Some(0), "scope 2").unwrap();
        s.apply_scopes();
    });
    let harness = started(&mock, &memory);
    assert_eq!(
        harness.state().selected_scope().map(|s| s.name.as_str()),
        Some("scope 2")
    );
    assert!(has_tab(&harness, "📋 curves · scope 2"));
}

/// Pins or unpins the tab of `name`.
fn pin(harness: &mut Harness<'static, PlexureApp>, name: &str) {
    harness.get_by_label(&format!("pin {name}")).click();
    steps(harness);
}

/// Opens the menu of the tab with `title`.
fn tab_menu(harness: &mut Harness<'static, PlexureApp>, title: &str) {
    harness
        .get_by_role_and_label(Role::Tab, &titled(title))
        .click_secondary();
    steps(harness);
}

#[test]
fn a_tab_has_a_short_title_and_its_details_on_hover() {
    let (_mock, mut harness) = tab_values_graph();
    harness.get_by_label("show table of curves").click();
    steps(&mut harness);
    pin(&mut harness, "curves");
    new_scope(&mut harness);
    harness.get_by_label("show table of curves").click();
    steps(&mut harness);
    // A following tab says no scope; a pinned one does.
    assert!(has_tab(&harness, "📋 curves"));
    pin_values(&mut harness, "curves (2)");
    assert!(has_tab(&harness, "📋 curves · pinned 1"));

    harness
        .get_by_role_and_label(Role::Tab, "📋 curves · pinned 1")
        .hover();
    harness.run_steps(8);
    harness.get_by_label_contains("Pinned to scope: Default/scope 2/pinned 1");
    harness.get_by_label_contains("Its values: frequency=");
    harness.get_by_label_contains("Duplicate 2 of this result");

    // Cut short.
    let long = "n".repeat(60);
    let tab = Tab::Table(Target::result("curves"));
    harness.state_mut().set_title(&tab, Some(long));
    steps(&mut harness);
    let expected = format!("📋 {}…", "n".repeat(37));
    assert!(has_tab(&harness, &expected));
}
#[test]
fn a_tab_is_renamed_through_its_menu_and_the_title_is_kept() {
    let (_mock, mut harness) = tab_values_graph();
    harness.get_by_label("show table of curves").click();
    steps(&mut harness);
    tab_menu(&mut harness, "📋 curves");
    harness.get_by_label_contains("Title").click();
    steps(&mut harness);
    // A click into the field leaves the menu open.
    harness.get_by_label("rename tab").click();
    steps(&mut harness);
    harness.get_by_label("rename tab").type_text("spectrum");
    steps(&mut harness);
    harness.key_press(egui::Key::Enter);
    steps(&mut harness);
    assert!(has_tab(&harness, "📋 spectrum"));
    assert!(!has_tab(&harness, "📋 curves"));

    // Kept with the tab, which is saved with its values.
    let tab = Tab::Table(Target::result("curves"));
    let saved =
        serde_json::to_string(&harness.state().tables[&Target::result("curves")].fixed).unwrap();
    let back: crate::tab_values::Fixed = serde_json::from_str(&saved).unwrap();
    assert_eq!(back.title.as_deref(), Some("spectrum"));

    // The marks stay.
    pin(&mut harness, "curves");
    assert!(has_tab(&harness, "📋 spectrum 📌"));

    // Duplicates do not take it.
    harness.state_mut().duplicate_later(tab);
    steps(&mut harness);
    assert!(has_tab(&harness, "📋 curves · pinned 1"));

    tab_menu(&mut harness, "📋 spectrum · Default");
    harness.get_by_label_contains("Title").click();
    steps(&mut harness);
    harness.get_by_label("Reset title").click();
    steps(&mut harness);
    assert!(!has_tab(&harness, "📋 spectrum · Default"));
}

#[test]
fn tabs_of_a_scope_are_tinted_alike() {
    let (_mock, mut harness) = tab_values_graph();
    harness.get_by_label("show table of curves").click();
    steps(&mut harness);
    let plain = Tab::Table(Target::result("curves"));
    // With one scope, there is nothing to tell apart.
    assert_eq!(crate::tab_values::tint(harness.state(), &plain), None);
    new_scope(&mut harness);
    new_scope(&mut harness);
    harness.state_mut().pin(&plain);
    let a = harness.state().following_tab(plain.clone());
    harness
        .state_mut()
        .requests
        .push(crate::Request::new(a, false));
    steps(&mut harness);
    harness.state_mut().select_scope(1);
    harness.state_mut().pin(&tab_of_curves(1));
    let state = harness.state();
    let first = crate::tab_values::tint(state, &plain);
    let second = crate::tab_values::tint(state, &tab_of_curves(1));
    assert_eq!(first, Some(crate::scopes::color(2)));
    assert_eq!(second, Some(crate::scopes::color(1)));
    assert_ne!(first, second);
}

fn tab_of_curves(instance: u32) -> Tab {
    Tab::Table(Target {
        instance,
        ..Target::result("curves")
    })
}

/// Nodes `frame`, `value`, `img`, `plot` and `lonely`, the first four computed.
fn previewed() -> (Mock, Harness<'static, PlexureApp>) {
    let mut g = GraphBuilder::new();
    g.add_node("frame", None, vec![], "polars.DataFrame")
        .unwrap();
    g.add_node("value", None, vec![], "str").unwrap();
    let img = g.add_node("img", None, vec![], "ndarray").unwrap();
    g.nodes[img.0].image = Some(ImageSpec::new("HxWx3", None, None).unwrap());
    let plot = g
        .add_node("plot", None, vec![], plexure_core::FIGURE)
        .unwrap();
    g.nodes[plot.0].plot = Some(PlotSettings::default());
    g.add_node("lonely", None, vec![], "int").unwrap();
    let (mock, mut harness) = connected(g.build().unwrap());
    let column = |name: &str| Column {
        name: name.into(),
        dtype: "Int64".into(),
    };
    let image = |figure| {
        Some(Box::new(ImageInfo {
            dims: None,
            batch: None,
            figure,
            ..batch_info()
        }))
    };
    let outputs = [
        Output {
            text: "1204 rows × 3 columns".into(),
            table: Some(TableInfo {
                rows: 1204,
                array: false,
                columns: [column("a"), column("b"), column("c")].into(),
            }),
            ..Output::default()
        },
        Output {
            text: "one\ntwo\nthree\nfour\nfive\nsix\nseven".into(),
            ty: "str".into(),
            ..Output::default()
        },
        Output {
            text: "image".into(),
            image: image(false),
            ..Output::default()
        },
        Output {
            text: "plot".into(),
            image: image(true),
            ..Output::default()
        },
    ];
    let requests = mock.0.borrow_mut().engine.take_requests();
    for (i, output) in outputs.into_iter().enumerate() {
        let run = requests
            .iter()
            .find_map(|r| match r {
                Request::Run { run, node, .. } if *node == i => Some(*run),
                _ => None,
            })
            .unwrap();
        mock.update(|s| s.engine.done(run, output));
    }
    show_room_for_previews(&mut harness);
    (mock, harness)
}

/// The view of the graph with room to the right of the nodes.
fn show_room_for_previews(harness: &mut Harness<'static, PlexureApp>) {
    harness.state_mut().scene_rect =
        Rect::from_min_max(egui::pos2(-10.0, -10.0), egui::pos2(520.0, 300.0));
    steps(harness);
}

fn eye(_: &Harness<'static, PlexureApp>, node: &str) -> String {
    format!("{node}: A result for the current values is there; it was made by running the node")
}

/// Presses and releases at what is in the graph (a plain click does not reach it).
fn click_labelled(harness: &mut Harness<'static, PlexureApp>, label: &str) {
    let bounds = harness
        .get_by_label(label)
        .accesskit_node()
        .raw_bounds()
        .unwrap();
    let center = egui::pos2(
        ((bounds.x0 + bounds.x1) / 2.0) as f32,
        ((bounds.y0 + bounds.y1) / 2.0) as f32,
    );
    let pos = harness.state().graph_to_screen() * center;
    harness.hover_at(pos);
    harness.drag_at(pos);
    harness.drop_at(pos);
    steps(harness);
}

/// Clicks the eye in the header of the node, where the graph is drawn.
fn click_eye(harness: &mut Harness<'static, PlexureApp>, node: usize) {
    let rect = harness.state().layout().nodes[node];
    let at = egui::pos2(rect.left() + 15.0, rect.top() + layout::HEADER_HEIGHT / 2.0);
    let pos = harness.state().graph_to_screen() * at;
    harness.hover_at(pos);
    harness.drag_at(pos);
    harness.drop_at(pos);
    steps(harness);
}

#[test]
fn the_eye_of_a_result_opens_and_closes_a_preview_of_it() {
    let (_mock, mut harness) = previewed();
    // Only where there is a result.
    assert!(
        harness
            .query_by_label_contains("lonely: A result for the current values")
            .is_none()
    );
    assert!(harness.query_by_label("preview of frame").is_none());
    click_eye(&mut harness, 0);
    harness.get_by_label("1 204 rows × 3 columns");
    assert!(harness.state().node_marks()[0].previewing);
    // Several at once.
    click_eye(&mut harness, 1);
    harness.get_by_label("1 204 rows × 3 columns");
    harness.get_by_label("close the preview of value");
    harness.get_by_label_contains("one\ntwo\nthree\nfour\nfive\n…");
    click_eye(&mut harness, 0);
    assert!(
        harness
            .query_by_label_contains("1 204 rows × 3 columns")
            .is_none()
    );
    click_labelled(&mut harness, "close the preview of value");
    assert!(
        harness
            .query_by_label("close the preview of value")
            .is_none()
    );
    assert!(!harness.state().previews.is_open("value"));
}

#[test]
fn the_preview_of_an_image_is_a_small_texture_asked_for_once() {
    let (mock, mut harness) = previewed();
    mock.0.borrow_mut().image_size = Some((1000, 500));
    click_eye(&mut harness, 2);
    harness.get_by_label("preview of img");
    steps(&mut harness);
    let queries = mock.0.borrow().image_queries.clone();
    assert_eq!(queries.len(), 1, "{queries:?}");
    assert_eq!((queries[0].index, queries[0].plot), (0, None));
    let size = harness
        .get_by_label("preview of img")
        .accesskit_node()
        .raw_bounds();
    let size = size.map(|b| (b.x1 - b.x0).max(b.y1 - b.y0)).unwrap();
    // In points of the graph, which the accessibility tree has.
    assert!((199.5..=200.5).contains(&size), "{size}");
}

#[test]
fn the_preview_of_a_plot_asks_for_a_small_fixed_picture() {
    let (mock, mut harness) = previewed();
    click_eye(&mut harness, 3);
    harness.get_by_label("preview of plot");
    let queries = mock.0.borrow().image_queries.clone();
    assert_eq!(queries.len(), 1);
    assert_eq!(queries[0].plot, Some(crate::graph_preview::PLOT_RENDER));
}

#[test]
fn a_preview_keeps_its_content_under_a_spinner_while_the_node_is_computed_again() {
    let (mock, mut harness) = previewed();
    click_eye(&mut harness, 1);
    mock.update(|s| s.engine.recompute(NodeId(1)));
    mock.0.borrow_mut().calls.clear();
    steps(&mut harness);
    // Computing again, no result: the preview stays, its eye is gone.
    harness.get_by_label("close the preview of value");
    assert!(harness.query_by_label(&eye(&harness, "value")).is_none());
}

#[test]
fn previews_of_nodes_which_are_gone_are_closed() {
    let mut harness = marked_app(vec![done_from(plexure_core::Origin::Computed); 3]);
    show_room_for_previews(&mut harness);
    click_eye(&mut harness, 0);
    assert!(!harness.state().previews.is_empty());
    let mut g = GraphBuilder::new();
    g.add_node("other", None, vec![], "int").unwrap();
    let graph = g.build().unwrap();
    harness.state_mut().apply(Snapshot {
        graph,
        nodes: vec![NodeState::Waiting],
        ..Snapshot::default()
    });
    steps(&mut harness);
    assert!(harness.state().previews.is_empty());
}

/// `img(k)` edited by the table `Cell` (kept by `k`, with a shape and a field), `stats` which
/// queries it, and a `persist` node `measure` which `trend` queries the history of.
fn tables_and_stored_results() -> Graph {
    use plexure_core::graph::{Annotate, LayerField, Metadata, Query, Region, ShapeKind};
    let mut g = GraphBuilder::new();
    let k = g.add_parameter("int", Some("k".into()));
    let img = g
        .add_node(
            "img",
            None,
            vec![input("k", "int", Binding::Parameter { parameter: k })],
            "ndarray",
        )
        .unwrap();
    g.nodes[img.0].image = Some(ImageSpec::new("HxWx3", None, None).unwrap());
    let mut table = Metadata::new("Cell", vec![k], true);
    table.region = Some(Region {
        field: "area".into(),
        shape: ShapeKind::Rectangle,
    });
    table.fields.push(LayerField {
        name: "note".into(),
        ty: "str".into(),
        choices: None,
        default: String::new(),
    });
    let table = g.push_table(table);
    g.nodes[img.0].annotate = Some(Annotate {
        tables: vec![table],
    });
    let own = Binding::Table { table, all: false };
    g.add_node("stats", None, vec![input("cells", "int", own)], "int")
        .unwrap();
    let measure = g.add_node("measure", None, vec![], "float").unwrap();
    g.nodes[measure.0].storage = plexure_core::Storage {
        persist: true,
        version: Some("1".into()),
        ..plexure_core::Storage::default()
    };
    let history = Binding::Query {
        node: measure,
        what: Query::History,
    };
    g.add_node(
        "trend",
        None,
        vec![input("history", "DataFrame", history)],
        "int",
    )
    .unwrap();
    g.build().unwrap()
}

#[test]
fn a_table_of_metadata_is_a_box_with_its_keys_and_fields_which_highlights_its_editors_and_readers()
{
    let graph = tables_and_stored_results();
    let (_, mut harness) = connected(graph.clone());
    steps(&mut harness);
    harness.get_by_label("🗄 Cell");
    harness.get_by_label("key k");
    harness.get_by_label("area: Rectangle  · shape");
    harness.get_by_label("note: str");

    // After its editor, and not where what queries it is.
    let layout = harness.state().layout().clone();
    assert_eq!(layout.tables.len(), 1);
    assert!(layout.tables[0].min.x >= layout.nodes[0].max.x);
    assert!(!layout.tables[0].intersects(layout.nodes[1]));

    // Clicking the box selects it.
    let at = layout.tables[0].center();
    let at = harness.state().graph_to_screen() * at;
    harness.drag_at(at);
    harness.drop_at(at);
    steps(&mut harness);
    let table = plexure_core::MetadataId(0);
    assert_eq!(harness.state().selection.primary(), Some(Selection::Table(table)));

    // With the edges of tables followed, the editor is upstream and what queries
    // it downstream.
    let settings = HighlightSettings {
        directions: Directions::Both,
        edges: [EdgeGroup::Annotations].into(),
    };
    let highlight = Highlight::of(&graph, &GraphSelection::of([Selection::Table(table)]), Some(&settings));
    assert_eq!(highlight.tables.get(&table), Some(&Relation::Selected));
    assert_eq!(highlight.nodes.get(&NodeId(0)), Some(&Relation::Upstream));
    assert_eq!(highlight.nodes.get(&NodeId(1)), Some(&Relation::Downstream));
    assert_eq!(highlight.nodes.len(), 2);
    // And the table is part of the way from a node which queries it.
    let highlight = Highlight::of(&graph, &GraphSelection::of([Selection::Node(NodeId(1))]), Some(&settings));
    assert_eq!(highlight.tables.get(&table), Some(&Relation::Upstream));

    // It is where it was moved to after a reload.
    let moved = egui::pos2(-40.0, 500.0);
    harness
        .state_mut()
        .placed
        .insert(table_identity(&graph, 0), moved);
    harness.state_mut().relayout();
    assert_eq!(harness.state().layout().tables[0].min, moved);
}

#[test]
fn an_edge_through_a_table_says_what_it_is_when_hovered() {
    let (_, mut harness) = connected(tables_and_stored_results());
    steps(&mut harness);
    let layout = harness.state().layout().clone();
    let header = layout::HEADER_HEIGHT / 2.0;
    // Editor to table: from the header of the first to the header of the second.
    let from = egui::pos2(layout.nodes[0].right(), layout.nodes[0].top() + header);
    let to = egui::pos2(layout.tables[0].left(), layout.tables[0].top() + header);
    let middle = harness.state().graph_to_screen() * from.lerp(to, 0.5);
    harness.hover_at(middle);
    steps(&mut harness);
    harness.get_by_label_contains("edits edge");
    harness.get_by_label_contains("img -> Cell (table)");
}

#[test]
fn a_persist_node_has_a_row_of_stored_results_which_opens_them_and_where_history_edges_start() {
    let graph = tables_and_stored_results();
    let measure = NodeId(2);
    let table = plexure_core::database::table(&graph, measure, "a.py").unwrap();
    let mock = Mock::new(graph.clone());
    mock.update(|s| {
        s.engine.set_database(Some(plexure_core::Database {
            annotations: Default::default(),
            disabled: Default::default(),
            results: Box::<TwoRows>::default(),
            tables: [(measure, Ok(table))].into(),
            mismatched: Default::default(),
            data: None,
        }));
        let graph = s.engine.graph().clone();
        s.set_graph(graph);
    });
    let app = PlexureApp::from_snapshot(mock.snapshot()).with_backend(mock.clone());
    let mut harness = harness(app);
    steps(&mut harness);
    harness.get_by_label("🗄 results · measure@1");
    // The box has room for it, and no other node has one.
    let layout = harness.state().layout().clone();
    let row_top = layout.nodes[2].top() + layout::HEADER_HEIGHT;
    assert_eq!(
        layout.nodes[2].height(),
        layout::node_height(false, 0, true)
    );
    assert_eq!(
        layout.nodes[3].height(),
        layout::node_height(false, 1, false)
    );

    // The history edge starts at the row's port, not at the header.
    let row = row_top + layout::ROW_HEIGHT / 2.0;
    let from = egui::pos2(layout.nodes[2].right(), row);
    let input = layout.nodes[3].top() + layout::HEADER_HEIGHT + layout::ROW_HEIGHT / 2.0;
    let to = egui::pos2(layout.nodes[3].left(), input);
    let middle = harness.state().graph_to_screen() * from.lerp(to, 0.5);
    harness.hover_at(middle);
    steps(&mut harness);
    harness.get_by_label_contains("history query edge");
    harness.get_by_label_contains("measure (stored results) -> trend (input history)");
    harness.hover_at(egui::pos2(0.0, 0.0));
    steps(&mut harness);

    // Clicking the row opens the stored results as a table.
    assert!(
        harness
            .state()
            .snapshot()
            .storing
            .tables
            .contains_key(&measure)
    );
    let click = |harness: &mut Harness<'static, PlexureApp>| {
        let pos = harness.state().graph_to_screen() * egui::pos2(from.x - 40.0, row);
        harness.hover_at(pos);
        harness.drag_at(pos);
        harness.drop_at(pos);
        steps(harness);
        steps(harness);
    };
    click(&mut harness);
    assert_eq!(harness.state().shown_tables().len(), 1);
}

// --- Exports ---------------------------------------------------------------------

/// `frequency: int` (1), `curves(f)` a table and `shot(f)` an image, both done,
/// and the tabs of both open.
fn export_graph() -> (Mock, Harness<'static, PlexureApp>) {
    use plexure_core::ViewKind;
    let mut g = GraphBuilder::new();
    let frequency = g.add_parameter("int", Some("frequency".into()));
    let param = || {
        vec![input(
            "f",
            "int",
            Binding::Parameter {
                parameter: frequency,
            },
        )]
    };
    let curves = g
        .add_node("curves", None, param(), "polars.DataFrame")
        .unwrap();
    g.nodes[curves.0].view = Some(ViewKind::Table);
    let shot = g
        .add_node("shot", None, param(), "PIL.Image.Image")
        .unwrap();
    g.nodes[shot.0].view = Some(ViewKind::Image);
    let (mock, mut harness) = connected(g.build().unwrap());
    mock.update(|s| s.engine.set_parameter(FREQUENCY, Some("1".into())));
    let runs: Vec<(usize, u64)> = (mock.0.borrow_mut().engine.take_requests().iter())
        .filter_map(|r| match r {
            plexure_core::Request::Run { run, node, .. } => Some((*node, *run)),
            _ => None,
        })
        .collect();
    let run_of = |node: usize| runs.iter().find(|r| r.0 == node).unwrap().1;
    finish_table(&mock, run_of(0), 3);
    let run = run_of(1);
    mock.update(|s| {
        s.engine.done(
            run,
            Output {
                text: "image".into(),
                ty: "PIL.Image.Image".into(),
                image: Some(Box::new(ImageInfo {
                    batch: None,
                    dims: None,
                    ..batch_info()
                })),
                ..Output::default()
            },
        )
    });
    steps(&mut harness);
    harness.get_by_label("show table of curves").click();
    steps(&mut harness);
    harness.get_by_label("show image of shot").click();
    steps(&mut harness);
    (mock, harness)
}

#[test]
fn the_menus_of_image_and_table_tabs_offer_exports() {
    let (_mock, mut harness) = export_graph();
    for tab in [
        format!("{} curves", icons::TABLE),
        format!("{} shot", icons::IMAGE),
    ] {
        tab_menu(&mut harness, &tab);
        harness.get_by_label("Export…");
        harness.get_by_label("Add exporter…");
        harness.key_press(egui::Key::Escape);
        steps(&mut harness);
    }
}

#[test]
fn the_export_window_shows_the_first_file_and_starts_a_job_of_the_values_shown() {
    let (mock, mut harness) = export_graph();
    tab_menu(&mut harness, &format!("{} shot", icons::IMAGE));
    harness.get_by_label("Export…").click();
    steps(&mut harness);
    // Below the root, by a default pattern which is the hint of the field.
    assert!(has(&harness, "First file: shot.png"));
    assert!(has(&harness, "the root"));
    // A path which makes no sense is told, and nothing is started.
    type_in_field(&mut harness, "path of the export", "shot.pn");
    assert!(has(&harness, "has to end in"));
    assert!(!enabled(&harness, "export"));
    harness.get_by_label("path of the export").focus();
    steps(&mut harness);
    for _ in 0..7 {
        harness.key_press(egui::Key::Backspace);
    }
    steps(&mut harness);
    type_in_field(
        &mut harness,
        "path of the export",
        "d/shot_f{frequency}.png",
    );
    assert!(has(&harness, "First file: d/shot_f1.png"));
    harness.get_by_label("export").click();
    steps(&mut harness);
    let tab = Tab::Image(Target::result("shot"));
    let context = harness.state().fixed(&tab).unwrap().context().unwrap();
    let state = mock.0.borrow();
    let wanted = format!("start job of shot freeze Some({context})");
    assert!(state.calls.contains(&wanted), "{:?}", state.calls);
    let job = state.jobs.statuses().remove(0).job;
    assert_eq!(job.exports[0].path, "d/shot_f{frequency}.png");
    assert_eq!(job.base, None);
    assert!(!job.automatic);
    drop(state);
    // The window goes on with the job.
    assert!(has(&harness, "shot: writing"));
}

/// The "Export…" window of `shot`, with the session's root at `/work`.
fn open_export_window() -> (Mock, Harness<'static, PlexureApp>) {
    let (mock, mut harness) = export_graph();
    mock.update(|s| s.root = Some("/work".into()));
    steps(&mut harness);
    tab_menu(&mut harness, &format!("{} shot", icons::IMAGE));
    harness.get_by_label("Export…").click();
    steps(&mut harness);
    (mock, harness)
}

#[test]
fn a_placeholder_button_inserts_at_the_cursor() {
    let (_mock, mut harness) = open_export_window();
    type_in_field(&mut harness, "path of the export", "shot.png");
    harness.key_press(egui::Key::Home);
    steps(&mut harness);
    harness.get_by_label("insert {frequency}").click();
    steps(&mut harness);
    let value = |h: &Harness<'static, PlexureApp>| h.get_by_label("path of the export").value();
    assert_eq!(value(&harness).as_deref(), Some("{frequency}shot.png"));
    // The cursor is behind what was inserted: the next goes after it.
    harness.get_by_label("insert {index}").click();
    steps(&mut harness);
    assert_eq!(
        value(&harness).as_deref(),
        Some("{frequency}{index}shot.png")
    );
    // A field which was not used takes it at the end.
    harness.get_by_label("path of the export").focus();
    steps(&mut harness);
    harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    harness.key_press(egui::Key::Backspace);
    steps(&mut harness);
    harness.get_by_label("insert {node}").click();
    steps(&mut harness);
    assert_eq!(value(&harness).as_deref(), Some("{node}"));
}

#[test]
fn the_export_window_previews_the_whole_path() {
    let (_mock, mut harness) = open_export_window();
    // Without a base directory: the root.
    assert!(has(&harness, "First file: /work/shot.png"));
    type_in_field(&mut harness, "path of the export", "d/f{frequency}.png");
    assert!(has(&harness, "First file: /work/d/f1.png"));
    // A pattern which is refused says why beside the path.
    harness.get_by_label("path of the export").focus();
    steps(&mut harness);
    harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    type_in_field(&mut harness, "path of the export", "../x.png");
    assert!(has(&harness, "has to stay inside the base directory"));
}

#[test]
fn browse_picks_the_folder_and_the_name_of_the_file() {
    let (_mock, mut harness) = open_export_window();
    harness.get_by_label("browse for the file").click();
    steps(&mut harness);
    // In save mode, in the root, with the kinds of file of an image.
    harness.get_by_label("name of the file");
    harness.get_by_label("pick data/").click();
    harness.key_press(egui::Key::Enter);
    steps(&mut harness);
    harness.get_by_label("name of the file").focus();
    steps(&mut harness);
    harness.get_by_label("name of the file").type_text("fig");
    steps(&mut harness);
    harness.get_by_label("Save").click();
    steps(&mut harness);
    assert_eq!(
        harness.get_by_label("path of the export").value().as_deref(),
        Some("fig.png")
    );
    assert!(has(&harness, "First file: /work/data/fig.png"));
}

#[test]
fn the_jobs_tab_previews_the_files_of_a_job_of_the_code() {
    let (mock, mut harness) = export_graph();
    mock.update(|s| {
        s.root = Some("/work".into());
        let MockState { engine, jobs, .. } = s;
        let job = plexure_core::Job {
            name: "plots".into(),
            targets: vec!["shot".into()],
            axes: vec![plexure_core::Axis {
                label: "frequency".into(),
                ty: "int".into(),
                values: plexure_core::JobValues::List {
                    values: vec!["1".into(), "2".into()],
                },
            }],
            exports: vec![plexure_core::Export {
                node: "shot".into(),
                path: "f{frequency}/x.png".into(),
                plot: None,
            }],
            base: Some("out".into()),
            ..plexure_core::Job::default()
        };
        let code = plexure_core::CodeJob { job, problems: Vec::new() };
        jobs.set_code(engine, vec![code]);
    });
    harness
        .state_mut()
        .requests
        .push(crate::Request::new(Tab::Jobs, false));
    steps(&mut harness);
    assert!(has(&harness, "First file: /work/out/f1/x.png"));
    // A pattern the job cannot have is told beside it.
    mock.update(|s| {
        let MockState { engine, jobs, .. } = s;
        let mut code = plexure_core::CodeJob {
            job: jobs.statuses()[0].job.clone(),
            problems: Vec::new(),
        };
        code.job.exports[0].path = "x.png".into();
        jobs.set_code(engine, vec![code]);
    });
    steps(&mut harness);
    assert!(has(&harness, "`{frequency}` is missing"));
}

#[test]
fn a_pattern_without_the_parameter_which_varies_is_refused_in_the_job_editor() {
    use plexure_core::ViewKind;
    let mut g = GraphBuilder::new();
    let frequency = g.add_parameter("int", Some("frequency".into()));
    let param = input(
        "f",
        "int",
        Binding::Parameter {
            parameter: frequency,
        },
    );
    let shot = g
        .add_node("shot", None, vec![param], "PIL.Image.Image")
        .unwrap();
    g.nodes[shot.0].view = Some(ViewKind::Image);
    g.nodes[shot.0].storage.cache = true;
    let (_mock, mut harness) = connected(g.build().unwrap());
    tall_window(&mut harness);
    steps(&mut harness);
    harness.get_by_label("details of shot").click();
    steps(&mut harness);
    harness
        .get_by_role_and_label(Role::Button, "job shot")
        .click();
    steps(&mut harness);
    // Base directory: the root by default.
    assert!(has(&harness, "the root"));
    assert!(!has(&harness, "path of shot"));
    harness.get_by_label("export shot").click();
    steps(&mut harness);
    // The placeholders are buttons, and the path of the first file is shown.
    harness.get_by_label("insert {node}");
    harness.get_by_label("vary frequency").click();
    steps(&mut harness);
    type_in_field(&mut harness, "values of frequency", "1, 2, 3");
    assert!(has(&harness, "3 combinations"));
    // Empty, the default is used, and it names what varies.
    assert!(enabled(&harness, "start job"));
    // A pattern which gives the combinations one file is refused, at the field.
    type_in_field(&mut harness, "path of shot", "x.png");
    assert!(has(&harness, "`{frequency}` is missing"));
    assert!(has(&harness, "3 values of frequency"));
    assert!(!enabled(&harness, "start job"));
    // In a directory it counts.
    harness.get_by_label("path of shot").focus();
    steps(&mut harness);
    for _ in 0..5 {
        harness.key_press(egui::Key::Backspace);
    }
    steps(&mut harness);
    type_in_field(&mut harness, "path of shot", "f{frequency}/x.png");
    assert!(!has(&harness, "is missing"));
    assert!(enabled(&harness, "start job"));
    // Unticked, nothing is exported.
    harness.get_by_label("export shot").click();
    steps(&mut harness);
    assert!(!has(&harness, "path of shot"));
}

/// The "Export…" window of `shot` started a job, and the session found the
/// picture done and a file in the way.
fn export_with_a_file_in_the_way() -> (Mock, Harness<'static, PlexureApp>) {
    let (mock, mut harness) = export_graph();
    tab_menu(&mut harness, &format!("{} shot", icons::IMAGE));
    harness.get_by_label("Export…").click();
    steps(&mut harness);
    harness.get_by_label("export").click();
    steps(&mut harness);
    mock.update(|s| {
        for _ in 0..3 {
            s.jobs.advance(&mut s.engine, true);
        }
        let task = s.jobs.take_exports().remove(0);
        let held = plexure_core::Held {
            path: "shot.png".into(),
            target: "/srv/root/shot.png".into(),
            bytes: std::sync::Arc::new(vec![1]),
        };
        let written = plexure_core::Written {
            pending: 1,
            ..Default::default()
        };
        s.jobs.exported(task.id, Ok(written), vec![held]);
    });
    steps(&mut harness);
    (mock, harness)
}

fn count_of(harness: &Harness<'static, PlexureApp>, label: &str) -> usize {
    harness.query_all_by_label(label).count()
}

#[test]
fn files_which_would_be_overwritten_wait_for_a_click_which_can_discard_them() {
    let (mock, mut harness) = export_with_a_file_in_the_way();
    tall_window(&mut harness);
    assert!(has(
        &harness,
        "1 file exists with other contents and is not overwritten"
    ));
    // The window and the panel both have the buttons.
    assert_eq!(count_of(&harness, "confirm shot.png"), 2);
    harness
        .get_all_by_label("discard shot.png")
        .last()
        .unwrap()
        .click();
    steps(&mut harness);
    let calls = mock.0.borrow().calls.clone();
    assert!(
        calls.contains(&"discard exports of 1: Some([\"shot.png\"])".to_owned()),
        "{calls:?}"
    );
    assert_eq!(count_of(&harness, "confirm shot.png"), 0);
}

#[test]
fn confirm_all_sends_every_path_of_the_job() {
    let (mock, mut harness) = export_with_a_file_in_the_way();
    tall_window(&mut harness);
    harness
        .get_all_by_label("confirm all files")
        .last()
        .unwrap()
        .click();
    steps(&mut harness);
    let calls = mock.0.borrow().calls.clone();
    assert!(
        calls.contains(&"confirm exports of 1: None".to_owned()),
        "{calls:?}"
    );
    assert_eq!(count_of(&harness, "confirm shot.png"), 0);
}

#[test]
fn an_exporter_of_a_tab_with_values_has_its_context_fixed() {
    let (mock, mut harness) = export_graph();
    pin_values(&mut harness, "shot");
    let tab = Tab::Image(Target::result("shot"));
    let context = harness.state().fixed(&tab).unwrap().context().unwrap();
    tab_menu(&mut harness, &format!("{} shot · pinned 1", icons::IMAGE));
    harness.get_by_label("Add exporter…").click();
    steps(&mut harness);
    harness.get_by_label("add exporter").click();
    steps(&mut harness);
    let state = mock.0.borrow();
    let wanted = format!("save job of shot freeze Some({context})");
    assert!(state.calls.contains(&wanted), "{:?}", state.calls);
    // The values were fixed as the tab has them, not the inputs.
    let saved = state.jobs.automatic();
    assert_eq!(saved.len(), 1);
    assert_eq!(saved[0].name, format!("{} shot · pinned 1", icons::IMAGE));
    assert_eq!(
        saved[0].axes[0].values,
        plexure_core::JobValues::List {
            values: vec!["1".into()]
        }
    );
}

/// The boxes of the layout.
fn boxes_of(app: &PlexureApp) -> Vec<Rect> {
    app.layout().boxes().copied().collect()
}

#[test]
fn a_reload_which_adds_a_node_places_only_what_is_new() {
    let mock = of_file(sample());
    let mut app = PlexureApp::from_snapshot(mock.snapshot());
    // A box which was moved stays moved, one which was not stays where it was put.
    let moved = app.layout.nodes[1].min + egui::vec2(15.0, 300.0);
    let identity = node_identity(&app.snapshot.graph, 1);
    app.placed.insert(identity, moved);
    app.relayout();
    let before = boxes_of(&app);
    let mut graph = sample().to_builder();
    let own = vec![input("x", "int", Binding::Node { node: NodeId(0) })];
    graph.add_node("extra", None, own, "int").unwrap();
    let mut snapshot = mock.snapshot();
    snapshot.graph = graph.build().unwrap();
    snapshot.nodes.push(NodeState::Waiting);
    app.apply(snapshot);
    let after = boxes_of(&app);
    // The boxes are nodes, then parameters, then tables: the new node is last of
    // the nodes.
    let nodes = sample().nodes().len();
    assert_eq!(app.layout.nodes[1].min, moved);
    assert_eq!(&after[..nodes], &before[..nodes]);
    assert_eq!(&after[nodes + 1..], &before[nodes..]);
    let new = after[nodes];
    assert!(after.iter().filter(|b| **b != new).all(|b| !b.intersects(new)));
    // And the place of the new one is kept for the next time.
    let extra = node_identity(&app.snapshot.graph, nodes);
    assert_eq!(app.placed[&extra], new.min);
}

#[test]
fn reset_graph_layout_forgets_where_boxes_were_moved_to() {
    let mock = of_file(sample());
    let mut harness = started(&mock, &Memory::default());
    let laid_out = boxes_of(harness.state());
    let identity = node_identity(&sample(), 1);
    let app = harness.state_mut();
    app.placed
        .insert(identity.clone(), app.layout.nodes[1].min + egui::vec2(40.0, 500.0));
    app.relayout();
    assert_ne!(boxes_of(app), laid_out);
    app.scene_rect = Rect::from_min_size(egui::pos2(900.0, 900.0), egui::vec2(100.0, 100.0));
    steps(&mut harness);
    harness.get_by_label("Reset graph layout").click();
    steps(&mut harness);
    assert_eq!(boxes_of(harness.state()), laid_out);
    assert_eq!(harness.state().placed[&identity], laid_out[1].min);
    // All of it is in view again.
    let view = harness.state().scene_rect;
    assert!(view.contains_rect(laid_out[1]), "{view:?}");
}

#[test]
fn opening_a_preview_puts_it_where_nothing_is_and_moves_nothing() {
    let (_mock, mut harness) = previewed();
    let boxes = boxes_of(harness.state());
    let placed = harness.state().placed.clone();
    click_eye(&mut harness, 0);
    click_eye(&mut harness, 1);
    assert_eq!(boxes_of(harness.state()), boxes);
    assert_eq!(harness.state().placed, placed);
    let app = harness.state();
    let first = app.previews.rect_of("frame").unwrap();
    let second = app.previews.rect_of("value").unwrap();
    // Right of its node, and in the way of nothing, one another included.
    assert!(first.left() > app.layout.nodes[0].right());
    assert!(second.left() > app.layout.nodes[1].right());
    assert!(!first.intersects(second));
    assert!(boxes.iter().all(|b| !b.intersects(first) && !b.intersects(second)));
}

#[test]
fn a_preview_is_dragged_on_its_own_and_is_next_to_its_node_when_opened_again() {
    let (_mock, mut harness) = previewed();
    click_eye(&mut harness, 0);
    steps(&mut harness);
    let opened = harness.state().previews.rect_of("frame").unwrap();
    let boxes = boxes_of(harness.state());
    // By the middle of it, which is drawn by the frame (not a button).
    let from = harness.state().graph_to_screen() * opened.center();
    let by = egui::vec2(60.0, 90.0);
    harness.hover_at(from);
    harness.step();
    harness.drag_at(from);
    harness.step();
    harness.hover_at(from + by);
    harness.step();
    harness.drop_at(from + by);
    steps(&mut harness);
    let dragged = harness.state().previews.rect_of("frame").unwrap();
    let scale = harness.state().graph_to_screen().scaling;
    let moved = dragged.min - opened.min;
    assert!((moved - by / scale).length() < 2.0, "{moved:?} for {by:?}");
    // Nothing else moved, and it is not kept.
    assert_eq!(boxes_of(harness.state()), boxes);
    click_labelled(&mut harness, "close the preview of frame");
    click_eye(&mut harness, 0);
    steps(&mut harness);
    assert_eq!(harness.state().previews.rect_of("frame"), Some(opened));
}

#[test]
fn reset_graph_layout_puts_open_previews_in_the_layers_after_their_nodes() {
    let (_mock, mut harness) = previewed();
    click_eye(&mut harness, 0);
    let boxes = boxes_of(harness.state());
    harness.state_mut().reset_graph_layout();
    steps(&mut harness);
    let app = harness.state();
    assert_eq!(boxes_of(app), boxes);
    let preview = app.previews.rect_of("frame").unwrap();
    assert!(preview.left() > app.layout.nodes[0].right());
    assert!(boxes.iter().all(|b| !b.intersects(preview)));
}

/// Presses and releases the primary button at a point of the graph, with keys held.
fn click_graph(harness: &mut Harness<'static, PlexureApp>, at: egui::Pos2, held: egui::Modifiers) {
    let pos = harness.state().graph_to_screen() * at;
    harness.event(egui::Event::ModifiersChanged(held));
    harness.hover_at(pos);
    harness.step();
    harness.drag_at(pos);
    harness.step();
    harness.drop_at(pos);
    steps(harness);
    harness.event(egui::Event::ModifiersChanged(egui::Modifiers::NONE));
    harness.step();
}

/// Drags from a point of the graph by `by` (in graph units), with keys held.
fn drag_graph(
    harness: &mut Harness<'static, PlexureApp>,
    from: egui::Pos2,
    by: egui::Vec2,
    held: egui::Modifiers,
) {
    let scale = harness.state().graph_to_screen().scaling;
    let pos = harness.state().graph_to_screen() * from;
    let to = pos + by * scale;
    harness.event(egui::Event::ModifiersChanged(held));
    harness.hover_at(pos);
    harness.step();
    harness.drag_at(pos);
    harness.step();
    for t in [0.25, 0.5, 1.0] {
        harness.hover_at(pos + (to - pos) * t);
        harness.step();
    }
    harness.drop_at(to);
    steps(harness);
    harness.event(egui::Event::ModifiersChanged(egui::Modifiers::NONE));
    harness.step();
}

/// A point in view where there is no box.
fn empty_spot(app: &PlexureApp) -> egui::Pos2 {
    let view = app.scene_rect;
    let boxes = boxes_of(app);
    for i in 0..40 {
        for j in 0..40 {
            // Not on the edge of the view, which rounding may put outside of it.
            let part = egui::vec2(i as f32 + 0.5, j as f32 + 0.5) / 40.0;
            let at = view.min + view.size() * part;
            if boxes.iter().all(|b| !b.expand(30.0).contains(at)) {
                return at;
            }
        }
    }
    panic!("no empty place in {view:?}");
}

const NO_KEYS: egui::Modifiers = egui::Modifiers::NONE;

fn selected_boxes(harness: &Harness<'static, PlexureApp>) -> Vec<Selection> {
    harness.state().selection.boxes().to_vec()
}

#[test]
fn shift_and_ctrl_click_add_and_remove_a_plain_click_selects_one_and_empty_space_clears() {
    let (_, mut harness) = connected(sample());
    let compute = harness.state().layout().nodes[0].center();
    let answer = harness.state().layout().nodes[1].center();
    let scale = harness.state().layout().parameters[0].center();
    let node = |i| Selection::Node(NodeId(i));
    let param = Selection::Parameter(SCALE);

    click_graph(&mut harness, compute, NO_KEYS);
    click_graph(&mut harness, answer, egui::Modifiers::SHIFT);
    click_graph(&mut harness, scale, egui::Modifiers::COMMAND);
    assert_eq!(selected_boxes(&harness), [node(0), node(1), param]);
    // The last one clicked is the primary, and all are drawn selected.
    assert_eq!(harness.state().selection.primary(), Some(param));
    let highlight = harness.state().highlight();
    assert_eq!(highlight.nodes.get(&NodeId(0)), Some(&Relation::Selected));
    assert_eq!(highlight.nodes.get(&NodeId(1)), Some(&Relation::Selected));
    assert_eq!(highlight.params.get(&SCALE), Some(&Relation::Selected));

    // Taking one out; the primary is the last of the others.
    click_graph(&mut harness, scale, egui::Modifiers::SHIFT);
    assert_eq!(selected_boxes(&harness), [node(0), node(1)]);
    assert_eq!(harness.state().selection.primary(), Some(node(1)));
    // Shift on empty space changes nothing.
    let empty = empty_spot(harness.state());
    click_graph(&mut harness, empty, egui::Modifiers::SHIFT);
    assert_eq!(selected_boxes(&harness), [node(0), node(1)]);

    // A plain click: that one alone; again, none.
    click_graph(&mut harness, compute, NO_KEYS);
    assert_eq!(selected_boxes(&harness), [node(0)]);
    click_graph(&mut harness, compute, NO_KEYS);
    assert!(harness.state().selection.is_empty());

    // Empty space clears.
    click_graph(&mut harness, compute, NO_KEYS);
    click_graph(&mut harness, answer, egui::Modifiers::SHIFT);
    click_graph(&mut harness, empty, NO_KEYS);
    assert!(harness.state().selection.is_empty());
}

#[test]
fn escape_unselects_and_ctrl_a_selects_every_box_but_not_while_typing() {
    let (_, mut harness) = connected(sample());
    let every = harness.state().every_box();
    assert_eq!(every.len(), 5);
    let over = harness.state().graph_to_screen() * empty_spot(harness.state());
    harness.hover_at(over);
    steps(&mut harness);
    harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    steps(&mut harness);
    assert_eq!(selected_boxes(&harness).len(), 5);
    harness.key_press(egui::Key::Escape);
    steps(&mut harness);
    assert!(harness.state().selection.is_empty());

    // Not while a field has the keyboard.
    tick(&mut harness, "scale");
    harness.get_by_label("value of scale").focus();
    steps(&mut harness);
    harness.hover_at(over);
    harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    steps(&mut harness);
    assert!(harness.state().selection.is_empty());
}

#[test]
fn the_outputs_follow_the_primary() {
    let (_, mut harness) = connected(sample());
    harness.state_mut().highlighting = true;
    let compute = harness.state().layout().nodes[0].center();
    let scale = harness.state().layout().parameters[0].center();
    click_graph(&mut harness, compute, NO_KEYS);
    click_graph(&mut harness, scale, egui::Modifiers::SHIFT);
    let highlight = harness.state().highlight();
    // What is related to `scale` is highlighted (bar, downstream), not what is
    // related to `compute` (answer).
    assert_eq!(highlight.nodes.get(&NodeId(2)), Some(&Relation::Downstream));
    assert_eq!(highlight.nodes.get(&NodeId(1)), None);
    assert_eq!(highlight.nodes.get(&NodeId(0)), Some(&Relation::Selected));
    let selected = |harness: &Harness<'static, PlexureApp>, name: &str| {
        let node = harness.get_by_role_and_label(Role::Button, name);
        node.accesskit_node().toggled() == Some(egui::accesskit::Toggled::True)
    };
    assert!(selected(&harness, "compute") && selected(&harness, "scale"));
}

#[test]
fn shift_drag_on_empty_space_selects_what_the_band_touches_and_a_plain_drag_pans() {
    let (_, mut harness) = connected(tables_and_stored_results());
    steps(&mut harness);
    let boxes = harness.state().layout().clone();
    let all = boxes_of(harness.state());
    let union = all.iter().fold(all[0], |a, b| a.union(*b));
    // The band starts in empty space above the left of the boxes and ends in the
    // table and the first node, not touching the others.
    let table = boxes.tables[0];
    let node = boxes.nodes[0];
    let rect = node.union(table);
    let start = egui::pos2(rect.left() - 12.0, union.top() - 12.0);
    assert!(all.iter().all(|b| !b.contains(start)), "{start:?} {all:?}");
    let by = rect.right_bottom() - start - egui::vec2(2.0, 2.0);
    let view = harness.state().scene_rect;
    drag_graph(&mut harness, start, by, egui::Modifiers::SHIFT);
    let selected = selected_boxes(&harness);
    assert!(selected.contains(&Selection::Node(NodeId(0))), "{selected:?}");
    assert!(selected.contains(&Selection::Table(plexure_core::MetadataId(0))));
    let band = Rect::from_two_pos(start, start + by);
    for what in harness.state().every_box() {
        let touched = harness.state().box_rect(what).unwrap().intersects(band);
        assert_eq!(selected.contains(&what), touched, "{what:?}");
    }
    // The view did not pan, and the band is gone.
    assert_eq!(harness.state().scene_rect, view);
    assert!(harness.state().banding.is_none());

    // A plain drag pans.
    drag_graph(&mut harness, start, egui::vec2(40.0, 30.0), NO_KEYS);
    assert_ne!(harness.state().scene_rect.min, view.min);
}

#[test]
fn dragging_a_selected_box_moves_all_selected_and_an_unselected_one_alone() {
    let (_, mut harness) = connected(tables_and_stored_results());
    steps(&mut harness);
    let before = harness.state().layout().clone();
    let node = |i| Selection::Node(NodeId(i));
    let table = Selection::Table(plexure_core::MetadataId(0));
    click_graph(&mut harness, before.nodes[0].center(), NO_KEYS);
    click_graph(&mut harness, before.tables[0].center(), egui::Modifiers::SHIFT);
    let by = egui::vec2(25.0, 140.0);
    drag_graph(&mut harness, before.nodes[0].center(), by, NO_KEYS);
    let after = harness.state().layout().clone();
    let scale = harness.state().graph_to_screen().scaling;
    // Moved by the same offset, and the others stay.
    let moved = after.nodes[0].min - before.nodes[0].min;
    assert!((moved - by).length() < 2.0 / scale, "{moved:?}");
    assert!((after.tables[0].min - before.tables[0].min - moved).length() < 1e-3);
    assert_eq!(after.nodes[1], before.nodes[1]);
    assert_eq!(selected_boxes(&harness), [node(0), table]);
    // Kept for the next time.
    let identity = node_identity(&harness.state().snapshot.graph, 0);
    assert_eq!(harness.state().placed[&identity], after.nodes[0].min);

    // An unselected box is selected alone and moved alone.
    drag_graph(&mut harness, before.nodes[1].center(), by, NO_KEYS);
    assert_eq!(selected_boxes(&harness), [node(1)]);
    let last = harness.state().layout().clone();
    assert!((last.nodes[1].min - after.nodes[1].min - moved).length() < 1e-3);
    assert_eq!(last.nodes[0], after.nodes[0]);
    assert_eq!(last.tables[0], after.tables[0]);
}

#[test]
fn parameters_move_with_the_group_and_so_do_open_previews() {
    let (_mock, mut harness) = previewed();
    click_eye(&mut harness, 0);
    click_eye(&mut harness, 1);
    let layout = harness.state().layout().clone();
    let preview = harness.state().previews.rect_of("frame").unwrap();
    let other = harness.state().previews.rect_of("value").unwrap();
    click_graph(&mut harness, layout.nodes[0].center(), NO_KEYS);
    click_graph(&mut harness, layout.nodes[4].center(), egui::Modifiers::SHIFT);
    let by = egui::vec2(10.0, 220.0);
    drag_graph(&mut harness, layout.nodes[4].center(), by, NO_KEYS);
    let app = harness.state();
    let moved = app.layout.nodes[0].min - layout.nodes[0].min;
    assert!(moved.y > 100.0, "{moved:?}");
    assert!((app.layout.nodes[4].min - layout.nodes[4].min - moved).length() < 1e-3);
    // The preview of a moved node moves with it, that of another does not.
    assert_eq!(app.previews.rect_of("frame").unwrap(), preview.translate(moved));
    assert_eq!(app.previews.rect_of("value").unwrap(), other);
}

#[test]
fn a_parameter_box_moves_with_the_selection() {
    let (_, mut harness) = connected(sample());
    let before = harness.state().layout().clone();
    click_graph(&mut harness, before.nodes[2].center(), NO_KEYS);
    click_graph(&mut harness, before.parameters[0].center(), egui::Modifiers::SHIFT);
    drag_graph(&mut harness, before.parameters[0].center(), egui::vec2(0.0, 90.0), NO_KEYS);
    let after = harness.state().layout().clone();
    let moved = after.parameters[0].min - before.parameters[0].min;
    assert!(moved.y > 40.0);
    assert!((after.nodes[2].min - before.nodes[2].min - moved).length() < 1e-3);
}

#[test]
fn locked_a_drag_on_a_box_pans_and_moves_nothing_but_selecting_and_resetting_work() {
    let (_, mut harness) = connected(sample());
    assert!(!harness.state().graph_locked);
    harness.get_by_label("Lock layout").click();
    steps(&mut harness);
    assert!(harness.state().graph_locked);
    harness.get_by_label("Unlock layout");
    let before = harness.state().layout().clone();
    let view = harness.state().scene_rect;
    let compute = before.nodes[0].center();
    drag_graph(&mut harness, compute, egui::vec2(30.0, 60.0), NO_KEYS);
    assert_eq!(harness.state().layout().nodes, before.nodes);
    assert_ne!(harness.state().scene_rect.min, view.min);
    assert!(harness.state().placed.values().all(|p| before.boxes().any(|b| b.min == *p)));

    // A click still selects, also several, and the band works.
    let compute = harness.state().layout().nodes[0].center();
    click_graph(&mut harness, compute, NO_KEYS);
    let answer = harness.state().layout().nodes[1].center();
    click_graph(&mut harness, answer, egui::Modifiers::SHIFT);
    assert_eq!(selected_boxes(&harness).len(), 2);

    // Resets work: place a box elsewhere in the state, then reset the selection.
    let app = harness.state_mut();
    let identity = node_identity(&app.snapshot.graph, 0);
    app.placed.insert(identity, egui::pos2(-300.0, 700.0));
    app.relayout();
    steps(&mut harness);
    harness.get_by_label("Reset layout of selected").click();
    steps(&mut harness);
    assert_eq!(harness.state().layout().nodes[0], before.nodes[0]);
    harness.get_by_label("Unlock layout").click();
    steps(&mut harness);
    assert!(!harness.state().graph_locked);
}

#[test]
fn reset_layout_of_selected_moves_only_the_selected_boxes_by_menu_and_toolbar() {
    let (_, mut harness) = connected(sample());
    let laid_out = harness.state().layout().clone();
    let far = |app: &mut PlexureApp, i: usize, by: egui::Vec2| {
        let identity = node_identity(&app.snapshot.graph, i);
        let at = app.layout.nodes[i].min + by;
        app.placed.insert(identity, at);
    };
    {
        let app = harness.state_mut();
        far(app, 0, egui::vec2(10.0, 600.0));
        far(app, 1, egui::vec2(20.0, 700.0));
        far(app, 3, egui::vec2(30.0, 800.0));
        app.relayout();
        app.scene_rect = Rect::ZERO;
    }
    steps(&mut harness);
    let moved = harness.state().layout().clone();
    assert_ne!(moved.nodes[0], laid_out.nodes[0]);

    // With one selected the toolbar resets all.
    click_graph(&mut harness, moved.nodes[0].center(), NO_KEYS);
    harness.get_by_label("Reset graph layout");
    // Two selected: the toolbar button resets those, and says so.
    click_graph(&mut harness, moved.nodes[1].center(), egui::Modifiers::SHIFT);
    harness.get_by_label("Reset layout of selected").click();
    steps(&mut harness);
    let now = harness.state().layout().clone();
    assert_eq!(now.nodes[0], laid_out.nodes[0]);
    assert_eq!(now.nodes[1], laid_out.nodes[1]);
    // Not selected: stays where it was moved to.
    assert_eq!(now.nodes[3], moved.nodes[3]);

    // The context menu of a box: right-clicking one which is not selected selects it
    // alone first.
    let app = harness.state_mut();
    far(app, 0, egui::vec2(10.0, 600.0));
    app.relayout();
    app.scene_rect = Rect::ZERO;
    steps(&mut harness);
    let header = harness.state().layout().nodes[3].center_top() + egui::vec2(0.0, 10.0);
    let at = harness.state().graph_to_screen() * header;
    harness.hover_at(at);
    harness.step();
    harness.event(egui::Event::PointerButton {
        pos: at,
        button: egui::PointerButton::Secondary,
        pressed: true,
        modifiers: NO_KEYS,
    });
    harness.event(egui::Event::PointerButton {
        pos: at,
        button: egui::PointerButton::Secondary,
        pressed: false,
        modifiers: NO_KEYS,
    });
    steps(&mut harness);
    assert_eq!(selected_boxes(&harness), [Selection::Node(NodeId(3))]);
    harness.get_by_label("Reset layout of selected").click();
    steps(&mut harness);
    // It is laid out again, around what stays, and no longer where it was moved to.
    let app = harness.state();
    assert_ne!(app.layout.nodes[3], moved.nodes[3]);
    let others = boxes_of(app);
    let again = app.layout.nodes[3];
    assert!(others.iter().filter(|b| **b != again).all(|b| !b.intersects(again)));
    // The others stayed.
    assert_ne!(harness.state().layout().nodes[0], laid_out.nodes[0]);
}

#[test]
fn the_selection_with_its_primary_and_the_lock_are_as_they_were_after_a_restart() {
    let memory = Memory::default();
    let mock = of_file(sample());
    let mut harness = started(&mock, &memory);
    let compute = harness.state().layout().nodes[0].center();
    let scale = harness.state().layout().parameters[0].center();
    let answer = harness.state().layout().nodes[1].center();
    click_graph(&mut harness, compute, NO_KEYS);
    click_graph(&mut harness, scale, egui::Modifiers::SHIFT);
    click_graph(&mut harness, answer, egui::Modifiers::SHIFT);
    // The primary is not the last in the order.
    harness.state_mut().selection.toggle(Selection::Node(NodeId(2)));
    harness.state_mut().selection.toggle(Selection::Node(NodeId(2)));
    harness.state_mut().selection.toggle(Selection::Node(NodeId(1)));
    harness.state_mut().selection.toggle(Selection::Node(NodeId(1)));
    harness.get_by_label("Lock layout").click();
    steps(&mut harness);
    let selection = harness.state().selection.clone();
    assert_eq!(selection.len(), 3);
    drop(harness);

    let mock = of_file(sample());
    let harness = started(&mock, &memory);
    assert_eq!(harness.state().selection, selection);
    assert!(harness.state().graph_locked);
    // A box which is gone from the graph is dropped.
    drop(harness);
    let mut smaller = GraphBuilder::new();
    smaller.add_node("compute", None, vec![], "int").unwrap();
    let mock = of_file(smaller.build().unwrap());
    let harness = started(&mock, &memory);
    assert_eq!(selected_boxes(&harness), [Selection::Node(NodeId(0))]);
}

#[test]
fn a_node_is_disabled_and_enabled_from_its_menu() {
    let mock = Mock::new(sample());
    let app = PlexureApp::from_snapshot(mock.snapshot()).with_backend(mock.clone());
    let mut harness = harness(app);
    harness.run();
    open_details(&mut harness, "compute");
    harness.get_by_label("disable compute").click();
    steps(&mut harness);
    assert_eq!(mock.calls(), ["disable compute"]);
    let app = harness.state();
    assert!(app.is_disabled(NodeId(0), None));
    assert!(app.node_marks()[0].faded.is_some());
    assert_eq!(crate::live_view::output_text(app, NodeId(0)), "disabled");
    open_details(&mut harness, "compute");
    harness.get_by_label("enable compute").click();
    steps(&mut harness);
    assert_eq!(mock.calls(), ["disable compute", "enable compute"]);
    assert!(!harness.state().is_disabled(NodeId(0), None));
}

#[test]
fn a_node_disabled_in_the_code_cannot_be_enabled() {
    let mut graph = sample().to_builder();
    graph.nodes[0].disabled = true;
    let mock = Mock::new(graph.build().unwrap());
    let app = PlexureApp::from_snapshot(mock.snapshot()).with_backend(mock.clone());
    let mut harness = harness(app);
    harness.run();
    let switch = harness.state().switch_of(NodeId(0));
    assert!(!switch.disable && !switch.enabled);
    assert_eq!(
        crate::live_view::output_text(harness.state(), NodeId(0)),
        "disabled in the code"
    );
}

#[test]
fn a_node_with_an_input_not_connected_says_so() {
    let mut g = GraphBuilder::new();
    let open = g
        .add_node(
            "lib.open",
            None,
            vec![input("data", "int", Binding::Unconnected)],
            "int",
        )
        .unwrap();
    g.add_node(
        "after",
        None,
        vec![input("x", "int", Binding::Node { node: open })],
        "int",
    )
    .unwrap();
    let (_mock, mut harness) = connected(g.build().unwrap());
    harness.run_steps(3);
    harness.get_by_label("not connected");
    harness.get_by_label("upstream not connected: lib.open");
}

/// Writes `text` into the window of a note and saves it.
fn save_note(harness: &mut Harness<'static, PlexureApp>, text: &str) {
    harness.get_by_label("Text of the note").type_text(text);
    steps(harness);
    harness.get_by_label("Save").click();
    steps(harness);
    steps(harness);
}

#[test]
fn a_note_keeps_the_values_of_its_result_and_opens_the_node_with_them() {
    let (mock, mut harness) = tab_values_graph();
    harness.state_mut().zone = plexure_core::TimeZone::UTC;
    harness.get_by_label("show table of curves").click();
    steps(&mut harness);
    harness.get_by_label("add note on curves").click();
    steps(&mut harness);
    harness.get_by_label("Add note");
    save_note(&mut harness, "a **good** one");
    assert!(harness.query_by_label("Save").is_none());
    let note = mock.0.borrow().notes[0].clone();
    assert_eq!(note.node, "curves");
    assert_eq!(note.text, "a **good** one");
    let frequency = ("frequency".to_owned(), "int".to_owned());
    assert_eq!(note.values, [(frequency, Some("1".to_owned()))]);

    // Other values meanwhile, and the tab closed.
    type_into(&mut harness, "frequency", "2");
    let run = mock.run_of(0);
    finish_table(&mock, run, ROWS);
    steps(&mut harness);
    let tab = Tab::Table(Target::result("curves"));
    harness.state_mut().close(&tab);
    steps(&mut harness);

    toggle_view(&mut harness, "Journal");
    steps(&mut harness);
    harness.get_by_label("open note of curves of 1970-01-01 01:00").click();
    for _ in 0..3 {
        steps(&mut harness);
    }
    assert_eq!(all_scopes(&harness), ["Default", "pinned 1"]);
    assert_eq!(
        scope_values(&harness, "pinned 1"),
        [(FREQUENCY, Some("1".into()))]
    );
    assert_eq!(scope_of_tab(&harness, &tab), "pinned 1");
    assert!(has_tab(&harness, "📋 curves · pinned 1"));

    // Again: the same tab and scope.
    click_tab(&mut harness, "📝 Journal");
    harness
        .get_by_label("open note of curves of 1970-01-01 01:00")
        .click();
    for _ in 0..3 {
        steps(&mut harness);
    }
    assert_eq!(all_scopes(&harness), ["Default", "pinned 1"]);
    assert_eq!(calls_starting(&mock, "make scope").len(), 1);

    // The scope goes with its tab.
    harness.state_mut().close(&tab);
    steps(&mut harness);
    assert_eq!(all_scopes(&harness), ["Default"]);

    click_tab(&mut harness, "📝 Journal");
    harness
        .get_by_label("Edit note of curves of 1970-01-01 01:00")
        .click();
    steps(&mut harness);
    save_note(&mut harness, ", indeed");
    assert_eq!(mock.0.borrow().notes[0].text, "a **good** one, indeed");

    harness
        .get_by_label("Delete note of curves of 1970-01-01 01:00")
        .click();
    steps(&mut harness);
    harness.get_by_label("Delete").click();
    steps(&mut harness);
    steps(&mut harness);
    assert!(mock.0.borrow().notes.is_empty());
    harness.get_by_label_contains("No notes yet");
}

#[test]
fn a_note_says_what_it_cannot_restore_and_selects_a_scope_for_a_node_without_a_tab() {
    let mut g = GraphBuilder::new();
    let frequency = g.add_parameter("int", Some("frequency".into()));
    let binding = Binding::Parameter {
        parameter: frequency,
    };
    g.add_node("total", None, vec![input("f", "int", binding)], "int")
        .unwrap();
    let (mock, mut harness) = connected(g.build().unwrap());
    harness.state_mut().zone = plexure_core::TimeZone::UTC;
    let frequency = ("frequency".to_owned(), "int".to_owned());
    let lost = ("phase".to_owned(), "int".to_owned());
    mock.0.borrow_mut().notes = ["total", "gone"]
        .into_iter()
        .enumerate()
        .map(|(i, node)| plexure_core::journal::Note {
            id: i as u64 + 1,
            node: node.into(),
            created_ms: 3_600_000,
            text: "old".into(),
            values: vec![
                (frequency.clone(), Some("7".into())),
                (lost.clone(), Some("2".into())),
            ],
        })
        .collect();
    toggle_view(&mut harness, "Journal");
    steps(&mut harness);
    harness.get_by_label_contains("Cannot restore: `phase` is not a parameter");
    harness.get_by_label_contains("the node `gone` is not there any more");
    let open = harness.get_by_label("open note of gone of 1970-01-01 01:00");
    assert!(open.accesskit_node().is_disabled());

    harness
        .get_by_label("open note of total of 1970-01-01 01:00")
        .click();
    for _ in 0..3 {
        steps(&mut harness);
    }
    let selected = harness.state().selected_scope().map(|s| s.name.clone());
    assert_eq!(selected.as_deref(), Some("pinned 1"));
    assert_eq!(
        scope_values(&harness, "pinned 1"),
        [(FREQUENCY, Some("7".into()))]
    );
    // It goes once another scope is selected.
    let main = harness.state().main_scope().unwrap().id;
    harness.state_mut().select_scope(main);
    steps(&mut harness);
    steps(&mut harness);
    assert_eq!(all_scopes(&harness), ["Default"]);
}

/// The pictures put on the clipboard in the last frames, up to the first of
/// `frames` which has one.
fn copied_picture(harness: &mut Harness<'static, PlexureApp>) -> egui::ColorImage {
    for _ in 0..4 {
        harness.step();
        for command in &harness.output().platform_output.commands {
            if let egui::OutputCommand::CopyImage(image) = command {
                return image.clone();
            }
        }
    }
    panic!("nothing was copied");
}

#[test]
fn the_picture_of_a_tab_is_copied_at_its_own_resolution() {
    let (_mock, mut harness) = with_open_image();
    let shown = harness.state().shown_images()[0].clone();
    harness.get_by_label("copy image of img").click();
    let picture = copied_picture(&mut harness);
    assert_eq!(picture.resolution(), shown.size.map(|n| n as usize));
}

#[test]
fn an_interactive_plot_is_copied() {
    let (_mock, mut harness) = with_interactive_plot();
    let shown = harness.state().shown_images()[0].clone();
    harness.get_by_label("copy image of plot").click();
    let picture = copied_picture(&mut harness);
    let ppp = harness.ctx.pixels_per_point();
    assert!((picture.resolution()[0] as f32 - shown.view.width() * ppp).abs() <= 1.0);
}

#[test]
fn an_svg_plot_is_copied_as_pixels() {
    let (_mock, mut harness) = with_plot();
    choose(&mut harness, "backend svg plot");
    let shown = harness.state().shown_images()[0].clone();
    harness.get_by_label("copy image of plot").click();
    let picture = copied_picture(&mut harness);
    // Twice its own size.
    assert_eq!(picture.resolution(), shown.size.map(|n| 2 * n as usize));
}

#[test]
fn a_table_tab_is_exported_as_a_csv_file_by_default() {
    let (mock, mut harness) = export_graph();
    mock.update(|s| s.root = Some("/work".into()));
    steps(&mut harness);
    tab_menu(&mut harness, &format!("{} curves", icons::TABLE));
    harness.get_by_label("Export…").click();
    steps(&mut harness);
    assert!(has(&harness, "First file: /work/curves.csv"));
    // A picture is no format of it.
    type_in_field(&mut harness, "path of the export", "curves.png");
    assert!(disabled(&harness, "export"));
}

/// A session with a data frame of `rows` rows, its table open.
fn with_rows(rows: u64) -> (Mock, Harness<'static, PlexureApp>) {
    let mut g = GraphBuilder::new();
    g.add_node("frame", None, vec![], "polars.DataFrame")
        .unwrap();
    let (mock, mut harness) = connected(g.build().unwrap());
    let run = mock.run_of(0);
    mock.0.borrow_mut().table_rows = Some(rows);
    let column = |name: &str| Column {
        name: name.into(),
        dtype: "String".into(),
    };
    mock.update(|s| {
        s.engine.done(
            run,
            Output {
                text: format!("{rows} rows × 2 columns"),
                ty: "DataFrame".into(),
                table: Some(TableInfo {
                    rows,
                    array: false,
                    columns: [column("a"), column("b")].into(),
                }),
                ..Output::default()
            },
        )
    });
    steps(&mut harness);
    harness.get_by_label("show table of frame").click();
    steps(&mut harness);
    (mock, harness)
}

fn copied_tables(mock: &Mock) -> Vec<(String, String)> {
    mock.0.borrow().copied_tables.clone()
}

#[test]
fn a_small_table_is_copied_at_once() {
    let (mock, mut harness) = with_rows(3);
    harness.get_by_label("copy table of frame").click();
    steps(&mut harness);
    let copied = copied_tables(&mock);
    assert_eq!(copied.len(), 1);
    let (html, text) = &copied[0];
    assert_eq!(text, "a\tb\nc0 r0\tc1 r0\nc0 r1\tc1 r1\nc0 r2\tc1 r2\n");
    assert!(html.contains("<th>a</th><th>b</th>"), "{html}");
    assert!(html.contains("<td>c0 r2</td><td>c1 r2</td>"), "{html}");
    assert!(has(&harness, "Copied"));
}

#[test]
fn copying_many_rows_asks_first_and_takes_every_page() {
    let (mock, mut harness) = with_rows(2500);
    harness.get_by_label("copy table of frame").click();
    steps(&mut harness);
    assert!(has(&harness, "Copy all 2500 rows of frame to the clipboard?"));
    assert_eq!(copied_tables(&mock), []);
    harness.get_by_label("Cancel").click();
    steps(&mut harness);
    assert!(!has(&harness, "Copy 2500 rows"));

    harness.get_by_label("copy table of frame").click();
    steps(&mut harness);
    harness.get_by_label("Copy 2500 rows").click();
    for _ in 0..4 {
        steps(&mut harness);
    }
    let copied = copied_tables(&mock);
    assert_eq!(copied.len(), 1);
    let lines: Vec<&str> = copied[0].1.lines().collect();
    assert_eq!((lines.len(), lines[2500]), (2501, "c0 r2499\tc1 r2499"));
}

#[test]
fn a_hundred_rows_need_no_question() {
    let (mock, mut harness) = with_rows(100);
    harness.get_by_label("copy table of frame").click();
    steps(&mut harness);
    assert_eq!(copied_tables(&mock).len(), 1);
}

#[test]
fn a_copy_the_browser_refuses_is_offered_to_another_click() {
    let (mock, mut harness) = with_rows(3);
    mock.0.borrow_mut().clipboard_refuses = Some("not allowed".into());
    harness.get_by_label("copy table of frame").click();
    steps(&mut harness);
    assert!(has(&harness, "Not copied yet: not allowed"));
    harness.get_by_label("Copy now").click();
    steps(&mut harness);
    let copied = copied_tables(&mock);
    assert_eq!(copied.len(), 2);
    assert_eq!(copied[0], copied[1]);
    assert!(!has(&harness, "Copy now"));
}

#[test]
fn a_copy_has_the_columns_and_order_of_the_tab_and_is_in_the_tab_menu() {
    let (mock, mut harness) = with_rows(3);
    // Sorted by `a`, descending.
    for label in ["sort by a", "sort by a (ascending)"] {
        harness.get_by_label(label).click();
        steps(&mut harness);
    }
    tab_menu(&mut harness, &format!("{} frame", icons::TABLE));
    harness.get_by_label("Copy table").click();
    steps(&mut harness);
    let copied = copied_tables(&mock);
    assert_eq!(copied[0].1, "a\tb\nc0 r2\tc1 r2\nc0 r1\tc1 r1\nc0 r0\tc1 r0\n");
}

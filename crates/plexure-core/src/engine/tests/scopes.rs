//! The root as the top of a tree of scopes: it has no values, a main context
//! below it computes what the root did, and other contexts below it compute
//! what is demanded in them.

use super::contexts::{FREQUENCY, GAIN, MIX, SCALE, WAVE, finish, result, values, wave_graph};
use super::*;

/// Contexts of scopes, as a session numbers them.
const DEFAULT: ContextId = 100;
const SWEEP: ContextId = 101;
const TUNING: ContextId = 102;

/// The nodes which ran, in order of the nodes.
fn sorted(mut ran: Vec<usize>) -> Vec<usize> {
    ran.sort_unstable();
    ran
}

/// Makes `id` a context below `parent` with `set`, or replaces it.
fn scope(e: &mut Engine, id: ContextId, parent: ContextId, set: &[(ParamKey, &str)]) {
    let set = values(set);
    e.set_context(id, parent, set, Priority::Foreground, BTreeSet::new())
        .unwrap();
}

/// The waves of `contexts.rs` with an empty root, and `DEFAULT` the main
/// context below it, with `frequency` and `gain` 1.
fn scoped() -> Engine {
    let mut e = Engine::default();
    e.set_main(DEFAULT);
    e.set_graph(wave_graph(false));
    scope(&mut e, DEFAULT, ROOT, &[(FREQUENCY, "1"), (GAIN, "1")]);
    e
}

#[test]
fn the_main_context_computes_what_the_root_did_and_the_empty_root_nothing() {
    let mut e = Engine::default();
    e.set_main(DEFAULT);
    // The root has the default of `p`, and computes nothing with it.
    e.set_graph(with_default("int", &[Some("3")]));
    assert!(runs(&mut e).is_empty());
    assert_eq!(e.node_states_in(ROOT).unwrap()[0], NodeState::Waiting);
    // Until the main context is there, what is read is the root's.
    assert_eq!(e.params()[0].state.text.as_deref(), Some("3"));

    scope(&mut e, DEFAULT, ROOT, &[]);
    assert_eq!(runs(&mut e).len(), 1);
    let params = e.params();
    assert_eq!(params[0].state.text.as_deref(), Some("3"));
    assert!(!params[0].state.entered);
    assert!(matches!(e.node_states()[0], NodeState::Running { .. }));
    // Nor does it share what the main context computes with the same values.
    assert_eq!(e.node_states_in(ROOT).unwrap()[0], NodeState::Waiting);
    let resolved = e.instances.resolved_in(ROOT, NodeId(0));
    assert!(matches!(resolved, Some(Resolved::Missing(m)) if m.is_empty()));

    // Values go to the main context; the root cannot be given any.
    e.set_parameter(P, Some("4".into()));
    assert_eq!(e.context_values(DEFAULT).unwrap()[&P].as_deref(), Some("4"));
    assert_eq!(runs(&mut e).len(), 1);
    e.set_parameter_in(ROOT, P, Some("5".into()));
    e.set_parameters_in(ROOT, vec![(P, Some("5".into()))]);
    let root = e.params_in(ROOT).unwrap();
    assert_eq!(root[0].state.text.as_deref(), Some("3"));
    assert!(runs(&mut e).is_empty());
    // Back to the default, which the root has.
    e.reset_parameters();
    assert!(e.context_values(DEFAULT).unwrap().is_empty());
    assert!(!e.params()[0].state.entered);
}

#[test]
fn top_level_scopes_with_the_same_values_share_runs() {
    let mut e = scoped();
    assert_eq!(sorted(finish(&mut e)), [WAVE, SCALE, MIX]);
    scope(&mut e, SWEEP, ROOT, &[(FREQUENCY, "1"), (GAIN, "1.0")]);
    // What it does not show it does not compute.
    assert!(
        e.node_states_in(SWEEP)
            .unwrap()
            .iter()
            .all(|s| *s == NodeState::Idle || matches!(s, NodeState::Done { .. }))
    );
    e.set_demand_in(SWEEP, &names(&["mix"]));
    assert!(finish(&mut e).is_empty());
    assert_eq!(result(&e, SWEEP, MIX), result(&e, DEFAULT, MIX));
    // A value of its own: what depends on it is its own.
    e.set_parameter_in(SWEEP, GAIN, Some("2".into()));
    assert_eq!(finish(&mut e), [SCALE, MIX]);
    assert_eq!(result(&e, SWEEP, WAVE), result(&e, DEFAULT, WAVE));
    assert_ne!(result(&e, SWEEP, MIX), result(&e, DEFAULT, MIX));
    // Nothing is taken from the main context: it is no parent of it.
    e.set_parameter(FREQUENCY, Some("5".into()));
    assert_eq!(finish(&mut e), [WAVE, MIX]);
    assert_eq!(
        e.params_in(SWEEP).unwrap()[0].state.text.as_deref(),
        Some("1")
    );
}

#[test]
fn moving_a_scope_recomputes_only_what_changed_for_it() {
    let mut e = scoped();
    finish(&mut e);
    scope(&mut e, SWEEP, ROOT, &[(FREQUENCY, "2"), (GAIN, "1")]);
    scope(&mut e, TUNING, DEFAULT, &[(GAIN, "3")]);
    e.set_demand_in(TUNING, &names(&["mix"]));
    // `wave` is that of `DEFAULT`.
    assert_eq!(finish(&mut e), [SCALE, MIX]);
    let scaled = result(&e, TUNING, SCALE);
    // Below `SWEEP`, it takes the frequency from there; the gain is its own.
    scope(&mut e, TUNING, SWEEP, &[(GAIN, "3")]);
    assert_eq!(finish(&mut e), [WAVE, MIX]);
    assert_eq!(result(&e, TUNING, SCALE), scaled);
    let params = e.params_in(TUNING).unwrap();
    assert_eq!(params[0].state.text.as_deref(), Some("2"));
    assert_eq!(params[1].state.text.as_deref(), Some("3"));
    // Not below itself.
    let below = e.set_context(
        SWEEP,
        TUNING,
        BTreeMap::new(),
        Priority::Foreground,
        BTreeSet::new(),
    );
    assert!(below.is_err());
    // The same again changes nothing.
    scope(&mut e, TUNING, SWEEP, &[(GAIN, "3")]);
    assert!(finish(&mut e).is_empty());
}

#[test]
fn the_main_context_is_the_main_one_again_once_made_again_after_a_reload() {
    let mut e = scoped();
    finish(&mut e);
    e.set_demand(&names(&["mix"]));
    e.set_graph(wave_graph(false));
    // Gone, with its values (which whoever made it has), not what it shows.
    assert!(!e.has_context(DEFAULT));
    assert!(runs(&mut e).is_empty());
    assert!(e.params().iter().all(|p| p.state.text.is_none()));
    scope(&mut e, DEFAULT, ROOT, &[(FREQUENCY, "1"), (GAIN, "1")]);
    assert_eq!(sorted(finish(&mut e)), [WAVE, SCALE, MIX]);
    assert!(e.demand.is_demanded(DEFAULT, "mix"));
}

#[test]
fn values_are_saved_from_the_main_context_and_restored_there() {
    let mut e = scoped();
    finish(&mut e);
    let saved = e.saved_values();
    assert!(
        saved
            .iter()
            .all(|s| s.entered && s.text.as_deref() == Some("1"))
    );

    let mut other = Engine::default();
    other.set_main(DEFAULT);
    other.hold();
    other.set_graph_with(wave_graph(false), &saved);
    scope(&mut other, DEFAULT, ROOT, &[]);
    // Held until the values are there.
    assert!(runs(&mut other).is_empty());
    other.release(&saved);
    assert_eq!(other.params()[0].state.text.as_deref(), Some("1"));
    assert!(other.params()[0].state.entered);
    assert_eq!(other.params_in(ROOT).unwrap()[0].state.text, None);
    assert_eq!(sorted(finish(&mut other)), [WAVE, SCALE, MIX]);
}

#[test]
fn values_used_in_a_scope_are_remembered() {
    let mut graph = GraphBuilder::new();
    let p = graph.add_parameter("str", Some("p".into()));
    let x = input("x", "str", Binding::Parameter { parameter: p });
    graph.add_node("a", None, vec![x], "int").unwrap();
    graph.parameters[p.0].limits = Limits {
        keep_recent: Some(3),
        ..Limits::default()
    };
    let mut e = Engine::default();
    e.set_main(DEFAULT);
    e.set_graph(graph.build().unwrap());
    scope(&mut e, DEFAULT, ROOT, &[]);
    scope(&mut e, SWEEP, ROOT, &[]);
    let key = e.graph().parameter_keys()[0];
    e.set_parameter(key, Some("a".into()));
    e.set_parameter_in(SWEEP, key, Some("b".into()));
    // One list, as in the database.
    assert_eq!(e.params()[0].recent, ["b", "a"]);
    assert_eq!(e.params_in(SWEEP).unwrap()[0].recent, ["b", "a"]);
}

#[test]
fn a_scope_loses_a_choice_which_is_gone_after_a_reload_as_the_root_did() {
    let mut e = Engine::default();
    let mut tree = crate::scopes::ScopeTree::default();
    let default = tree.ensure_default();
    e.set_main(crate::scopes::ScopeTree::context(default));
    e.set_graph(with_choices(&["R", "G"], false));
    assert!(tree.apply(&mut e).is_empty());
    e.set_parameter(P, Some("G".into()));
    let reload = |e: &mut Engine, tree: &mut crate::scopes::ScopeTree, options: &[&str]| {
        tree.pull(e);
        e.set_graph(with_choices(options, false));
        assert!(tree.apply(e).is_empty());
    };
    reload(&mut e, &mut tree, &["G", "B"]);
    assert_eq!(e.params()[0].state.text.as_deref(), Some("G"));
    reload(&mut e, &mut tree, &["B"]);
    assert_eq!(e.params()[0].state, ParamState::default());
    tree.pull(&e);
    assert!(tree.get(default).unwrap().values.is_empty());
}

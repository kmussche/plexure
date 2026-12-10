//! Inputs given `plexure.Parameters`: the values of the parameters of the node.

use super::*;
use crate::graph::Override;
use crate::protocol::ParamArg;

const METHOD: ParamKey = ParamKey::Explicit {
    parameter: ParamId(0),
};
const TOLERANCE: ParamKey = ParamKey::Explicit {
    parameter: ParamId(1),
};

/// `solve(method, tolerance)`; `plain(x=solve, params)` and
/// `exact(x=override(solve, method="exact"), params)`.
fn engine_with_mappings() -> Engine {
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
    let params = || input("params", "object", Binding::Parameters);
    let x = input("x", "float", Binding::Node { node: solve });
    g.add_node("plain", None, vec![x, params()], "float")
        .unwrap();
    let mut x = input("x", "float", Binding::Node { node: solve });
    x.overrides = vec![Override {
        key: METHOD,
        value: "exact".into(),
    }];
    g.add_node("exact", None, vec![x, params()], "float")
        .unwrap();
    let mut e = engine(g.build().unwrap());
    e.set_parameters(vec![
        (METHOD, Some("fast".into())),
        (TOLERANCE, Some("0.5".into())),
    ]);
    e
}

/// What each node which was started is given as `params`, by node.
fn mappings(e: &mut Engine) -> BTreeMap<usize, Vec<(String, String)>> {
    let mut found = BTreeMap::new();
    loop {
        let requests = e.take_requests();
        if requests.is_empty() {
            return found;
        }
        for request in requests {
            let Request::Run {
                run, node, args, ..
            } = request
            else {
                continue;
            };
            for arg in args {
                if let Arg::Parameters { values, .. } = arg {
                    let values = values.into_iter().map(|v| match v {
                        ParamArg::Value { label, text, .. } => (label, text),
                        ParamArg::Choice { label, .. } => (label, String::new()),
                    });
                    found.insert(node, values.collect());
                }
            }
            e.done(run, output(&run.to_string()));
        }
    }
}

#[test]
fn a_parameters_input_gets_the_values_of_the_parameter_set() {
    let mut e = engine_with_mappings();
    let found = mappings(&mut e);
    let pair = |k: &str, v: &str| (k.to_owned(), v.to_owned());
    // Those upstream, in no input of the node.
    assert_eq!(found[&1], [pair("method", "fast"), pair("tolerance", "0.5")]);
    // The overridden value, whatever the user chose.
    assert_eq!(
        found[&2],
        [pair("method", "exact"), pair("tolerance", "0.5")]
    );
}

#[test]
fn a_changed_parameter_runs_the_node_again_with_the_new_value() {
    let mut e = engine_with_mappings();
    mappings(&mut e);
    e.set_parameter(TOLERANCE, Some("2".into()));
    let found = mappings(&mut e);
    assert_eq!(found[&1][1], ("tolerance".to_owned(), "2".to_owned()));
    assert_eq!(found[&2][1], ("tolerance".to_owned(), "2".to_owned()));
}

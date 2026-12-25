use assert_cmd::Command;
use axum::Router;
use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use http_body_util::BodyExt;
use plexure_cli::session::Session;
use plexure_cli::source::Source;
use plexure_cli::web;
use plexure_core::journal::{JournalChange, JournalQuery, JournalReply, Note};
use plexure_core::{
    ActionRequest, Demand, NodeAction, NodeId, Origin, PageQuery, ROOT_CONTEXT, UiAction, UiQuery,
    UiReply,
};
use plexure_core::{
    COMMIT, COMMIT_EVENT, DirQuery, FrameData, ImageData, ImageQuery,
    InteractQuery, Listing, NodeState, ParamKey, PathListing, PathQuery, Restore, Search, SearchQuery,
    Snapshot, ValueData, ValueQuery,
};
use plexure_core::{Outcome, RUNS_EVENT};
use std::io::Read;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};
use tower::ServiceExt;

#[test]
fn help_lists_subcommands() {
    let out = Command::cargo_bin("plexure")
        .unwrap()
        .arg("--help")
        .output()
        .unwrap();
    let stdout = String::from_utf8(out.stdout).unwrap();
    assert!(out.status.success());
    assert!(stdout.contains("ui"), "{stdout}");
    assert!(stdout.contains("web"), "{stdout}");
}

#[test]
fn version_flag() {
    Command::cargo_bin("plexure")
        .unwrap()
        .arg("--version")
        .assert()
        .success();
}

#[test]
fn unknown_subcommand_fails() {
    Command::cargo_bin("plexure")
        .unwrap()
        .arg("nope")
        .assert()
        .failure();
}

/// A fresh scratch directory.
fn tempdir() -> PathBuf {
    static COUNTER: AtomicU32 = AtomicU32::new(0);
    let dir = std::env::temp_dir().join(format!(
        "plexure-test-{}-{}",
        std::process::id(),
        COUNTER.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// One node without parameters.
const SAMPLE: &str = "
import plexure

@plexure.node()
def compute() -> int:
    return 42
";

const MATHS: &str = "
import os, sys, time
import plexure
from plexure import bind, node

print('printing must not disturb the worker')

@node()
def double(x: float) -> float:
    print('computing', x)
    return 2 * x

@node()
@bind(v=double)
def label(v: float) -> str:
    return f'got {v}'

@node()
def wrong(n: int = 3) -> int:
    return str(n)

@node()
def fails(d: int) -> int:
    return 1 // d

@node()
@bind(v=fails)
def after(v: int) -> int:
    return v

@node()
def items() -> list:
    return [1, 2]

@node()
@bind(values=items)
def total(values: list) -> int:
    return sum(values)

@node()
def slow(seconds: float, /) -> float:
    time.sleep(seconds)
    return seconds

@node()
def crash(code: int) -> int:
    os._exit(code)

plexure.show()
";

/// Writes `source` to a new Python file.
fn script(source: &str) -> PathBuf {
    let path = tempdir().join("nodebook.py");
    std::fs::write(&path, source).unwrap();
    path
}

/// The source for `path`. Its worker has to be able to `import plexure`: from the
/// module `build-py` put into the source tree, or (in the nix check, which has no
/// such tree) from the environment.
fn source(path: PathBuf) -> Source {
    // Beside the script, not in the data directory of whoever runs the tests:
    // the session keeps the values of its scopes there.
    let database = path.with_file_name("scopes.sqlite3");
    with_python_path(Source::new(Some(path))).with_database(Some(database))
}

/// Lets the worker find the module built into the source tree.
fn with_python_path(source: Source) -> Source {
    let tree = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../python");
    if !tree.join("plexure/_plexure.abi3.so").exists() {
        return source;
    }
    let inherited = std::env::var_os("PYTHONPATH").unwrap_or_default();
    let paths = std::iter::once(tree).chain(std::env::split_paths(&inherited));
    source.with_env("PYTHONPATH", std::env::join_paths(paths).unwrap())
}

/// A session which has finished loading `path`.
fn session(path: &std::path::Path) -> Session {
    let session = Session::new(source(path.to_owned()));
    session.wait_loaded();
    session
}

/// The snapshot, once `ready` says so.
fn wait_until(session: &Session, ready: impl Fn(&Snapshot) -> bool) -> Snapshot {
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        let snapshot = session.snapshot();
        if ready(&snapshot) {
            return snapshot;
        }
        assert!(Instant::now() < deadline, "timed out: {snapshot:#?}");
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn names(snapshot: &Snapshot) -> Vec<&str> {
    snapshot
        .graph
        .nodes()
        .iter()
        .map(|n| n.name.as_str())
        .collect()
}

fn node<'a>(snapshot: &'a Snapshot, name: &str) -> &'a NodeState {
    let i = names(snapshot).iter().position(|n| *n == name).unwrap();
    &snapshot.nodes[i]
}

fn key(snapshot: &Snapshot, label: &str) -> ParamKey {
    snapshot
        .graph
        .parameter_keys()
        .into_iter()
        .find(|&k| snapshot.graph.parameter_label(k) == label)
        .unwrap()
}

fn set(session: &Session, label: &str, text: &str) {
    let key = key(&session.snapshot(), label);
    session.set_parameter(key, Some(text.into()));
}

fn finished(snapshot: &Snapshot, name: &str) -> bool {
    matches!(
        node(snapshot, name),
        NodeState::Done { .. } | NodeState::Failed { .. }
    )
}

/// The result of `name` once it is there: its text and whether the type is off.
fn result(session: &Session, name: &str) -> (String, bool) {
    let snapshot = wait_until(session, |s| finished(s, name));
    match node(&snapshot, name) {
        NodeState::Done { output, .. } => (output.text.clone(), output.mismatch),
        other => panic!("{name} failed: {other:?}"),
    }
}

#[test]
fn computes_what_has_values() {
    let session = session(&script(MATHS));
    assert_eq!(session.snapshot().error, None);
    assert_eq!(*node(&session.snapshot(), "double"), NodeState::Waiting);

    set(&session, "double.x", "2");
    assert_eq!(result(&session, "double"), ("4.0".into(), false));
    assert_eq!(result(&session, "label"), ("got 4.0".into(), false));
    // Prefilled from the Python default, and of another type than annotated.
    assert_eq!(result(&session, "wrong"), ("3".into(), true));
    // Values of unsupported types are passed on.
    assert_eq!(result(&session, "total"), ("3".into(), false));
}

#[test]
fn exceptions_have_details_and_stop_downstream_nodes() {
    let session = session(&script(MATHS));
    set(&session, "fails.d", "0");
    let snapshot = wait_until(&session, |s| finished(s, "fails"));
    let NodeState::Failed { failure } = node(&snapshot, "fails") else {
        panic!("{snapshot:#?}");
    };
    assert!(
        failure.message.starts_with("ZeroDivisionError"),
        "{failure:?}"
    );
    assert!(failure.details.contains("nodebook.py"), "{failure:?}");
    assert!(!failure.details.contains("_worker.py"), "{failure:?}");
    assert!(matches!(
        node(&snapshot, "after"),
        NodeState::UpstreamFailed { .. }
    ));
}

#[test]
fn stays_responsive_and_marks_replaced_runs_as_stale() {
    let session = session(&script(MATHS));
    // A run which waits for a place is replaced without ever having started.
    session.set_max_runs(8);
    set(&session, "slow.seconds", "30");
    set(&session, "slow.seconds", "0");
    // The new run finishes while the old one is still going.
    assert_eq!(result(&session, "slow"), ("0.0".into(), false));
    let snapshot = session.snapshot();
    assert!(snapshot.running.iter().any(|r| r.stale), "{snapshot:#?}");
}

#[test]
fn lazy_nodes_wait_for_a_ui_which_shows_them() {
    let source = "
from plexure import node

@node(lazy=True)
def costly() -> dict:
    return {'a': 1}
";
    let session = session(&script(source));
    let snapshot = wait_until(&session, |s| !s.graph.nodes().is_empty());
    assert_eq!(*node(&snapshot, "costly"), NodeState::Idle);

    let demand = |client, nodes: &[&str]| Demand {
        client,
        graph_version: snapshot.graph_version,
        nodes: nodes.iter().map(|&n| n.to_owned()).collect(),
        visible: Default::default(),
    };
    session.join(1);
    session.join(2);
    session.demand(demand(1, &["costly"]));
    session.demand(demand(2, &[]));
    assert_eq!(result(&session, "costly").0, "{'a': 1}");
    // Gone with the only one showing it.
    session.leave(1);
    session.recompute(NodeAction {
        graph_version: snapshot.graph_version,
        node: NodeId(0),
    });
    // What was there is to be there again.
    assert_eq!(result(&session, "costly").0, "{'a': 1}");
}

/// Inputs bound to one of several sources.
const CONDITIONAL: &str = "
from typing import Literal
from plexure import Parameter, bind, conditional, node

use_fast = Parameter[bool]('use_fast', default=False)
mode = Parameter[Literal['fast', 'slow']]('mode', default='fast')
fast_n = Parameter[int]('fast_n', default=1)
slow_n = Parameter[int]('slow_n', default=100)

@node()
@bind(n=fast_n)
def fast(n: int) -> int:
    return n * 2

@node()
@bind(n=slow_n)
def slow(n: int) -> int:
    return n * 3

@node()
@bind(v=conditional({'fast': fast, 'slow': slow}, mode))
def pick(v: int) -> str:
    return f'v={v}'

@node()
@bind(v=conditional(fast, use_fast))
def flagged(v: int | None) -> str:
    return f'flag={v}'

@node()
@bind(c=conditional([fast, slow, 7]))
def either(c: int) -> str:
    return f'c={c}'
";

#[test]
fn conditional_bindings_compute_only_the_source_in_use() {
    let session = session(&script(CONDITIONAL));
    assert_eq!(session.snapshot().error, None);
    assert_eq!(result(&session, "pick").0, "v=2");
    // Nothing takes `fast` and `slow` but branches: not computed without need.
    assert_eq!(result(&session, "flagged").0, "flag=None");
    assert_eq!(result(&session, "either").0, "c=2");
    let snapshot = session.snapshot();
    assert_eq!(*node(&snapshot, "slow"), NodeState::Idle);
    let slow_n = key(&snapshot, "slow_n");
    assert!(!snapshot.graph.parameter_in_use(slow_n));
    assert!(snapshot.graph.parameter_in_use(key(&snapshot, "fast_n")));

    // What only the source which is not in use has does not matter to the rest.
    let NodeState::Done { run: before, .. } = *node(&snapshot, "pick") else {
        panic!("{snapshot:#?}");
    };
    set(&session, "slow_n", "5");
    let snapshot = wait_until(&session, |s| s.running.is_empty());
    assert!(matches!(node(&snapshot, "pick"), NodeState::Done { run, .. } if *run == before));

    set(&session, "mode", "slow");
    assert_eq!(result(&session, "pick").0, "v=15");
    assert!(session.snapshot().graph.parameter_in_use(slow_n));

    set(&session, "use_fast", "true");
    assert_eq!(result(&session, "flagged").0, "flag=2");

    // The input which chooses by itself, with a constant among the options.
    set(&session, "either.c", "7");
    assert_eq!(result(&session, "either").0, "c=7");
    set(&session, "either.c", "slow");
    assert_eq!(result(&session, "either").0, "c=15");
}

/// Inputs bound to one of several sources by the result of a node.
const DECIDED: &str = "
import enum, itertools
from typing import Literal
from plexure import Parameter, bind, conditional, node

size = Parameter[int]('size', default=10)
quick_n = Parameter[int]('quick_n', default=1)
exact_n = Parameter[int]('exact_n', default=100)
calls = itertools.count()

class Level(enum.Enum):
    LOW = 1
    HIGH = 2

@node()
@bind(n=size)
def method(n: int) -> Literal['quick', 'exact']:
    return 'quick' if n < 50 else 'exact'

@node()
@bind(n=size)
def big(n: int) -> bool:
    return n >= 50

@node()
@bind(n=size)
def level(n: int) -> Level:
    return Level.LOW if n < 50 else Level.HIGH

@node()
@bind(n=size)
def tens(n: int) -> int:
    return n // 10

@node()
@bind(n=quick_n)
def quick(n: int) -> int:
    return n

@node()
@bind(n=exact_n)
def exact(n: int) -> int:
    return n * 2

@node(persist=True, version='1')
@bind(v=conditional({'quick': quick, 'exact': exact}, method))
def by_literal(v: int) -> str:
    return f'literal {v} call {next(calls)}'

@node()
@bind(v=conditional(exact, big))
def by_bool(v: int | None) -> str:
    return f'bool {v}'

@node()
@bind(v=conditional({Level.LOW: quick, Level.HIGH: exact}, level))
def by_enum(v: int) -> str:
    return f'enum {v}'

@node()
@bind(v=conditional({1: quick, 5: exact}, tens))
def by_int(v: int | None) -> str:
    return f'int {v}'
";

#[test]
fn conditional_bindings_can_be_decided_by_the_result_of_a_node() {
    let path = script(DECIDED);
    let database = path.with_file_name("results.sqlite3");
    let start = || {
        let session = Session::new(source(path.clone()).with_database(Some(database.clone())));
        session.wait_loaded();
        session
    };
    let session = start();
    assert_eq!(session.snapshot().error, None);
    assert_eq!(result(&session, "by_literal").0, "literal 1 call 0");
    assert_eq!(result(&session, "by_bool").0, "bool None");
    assert_eq!(result(&session, "by_enum").0, "enum 1");
    assert_eq!(result(&session, "by_int").0, "int 1");
    // Only what the results choose is computed.
    let snapshot = session.snapshot();
    assert_eq!(*node(&snapshot, "exact"), NodeState::Idle);

    set(&session, "size", "60");
    assert_eq!(result(&session, "by_literal").0, "literal 200 call 1");
    assert_eq!(result(&session, "by_bool").0, "bool 200");
    assert_eq!(result(&session, "by_enum").0, "enum 200");
    // `tens` is 6: nothing for it, and the input does without.
    assert_eq!(result(&session, "by_int").0, "int None");
    let snapshot = session.snapshot();
    assert!(matches!(node(&snapshot, "exact"), NodeState::Done { .. }));
    // The parameters of the one which is not in use do not matter.
    let NodeState::Done { run: before, .. } = *node(&snapshot, "by_enum") else {
        panic!("{snapshot:#?}");
    };
    set(&session, "quick_n", "7");
    let snapshot = wait_until(&session, |s| s.running.is_empty());
    assert!(matches!(node(&snapshot, "by_enum"), NodeState::Done { run, .. } if *run == before));

    set(&session, "size", "5");
    assert_eq!(result(&session, "by_literal").0, "literal 7 call 2");
    assert_eq!(result(&session, "by_enum").0, "enum 7");
    // Where the result chooses nothing, the node says so.
    assert_eq!(result(&session, "by_int").0, "int None");
    set(&session, "size", "15");
    assert_eq!(result(&session, "by_int").0, "int 7");
    drop(session);

    // What was stored is found again by what decided.
    let session = start();
    let origin = |name: &str| {
        let snapshot = wait_until(&session, |s| finished(s, name));
        match node(&snapshot, name) {
            NodeState::Done { output, origin, .. } => (output.text.clone(), *origin),
            other => panic!("{other:?}"),
        }
    };
    set(&session, "size", "60");
    assert_eq!(
        origin("by_literal"),
        ("literal 200 call 1".into(), Origin::Database)
    );
    set(&session, "size", "5");
    set(&session, "quick_n", "7");
    assert_eq!(
        origin("by_literal"),
        ("literal 7 call 2".into(), Origin::Database)
    );
    set(&session, "size", "10");
    set(&session, "quick_n", "1");
    assert_eq!(
        origin("by_literal"),
        ("literal 1 call 0".into(), Origin::Database)
    );
}

#[test]
fn nodes_to_be_confirmed_wait_for_it() {
    let source = "
from plexure import node

@node(confirm=True)
def costly() -> int:
    return 7
";
    let session = session(&script(source));
    let snapshot = wait_until(&session, |s| !s.graph.nodes().is_empty());
    let NodeState::Blocked { run, .. } = *node(&snapshot, "costly") else {
        panic!("{snapshot:#?}");
    };
    assert!(snapshot.running.is_empty());
    session.confirm(run);
    assert_eq!(result(&session, "costly").0, "7");
}

/// Waits to be told to stop, then notes that it was.
const COOPERATIVE: &str = "
import pathlib, time
from plexure import SetProgress, ShouldStop, node

@node()
def wait(report: SetProgress, stop: ShouldStop, seconds: float = 30.0) -> float:
    report(1, 2)
    until = time.monotonic() + seconds
    while time.monotonic() < until:
        if stop():
            pathlib.Path(__file__).with_name('stopped').write_text('yes')
            return -1.0
        time.sleep(0.01)
    return seconds
";

fn reporting(session: &Session) -> Snapshot {
    wait_until(session, |s| s.running.iter().any(|r| r.progress.is_some()))
}

#[test]
fn runs_report_progress_and_stop_when_cancelled() {
    let path = script(COOPERATIVE);
    let session = session(&path);
    let run = reporting(&session).running[0].clone();
    assert!(run.cancellable && !run.cancelling);
    assert_eq!(run.progress.unwrap().total, Some(2.0));

    session.cancel(run.id);
    wait_until(&session, |s| {
        matches!(node(s, "wait"), NodeState::Cancelled { .. }) && s.running.is_empty()
    });
    assert!(path.with_file_name("stopped").exists());
}

#[test]
fn reload_shutdown_and_exit_let_runs_stop() {
    let path = script(COOPERATIVE);
    let stopped = path.with_file_name("stopped");
    for end in 0..3 {
        let session = session(&path);
        let file = reporting(&session).sessions[0].file.clone();
        let begin = Instant::now();
        match end {
            0 => {
                session.reload();
                session.wait_loaded();
            }
            1 => session.shutdown(&file),
            _ => session.close(),
        }
        while !stopped.exists() {
            assert!(
                begin.elapsed() < Duration::from_secs(5),
                "not stopped: {end}"
            );
            std::thread::sleep(Duration::from_millis(10));
        }
        std::fs::remove_file(&stopped).unwrap();
        session.close();
        let _ = std::fs::remove_file(&stopped);
    }
}

#[test]
fn a_dying_worker_is_reported_and_reload_recovers() {
    let path = script(MATHS);
    let session = session(&path);
    set(&session, "crash.code", "3");
    let snapshot = wait_until(&session, |s| s.error.is_some());
    assert!(snapshot.error.unwrap().contains("exited"));

    // A value is not taken away: without the node which crashes on it, the new
    // worker lives.
    std::fs::write(&path, MATHS.replace("os._exit(code)", "return code")).unwrap();
    session.reload();
    session.wait_loaded();
    assert_eq!(session.snapshot().error, None);
}

#[test]
fn reload_keeps_values_and_recomputes() {
    let path = script(MATHS);
    let session = session(&path);
    set(&session, "double.x", "5");
    assert_eq!(result(&session, "double").0, "10.0");

    session.check_changes();
    assert!(!session.snapshot().changed);
    std::fs::write(&path, MATHS.replace("2 * x", "3 * x")).unwrap();
    session.check_changes();
    // Noted, but not loaded.
    assert!(session.snapshot().changed);
    assert!(!session.snapshot().loading);
    session.reload_if_changed();
    assert!(!session.snapshot().changed);
    session.wait_loaded();
    assert_eq!(result(&session, "double").0, "15.0");
}

#[test]
fn a_load_of_what_was_changed_since_is_replaced_once() {
    let nodes = |name: &str, import_secs: u32| {
        format!(
            "import pathlib, time\nimport plexure\n\npathlib.Path(__file__).with_name('{name}').touch()\n\
             time.sleep({import_secs})\n\n@plexure.node()\ndef {name}() -> int:\n    return 1\n"
        )
    };
    let path = script(&nodes("first", 0));
    let session = session(&path);
    let importing = |name: &str| {
        let marker = path.with_file_name(name);
        let begin = Instant::now();
        while !marker.exists() {
            assert!(begin.elapsed() < Duration::from_secs(20), "{name}");
            std::thread::sleep(Duration::from_millis(10));
        }
    };

    std::fs::write(&path, nodes("endless", 600)).unwrap();
    session.reload_if_changed();
    importing("endless");
    std::fs::write(&path, nodes("replacement", 2)).unwrap();
    session.reload_if_changed();
    importing("replacement");
    // Not ended in turn: it is loaded, and what came after it is then.
    std::fs::write(&path, nodes("last", 0)).unwrap();
    session.reload_if_changed();
    session.wait_loaded();
    assert_eq!(names(&session.snapshot()), ["replacement"]);
    session.reload_if_changed();
    session.wait_loaded();
    assert_eq!(names(&session.snapshot()), ["last"]);
}

#[test]
fn a_reload_takes_the_spare_worker_which_has_the_libraries() {
    let path = script(
        "import os\nimport installed\nimport plexure\n\n\n@plexure.node()\ndef pids() -> str:\n    \
         return f'{installed.PID} {os.getpid()}'\n",
    );
    // What a spare imports ahead is what is installed.
    let installed = path.with_file_name("site-packages");
    std::fs::create_dir_all(&installed).unwrap();
    let imports = path.with_file_name("imports");
    std::fs::write(
        installed.join("installed.py"),
        "import os, pathlib\nPID = os.getpid()\n\
         with open(pathlib.Path(__file__).parents[1] / 'imports', 'a') as file:\n    \
         file.write(f'{PID}\\n')\n",
    )
    .unwrap();
    let importers = |count: usize| {
        let begin = Instant::now();
        loop {
            let text = std::fs::read_to_string(&imports).unwrap_or_default();
            if text.lines().count() >= count {
                return text.lines().map(str::to_owned).collect::<Vec<_>>();
            }
            assert!(begin.elapsed() < Duration::from_secs(20), "{text:?}");
            std::thread::sleep(Duration::from_millis(10));
        }
    };
    let tree = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../python");
    // What `source` has, which in the nix check is where `plexure` is, with the
    // installed module first.
    let inherited = std::env::var_os("PYTHONPATH").unwrap_or_default();
    let built = tree.join("plexure/_plexure.abi3.so").exists();
    let paths = std::iter::once(installed)
        .chain(built.then_some(tree))
        .chain(std::env::split_paths(&inherited));
    let paths = std::env::join_paths(paths).unwrap();
    for spare in [true, false] {
        std::fs::write(&imports, "").unwrap();
        let source = source(path.clone())
            .with_env("PYTHONPATH", paths.clone())
            .without_spare(!spare);
        let session = Session::new(source);
        session.wait_loaded();
        // The first worker, and then the spare, which imports ahead of a load.
        let ahead = importers(if spare { 2 } else { 1 });
        session.reload();
        session.wait_loaded();
        let pids = result(&session, "pids").0;
        let (at_import, at_run) = pids.trim_matches('\'').split_once(' ').unwrap();
        assert_eq!(at_import, at_run);
        assert_eq!(ahead.get(1).is_some_and(|pid| pid == at_run), spare);
        session.close();
    }
}

#[test]
fn a_changed_file_computes_what_takes_it_again() {
    let path = script(
        "import pathlib\nimport plexure\n\n\
         @plexure.node(cache=True)\n\
         @plexure.bind(path=plexure.Parameter[pathlib.Path]('data', default=pathlib.Path(__file__).with_name('data')))\n\
         def read(path: pathlib.Path) -> str:\n    return path.read_text()\n\n\
         @plexure.node()\n@plexure.bind(text=read)\ndef length(text: str) -> int:\n    return len(text)\n\n\
         @plexure.node()\n\
         @plexure.bind(path=plexure.Parameter[pathlib.Path]('log', default=pathlib.Path(__file__).with_name('log')))\n\
         def grows(path: pathlib.Path) -> int:\n    \
         with path.open('a') as file:\n        file.write('x')\n    return path.stat().st_size\n",
    );
    std::fs::write(path.with_file_name("data"), "one").unwrap();
    std::fs::write(path.with_file_name("log"), "").unwrap();
    let session = session(&path);
    let wait_for = |name: &str, text: &str| {
        wait_until(&session, |s| {
            matches!(node(s, name), NodeState::Done { output, .. } if output.text == text)
        });
    };
    wait_for("length", "3");
    std::fs::write(path.with_file_name("data"), "three").unwrap();
    wait_for("length", "5");

    // A node which writes the file it takes is not computed for ever.
    let snapshot = wait_until(&session, |s| !s.storing.warnings.is_empty());
    assert!(snapshot.storing.warnings.values().any(|w| w.contains("keeps changing")));
    std::thread::sleep(Duration::from_millis(1500));
    let written = std::fs::metadata(path.with_file_name("log")).unwrap().len();
    assert!(written <= 4, "{written}");
}

#[test]
fn a_file_a_node_says_it_reads_is_part_of_what_its_results_depend_on() {
    let path = script(
        "import pathlib\nimport plexure\n\nHERE = pathlib.Path(__file__).parent\n\n\
         def note(name):\n    with open(HERE / 'calls', 'a') as file:\n        \
         file.write(name + ' ')\n\n\
         @plexure.node(cache=True)\ndef read() -> str:\n    note('read')\n    \
         return plexure.track_file(HERE / 'data').read_text()\n\n\
         @plexure.node(persist=True, version='auto')\n@plexure.bind(text=read)\n\
         def length(text: str) -> int:\n    note('length')\n    return len(text)\n\n\
         @plexure.node()\ndef entries() -> int:\n    \
         return len(list(plexure.track_file(HERE / 'folder').iterdir()))\n",
    );
    let folder = path.with_file_name("folder");
    std::fs::create_dir(&folder).unwrap();
    let database = path.with_file_name("results.sqlite3");
    let open = || Session::new(source(path.clone()).with_database(Some(database.clone())));
    let calls = || std::fs::read_to_string(path.with_file_name("calls")).unwrap();
    let session = open();
    session.wait_loaded();
    // It is not there yet.
    wait_until(&session, |s| {
        matches!(node(s, "read"), NodeState::Failed { .. })
    });
    let wait_for = |session: &Session, name: &str, text: &str| {
        wait_until(
            session,
            |s| matches!(node(s, name), NodeState::Done { output, .. } if output.text == text),
        );
    };
    std::fs::write(path.with_file_name("data"), "one").unwrap();
    wait_for(&session, "length", "3");
    wait_for(&session, "entries", "0");
    std::fs::write(folder.join("new"), "").unwrap();
    wait_for(&session, "entries", "1");
    // Kept over a reload, and in the database, for as long as the file is.
    let before = calls();
    session.reload();
    session.wait_loaded();
    wait_for(&session, "length", "3");
    assert_eq!(calls(), before);
    std::fs::write(path.with_file_name("data"), "three").unwrap();
    wait_for(&session, "length", "5");
    session.close();
    let session = open();
    session.wait_loaded();
    wait_for(&session, "length", "5");
    let count = |name| calls().matches(name).count();
    assert_eq!(count("length"), 2);
    session.close();
    std::fs::write(path.with_file_name("data"), "seventh").unwrap();
    let session = open();
    session.wait_loaded();
    wait_for(&session, "length", "7");
    assert_eq!(count("length"), 3);
}

#[test]
fn a_file_which_is_not_watched_only_marks_results_as_outdated() {
    let path = script(
        "import pathlib\nimport plexure\n\nHERE = pathlib.Path(__file__).parent\n\n\
         @plexure.node()\ndef read() -> str:\n    \
         return plexure.track_file(HERE / 'log', watch=False).read_text()\n\n\
         @plexure.node(persist=True, version='auto')\n@plexure.bind(text=read)\n\
         def length(text: str) -> int:\n    return len(text)\n",
    );
    let log = path.with_file_name("log");
    std::fs::write(&log, "one").unwrap();
    let database = path.with_file_name("results.sqlite3");
    let open = || Session::new(source(path.clone()).with_database(Some(database.clone())));
    let done = |s: &Snapshot, text: &str| matches!(node(s, "length"), NodeState::Done { output, .. } if output.text == text);
    let outdated = |s: &Snapshot| node(s, "length").outdated(&s.unwatched).is_some();
    let session = open();
    session.wait_loaded();
    let snapshot = wait_until(&session, |s| done(s, "3"));
    assert!(!outdated(&snapshot));
    std::fs::write(&log, "three").unwrap();
    let snapshot = wait_until(&session, outdated);
    assert!(done(&snapshot, "3"));
    // With what it is computed from, which is outdated too.
    let id = snapshot
        .graph
        .nodes()
        .iter()
        .find(|n| n.name == "length")
        .unwrap()
        .id;
    session.recompute(NodeAction {
        graph_version: snapshot.graph_version,
        node: id,
    });
    let snapshot = wait_until(&session, |s| done(s, "5"));
    assert!(!outdated(&snapshot));
    session.close();
    // Nor is what is stored used once the file changed.
    std::fs::write(&log, "seventh").unwrap();
    let session = open();
    session.wait_loaded();
    wait_until(&session, |s| done(s, "7"));
}

#[test]
fn what_follows_a_node_tracked_by_value_is_kept_while_that_returns_the_same() {
    const SOURCE: &str = "import pathlib\nimport plexure\n\nHERE = pathlib.Path(__file__).parent\n\n\
        def note(name):\n    with open(HERE / 'calls', 'a') as file:\n        \
        file.write(name + ' ')\n\n\
        @plexure.node(tracked_by='value', pure=False)\ndef load() -> dict:\n    note('load')\n    \
        text = plexure.track_file(HERE / 'data').read_text()\n    \
        return {'words': text.split()}\n\n\
        @plexure.node(cache=True)\n@plexure.bind(data=load)\ndef cached(data: dict) -> str:\n    \
        note('cached')\n    return ' '.join(data['words'])\n\n\
        @plexure.node(persist=True, version='auto')\n@plexure.bind(data=load)\n\
        def stored(data: dict) -> int:\n    note('stored')\n    return len(data['words'])\n";
    let path = script(SOURCE);
    let data = path.with_file_name("data");
    std::fs::write(&data, "a b").unwrap();
    let database = path.with_file_name("results.sqlite3");
    let open = || Session::new(source(path.clone()).with_database(Some(database.clone())));
    let count = |name: &str| {
        let calls = std::fs::read_to_string(path.with_file_name("calls")).unwrap_or_default();
        calls.split_whitespace().filter(|c| *c == name).count()
    };
    let counts = || [count("load"), count("cached"), count("stored")];
    // Until `load` has run so often and the others have a result again.
    let wait = |session: &Session, loads: usize, text: &str| {
        let words = text.split(' ').count().to_string();
        wait_until(session, |s| {
            let is = |name, text: &str| matches!(node(s, name), NodeState::Done { output, .. } if output.text == text);
            count("load") == loads && is("cached", text) && is("stored", &words)
        });
    };
    let session = open();
    session.wait_loaded();
    wait(&session, 1, "a b");
    // The file is another, what is made of it the same.
    std::fs::write(&data, "a    b\n").unwrap();
    wait(&session, 2, "a b");
    assert_eq!(counts(), [2, 1, 1]);
    std::fs::write(&data, "a b c").unwrap();
    wait(&session, 3, "a b c");
    assert_eq!(counts(), [3, 2, 2]);
    // So is what other code makes of it.
    let changed = SOURCE.replace("text.split()", "list(text.split())");
    assert_ne!(changed, SOURCE);
    std::fs::write(&path, changed).unwrap();
    session.reload();
    session.wait_loaded();
    wait(&session, 4, "a b c");
    assert_eq!(counts(), [4, 2, 2]);
    session.close();
    // After a restart, what is stored is found once the value is there.
    let session = open();
    session.wait_loaded();
    wait(&session, 5, "a b c");
    assert_eq!(counts(), [5, 3, 2]);
    session.close();
}

#[test]
fn cached_results_of_unchanged_code_are_kept_over_a_reload() {
    const SOURCE: &str = "import pathlib\nimport plexure\n\nOFFSET = 0\n\n\
        def note(name):\n    with open(pathlib.Path(__file__).with_name('calls'), 'a') as file:\n        \
        file.write(name + ' ')\n\n\
        class Box:\n    def __init__(self, value):\n        self.value = value\n\n\
        @plexure.node()\ndef source() -> int:\n    return 1\n\n\
        @plexure.node(cache=True)\n@plexure.bind(x=source)\ndef numbers(x: int) -> list:\n    \
        note('numbers')\n    return [x, x + OFFSET]\n\n\
        @plexure.node(cache=True)\ndef boxed() -> list:\n    note('boxed')\n    return [Box(1)]\n\n\
        @plexure.node()\n@plexure.bind(values=numbers)\ndef total(values: list) -> int:\n    \
        return sum(values)\n";
    let path = script(SOURCE);
    let session = session(&path);
    let calls = || std::fs::read_to_string(path.with_file_name("calls")).unwrap_or_default();
    let count = |name: &str| calls().split_whitespace().filter(|c| *c == name).count();
    let reload_to = |source: String, total: &str| {
        std::fs::write(&path, source).unwrap();
        session.reload();
        session.wait_loaded();
        wait_until(&session, |s| {
            s.running.is_empty()
                && matches!(node(s, "total"), NodeState::Done { output, .. } if output.text == total)
        });
    };
    reload_to(SOURCE.to_owned(), "2");
    assert_eq!(count("numbers"), 1);
    // What cannot be sent to another process is computed again.
    assert_eq!(count("boxed"), 2);

    // Changes which are not of its code, or of what is upstream.
    reload_to(SOURCE.replace("return sum(values)", "return 10 * sum(values)"), "20");
    reload_to(SOURCE.to_owned(), "2");
    assert_eq!(count("numbers"), 1);

    reload_to(SOURCE.replace("OFFSET = 0", "OFFSET = 5"), "7");
    assert_eq!(count("numbers"), 2);
    reload_to(
        SOURCE.replace("return 1\n\n", "return 2\n\n"),
        "4",
    );
    assert_eq!(count("numbers"), 3);
}

#[test]
fn changes_of_imported_project_modules_are_noticed() {
    let path = script(
        "import helper\nimport plexure\n\n\n@plexure.node()\ndef double(x: float) -> float:\n    return helper.FACTOR * x\n",
    );
    let directory = path.parent().unwrap().to_owned();
    let module = directory.join("helper.py");
    std::fs::write(&module, "FACTOR = 2\n").unwrap();
    let installed = directory.join(".venv/lib/site-packages");
    std::fs::create_dir_all(&installed).unwrap();
    std::fs::write(installed.join("other.py"), "X = 1\n").unwrap();
    let session = session(&path);
    session.wait_loaded();
    session.check_changes();
    assert!(!session.snapshot().changed);

    // Not the project's.
    std::fs::write(installed.join("other.py"), "X = 22\n").unwrap();
    session.check_changes();
    assert!(!session.snapshot().changed);

    std::fs::write(&module, "FACTOR = 30\n").unwrap();
    session.check_changes();
    assert!(session.snapshot().changed);
    session.reload_if_changed();
    session.wait_loaded();
    assert!(!session.snapshot().changed);
    set(&session, "double.x", "1");
    assert_eq!(result(&session, "double").0, "30.0");

    // A module which breaks the import stays watched, so fixing it is noticed.
    std::fs::write(&module, "raise RuntimeError('boom')\n").unwrap();
    session.reload_if_changed();
    session.wait_loaded();
    assert!(session.snapshot().error.is_some());
    std::fs::write(&module, "FACTOR = 4\n").unwrap();
    session.check_changes();
    assert!(session.snapshot().changed);

    // As does removing it.
    session.reload_if_changed();
    session.wait_loaded();
    std::fs::remove_file(&module).unwrap();
    session.check_changes();
    assert!(session.snapshot().changed);
}

#[test]
fn a_file_that_fails_to_import_keeps_the_previous_graph_working() {
    let path = script(MATHS);
    let session = session(&path);

    std::fs::write(&path, "raise RuntimeError('boom')\n").unwrap();
    session.reload();
    session.wait_loaded();
    let snapshot = session.snapshot();
    let error = snapshot.error.clone().unwrap();
    assert!(error.contains("Traceback"), "{error}");
    assert!(error.contains("RuntimeError: boom"), "{error}");
    assert!(!snapshot.graph.is_empty());
    set(&session, "double.x", "1");
    assert_eq!(result(&session, "double").0, "2.0");
}

#[test]
fn a_worker_dying_before_it_can_report_shows_its_stderr() {
    // Like an interpreter that cannot `import plexure`.
    let python = tempdir().join("python");
    std::fs::write(
        &python,
        "#!/bin/sh\necho 'ModuleNotFoundError: No module named plexure' >&2\nexit 1\n",
    )
    .unwrap();
    std::fs::set_permissions(&python, std::fs::Permissions::from_mode(0o755)).unwrap();
    // A process forked by another test while the file was open for writing holds on
    // to it until it execs, which makes running it fail with "text file busy".
    while std::process::Command::new(&python)
        .output()
        .is_err_and(|e| e.kind() == std::io::ErrorKind::ExecutableFileBusy)
    {
        std::thread::yield_now();
    }
    let source = Source::new(Some(script(SAMPLE))).with_python(python);
    let session = Session::new(source);
    session.wait_loaded();
    let error = session.snapshot().error.unwrap();
    assert!(error.starts_with("ModuleNotFoundError"), "{error}");
    assert!(error.contains("exited while importing"), "{error}");
}

#[test]
fn a_missing_interpreter_is_an_error() {
    let source = Source::new(Some("nodebook.py".into())).with_python("/does/not/exist");
    let snapshot = Session::new(source).snapshot();
    assert!(snapshot.error.unwrap().contains("cannot run"));
}

async fn send(router: &Router, request: Request<Body>) -> (StatusCode, Option<String>, Vec<u8>) {
    let res = router.clone().oneshot(request).await.unwrap();
    let status = res.status();
    let ctype = res
        .headers()
        .get(header::CONTENT_TYPE)
        .map(|v| v.to_str().unwrap().to_owned());
    let body = res.into_body().collect().await.unwrap().to_bytes().to_vec();
    (status, ctype, body)
}

fn request(method: &str, path: &str) -> Request<Body> {
    Request::builder()
        .method(method)
        .uri(path)
        .body(Body::empty())
        .unwrap()
}

async fn get(path: &str) -> (StatusCode, Option<String>, Vec<u8>) {
    let router = web::router(Session::new(Source::default()));
    send(&router, request("GET", path)).await
}

fn snapshot_of((status, _, body): (StatusCode, Option<String>, Vec<u8>)) -> Snapshot {
    assert_eq!(status, StatusCode::OK);
    Snapshot::from_json(&String::from_utf8(body).unwrap()).unwrap()
}

#[tokio::test]
async fn serves_index() {
    let (status, ctype, body) = get("/").await;
    assert_eq!(status, StatusCode::OK);
    assert!(ctype.unwrap().starts_with("text/html"));
    assert!(String::from_utf8(body).unwrap().contains("Plexure"));
}

#[tokio::test]
async fn the_bundle_is_gzipped_for_who_takes_that_and_not_sent_twice() {
    let router = web::router(Session::new(Source::default()));
    let get = |headers: &[(header::HeaderName, &str)]| {
        let mut request = Request::builder().uri("/");
        for (name, value) in headers {
            request = request.header(name, *value);
        }
        let router = router.clone();
        async move {
            let response = router.oneshot(request.body(Body::empty()).unwrap());
            let response = response.await.unwrap();
            let (parts, body) = response.into_parts();
            (parts, body.collect().await.unwrap().to_bytes().to_vec())
        }
    };

    let (plain, page) = get(&[]).await;
    assert!(!plain.headers.contains_key(header::CONTENT_ENCODING));
    assert_eq!(plain.headers[header::VARY], "accept-encoding");
    let (refused, body) = get(&[(header::ACCEPT_ENCODING, "br, gzip;q=0")]).await;
    assert!(!refused.headers.contains_key(header::CONTENT_ENCODING));
    assert_eq!(body, page);

    let accept = (header::ACCEPT_ENCODING, "br, gzip;q=0.8");
    let (gzipped, body) = get(std::slice::from_ref(&accept)).await;
    assert_eq!(gzipped.headers[header::CONTENT_ENCODING], "gzip");
    assert!(
        gzipped.headers[header::CONTENT_TYPE]
            .to_str()
            .unwrap()
            .starts_with("text/html")
    );
    let mut decompressed = Vec::new();
    flate2::read::GzDecoder::new(&*body)
        .read_to_end(&mut decompressed)
        .unwrap();
    assert_eq!(decompressed, page);

    let tag = gzipped.headers[header::ETAG].to_str().unwrap().to_owned();
    assert_ne!(plain.headers[header::ETAG], *tag);
    let (again, body) = get(&[accept, (header::IF_NONE_MATCH, &tag)]).await;
    assert_eq!(again.status, StatusCode::NOT_MODIFIED);
    assert!(body.is_empty());
    // What was cached uncompressed is not what is there for gzip.
    let tag = plain.headers[header::ETAG].to_str().unwrap().to_owned();
    let accept = (header::ACCEPT_ENCODING, "gzip");
    let (other, _) = get(&[accept, (header::IF_NONE_MATCH, &tag)]).await;
    assert_eq!(other.status, StatusCode::OK);
}

#[tokio::test]
async fn unknown_path_is_404() {
    assert_eq!(get("/does-not-exist").await.0, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn reload_and_check_load_again() {
    let path = script(SAMPLE);
    let session = session(&path);
    let router = web::router(session.clone());
    // Nothing changed: checking does not reload, reloading does.
    assert_eq!(
        send(&router, act(UiAction::ReloadIfChanged)).await.0,
        StatusCode::NO_CONTENT
    );
    assert!(!session.snapshot().loading);
    send(&router, act(UiAction::Reload)).await;
    session.wait_loaded();
    assert_eq!(session.snapshot().graph_version, 2);

    let bigger = format!("{SAMPLE}\n@plexure.node()\ndef other() -> int:\n    return 1\n");
    std::fs::write(&path, bigger).unwrap();
    assert_eq!(
        send(&router, act(UiAction::CheckChanges)).await.0,
        StatusCode::NO_CONTENT
    );
    assert!(session.snapshot().changed);
    send(&router, act(UiAction::ReloadIfChanged)).await;
    session.wait_loaded();
    assert_eq!(names(&session.snapshot()), ["compute", "other"]);
}

/// The next server-sent event: its name (empty for the default) and data; `None`
/// at the end of the stream.
async fn next_event(body: &mut Body) -> Option<(String, String)> {
    loop {
        let frame = tokio::time::timeout(Duration::from_secs(60), body.frame()).await;
        let data = frame
            .expect("an event in time")?
            .unwrap()
            .into_data()
            .unwrap();
        let text = String::from_utf8(data.to_vec()).unwrap();
        let field = |name: &str| {
            let lines = text.lines().filter_map(|l| l.strip_prefix(name));
            lines.map(str::trim_start).collect::<String>()
        };
        // Not a comment, which keeps the connection alive.
        if !field("data:").is_empty() {
            return Some((field("event:"), field("data:")));
        }
    }
}

#[test]
fn runs_which_ended_are_kept_across_reloads_until_cleared() {
    let session = session(&script(MATHS));
    set(&session, "double.x", "4");
    wait_until(&session, |s| finished(s, "label"));
    let runs = session.runs(0);
    let of = |node: &str| {
        let entry = runs.entries.iter().find(|e| e.record.node == node);
        entry.expect("it ran").record.clone()
    };
    let double = of("double");
    assert_eq!(double.outcome, Outcome::Done);
    assert_eq!(double.params[0].name, "double.x");
    assert_eq!(double.params[0].value.as_deref(), Some("4"));
    // An instant, not a time of day of the session's machine.
    assert!(double.started_ms > 1_700_000_000_000);
    // Also of the parameters further up.
    assert_eq!(of("label").params, double.params);

    session.reload();
    session.wait_loaded();
    let after = session.runs(0);
    assert_eq!(after.source, runs.source);
    assert!(after.entries.starts_with(&runs.entries));

    session.clear_runs();
    wait_until(&session, |s| finished(s, "label"));
    let cleared = session.runs(0);
    assert!(cleared.first > runs.entries.len() as u64);
}

#[tokio::test]
async fn changes_are_sent_as_events_until_the_server_shuts_down() {
    let session = session(&script(MATHS));
    let router = web::router(session.clone());
    let response = router.oneshot(request("GET", "/events")).await.unwrap();
    assert_eq!(
        response.headers()[header::CONTENT_TYPE],
        "text/event-stream"
    );
    let mut body = response.into_body();
    assert_eq!(
        next_event(&mut body).await,
        Some((COMMIT_EVENT.into(), COMMIT.into()))
    );
    // Past what is said about the runs.
    async fn snapshot(body: &mut Body) -> Snapshot {
        loop {
            let (name, data) = next_event(body).await.expect("more events");
            if name != RUNS_EVENT {
                assert_eq!(name, "");
                return Snapshot::from_json(&data).unwrap();
            }
        }
    }
    // The current one right away. The session may have changed again since.
    let first = snapshot(&mut body).await;
    assert!(first.revision <= session.revision());

    set(&session, "double.x", "4");
    let changed = snapshot(&mut body).await;
    assert!(changed.revision > first.revision);
    assert!(
        changed
            .params
            .iter()
            .any(|p| p.state.text.as_deref() == Some("4"))
    );

    session.end_subscriptions();
    // What is on its way may still arrive.
    while next_event(&mut body).await.is_some() {}
}

/// The first snapshot of `client` which `ready` accepts.
fn wait_for_client(session: &Session, client: u64, ready: impl Fn(&Snapshot) -> bool) -> Snapshot {
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        let snapshot = session.snapshot_for(client);
        if ready(&snapshot) {
            return snapshot;
        }
        assert!(Instant::now() < deadline, "timed out: {snapshot:#?}");
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[tokio::test]
async fn contexts_are_those_of_a_client_and_go_with_it() {
    let session = session(&script(MATHS));
    let router = web::router(session.clone());
    // Two pages, listening to the events.
    let listen = |client: u64| {
        let request = request("GET", &format!("/events?client={client}"));
        router.clone().oneshot(request)
    };
    let first = listen(1).await.unwrap().into_body();
    let second = listen(2).await.unwrap().into_body();
    let x = key(&session.snapshot(), "double.x");
    let post = |client: u64, action: UiAction| {
        let request = ActionRequest {
            graph_version: session.snapshot().graph_version,
            client,
            action,
        };
        post_json("/action", &request)
    };
    let make = |text: &str| UiAction::SetContext {
        id: 1,
        parent: ROOT_CONTEXT,
        values: vec![(x, Some(text.into()))],
    };
    // Both call theirs 1, and each is answered with its own.
    let of_first = snapshot_of(send(&router, post(1, make("2"))).await);
    let of_second = snapshot_of(send(&router, post(2, make("3"))).await);
    for (snapshot, text) in [(&of_first, "2"), (&of_second, "3")] {
        assert_eq!(snapshot.contexts.len(), 1);
        assert_eq!(snapshot.contexts[0].id, 1);
        assert_eq!(snapshot.contexts[0].values, [(x, Some(text.into()))]);
    }
    // Nobody else sees them, and the inputs keep their value.
    assert!(session.snapshot().contexts.is_empty());
    let unset = |s: &Snapshot| {
        s.params
            .iter()
            .all(|p| p.key != x || p.state.text.is_none())
    };
    assert!(unset(&session.snapshot()));

    // What a context has in view is computed there.
    let demand = UiAction::Demand {
        graph_version: session.snapshot().graph_version,
        nodes: ["double".to_owned()].into(),
        visible: Default::default(),
        context: 1,
    };
    send(&router, post(1, demand)).await;
    let double = names(&session.snapshot())
        .iter()
        .position(|n| *n == "double")
        .unwrap();
    let computed = wait_for_client(
        &session,
        1,
        |s| matches!(&s.contexts[0].nodes[double], NodeState::Done { output, .. } if output.text == "4.0"),
    );
    assert!(unset(&computed));
    assert_eq!(*node(&computed, "double"), NodeState::Waiting);

    // A page which goes takes its contexts with it.
    drop(first);
    wait_for_client(&session, 1, |s| s.contexts.is_empty());
    assert_eq!(session.snapshot_for(2).contexts.len(), 1);
    // One which does not listen makes none.
    let of_other = snapshot_of(send(&router, post(9, make("5"))).await);
    assert!(of_other.contexts.is_empty());
    drop(second);
    wait_for_client(&session, 2, |s| s.contexts.is_empty());
}

#[test]
fn contexts_are_set_again_after_a_reload_by_the_parameters_they_set() {
    let path = script(MATHS);
    let session = session(&path);
    let x = key(&session.snapshot(), "double.x");
    session
        .set_context(0, 4, ROOT_CONTEXT, vec![(x, Some("2".into()))])
        .unwrap();
    // A node before it: `double.x` is the input of another node now.
    let before = "@node()\ndef first() -> int:\n    return 1\n\n@node()\ndef double(";
    std::fs::write(&path, MATHS.replacen("@node()\ndef double(", before, 1)).unwrap();
    session.reload();
    session.wait_loaded();
    let snapshot = session.snapshot_for(0);
    assert_eq!(names(&snapshot)[0], "first");
    let moved = key(&snapshot, "double.x");
    assert_ne!(moved, x);
    assert_eq!(snapshot.contexts.len(), 1);
    assert_eq!(snapshot.contexts[0].values, [(moved, Some("2".into()))]);

    // Without it, the context goes.
    std::fs::write(
        &path,
        MATHS.replace("def double(x: float)", "def double(y: float)"),
    )
    .unwrap();
    session.reload();
    session.wait_loaded();
    assert!(session.snapshot_for(0).contexts.is_empty());
}

/// The scope of `path` in the snapshot.
fn scope<'a>(snapshot: &'a Snapshot, path: &str) -> &'a plexure_core::ScopeSnapshot {
    let found = snapshot.scopes.iter().find(|s| s.path == path);
    found.unwrap_or_else(|| panic!("no scope {path}: {:?}", snapshot.scopes))
}

fn assignment(name: &str, value: &str) -> plexure_core::command::Assignment {
    plexure_core::command::Assignment {
        name: name.into(),
        value: value.into(),
    }
}

#[test]
fn scopes_are_kept_with_the_file_and_values_come_back_with_them() {
    let path = script(MATHS);
    let database = path.with_file_name("results.sqlite3");
    let new_session = || {
        let session = Session::new(source(path.clone()).with_database(Some(database.clone())));
        session.wait_loaded();
        session
    };
    let session = new_session();
    // `Default` copied the default of `wrong.n`, which so is written.
    let first = session.snapshot();
    assert_eq!(first.scopes.len(), 1);
    assert_eq!((first.scopes[0].path.as_str(), first.scopes[0].main), ("Default", true));
    assert!(database.exists());

    set(&session, "double.x", "5");
    session
        .assign(&[assignment("double.x", "7")], Some("Sweep/fine"))
        .unwrap();
    session.create_scope(None, "Empty").unwrap();
    let snapshot = session.snapshot();
    let paths: Vec<&str> = snapshot.scopes.iter().map(|s| s.path.as_str()).collect();
    assert_eq!(paths, ["Default", "Empty", "Sweep", "Sweep/fine"]);
    let x = key(&snapshot, "double.x");
    let n = key(&snapshot, "wrong.n");
    let defaulted = [(x, Some("5".into())), (n, Some("3".into()))];
    assert_eq!(scope(&snapshot, "Default").values, defaulted);
    assert_eq!(scope(&snapshot, "Sweep/fine").values, [(x, Some("7".into()))]);
    // A top-level scope starts with the defaults; what is below takes what it
    // does not set from above.
    let n = key(&snapshot, "wrong.n");
    assert_eq!(scope(&snapshot, "Sweep").values, [(n, Some("3".into()))]);
    assert_eq!(scope(&snapshot, "Sweep/fine").params[0].state.text.as_deref(), Some("7"));
    assert_eq!(snapshot.params[0].state.text.as_deref(), Some("5"));
    drop(session);

    let session = new_session();
    let snapshot = session.snapshot();
    let paths: Vec<&str> = snapshot.scopes.iter().map(|s| s.path.as_str()).collect();
    assert_eq!(paths, ["Default", "Empty", "Sweep", "Sweep/fine"]);
    let x = key(&snapshot, "double.x");
    let n = key(&snapshot, "wrong.n");
    let defaulted = [(x, Some("5".into())), (n, Some("3".into()))];
    assert_eq!(scope(&snapshot, "Default").values, defaulted);
    assert_eq!(scope(&snapshot, "Sweep/fine").values, [(x, Some("7".into()))]);
    assert_eq!(result(&session, "double").0, "10.0");
    // An id of a scope which was deleted is not given again.
    let empty = scope(&snapshot, "Empty").id;
    session.delete_scope(empty).unwrap();
    let again = session.create_scope(None, "Again").unwrap();
    assert!(again > empty);
    drop(session);
    let session = new_session();
    let snapshot = session.snapshot();
    assert!(snapshot.scopes.iter().any(|s| s.path == "Again"));
    assert!(!snapshot.scopes.iter().any(|s| s.path == "Empty"));
    assert!(session.create_scope(None, "Last").unwrap() > again);
}

#[test]
fn scopes_made_for_tabs_stay_while_a_ui_uses_them() {
    use std::collections::BTreeSet;
    // A job needs a node which keeps its results.
    let cached = MATHS.replacen("@node()\ndef double(", "@node(cache=True)\ndef double(", 1);
    assert_ne!(cached, MATHS);
    let path = script(&cached);
    let database = path.with_file_name("results.sqlite3");
    let new_session = || {
        let session = Session::new(source(path.clone()).with_database(Some(database.clone())));
        session.wait_loaded();
        session
    };
    let session = new_session();
    let paths = |session: &Session| -> Vec<String> {
        let snapshot = session.snapshot();
        snapshot.scopes.iter().map(|s| s.path.clone()).collect()
    };
    let version = session.snapshot().graph_version;
    let default = scope(&session.snapshot(), "Default").id;
    let x = key(&session.snapshot(), "double.x");
    let values = [(x, Some("5".into()))];
    session
        .make_scope(version, default, &values, "one", "one/1")
        .unwrap();
    session
        .make_scope(version, default, &values, "one", "one/2")
        .unwrap();
    let snapshot = session.snapshot();
    let first = scope(&snapshot, "Default/pinned 1");
    assert_eq!(first.made.as_deref(), Some("one/1"));
    assert_eq!(first.values, values);
    let (first, second) = (first.id, scope(&snapshot, "Default/pinned 2").id);

    // Another UI uses the first too.
    let ids = |ids: &[u32]| ids.iter().copied().collect::<BTreeSet<_>>();
    let none = BTreeSet::new();
    session.use_scopes(version, "two", &ids(&[first]), &none);
    drop(session);

    // Kept with the file, with who uses them: nothing releases by quitting.
    let session = new_session();
    let version = session.snapshot().graph_version;
    session.use_scopes(version, "one", &none, &ids(&[first]));
    assert_eq!(
        paths(&session),
        ["Default", "Default/pinned 1", "Default/pinned 2"]
    );
    // A job keeps a scope.
    let job = plexure_core::Job {
        targets: vec!["double".into()],
        automatic: true,
        scope: Some(second),
        ..Default::default()
    };
    session.save_job(job).unwrap();
    session.use_scopes(version, "one", &none, &ids(&[second]));
    assert!(paths(&session).contains(&"Default/pinned 2".to_owned()));
    session.use_scopes(version, "two", &none, &ids(&[first]));
    assert_eq!(paths(&session), ["Default", "Default/pinned 2"]);
}

#[test]
fn what_is_in_view_in_a_scope_is_computed_there_and_the_command_line_names_scopes() {
    let session = session(&script(MATHS));
    set(&session, "double.x", "5");
    let context = session
        .assign(&[assignment("double.x", "7")], Some("Sweep"))
        .unwrap();
    // Nothing computes there until it is in view.
    let double = names(&session.snapshot())
        .iter()
        .position(|n| *n == "double")
        .unwrap();
    let snapshot = session.snapshot();
    assert_eq!(scope(&snapshot, "Sweep").context, context);
    assert!(matches!(scope(&snapshot, "Sweep").nodes[double], NodeState::Idle | NodeState::Waiting));
    session.demand_in(0, context, ["double".to_owned()].into(), Default::default());
    let computed = wait_until(&session, |s| {
        matches!(&scope(s, "Sweep").nodes[double], NodeState::Done { output, .. } if output.text == "14.0")
    });
    // `Default` has its own result, for its own value.
    assert_eq!(result(&session, "double").0, "10.0");
    assert_eq!(scope(&computed, "Default").values.len(), 2);
    // Leaving it, the scope computes nothing more (the result stays).
    session.demand_in(0, context, Default::default(), Default::default());

    // `--with` and `show --scope` are below the scope.
    let one_off = session
        .open_context(Some("Sweep"), &[assignment("double.x", "9")], "double")
        .unwrap();
    let shown = session
        .wait_for_context(one_off, Duration::from_secs(20), |s| finished(s, "double"))
        .unwrap();
    assert!(matches!(node(&shown, "double"), NodeState::Done { output, .. } if output.text == "18.0"));
    session.close_context(one_off);
    // The values of the scopes are as they were.
    let snapshot = session.snapshot();
    assert_eq!(scope(&snapshot, "Sweep").values.len(), 2);
    assert_eq!(scope(&snapshot, "Sweep").params[0].state.text.as_deref(), Some("7"));
    assert!(session.open_context(Some("Sweep"), &[assignment("nothing", "1")], "double").is_err());
}

#[test]
fn scopes_are_made_renamed_moved_and_deleted_as_the_command_line_says() {
    use plexure_core::command::{Answer, ScopeAction};
    let session = session(&script(MATHS));
    let paths = |answer: Result<Answer, String>| match answer.unwrap() {
        Answer::Scopes(scopes) => scopes.into_iter().map(|s| s.path).collect::<Vec<_>>(),
        other => panic!("{other:?}"),
    };
    let act = |action: ScopeAction| paths(session.scope_command(&action));
    assert_eq!(act(ScopeAction::List), ["Default"]);
    assert_eq!(act(ScopeAction::Create { path: "A/b".into() }), ["A", "A/b", "Default"]);
    assert!(session.scope_command(&ScopeAction::Create { path: "A".into() }).is_err());
    assert_eq!(
        act(ScopeAction::Rename { path: "A/b".into(), name: "c".into() }),
        ["A", "A/c", "Default"]
    );
    assert_eq!(
        act(ScopeAction::Move { path: "A".into(), to: "Default".into() }),
        ["Default", "Default/A", "Default/A/c"]
    );
    let below_itself = ScopeAction::Move { path: "Default".into(), to: "Default/A/c".into() };
    assert!(session.scope_command(&below_itself).is_err());
    assert_eq!(
        act(ScopeAction::Move { path: "Default/A/c".into(), to: "/".into() }),
        ["Default", "Default/A", "c"]
    );
    assert!(session.scope_command(&ScopeAction::Delete { path: "nothing".into() }).is_err());
    assert_eq!(act(ScopeAction::Delete { path: "Default/A".into() }), ["Default", "c"]);
    // The main scope stays what it was through a rename.
    assert_eq!(
        act(ScopeAction::Rename { path: "Default".into(), name: "Main".into() }),
        ["Main", "c"]
    );
    assert!(session.snapshot().scopes.iter().any(|s| s.main && s.path == "Main"));
    // Values go into it without a scope, and a scope `Default` is not made.
    session.assign(&[assignment("double.x", "3")], None).unwrap();
    assert_eq!(result(&session, "double").0, "6.0");
    let snapshot = session.snapshot();
    assert_eq!(scope(&snapshot, "Main").values.len(), 2);
    assert!(!snapshot.scopes.iter().any(|s| s.path == "Default"));
}

#[test]
fn deleting_a_scope_moves_the_contexts_of_every_client_below_it_up() {
    let session = session(&script(MATHS));
    session.join(5);
    let a = session.create_scope(None, "A").unwrap();
    let b = session.create_scope(Some(a), "b").unwrap();
    let snapshot = session.snapshot();
    let (a_context, b_context) = (scope(&snapshot, "A").context, scope(&snapshot, "A/b").context);
    let x = key(&snapshot, "double.x");
    // Each client has its own contexts, below the same scope.
    session
        .set_context(0, 1, b_context, vec![(x, Some("2".into()))])
        .unwrap();
    session
        .set_context(5, 1, b_context, vec![(x, Some("3".into()))])
        .unwrap();
    // Not one of the ids of scopes.
    assert!(session.set_context(0, b_context, ROOT_CONTEXT, Vec::new()).is_err());
    assert!(session.set_context(0, 2, b_context + 100, Vec::new()).is_err());
    for client in [0, 5] {
        let snapshot = session.snapshot_for(client);
        assert_eq!(snapshot.contexts.len(), 1);
        assert_eq!(snapshot.contexts[0].parent, b_context);
        assert_eq!(snapshot.scopes.len(), 3);
    }
    assert_eq!(session.snapshot_for(5).contexts[0].params[0].state.text.as_deref(), Some("3"));

    session.delete_scope(b).unwrap();
    for (client, text) in [(0, "2"), (5, "3")] {
        let snapshot = session.snapshot_for(client);
        assert_eq!(snapshot.contexts.len(), 1, "{client}");
        assert_eq!(snapshot.contexts[0].parent, a_context);
        assert_eq!(snapshot.contexts[0].values, [(x, Some(text.into()))]);
    }
    // One at the top has none above: the contexts go below the main scope.
    session.delete_scope(a).unwrap();
    assert_eq!(session.snapshot_for(0).contexts[0].parent, ROOT_CONTEXT);
    // A scope with its own contexts is left alone by another client going.
    session.leave(5);
    assert!(session.snapshot_for(5).contexts.is_empty());
    assert_eq!(session.snapshot_for(0).contexts.len(), 1);
    // Setting in a scope which is not there changes nothing.
    session.set_parameter_in(0, a_context, x, Some("9".into()));
    assert_eq!(session.snapshot().scopes.len(), 1);
}

#[tokio::test]
async fn parameters_are_only_accepted_as_json() {
    let session = session(&script(MATHS));
    let router = web::router(session.clone());
    let body = serde_json::to_string(&request_of(UiAction::SetParameter {
        key: key(&session.snapshot(), "double.x"),
        text: Some("4".into()),
        context: ROOT_CONTEXT,
    }))
    .unwrap();
    let post = |content_type: &str| {
        Request::builder()
            .method("POST")
            .uri("/action")
            .header(header::CONTENT_TYPE, content_type)
            .body(Body::from(body.clone()))
            .unwrap()
    };
    // What another web site could send without permission is refused.
    assert_eq!(
        send(&router, post("text/plain")).await.0,
        StatusCode::UNSUPPORTED_MEDIA_TYPE
    );
    let snapshot = snapshot_of(send(&router, post("application/json")).await);
    assert!(
        snapshot
            .params
            .iter()
            .any(|p| p.state.text.as_deref() == Some("4"))
    );
}

#[test]
fn missing_file_fails() {
    let out = Command::cargo_bin("plexure")
        .unwrap()
        .args(["web", "/does/not/exist.py"])
        .assert()
        .failure();
    assert!(String::from_utf8_lossy(&out.get_output().stderr).contains("cannot read"));
}

#[test]
fn only_python_files_are_accepted() {
    let out = Command::cargo_bin("plexure")
        .unwrap()
        .args(["ui", "graph.json"])
        .assert()
        .failure();
    assert!(String::from_utf8_lossy(&out.get_output().stderr).contains("not a Python file"));
}

#[test]
fn there_is_no_watch_flag() {
    for sub in ["ui", "web"] {
        Command::cargo_bin("plexure")
            .unwrap()
            .args([sub, "--watch"])
            .assert()
            .failure();
    }
}

/// A root with `a.py` (the maths script) and `sub/b.py` (the sample).
fn project() -> PathBuf {
    let root = tempdir();
    std::fs::create_dir(root.join("sub")).unwrap();
    std::fs::write(root.join("a.py"), MATHS).unwrap();
    std::fs::write(root.join("sub/b.py"), SAMPLE).unwrap();
    root
}

#[test]
fn files_below_the_root_can_be_opened() {
    let root = project();
    // As `source`, but without a file to start with.
    let source = source(root.join("a.py")).with_root(&root);
    let session = Session::new(source);
    session.wait_loaded();
    let snapshot = session.snapshot();
    assert_eq!(snapshot.file.as_deref(), Some("a.py"));
    assert_eq!(snapshot.graph_file.as_deref(), Some("a.py"));
    assert_eq!(snapshot.root, Some(root.display().to_string()));
    set(&session, "double.x", "2");
    assert_eq!(result(&session, "double").0, "4.0");

    session.open("sub/b.py");
    session.wait_loaded();
    assert_eq!(result(&session, "compute").0, "42");
    let snapshot = session.snapshot();
    assert_eq!(snapshot.graph_file.as_deref(), Some("sub/b.py"));
    assert_eq!(names(&snapshot), ["compute"]);

    // Each file keeps its own values.
    session.open("a.py");
    session.wait_loaded();
    assert_eq!(result(&session, "double").0, "4.0");
}

/// Nodes `double(x=1)`, with a default, and `compute()`.
const DEFAULTED: &str = "
import plexure

@plexure.node()
def double(x: int = 1) -> int:
    return 2 * x

@plexure.node()
def compute() -> int:
    return 42
";

/// What an earlier session stored: the file below `root` which was shown.
fn earlier(file: &str) -> Restore {
    Restore {
        selections: Default::default(),
        file: Some(file.into()),
        dark: None,
        pyodide: None,
        max_runs: None,
    }
}

/// A root with `a.py` defining [`DEFAULTED`].
fn defaulted() -> PathBuf {
    let root = tempdir();
    std::fs::write(root.join("a.py"), DEFAULTED).unwrap();
    root
}

#[test]
fn restoring_chooses_the_file() {
    let root = defaulted();
    let source = with_python_path(Source::new(None).with_root(&root));
    let session = Session::awaiting_restore(source);
    assert!(session.snapshot().awaiting_restore);
    session.restore(earlier("a.py"));
    session.wait_loaded();
    assert_eq!(session.snapshot().file.as_deref(), Some("a.py"));
    assert_eq!(result(&session, "double").0, "2");
}

#[test]
fn nodes_with_parameters_wait_to_be_restored() {
    let root = defaulted();
    let session = Session::awaiting_restore(source(root.join("a.py")).with_root(&root));
    session.wait_loaded();
    assert_eq!(result(&session, "compute").0, "42");
    let snapshot = session.snapshot();
    assert!(snapshot.awaiting_restore);
    assert_eq!(snapshot.nodes[0], NodeState::Pending);

    // The file that was given stays, whatever was chosen before.
    let mut restore = earlier("a.py");
    restore.file = Some("other.py".into());
    session.restore(restore);
    assert!(!session.snapshot().awaiting_restore);
    assert_eq!(result(&session, "double").0, "2");
}

#[tokio::test]
async fn restores_over_http_only_once() {
    let root = defaulted();
    let session = Session::awaiting_restore(source(root.join("a.py")).with_root(&root));
    session.wait_loaded();
    let router = web::router(session.clone());
    let post = |restore: &Restore| act(UiAction::Restore(restore.clone()));
    let snapshot = snapshot_of(send(&router, post(&Restore::default())).await);
    assert!(!snapshot.awaiting_restore);
    assert_eq!(snapshot.params[0].state.text.as_deref(), Some("1"));
    // Another browser tab cannot change what the first one restored.
    let later = Restore {
        dark: Some(true),
        ..earlier("a.py")
    };
    let snapshot = snapshot_of(send(&router, post(&later)).await);
    assert_eq!(snapshot.dark, None);
}

#[test]
fn a_chosen_file_that_fails_keeps_the_graph_and_is_the_one_reloaded() {
    let root = project();
    std::fs::write(root.join("bad.py"), "raise RuntimeError('boom')\n").unwrap();
    let session = Session::new(source(root.join("sub/b.py")).with_root(&root));
    session.wait_loaded();

    session.open("bad.py");
    session.wait_loaded();
    let snapshot = session.snapshot();
    assert!(snapshot.error.clone().unwrap().contains("boom"));
    assert_eq!(snapshot.file.as_deref(), Some("bad.py"));
    assert_eq!(snapshot.graph_file.as_deref(), Some("sub/b.py"));
    assert_eq!(names(&snapshot), ["compute"]);

    std::fs::write(root.join("bad.py"), SAMPLE).unwrap();
    session.reload();
    session.wait_loaded();
    let snapshot = session.snapshot();
    assert_eq!(snapshot.error, None);
    assert_eq!(snapshot.graph_file.as_deref(), Some("bad.py"));
}

#[test]
fn nothing_outside_the_root_can_be_opened() {
    let root = project();
    let session = Session::new(Source::new(None).with_root(root.join("sub")));
    for bad in ["../a.py", "/etc/passwd", "b.txt"] {
        session.open(bad);
        let snapshot = session.snapshot();
        assert!(snapshot.error.is_some(), "{bad}");
        assert_eq!(snapshot.file, None);
        assert!(!snapshot.loading);
    }
    let listing = session.list_dir(DirQuery { dir: "..".into() });
    assert!(listing.entries.is_err());
}

/// An action as the UI of a native app sends it, for the graph of any version.
fn request_of(action: UiAction) -> ActionRequest {
    ActionRequest {
        graph_version: 0,
        client: 0,
        action,
    }
}

/// `POST /action`.
fn act(action: UiAction) -> Request<Body> {
    post_json("/action", &request_of(action))
}

/// `POST /query`.
fn ask(query: UiQuery) -> Request<Body> {
    post_json("/query", &query)
}

fn post_json(path: &str, body: &impl serde::Serialize) -> Request<Body> {
    Request::builder()
        .method("POST")
        .uri(path)
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(serde_json::to_string(body).unwrap()))
        .unwrap()
}

#[tokio::test]
async fn the_web_lists_and_opens_files() {
    let session = Session::new(source("unused.py".into()).with_root(project()));
    session.wait_loaded();
    let router = web::router(session.clone());

    let query = DirQuery { dir: String::new() };
    let (status, _, body) = send(&router, ask(UiQuery::Dir(query.clone()))).await;
    assert_eq!(status, StatusCode::OK);
    let listing: Listing = serde_json::from_slice(&body).unwrap();
    let found: Vec<_> = listing
        .entries
        .unwrap()
        .into_iter()
        .map(|e| e.name)
        .collect();
    assert_eq!(found, ["sub", "a.py"]);

    let query = SearchQuery {
        request: 7,
        nodes_only: true,
    };
    let (status, _, body) = send(&router, ask(UiQuery::Search(query))).await;
    assert_eq!(status, StatusCode::OK);
    let answer: Search = serde_json::from_slice(&body).unwrap();
    assert_eq!(answer.query, query);
    assert_eq!(answer.found.unwrap().files, ["a.py", "sub/b.py"]);

    let open = UiAction::OpenFile {
        file: "sub/b.py".into(),
    };
    let snapshot = snapshot_of(send(&router, act(open)).await);
    assert_eq!(snapshot.file.as_deref(), Some("sub/b.py"));
    session.wait_loaded();
    assert_eq!(names(&session.snapshot()), ["compute"]);
}

#[tokio::test]
async fn the_root_is_only_changed_by_whom_it_is_allowed() {
    use plexure_cli::session::RootAccess;
    let root = project();
    let other = project();
    let session = Session::for_web(source(root.join("a.py")).with_root(&root));
    session.wait_loaded();
    let router = web::router(session.clone());
    let change = UiAction::ChangeRoot {
        root: other.display().to_string(),
    };
    let from = |host: &str| {
        let mut request = act(change.clone());
        request
            .headers_mut()
            .insert(header::HOST, host.parse().unwrap());
        request
    };
    let status = |request| async { send(&router, request).await.0 };
    assert!(!session.snapshot().can_change_root);
    assert_eq!(status(from("localhost:8080")).await, StatusCode::FORBIDDEN);

    session.set_root_access(RootAccess::Local);
    assert!(session.snapshot().can_change_root);
    for host in ["example.com", "192.168.1.2:8080", "localhost.example.com"] {
        assert_eq!(status(from(host)).await, StatusCode::FORBIDDEN, "{host}");
    }
    assert_eq!(session.snapshot().root, Some(root.display().to_string()));
    for host in ["127.0.0.1:80", "[::1]:8080"] {
        assert_eq!(status(from(host)).await, StatusCode::OK, "{host}");
    }
    let snapshot = session.snapshot();
    assert_eq!(snapshot.root, Some(other.display().to_string()));
    // The file stays, now outside the root.
    let full = root.join("a.py").display().to_string();
    assert_eq!(snapshot.file, Some(full.clone()));
    assert_eq!(snapshot.graph_file, Some(full));

    session.set_root_access(RootAccess::Anyone);
    assert_eq!(status(from("example.com")).await, StatusCode::OK);
}

#[tokio::test]
async fn jobs_are_only_saved_by_whom_may_change_the_root() {
    let root = project();
    let session = Session::for_web(source(root.join("a.py")).with_root(&root));
    session.wait_loaded();
    let router = web::router(session.clone());
    let job = plexure_core::Job {
        targets: vec!["compute".into()],
        ..Default::default()
    };
    let actions = [
        UiAction::SaveJob { job, freeze: None },
        UiAction::DeleteJob { id: 1 },
        UiAction::ConfirmExports { job: 1, paths: None },
        UiAction::DiscardExports { job: 1, paths: None },
    ];
    for action in actions {
        let mut request = act(action);
        request
            .headers_mut()
            .insert(header::HOST, "localhost:8080".parse().unwrap());
        assert_eq!(send(&router, request).await.0, StatusCode::FORBIDDEN);
    }
}

/// A node which keeps its results in the database.
const KEPT: &str = "
import plexure

@plexure.node(persist=True, version='2')
def kept() -> int:
    return 1
";

#[tokio::test]
async fn the_database_is_only_changed_by_whom_may_change_the_root() {
    use plexure_cli::results_db;
    use plexure_cli::session::RootAccess;
    use plexure_core::database::{self, DatabaseQuery, DatabaseReply, TableAction, TableChange};
    let dir = tempdir();
    let path = dir.join("a.py");
    std::fs::write(&path, KEPT).unwrap();
    let db = dir.join("results.sqlite3");
    // The table of an older version of the node.
    let mut old = plexure_core::GraphBuilder::new();
    let kept = old.add_node("kept", None, Vec::new(), "int").unwrap();
    old.nodes[kept.0].storage.persist = true;
    old.nodes[kept.0].storage.version = Some("1".into());
    let old = old.build().unwrap();
    drop(results_db::open(&old, &path, Some(&db), None).unwrap());
    let script = results_db::locate(&path, Some(&db), None).unwrap().script;
    let table = database::table_name(&script, "kept", "1");

    let session = Session::for_web(source(path).with_database(Some(db)).with_root(&dir));
    session.wait_loaded();
    let router = web::router(session.clone());
    let query = |change: bool| {
        UiQuery::Database(DatabaseQuery {
            change: change.then(|| TableChange {
                action: TableAction::Drop,
                table: table.clone(),
            }),
        })
    };
    let from = |host: &str, change: bool| {
        let mut request = ask(query(change));
        request
            .headers_mut()
            .insert(header::HOST, host.parse().unwrap());
        request
    };
    let reply = |(status, _, body): (StatusCode, Option<String>, Vec<u8>)| {
        assert_eq!(status, StatusCode::OK);
        serde_json::from_slice::<DatabaseReply>(&body).unwrap()
    };
    let listed = |reply: &DatabaseReply| {
        let inventory = reply.inventory.as_ref().unwrap();
        inventory.tables.iter().any(|t| t.name == table)
    };
    // Anybody may look.
    let looked = reply(send(&router, from("example.com", false)).await);
    assert!(listed(&looked) && !looked.inventory.as_ref().unwrap().may_change);
    assert_eq!(looked.outcome, None);
    let refused = reply(send(&router, from("localhost:8080", true)).await);
    let why = refused.outcome.clone().unwrap().unwrap_err();
    assert!(why.contains("root"), "{why}");
    assert!(listed(&refused));

    session.set_root_access(RootAccess::Local);
    for host in ["example.com", "localhost.example.com"] {
        let refused = reply(send(&router, from(host, true)).await);
        assert!(listed(&refused), "{host}");
        assert!(refused.outcome.unwrap().is_err(), "{host}");
    }
    let done = reply(send(&router, from("127.0.0.1:80", true)).await);
    let said = done.outcome.clone().unwrap().unwrap();
    assert!(said.contains("deleted"), "{said}");
    assert!(!listed(&done) && done.inventory.as_ref().unwrap().may_change);
    // What the file uses is not deleted, but cleared.
    let current = database::table_name(&script, "kept", "2");
    let clear = UiQuery::Database(DatabaseQuery {
        change: Some(TableChange {
            action: TableAction::Drop,
            table: current,
        }),
    });
    let mut request = ask(clear);
    request
        .headers_mut()
        .insert(header::HOST, "127.0.0.1".parse().unwrap());
    let refused = reply(send(&router, request).await);
    assert!(refused.outcome.unwrap().unwrap_err().contains("clear"));
}

#[test]
fn root_must_be_a_directory() {
    for sub in ["ui", "web"] {
        let out = Command::cargo_bin("plexure")
            .unwrap()
            .args([sub, "--root", "/does/not/exist"])
            .assert()
            .failure();
        assert!(String::from_utf8_lossy(&out.get_output().stderr).contains("not a directory"));
    }
}

#[tokio::test]
async fn images_are_answered_in_binary() {
    let session = session(&script(MATHS));
    let router = web::router(session.clone());
    // There is no image of this run, which is said the same way.
    let query = ImageQuery {
        run: 1_000,
        path: Vec::new(),
        index: 0,
        plot: None,
        overlay: false,
        file: None,
    };
    let (status, ctype, body) = send(&router, ask(UiQuery::Image(query.clone()))).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(ctype.unwrap(), "application/octet-stream");
    let (length, rest) = body.split_first_chunk::<4>().unwrap();
    let (header, values) = rest.split_at(u32::from_le_bytes(*length) as usize);
    let image = ImageData::from_parts(header, values.to_vec()).unwrap();
    assert_eq!(image.query, query);
    assert!(image.content.is_err());
}

#[tokio::test]
async fn paths_outside_the_root_are_not_listed_to_who_may_not_choose_it() {
    let root = project();
    let session = Session::for_web(source(root.join("a.py")).with_root(&root));
    session.wait_loaded();
    let router = web::router(session);
    let query = PathQuery {
        dir: "/".into(),
        hidden: false,
    };
    let (status, ctype, body) = send(&router, ask(UiQuery::Paths(query.clone()))).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(ctype.unwrap(), "application/json");
    let found: PathListing = serde_json::from_slice(&body).unwrap();
    assert_eq!(found.query, query);
    assert!(found.entries.is_err());
    assert!(found.top.is_some());
}

#[tokio::test]
async fn frames_are_gzipped_for_who_takes_that() {
    let session = session(&script(MATHS));
    let router = web::router(session);
    let query = InteractQuery {
        run: 1_000,
        path: Vec::new(),
        serial: 3,
        width: 4,
        height: 4,
        dpi_percent: 100,
        full: true,
        layout: Default::default(),
        aspect: Default::default(),
        events: Vec::new(),
        held: serde_json::Value::Null,
        context: ROOT_CONTEXT,
    };
    let frame = |gzip: bool| {
        let mut request = ask(UiQuery::Frame(query.clone()));
        if gzip {
            request
                .headers_mut()
                .insert(header::ACCEPT_ENCODING, "gzip".parse().unwrap());
        }
        request
    };
    let answer = |request: Request<Body>| async {
        let response = router.clone().oneshot(request).await.unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let encoding = response.headers().get(header::CONTENT_ENCODING).cloned();
        let body = response.into_body().collect().await.unwrap().to_bytes();
        (encoding, body.to_vec())
    };
    let (encoding, plain) = answer(frame(false)).await;
    assert!(encoding.is_none());
    let (encoding, packed) = answer(frame(true)).await;
    assert_eq!(encoding.unwrap(), "gzip");
    let mut unpacked = Vec::new();
    flate2::read::GzDecoder::new(&packed[..])
        .read_to_end(&mut unpacked)
        .unwrap();
    assert_eq!(unpacked, plain);
    let (length, rest) = plain.split_first_chunk::<4>().unwrap();
    let (header, values) = rest.split_at(u32::from_le_bytes(*length) as usize);
    let frame = FrameData::from_parts(header, values.to_vec()).unwrap();
    assert_eq!(frame.serial, 3);
    assert!(frame.content.is_err());
}

#[tokio::test]
async fn parts_of_structured_results_can_be_fetched() {
    let session = session(&script(MATHS));
    let (text, mismatch) = result(&session, "items");
    assert_eq!((text.as_str(), mismatch), ("[1, 2]", false));
    let snapshot = session.snapshot();
    let NodeState::Done { run, output, .. } = node(&snapshot, "items") else {
        panic!("{snapshot:#?}");
    };
    assert!(output.tree);
    let router = web::router(session.clone());
    let query = ValueQuery {
        run: *run,
        path: Vec::new(),
        offset: 0,
    };
    let (status, _, body) = send(&router, ask(UiQuery::Value(query.clone()))).await;
    assert_eq!(status, StatusCode::OK);
    let data: ValueData = serde_json::from_slice(&body).unwrap();
    let children: Vec<_> = data
        .page
        .unwrap()
        .children
        .into_iter()
        .map(|c| c.text)
        .collect();
    assert_eq!(children, ["1", "2"]);
}

#[tokio::test]
async fn what_a_node_displays_is_kept_and_fetched_while_debug_display_is_on() {
    let source = "
import plexure
from plexure import node

@node()
def work(n: int = 3) -> int:
    for i in range(n):
        plexure.display(i * 10, f'step {i}')
    plexure.display([1, 2], 'list')
    return n
";
    let session = session(&script(source));
    let snapshot = wait_until(&session, |s| finished(s, "work"));
    // Nothing is kept unless asked.
    assert!(snapshot.displays.is_empty());
    let main = scope(&snapshot, "Default").id;
    session.set_debug(main, "work", true).unwrap();
    let snapshot = wait_until(&session, |s| {
        s.displays.values().any(|d| d.shown.count == 4) && finished(s, "work")
    });
    let shown = snapshot.displays[&NodeId(0)].clone();
    assert_eq!(
        shown.shown.text,
        "step 0=0, step 1=10, step 2=20, list=[1, 2]"
    );
    assert_eq!(result(&session, "work"), ("3".into(), false));

    let router = web::router(session.clone());
    let fetch = |run: u64| {
        let query = ValueQuery {
            run,
            path: Vec::new(),
            offset: 0,
        };
        ask(UiQuery::Value(query.clone()))
    };
    let (status, _, body) = send(&router, fetch(shown.run)).await;
    assert_eq!(status, StatusCode::OK);
    let data: ValueData = serde_json::from_slice(&body).unwrap();
    let children = data.page.unwrap().children;
    let keys: Vec<_> = children
        .iter()
        .map(|c| (c.key.as_str(), c.text.as_str()))
        .collect();
    assert_eq!(
        keys,
        [
            ("step 0", "0"),
            ("step 1", "10"),
            ("step 2", "20"),
            ("list", "2 items")
        ]
    );

    // Another run displays more, which is asked for by another run.
    set(&session, "work.n", "5");
    let snapshot = wait_until(&session, |s| {
        s.displays
            .values()
            .any(|d| d.shown.count == 6 && d.of > shown.of)
    });
    let next = snapshot.displays[&NodeId(0)].clone();
    assert_ne!(next.run, shown.run);
    let (_, _, body) = send(&router, fetch(next.run)).await;
    let data: ValueData = serde_json::from_slice(&body).unwrap();
    assert_eq!(data.page.unwrap().children.len(), 6);
    // What was asked for before is gone from the worker.
    let (_, _, body) = send(&router, fetch(shown.run)).await;
    let data: ValueData = serde_json::from_slice(&body).unwrap();
    assert!(data.page.is_err());

    // Without debug display what was displayed is dropped and nothing computes again.
    session.set_debug(main, "work", false).unwrap();
    let snapshot = wait_until(&session, |s| s.displays.is_empty());
    assert!(matches!(node(&snapshot, "work"), NodeState::Done { .. }));
    let (_, _, body) = send(&router, fetch(next.run)).await;
    let data: ValueData = serde_json::from_slice(&body).unwrap();
    assert!(data.page.is_err());
}

#[test]
fn debug_display_in_a_scope_holds_below_it_and_is_kept_with_the_file() {
    let code = "
import plexure
from plexure import node

@node()
def work(n: int = 3) -> int:
    plexure.display(n, 'n')
    return n
";
    let path = script(code);
    let database = path.with_file_name("results.sqlite3");
    let new_session = || {
        let session = Session::new(source(path.clone()).with_database(Some(database.clone())));
        session.wait_loaded();
        session
    };
    let session = new_session();
    let snapshot = wait_until(&session, |s| finished(s, "work"));
    let main = scope(&snapshot, "Default").id;
    let main_run = match node(&snapshot, "work") {
        NodeState::Done { run, .. } => *run,
        other => panic!("{other:?}"),
    };
    let tuning = session.create_scope(Some(main), "tuning").unwrap();
    let fine = session.create_scope(Some(tuning), "fine").unwrap();
    let sibling = session.create_scope(Some(main), "other").unwrap();
    session.set_debug(tuning, "work", true).unwrap();
    let snapshot = session.snapshot();
    assert!(scope(&snapshot, "Default/tuning").debug.contains("work"));
    assert!(scope(&snapshot, "Default/tuning/fine").debug.is_empty());
    assert!(scope(&snapshot, "Default/tuning/fine").debugged.contains("work"));
    assert!(scope(&snapshot, "Default").debugged.is_empty());
    let work = ["work".to_owned()];
    for id in [tuning, fine, sibling] {
        let context = plexure_core::ScopeTree::context(id);
        session.demand_in(0, context, work.clone().into(), Default::default());
    }
    let snapshot = wait_until(&session, |s| {
        let shows = |path: &str| scope(s, path).displays.values().any(|d| d.shown.count == 1);
        shows("Default/tuning") && shows("Default/tuning/fine")
    });
    // Below the scope, in it and where it is below that; not where it is not.
    assert!(scope(&snapshot, "Default").displays.is_empty());
    assert!(snapshot.displays.is_empty());
    assert!(scope(&snapshot, "Default/other").displays.is_empty());
    // The main scope kept its result, which did not run again.
    assert!(matches!(node(&snapshot, "work"), NodeState::Done { run, .. } if *run == main_run));
    // Scopes agreeing on the values and both debugging share the run.
    let of = |path: &str| scope(&snapshot, path).displays.values().next().unwrap().of;
    assert_eq!(of("Default/tuning"), of("Default/tuning/fine"));
    // Nothing of the sibling keeps displays: it uses the result of the main one.
    drop(session);

    // Kept with the scopes.
    let session = new_session();
    let snapshot = session.snapshot();
    assert!(scope(&snapshot, "Default/tuning").debug.contains("work"));
    assert!(scope(&snapshot, "Default/tuning/fine").debugged.contains("work"));
    let context = scope(&snapshot, "Default/tuning").context;
    session.demand_in(0, context, work.into(), Default::default());
    let snapshot = wait_until(&session, |s| {
        scope(s, "Default/tuning").displays.values().any(|d| d.shown.count == 1)
    });
    assert!(snapshot.displays.is_empty());
    // Off there, what it displayed goes with it, and nothing else does.
    session.set_debug(tuning, "work", false).unwrap();
    let snapshot = wait_until(&session, |s| scope(s, "Default/tuning").displays.is_empty());
    assert!(scope(&snapshot, "Default/tuning").debugged.is_empty());
}

#[test]
fn the_memory_of_plexure_and_its_worker_is_measured() {
    let root = defaulted();
    let session = Session::new(with_python_path(Source::new(None).with_root(&root)));
    let stats = session.stats();
    assert!(stats.app.unwrap() > 0);
    // Without a file there is no worker.
    assert_eq!((stats.python, stats.vram), (None, None));

    session.open("a.py");
    session.wait_loaded();
    assert!(session.snapshot().error.is_none());
    assert!(session.stats().python.unwrap() > 1 << 20);
}

#[test]
fn agent_setup_installs_the_documentation_as_a_skill() {
    let dir = tempdir();
    let setup = |args: &[&str]| {
        let mut command = Command::cargo_bin("plexure").unwrap();
        command
            .current_dir(&dir)
            .args(["agent", "setup"])
            .args(args);
        command.output().unwrap()
    };
    for (agent, path) in [
        ("claude", ".claude/skills/plexure/SKILL.md"),
        ("pi", ".pi/skills/plexure/SKILL.md"),
    ] {
        let out = setup(&[agent]);
        assert!(out.status.success(), "{out:?}");
        assert!(String::from_utf8_lossy(&out.stdout).contains("SKILL.md"));
        let skill = std::fs::read_to_string(dir.join(path)).unwrap();
        assert!(skill.starts_with("---\nname: plexure\n"));
        assert!(skill.ends_with(plexure_ui::GUIDE));
    }
    let other = tempdir();
    let out = setup(&["pi", "--dir", other.to_str().unwrap()]);
    assert!(out.status.success(), "{out:?}");
    assert!(other.join(".pi/skills/plexure/SKILL.md").is_file());
    assert!(!setup(&["unknown"]).status.success());
    std::fs::remove_dir_all(dir).unwrap();
    std::fs::remove_dir_all(other).unwrap();
}

#[test]
fn agent_update_writes_the_skills_of_a_project_again() {
    let dir = tempdir();
    let agent = |args: &[&str]| {
        let mut command = Command::cargo_bin("plexure").unwrap();
        command.current_dir(&dir).arg("agent").args(args);
        command.output().unwrap()
    };
    let claude = dir.join(".claude/skills/plexure/SKILL.md");
    let pi = dir.join(".pi/skills/plexure/SKILL.md");

    let out = agent(&["update"]);
    assert!(out.status.success(), "{out:?}");
    assert!(String::from_utf8_lossy(&out.stdout).contains("no Plexure skills"));
    assert!(!claude.exists() && !pi.exists());

    assert!(agent(&["setup", "claude"]).status.success());
    let current = std::fs::read_to_string(&claude).unwrap();
    // As an older version of Plexure may have written it.
    std::fs::write(&claude, current.replace(plexure_ui::GUIDE, "old")).unwrap();
    let out = agent(&["update"]);
    assert!(out.status.success(), "{out:?}");
    assert!(String::from_utf8_lossy(&out.stdout).starts_with("updated "));
    assert_eq!(std::fs::read_to_string(&claude).unwrap(), current);
    assert!(!pi.exists());

    std::fs::create_dir_all(pi.parent().unwrap()).unwrap();
    std::fs::write(&pi, "mine").unwrap();
    let out = agent(&["update"]);
    assert!(!out.status.success(), "{out:?}");
    assert!(String::from_utf8_lossy(&out.stderr).contains("--force"));
    assert!(String::from_utf8_lossy(&out.stdout).contains("already up to date"));
    assert_eq!(std::fs::read_to_string(&pi).unwrap(), "mine");
    let out = agent(&["update", "--force", "--dir", dir.to_str().unwrap()]);
    assert!(out.status.success(), "{out:?}");
    assert_eq!(std::fs::read_to_string(&pi).unwrap(), current);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn what_is_logged_is_kept_until_cleared() {
    let session = session(&script(
        "
import logging
import plexure

logging.warning('importing')

@plexure.node()
def compute() -> int:
    logging.getLogger('mine').debug('computing')
    return 1
",
    ));
    let start = Instant::now();
    while session.logs(0).entries.len() < 2 {
        assert!(start.elapsed() < Duration::from_secs(30), "no log");
        std::thread::sleep(Duration::from_millis(10));
    }
    let batch = session.logs(0);
    let records: Vec<_> = batch
        .entries
        .iter()
        .map(|e| (e.record.message.as_str(), e.record.node.as_deref()))
        .collect();
    assert_eq!(
        records,
        [("importing", None), ("computing", Some("compute"))]
    );
    assert_eq!(session.logs(1).entries.len(), 1);
    session.clear_logs();
    let cleared = session.logs(0);
    assert_eq!((cleared.first, cleared.entries.len()), (3, 0));
}

#[test]
fn without_browsers_the_server_computes_browser_nodes() {
    use plexure_core::PyodideMode;
    let path = script(
        "
import plexure

@plexure.node(browser=True)
def compute() -> int:
    return 7
",
    );
    let session = Session::for_web(source(path));
    session.wait_loaded();
    assert_eq!(session.snapshot().nodes[0], NodeState::Browser);
    session.set_pyodide(PyodideMode::Off);
    assert_eq!(result(&session, "compute").0, "7");
    session.set_pyodide(PyodideMode::Two);
    assert_eq!(session.snapshot().nodes[0], NodeState::Browser);
    assert_eq!(session.snapshot().pyodide, Some(PyodideMode::Two));
}

/// Two files with a node each, which says which process computes it.
fn two_files() -> PathBuf {
    let root = tempdir();
    for name in ["a", "b"] {
        let source = format!(
            "
import logging, os
import plexure

logging.warning('importing {name}')

@plexure.node()
def pid(x: int = 1) -> str:
    return f'{name} {{x}} {{os.getpid()}}'
"
        );
        std::fs::write(root.join(format!("{name}.py")), source).unwrap();
    }
    root
}

#[test]
fn sessions_of_other_files_are_kept_until_shut_down() {
    let root = two_files();
    let session = Session::new(source(root.join("a.py")).with_root(&root));
    session.wait_loaded();
    let first = result(&session, "pid").0;
    set(&session, "pid.x", "2");
    let a = result(&session, "pid").0;
    assert_ne!(a, first);
    let version = session.snapshot().graph_version;
    let logged = |session: &Session| -> Vec<String> {
        let entries = session.logs(0).entries;
        entries.into_iter().map(|e| e.record.message).collect()
    };

    session.open("b.py");
    session.wait_loaded();
    let b = result(&session, "pid").0;
    assert!(b.starts_with("b 1 "), "{b}");
    assert_eq!(logged(&session), ["importing b"]);
    let files = |session: &Session| -> Vec<String> {
        let sessions = session.snapshot().sessions;
        sessions.into_iter().map(|s| s.file).collect()
    };
    assert_eq!(files(&session), ["a.py", "b.py"]);
    let stats = session.stats();
    let memory: Vec<u64> = stats.sessions.iter().map(|s| s.python.unwrap()).collect();
    assert_eq!(memory.len(), 2);
    assert!(stats.python.unwrap() >= memory.iter().sum::<u64>() / 2);

    // As it was left, right away: nothing is imported or computed again.
    session.open("a.py");
    let snapshot = session.snapshot();
    assert!(!snapshot.loading);
    assert_eq!(snapshot.graph_file.as_deref(), Some("a.py"));
    assert_eq!(snapshot.graph_version, version);
    assert_eq!(result(&session, "pid").0, a);
    assert_eq!(logged(&session), ["importing a"]);

    // One which is not shown.
    session.shutdown("b.py");
    assert_eq!(files(&session), ["a.py"]);
    assert_eq!(session.snapshot().file.as_deref(), Some("a.py"));
    // The one shown: nothing is chosen any more.
    session.shutdown("a.py");
    let snapshot = session.snapshot();
    assert!(snapshot.sessions.is_empty());
    assert_eq!((snapshot.file, snapshot.graph_file), (None, None));
    assert!(snapshot.graph.is_empty());

    // Anew, with the values it had.
    session.open("a.py");
    session.wait_loaded();
    let again = result(&session, "pid").0;
    assert!(again.starts_with("a 2 "), "{again}");
    assert_ne!(again, a);
}

#[test]
fn a_file_without_nodes_gets_no_session() {
    let root = two_files();
    let empty = root.join("empty.py");
    std::fs::write(&empty, "x = 1").unwrap();
    let session = Session::new(source(root.join("a.py")).with_root(&root));
    session.wait_loaded();
    session.open("empty.py");
    session.wait_loaded();
    let files =
        |s: &Snapshot| -> Vec<String> { s.sessions.iter().map(|s| s.file.clone()).collect() };
    let snapshot = session.snapshot();
    assert_eq!(snapshot.error, None);
    assert_eq!(snapshot.graph_file.as_deref(), Some("empty.py"));
    assert!(snapshot.graph.is_empty());
    assert_eq!(files(&snapshot), ["a.py"]);

    // Choosing it again imports it anew.
    std::fs::copy(root.join("b.py"), &empty).unwrap();
    session.open("empty.py");
    session.wait_loaded();
    assert_eq!(files(&session.snapshot()), ["a.py", "empty.py"]);

    // So does a reload which leaves no nodes.
    std::fs::write(&empty, "x = 1").unwrap();
    session.reload();
    session.wait_loaded();
    let snapshot = session.snapshot();
    assert!(snapshot.graph.is_empty());
    assert_eq!(files(&snapshot), ["a.py"]);
}

#[test]
fn a_file_that_fails_to_import_leaves_the_others_kept() {
    let root = two_files();
    std::fs::write(root.join("bad.py"), "raise ValueError('no')").unwrap();
    let session = Session::new(source(root.join("a.py")).with_root(&root));
    session.wait_loaded();
    let a = result(&session, "pid").0;
    session.open("bad.py");
    session.wait_loaded();
    let snapshot = session.snapshot();
    assert!(snapshot.error.is_some());
    assert_eq!(snapshot.graph_file.as_deref(), Some("a.py"));
    assert_eq!(snapshot.sessions.len(), 1);
    // Back to the one still shown.
    session.open("a.py");
    let snapshot = session.snapshot();
    assert_eq!((snapshot.error, snapshot.loading), (None, false));
    assert_eq!(result(&session, "pid").0, a);
}

#[test]
fn cached_results_are_used_until_recomputed_or_cleared() {
    let session = session(&script(
        "import itertools\n\
         from plexure import node, bind\n\
         calls = itertools.count()\n\
         @node(cache=True)\n\
         def count(x: int) -> str:\n    return f'{x} {next(calls)}'\n\
         @node()\n@bind(value=count)\n\
         def after(value: str) -> str:\n    return value\n",
    ));
    let shows = |expected: &str| {
        wait_until(
            &session,
            |s| matches!(node(s, "after"), NodeState::Done { output, .. } if output.text == expected),
        )
    };
    let origin = || match node(&session.snapshot(), "count") {
        NodeState::Done { origin, .. } => *origin,
        other => panic!("{other:?}"),
    };
    set(&session, "count.x", "1");
    shows("1 0");
    set(&session, "count.x", "2");
    shows("2 1");
    set(&session, "count.x", "1");
    // The object is still in the worker for what depends on it.
    shows("1 0");
    assert_eq!(origin(), Origin::Cache);
    let action = || NodeAction {
        graph_version: session.snapshot().graph_version,
        node: NodeId(0),
    };
    // Of another graph than shown: ignored.
    session.recompute(NodeAction {
        graph_version: 0,
        ..action()
    });
    assert_eq!(origin(), Origin::Cache);
    session.recompute(action());
    shows("1 2");
    assert_eq!(origin(), Origin::Computed);
    session.clear_results(action());
    set(&session, "count.x", "2");
    shows("2 3");
}

#[test]
fn actions_are_applied_unless_they_are_for_another_graph() {
    let session = session(&script(
        "import itertools\n\
         from plexure import node\n\
         calls = itertools.count()\n\
         @node(cache=True)\n\
         def count(x: int) -> str:\n    return f'{x} {next(calls)}'\n",
    ));
    let shows = |expected: &str| {
        wait_until(
            &session,
            |s| matches!(node(s, "count"), NodeState::Done { output, .. } if output.text == expected),
        )
    };
    let apply = |graph_version, action| {
        session.apply(ActionRequest {
            graph_version,
            client: 0,
            action,
        });
    };
    let graph_version = session.snapshot().graph_version;
    let key = key(&session.snapshot(), "count.x");
    apply(
        graph_version,
        UiAction::SetParameter {
            key,
            text: Some("1".into()),
            context: ROOT_CONTEXT,
        },
    );
    shows("1 0");
    // Of another graph than shown: ignored.
    apply(
        0,
        UiAction::Recompute {
            node: NodeId(0),
            context: ROOT_CONTEXT,
        },
    );
    apply(0, UiAction::ClearResults { node: NodeId(0) });
    assert!(matches!(
        node(&session.snapshot(), "count"),
        NodeState::Done {
            origin: Origin::Computed,
            ..
        }
    ));
    apply(
        graph_version,
        UiAction::Recompute {
            node: NodeId(0),
            context: ROOT_CONTEXT,
        },
    );
    shows("1 1");
}

#[test]
fn queries_are_answered_like_the_methods_do() {
    let session = session(&script(MATHS));
    let (text, _) = result(&session, "items");
    assert_eq!(text, "[1, 2]");
    let snapshot = session.snapshot();
    let NodeState::Done { run, .. } = node(&snapshot, "items") else {
        panic!("{snapshot:#?}");
    };
    let ask = |query: UiQuery| {
        let (sender, receiver) = std::sync::mpsc::channel();
        session.query(query, false, move |reply| {
            sender.send(reply).unwrap();
        });
        receiver.recv_timeout(Duration::from_secs(20)).unwrap()
    };
    let query = ValueQuery {
        run: *run,
        path: Vec::new(),
        offset: 0,
    };
    let (sender, receiver) = std::sync::mpsc::channel();
    session.value(query.clone(), move |value| sender.send(value).unwrap());
    let expected = receiver.recv_timeout(Duration::from_secs(20)).unwrap();
    assert_eq!(ask(UiQuery::Value(query)), UiReply::Value(expected));

    // There is no data frame of this run, which is said the same way.
    let query = PageQuery {
        run: 1_000,
        path: Vec::new(),
        stored: None,
        sort: None,
        offset: 0,
        limit: 10,
        mark: None,
    };
    let (sender, receiver) = std::sync::mpsc::channel();
    session.page(query.clone(), move |page| sender.send(page).unwrap());
    let expected = receiver.recv_timeout(Duration::from_secs(20)).unwrap();
    assert!(expected.rows.is_err());
    assert_eq!(ask(UiQuery::Page(query)), UiReply::Page(expected));

    let UiReply::Dir(listing) = ask(UiQuery::Dir(DirQuery { dir: String::new() })) else {
        panic!("not a listing");
    };
    assert!(listing.entries.is_ok());
}

#[test]
fn metadata_is_saved_apart_from_changes_which_survive_the_session() {
    use plexure_core::annotations::{AnnotateRequest, Edit, NodeAnnotations};
    use plexure_core::{Change, Shape};

    let path = script(
        "import dataclasses\nimport numpy\n\
         from plexure import Parameter, Rectangle, bind, image, metadata, node, query\n\
         frame = Parameter[int]('frame', default=0)\n\
         @metadata(keys=[frame], many=True)\n@dataclasses.dataclass\n\
         class Box:\n    where: Rectangle\n    note: str = ''\n\
         \x20   def __str__(self) -> str:\n        return f'Box<{self.note}>'\n\
         @node()\n@image('HxW', annotate=Box)\n@bind(frame=frame)\n\
         def picture(frame: int) -> numpy.ndarray:\n    return numpy.zeros((4, 5))\n\
         @node()\n@bind(boxes=query(Box))\n\
         def count(boxes: list[Box]) -> str:\n\
         \x20   return ' '.join(f'{b.where.x}:{b.note}' for b in boxes) + '.'\n",
    );
    let database = path.with_file_name("results.sqlite3");
    let start = || {
        let source = source(path.clone()).with_database(Some(database.clone()));
        let session = Session::new(source);
        session.wait_loaded();
        session
    };
    let view =
        |snapshot: &Snapshot| -> NodeAnnotations { snapshot.annotations[&NodeId(0)].clone() };
    let counted = |session: &Session, text: &str| {
        let ends = |s: &Snapshot| matches!(node(s, "count"), NodeState::Done { output, .. } if output.text == text);
        wait_until(session, ends)
    };
    let edit = |session: &Session, change: Change| {
        let snapshot = session.snapshot();
        let at = view(&snapshot).at.unwrap_or_default();
        let edit = Edit {
            node: NodeId(0),
            at,
            change,
        };
        session.annotate(AnnotateRequest {
            graph_version: snapshot.graph_version,
            edit,
        });
    };
    let add = |x: f64, note: &str| Change::Add {
        layer: 0,
        index: None,
        shape: Some(Shape::Rectangle {
            x,
            y: 1.0,
            w: 2.0,
            h: 2.0,
            label: None,
            color: None,
        }),
        values: vec![note.into()],
    };

    let first = start();
    counted(&first, ".");
    assert_eq!(view(&first.snapshot()).unsaved, [0]);
    edit(&first, add(1.0, "a"));
    let snapshot = wait_until(&first, |s| view(s).layers[0].len() == 1);
    assert_eq!(view(&snapshot).unsaved, [1]);
    assert!(view(&snapshot).layers[0][0].unsaved());
    // What `str()` of the model says is told by the worker.
    let snapshot = wait_until(&first, |s| view(s).layers[0][0].text.is_some());
    assert_eq!(view(&snapshot).layers[0][0].text.as_deref(), Some("Box<a>"));
    // Nothing is given to nodes before it is saved.
    std::thread::sleep(Duration::from_millis(300));
    counted(&first, ".");
    drop(first);

    // After a restart the change is still there, not saved.
    let second = start();
    let snapshot = wait_until(&second, |s| s.annotations.contains_key(&NodeId(0)));
    assert_eq!(view(&snapshot).layers[0].len(), 1);
    assert_eq!(view(&snapshot).unsaved, [1]);
    counted(&second, ".");
    edit(&second, Change::Save);
    counted(&second, "1.0:a.");
    let snapshot = second.snapshot();
    assert_eq!(view(&snapshot).unsaved, [0]);
    let id = view(&snapshot).layers[0][0].id;
    assert!(id > 0);

    // A change of a saved one is kept apart too, and dropped.
    let shape = Some(Shape::Rectangle {
        x: 3.0,
        y: 1.0,
        w: 2.0,
        h: 2.0,
        label: None,
        color: None,
    });
    let update = Change::Update {
        layer: 0,
        id,
        shape,
        values: vec!["b".into()],
    };
    edit(&second, update);
    wait_until(&second, |s| view(s).unsaved == [1]);
    counted(&second, "1.0:a.");
    edit(&second, Change::Revert);
    wait_until(&second, |s| view(s).unsaved == [0]);
    assert_eq!(view(&second.snapshot()).layers[0][0].values, ["a"]);

    // Other values of the frame have other records.
    set(&second, "frame", "1");
    counted(&second, ".");
    set(&second, "frame", "0");
    counted(&second, "1.0:a.");
    edit(&second, Change::Remove { layer: 0, id });
    wait_until(&second, |s| view(s).unsaved == [1]);
    counted(&second, "1.0:a.");
    edit(&second, Change::Save);
    counted(&second, ".");
    assert!(view(&second.snapshot()).layers[0].is_empty());
}

#[test]
fn queries_give_the_stored_results_as_a_data_frame() {
    let path = script(
        "import polars as pl\nfrom plexure import bind, node, query\n\
         @node(persist=True, version='1')\n\
         def experiment(a: int = 1, flag: bool = True) -> float:\n\
         \x20   return float('inf') if a > 1 else a / 2\n\
         @node()\n@bind(all=query(experiment))\n\
         def summary(all: pl.DataFrame) -> str:\n\
         \x20   types = ' '.join(str(t) for t in all.dtypes)\n\
         \x20   return f'{all.columns} {types} {all.rows()}'\n",
    );
    let source = source(path.clone()).with_database(Some(path.with_file_name("r.sqlite3")));
    let session = Session::new(source);
    session.wait_loaded();
    // What `summary` says once it ends like this.
    let summary = |end: &str| {
        let ends = |s: &Snapshot| matches!(node(s, "summary"), NodeState::Done { output, .. } if output.text.ends_with(end));
        let snapshot = wait_until(&session, ends);
        let NodeState::Done { output, .. } = node(&snapshot, "summary") else {
            unreachable!();
        };
        (output.text.clone(), snapshot)
    };
    let (text, _) = summary("[(1, True, 0.5)]");
    assert_eq!(
        text,
        "['a', 'flag', 'result'] Int64 Boolean Float64 [(1, True, 0.5)]"
    );

    set(&session, "experiment.a", "2");
    let (_, second) = summary("[(1, True, 0.5), (2, True, inf)]");
    // The stored results are there to be seen.
    let stored = &second.storing.tables[&NodeId(0)];
    assert_eq!(stored.info.as_ref().unwrap().rows, 2);

    session.clear_results(NodeAction {
        graph_version: second.graph_version,
        node: NodeId(0),
    });
    let (text, _) = summary("[]");
    assert!(text.contains("Int64 Boolean Float64"), "{text}");
}

#[test]
fn what_an_override_computed_is_stored_for_the_root_too() {
    let path = script(
        "import itertools\n\
         from plexure import Parameter, bind, node, override\n\
         calls = itertools.count()\n\
         method = Parameter[str]('method')\n\
         @node(persist=True, version='1')\n@bind(method=method)\n\
         def solve(method: str, n: int) -> str:\n    return f'{method} {n} {next(calls)}'\n\
         @node()\n@bind(exact=override(solve, method='exact'), fast=solve)\n\
         def compare(exact: str, fast: str) -> str:\n    return f'{exact} | {fast}'\n",
    );
    let database = path.with_file_name("results.sqlite3");
    let start = || {
        let source = source(path.clone()).with_database(Some(database.clone()));
        let session = Session::new(source);
        session.wait_loaded();
        session
    };
    let origin = |session: &Session, name: &str| {
        let snapshot = wait_until(session, |s| finished(s, name));
        match node(&snapshot, name) {
            NodeState::Done { output, origin, .. } => (output.text.clone(), *origin),
            other => panic!("{other:?}"),
        }
    };
    let first = start();
    set(&first, "method", "fast");
    set(&first, "solve.n", "1");
    let (compared, _) = origin(&first, "compare");
    let (exact, fast) = compared.split_once(" | ").unwrap();
    assert!(
        exact.starts_with("exact 1 ") && fast.starts_with("fast 1 "),
        "{compared}"
    );
    drop(first);

    // What the override computed is the root's for the same values.
    let second = start();
    set(&second, "method", "exact");
    set(&second, "solve.n", "1");
    assert_eq!(
        origin(&second, "solve"),
        (exact.to_owned(), Origin::Database)
    );
}

#[test]
fn results_of_db_nodes_survive_the_session() {
    let path = script(
        "import itertools\n\
         from plexure import node, bind\n\
         calls = itertools.count()\n\
         @node(persist=True, version='1')\n\
         def count(x: int) -> str:\n    return f'{x} {next(calls)}'\n\
         @node(persist=True, version='1')\n@bind(value=count)\n\
         def length(value: str) -> float:\n    return len(value)\n\
         @node(persist=True, version='1')\n\
         def constant() -> bool:\n    return True\n\
         @node(persist=True, version='1')\n\
         def wrong() -> int:\n    return 'no'\n\
         @node(persist=True, version='1')\n\
         def unsupported() -> set:\n    return set()\n",
    );
    let database = path.with_file_name("results.sqlite3");
    let start = || {
        let source = source(path.clone()).with_database(Some(database.clone()));
        let session = Session::new(source);
        session.wait_loaded();
        session
    };
    let origin = |session: &Session, name: &str| {
        let snapshot = wait_until(session, |s| finished(s, name));
        match node(&snapshot, name) {
            NodeState::Done { output, origin, .. } => (output.text.clone(), *origin),
            other => panic!("{other:?}"),
        }
    };

    let first = start();
    set(&first, "count.x", "1");
    assert_eq!(origin(&first, "count"), ("1 0".into(), Origin::Computed));
    assert_eq!(origin(&first, "length"), ("3".into(), Origin::Computed));
    assert_eq!(origin(&first, "constant").1, Origin::Computed);
    origin(&first, "wrong");
    let snapshot = first.snapshot();
    assert_eq!(
        snapshot.storing.database,
        Some(database.display().to_string())
    );
    let said = |map: &std::collections::BTreeMap<NodeId, String>, id| {
        map.get(&NodeId(id)).cloned().unwrap_or_default()
    };
    assert!(said(&snapshot.storing.warnings, 3).contains("annotation"));
    assert!(said(&snapshot.storing.disabled, 4).contains("`set`"));
    assert_eq!(snapshot.storing.disabled.len(), 1);
    drop(first);

    // Without calling anything; a float stays one.
    let second = start();
    assert_eq!(
        origin(&second, "constant"),
        ("True".into(), Origin::Database)
    );
    set(&second, "count.x", "01");
    assert_eq!(origin(&second, "count"), ("1 0".into(), Origin::Database));
    assert_eq!(origin(&second, "length"), ("3.0".into(), Origin::Database));
    // What it had is there for what runs next.
    second.recompute(NodeAction {
        graph_version: second.snapshot().graph_version,
        node: NodeId(1),
    });
    let snapshot = wait_until(&second, |s| {
        matches!(
            node(s, "length"),
            NodeState::Done {
                origin: Origin::Computed,
                ..
            }
        )
    });
    assert!(snapshot.running.is_empty());
    // Also after a reload.
    second.reload();
    second.wait_loaded();
    assert_eq!(origin(&second, "count").1, Origin::Database);
}

#[test]
fn clearing_a_node_whose_table_no_longer_fits_starts_a_new_one() {
    let source_of = |inputs: &str| {
        format!(
            "import itertools\n\
             from plexure import node\n\
             calls = itertools.count()\n\
             @node(persist=True, version='1')\n\
             def total({inputs}) -> str:\n    return f'{{locals()}} call {{next(calls)}}'\n"
        )
    };
    let path = script(&source_of("x: int = 1"));
    let database = path.with_file_name("results.sqlite3");
    let start = || {
        let source = source(path.clone()).with_database(Some(database.clone()));
        let session = Session::new(source);
        session.wait_loaded();
        session
    };
    let origin = |session: &Session| {
        let snapshot = wait_until(session, |s| finished(s, "total"));
        match node(&snapshot, "total") {
            NodeState::Done { output, origin, .. } => (output.text.clone(), *origin),
            other => panic!("{other:?}"),
        }
    };
    let first = start();
    assert_eq!(origin(&first).1, Origin::Computed);
    drop(first);

    // Another input: the table has other columns.
    std::fs::write(&path, source_of("x: int = 1, y: int = 2")).unwrap();
    let second = start();
    assert_eq!(origin(&second).1, Origin::Computed);
    let snapshot = second.snapshot();
    let why = &snapshot.storing.disabled[&NodeId(0)];
    assert!(why.contains("or clear its stored results"), "{why}");
    assert_eq!(snapshot.storing.resettable, [(NodeId(0), 1)].into());
    second.clear_results(NodeAction {
        graph_version: snapshot.graph_version,
        node: NodeId(0),
    });
    // Computed again, and stored.
    let snapshot = wait_until(&second, |s| {
        s.storing
            .tables
            .get(&NodeId(0))
            .is_some_and(|t| t.info.as_ref().is_ok_and(|i| i.rows == 1))
    });
    assert!(snapshot.storing.disabled.is_empty() && snapshot.storing.resettable.is_empty());
    let (text, _) = origin(&second);
    assert!(text.ends_with("call 1"), "{text}");
    drop(second);

    let third = start();
    assert_eq!(origin(&third), (text, Origin::Database));
}

#[test]
fn results_of_conditional_bindings_are_kept_by_the_choice() {
    let path = script(
        "import itertools\n\
         from typing import Literal\n\
         from plexure import Parameter, bind, conditional, node\n\
         calls = itertools.count()\n\
         method = Parameter[Literal['quick', 'exact']]('method', default='quick')\n\
         quick_n = Parameter[int]('quick_n', default=1)\n\
         exact_n = Parameter[int]('exact_n', default=100)\n\
         @node()\n@bind(n=quick_n)\n\
         def quick(n: int) -> int:\n    return n\n\
         @node()\n@bind(n=exact_n)\n\
         def exact(n: int) -> int:\n    return n * 2\n\
         @node(persist=True, version='1')\n\
         @bind(v=conditional({'quick': quick, 'exact': exact}, method))\n\
         def total(v: int) -> str:\n    return f'{v} call {next(calls)}'\n",
    );
    let database = path.with_file_name("results.sqlite3");
    let start = || {
        let source = source(path.clone()).with_database(Some(database.clone()));
        let session = Session::new(source);
        session.wait_loaded();
        session
    };
    let origin = |session: &Session| {
        let snapshot = wait_until(session, |s| finished(s, "total"));
        match node(&snapshot, "total") {
            NodeState::Done { output, origin, .. } => (output.text.clone(), *origin),
            other => panic!("{other:?}"),
        }
    };

    let first = start();
    // Stored, though which parameters count depends on the choice.
    assert_eq!(first.snapshot().storing.disabled.len(), 0);
    assert_eq!(origin(&first), ("1 call 0".into(), Origin::Computed));
    set(&first, "method", "exact");
    assert_eq!(origin(&first), ("200 call 1".into(), Origin::Computed));
    // What the other branch has does not make a new result, a change of what
    // counts does.
    set(&first, "quick_n", "5");
    wait_until(&first, |s| s.running.is_empty());
    assert_eq!(origin(&first), ("200 call 1".into(), Origin::Computed));
    set(&first, "method", "quick");
    assert_eq!(origin(&first), ("5 call 2".into(), Origin::Computed));
    set(&first, "quick_n", "1");
    assert_eq!(origin(&first), ("1 call 0".into(), Origin::Database));
    drop(first);

    let second = start();
    assert_eq!(origin(&second), ("1 call 0".into(), Origin::Database));
    set(&second, "method", "exact");
    assert_eq!(origin(&second), ("200 call 1".into(), Origin::Database));
    set(&second, "quick_n", "5");
    set(&second, "method", "quick");
    assert_eq!(origin(&second), ("5 call 2".into(), Origin::Database));
    // Nothing needed the branch which was not in use.
    assert_eq!(*node(&second.snapshot(), "exact"), NodeState::Idle);
}

#[test]
fn other_results_of_db_nodes_survive_the_session() {
    // Structured values need no libraries.
    let path = script(
        "import enum, itertools\n\
         from plexure import node\n\
         calls = itertools.count()\n\
         class Colour(enum.Enum):\n    RED = 1\n\
         @node(persist=True, version='1')\n\
         def kept() -> dict:\n    return {'call': next(calls), 'is': (Colour.RED, 1.5)}\n\
         @node(persist='inline', version='1')\n\
         def inline() -> list:\n    return [next(calls), (1,)]\n\
         @node(persist=True, version='1')\n\
         def odd() -> list:\n    return [{1}]\n",
    );
    let data = path.with_file_name("data");
    let database = path.with_file_name("results.sqlite3");
    let start = || {
        let source = source(path.clone())
            .with_database(Some(database.clone()))
            .with_data_storage(Some(data.clone()));
        let session = Session::new(source);
        session.wait_loaded();
        session
    };
    let shown = |session: &Session, name: &str| {
        let snapshot = wait_until(session, |s| finished(s, name));
        match node(&snapshot, name) {
            NodeState::Done { output, origin, .. } => (output.text.clone(), *origin),
            other => panic!("{other:?}"),
        }
    };
    let files = || {
        let mut found = Vec::new();
        let mut todo = vec![data.clone()];
        while let Some(dir) = todo.pop() {
            for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
                match entry.path() {
                    path if path.is_dir() => todo.push(path),
                    path => found.push(path),
                }
            }
        }
        found
    };

    let first = start();
    let kept = shown(&first, "kept");
    let inline = shown(&first, "inline");
    assert_eq!((kept.1, inline.1), (Origin::Computed, Origin::Computed));
    shown(&first, "odd");
    let snapshot = first.snapshot();
    assert_eq!(
        snapshot.storing.data_storage,
        Some(data.display().to_string())
    );
    let why = &snapshot.storing.warnings[&NodeId(2)];
    assert!(
        why.starts_with("not stored: ") && why.contains("set"),
        "{why}"
    );
    assert_eq!(snapshot.storing.warnings.len(), 1, "{snapshot:#?}");
    // Only the one which is not in the database has a file.
    assert_eq!(files().len(), 1);
    drop(first);

    let second = start();
    assert_eq!(shown(&second, "kept"), (kept.0.clone(), Origin::Database));
    assert_eq!(shown(&second, "inline"), (inline.0, Origin::Database));
    let action = || NodeAction {
        graph_version: second.snapshot().graph_version,
        node: NodeId(0),
    };
    // Computed again: the file is replaced.
    let old = files();
    second.recompute(action());
    wait_until(&second, |s| {
        matches!(
            node(s, "kept"),
            NodeState::Done {
                origin: Origin::Computed,
                ..
            }
        )
    });
    assert_eq!(files().len(), 1);
    assert_ne!(files(), old);
    drop(second);

    // A file which is gone: computed after all.
    std::fs::remove_file(&files()[0]).unwrap();
    let third = start();
    assert_eq!(shown(&third, "inline").1, Origin::Database);
    let snapshot = wait_until(&third, |s| {
        matches!(
            node(s, "kept"),
            NodeState::Done {
                origin: Origin::Computed,
                ..
            }
        )
    });
    let why = &snapshot.storing.warnings[&NodeId(0)];
    assert!(why.starts_with("cannot load the stored result: "), "{why}");
    assert_eq!(files().len(), 1);
    third.clear_results(NodeAction {
        graph_version: third.snapshot().graph_version,
        node: NodeId(0),
    });
    wait_until(&third, |_| files().is_empty());
}

#[test]
fn arrays_frames_and_images_survive_the_session() {
    let path = script(
        "import numpy as np\n\
         import polars as pl\n\
         import PIL.Image\n\
         from plexure import node, image\n\
         @node(persist=True, version='1')\n\
         def array() -> np.ndarray:\n    return np.arange(3)\n\
         @node(persist='inline', version='1')\n\
         def inline() -> np.ndarray:\n    return np.arange(4)\n\
         @node(persist='compress', version='1')\n@image(dims='HxW')\n\
         def shown() -> np.ndarray:\n    return np.zeros((2, 3), dtype='uint8')\n\
         @node(persist=True, version='1')\n\
         def picture() -> PIL.Image.Image:\n    return PIL.Image.new('RGB', (4, 2))\n\
         @node(persist=True, version='1')\n\
         def frame() -> pl.DataFrame:\n    return pl.DataFrame({'a': [1, 2]})\n",
    );
    let source = || {
        source(path.clone())
            .with_database(Some(path.with_file_name("results.sqlite3")))
            .with_data_storage(Some(path.with_file_name("data")))
    };
    let first = Session::new(source());
    first.wait_loaded();
    // Without the libraries there is nothing to test; the nix check has them.
    if first
        .snapshot()
        .error
        .is_some_and(|e| e.contains("ModuleNotFoundError"))
    {
        return;
    }
    let names = ["array", "inline", "shown", "picture", "frame"];
    let done = |session: &Session, name: &str, origin: Origin| {
        let snapshot = wait_until(session, |s| finished(s, name));
        match node(&snapshot, name) {
            NodeState::Done {
                output,
                origin: from,
                ..
            } => {
                assert_eq!(*from, origin, "{name}: {:?}", snapshot.storing);
                output.clone()
            }
            other => panic!("{name}: {other:?}"),
        }
    };
    let computed = names.map(|name| done(&first, name, Origin::Computed));
    assert!(
        first.snapshot().storing.warnings.is_empty(),
        "{:?}",
        first.snapshot().storing
    );
    drop(first);

    let second = Session::new(source());
    second.wait_loaded();
    for (name, before) in names.iter().zip(computed) {
        let mut after = done(&second, name, Origin::Database);
        // The class of a loaded picture is the plain one.
        after.ty = before.ty.clone();
        assert_eq!(after, before, "{name}");
    }
}

const PARAMETERS: &str = "
from plexure import Parameter, bind, node

mode = Parameter[float]('mode', choices={'Half': 0.5, 'Double': 2.0}, default=2.0)

@node()
def size(n: int = 10) -> int:
    return n

@node(cache=True)
@bind(n=size)
def threshold(n: int) -> Parameter[int]:
    return Parameter[int](min=0, max=n, step=1, default=n // 2)

@node()
@bind(t=threshold, factor=mode)
def select(t: int, factor: float) -> str:
    return f'{t * factor}'

@node()
def wrong() -> Parameter[int]:
    return Parameter[float]()
";

#[test]
fn nodes_say_what_their_parameters_are_like() {
    let session = session(&script(PARAMETERS));
    assert_eq!(session.snapshot().error, None);
    assert_eq!(result(&session, "select"), ("10.0".into(), false));

    set(&session, "mode", "Half");
    wait_until(
        &session,
        |s| matches!(node(s, "select"), NodeState::Done { output, .. } if output.text == "2.5"),
    );

    // The value stays within what the node says.
    set(&session, "threshold", "8");
    wait_until(
        &session,
        |s| matches!(node(s, "select"), NodeState::Done { output, .. } if output.text == "4.0"),
    );
    // What the node no longer allows gives way to its default.
    set(&session, "size.n", "6");
    let snapshot = wait_until(
        &session,
        |s| matches!(node(s, "select"), NodeState::Done { output, .. } if output.text == "1.5"),
    );
    let at = key(&snapshot, "threshold");
    let param = |s: &Snapshot| s.params.iter().find(|p| p.key == at).unwrap().state.clone();
    assert_eq!(param(&snapshot).text.as_deref(), Some("3"), "{snapshot:#?}");
    // Which it keeps, whatever the node computes later.
    set(&session, "size.n", "10");
    let snapshot = wait_until(&session, |s| finished(s, "threshold"));
    assert_eq!(param(&snapshot).text.as_deref(), Some("3"));

    let snapshot = wait_until(&session, |s| finished(s, "wrong"));
    let NodeState::Failed { failure } = node(&snapshot, "wrong") else {
        panic!("{snapshot:#?}");
    };
    assert!(
        failure.message.contains("returned Parameter[float]"),
        "{failure:?}"
    );
}

const VIDEO: &str = r#"
import plexure
from plexure.ext import gstreamer

@plexure.node()
@gstreamer.pipeline()
def video() -> str:
    return "videotestsrc is-live=true ! fakesink sync=true"
"#;

const AUDIO: &str = r#"
import plexure
from plexure.ext import gstreamer

@plexure.node()
@gstreamer.pipeline()
def audio() -> str:
    return "audiotestsrc is-live=true ! fakesink sync=true"
"#;

use plexure_gstreamer::model::{
    PipelineAction, PipelineControl, PipelineState, PipelineSummary, RunningPipeline,
};

fn has_gstreamer() -> bool {
    let python = std::process::Command::new("python3")
        .args(["-c", "import gi; gi.require_version('Gst', '1.0')"])
        .output();
    python.is_ok_and(|o| o.status.success())
}

/// The pipelines of all files, after doing `control`.
fn listed(session: &Session, control: Option<(String, PipelineControl)>) -> Vec<RunningPipeline> {
    let (sender, receiver) = std::sync::mpsc::channel();
    let query = plexure_core::PluginAllQuery {
        plugin: "gstreamer".into(),
        op: "pipelines".into(),
        payload: serde_json::Value::Null,
        target: control.map(|(file, c)| (file, serde_json::to_value(c).unwrap())),
    };
    session.plugin_all(query, move |list| {
        let _ = sender.send(list);
    });
    let files = receiver
        .recv_timeout(Duration::from_secs(20))
        .expect("an answer")
        .content
        .expect("a list");
    let mut rows = Vec::new();
    for file in files {
        let summaries: Vec<PipelineSummary> =
            serde_json::from_value(file.content.expect("a list of a file")).unwrap();
        rows.extend(summaries.into_iter().map(|summary| RunningPipeline {
            file: file.file.clone(),
            shown: file.shown,
            node: file.nodes[summary.node_index].clone(),
            summary,
        }));
    }
    rows
}

#[test]
fn pipelines_of_files_which_are_not_shown_are_listed_and_controlled() {
    if !has_gstreamer() {
        return;
    }
    let root = tempdir();
    std::fs::write(root.join("a.py"), VIDEO).unwrap();
    std::fs::write(root.join("b.py"), AUDIO).unwrap();
    let session = Session::new(source(root.join("a.py")).with_root(&root));
    session.wait_loaded();
    wait_until(&session, |s| finished(s, "video"));
    let play = |run| PipelineControl {
        run,
        action: PipelineAction::Play,
    };
    let first = listed(&session, None);
    assert_eq!(first.len(), 1);
    assert_eq!(
        (first[0].file.as_str(), first[0].node.as_str()),
        ("a.py", "video")
    );
    assert!(first[0].shown && first[0].summary.state == PipelineState::Null);
    let control = Some(("a.py".to_owned(), play(first[0].summary.run)));
    listed(&session, control);

    session.open("b.py");
    session.wait_loaded();
    wait_until(&session, |s| finished(s, "audio"));
    // The one of the file which is not shown goes on, and is listed with the other.
    let all = listed(&session, None);
    let files: Vec<_> = all.iter().map(|p| (p.file.as_str(), p.shown)).collect();
    assert_eq!(files, [("a.py", false), ("b.py", true)], "{all:?}");
    let parked = &all[0];
    assert_eq!(parked.node, "video");
    assert!(
        parked.summary.state == PipelineState::Playing || parked.summary.pending.is_some(),
        "{parked:?}"
    );
    // And can be stopped from there.
    let stop = PipelineControl {
        run: parked.summary.run,
        action: PipelineAction::Stop,
    };
    let after = listed(&session, Some(("a.py".to_owned(), stop)));
    assert_eq!(after[0].summary.state, PipelineState::Null);
    assert_eq!(after[1].summary.state, PipelineState::Null);
}

/// `fit(load(a), b)`, which keeps its results, with `load` to be confirmed.
const SWEPT: &str = "
import time
from plexure import node, bind

@node(confirm=True)
def load(a: int) -> int:
    return a * 10

@node(persist=True, version='1')
@bind(data=load)
def fit(data: int, b: int) -> int:
    time.sleep(0.2)
    return data + b
";

fn job_of(values: &[(&str, &[&str])], parallel: u32, automatic: bool) -> plexure_core::Job {
    let axes = values
        .iter()
        .map(|(label, values)| plexure_core::Axis {
            label: (*label).into(),
            ty: "int".into(),
            values: plexure_core::JobValues::List {
                values: values.iter().map(|v| v.to_string()).collect(),
            },
        })
        .collect();
    plexure_core::Job {
        id: 1,
        targets: vec!["fit".into()],
        confirmed: vec!["load".into()],
        axes,
        parallel,
        automatic,
        ..Default::default()
    }
}

/// A session of [`SWEPT`] with a database of its own.
fn swept(awaiting_restore: bool) -> (PathBuf, Session) {
    swept_at(script(SWEPT), awaiting_restore)
}

/// A session of the script at `path`, with the database beside it.
fn swept_at(path: PathBuf, awaiting_restore: bool) -> (PathBuf, Session) {
    let database = path.with_file_name("results.sqlite3");
    let source = source(path.clone()).with_database(Some(database));
    let session = if awaiting_restore {
        Session::awaiting_restore(source)
    } else {
        Session::new(source)
    };
    session.wait_loaded();
    (path, session)
}

/// How many rows the table of `fit` has.
fn stored_rows(snapshot: &Snapshot) -> u64 {
    let table = snapshot.storing.tables.get(&NodeId(1));
    table
        .and_then(|t| t.info.as_ref().ok())
        .map_or(0, |i| i.rows)
}

/// How often `fit` ran.
fn fits(session: &Session) -> usize {
    let runs = session.runs(0).entries.into_iter();
    runs.filter(|e| e.record.node == "fit" && e.record.outcome == Outcome::Done)
        .count()
}

fn job_finished(snapshot: &Snapshot) -> bool {
    snapshot.jobs.first().is_some_and(|s| s.finished())
}

#[test]
fn a_job_stores_every_combination_without_asking_at_most_parallel_at_once() {
    let (_, session) = swept(false);
    let job = job_of(
        &[("load.a", &["1", "2", "3"]), ("fit.b", &["1", "2"])],
        2,
        false,
    );
    session.start_job(job).unwrap();
    let mut most = 0;
    let mut labelled = false;
    let deadline = Instant::now() + Duration::from_secs(30);
    let snapshot = loop {
        let snapshot = session.snapshot();
        let fitting: Vec<_> = snapshot
            .running
            .iter()
            .filter(|r| r.node == NodeId(1))
            .collect();
        most = most.max(fitting.len());
        labelled |= fitting
            .iter()
            .any(|r| r.job.as_deref().is_some_and(|s| s.starts_with("fit: ")));
        if job_finished(&snapshot) {
            break snapshot;
        }
        assert!(
            Instant::now() < deadline,
            "timed out: {:#?}",
            snapshot.jobs
        );
        std::thread::sleep(Duration::from_millis(5));
    };
    let status = &snapshot.jobs[0];
    assert_eq!(
        (status.total, status.done, status.failed),
        (6, 6, 0),
        "{status:#?}"
    );
    assert_eq!(most, 2);
    assert!(labelled);
    // Nothing was asked of the user, and the inputs have no values still.
    assert!(matches!(node(&snapshot, "load"), NodeState::Waiting));
    let snapshot = wait_until(&session, |s| stored_rows(s) == 6);
    assert!(snapshot.contexts.is_empty());
    let runs = session.runs(0);
    let marked = runs.entries.iter().filter(|e| e.record.job.is_some());
    assert_eq!(marked.filter(|e| e.record.node == "fit").count(), 6);
    // Without including `load`, it does not start.
    let mut unconfirmed = job_of(&[("fit.b", &["5"])], 1, false);
    unconfirmed.confirmed.clear();
    let refused = session.start_job(unconfirmed).unwrap_err();
    assert!(refused[0].contains("`load`"), "{refused:?}");
}

/// [`SWEPT`] with the jobs its file declares.
fn swept_with_jobs(second: &str) -> String {
    format!(
        "{SWEPT}
import plexure
plexure.job('sweep', targets=[fit], confirmed=[load], axes={{'load.a': [1], 'fit.b': [1, 2]}}, parallel=2)
plexure.job('{second}', targets=[fit], confirmed=[load], axes={{'nothing': [1]}})
"
    )
}

#[test]
fn jobs_of_the_code_are_listed_and_run_but_not_saved_over_or_deleted() {
    let (path, session) = swept_at(script(&swept_with_jobs("broken")), false);
    let listed = session.snapshot().jobs;
    assert_eq!(listed.len(), 2, "{listed:#?}");
    let (sweep, broken) = (&listed[0], &listed[1]);
    assert!(sweep.job.from_code && sweep.idle && !sweep.broken, "{sweep:#?}");
    assert_eq!((sweep.total, sweep.done), (2, 0));
    // The problems of the file are on the job, which cannot run.
    assert!(broken.broken, "{broken:#?}");
    assert!(
        broken.problems.iter().any(|p| p.contains("no parameter `nothing`")),
        "{:?}",
        broken.problems
    );
    let refused = session.run_job(broken.job.id, false).unwrap_err();
    assert!(refused[0].contains("no parameter"), "{refused:?}");
    // Nothing is computed until one is started.
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(fits(&session), 0);
    // The file is where it changes.
    let id = sweep.job.id;
    assert!(session.save_job(sweep.job.clone()).is_err());
    let mut copy = sweep.job.clone();
    copy.id = 0;
    assert!(session.save_job(copy).is_err(), "still marked as from the code");
    assert!(session.delete_job(id).is_err());
    assert_eq!(session.snapshot().jobs.len(), 2);
    // It runs, and keeps the results like any other job.
    session.run_job(id, false).unwrap();
    let finished = wait_until(&session, |s| s.jobs[0].finished());
    assert_eq!(finished.jobs[0].done, 2, "{:#?}", finished.jobs);
    wait_until(&session, |_| fits(&session) == 2);
    // A copy which is not marked is a job of the user's, beside it.
    let mut own = sweep.job.clone();
    own.id = 0;
    own.from_code = false;
    own.automatic = true;
    session.save_job(own).unwrap();
    let both = session.snapshot().jobs;
    assert_eq!(both.len(), 3);
    assert_eq!(both.iter().filter(|s| s.job.from_code).count(), 2);
    // Cancelling one of the code only stops it.
    assert!(session.cancel_job(id));
    let after = session.snapshot().jobs;
    let found = after.iter().find(|s| s.job.id == id).unwrap();
    assert!(found.idle && found.done == 0, "{found:#?}");
    // Changed in the file, it is the new one after a reload, with its id; the
    // one which went is gone, and what the user saved is as it was.
    std::fs::write(&path, swept_with_jobs("other").replace("[1, 2]", "[1, 2, 3]")).unwrap();
    session.reload();
    session.wait_loaded();
    let reloaded = wait_until(&session, |s| s.jobs.len() == 3).jobs;
    let sweep = reloaded.iter().find(|s| s.job.name == "sweep" && s.job.from_code).unwrap();
    assert_eq!((sweep.job.id, sweep.total), (id, 3));
    assert!(reloaded.iter().any(|s| s.job.name == "other" && s.job.from_code));
    assert!(reloaded.iter().all(|s| s.job.name != "broken"));
    assert_eq!(reloaded.iter().filter(|s| !s.job.from_code).count(), 1);
}

#[test]
fn saved_jobs_are_in_the_database_and_compute_what_is_missing_after_a_reload() {
    let (path, session) = swept(false);
    let job = job_of(&[("load.a", &["1"]), ("fit.b", &["1", "2"])], 1, true);
    let saved = session.save_job(plexure_core::Job { id: 0, ..job.clone() }).unwrap();
    assert_eq!(saved.id, 1);
    wait_until(&session, |s| job_finished(s) && s.jobs[0].done == 2);
    assert_eq!(fits(&session), 2);
    assert_eq!(session.snapshot().jobs[0].job, job);

    // Again after a reload, from what is stored.
    session.reload();
    session.wait_loaded();
    wait_until(&session, |s| job_finished(s) && s.jobs[0].done == 2);
    assert_eq!(fits(&session), 2);
    // Another value: only that is computed. The id replaces the job.
    let more = job_of(&[("load.a", &["1"]), ("fit.b", &["1", "2", "3"])], 1, true);
    session.save_job(more.clone()).unwrap();
    wait_until(&session, |s| job_finished(s) && s.jobs[0].done == 3);
    assert_eq!(fits(&session), 3);
    assert_eq!(stored_rows(&session.snapshot()), 3);
    assert_eq!(session.snapshot().jobs.len(), 1);
    drop(session);

    // A new session of the file has it again, and finds all stored.
    let (path, session) = swept_at(path, true);
    session.restore(Restore::default());
    let snapshot = wait_until(&session, |s| job_finished(s) && s.jobs[0].done == 3);
    assert_eq!(snapshot.jobs[0].job, more);
    assert_eq!(fits(&session), 0);

    // Deleted, it stays away.
    assert!(session.delete_job(1).unwrap());
    assert!(session.snapshot().jobs.is_empty());
    drop(session);
    let (_, session) = swept_at(path, false);
    assert!(session.snapshot().jobs.is_empty());
}

/// What `fit.b` has in the scope of `path` in the snapshot: its own value.
fn b_in(snapshot: &Snapshot, path: &str) -> Option<String> {
    let b = key(snapshot, "fit.b");
    let values = &scope(snapshot, path).values;
    values.iter().find(|(k, _)| *k == b).and_then(|(_, v)| v.clone())
}

#[test]
fn a_job_takes_the_values_of_its_scope_and_blocks_deleting_it() {
    let (_, session) = swept(false);
    let sweep = session.create_scope(None, "S").unwrap();
    session
        .assign(&[assignment("fit.b", "5")], Some("S"))
        .unwrap();
    // `fit.b` is not given by the axes, nor by the main scope: the scope has it.
    let mut job = job_of(&[("load.a", &["1", "2"])], 1, true);
    job.scope = Some(sweep);
    let saved = session.save_job(job.clone()).unwrap();
    let snapshot = wait_until(&session, |s| job_finished(s) && s.jobs[0].done == 2);
    assert_eq!(snapshot.jobs[0].scope.as_deref(), Some("S"));
    assert_eq!(stored_rows(&snapshot), 2);
    assert_eq!(snapshot.jobs[0].failed, 0, "{:#?}", snapshot.jobs[0]);
    // Used by a job, it cannot go, and the refusal names the job.
    let refused = session.delete_scope(sweep).unwrap_err();
    assert!(refused.contains("`fit`") && refused.contains("`S`"), "{refused}");
    assert!(session.snapshot().scopes.iter().any(|s| s.path == "S"));
    // Another scope can, and the job is kept with its scope.
    let other = session.create_scope(None, "Other").unwrap();
    session.delete_scope(other).unwrap();
    assert!(session.save_job(plexure_core::Job { scope: Some(other), ..job.clone() }).is_err());
    // Once the job is gone, the scope may be deleted.
    assert!(session.delete_job(saved.id).unwrap());
    session.delete_scope(sweep).unwrap();
    assert!(!session.snapshot().scopes.iter().any(|s| s.path == "S"));
}

#[test]
fn the_scope_of_a_saved_job_comes_back_with_the_file() {
    let (path, session) = swept(false);
    let sweep = session.create_scope(None, "S").unwrap();
    session
        .assign(&[assignment("fit.b", "5")], Some("S"))
        .unwrap();
    let mut job = job_of(&[("load.a", &["1"])], 1, true);
    job.scope = Some(sweep);
    session.save_job(job.clone()).unwrap();
    wait_until(&session, |s| job_finished(s) && s.jobs[0].done == 1);
    drop(session);
    let (_, session) = swept_at(path, false);
    let snapshot = wait_until(&session, |s| job_finished(s) && s.jobs[0].done == 1);
    assert_eq!(snapshot.jobs[0].job, job);
    assert_eq!(snapshot.jobs[0].scope.as_deref(), Some("S"));
    assert_eq!(scope(&snapshot, "S").id, sweep);
    // Stored by the first run: nothing is computed again.
    assert_eq!(fits(&session), 0);
}

#[test]
fn a_job_without_a_scope_is_in_the_main_scope_and_blocks_deleting_it() {
    let (_, session) = swept(false);
    set(&session, "fit.b", "3");
    let job = job_of(&[("load.a", &["1"])], 1, true);
    session.save_job(job).unwrap();
    wait_until(&session, |s| job_finished(s) && s.jobs[0].done == 1);
    let main = scope(&session.snapshot(), "Default").id;
    assert!(session.delete_scope(main).is_err());
}

#[test]
fn an_automatic_job_starts_over_when_its_scope_or_a_scope_above_it_changes() {
    let (_, session) = swept(false);
    let parent = scope(&session.snapshot(), "Default").id;
    let below = session.create_scope(Some(parent), "below").unwrap();
    set(&session, "fit.b", "1");
    let mut job = job_of(&[("load.a", &["1"])], 1, true);
    job.scope = Some(below);
    session.save_job(job).unwrap();
    wait_until(&session, |s| job_finished(s) && s.jobs[0].done == 1);
    assert_eq!(fits(&session), 1);
    // A value of the main scope, above it.
    set(&session, "fit.b", "2");
    wait_until(&session, |s| stored_rows(s) == 2);
    assert_eq!(fits(&session), 2);
    // One of its own.
    session
        .assign(&[assignment("fit.b", "3")], Some("Default/below"))
        .unwrap();
    wait_until(&session, |s| stored_rows(s) == 3);
    assert_eq!(fits(&session), 3);
    // A scope beside it changes nothing.
    session
        .assign(&[assignment("fit.b", "9")], Some("beside"))
        .unwrap();
    std::thread::sleep(Duration::from_millis(500));
    assert_eq!(fits(&session), 3);
}

#[test]
fn a_job_run_once_keeps_the_values_its_scope_had_when_it_started() {
    let (_, session) = swept(false);
    set(&session, "fit.b", "1");
    // `fit` sleeps: there is time to change the scope before the second one.
    let job = job_of(&[("load.a", &["1", "2"])], 1, false);
    session.start_job(job).unwrap();
    set(&session, "fit.b", "7");
    wait_until(&session, job_finished);
    // Both combinations were computed with `b` as it was: one value, 1.
    let snapshot = wait_until(&session, |s| stored_rows(s) == 2);
    assert_eq!(b_in(&snapshot, "Default").as_deref(), Some("7"));
    let runs = session.runs(0).entries.into_iter();
    let bs: Vec<Option<String>> = runs
        .filter(|e| e.record.node == "fit" && e.record.job.is_some())
        .flat_map(|e| e.record.params.into_iter().filter(|p| p.name == "fit.b"))
        .map(|p| p.value)
        .collect();
    assert_eq!(bs, [Some("1".to_owned()), Some("1".to_owned())]);
}

#[test]
fn plexure_job_scope_makes_the_scope_and_runs_the_job_in_it() {
    use plexure_core::command::{Answer, JobAction};
    let (_, session) = swept(false);
    let start = |scope: Option<&str>, targets: &str| JobAction::Start {
        targets: vec![targets.into()],
        axes: vec![("load.a".into(), plexure_core::JobValues::List { values: vec!["1".into()] })],
        confirmed: vec!["load".into()],
        parallel: 1,
        yes: false,
        save: true,
        scope: scope.map(str::to_owned),
    };
    // A job which cannot run makes no scope.
    assert!(session.job_command(&start(Some("Never"), "nothing")).is_err());
    assert!(!session.snapshot().scopes.iter().any(|s| s.path == "Never"));
    session
        .assign(&[assignment("fit.b", "4")], Some("Fresh"))
        .unwrap();
    let Answer::Jobs(jobs) = session.job_command(&start(Some("Fresh"), "fit")).unwrap() else {
        panic!("jobs");
    };
    assert_eq!(jobs[0].scope.as_deref(), Some("Fresh"));
    let snapshot = wait_until(&session, |s| job_finished(s) && s.jobs[0].done == 1);
    assert_eq!(snapshot.jobs[0].failed, 0);
    let text = plexure_core::command::render_jobs(&snapshot.jobs);
    assert!(text.contains("in Fresh"), "{text}");
}

// --- Exports of jobs ------------------------------------------------------------

/// Images and a plot of two parameters.
const PICTURES: &str = "\
import numpy as np
import PIL.Image
from matplotlib.figure import Figure
from plexure import Parameter, bind, image, node

level = Parameter[int]('level', min=0, max=255)
tint = Parameter[int]('tint', min=0, max=255)


@node()
@bind(level=level, tint=tint)
def shade(level: int, tint: int) -> PIL.Image.Image:
    return PIL.Image.new('RGB', (4, 2), (level, tint, 0))


@node()
@image(dims='HxW', vmin=0, vmax=1000)
@bind(level=level)
def wide(level: int) -> np.ndarray:
    return np.full((2, 3), level * 100, dtype='uint16')


@node()
@bind(level=level)
def curve(level: int) -> Figure:
    figure = Figure()
    figure.subplots().plot([0, level])
    return figure
";

/// A session of `source` which may write files below its directory, with a
/// database beside it, or `None` if the libraries are missing.
fn exporting_session(path: &std::path::Path) -> Option<Session> {
    let root = path.parent().unwrap();
    let source = source(path.to_owned())
        .with_root(root)
        .with_database(Some(root.join("results.sqlite3")));
    let session = Session::new(source);
    session.wait_loaded();
    // Without the libraries there is nothing to test; the nix check has them.
    let missing = session
        .snapshot()
        .error
        .is_some_and(|e| e.contains("ModuleNotFoundError"));
    (!missing).then_some(session)
}

fn export_of(node: &str, path: &str) -> plexure_core::Export {
    plexure_core::Export {
        node: node.into(),
        path: path.into(),
        plot: None,
    }
}

fn values_of(label: &str, values: &[&str]) -> plexure_core::Axis {
    plexure_core::Axis {
        label: label.into(),
        ty: "int".into(),
        values: plexure_core::JobValues::List {
            values: values.iter().map(|v| v.to_string()).collect(),
        },
    }
}

fn job_exporting(node: &str, path: &str, axes: Vec<plexure_core::Axis>) -> plexure_core::Job {
    plexure_core::Job {
        targets: vec![node.into()],
        axes,
        exports: vec![export_of(node, path)],
        ..Default::default()
    }
}

/// The parameter with this label.
fn key_of(session: &Session, label: &str) -> plexure_core::ParamKey {
    let graph = session.snapshot().graph;
    let keys = graph.parameter_keys().into_iter();
    keys.into_iter()
        .find(|&key| graph.parameter_label(key) == label)
        .unwrap()
}

/// Width, height, samples per pixel and the samples of a PNG.
fn read_png(path: &std::path::Path) -> (u32, u32, usize, Vec<u8>) {
    let file = std::fs::File::open(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    let mut reader = png::Decoder::new(std::io::BufReader::new(file))
        .read_info()
        .unwrap();
    let mut buffer = vec![0; reader.output_buffer_size().unwrap()];
    let frame = reader.next_frame(&mut buffer).unwrap();
    let n = frame.color_type.samples();
    buffer.truncate(frame.buffer_size());
    (frame.width, frame.height, n, buffer)
}

fn export_status(snapshot: &Snapshot) -> plexure_core::ExportStatus {
    snapshot.jobs[0].exports[0].clone()
}

/// The job has been over all its combinations, and written `files` of them.
fn exported(files: u64) -> impl Fn(&Snapshot) -> bool {
    move |s| {
        let status = &s.jobs[0];
        let written = &status.exports[0];
        status.finished() && written.written + written.unchanged + written.failed == files
    }
}

#[test]
fn a_job_writes_a_file_for_every_combination_named_by_its_template() {
    let path = script(PICTURES);
    let Some(session) = exporting_session(&path) else {
        return;
    };
    // `shade` keeps nothing: an export is a reason to compute it.
    let job = job_exporting(
        "shade",
        "exports/{node}/l{level}_t{tint}.png",
        vec![
            values_of("level", &["10", "20"]),
            values_of("tint", &["1", "2"]),
        ],
    );
    session.start_job(job).unwrap();
    let snapshot = wait_until(&session, exported(4));
    let status = export_status(&snapshot);
    assert_eq!((status.written, status.failed), (4, 0), "{snapshot:#?}");
    let dir = path.parent().unwrap().join("exports/shade");
    for (level, tint) in [(10, 1), (10, 2), (20, 1), (20, 2)] {
        let (w, h, n, data) = read_png(&dir.join(format!("l{level}_t{tint}.png")));
        assert_eq!((w, h, n), (4, 2, 3));
        assert_eq!(data[..3], [level, tint, 0]);
    }
    // Two combinations with the same file are refused before anything is done.
    let same = job_exporting("shade", "{node}_{tint}.png", vec![
        values_of("level", &["10", "20"]),
        values_of("tint", &["1"]),
    ]);
    let why = session.start_job(same).unwrap_err().join("\n");
    assert!(why.contains("the same file"), "{why}");
}

#[test]
fn png_and_tiff_of_a_16_bit_image_apply_vmin_and_vmax() {
    let path = script(PICTURES);
    let Some(session) = exporting_session(&path) else {
        return;
    };
    let mut job = job_exporting("wide", "wide_{level}.png", vec![values_of("level", &["5"])]);
    job.exports.push(export_of("wide", "wide_{level}.tif"));
    session.start_job(job).unwrap();
    wait_until(&session, exported(1));
    let dir = path.parent().unwrap();
    // 500 of 0 to 1000 is half of the range.
    let expected = (500.0f64 * 255.0 / 1000.0).round() as u8;
    let (w, h, n, data) = read_png(&dir.join("wide_5.png"));
    assert_eq!((w, h, n), (3, 2, 1));
    assert!(data.iter().all(|&v| v == expected), "{data:?}");
    let file = std::fs::File::open(dir.join("wide_5.tif")).unwrap();
    let mut decoder = tiff::decoder::Decoder::new(std::io::BufReader::new(file)).unwrap();
    assert_eq!(decoder.colortype().unwrap(), tiff::ColorType::Gray(8));
    match decoder.read_image().unwrap() {
        tiff::decoder::DecodingResult::U8(data) => {
            assert!(data.iter().all(|&v| v == expected), "{data:?}");
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_plot_is_written_as_svg_or_pixels() {
    let path = script(PICTURES);
    let Some(session) = exporting_session(&path) else {
        return;
    };
    let mut job = job_exporting("curve", "{node}.svg", vec![values_of("level", &["5"])]);
    job.exports.push(export_of("curve", "{node}.png"));
    session.start_job(job).unwrap();
    let snapshot = wait_until(&session, |s| {
        s.jobs.first().is_some_and(|j| {
            j.finished() && j.exports.iter().all(|e| e.written + e.failed == 1)
        })
    });
    assert_eq!(snapshot.jobs[0].export_failures, []);
    let dir = path.parent().unwrap();
    let svg = std::fs::read_to_string(dir.join("curve.svg")).unwrap();
    assert!(svg.contains("<svg") && svg.trim_end().ends_with("</svg>"), "{svg}");
    let (w, h, _, _) = read_png(&dir.join("curve.png"));
    assert!(w > 0 && h > 0);
}

#[test]
fn an_unchanged_result_does_not_touch_its_file_and_changed_code_waits_to_rewrite_it() {
    let path = script(PICTURES);
    let Some(session) = exporting_session(&path) else {
        return;
    };
    // The combinations take the value of `tint` from the inputs.
    let tint = key_of(&session, "tint");
    session.set_parameter(tint, Some("3".into()));
    let mut job = job_exporting("shade", "s_{level}.png", vec![values_of("level", &["7"])]);
    job.automatic = true;
    session.save_job(job).unwrap();
    let wait = |written: u64, unchanged: u64| {
        wait_until(&session, |s| {
            s.jobs.first().is_some_and(|j| {
                let e = &j.exports[0];
                j.finished() && (e.written, e.unchanged) == (written, unchanged)
            })
        })
    };
    let file = path.parent().unwrap().join("s_7.png");
    wait(1, 0);
    let before = std::fs::metadata(&file).unwrap().modified().unwrap();
    std::thread::sleep(Duration::from_millis(30));
    session.reload();
    session.wait_loaded();
    wait(0, 1);
    assert_eq!(std::fs::metadata(&file).unwrap().modified().unwrap(), before);
    assert_eq!(read_png(&file).3[..3], [7, 3, 0]);
    // The code gives another picture.
    std::fs::write(&path, PICTURES.replace("(level, tint, 0)", "(level, tint, 9)")).unwrap();
    session.reload();
    session.wait_loaded();
    // It would change a file, which waits for the user.
    let snapshot = wait_until(&session, |s| {
        s.jobs.first().is_some_and(|j| j.finished() && j.exports[0].pending == 1)
    });
    assert_eq!(read_png(&file).3[..3], [7, 3, 0]);
    let status = &snapshot.jobs[0];
    assert_eq!(status.pending[0].path, "s_7.png");
    assert_eq!(session.confirm_exports(status.job.id, None), 1);
    assert_eq!(read_png(&file).3[..3], [7, 3, 9]);
}

#[test]
fn the_values_of_an_export_from_a_tab_stay_as_they_were() {
    let path = script(PICTURES);
    let Some(session) = exporting_session(&path) else {
        return;
    };
    let (level, tint) = (key_of(&session, "level"), key_of(&session, "tint"));
    session.set_parameter(level, Some("5".into()));
    session.set_parameter(tint, Some("6".into()));
    // A tab which fixes `level`.
    session
        .set_context(0, 1, 0, vec![(level, Some("30".into()))])
        .unwrap();
    let job = job_exporting("shade", "tab_{level}_{tint}.png", Vec::new());
    session.start_job_for(0, Some(1), false, job).unwrap();
    // The inputs change at once; the file has what the tab showed.
    session.set_parameter(level, Some("99".into()));
    let snapshot = wait_until(&session, exported(1));
    let axes = &snapshot.jobs[0].job.axes;
    assert_eq!(axes.len(), 2, "{axes:?}");
    let file = path.parent().unwrap().join("tab_30_6.png");
    assert_eq!(read_png(&file).3[..3], [30, 6, 0]);
    // Saved, it is an exporter: it is in the database for the next session.
    let job = job_exporting("shade", "tab_{level}_{tint}.png", Vec::new());
    let saved = session.save_job_for(0, Some(1), job).unwrap();
    assert!(saved.automatic && saved.axes.len() == 2);
    session.set_parameter(level, Some("98".into()));
    wait_until(&session, |s| {
        s.jobs.iter().any(|j| j.job.automatic && j.finished())
    });
    drop(session);
    std::fs::remove_file(&file).unwrap();
    let again = exporting_session(&path).unwrap();
    again.restore(Restore::default());
    again.set_parameter(key_of(&again, "level"), Some("1".into()));
    wait_until(&again, |s| {
        s.jobs.first().is_some_and(|j| j.job.automatic && j.finished())
            && file.exists()
    });
    assert_eq!(read_png(&file).3[..3], [30, 6, 0]);
}

/// Over all its combinations, with `files` of them written, waiting or failed.
fn settled(files: u64) -> impl Fn(&Snapshot) -> bool {
    move |s| {
        let Some(status) = s.jobs.first() else {
            return false;
        };
        let e = &status.exports[0];
        status.finished() && e.written + e.unchanged + e.pending + e.failed == files
    }
}

#[test]
fn a_file_which_exists_with_other_contents_waits_until_it_is_confirmed() {
    let path = script(PICTURES);
    let Some(session) = exporting_session(&path) else {
        return;
    };
    let dir = path.parent().unwrap();
    std::fs::create_dir_all(dir.join("out")).unwrap();
    for level in [1, 2, 3] {
        std::fs::write(dir.join(format!("out/l{level}.png")), b"mine").unwrap();
    }
    let job = job_exporting(
        "shade",
        "out/l{level}.png",
        vec![values_of("level", &["1", "2", "3", "4"]), values_of("tint", &["9"])],
    );
    session.start_job(job).unwrap();
    let snapshot = wait_until(&session, settled(4));
    let status = &snapshot.jobs[0];
    let e = &status.exports[0];
    assert_eq!((e.written, e.unchanged, e.pending, e.failed), (1, 0, 3, 0), "{status:#?}");
    // The new file is written, the others are as they were.
    assert_eq!(read_png(&dir.join("out/l4.png")).3[..1], [4]);
    for level in [1, 2, 3] {
        assert_eq!(std::fs::read(dir.join(format!("out/l{level}.png"))).unwrap(), b"mine");
    }
    let mut waiting: Vec<_> = status.pending.iter().map(|f| f.path.clone()).collect();
    waiting.sort();
    assert_eq!(waiting, ["out/l1.png", "out/l2.png", "out/l3.png"]);
    assert!(status.pending[0].combination.starts_with("level="));
    let id = status.job.id;
    // One of them, by path.
    assert_eq!(session.confirm_exports(id, Some(&["out/l2.png".to_owned()])), 1);
    assert_eq!(read_png(&dir.join("out/l2.png")).3[..1], [2]);
    assert_eq!(std::fs::read(dir.join("out/l1.png")).unwrap(), b"mine");
    let now = session.snapshot();
    assert_eq!((now.jobs[0].exports[0].written, now.jobs[0].exports[0].pending), (2, 2));
    // Discarded, one stays as it is and is not asked about again.
    assert_eq!(session.discard_exports(id, Some(&["out/l1.png".to_owned()])), 1);
    assert_eq!(std::fs::read(dir.join("out/l1.png")).unwrap(), b"mine");
    // The command line says the rest.
    let answer = session
        .job_command(&plexure_core::command::JobAction::ConfirmFiles {
            id,
            paths: Vec::new(),
        })
        .unwrap();
    let plexure_core::command::Answer::Jobs(jobs) = answer else {
        panic!("jobs")
    };
    assert!(jobs[0].pending.is_empty());
    assert_eq!(read_png(&dir.join("out/l3.png")).3[..1], [3]);
    assert_eq!(std::fs::read(dir.join("out/l1.png")).unwrap(), b"mine");
    // Nothing is left to confirm.
    let again = plexure_core::command::JobAction::DiscardFiles {
        id,
        paths: Vec::new(),
    };
    assert!(session.job_command(&again).is_err());
}

#[test]
fn files_which_are_as_they_would_be_are_not_asked_about() {
    let path = script(PICTURES);
    let Some(session) = exporting_session(&path) else {
        return;
    };
    let axes = || vec![values_of("level", &["1"]), values_of("tint", &["1"])];
    let job = || job_exporting("shade", "{level}.png", axes());
    session.start_job(job()).unwrap();
    wait_until(&session, settled(1));
    session.cancel_job(1);
    session.start_job(job()).unwrap();
    let snapshot = wait_until(&session, |s| {
        s.jobs.first().is_some_and(|j| j.finished() && j.exports[0].unchanged == 1)
    });
    assert!(snapshot.jobs[0].pending.is_empty());
}

#[test]
fn a_base_directory_holds_the_files_and_the_directories_of_the_pattern() {
    let path = script(PICTURES);
    let Some(session) = exporting_session(&path) else {
        return;
    };
    let dir = path.parent().unwrap();
    let mut job = job_exporting(
        "shade",
        "tint{tint}/level{level}.png",
        vec![values_of("level", &["1", "2"]), values_of("tint", &["5"])],
    );
    job.base = Some("results/run".into());
    session.start_job(job).unwrap();
    wait_until(&session, settled(2));
    for level in [1, 2] {
        read_png(&dir.join(format!("results/run/tint5/level{level}.png")));
    }
    // An empty path is the default pattern, here with the level only.
    session.cancel_job(1);
    let axes = vec![values_of("level", &["7", "8"]), values_of("tint", &["1"])];
    let mut job = job_exporting("shade", "", axes);
    job.exports[0].path.clear();
    session.start_job(job).unwrap();
    let snapshot = wait_until(&session, |s| {
        s.jobs.first().is_some_and(|j| j.finished() && j.exports[0].written == 2)
    });
    assert_eq!(snapshot.jobs[0].exports[0].path, "{node}_{level}.png");
    read_png(&dir.join("shade_7.png"));
    // A base elsewhere is for those who may write anywhere only.
    let outside = std::env::temp_dir().join(format!("plexure-base-{}", std::process::id()));
    let axes = vec![values_of("level", &["1"]), values_of("tint", &["1"])];
    let mut elsewhere = job_exporting("shade", "x.png", axes);
    elsewhere.base = Some(outside.display().to_string());
    let why = session.start_job_for(0, None, true, elsewhere.clone()).unwrap_err();
    assert!(why.join("; ").contains("outside"), "{why:?}");
    assert!(!outside.exists());
    session.cancel_job(1);
    session.start_job(elsewhere).unwrap();
    wait_until(&session, |s| {
        s.jobs.first().is_some_and(|j| j.finished() && j.exports[0].written == 1)
    });
    read_png(&outside.join("x.png"));
    std::fs::remove_dir_all(outside).unwrap();
}

#[test]
fn who_may_only_write_below_the_root_cannot_write_outside_it() {
    let path = script(PICTURES);
    let Some(session) = exporting_session(&path) else {
        return;
    };
    let axes = || vec![values_of("level", &["1"]), values_of("tint", &["1"])];
    for outside in ["../escaped.png", "/tmp/escaped.png", "a/../../escaped.png"] {
        let job = job_exporting("shade", outside, axes());
        let why = session.start_job_for(0, None, true, job).unwrap_err().join("; ");
        assert!(why.contains("outside"), "{outside}: {why}");
    }
    assert!(!path.parent().unwrap().join("../escaped.png").exists());
    let job = job_exporting("shade", "inside/{level}.png", axes());
    session.start_job_for(0, None, true, job).unwrap();
    wait_until(&session, exported(1));
    assert!(path.parent().unwrap().join("inside/1.png").exists());
}

/// What is cancellable, overridden and cached, for settling after reloads.
const SETTLING: &str = r#"
import time
from typing import Literal

import numpy as np
import plexure
from plexure import Parameter, Run, bind, node, override

method = Parameter[Literal["fast", "exact"]]("method", default="fast")
size = Parameter[int]("size", min=1, max=1_000_000, default=200)


@node(cache=True)
@bind(method=method, size=size)
def solve(run: Run, method: Literal["fast", "exact"], size: int) -> float:
    total = 0.0
    for _ in run.track(range(10)):
        time.sleep(0.02)
        total += float(np.arange(size).sum())
    return total + (1 if method == "exact" else 0)


@node()
@bind(size=size)
def series(size: int) -> float:
    return float(np.linspace(0, 1, size).sum())


@node()
@bind(exact=override(solve, method="exact"), approximate=solve)
def error(exact: float, approximate: float) -> float:
    return abs(exact - approximate)


@node()
@bind(e=error, s=series)
def report(e: float, s: float) -> float:
    return e + s


@node()
@bind(r=report)
def final(r: float) -> float:
    return float(np.sqrt(r))
"#;

/// A node and a parameter before `series`.
const EXTRA: &str = "
extra = Parameter[float](\"extra\", default=1.5)


@node()
@bind(x=extra)
def first(x: float) -> float:
    return x * 2


@node()
@bind(size=size)
def series";

/// Whether nothing is underway or waiting for what is, in the root and in the
/// contexts of `client`.
fn idle(snapshot: &Snapshot) -> bool {
    let waiting =
        |s: &NodeState| matches!(s, NodeState::Running { .. } | NodeState::Pending);
    snapshot.running.is_empty()
        && !snapshot.loading
        && !snapshot.nodes.iter().any(waiting)
        && snapshot
            .contexts
            .iter()
            .all(|c| !c.nodes.iter().any(waiting))
}

/// Numbers which depend on the seed only.
struct Dice(u64);

impl Dice {
    fn below(&mut self, n: u64) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        (self.0.wrapping_mul(0x2545_F491_4F6C_DD1D) >> 11) % n
    }
}

/// Reloads while runs are underway, with contexts of tabs below the root, one
/// input overriding a parameter, and values changing, at random times.
fn reload_while_computing(seed: u64) {
    let path = script(SETTLING);
    let session = session(&path);
    let size = key(&session.snapshot(), "size");
    let method = key(&session.snapshot(), "method");
    let shown: std::collections::BTreeSet<String> =
        ["final".to_owned(), "error".to_owned()].into();
    let mut dice = Dice(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
    for round in 0..60 {
        std::thread::sleep(Duration::from_millis(dice.below(120)));
        match dice.below(8) {
            0..=1 => session.reload(),
            2 => {
                // Another version of the file, which changes what the graph is.
                let changed = match dice.below(3) {
                    0 => SETTLING.to_owned(),
                    1 => SETTLING.replace("@node()\n@bind(size=size)\ndef series", EXTRA),
                    _ => SETTLING.replace(
                        "default=200",
                        &format!("default={}", 100 + dice.below(4) * 50),
                    ),
                };
                std::fs::write(&path, changed).unwrap();
                session.reload_if_changed();
            }
            3 => set(&session, "size", &format!("{}", 100 + dice.below(5) * 100)),
            4 => {
                let version = session.snapshot().graph_version;
                let action = NodeAction {
                    graph_version: version,
                    node: NodeId(dice.below(5) as usize),
                };
                session.recompute(action);
            }
            _ => {
                let id = 1 + dice.below(3) as u32;
                let mut values = Vec::new();
                if dice.below(2) == 0 {
                    values.push((size, Some(format!("{}", 100 + dice.below(5) * 100))));
                }
                if dice.below(2) == 0 {
                    let text = ["fast", "exact"][dice.below(2) as usize];
                    values.push((method, Some(text.into())));
                }
                let _ = session.set_context(0, id, ROOT_CONTEXT, values);
                session.demand_in(0, id, shown.clone(), Default::default());
            }
        }
        if round % 10 == 9 {
            session.wait_loaded();
        }
    }
    session.wait_loaded();
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        let snapshot = session.snapshot_for(0);
        if idle(&snapshot) {
            let mut counts = std::collections::BTreeMap::new();
            for entry in session.runs(0).entries {
                let outcome = format!("{:?}", entry.record.outcome);
                let outcome = outcome.split(' ').next().unwrap().to_owned();
                *counts.entry(outcome).or_insert(0) += 1;
            }
            eprintln!("seed {seed}: {counts:?}");
            return;
        }
        assert!(
            Instant::now() < deadline,
            "seed {seed}: still computing: {:#?}\n{:#?}\n{:#?}",
            snapshot.running,
            snapshot.nodes,
            snapshot.contexts.iter().map(|c| &c.nodes).collect::<Vec<_>>()
        );
        std::thread::sleep(Duration::from_millis(50));
    }
}

#[test]
fn computation_settles_after_reloads_with_overrides_and_contexts() {
    let seeds = std::env::var("PLEXURE_SEEDS").ok();
    let seeds = seeds.and_then(|s| s.parse().ok()).unwrap_or(6);
    for seed in 0..seeds {
        reload_while_computing(seed);
    }
}

/// `n0` to `n5`, which take a while, each with a value of its own (so that a
/// session waiting for a UI to restore holds them back).
const SLOW_NODES: &str = "
import time
from plexure import node

@node()
def n0(x: int = 1) -> int:
    time.sleep(0.4)
    return x

@node()
def n1(x: int = 1) -> int:
    time.sleep(0.4)
    return x

@node()
def n2(x: int = 1) -> int:
    time.sleep(0.4)
    return x

@node()
def n3(x: int = 1) -> int:
    time.sleep(0.4)
    return x

@node()
def n4(x: int = 1) -> int:
    time.sleep(0.4)
    return x

@node()
def n5(x: int = 1) -> int:
    time.sleep(0.4)
    return x
";

/// Waits until all of the slow nodes are done; the most runs underway at once
/// and the most runs waiting for a place which were seen meanwhile.
fn watch_slow_nodes(session: &Session) -> (usize, usize) {
    let deadline = Instant::now() + Duration::from_secs(30);
    let (mut underway, mut queued) = (0, 0);
    loop {
        let snapshot = session.snapshot();
        underway = underway.max(snapshot.running.len());
        queued = queued.max(snapshot.queued);
        let done = snapshot.nodes.iter().all(|n| matches!(n, NodeState::Done { .. }));
        if done && !snapshot.nodes.is_empty() {
            return (underway, queued);
        }
        assert!(Instant::now() < deadline, "timed out: {snapshot:#?}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn at_most_two_runs_are_underway_unless_the_session_says_otherwise() {
    let session = session(&script(SLOW_NODES));
    let snapshot = session.snapshot();
    assert_eq!((snapshot.max_runs, snapshot.max_runs_fixed), (2, false));
    let (underway, queued) = watch_slow_nodes(&session);
    assert_eq!(underway, 2);
    assert!(queued >= 3, "{queued}");
    assert_eq!(session.snapshot().queued, 0);
}

#[test]
fn the_command_line_fixes_how_many_runs_there_are_at_once() {
    let path = script(SLOW_NODES);
    let session = Session::new(source(path).with_max_runs(Some(1)));
    session.wait_loaded();
    let snapshot = session.snapshot();
    assert_eq!((snapshot.max_runs, snapshot.max_runs_fixed), (1, true));
    // No UI changes it, nor what a UI stored.
    session.set_max_runs(5);
    assert_eq!(session.snapshot().max_runs, 1);
    let (underway, _) = watch_slow_nodes(&session);
    assert_eq!(underway, 1);
}

#[test]
fn what_a_ui_chose_applies_when_it_restores_unless_the_command_line_said() {
    let restore = Restore {
        max_runs: Some(3),
        ..Restore::default()
    };
    let session = Session::awaiting_restore(source(script(SLOW_NODES)));
    session.wait_loaded();
    assert_eq!(session.snapshot().max_runs, 2);
    session.restore(restore.clone());
    assert_eq!(session.snapshot().max_runs, 3);
    let (underway, _) = watch_slow_nodes(&session);
    assert_eq!(underway, 3);
    // A change at run time is for every UI.
    session.set_max_runs(1);
    assert_eq!(session.snapshot().max_runs, 1);

    let fixed = source(script(SLOW_NODES)).with_max_runs(Some(2));
    let session = Session::awaiting_restore(fixed);
    session.wait_loaded();
    session.restore(restore);
    assert_eq!(session.snapshot().max_runs, 2);
}

#[test]
fn what_any_ui_has_in_front_is_computed_first() {
    let session = Session::awaiting_restore(source(script(SLOW_NODES)).with_max_runs(Some(1)));
    session.wait_loaded();
    let version = wait_until(&session, |s| !s.graph.nodes().is_empty()).graph_version;
    let demand = |client, node: &str| Demand {
        client,
        graph_version: version,
        nodes: Default::default(),
        visible: [node.to_owned()].into(),
    };
    // Two UIs, each with a tab in front: both count.
    session.join(1);
    session.join(2);
    session.demand(demand(1, "n4"));
    session.demand(demand(2, "n3"));
    session.restore(Restore::default());
    watch_slow_nodes(&session);
    let order: Vec<String> = session
        .runs(0)
        .entries
        .iter()
        .map(|e| e.record.node.clone())
        .collect();
    assert_eq!(order, ["n3", "n4", "n0", "n1", "n2", "n5"]);
}

const WORKERS: &str = r#"
import ctypes
import os
import threading

from plexure import bind, node

@node()
def numbers(n: int = 3) -> list:
    return list(range(n))

@node(worker="side")
@bind(values=numbers)
def total(values: list, crash: bool = False) -> int:
    if crash:
        ctypes.string_at(0)
    return sum(values)

@node()
@bind(t=total)
def report(t: int) -> str:
    return f"{t} {os.getpid()}"

@node(worker="side")
@bind(t=total)
def beside(t: int) -> str:
    return f"{t} {os.getpid()}"

@node(worker="other")
def lock() -> object:
    return threading.Lock()

@node()
@bind(x=lock)
def use(x: object) -> None:
    pass
"#;

/// The text of a result and the process which gave it, of `beside` and
/// `report`.
fn of_process(session: &Session, name: &str) -> (String, String) {
    let (text, _) = result(session, name);
    let (value, pid) = text.split_once(' ').unwrap();
    (value.to_owned(), pid.to_owned())
}

#[test]
fn named_workers_exchange_results_and_crash_on_their_own() {
    let session = session(&script(WORKERS));
    wait_until(&session, |s| {
        finished(s, "report") && finished(s, "beside") && finished(s, "use")
    });
    let (value, main) = of_process(&session, "report");
    let (_, side) = of_process(&session, "beside");
    assert_eq!(value, "3");
    assert_ne!(main, side);
    // What cannot be copied says how to go on.
    let snapshot = session.snapshot();
    let NodeState::Failed { failure } = node(&snapshot, "use") else {
        panic!("{:?}", node(&snapshot, "use"));
    };
    assert!(
        failure
            .message
            .contains("input `x` cannot be passed from worker `other` to the main worker"),
        "{}",
        failure.message
    );

    set(&session, "total.crash", "true");
    let snapshot = wait_until(&session, |s| {
        matches!(node(s, "total"), NodeState::Failed { .. })
    });
    let NodeState::Failed { failure } = node(&snapshot, "total") else {
        unreachable!();
    };
    assert!(
        failure.message.contains("the worker `side` exited"),
        "{}",
        failure.message
    );
    // The main worker goes on, with what it has.
    assert!(finished(&snapshot, "numbers"));
    assert!(snapshot.error.is_none(), "{:?}", snapshot.error);

    // Another value starts the worker again, which is given the results anew.
    set(&session, "total.crash", "false");
    set(&session, "numbers.n", "5");
    wait_until(&session, |s| finished(s, "report") && finished(s, "beside"));
    let (value, pid) = of_process(&session, "report");
    assert_eq!((value.as_str(), pid.as_str()), ("10", main.as_str()));
    assert_ne!(of_process(&session, "beside").1, side);

    session.reload();
    session.wait_loaded();
    wait_until(&session, |s| finished(s, "report") && finished(s, "beside"));
    assert_ne!(of_process(&session, "report").1, main);
}

#[test]
fn disabled_nodes_stay_so_across_sessions() {
    use plexure_core::command::NodeCommand;
    let path = script(
        "from plexure import node, bind\n\
         @node()\n\
         def first() -> int:\n    return 1\n\
         @node()\n@bind(x=first)\n\
         def second(x: int) -> int:\n    return x\n\
         @node(disable=True)\n\
         def never() -> int:\n    raise RuntimeError\n",
    );
    let disabled = |name: &'static str, is: bool| {
        move |s: &Snapshot| {
            !s.graph.nodes().is_empty()
                && matches!(node(s, name), NodeState::Disabled { .. }) == is
                && s.running.is_empty()
        }
    };
    let first = session(&path);
    wait_until(&first, |s| finished(s, "second"));
    assert!(matches!(node(&first.snapshot(), "never"), NodeState::Disabled { .. }));
    first.act(NodeCommand::Disable, "first").unwrap();
    wait_until(&first, disabled("second", true));
    assert!(first.act(NodeCommand::Enable, "never").is_err());
    assert!(first.act(NodeCommand::Disable, "nothing").is_err());
    drop(first);

    let again = session(&path);
    let snapshot = wait_until(&again, disabled("second", true));
    assert_eq!(snapshot.disabled_nodes, ["first".to_owned()].into());
    again.act(NodeCommand::Enable, "first").unwrap();
    wait_until(&again, |s| finished(s, "second"));
}

fn journal(session: &Session, change: Option<JournalChange>) -> JournalReply {
    session.journal(JournalQuery { change })
}

#[test]
fn notes_are_kept_with_the_file_and_say_what_a_changed_code_cannot_restore() {
    let code = "
import plexure

@plexure.node()
def scaled(x: int, factor: int = 2) -> int:
    return x * factor
";
    let path = script(code);
    let first = session(&path);
    assert_eq!(journal(&first, None).notes, Ok(Vec::new()));
    let graph = first.snapshot().graph;
    let scaled = graph.nodes()[0].id;
    let values = plexure_core::journal::upstream_parameters(&graph, scaled)
        .into_iter()
        .map(|key| (graph.parameter_identity(key), Some("3".to_owned())))
        .collect();
    let note = Note {
        id: 0,
        node: "scaled".into(),
        created_ms: 0,
        text: "*odd*".into(),
        values,
    };
    let added = journal(&first, Some(JournalChange::Add(note.clone())));
    assert_eq!(added.changed, Some(Ok(())));
    journal(&first, Some(JournalChange::Add(note)));
    let notes = added.notes.unwrap();
    assert!(notes[0].created_ms > 0);
    let id = notes[0].id;
    let edit = JournalChange::Edit {
        id,
        text: "**even**".into(),
    };
    let notes = journal(&first, Some(edit)).notes.unwrap();
    assert_eq!(notes.len(), 2);
    // The newest first.
    assert!(notes[0].id > notes[1].id);
    journal(&first, Some(JournalChange::Delete { id: notes[0].id }));
    drop(first);

    let again = session(&path);
    let notes = journal(&again, None).notes.unwrap();
    assert_eq!(notes.len(), 1);
    assert_eq!((notes[0].id, notes[0].text.as_str()), (id, "**even**"));
    let restored = notes[0].restore(&again.snapshot().graph);
    assert_eq!(restored.problems, Vec::<String>::new());
    assert_eq!(restored.values.len(), 2);

    std::fs::write(&path, code.replace("factor: int = 2", "offset: int = 2").replace("x * factor", "x + offset")).unwrap();
    again.reload();
    let snapshot = wait_until(&again, |s| {
        s.graph.parameter_keys().iter().any(|&k| s.graph.parameter_label(k) == "scaled.offset")
    });
    let restored = notes[0].restore(&snapshot.graph);
    assert_eq!(
        restored.problems,
        [
            "`scaled.factor` is not a parameter of `scaled` any more",
            "`scaled.offset` is new: the note has no value of it",
        ]
    );
    assert_eq!(restored.values.len(), 1);

    std::fs::write(&path, code.replace("def scaled", "def other")).unwrap();
    again.reload();
    let snapshot = wait_until(&again, |s| names(s) == ["other"]);
    let restored = notes[0].restore(&snapshot.graph);
    assert_eq!(restored.node, None);
    assert_eq!(restored.problems, ["the node `scaled` is not there any more"]);

    let gone = JournalChange::Edit {
        id: 99,
        text: "x".into(),
    };
    let reply = journal(&again, Some(gone));
    assert_eq!(reply.changed, Some(Err("the note is not there any more".into())));
}

#[test]
fn tables_and_arrays_are_written_in_the_format_of_the_path() {
    let path = script(
        "
import numpy as np
import polars as pl
from plexure import node

@node()
def frame() -> pl.DataFrame:
    return pl.DataFrame({'n': [1, 2], 'name': ['a', 'b,c'], 'x': [0.1, None]})

@node()
def grid() -> np.ndarray:
    return np.array([[1.5, 2.0], [3.0, float('nan')]])
",
    );
    let Some(session) = exporting_session(&path) else {
        return;
    };
    let mut job = job_exporting("frame", "", vec![]);
    job.exports.push(export_of("frame", "{node}.parquet"));
    job.targets.push("grid".into());
    job.exports.push(export_of("grid", "{node}.tsv"));
    session.start_job(job).unwrap();
    let snapshot = wait_until(&session, |s| {
        s.jobs.first().is_some_and(|j| {
            j.finished() && j.exports.iter().all(|e| e.written + e.failed == 1)
        })
    });
    assert_eq!(snapshot.jobs[0].export_failures, []);
    let dir = path.parent().unwrap();
    let csv = std::fs::read_to_string(dir.join("frame.csv")).unwrap();
    assert_eq!(csv, "n,name,x\n1,a,0.1\n2,\"b,c\",\n");
    let parquet = std::fs::read(dir.join("frame.parquet")).unwrap();
    assert!(parquet.starts_with(b"PAR1") && parquet.ends_with(b"PAR1"));
    let tsv = std::fs::read_to_string(dir.join("grid.tsv")).unwrap();
    assert_eq!(tsv, "0\t1\n1.5\t2.0\n3.0\tnan\n");
}

#[test]
fn results_of_an_automatic_version_are_kept_while_the_code_is_the_same() {
    use plexure_core::database::{DatabaseQuery, TableAction, TableChange};
    const SOURCE: &str = "import pathlib\nimport plexure\n\n\
        def note():\n    with open(pathlib.Path(__file__).with_name('calls'), 'a') as file:\n        \
        file.write('x')\n\n\
        @plexure.node(persist=True, version='auto')\ndef double(n: int = 2) -> int:\n    \
        note()\n    return 2 * n\n";
    let path = script(SOURCE);
    let database = path.with_file_name("results.sqlite3");
    let session = Session::new(source(path.clone()).with_database(Some(database)));
    session.wait_loaded();
    let calls = || std::fs::read_to_string(path.with_file_name("calls")).unwrap_or_default();
    let reload_to = |source: &str, result: &str| {
        std::fs::write(&path, source).unwrap();
        session.reload();
        session.wait_loaded();
        wait_until(&session, |s| {
            s.running.is_empty()
                && matches!(node(s, "double"), NodeState::Done { output, .. } if output.text == result)
        });
    };
    let tables = || {
        let reply = session.database(DatabaseQuery { change: None }, false);
        let tables = reply.inventory.unwrap().tables;
        tables
            .into_iter()
            .filter(|t| t.node.as_deref() == Some("double"))
            .collect::<Vec<_>>()
    };
    reload_to(SOURCE, "4");
    assert_eq!(calls().len(), 1);

    let changed = SOURCE.replace("2 * n", "3 * n");
    reload_to(&changed, "6");
    assert_eq!(calls().len(), 2);
    // The rows of both versions are in one table.
    reload_to(SOURCE, "4");
    assert_eq!(calls().len(), 2);
    let found = tables();
    assert_eq!(found.len(), 1, "{found:#?}");
    assert_eq!((found[0].rows, found[0].actions()), (2, vec![TableAction::Prune]));

    let change = TableChange {
        action: TableAction::Prune,
        table: found[0].name.clone(),
    };
    let reply = session.database(
        DatabaseQuery {
            change: Some(change),
        },
        false,
    );
    assert!(matches!(&reply.outcome, Some(Ok(_))), "{:?}", reply.outcome);
    assert_eq!(tables()[0].rows, 1);
    reload_to(&changed, "6");
    assert_eq!(calls().len(), 3);
}

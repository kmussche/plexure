use assert_cmd::Command;
use axum::Router;
use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use http_body_util::BodyExt;
use plexure_cli::source::Source;
use plexure_cli::session::Session;
use plexure_cli::web;
use plexure_core::{NodeState, ParamKey, SetParameter, Snapshot};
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
    let tree = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../python");
    let source = Source::new(Some(path));
    if !tree.join("plexure/_plexure.abi3.so").exists() {
        return source;
    }
    let inherited = std::env::var_os("PYTHONPATH").unwrap_or_default();
    let paths = std::iter::once(tree).chain(std::env::split_paths(&inherited));
    source.with_env("PYTHONPATH", std::env::join_paths(paths).unwrap())
}

/// A session which has finished loading `path`.
fn session(path: &std::path::Path) -> Session {
    let session = Session::new(source(path.to_owned()), false);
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
    snapshot.graph.nodes.iter().map(|n| n.name.as_str()).collect()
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
    assert!(failure.message.starts_with("ZeroDivisionError"), "{failure:?}");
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
    set(&session, "slow.seconds", "30");
    set(&session, "slow.seconds", "0");
    // The new run finishes while the old one is still going.
    assert_eq!(result(&session, "slow"), ("0.0".into(), false));
    let snapshot = session.snapshot();
    assert!(snapshot.running.iter().any(|r| r.stale), "{snapshot:#?}");
}

#[test]
fn a_dying_worker_is_reported_and_reload_recovers() {
    let session = session(&script(MATHS));
    set(&session, "crash.code", "3");
    let snapshot = wait_until(&session, |s| s.error.is_some());
    assert!(snapshot.error.unwrap().contains("exited"));

    // Values survive a reload: unset, or the new worker crashes too (when it does
    // so before the check below, that fails).
    set(&session, "crash.code", "");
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

    std::fs::write(&path, MATHS.replace("2 * x", "3 * x")).unwrap();
    session.reload_if_changed();
    session.wait_loaded();
    assert_eq!(result(&session, "double").0, "15.0");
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
    let session = Session::new(source, false);
    session.wait_loaded();
    let error = session.snapshot().error.unwrap();
    assert!(error.starts_with("ModuleNotFoundError"), "{error}");
    assert!(error.contains("exited while importing"), "{error}");
}

#[test]
fn a_missing_interpreter_is_an_error() {
    let source = Source::new(Some("nodebook.py".into())).with_python("/does/not/exist");
    let snapshot = Session::new(source, false).snapshot();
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
    let router = web::router(Session::new(Source::default(), false));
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
    assert!(String::from_utf8(body).unwrap().contains("plexure"));
}

#[tokio::test]
async fn unknown_path_is_404() {
    assert_eq!(get("/does-not-exist").await.0, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn serves_the_state_with_initial_watch() {
    for watch in [false, true] {
        let session = Session::new(source(script(SAMPLE)), watch);
        session.wait_loaded();
        let router = web::router(session);
        let snapshot = snapshot_of(send(&router, request("GET", "/state.json")).await);
        assert_eq!(names(&snapshot), ["compute"]);
        assert_eq!(snapshot.error, None);
        assert_eq!(snapshot.watch, watch);
    }
}

#[tokio::test]
async fn reload_and_check_load_again() {
    let path = script(SAMPLE);
    let session = session(&path);
    let router = web::router(session.clone());
    let post = |path| request("POST", path);

    // Nothing changed: checking does not reload, reloading does.
    assert!(!snapshot_of(send(&router, post("/check")).await).loading);
    send(&router, post("/reload")).await;
    session.wait_loaded();
    assert_eq!(session.snapshot().graph_version, 2);

    let bigger = format!("{SAMPLE}\n@plexure.node()\ndef other() -> int:\n    return 1\n");
    std::fs::write(&path, bigger).unwrap();
    send(&router, post("/check")).await;
    session.wait_loaded();
    assert_eq!(names(&session.snapshot()), ["compute", "other"]);
}

#[tokio::test]
async fn parameters_are_only_accepted_as_json() {
    let session = session(&script(MATHS));
    let router = web::router(session.clone());
    let body = serde_json::to_string(&SetParameter {
        key: key(&session.snapshot(), "double.x"),
        text: Some("4".into()),
    })
    .unwrap();
    let post = |content_type: &str| {
        Request::builder()
            .method("POST")
            .uri("/parameter")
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
fn watch_flag_is_accepted() {
    for sub in ["ui", "web"] {
        let out = Command::cargo_bin("plexure")
            .unwrap()
            .args([sub, "--help"])
            .output()
            .unwrap();
        assert!(String::from_utf8_lossy(&out.stdout).contains("--watch"));
    }
}

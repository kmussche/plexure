use assert_cmd::Command;
use axum::Router;
use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use http_body_util::BodyExt;
use plexure_cli::source::Source;
use plexure_cli::web::{self, Session};
use plexure_core::LoadState;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};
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

fn sample_graph() -> plexure_core::Graph {
    let mut g = plexure_core::Graph::new();
    g.add_node("compute", None, vec![], "int").unwrap();
    g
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

/// Writes `sample_graph()` to a new JSON file.
fn sample_file() -> PathBuf {
    let path = tempdir().join("graph.json");
    std::fs::write(&path, sample_graph().to_json()).unwrap();
    path
}

/// Writes a "python" that fails with a traceback, like a script that cannot be imported.
fn failing_python() -> PathBuf {
    let path = tempdir().join("python");
    std::fs::write(
        &path,
        "#!/bin/sh\necho 'Traceback (most recent call last):' >&2\necho 'RuntimeError: boom' >&2\nexit 1\n",
    )
    .unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    path
}

async fn send(router: &Router, method: &str, path: &str) -> (StatusCode, Option<String>, Vec<u8>) {
    let res = router
        .clone()
        .oneshot(
            Request::builder()
                .method(method)
                .uri(path)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let status = res.status();
    let ctype = res
        .headers()
        .get(header::CONTENT_TYPE)
        .map(|v| v.to_str().unwrap().to_owned());
    let body = res.into_body().collect().await.unwrap().to_bytes().to_vec();
    (status, ctype, body)
}

async fn get(path: &str) -> (StatusCode, Option<String>, Vec<u8>) {
    let router = web::router(Session::new(Source::new(Some(sample_file())), false));
    send(&router, "GET", path).await
}

async fn state(router: &Router, method: &str, path: &str) -> LoadState {
    let (status, _, body) = send(router, method, path).await;
    assert_eq!(status, StatusCode::OK);
    LoadState::from_json(&String::from_utf8(body).unwrap()).unwrap()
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
async fn serves_graph_json() {
    let (status, ctype, body) = get("/graph.json").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(ctype.unwrap(), "application/json");
    let graph = plexure_core::Graph::from_json(&String::from_utf8(body).unwrap()).unwrap();
    assert_eq!(graph, sample_graph());
}

#[tokio::test]
async fn serves_state_with_initial_watch() {
    for watch in [false, true] {
        let router = web::router(Session::new(Source::new(Some(sample_file())), watch));
        let state = state(&router, "GET", "/state.json").await;
        assert_eq!(state.graph, sample_graph());
        assert_eq!(state.error, None);
        assert_eq!(state.watch, watch);
    }
}

#[tokio::test]
async fn reload_picks_up_changes_and_check_only_when_changed() {
    let path = sample_file();
    let router = web::router(Session::new(Source::new(Some(path.clone())), false));
    let first = state(&router, "GET", "/state.json").await;

    // Nothing changed: checking does not reload, reloading does.
    assert_eq!(state(&router, "POST", "/check").await, first);
    let again = state(&router, "POST", "/reload").await;
    assert_eq!(again.version, first.version + 1);
    assert_eq!(again.graph, first.graph);

    // After a change, checking reloads.
    let mut bigger = sample_graph();
    bigger.add_node("other", None, vec![], "str").unwrap();
    std::fs::write(&path, bigger.to_json()).unwrap();
    let changed = state(&router, "POST", "/check").await;
    assert_eq!(changed.version, again.version + 1);
    assert_eq!(changed.graph, bigger);
    assert_eq!(state(&router, "POST", "/check").await, changed);
}

#[tokio::test]
async fn load_errors_are_kept_in_the_state_and_recovered_from() {
    let path = sample_file();
    let router = web::router(Session::new(Source::new(Some(path.clone())), false));

    std::fs::write(&path, "{").unwrap();
    let broken = state(&router, "POST", "/reload").await;
    assert!(broken.error.unwrap().contains("invalid graph JSON"));
    // The previous graph stays.
    assert_eq!(broken.graph, sample_graph());

    std::fs::write(&path, sample_graph().to_json()).unwrap();
    assert_eq!(state(&router, "POST", "/reload").await.error, None);
}

#[tokio::test]
async fn broken_script_does_not_stop_the_server() {
    let source = Source::new(Some("nodebook.py".into())).with_python(failing_python());
    let router = web::router(Session::new(source, false));
    let state = state(&router, "GET", "/state.json").await;
    let error = state.error.unwrap();
    assert!(error.contains("Traceback"), "{error}");
    assert!(error.contains("RuntimeError: boom"), "{error}");
    assert!(state.graph.is_empty());
}

#[test]
fn missing_graph_file_fails() {
    let out = Command::cargo_bin("plexure")
        .unwrap()
        .args(["web", "/does/not/exist.json"])
        .assert()
        .failure();
    assert!(String::from_utf8_lossy(&out.get_output().stderr).contains("cannot read"));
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

#[test]
fn script_needs_a_working_python() {
    let source = Source::new(Some("nodebook.py".into())).with_python("/does/not/exist");
    let state = source.load_state(LoadState::default());
    assert!(state.error.unwrap().contains("cannot run"));
}

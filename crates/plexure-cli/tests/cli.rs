use assert_cmd::Command;
use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use http_body_util::BodyExt;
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

async fn get(path: &str) -> (StatusCode, Option<String>, Vec<u8>) {
    let res = plexure_cli::web::router(sample_graph())
        .oneshot(Request::get(path).body(Body::empty()).unwrap())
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
fn invalid_graph_file_fails() {
    let dir = std::env::temp_dir().join(format!("plexure-test-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("bad.json");
    std::fs::write(&path, "{").unwrap();
    let out = Command::cargo_bin("plexure")
        .unwrap()
        .arg("web")
        .arg(&path)
        .assert()
        .failure();
    assert!(String::from_utf8_lossy(&out.get_output().stderr).contains("invalid graph JSON"));
}

#[test]
fn script_needs_a_working_python() {
    let out = Command::cargo_bin("plexure")
        .unwrap()
        .env("PLEXURE_PYTHON", "/does/not/exist")
        .args(["web", "script.py"])
        .assert()
        .failure();
    assert!(String::from_utf8_lossy(&out.get_output().stderr).contains("cannot run"));
}

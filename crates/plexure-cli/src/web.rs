//! Static file server for the embedded web bundle.

use axum::Router;
use axum::http::{StatusCode, Uri, header};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use plexure_core::Graph;
use rust_embed::Embed;
use std::net::SocketAddr;
use tokio::net::TcpListener;

/// The wasm bundle, embedded at compile time.
#[derive(Embed)]
#[folder = "$PLEXURE_WEB_DIST"]
struct Assets;

async fn serve_asset(uri: Uri) -> Response {
    let path = match uri.path().trim_start_matches('/') {
        "" => "index.html",
        path => path,
    };
    match Assets::get(path) {
        Some(file) => (
            [(header::CONTENT_TYPE, file.metadata.mimetype().to_owned())],
            file.data.into_owned(),
        )
            .into_response(),
        None => StatusCode::NOT_FOUND.into_response(),
    }
}

/// Router serving the web UI, which fetches `graph` from `/graph.json`.
pub fn router(graph: Graph) -> Router {
    let json = graph.to_json();
    Router::new()
        .route(
            "/graph.json",
            get(move || async move { ([(header::CONTENT_TYPE, "application/json")], json) }),
        )
        .fallback(serve_asset)
}

/// Serves the web UI showing `graph` on `addr` until Ctrl-C.
pub async fn serve(addr: SocketAddr, graph: Graph) -> std::io::Result<()> {
    let listener = TcpListener::bind(addr).await?;
    println!("Serving plexure on http://{}", listener.local_addr()?);
    axum::serve(listener, router(graph))
        .with_graceful_shutdown(async {
            let _ = tokio::signal::ctrl_c().await;
        })
        .await
}

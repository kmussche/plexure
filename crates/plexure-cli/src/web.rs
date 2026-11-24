//! Static file server for the embedded web bundle.

use crate::source::{Fingerprint, Source};
use axum::Router;
use axum::extract::State;
use axum::http::{StatusCode, Uri, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use plexure_core::LoadState;
use rust_embed::Embed;
use std::net::SocketAddr;
use std::sync::Arc;
use tokio::net::TcpListener;
use tokio::sync::Mutex;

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

/// What the server knows about the graph: the latest load of the source.
pub struct Session {
    source: Source,
    state: LoadState,
    /// Fingerprint of the source as of the latest load.
    loaded: Fingerprint,
}

impl Session {
    /// Loads `source` once. A failure is kept as the error of the state, to be shown
    /// in the UI. `watch` is what the UI starts out with.
    pub fn new(source: Source, watch: bool) -> Self {
        let loaded = source.fingerprint();
        let state = source.load_state(LoadState {
            watch,
            ..LoadState::default()
        });
        report(&state);
        Self {
            source,
            state,
            loaded,
        }
    }

    /// Loads the source again, keeping the previous graph if that fails.
    async fn reload(&mut self) {
        let loaded = self.source.fingerprint();
        let (source, previous) = (self.source.clone(), self.state.clone());
        // Importing a script can take a while, don't block the server on it.
        self.state = tokio::task::spawn_blocking(move || source.load_state(previous))
            .await
            .expect("loading does not panic");
        self.loaded = loaded;
        report(&self.state);
    }

    async fn reload_if_changed(&mut self) {
        if self.source.fingerprint() != self.loaded {
            self.reload().await;
        }
    }
}

fn report(state: &LoadState) {
    if let Some(error) = &state.error {
        eprintln!("error: {error}");
    }
}

type Shared = Arc<Mutex<Session>>;

fn json(body: String) -> Response {
    ([(header::CONTENT_TYPE, "application/json")], body).into_response()
}

/// Router serving the web UI. The UI fetches the state of the loaded graph from
/// `/state.json`; `POST /reload` loads the source again, `POST /check` only if the
/// source changed since the latest load (the UI calls it repeatedly to watch for
/// changes). `/graph.json` is the graph alone.
pub fn router(session: Session) -> Router {
    let shared: Shared = Arc::new(Mutex::new(session));
    Router::new()
        .route(
            "/graph.json",
            get(
                |State(s): State<Shared>| async move { json(s.lock().await.state.graph.to_json()) },
            ),
        )
        .route(
            "/state.json",
            get(|State(s): State<Shared>| async move { json(s.lock().await.state.to_json()) }),
        )
        .route(
            "/reload",
            post(|State(s): State<Shared>| async move {
                let mut session = s.lock().await;
                session.reload().await;
                json(session.state.to_json())
            }),
        )
        .route(
            "/check",
            post(|State(s): State<Shared>| async move {
                let mut session = s.lock().await;
                session.reload_if_changed().await;
                json(session.state.to_json())
            }),
        )
        .with_state(shared)
        .fallback(serve_asset)
}

/// Serves the web UI showing the graph of `session` on `addr` until Ctrl-C.
pub async fn serve(addr: SocketAddr, session: Session) -> std::io::Result<()> {
    let listener = TcpListener::bind(addr).await?;
    println!("Serving plexure on http://{}", listener.local_addr()?);
    axum::serve(listener, router(session))
        .with_graceful_shutdown(async {
            let _ = tokio::signal::ctrl_c().await;
        })
        .await
}

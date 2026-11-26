//! Static file server for the embedded web bundle.

use crate::session::Session;
use axum::extract::State;
use axum::http::{HeaderValue, StatusCode, Uri, header};
use axum::middleware::map_response;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use plexure_core::{
    COMMIT, COMMIT_HEADER, DirQuery, ImageQuery, OpenFile, PageQuery, Restore, SetParameter,
    SetTheme, ValueQuery,
};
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

/// The rows a [`PageQuery`] asks for, once the worker has them.
async fn table(State(session): State<Session>, Json(query): Json<PageQuery>) -> Response {
    let (sender, receiver) = tokio::sync::oneshot::channel();
    session.page(query, move |page| {
        let _ = sender.send(page);
    });
    match receiver.await {
        Ok(page) => Json(page).into_response(),
        Err(_) => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    }
}

/// The image an [`ImageQuery`] asks for, once the worker has it.
async fn image(State(session): State<Session>, Json(query): Json<ImageQuery>) -> Response {
    let (sender, receiver) = tokio::sync::oneshot::channel();
    session.image(query, move |image| {
        let _ = sender.send(image);
    });
    match receiver.await {
        Ok(image) => Json(image).into_response(),
        Err(_) => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    }
}

/// What a directory below the root contains.
async fn files(State(session): State<Session>, Json(query): Json<DirQuery>) -> Response {
    Json(session.list_dir(query)).into_response()
}

/// The part of a structured result a [`ValueQuery`] asks for.
async fn value(State(session): State<Session>, Json(query): Json<ValueQuery>) -> Response {
    let (sender, receiver) = tokio::sync::oneshot::channel();
    session.value(query, move |value| {
        let _ = sender.send(value);
    });
    match receiver.await {
        Ok(value) => Json(value).into_response(),
        Err(_) => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    }
}

fn state(session: &Session) -> Response {
    (
        [(header::CONTENT_TYPE, "application/json")],
        session.snapshot().to_json(),
    )
        .into_response()
}

/// Added to every response: the commit of the server, which the page compares with
/// its own, and that the bundle must not be used from a cache without asking, so that
/// reloading the page gets the one of this server.
async fn add_headers(mut response: Response) -> Response {
    let headers = response.headers_mut();
    headers.insert(COMMIT_HEADER, HeaderValue::from_static(COMMIT));
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-cache"));
    // Cross-origin isolation, without which a browser does not say how much memory
    // the page uses. Everything the page loads comes from here.
    headers.insert(
        "cross-origin-opener-policy",
        HeaderValue::from_static("same-origin"),
    );
    headers.insert(
        "cross-origin-embedder-policy",
        HeaderValue::from_static("require-corp"),
    );
    response
}

/// Router serving the web UI. The UI polls `/state.json` (a snapshot of the session)
/// and posts to `/parameter` (JSON, which browsers do not send cross-origin without
/// permission), `/reload`, or `/check` (reload if the file changed). Each answers
/// with a snapshot; loading and computing carry on in the background. `POST /table`
/// answers a page query with rows of a data frame, `POST /image` an image query with
/// the pixels of an image, `POST /value` a value query with part of a structured
/// result. `GET /stats` says how much memory is used. `POST /files` lists a directory below the root and
/// `POST /open` shows another file below it. `POST /theme` chooses the dark or light
/// theme, which figures are drawn for. `POST /restore` is how a browser
/// hands a new server what it stored of an earlier one.
pub fn router(session: Session) -> Router {
    Router::new()
        .route(
            "/state.json",
            get(|State(s): State<Session>| async move { state(&s) }),
        )
        .route(
            "/parameter",
            post(
                |State(s): State<Session>, Json(body): Json<SetParameter>| async move {
                    s.set_parameter(body.key, body.text);
                    state(&s)
                },
            ),
        )
        .route(
            "/reload",
            post(|State(s): State<Session>| async move {
                s.reload();
                state(&s)
            }),
        )
        .route(
            "/check",
            post(|State(s): State<Session>| async move {
                s.reload_if_changed();
                state(&s)
            }),
        )
        .route(
            "/theme",
            post(
                |State(s): State<Session>, Json(body): Json<SetTheme>| async move {
                    s.set_theme(body.dark);
                    state(&s)
                },
            ),
        )
        .route(
            "/open",
            post(
                |State(s): State<Session>, Json(body): Json<OpenFile>| async move {
                    s.open(&body.file);
                    state(&s)
                },
            ),
        )
        .route(
            "/restore",
            post(
                |State(s): State<Session>, Json(body): Json<Restore>| async move {
                    s.restore(body);
                    state(&s)
                },
            ),
        )
        .route(
            "/stats",
            get(|State(s): State<Session>| async move { Json(s.stats()) }),
        )
        .route("/files", post(files))
        .route("/table", post(table))
        .route("/image", post(image))
        .route("/value", post(value))
        .with_state(session)
        .fallback(serve_asset)
        .layer(map_response(add_headers))
}

/// Serves the web UI of `session` on `addr` until Ctrl-C.
pub async fn serve(addr: SocketAddr, session: Session) -> std::io::Result<()> {
    let listener = TcpListener::bind(addr).await?;
    println!("Serving plexure on http://{}", listener.local_addr()?);
    axum::serve(listener, router(session))
        .with_graceful_shutdown(async {
            let _ = tokio::signal::ctrl_c().await;
        })
        .await
}

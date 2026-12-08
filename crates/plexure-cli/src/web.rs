//! Static file server for the embedded web bundle.

use crate::control;
use crate::session::{RootAccess, Session};
use axum::extract::{Extension, Path, Query, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, Uri, header};
use axum::middleware::map_response;
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use flate2::Compression;
use flate2::read::GzDecoder;
use flate2::write::GzEncoder;
use futures_util::stream::{self, StreamExt};
use plexure_core::command::SessionKind;
use plexure_core::{
    ActionRequest, Batch, COMMIT, COMMIT_EVENT, COMMIT_HEADER, ExportQuery, LOG_EVENT, LogCursor,
    RUNS_EVENT, UiAction, UiQuery, UiReply,
};
use rust_embed::Embed;
use serde::Serialize;
use std::convert::Infallible;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::io::{Read, Write};
use std::net::SocketAddr;
use std::path::PathBuf;
use std::time::{Duration, UNIX_EPOCH};
use tokio::net::TcpListener;

/// The wasm bundle, embedded at compile time, every file gzipped (see `build.rs`).
#[derive(Embed)]
#[folder = "$PLEXURE_WEB_ASSETS"]
struct Assets;

/// Whether a request with these headers may be answered with gzipped content.
fn accepts_gzip(headers: &HeaderMap) -> bool {
    headers
        .get_all(header::ACCEPT_ENCODING)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .flat_map(|value| value.split(','))
        .any(|coding| {
            let mut parts = coding.split(';').map(str::trim);
            let name = parts.next().unwrap_or_default();
            // `q=0` means: not this one.
            let refused = parts
                .filter_map(|p| p.strip_prefix("q="))
                .any(|q| q.parse() == Ok(0.0_f32));
            name.eq_ignore_ascii_case("gzip") && !refused
        })
}

/// A file of the bundle, gzipped if the browser takes that. A browser which has it
/// is only told that it is unchanged.
async fn serve_asset(uri: Uri, headers: HeaderMap) -> Response {
    let path = match uri.path().trim_start_matches('/') {
        "" => "index.html",
        path => path,
    };
    let Some(file) = Assets::get(path) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let gzip = accepts_gzip(&headers);
    let hash: String = file.metadata.sha256_hash()[..16]
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    // The two representations are told apart.
    let tag = format!("\"{hash}{}\"", if gzip { "-gzip" } else { "" });
    let cached = [
        (header::ETAG, tag.clone()),
        (header::VARY, header::ACCEPT_ENCODING.to_string()),
    ];
    if headers
        .get(header::IF_NONE_MATCH)
        .is_some_and(|v| v.as_bytes() == tag.as_bytes())
    {
        return (StatusCode::NOT_MODIFIED, cached).into_response();
    }
    let kind = [(header::CONTENT_TYPE, file.metadata.mimetype().to_owned())];
    if gzip {
        let encoding = [(header::CONTENT_ENCODING, "gzip")];
        return (cached, kind, encoding, file.data.into_owned()).into_response();
    }
    // Hardly any client: decompressed as needed.
    let mut content = Vec::new();
    match GzDecoder::new(&*file.data).read_to_end(&mut content) {
        Ok(_) => (cached, kind, content).into_response(),
        Err(_) => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    }
}

/// What the user did, as an [`ActionRequest`] says: answered with a snapshot, or
/// with nothing if the action is one the UI does not wait for. Changing the root
/// (and saving jobs) is only done for those who may.
async fn action(
    State(session): State<Session>,
    Extension(access): Extension<Access>,
    headers: HeaderMap,
    Json(request): Json<ActionRequest>,
) -> Response {
    // Saving jobs writes the database of the script: only for who may change the
    // root too.
    if matches!(
        request.action,
        UiAction::ChangeRoot { .. }
            | UiAction::SaveJob { .. }
            | UiAction::DeleteJob { .. }
            | UiAction::ConfirmExports { .. }
            | UiAction::DiscardExports { .. }
    )
        && let Some(why) = refusal(&session, access, &headers)
    {
        return (StatusCode::FORBIDDEN, why).into_response();
    }
    let answers = request.action.answers_with_snapshot();
    let client = request.client;
    // Who may not change the root may only write files below it.
    let confined = refusal(&session, access, &headers).is_some();
    session.apply_confined(request, confined);
    if answers {
        snapshot_response(&session, Some(client))
    } else {
        StatusCode::NO_CONTENT.into_response()
    }
}

/// What the UI asks, as a [`UiQuery`] says, answered as [`UiReply::into_body`] has
/// it: binary replies as such, and frames compressed, as a drawing is large and
/// mostly one color.
async fn query(
    State(session): State<Session>,
    Extension(access): Extension<Access>,
    Query(asker): Query<Listener>,
    headers: HeaderMap,
    Json(query): Json<UiQuery>,
) -> Response {
    // Which UI asks: a plot may be shown in a context it made.
    let client = asker.client.unwrap_or_default();
    let refused = refusal(&session, access, &headers);
    let reply = if let (UiQuery::Folders(_), Some(why)) = (&query, refused) {
        // The directories outside the root are not told to who may not choose it.
        query.fail(why.into())
    } else {
        // Paths are then only those below the root.
        let confined = refused.is_some();
        let slow = query.slow();
        let (sender, receiver) = tokio::sync::oneshot::channel();
        let ask = move || {
            session.query_for(client, query, confined, move |reply| {
                let _ = sender.send(reply);
            });
        };
        if slow {
            if tokio::task::spawn_blocking(ask).await.is_err() {
                return StatusCode::INTERNAL_SERVER_ERROR.into_response();
            }
        } else {
            ask();
        }
        match receiver.await {
            Ok(reply) => reply,
            Err(_) => return StatusCode::INTERNAL_SERVER_ERROR.into_response(),
        }
    };
    let frame = matches!(reply, UiReply::Frame(_));
    let (binary, bytes) = reply.into_body();
    let kind = [(
        header::CONTENT_TYPE,
        if binary {
            "application/octet-stream"
        } else {
            "application/json"
        },
    )];
    if frame && accepts_gzip(&headers) {
        let mut encoder = GzEncoder::new(Vec::new(), Compression::fast());
        if let Ok(compressed) = encoder.write_all(&bytes).and_then(|()| encoder.finish()) {
            let encoding = [(header::CONTENT_ENCODING, "gzip")];
            return (kind, encoding, compressed).into_response();
        }
    }
    (kind, bytes).into_response()
}

/// The result of a run, encoded for a browser to compute with.
async fn data(State(session): State<Session>, Json(query): Json<ExportQuery>) -> Response {
    let (sender, receiver) = tokio::sync::oneshot::channel();
    session.export(query.run, move |data| {
        let _ = sender.send(data);
    });
    match receiver.await {
        Ok(data) => Json(data).into_response(),
        Err(_) => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    }
}

/// The media type of a file of the Pyodide distribution.
fn pyodide_type(name: &str) -> &'static str {
    match name.rsplit_once('.').map(|(_, extension)| extension) {
        Some("mjs" | "js") => "text/javascript",
        Some("wasm") => "application/wasm",
        Some("json") => "application/json",
        _ => "application/octet-stream",
    }
}

/// A file of the Pyodide distribution, which is not part of Plexure itself. They
/// are large, so a browser which has them is only told that they are unchanged.
async fn pyodide(
    State(session): State<Session>,
    Path(name): Path<String>,
    headers: HeaderMap,
) -> Response {
    // The distribution has no subdirectories.
    let plain = !name.starts_with('.') && !name.contains(['/', '\\']);
    let Some(path) = plain.then(|| session.pyodide_file(&name)).flatten() else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let found = tokio::task::spawn_blocking(move || {
        // Resolved, as another installation may have the same size and time.
        let path: PathBuf = path.canonicalize().ok()?;
        let meta = path.metadata().ok().filter(|m| m.is_file())?;
        let time = meta.modified().ok()?.duration_since(UNIX_EPOCH).ok()?;
        let mut hasher = DefaultHasher::new();
        (&path, meta.len(), time).hash(&mut hasher);
        Some((path, format!("\"{:x}\"", hasher.finish())))
    })
    .await;
    let Ok(Some((path, tag))) = found else {
        return StatusCode::NOT_FOUND.into_response();
    };
    if headers
        .get(header::IF_NONE_MATCH)
        .is_some_and(|v| v.as_bytes() == tag.as_bytes())
    {
        return (StatusCode::NOT_MODIFIED, [(header::ETAG, tag)]).into_response();
    }
    match tokio::task::spawn_blocking(move || std::fs::read(path)).await {
        Ok(Ok(content)) => (
            [
                (header::CONTENT_TYPE, pyodide_type(&name).to_owned()),
                (header::ETAG, tag),
            ],
            content,
        )
            .into_response(),
        _ => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    }
}

/// Whether a request with this `Host` header is for this machine, rather than for
/// a name which some other machine or web page made point here.
fn is_local_host(host: &str) -> bool {
    let name = match host.strip_prefix('[') {
        Some(rest) => rest.split(']').next().unwrap_or_default(),
        None => host.split(':').next().unwrap_or_default(),
    };
    name.eq_ignore_ascii_case("localhost")
        || name
            .parse::<std::net::IpAddr>()
            .is_ok_and(|ip| ip.is_loopback())
}

/// Who may change the root through this server, if not as the session says.
#[derive(Clone, Copy)]
struct Access(Option<RootAccess>);

/// Why a request with these headers may not choose the root, if it may not.
fn refusal(session: &Session, access: Access, headers: &HeaderMap) -> Option<&'static str> {
    let local = || {
        let host = headers.get(header::HOST).and_then(|h| h.to_str().ok());
        host.is_some_and(is_local_host)
    };
    match access.0.unwrap_or_else(|| session.root_access()) {
        RootAccess::Anyone => None,
        RootAccess::Local if local() => None,
        RootAccess::Local => Some(
            "the root can only be changed from this machine (see \
             `plexure web --allow-root-change`)",
        ),
        RootAccess::Nobody => Some("this server does not allow changing the root"),
    }
}

/// The least time between two snapshots sent as events, so that many quick changes
/// are told together.
const EVENT_INTERVAL: Duration = Duration::from_millis(20);

/// How soon a browser connects again after losing the stream of events.
const EVENT_RETRY: Duration = Duration::from_secs(1);

/// What is new in the records `of` gets, as events named `name`, whenever there
/// is something.
fn record_events<T: Serialize + Send + 'static>(
    session: Session,
    name: &'static str,
    of: fn(&Session, u64) -> Batch<T>,
) -> impl stream::Stream<Item = Event> {
    let changes = session.subscribe_logs();
    stream::unfold(
        (session, changes, LogCursor::default(), true),
        move |(session, mut changes, mut seen, mut first)| async move {
            loop {
                if !std::mem::take(&mut first) {
                    tokio::time::sleep(EVENT_INTERVAL).await;
                    changes.changed().await.ok()?;
                }
                // `None`: the server is shutting down.
                (*changes.borrow_and_update())?;
                let mut batch = of(&session, seen.after);
                // Other records are told from their start.
                if seen.after(batch.source) != seen.after {
                    batch = of(&session, 0);
                }
                if seen.take(&batch) {
                    let json = serde_json::to_string(&batch).expect("serializable");
                    let event = Event::default().event(name).data(json);
                    return Some((event, (session, changes, seen, false)));
                }
            }
        },
    )
}

/// Which UI listens to the events, or asks.
#[derive(serde::Deserialize)]
struct Listener {
    client: Option<u64>,
}

/// Says that a UI is gone once its stream of events is dropped: what it had
/// in view, and the contexts it made, go with it.
struct Present {
    session: Session,
    client: u64,
}

impl Drop for Present {
    fn drop(&mut self) {
        self.session.leave(self.client);
    }
}

/// Server-sent events: the commit of the server, then a snapshot of the session
/// (with the contexts the client made), right away and after every change, and
/// what is logged.
async fn events(
    State(session): State<Session>,
    Query(listener): Query<Listener>,
) -> impl IntoResponse {
    let client = listener.client;
    let present = client.map(|client| {
        session.join(client);
        Present {
            session: session.clone(),
            client,
        }
    });
    let changes = session.subscribe();
    let commit = Event::default()
        .event(COMMIT_EVENT)
        .retry(EVENT_RETRY)
        .data(COMMIT);
    let logs = record_events(session.clone(), LOG_EVENT, Session::logs);
    let runs = record_events(session.clone(), RUNS_EVENT, Session::runs);
    let snapshots = stream::unfold(
        (session, changes, true),
        move |(session, mut changes, first)| async move {
            if !first {
                // Changes while waiting are in the snapshot taken after.
                tokio::time::sleep(EVENT_INTERVAL).await;
                changes.changed().await.ok()?;
            }
            // `None`: the server is shutting down.
            (*changes.borrow_and_update())?;
            let snapshot = match client {
                Some(client) => session.snapshot_for(client),
                None => session.snapshot(),
            };
            let event = Event::default().data(snapshot.to_json());
            Some((event, (session, changes, false)))
        },
    );
    // It ends when both do.
    let events = stream::iter([commit])
        .chain(stream::select(snapshots, stream::select(logs, runs)))
        .map(move |event| {
            let _ = &present;
            Ok::<_, Infallible>(event)
        });
    Sse::new(events).keep_alive(KeepAlive::default())
}

/// The snapshot of the session, with the contexts `client` made.
fn snapshot_response(session: &Session, client: Option<u64>) -> Response {
    let snapshot = match client {
        Some(client) => session.snapshot_for(client),
        None => session.snapshot(),
    };
    (
        [(header::CONTENT_TYPE, "application/json")],
        snapshot.to_json(),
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

/// Router serving the web UI. The UI is told what to show by `GET /events` (a
/// stream of server-sent events with snapshots of the session and what is logged;
/// `/state.json` has the current snapshot). What the user does it posts to
/// `POST /action` (an [`ActionRequest`] as JSON, which browsers do not send
/// cross-origin without permission): loading and computing carry on in the
/// background, and all actions but those which only look for changes or forget
/// what was logged are answered with a snapshot. What the UI asks it posts to
/// `POST /query` (a [`UiQuery`]): rows of a data frame, images, frames of
/// interactive plots (compressed) and what plugins answer (in binary), parts of
/// structured results, files below the root, directories to choose the root from
/// and paths to pick from, where those are allowed. `GET /stats` says how much
/// memory is used. For computing browser nodes in the browser: `GET /browser` has
/// the sources to import, `POST /data` the result of a run to compute with, and
/// `GET /pyodide/FILE` the files of Pyodide.
pub fn router(session: Session) -> Router {
    routes(session, Access(None))
}

fn routes(session: Session, access: Access) -> Router {
    Router::new()
        .route(
            "/state.json",
            get(|State(s): State<Session>| async move { snapshot_response(&s, None) }),
        )
        .route("/events", get(events))
        .route(
            "/stats",
            get(|State(s): State<Session>| async move { Json(s.stats()) }),
        )
        .route(
            "/browser",
            get(|State(s): State<Session>| async move { Json(s.bundle()) }),
        )
        .route("/action", post(action))
        .route("/query", post(query))
        .route("/data", post(data))
        .route("/pyodide/{file}", get(pyodide))
        .layer(Extension(access))
        .with_state(session)
        .fallback(serve_asset)
        .layer(map_response(add_headers))
}

/// Serves the web UI of a session which something else holds, on a thread of its
/// own, for as long as the process runs. The root can be changed only from this
/// machine when listening there, as that of a session of a UI is not for others to.
pub fn serve_also(session: Session, addr: SocketAddr) -> Result<SocketAddr, String> {
    let failed = |e: std::io::Error| format!("cannot listen on {addr}: {e}");
    let listener = std::net::TcpListener::bind(addr).map_err(failed)?;
    listener.set_nonblocking(true).map_err(failed)?;
    let bound = listener.local_addr().map_err(failed)?;
    let access = if addr.ip().is_loopback() {
        RootAccess::Local
    } else {
        RootAccess::Nobody
    };
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .map_err(failed)?;
    std::thread::spawn(move || {
        let served = runtime.block_on(async move {
            let listener = TcpListener::from_std(listener)?;
            axum::serve(listener, routes(session, Access(Some(access)))).await
        });
        if let Err(e) = served {
            eprintln!("error: serving the web UI: {e}");
        }
    });
    Ok(bound)
}

/// Serves the web UI of `session` on `addr` until Ctrl-C.
pub async fn serve(addr: SocketAddr, session: Session) -> std::io::Result<()> {
    let closing = session.clone();
    let listener = TcpListener::bind(addr).await?;
    let url = format!("http://{}", listener.local_addr()?);
    println!("Serving Plexure on {url}");
    let commands = control::attach(session.clone(), SessionKind::Web, Some(url));
    axum::serve(listener, router(session.clone()))
        .with_graceful_shutdown(async move {
            let _ = tokio::signal::ctrl_c().await;
            // Else the streams of events, which never end by themselves, would be
            // waited for.
            session.end_subscriptions();
        })
        .await?;
    drop(commands);
    // Gives nodes which can be told to stop the time to, unless asked again.
    let closed = tokio::task::spawn_blocking(move || closing.close());
    tokio::select! {
        _ = closed => {}
        _ = tokio::signal::ctrl_c() => {}
    }
    Ok(())
}

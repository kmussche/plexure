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
    ActionRequest, AnnotateRequest, Batch, COMMIT, COMMIT_EVENT, COMMIT_HEADER, ChangeRoot, Demand,
    DirQuery, DocQuery, ExportQuery, FolderQuery, Folders, ForgetRecent, ImageQuery, InteractQuery,
    LOG_EVENT, LogCursor, NodeAction, OpenFile, PageQuery, PathQuery, PluginAllQuery, PluginQuery,
    RUNS_EVENT, Restore, RunAction, SearchQuery, SelectRow, SetParameter, SetPyodide, SetTheme,
    Shutdown, UiAction, UiQuery, UiReply, Unselect, ValueQuery,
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
/// is only done for those who may.
async fn action(
    State(session): State<Session>,
    Extension(access): Extension<Access>,
    headers: HeaderMap,
    Json(request): Json<ActionRequest>,
) -> Response {
    if matches!(request.action, UiAction::ChangeRoot { .. })
        && let Some(why) = refusal(&session, access, &headers)
    {
        return (StatusCode::FORBIDDEN, why).into_response();
    }
    let answers = request.action.answers_with_snapshot();
    session.apply(request);
    if answers {
        state(&session)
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
    headers: HeaderMap,
    Json(query): Json<UiQuery>,
) -> Response {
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
            session.query(query, confined, move |reply| {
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

/// The image an [`ImageQuery`] asks for, once the worker has it, as
/// [`ImageData::into_bytes`](plexure_core::ImageData::into_bytes) puts it.
async fn image(State(session): State<Session>, Json(query): Json<ImageQuery>) -> Response {
    let (sender, receiver) = tokio::sync::oneshot::channel();
    session.image(query, move |image| {
        let _ = sender.send(image);
    });
    match receiver.await {
        Ok(image) => (
            [(header::CONTENT_TYPE, "application/octet-stream")],
            image.into_bytes(),
        )
            .into_response(),
        Err(_) => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    }
}

/// What an interactive plot looks like after what an [`InteractQuery`] says was
/// done with it, as [`FrameData::into_bytes`] puts it; compressed, as a drawing is
/// large and mostly one color.
async fn interact(
    State(session): State<Session>,
    headers: HeaderMap,
    Json(query): Json<InteractQuery>,
) -> Response {
    let (sender, receiver) = tokio::sync::oneshot::channel();
    session.interact(query, move |frame| {
        let _ = sender.send(frame);
    });
    let Ok(frame) = receiver.await else {
        return StatusCode::INTERNAL_SERVER_ERROR.into_response();
    };
    let kind = [(header::CONTENT_TYPE, "application/octet-stream")];
    let bytes = frame.into_bytes();
    if accepts_gzip(&headers) {
        let mut encoder = GzEncoder::new(Vec::new(), Compression::fast());
        if let Ok(compressed) = encoder.write_all(&bytes).and_then(|()| encoder.finish()) {
            let encoding = [(header::CONTENT_ENCODING, "gzip")];
            return (kind, encoding, compressed).into_response();
        }
    }
    (kind, bytes).into_response()
}

/// What a plugin answers a [`PluginQuery`], as [`PluginReply::into_bytes`] puts it.
async fn plugin(State(session): State<Session>, Json(query): Json<PluginQuery>) -> Response {
    let (sender, receiver) = tokio::sync::oneshot::channel();
    session.plugin(query, move |data| {
        let _ = sender.send(data);
    });
    match receiver.await {
        Ok(data) => (
            [(header::CONTENT_TYPE, "application/octet-stream")],
            data.reply.into_bytes(),
        )
            .into_response(),
        Err(_) => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    }
}

/// What a plugin answers about all files the session keeps.
async fn plugin_all(State(session): State<Session>, Json(query): Json<PluginAllQuery>) -> Response {
    let (sender, receiver) = tokio::sync::oneshot::channel();
    session.plugin_all(query, move |data| {
        let _ = sender.send(data);
    });
    match receiver.await {
        Ok(data) => Json(data).into_response(),
        Err(_) => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    }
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

/// A file of the Pyodide distribution, which is not part of plexure itself. They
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

/// What a directory below the root contains.
async fn files(State(session): State<Session>, Json(query): Json<DirQuery>) -> Response {
    Json(session.list_dir(query)).into_response()
}

/// What there is to pick paths from in a directory: outside the root only for
/// those who may change it.
async fn browse(
    State(session): State<Session>,
    Extension(access): Extension<Access>,
    headers: HeaderMap,
    Json(query): Json<PathQuery>,
) -> Response {
    let confined = refusal(&session, access, &headers).is_some();
    match tokio::task::spawn_blocking(move || session.browse(query, confined)).await {
        Ok(listing) => Json(listing).into_response(),
        Err(_) => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    }
}

/// The docstring of a file below the root.
async fn doc(State(session): State<Session>, Json(query): Json<DocQuery>) -> Response {
    match tokio::task::spawn_blocking(move || session.file_doc(query)).await {
        Ok(doc) => Json(doc).into_response(),
        Err(_) => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    }
}

/// Which Python files there are below the root.
async fn search(State(session): State<Session>, Json(query): Json<SearchQuery>) -> Response {
    match tokio::task::spawn_blocking(move || session.search(query)).await {
        Ok(found) => Json(found).into_response(),
        Err(_) => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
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

async fn folders(
    State(session): State<Session>,
    Extension(access): Extension<Access>,
    headers: HeaderMap,
    Json(query): Json<FolderQuery>,
) -> Json<Folders> {
    Json(match refusal(&session, access, &headers) {
        None => session.folders(query),
        Some(why) => Folders {
            path: query.path.clone(),
            query,
            parent: None,
            entries: Err(why.into()),
        },
    })
}

async fn root(
    State(session): State<Session>,
    Extension(access): Extension<Access>,
    headers: HeaderMap,
    Json(body): Json<ChangeRoot>,
) -> Response {
    if let Some(why) = refusal(&session, access, &headers) {
        return (StatusCode::FORBIDDEN, why).into_response();
    }
    // One which cannot be used changes nothing, as the snapshot says.
    if let Err(error) = session.set_root(&body.root) {
        eprintln!("error: {error}");
    }
    state(&session)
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

/// Which UI listens to the events.
#[derive(serde::Deserialize)]
struct Listener {
    client: Option<u64>,
}

/// Says that a UI is gone once its stream of events is dropped.
struct Present {
    session: Session,
    client: u64,
}

impl Drop for Present {
    fn drop(&mut self) {
        self.session.leave(self.client);
    }
}

/// Server-sent events: the commit of the server, then a snapshot of the session,
/// right away and after every change, and what is logged.
async fn events(
    State(session): State<Session>,
    Query(listener): Query<Listener>,
) -> impl IntoResponse {
    let present = listener.client.map(|client| {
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
        |(session, mut changes, first)| async move {
            if !first {
                // Changes while waiting are in the snapshot taken after.
                tokio::time::sleep(EVENT_INTERVAL).await;
                changes.changed().await.ok()?;
            }
            // `None`: the server is shutting down.
            (*changes.borrow_and_update())?;
            let event = Event::default().data(session.snapshot().to_json());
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

/// Router serving the web UI. The UI is told what to show by `GET /events` (a
/// stream of server-sent events with snapshots of the session and what is logged;
/// `/state.json` has the current snapshot) and posts to `/parameter` (JSON, which browsers do not send
/// cross-origin without permission), `/reload`, or `/check` (reload if the file
/// changed) or `/changes` (only note whether it did). Loading and computing carry on
/// in the background. All but `/check` and `/changes`
/// answer with a snapshot. `POST /table` answers a page query with rows of a data
/// frame, `POST /image` an image query with the pixels of an image (in binary), `POST /value` a
/// value query with part of a structured result. `GET /stats` says how much memory
/// is used. `POST /files` lists a directory below the root, `POST /doc` gives a file's docstring, `POST /search` the files
/// below it, all or those which define nodes, `POST /doc` gives a file's docstring, and `POST /open` shows
/// another file below it, keeping the Python session of the one before, which
/// `POST /demand` says what a UI has in view,
/// `POST /confirm` confirms a call, `POST /cancel` asks a run to stop and `POST /resume` runs a node which was.
/// `POST /shutdown` ends. `POST /browse` lists a directory to pick a path from (outside
/// the root only where that may be changed), `POST /forget` removes a recent value of
/// a parameter. Where allowed, `POST /folders` lists the directories of
/// any directory and `POST /root` makes one the root. `POST /theme` chooses the dark or light theme, which
/// figures are drawn for. `POST /pyodide-mode` chooses whether browsers compute the
/// browser nodes. `POST /reset` gives all
/// parameters their defaults again. `POST /select` sets parameters from a row of a data frame and
/// `POST /unselect` unsets them. `POST /recompute` computes a node and what depends on it again,
/// and `POST /clear` removes what is stored of them. `POST /logs/clear` forgets what was logged,
/// `POST /runs/clear` the runs which ended. `POST /restore` is how a browser hands a new server what
/// it stored of an earlier one. For computing browser nodes in the browser:
/// `GET /browser` has the sources to import, `POST /data` the result of a run to
/// compute with, and `GET /pyodide/FILE` the files of Pyodide.
pub fn router(session: Session) -> Router {
    routes(session, Access(None))
}

fn routes(session: Session, access: Access) -> Router {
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
            "/forget",
            post(
                |State(s): State<Session>, Json(body): Json<ForgetRecent>| async move {
                    s.forget_recent(body.key, &body.value);
                    state(&s)
                },
            ),
        )
        .route("/browse", post(browse))
        .route(
            "/reset",
            post(|State(s): State<Session>| async move {
                s.reset_parameters();
                state(&s)
            }),
        )
        .route(
            "/select",
            post(
                |State(s): State<Session>, Json(body): Json<SelectRow>| async move {
                    s.select(body);
                    state(&s)
                },
            ),
        )
        .route(
            "/annotate",
            post(
                |State(s): State<Session>, Json(body): Json<AnnotateRequest>| async move {
                    s.annotate(body);
                    state(&s)
                },
            ),
        )
        .route(
            "/unselect",
            post(
                |State(s): State<Session>, Json(body): Json<Unselect>| async move {
                    s.unselect(body);
                    state(&s)
                },
            ),
        )
        .route(
            "/recompute",
            post(
                |State(s): State<Session>, Json(body): Json<NodeAction>| async move {
                    s.recompute(body);
                    state(&s)
                },
            ),
        )
        .route(
            "/cancel",
            post(
                |State(s): State<Session>, Json(body): Json<RunAction>| async move {
                    s.cancel(body.run);
                    state(&s)
                },
            ),
        )
        .route(
            "/demand",
            post(
                |State(s): State<Session>, Json(body): Json<Demand>| async move {
                    s.demand(body);
                    state(&s)
                },
            ),
        )
        .route(
            "/confirm",
            post(
                |State(s): State<Session>, Json(body): Json<RunAction>| async move {
                    s.confirm(body.run);
                    state(&s)
                },
            ),
        )
        .route(
            "/resume",
            post(
                |State(s): State<Session>, Json(body): Json<NodeAction>| async move {
                    s.resume(body);
                    state(&s)
                },
            ),
        )
        .route(
            "/clear",
            post(
                |State(s): State<Session>, Json(body): Json<NodeAction>| async move {
                    s.clear_results(body);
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
                StatusCode::NO_CONTENT
            }),
        )
        .route(
            "/changes",
            post(|State(s): State<Session>| async move {
                s.check_changes();
                StatusCode::NO_CONTENT
            }),
        )
        .route("/events", get(events))
        .route(
            "/runs/clear",
            post(|State(s): State<Session>| async move {
                s.clear_runs();
                StatusCode::NO_CONTENT
            }),
        )
        .route(
            "/logs/clear",
            post(|State(s): State<Session>| async move {
                s.clear_logs();
                StatusCode::NO_CONTENT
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
            "/pyodide-mode",
            post(
                |State(s): State<Session>, Json(body): Json<SetPyodide>| async move {
                    s.set_pyodide(body.mode);
                    state(&s)
                },
            ),
        )
        .route(
            "/shutdown",
            post(
                |State(s): State<Session>, Json(body): Json<Shutdown>| async move {
                    s.shutdown(&body.file);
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
        .route(
            "/browser",
            get(|State(s): State<Session>| async move { Json(s.bundle()) }),
        )
        .route("/action", post(action))
        .route("/query", post(query))
        .route("/data", post(data))
        .route("/pyodide/{file}", get(pyodide))
        .route("/files", post(files))
        .route("/doc", post(doc))
        .route("/search", post(search))
        .route("/folders", post(folders))
        .route("/root", post(root))
        .route("/table", post(table))
        .route("/image", post(image))
        .route("/interact", post(interact))
        .route("/value", post(value))
        .route("/plugin", post(plugin))
        .route("/plugin-all", post(plugin_all))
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
    println!("Serving plexure on {url}");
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

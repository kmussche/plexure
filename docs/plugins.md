# Design: plugins inside the monolith

Status: implemented, on `main`. See "As built" at the end for where the code differs
from the sketches below.

## Why

GStreamer (and, to a lesser degree, `plexure.ImGui`) was first added by
teaching every generic layer about it: three requests, three events, three
`Output` fields, six `Backend` methods, three web routes, three tab kinds, a
`ViewKind`, a `Content`/`Shown` of the command line, annotation names in the
Python binding, pipeline cases in the worker. The own code of GStreamer was about
4,400 lines; the 450 lines in about 30 other files are what makes the core
harder to read. `imgui` is a cargo feature with some 40 `cfg`s in core and UI.

Goal: optional integrations live in crates and Python packages of their own,
and the core knows no integration by name. Everything stays in this repository,
is built as one program and is tested by one `nix flake check`. Out of scope:
loading plugins at run time, third-party plugins, a stable plugin API. The
interface is internal and changes with the core, in the same commit.

## Shape

Two halves tied by one name (`gstreamer`, `imgui`):

* the **host half**, Rust, compiled in: type claims, the text for the command
  line, the egui views;
* the **worker half**, Python, in the same wheel (`plexure/ext/<name>/`), which
  the worker imports when a node of the graph is claimed by the plugin, so that
  `gi` or `imgui_bundle` stay optional.

```
plexure-cli      plexure-web (wasm)     plexure-py (native, emscripten)
   │   │             │   │                    │
   │   └──► plexure-ui ◄─┘                    │
   │           │                              │
   └───────────┴──► plexure-ext ◄─────────────┘     (ext: `ui` only for cli, web)
                      │   │
                      ▼   ▼
        plexure-gstreamer  plexure-imgui          (`ui` feature: depends on plexure-ui)
                      │   │
                      ▼   ▼
                    plexure-core
```

| crate | built for | features |
|---|---|---|
| `plexure-core` | all targets | none; knows `Plugin` and the registry, no plugin |
| `plexure-ui` | native, wasm32 | none; knows `UiPlugin`, no plugin |
| `plexure-gstreamer`, `plexure-imgui` | as their users | `ui` (off): the egui views, `plexure-ui` |
| `plexure-ext` | as its users | `gstreamer`, `imgui` (both default); `ui` passes on |
| `plexure-cli`, `plexure-web` | native; wasm32 | `gstreamer`, `imgui` → `plexure-ext`, always with `ui` |
| `plexure-py` | native abi3; emscripten | `gstreamer`, `imgui` → `plexure-ext`, never `ui` |

`plexure-ext` is the only place which lists plugins and has their features. Its
`register()` (called by `main` of the CLI, by the wasm entry point, by the
initialisation of the Python module and by tests) hands the pure halves to the
core; `ui_plugins()` makes the egui halves for `PlexureApp::new`.

Cargo unifies features within one invocation, so under `--workspace` the
`ui` feature reaches `plexure-py` too. What counts is the artifact, which is
built with `-p plexure-py`; the check for the boundary is `cargo tree -p
plexure-py` (no `egui`).

## The interface

### Core (`plexure-core/src/plugin.rs`), pure

```rust
pub trait Plugin: Send + Sync {
    fn name(&self) -> &'static str;
    /// Which return annotations (`Gst.Pipeline`) are results of the plugin, and
    /// what they are called in graphs.
    fn claims(&self) -> &'static [Claim];
    /// The command line: what `plexure show NODE` prints for the plugin's
    /// content (its own JSON), or how a node is shown.
    fn show(&self, host: &dyn ShowHost, run: RunId, query: &ShowQuery) -> Result<String, String>;
    /// Setters of nodes with this result take no part in the order (imgui).
    fn feedback(&self, _returns: &str) -> bool { false }
}
```

* `Claim { annotation: &str, module_prefix: &str, decorator: Option<&str> }`
  is data, so the binding (which only imports `plexure-core`) decides without
  calling Python.
* The registry is a process-wide `OnceLock`; `plugin::all()`, `plugin::get(name)`,
  `plugin::claim(annotation)`.
* `ViewKind::Plugin(PluginName)` replaces `ViewKind::Pipeline`; `PluginName`
  serializes as the name and is looked up in the registry when read (a graph
  naming a plugin which is not built in is rejected with that message).

### Wire (`protocol.rs`)

```rust
Request::Plugin { id, plugin, op, payload: Json }      // answered with
Event::Plugin  { id, content: Result<Json, String>, bytes }   // + `bytes` raw bytes
Output::plugin: BTreeMap<String, Json>                 // by plugin name
```

`Request::{Pipeline,Pipelines,Tap}`, `Event::{Pipeline,Pipelines,Tap}` and the
three `Output` fields are gone. The binary trailer already exists; it is kept
as `PluginReply { content, data: Vec<u8> }`. The session has one `Query::Plugin`
and one fan-out query (`Query::PluginAll`: every file's worker, parked ones too,
which the Pipelines panel needs). Backends take them as `UiQuery::Plugin` /
`PluginAll` in `Backend::ask`, the web server in `POST /query`, the control socket
`Content::Plugin`.

### Worker (`python/plexure/_plugin.py`)

```python
class WorkerPlugin:
    name: str
    def describe(self, node: int, result: Any, run: int) -> dict | None: ...  # Output.plugin[name]
    def handle(self, op: str, payload: dict, run: int | None) -> Reply: ...   # may run on a thread
    def forget(self, run: int) -> None: ...      # the engine dropped that run
    def shutdown(self) -> None: ...              # before the worker goes
```

`_worker.py` keeps a `plugins: dict[str, WorkerPlugin]`, imported on demand from
`plexure.ext.<name>`, and calls these hooks where it now has pipeline cases.
`@plexure.pipeline` (the decorator) moves to `plexure.ext.gstreamer`.

### UI (`plexure-ui/src/plugin.rs`)

```rust
pub trait UiPlugin {
    fn name(&self) -> &'static str;
    /// Tabs which are open: (key, title). Keys are persisted.
    fn tabs(&self) -> Vec<PluginTab>;
    fn show_tab(&mut self, host: &mut Host, ui: &mut Ui, key: &str);
    /// Panels (the Pipelines list), and what the outputs list shows for a result.
    fn panels(&self) -> &'static [Panel];
    fn show_panel(&mut self, host: &mut Host, ui: &mut Ui, panel: &str);
    fn output(&mut self, host: &mut Host, ui: &mut Ui, node: &str, output: &Output);
    fn open(&mut self, key: &str); fn close(&mut self, key: &str);
    fn poll(&mut self, host: &mut Host);          // replies arrived
    fn unload(&mut self); fn stop_waiting(&mut self);
    fn save(&self) -> Vec<(String, Json)>; fn restore(&mut self, entries: Vec<(String, Json)>);
}
```

`Tab::Plugin { plugin, key }` replaces `Tab::{Pipeline,Pipelines,Tap}`;
`PlexureApp` has no field for any plugin. `Host` is the narrow handle: send a
request (`request(op, payload)`), the snapshot, the theme, and the reusable
widgets (`ImageView::show_pixels`, the fullscreen button). Persisted state is
the existing entries of JSON by key.

### Interactive frame source (for ImGui)

`plexure.ImGui` rides on interactive plots. Core gets the concept instead of
the flag: `ImageInfo::imgui: bool` becomes `ImageInfo::source: Option<String>`
(plugin name of whoever draws frames), `Plugin::feedback` replaces
`returns == IMGUI` in `graph/edges.rs`, and input mapping and the painting of
draw data are the plugin's (`UiPlugin::frame`). Matplotlib stays built in.

## Rules which keep the boundary

* No core or `plexure-ui` source mentions `gstreamer`, `Gst`, `imgui` (a check,
  `scripts/check-boundaries.py`, run by a nix check). Python: nothing in
  `python/plexure/*.py` imports `plexure.ext`.
* The feature matrix is built: all plugins, none (`clippy-no-features`), and
  each alone; `plexure-py` has no `egui` in its tree.
* Tests, examples, spec and guide text of a plugin live with it.

## Plan

Each step compiles and passes its tests.

1. This document.
2. `plugin.rs` in core: trait, registry, `ViewKind::Plugin`, the envelope in the
   protocol, session, backends, web routes, control socket. GStreamer's types
   move to `plexure-gstreamer` and go over the envelope.
3. Worker: `WorkerPlugin`; `_pipeline`, `_tap`, `_gstmeta` to `plexure/ext/gstreamer/`.
4. UI: `UiPlugin`, `Tab::Plugin`; the three views to `plexure-gstreamer/src/ui/`.
5. `plexure-ext`, features, `register()`; nix variants.
6. ImGui: the frame source, then the move.
7. Boundary checks, spec, guide, agent skill.

## Open points

* Browsers (Pyodide) run no plugin: a browser node shown by one fails the import.
* `SCHEMA_VERSION` is increased by step 4 (tabs and saved entries change).

## As built

With named workers (`@node(worker=...)`) a plugin's worker half runs in each process which
has a node of it. A `PluginQuery` whose payload has a `run` goes to the worker of that run,
one without to the main worker; `plugin_all` asks every worker, so a file may have several
`FileReply`s.

Both plugins, `gstreamer` and `imgui`, are separated; the core and `plexure-ui` name
neither (`scripts/check-boundaries.py`, the nix check `boundaries`). Where the code
differs from the sketches above:

* One crate per plugin with a `ui` feature (`plexure-gstreamer`, `plexure-imgui`), not
  two. `cargo tree -p plexure-py` has no egui; under `--workspace` cargo unifies
  features, so `plexure-py` links it there. The check reads the manifests.
* The request is `Request::Plugin { id, plugin, what, payload }` (`op` tags requests);
  `PluginQuery` calls it `op`. There is no `Claim::decorator`: plugins make their own
  decorators of the generic `plexure.view(NAME)` (`plexure.ext.gstreamer.pipeline`).
* `Plugin` also has `view_label(entry)`, `notes(entry)` and `content(host, run, entry,
  options)`; `plexure show --option key=value` replaces `--play` and `--element`.
  `UiPlugin` also has `output`, `button`, `warning`, `receive`/`receive_all`, `sync`,
  `stop_waiting`, `unload`, `clear`, `forget_shown`, `shown_images`, `save`/`restore`
  and `drawing`; a panel has an icon.
* Fan-out over the workers of all files is `Session::plugin_all` with
  `PluginAllQuery { target }`, answered with a `FileReply` per file (the plugin reads
  the node names from it), `UiQuery::PluginAll` (`POST /query`).
* The interactive frame source of ImGui: `Claim::plot` (shown in the tab of a plot),
  `ImageInfo::source` (the plugin drawing the frames), `Frame::drawn` (the plugin's JSON
  and how many bytes come along), `InteractQuery::held` (what the UI holds, as the
  textures), `UiPlugin::drawing` and `FrameDrawing`. The worker has `Described::frames`,
  which `describe` returns for what draws frames, and `claimed_plugin(annotation)` of
  the binding, so that a node annotated with a claimed class needs no decorator.
* Tests of the views are in the plugin crates, with `plexure_ui::testing` (`Mock`,
  with `plugin_handler`/`plugin_all_handler` and `drawn_frame`).
* Public names moved: `plexure.pipeline` is `plexure.ext.gstreamer.pipeline`,
  `plexure.ImGui` is `plexure.ext.imgui.ImGui`. `SCHEMA_VERSION` is 25: the tabs of
  plugins are `Tab::Plugin`/`Tab::Panel` and what they keep is under the name of the
  plugin.
* Not done: a nix build of the whole package (the
  changes to `nix/` were evaluated, not built; CI has to), and Pyodide builds of the
  plugins (browsers run none).

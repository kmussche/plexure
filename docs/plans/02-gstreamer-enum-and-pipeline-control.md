# 02 GStreamer: properties show up, the pipeline control in Outputs follows the pipeline

## Goal
A pipeline shows its properties and inputs in the sidebar with every PyGObject, and the
pipeline control in the Outputs panel shows the real state, or an error, instead of
waiting for ever. The Pipelines tab already works.

## Findings
- The sidebar showed `AttributeError: 'EnumClass' object has no attribute
  '__enum_values__'`, and then the properties list and the inputs were missing. The
  cause is `_kind` in `python/plexure/ext/gstreamer/_pipeline.py`, which reads
  `spec.enum_class.__enum_values__`.
- With the dev shell (PyGObject 3.58, GStreamer 1.28.8) it works: there
  `spec.enum_class` is the Python enum class (`gi._enum.GEnumMeta`, an `IntEnum`),
  which has `__enum_values__` and can be iterated. In the environment of the error,
  `spec.enum_class` was the C struct `GObject.EnumClass` (`values`, `n_values`). The
  maintainer saw it with GStreamer 1.28.1, in an environment not known any more.
- The struct cannot be reached on 3.58 instead: `GObject.type_class_ref` gives a
  `TypeClass`, which `GObject.enum_get_value` refuses, and it is deprecated. So the
  code must take what `enum_class` is.
- The outline in Outputs (`pipeline_view::outline`) shows a spinner as long as
  `PipelineView::pipeline` is `None`, and never shows `PipelineView::error`. A query
  that fails leaves it spinning for ever.

## Decisions
- **Both shapes of `spec.enum_class`** (maintainer's decision): an enum class gives its
  members' `value_nick`, a `GObject.EnumClass` struct gives those of `values[:n_values]`.
  Duck-typed, not by version number. Flags (`GObject.TYPE_FLAGS`, if `_kind` handles them
  by then) the same way. Turned down: requiring a minimum PyGObject, since users
  install from pip or their distribution.
- **Test against GStreamer 1.28.1 from nix** (maintainer's decision): the flake gets
  GStreamer and its Python bindings at the version where the error was seen, so that the
  checks exercise it. See step 1.
- **One property's error spoils only that property** (maintainer's decision): an
  exception reading a property's kind or value makes it read-only text with the error as
  its tooltip; the other properties and the inputs still show.
- **A failed query shows ⚠ in the outline** (maintainer's decision): a warning icon in
  the header with the error as tooltip, state "unknown", and the next poll tries
  again, so it recovers on its own. Turned down: the error as text under the header
  (the outline is one row in the outputs).

## Steps
1. **GStreamer 1.28.1 in the flake.** `nix/ext/gstreamer.nix` takes `gst_all_1`,
   `pygobject3` and `gst-python` from a pinned package set instead of the main
   `pkgs`. Its users are `nix/devshell.nix`, `nix/checks/pytest.nix` and
   `nix/packages/plexure.nix`. Where it comes from:
   - [nixpkgs-multiverse](https://github.com/fzakaria/nixpkgs-multiverse) (the
     maintainer's suggestion) as a flake input. It does **not** index `gst_all_1.*` by
     version (its `mvs query versions gst_all_1.gstreamer` says nested sets are indexed
     only if `nix/nested-sets.nix` lists them), and NixHub has no 1.28.1 either (1.28.4
     to 1.28.7). So find the nixpkgs revision which had 1.28.1 (the history of
     `pkgs/development/libraries/gstreamer/core/default.nix`) and take the whole set at
     that revision (`multiverse.multiverse.${system}.at "<date or rev>"`).
   - If that is impractical (evaluation time, a ~378 MB nixpkgs tree, or no binary
     cache for it), a second plain input `nixpkgs-gstreamer` pinned at that revision
     does the same. Note the choice under `## Done`.
   - Whichever: the Python of the pinned set must be the one the bindings are built
     for. Check that `python3.withPackages` still mixes them with the main set, or take
     the whole Python environment of the GStreamer tests from it.
   - Check the closure size and that it comes from cache.nixos.org (no local build of
     GStreamer), and that `flake.lock` is the only other change. Ask the maintainer if
     either fails.
   - Write down which PyGObject that set has and which shape `spec.enum_class` takes
     there. If it is the enum class, the struct shape is only covered by the fake
     test below.
2. **The fix.** `_kind` (`_pipeline.py`) takes both shapes. `_properties` catches per
   property and returns `{"kind": "text", "writable": false, "error": ...}`. The model
   (`plexure-gstreamer/src/model.rs`) gets an optional `error` on a property, and the
   sidebar shows it as a tooltip.
3. **The outline.** `pipeline_view::outline` shows ⚠ and the error from
   `PipelineView::error` when there is no pipeline and an error. It goes on asking
   (`PipelineView::question` keeps polling after an error). Check that the transport
   buttons do not wait for a state either.

## Tests
- `tests/lib` (with the nix GStreamer): the choices of an enum property
  (`videotestsrc`'s `pattern`) under the pinned version, and `_kind` with a fake
  struct shaped like `GObject.EnumClass` (`values`, `n_values`, members with
  `value_nick`).
- `tests/lib`: a property whose reading raises leaves the others and the inputs listed.
- `plexure_ui::testing` mock: a `PipelineQuery` answered with an error shows ⚠ with its
  tooltip in the outline, and a later good answer shows the state again.

## Docs
- Spec "GStreamer pipelines": the outline shows errors; properties that cannot be read.
- `AGENTS.md` (the paragraph on the plugin `gstreamer`: "GStreamer comes from nix
  only") and `nix/ext/gstreamer.nix`'s comment: which version is pinned and why.

## Out of scope
Supporting several GStreamer versions in CI at once.

## Done
- Step 2 and 3 as planned: `_enum_nicks` in `_pipeline.py` takes the struct
  `GObject.EnumClass` (`values`, `n_values`), an iterable enum class, or
  `__enum_values__` (last, as it is deprecated in PyGObject 3.58); `_properties` makes a
  property whose reading or description raises read-only text with `error`
  (`Property::error`, a tooltip with a warning sign in the sidebar); the outline shows a
  warning sign with the error and "unknown" while there is no pipeline and an error.
  Polling continued after an error already, and the transport buttons are enabled
  without a state. Tests: `tests/lib/test_pipeline.py` (fake struct, a raising
  property), `plexure-gstreamer` UI test with a failing and then a good answer.
- Spec and AGENTS.md updated.

## Open
- Step 1 (GStreamer 1.28.1 in the flake) could not be done: nixpkgs never had 1.28.1.
  The history of `pkgs/development/libraries/gstreamer/core/default.nix` goes
  1.26.5, 1.26.11 (2026-03-16), 1.28.4 (2026-06-22), 1.28.5 ..., and NixHub lists the
  same, so neither nixpkgs-multiverse nor a second pinned nixpkgs can give 1.28.1.
  Overriding the source of the whole `gst_all_1` set would build GStreamer locally.
  Options: accept the nixpkgs version (the flake's 1.28.8 has the enum class shape, the
  struct shape is tested with a fake), or pin to 1.28.4 (the first 1.28) if the
  maintainer wants an older one. The comment of `nix/ext/gstreamer.nix` says so.

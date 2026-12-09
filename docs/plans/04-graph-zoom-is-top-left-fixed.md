# 04 The graph keeps its top-left corner when the tab is resized

## Goal
Resizing the Graph tab (dragging a splitter, docking or closing another panel, resizing
the window) does not change the zoom. The graph stays fixed at the top-left corner of the
tab, and more or less of it comes into view on the right and at the bottom. The same holds
after a restart in a window of another size. "Reset view" still fits the whole graph.

## Cause
`PlexureApp::show_graph` (`plexure-ui/src/lib.rs`) draws through
`egui::Scene::show(ui, scene_rect, ...)`. `scene_rect` is the part of the graph shown,
and the scene fits it into whatever rect the tab has (centred, keeping the aspect).
With a different size the same region is fitted again, so the zoom changes. It is
also saved and restored as that region (`persist.rs`, `view`), so a restart in another
window size changes the zoom too.

## Decisions
- **Top-left fixed, zoom kept** (maintainer's decision): when the tab's size changes,
  `scene_rect` keeps its `min` and its size is scaled by the same factor as the tab's
  size. Turned down: the zoom relative to the centre, which moves what the user looks
  at.
- **Restore keeps the zoom and the top-left too** (maintainer's decision): saved is
  the top-left corner and the zoom (points of the screen per unit of the graph), not the
  region. Turned down: fitting the saved region into the new tab (as today).
- `scene_rect == Rect::ZERO` still means "fit the whole graph" (first show, new file,
  "Reset view").

## Design
- `PlexureApp` gets the size of the tab when the graph was last drawn (`scene_size:
  Vec2`, not saved). In `show_graph`, before `Scene::show`, if `scene_rect` is not zero
  and `ui.available_size()` differs from `scene_size`, it sets
  `scene_rect = Rect::from_min_size(scene_rect.min, scene_rect.size() * new / old)`
  (per axis, so the aspect follows the tab and the scene does not centre). After it, it
  stores the size.
- Check that `Scene` does not change `scene_rect` itself when only the size changes
  (it updates it on pan and zoom). If it does, the adjustment goes after it, or the
  rect it reports is corrected.
- Saved view (`persist.rs`, the graph's `view`): `[x, y, zoom]` (top-left in graph
  units, zoom) instead of the rect. On restore, before the first draw, `scene_rect` is
  made from it and the tab size of that first frame. A view saved before the change is
  discarded by the bump. Bump `SCHEMA_VERSION`.
- The tests' direct setting of `scene_rect` (`tests.rs`) goes through a helper if the
  field changes meaning.

## Tests
`egui_kittest`:
- The same graph drawn in a tab of two widths (and two heights) has the same
  `graph_to_screen` scale and the same top-left point of the graph at the tab's top-left.
- Save and restore into a window of another size: same scale and top-left.
- "Reset view" after a resize still fits the whole graph.

## Docs
One sentence in the spec's graph section: resizing keeps the zoom and the top-left
corner.

## Done
As planned. `PlexureApp::keep_top_left` does the adjustment before `Scene::show` and applies a pending `restored_view` (saved view is now `[x, y, zoom]`, zoom computed from `scene_size`). `SCHEMA_VERSION` is 40.

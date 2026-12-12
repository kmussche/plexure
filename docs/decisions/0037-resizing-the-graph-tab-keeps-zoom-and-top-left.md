# 0037 Resizing the Graph tab keeps the zoom and the top-left corner

- Status: accepted
- Date: 2026-12-09
- Commit: fix: the graph keeps its zoom and top-left corner when its tab is resized or restored in another window

## Context
`egui::Scene` fits the region shown into whatever rectangle the tab has, so docking a
panel or resizing the window changed the zoom, and so did a restart in a window of
another size.

## Decision
- When the size of the tab changes, the region keeps its top-left corner and is scaled
  with the tab (`PlexureApp::keep_top_left`, before `Scene::show`).
- What is saved is `[x, y, zoom]`, the top-left corner and the zoom, not the region.
- "Reset view" still fits the whole graph.

## Alternatives
- Keeping the zoom around the centre: it moves what the user looks at.
- Restoring by fitting the saved region into the new tab, as before.

## Consequences
Anything which sets the view sets a region for the size the tab has; the adjustment for
other sizes is in one place.

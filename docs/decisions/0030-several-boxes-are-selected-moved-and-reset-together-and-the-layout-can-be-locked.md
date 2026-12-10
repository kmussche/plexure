# 0030 Several boxes are selected, moved and reset together, and the layout can be locked

- Status: accepted
- Date: 2026-12-10
- Commit: feat: select several boxes of the graph, move and reset them together, lock the layout

## Context
One box at a time could be selected and dragged, a stray drag on a box moved it, and the only
reset laid out the whole graph.

## Decision
- **Behave as people expect from graph editors** (draw.io, Figma, node editors) wherever this
  record does not say otherwise.
- **The selection is a set with a primary** (`highlight::GraphSelection`: boxes in the order of
  selection, and the one selected last, or the last which remains after taking one out). `Selection`
  stays the kind of one box. All selected boxes are drawn selected and move together; what is highlighted
  as related, and the views which follow the selection, follow the primary only. Turned down: a
  second selection only for moving, and highlighting the union of what the selected boxes relate to.
- **Clicks**: Shift or Ctrl (Cmd) adds a box or takes it out; a plain click selects only that box (the
  only one selected: unselects it); a click on empty space (the scene's own background, so not on a
  box, preview, edge or menu) and Escape clear; Ctrl+A selects every box, only while the pointer is over
  the graph and no text is edited. Dragging a box which is not selected selects it alone (in addition to the
  others with Shift or Ctrl) and moves it.
- **Rubber band** by Shift and a drag which starts on empty space: while it lasts the scene's
  `drag_pan_buttons` leave out the primary button, so the view does not pan; its release adds the boxes
  its rectangle touches. Turned down: the secondary button (it opens menus), and a plain drag drawing the band
  with another button panning.
- **A drag of a selected box moves every selected box by its delta**; each keeps its place (`placed`),
  and the open preview of a moved node moves by the same offset. Previews are not selectable.
- **The lock stops moving boxes only**: a locked box senses clicks only, so that its drag reaches the scene and pans.
  Selecting, the band, previews and the resets keep working (a reset is a command). The lock is one global,
  saved flag, off at first (`PlexureApp::graph_locked`, the lock button of the graph's bar).
- **Reset of the selection**: the right-click menu of a box ("Reset layout of selected"; a box which is
  not selected is selected alone first) and the bar's layout button, when two or more boxes are selected (it
  says so in its label and tooltip), forget the kept places of the selected boxes and lay out again
  with everything else fixed (`reset_selected_layout`); their open previews are put next to the node again.
  With one box or none the button resets all.
- **Saved** per file: all selected boxes in order, and the primary (`SCHEMA_VERSION` 43); boxes no longer in the
  graph are dropped.

## Consequences
- Rows of implicit parameters can be selected but have no box: they take part in the selection and in
  nothing which moves.
- Two parts depend on how egui hit-tests: a widget which senses only clicks above one which senses drags
  leaves the drag to the one below (the lock), and the scene's response is clicked only when nothing above it was.

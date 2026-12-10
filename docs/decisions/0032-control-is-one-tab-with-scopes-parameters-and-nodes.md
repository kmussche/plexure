# 0032 Control is one tab with Scopes, Parameters and Nodes

- Status: accepted
- Date: 2026-12-10
- Commit: feat: a Control tab with Scopes, Parameters and Nodes

## Context
With scopes a tree owned by the session (0031), the panel "Inputs & Outputs" had the
parameters and nodes of one scope, a "📑 Scopes" menu and a breadcrumb to choose which.
The tabs a user opened below scopes could only be seen in the tab bar, and moving one
meant a submenu. The maintainer asked for one place which shows the tree, the values of
the scope chosen in it and its results.

## Decision
- **One tab, three sections, one scroll area**: Scopes, Parameters (was Inputs) and Nodes
  (was Outputs), each a collapsible header with its buttons at the right, whose open state
  is saved in the global state (Scopes closed, the others open at first). The variant stays
  `Tab::Live`: saved layouts keep the panel where it is, and only the title changed. No
  splitter: it is what side panels of editors do, and the sections follow the width.
- **The tree is the view of scopes**: a dot of the scope's colour, the selected one
  strong, the tabs of this UI as leaves after the scopes. The header names the selected
  scope so that it shows while the section is closed. A click selects a scope or brings a
  tab to the front.
- **Moving is dragging onto a scope** (egui's drag payloads on the rows), also by "Move
  to…" in the context menu; dropping between rows does not reorder, siblings being sorted
  by name. Refusals are those of the session, checked first so that a refused target is not
  marked. Naming, renaming and deleting are in the context menu of a row (with a
  "+ New scope" button for the top level), as in file trees.
- **Texts say where a value comes from**: the path of the scope ("from /Default/tuning"),
  or "default" while there are several scopes; the bar of a tab says "as in the parameters".

## Alternatives
- Three tabs (Scopes, Parameters, Nodes): the three are read together, so they would
  need to be docked side by side.
- A splitter between them: fixed heights waste room in a narrow side panel; collapsing
  sections give it to what is open.
- Reordering by dropping between rows: siblings are sorted by name, so an order would
  need storing.

## Consequences
The menu and the breadcrumb are gone. Everything the tree does goes through the same
actions as before (`CreateScope`, `RenameScope`, `MoveScope`, `DeleteScope`, moving a
tab's `Fixed::scope`), so the session and protocol did not change. Tests find scope rows
by "go to NAME" and tab rows by "go to tab TITLE".

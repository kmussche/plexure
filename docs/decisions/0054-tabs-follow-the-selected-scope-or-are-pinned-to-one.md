# 0054 Tabs follow the selected scope, or are pinned to one

- Status: accepted
- Date: 2026-12-16
- Commit: feat: tabs follow the selected scope until they are pinned to one
- Replaces: 0031, where it says that a tab stays below the scope it was opened in

## Context
A tab stayed below the scope selected when it was opened. Looking at a node in another
scope took another tab, and the maintainer wanted the usual thing to be that what is open
shows the scope one works in.

## Decision
- A result tab **follows** the selected scope by default; it is **pinned** to one only on
  request ("📌 Pin", "📌 Pin values", "Duplicate tab", moving it to a scope). Unpinning
  drops the values it fixed: only pinned tabs have values.
- What is done in a following tab (a row selected, a plot's setter, Recompute, Confirm,
  Run) is done in the selected scope, not in the tab.
- Zoom, sort and plot settings belong to the tab, the same in every scope.
- The outputs open and close following tabs; the Tabs section lists the pinned ones.
- A following tab still is a context of its own, which sets nothing and which the UI
  moves below the selected scope; only what changes values or acts on a node names the
  selected scope (`PlexureApp::acting_context`). So demand, what is in front, browser
  nodes and metadata stay as they were.

## Alternatives
- Following tabs read from the context of the selected scope itself, without one of their
  own: the demand of lazy nodes, what is in front and the metadata of a scope (which a
  snapshot does not have) would each need a second way.
- Pinned by default, as before: the maintainer's choice was following.

## Consequences
- `Fixed::scope` of a saved tab is `None` while it follows (`SCHEMA_VERSION`).
- A thing can be open twice, following and pinned.

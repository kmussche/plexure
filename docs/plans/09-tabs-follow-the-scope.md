# 09 Tabs follow the selected scope, or are pinned to one

**Needs plan 08.**

## Goal
A tab shows its node in whatever scope is selected. Pinned, it stays with one scope.
Unpinned tabs are reached from the Nodes section, pinned ones from the Tabs section.

## Decisions
- Maintainer's decision: following is the default, pinning explicit.
- Maintainer's decision: "📌 Pin" (keep the current scope) and "📌 Pin values" are two
  buttons, and both pin the tab to a scope (see plan 10).
- What is done in a following tab (a row selected, a plot's setter, Recompute) is done
  in the selected scope.
- Zoom, sort and plot settings belong to the tab, the same in every scope.

## Design
`tab_values.rs` (`Fixed::scope` becomes optional), `dock.rs`, `scopes.rs`, saved tabs
(`SCHEMA_VERSION`). A new record replaces the tabs part of 0031.

## Tests
UI tests: selecting another scope moves the following tabs only; pin, unpin, restart.

## Docs
Spec "Values per tab" and "Scopes", guide.

## Done
As planned, with these details:
- "📌 Values" is now "📌 Pin values" and pins the tab; its fixed values and popup stay
  until pinned values become scopes. Unpinning drops them.
- A following tab keeps a context of its own, moved below the selected scope; what is done
  in it names the selected scope. `tab_values.rs`, `scopes.rs` and `table_view.rs` changed,
  `dock.rs` did not need to.
- A following tab's context menu says "Pin to scope…" instead of "Move to scope…".
- A pinned tab with no other mark is titled with "📌".
- Tabs of what a node displayed can be pinned too; tabs of stored results always follow.

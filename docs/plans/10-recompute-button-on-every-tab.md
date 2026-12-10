# 10 The recompute button on every result tab

**Needs plan 08** (every tab is a scope with a context of its own).

## Goal
The bar of a table, image, plot or value tab has its ⟳ Recompute button (and Confirm or
Resume where the node waits for them), whether or not the tab sets values. Today it is
there only when the tab has a context of its own or of a scope.

Example: the user opens the `spectrum` plot, sets nothing, and clicks ⟳ in the tab to
compute it again, without going back to the Nodes list.

## Findings
- The tab's bar is drawn by `tab_values.rs` (the "📌 Values" row). It calls `actions`
  (Confirm, Resume, Recompute, sending `UiAction::Recompute { node, context }`) only
  `if let Some(context) = fixed.context()`, which was `None` for tabs at the root
  without values.
- After plan 08 every open tab is a leaf scope with a context of its own, so the
  condition is always met. What is left is to remove it and to check the texts.
- `actions` already disables Recompute where there is nothing to compute (`computable`:
  not while waiting, idle or in the browser) and while offline. Confirm and Resume
  follow the node's state in the context.

## Decisions
- **What it does is what the Nodes list does** (by convention, unchanged): Recompute of
  the node in the tab's context, with what depends on it, without stored results;
  Confirm and Resume likewise. Contexts sharing the instance share the recomputation,
  as everywhere.
- **Always shown, disabled when it cannot act**, with the reason on hover. It is not
  hidden, and stays where it is in the bar.
- It is not for tabs of stored results or of what a node displayed, which have no
  values bar.

## Design
`tab_values.rs`: `actions` is called for every tab with a context, which after plan 08
is every open result tab. The hints say "with the values this tab shows". The debug note
next to it goes with plan 14.

## Tests
`egui_kittest`:
- a tab that sets no values has the button, and it sends `Recompute` with the tab's
  context;
- a blocked node shows Confirm in such a tab.

## Docs
Spec, the part on tabs: the bar's buttons on every result tab.

## Done
Mostly already true after plan 08: the condition on `fixed.context()` was always met.
What was left: `tab_values::bar` returned early for nodes with no parameters, so their
tabs had no bar. It now draws the actions alone there (no Values button). Test
`a_tab_without_values_has_recompute_and_confirm`; spec sentence updated.

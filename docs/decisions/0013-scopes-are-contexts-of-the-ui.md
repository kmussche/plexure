# 0013 Scopes are named contexts of the UI, not of the session

- Status: replaced by 0031
- Date: 2026-12-08
- Commit: feat: parameter scopes in the inputs and outputs

## Context
Users wanted named sets of values, in a tree under the root, chosen in the inputs panel
and shared by several tabs: like tabs with values (0011), but named and nested.

## Decision
- A scope is a context of the UI that sets only its own values, below its parent's: the
  tree of scopes is the tree of contexts, so nothing is merged in the UI. A tab with
  values is an unnamed child of the scope it was opened from.
- Only the scope shown and those tabs were opened from, with the scopes above them,
  have contexts (made by `sync_contexts`, 0011); the others are only kept. The one shown
  demands what the root computes, so that its outputs have values.
- Scopes are kept per file by the UI (by parameter identity) and per client on the web,
  as contexts are. They are not in the session: the command line keeps `--with`.
- Setting and "↺" change the scope's values and the context is set again with them; no
  `UnsetParameter`.
- Inherited values are shown weak, with where they come from, not gray: gray means "not
  in use" (0007).
- Deleting a scope moves what was below it, scopes and tabs, up to its parent, with
  their own values.
- A new scope is named before it is made.

## Consequences
Debug display, metadata editing and plugin tabs stay of the root. Sweeps run below the
root, not below a scope (0010): giving a sweep a scope would need the session to know the
scope's values. Scopes in the command line would need moving them into the session.

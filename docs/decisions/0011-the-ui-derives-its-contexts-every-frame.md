# 0011 The UI derives its contexts every frame

- Status: accepted; in part replaced by 0031 (fixed values of tabs, scopes of the UI)
- Date: 2026-12-08
- Commit: feat: parameter values fixed per tab

## Context
Tabs with values of their own (and later scopes, 0013) are contexts of the UI (0009).
Contexts have to be made, changed and dropped as tabs open, change and close, and made
again after reloads, restarts and reconnections, when the session has forgotten them.

## Decision
Nothing is sent on events. Every frame `PlexureApp::sync_contexts` works out which
contexts the open tabs (and scopes) need, compares that with what it told the session,
and sends only the differences: `DropContext`, `SetContext` parents first, then `Demand`
in them. Only values are saved (by parameter identity); context ids are not, as the
session has none after a restart. A row selected in a tab becomes fixed values of the tab
through the context's snapshot (`adopt_context_values`). The web page posts actions about
contexts other than the root one after the other (`UiAction::in_context`), as the server
needs a context before what is done in it.

## Alternatives
Sending on events (fixing a value, closing a tab, restoring): every path that changes
what is open would need its own code, and reloads and reconnections their own.

## Consequences
Anything new that needs a context only has to say so in what `sync_contexts` gathers.
Tabs of one thing are told apart by an instance number (`Target::instance`).
Metadata editing and debug display are disabled in tabs with values (root only, 0009).

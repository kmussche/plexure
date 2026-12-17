# 0059 Pinned values are a scope Plexure makes

- Status: accepted
- Date: 2026-12-16
- Commit: feat: "Pin values" pins a tab to a scope Plexure makes
- Replaces: 0054, where only pinned tabs have values of their own

## Context
Tabs could fix values of their own, a second place for values besides the scopes.

## Decision
"📌 Pin values" and "Duplicate tab" make a scope `pinned N` which sets the current values of
the parameters the node depends on, and pin the tab to it. Tabs have no values of their own.
The session cannot see saved tabs, so each UI says which scopes its tabs are pinned to and
which it released (`UiAction::UseScopes`), never on quitting. A made scope goes with its
last holder, unless it was renamed, has scopes below, is used by a job or has a client's
context below it. A UI which has it selected counts as using it (journal, 0062).

## Alternatives
- Fixed values of tabs beside scopes, as before: two ways to say the same.
- Keeping made scopes until deleted by hand: they pile up.

## Consequences
A row selected in a pinned tab sets it in the tab's scope, so it reaches the other tabs of
that scope. Renaming makes a made scope the user's; moving it does not.

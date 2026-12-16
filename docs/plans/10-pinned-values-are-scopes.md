# 10 "Pin values" makes a scope

**Needs plan 09.**

## Goal
"📌 Pin values" on a tab makes a scope below the tab's scope, named by Plexure, and pins
the tab to it. Its values are edited like those of any scope. Nothing using it any more,
it goes away.

## Decisions
- Maintainer's decision: "Pin values" is "Pin" to a scope Plexure makes; no fixed values
  of tabs besides.
- Maintainer's decision: such a scope is deleted when its last tab is closed or moved,
  unless it was renamed, has scopes below it or is used by a job. Quitting a UI keeps it.
- Maintainer's decision: the new scope sets the current values of the parameters the
  node depends on, so the tab stays as it is when the scope above changes.

## Design
Scopes are the session's and shared, tabs are each UI's: the session has to know which
made-up scopes a UI's saved tabs still use. A UI releases one when it closes or moves
the tab, not when it quits. Jobs and scopes below count as use. Removes `Fixed::values`
and the "📌 Values" popup.

## Tests
Session tests with two clients; UI tests of pin, duplicate, close, restart.

## Docs
Spec "Values per tab", "Scopes of the session"; guide.

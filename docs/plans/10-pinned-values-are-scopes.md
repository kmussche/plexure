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

## Done
As planned, with these details:
- The scopes are named `pinned N`. Making one does not select it; a tab pinned to one has
  an ✏ button in its bar which does, and shows the values the scope sets.
- A UI says which scopes its tabs are pinned to and which it released
  (`UiAction::UseScopes`), by an id it keeps in its stored state; the holders are kept with
  the scopes. A scope is also kept while a UI which is there has a context below it (two
  browser tabs share one stored state). A made scope above one which goes, goes too if
  nothing else keeps it.
- Renaming is what makes a made scope the user's; moving it does not.
- "Duplicate tab" makes a scope too; of a tab on a made scope, beside it rather than below.
- A tab's context sets nothing any more, and what is done in a pinned tab is done in its
  scope (a selected row, so, reaches the other tabs of that scope). The tabs' editors of
  values are gone, and with them `Dest`.
- A tab which is unpinned, or pinned or moved to where one of the same thing is open
  already, closes, and that one comes to the front.

# 0047 Each parameter control says: inherit, unset or a value

- Status: replaced by 0053
- Date: 2026-12-14
- Commit: feat: a parameter control says whether it inherits, is unset or has a value
- Replaces: 0044

## Context
A scope, and likewise a tab, can do three things with a parameter: take it from above, say
that it has no value, or set one. Reaching "no value" took two controls (the box of 0044,
then "×" or "unset"), which did not read as three states.

## Decision
The control itself says which of the three it is. A dropdown (choices, flags and `bool`)
begins with "Unset" and "Use parent: X" ("Use default: X" where nothing above sets it), and
picking any value sets it. Any other field has a button beside it which shows the state
and opens a menu of the three; while inherited the field is disabled. Tabs use the same
controls, where the parent is the tab's scope. What a field had before it was unset or
inherited is offered again by "Set a value", for as long as the UI runs.

## Alternatives
- A button cycling through the states: it does not say what the other states are.
- Plain text instead of a disabled field while inherited: the layout would move.

## Consequences
A dropdown sets a value in one go; a field has to be given the state first.

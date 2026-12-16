# 08 A parameter is unset only until it has a value

## Goal
A top-level scope starts with the defaults as values of its own; a scope below starts
with "Use parent". "Unset" is what a parameter without a default is until a value is
entered, and nothing offers it afterwards.

## Decisions
- Maintainer's decision: "Use default" is never the initial mode. Top-level scopes copy
  the default and set it; other scopes use the parent's value.
- Maintainer's decision: no unsetting once there is a value.
- Maintainer's decision: a copied default does not change when the default in the code
  does. It is copied the first time the file is loaded with the parameter.
- Maintainer's decision: parameters defined by nodes are treated the same: the default is
  copied when the node first gives one, and no longer follows what it computes.
- Maintainer's decision: a "Reset to default" button copies the current default again.
- A value which the limits or choices no longer allow (after a reload, or new choices of
  a node) gives way to the default, rather than leaving the parameter unset.

## Design
`plexure-core/src/scopes.rs` (copying the defaults, for new parameters too),
`engine/params.rs`, `UiAction::UnsetParameter` (only for "Use parent"),
`parameter_state.rs` (three states become two), `plexure set`. The saved scopes of a
file change shape. A new decision record replaces 0047 and part of 0031.

## Tests
Scope and engine tests of new scopes, reloads with new, changed and gone parameters;
UI tests of the controls.

## Docs
Spec "Scopes", "Scopes of the session", "Limits, choices and defaults"; guide.

## Done
As planned, with these details:

- Nothing takes a value away, so also: an empty field and `plexure set NAME=` change
  nothing (the latter is an error) and `set --unset` is gone; "Unselect" only ends the
  highlight; a null cell of a selected row and `setter` of `None` leave the parameter as it
  is.
- "Reset to default" is an icon button beside a control whose own value differs from the
  default; "Reset" in the header of Parameters does it for all of a top-level scope.
- Copies are made by the session when it publishes, so a results database is now written
  on the first load of a script with a default, not only on the first change.
- A typed value the limits refuse stays marked invalid; only one which the limits newly
  refuse gives way to the default.
- Kept scopes of earlier versions are read, without their "no value" entries.

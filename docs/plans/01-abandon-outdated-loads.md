# 01 Abandon outdated loads

## Goal
With "Reload automatically", saving while the file is still being imported starts over
with the new content at once, instead of after the outdated import, which is also shown
and starts computing.

## Decisions
- A load whose files changed since it started is ended and started again.
- A load which replaced an ended one is not ended by watching, so that saving again and
  again (autosave) cannot keep the file from ever loading. "Reload" is unaffected.

## Design
`Session::reload_if_changed` and `start_loading` (`plexure-cli/src/session.rs`).

## Tests
Session tests: a script whose import waits, changed during the load.

## Docs
Specification, "Reloading".

## Done
As planned.

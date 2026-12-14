# 08 Parameter controls which say: inherit, unset or a value

**Needs plan 02** (which it partly replaces).

## Goal

The box before each parameter goes. Each control itself says which of three things the
selected scope does: takes the value from above (the parent scope, or the default),
says there is **no value**, or sets one.

## What there is today

All three states exist: a scope lists a value, lists "no value" (`Scope::values` with
`None`), or does not list the parameter. An explicit "no value" already keeps what
depends on it from being computed. But reaching it takes two controls (tick the box,
then "×" or "unset"), which does not read as three states.

## Decisions

- One control per parameter says which of the three it is. (The maintainer.)
- Choices (enums, `Literal`, `choices=`, flags) and `bool` are a dropdown, whose first
  entries are "Unset" and "Use parent: X" ("Use default: X" where nothing above sets
  it). (The maintainer.)
- Everything else has a small icon button beside the field, which opens a menu of the
  three states, not a toggle which cycles. (The maintainer.)
- While inherited, the value is only shown: the field is disabled. (The maintainer
  left the choice between this and plain text; a disabled field keeps the layout still.)
  A dropdown stays enabled, as it is what changes the state.
- The value last entered is remembered while switching, for the session only, not saved.
  (The maintainer.)

## Design

- `plexure-ui/src/live_view.rs`: `set_box` goes; `editor` and its widgets take the three
  states (`choice_input`, `bool_input`, `text_input`, the path and recent buttons).
  The icon shows the state (and replaces the "from …" note or goes with it).
- Tabs use the same `editor` (`Dest`): there "inherit" is the value of the tab's scope.
- No change to the session, actions or storage (`UnsetParameter` is "inherit",
  `SetParameter` with no text is "unset").
- A decision record replacing 0044.

## Tests

`egui_kittest` for each kind of control and each state, in a child scope and in the only
one; the remembered value. Playwright helpers which tick the box first are changed.

## Docs

Spec (parameters, scopes), guide.

## Done

As planned. The record is 0047. The default an entry names is computed by the UI as the
engine computes it (`plexure_core::default_text`).

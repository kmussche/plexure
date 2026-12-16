# 0053 A parameter is unset only until it has a value

- Status: accepted
- Date: 2026-12-16
- Commit: feat: a parameter is unset only until it has a value
- Replaces: 0047, and in part 0031 ("set to no value", values of top-level scopes)

## Context
A scope could take a parameter from above, set a value, or say that it has none. "No
value" was rarely wanted and made every control say which of three states it was in, and
"Use default" as the first state made a scope change when the code did.

## Decision
- A top-level scope starts with the defaults as values of its own; a scope below starts
  with "Use parent". A copy does not change when the default in the code does. It is made
  when the scope first has the parameter, and for a parameter defined by a node when that
  first says a default in the scope. "Reset to default" copies the current one.
- No value is taken away, by any route: not by a control, the command line, a cleared
  field, a null in a selected row, "Unselect" or a plot's callback.
- A value which the limits or choices newly refuse (after a reload, or new ones of a node)
  gives way to the default. One typed and refused stays, marked invalid.
- The copies are made by the tree of scopes (`ScopeTree::copy_defaults`), not the engine,
  whose bare contexts inherit as before; the engine only ignores what would set no value.

## Alternatives
- Keeping "Unset" beside "Use parent": a state hardly anyone wants in every control.
- Following the default until a value is entered: results of a scope change with the code.
- Unselect restoring what was there before the row: the engine does not keep it.

## Consequences
- The database of results of a script with a default is written when it is first loaded.
- A parameter whose default the code removes keeps the value copied before.
- An optional value cannot be expressed by leaving a parameter without one.

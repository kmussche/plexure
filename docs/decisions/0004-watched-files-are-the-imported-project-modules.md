# 0004 Reloading watches the project modules the import loaded

- Status: accepted
- Date: 2026-12-07
- Commit: feat: watch the project modules a script imports for changes

## Context
"Highlight" and "reload" on change only looked at the script, not at the project's own
modules it imports.

## Decision
The worker reports, with `Loaded`, the `.py` files of the modules in `sys.modules` below
the script's directory, not in hidden directories, `site-packages` or `dist-packages`,
and not Plexure's: the same rule that chooses the sources sent to Pyodide, so there is
one rule for both. The list is taken right after the import succeeded; after an import
error the previous list is kept, so that fixing the module which broke the import is
noticed. The session keeps it as the fingerprint of the file (a missing file counts as a
change). Watching stays on the backends' timers.

## Alternatives
File system notifications (inotify): the timers were there and are cheap. Reloading only
the changed module (`importlib.reload`): a reload is a new worker, which is what keeps
the previous graph working when an import fails.

## Consequences
Modules imported later, inside a node function, are not watched; the guide says so.

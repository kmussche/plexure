# 09 Files which are not watched

**Needs plan 07.**

## Goal
`plexure.track_file(path, watch=False)`: a change of the file computes nothing by itself,
but results kept from before it are not used again. For a file which is written to all
the time (a log), or a node which takes long. What is shown and older than its file is
marked as outdated.

## Decisions
The maintainer asked for a file which counts for kept results without starting runs, and
agreed to this form:
- It is said per call in the code. A setting of the session for all files ("nothing,
  mark, recompute") was left for later: whether a run is worth it depends on the file
  and the node.
- What is shown stays, and is marked as outdated, with everything computed from it.
- Not for `Parameter[pathlib.Path]`, whose files stay watched.

## Design
- `protocol::Files` has two maps, `watched` and `unwatched`. Both have to hold for a kept
  result (memory, rows of `version="auto"`); only `watched` starts runs, in `check_files`
  and when a run ends.
- Where two results have different stamps of a file, what is computed from both has the
  one which does not hold, so that it is not taken to be up to date.
- `Snapshot::unwatched`: how these files are now. A state which has another stamp is
  outdated, which each view works out for the context it shows.
- Recompute of an outdated result also computes what is outdated upstream of it, as it
  would else be computed from that again.
- UI: a warning in the node's menu and a colored 🔄 in rows and tabs. `plexure show`
  prints it as a warning.

## Tests
Engine: no run, mark, lookup, conflict of stamps, Recompute, a node watching the same
file. Session with real files. UI: the mark. Pytest: what the worker reports.

## Docs
Specification, guide, stub, `AGENTS.md`, `examples/reloading.py`.

## Done
As planned. Worth knowing:
- The session is told of a change only when it makes another result outdated, not on every
  write, so that a log does not send a new state to the UI twice a second.
- Another scope, tab or job with the same values shares the result which is there, also
  an outdated one, as contexts do.
- The column `files` of tables of `version="auto"` has another form than in plan 07. Rows
  written by a build between the two give a warning and are computed again.
- Not marked: boxes in the graph, and results stored with a `version` given by hand, which
  do not go by files at all.

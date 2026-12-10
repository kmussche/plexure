# 0033 Jobs are declared in code by a call, identified by name, with problems on the job

- Status: accepted
- Date: 2026-12-10
- Commit: feat: jobs and exporters declared in the Python file with plexure.job

## Context
Jobs (0024, 0025) were made in the UI or on the command line and kept by the session. A
sweep or an exporter which belongs to the file (the pictures a script is meant to
produce for a set of values) had no place in it: whoever opened the file had to make
the job again. The maintainer wanted such jobs declared next to the nodes, listed with
the others, and changed where the file changes.

## Decision
- **A call at module level**, `plexure.job(name, targets=, confirmed=, axes=, exports=,
  base=, automatic=, parallel=)`, with the fields of `Job`. Axes and exports are dicts
  (so the order of the axes is the order of the keys), keyed by `Parameter` objects, nodes
  or labels (resolved like `plexure job NAME=` does) and nodes; values are a list (as
  entered, enum members by name), `plexure.Range(start, stop, step)`, `plexure.ALL` and
  `plexure.RECENT`; an export is a path (`""` the default pattern) or `plexure.Export(path,
  width=, height=)`. The call is no node or edge, so the graph does not change.
- **Both sweeps and exporters, and automatic ones**: a job of the code is a `Job` with
  `from_code`, never stored; those with `automatic` start like saved ones, the others
  are listed as idle ("not started") until run.
- **Identified by name**: the worker reports the jobs with `loaded` (`Event::Loaded::jobs`,
  `CodeJob`: a `Job` without id, and problems); `Jobs::set_code` replaces them by name on
  every load. An unchanged one goes on where it is, a changed one starts over keeping its
  id, a new one gets an id above every job's, one the file lost is ended. A saved job with
  the same name stays beside it; code jobs carry a mark instead of being renamed or
  hiding the saved one.
- **Problems on the job, not at import**: the binding resolves names when the file has
  been imported (`jobs_json`), so a `Parameter` bound after the call works, and reports
  what it finds wrong (not a node, a parameter bound to nothing, an unknown label, a value
  of the wrong type) as `problems`; the core adds those of `Job::resolve`. The job is
  listed with them and `run_job` refuses it. Wrongly typed arguments of the call itself
  (an empty name, a string where a list belongs, `parallel` below 1, half a size) raise.
- **Not changed or deleted there**: `SaveJob` and `DeleteJob` of a job of the code are
  refused; the UI and the command line offer run (`RunJob`, `plexure job run ID`), pause,
  resume and cancel, where cancel stops it and puts it back to idle instead of
  forgetting it. "Duplicate" in the Jobs panel opens the editor on a copy which is a job
  of the user's.
- **They run in the main scope** (`Job::scope` is `None`, whichever scope is main when
  they run, made if it is gone), and do not keep that scope from being deleted: a file's
  jobs must not pin the user's scopes.

## Alternatives
- A decorator on a function returning the targets, or a class: more ceremony for what is
  a list of names and values.
- Code winning over a saved job of the same name (hiding it), or refusing the saved one:
  either takes something away from the user without saying.
- Raising at import for a bad job, like `@bind`: a typo in a sweep would keep the whole
  file, and so every node, from loading.
- Ids in a range of their own: a counter over all jobs keeps them unique without a range
  to run out, and code jobs are never stored, so nothing remembers them across sessions.
- Choosing a scope from the code (`scope=`): scopes are the user's, named at run time;
  left for when there is a need.

## Consequences
- The file is the one place such a job changes; a reload is how an edit takes effect, and
  progress of an unchanged job survives it.
- Plans which show the pictures a job would write can read them from the same status:
  `JobStatus::job` has `exports` and `from_code`.
- Pyodide's engines see the extra field of `loaded` and ignore it.

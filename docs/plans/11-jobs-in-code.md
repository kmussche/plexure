# 11 Jobs and exporters defined in code

**Needs plan 08** (jobs have a scope; `/Default`).

## Goal
Jobs (sweeps and exporters) can be declared in the Python file, next to the nodes. Such a
job is listed in the Jobs tab and by `plexure job`, marked as being from the code; it can
be started, paused, resumed and cancelled, but not edited or deleted there (the file is
where it changes). Jobs made in the UI or by the command line stay as they are.

```python
method = plexure.Parameter[Method](default=Method.FFT)

plexure.job(
    "spectra",
    targets=[spectrum, summary],
    axes={method: plexure.ALL, "frequency": [1, 2, 5]},
    exports={spectrum: "{method}/f{frequency}/{node}.png"},
    parallel=2,
)
```

## Findings
- A job (`plexure-core/src/job.rs`, `Job`) is plain data: `name`, `targets` and
  `confirmed` by node name, `axes` (`Axis`: parameter `label` and `ty`, `Values::List |
  Range | AllChoices | Recent`), `automatic`, `parallel`, `exports` (`job/export.rs`,
  `Export`: node, path pattern, plot size), `base`. `Job::resolve` checks it against a
  graph and returns warnings (what is gone is dropped) or errors; `Job::export_problems`
  gives the reasons of bad patterns.
- Saved jobs are automatic jobs the session keeps in `plexure_jobs` (`results_db`), set
  with `Jobs::set_automatic`; `Jobs::set_graph` starts automatic jobs over on reload.
- The worker reports a successful import with `{"event": "loaded", "graph": …}`
  (`_worker.py`); what the binding keeps besides the graph (`node_choices()`,
  `node_transforms()`, …) is read there. `plexure.clear_graph()` empties the global
  state.

## Decisions
- **`plexure.job(name, …)`, a call at module level** (maintainer's decision), keyword
  arguments as the fields of `Job`: `targets` (node functions), `confirmed`, `axes` (a
  dict keyed by `Parameter` objects or by label, for implicit parameters), `exports` (a
  dict from node to path pattern, `""` for the default pattern, or to
  `plexure.Export(path, width=…, height=…)` for plots), `base`, `automatic=False`,
  `parallel=1`. Values of an axis: a list (entered as the UI would show them, enum
  members by name), `plexure.Range(start, stop, step)`, `plexure.ALL` (every choice),
  `plexure.RECENT`. Turned down: a decorator on a function returning the targets, and a
  class.
- **Both sweeps and exporters**, and `automatic` jobs, which start on reload like saved
  automatic ones.
- **Identified by name** across reloads; a name is unique among the jobs of the code (a
  second one with the same name is an error on the job, see below). **A saved job with
  the same name is kept beside it** (maintainer's decision): code jobs carry a "from
  code" mark in the Jobs tab and in `plexure job`, so they are told apart; nothing is
  renamed or hidden. Turned down: code winning (hiding the saved one) and refusing the
  saved one.
- **Problems are shown on the job, not at import** (maintainer's decision): the import
  succeeds whatever is wrong with a job; the job is listed with its problems (those of
  `Job::resolve` and `export_problems`, and those the binding finds: an object which is
  not a node, an unknown label) and cannot be started until the file is fixed. Turned
  down: raising at import like `@bind`. Python's own errors (wrong argument types) still
  raise, as any call does.
- **Not editable in the UI or CLI**: `SaveJob` and `DeleteJob` of a code job are refused.
  By convention the Jobs tab offers "Duplicate" on a code job, which opens the editor on
  a copy that is then a saved job like any other.
- **They run in `/Default`** (maintainer's decision, with plan 08): their combinations
  are contexts below the scope `/Default`, found by path and created if missing, so a
  renamed Default leaves code jobs on a new, empty `/Default`. Choosing a scope from code
  (`scope=`) is for later. "Duplicate" keeps the scope, which the copy may then change.
- The graph does not change: a job is not a node or edge.

## Design
- `plexure-py`: `job()` validates types and keeps `Job`s (as JSON, without ids) in the
  global state with their problems; `plexure.jobs()` returns them; `clear_graph()` drops
  them. Axes keyed by a `Parameter` take label and type from the graph; by label, the
  type is that of the parameter with that label if one exists (else a problem). Values
  become `Values` as text. `Range`, `ALL`, `RECENT`, `Export` in `python/plexure/`
  (re-exports and stubs).
- `_worker.py`: `loaded` gains `"jobs": plexure.jobs()`; the protocol's loaded event
  (`protocol.rs`) has `jobs: Vec<CodeJob>` (`Job` plus `problems: Vec<String>`), default
  empty.
- `job.rs`: `Job::from_code: bool` (not stored: saved jobs are never from code); their
  `Job::scope` (plan 08) is that of `/Default`, resolved on each load.
  `Jobs::set_code(engine, Vec<CodeJob>)` replaces the code jobs by name on each load: a
  job whose definition is unchanged keeps its id and progress; changed or new ones get
  ids (a range apart from saved ones, so that ids do not collide), removed ones are
  cancelled. Automatic code jobs start like saved ones. A job with problems is listed
  (`JobStatus::problems`) and `StartJob` refuses it.
- `session.rs`: on load, `set_code`; `SaveJob`/`DeleteJob` with a code job's id answer
  an error.
- `jobs_view.rs`: a "from code" mark (icon with tooltip "Defined in FILE"), fields read
  only, no Delete, a "Duplicate" button; problems shown like warnings now are.
- `command.rs`/`plexure job`: the listing marks code jobs; `--save`/delete of one is
  refused with a message.

## Tests
- Python (`tests/lib`): declaring jobs with each kind of axis and export; problems for a
  non-node target, an unknown label, a duplicate name; `clear_graph()` drops them.
- Rust: `Jobs::set_code` keeps an unchanged job's progress across a reload, cancels a
  removed one, starts automatic ones; `StartJob` refuses a job with problems;
  `SaveJob`/`DeleteJob` refused for code jobs (session test).
- `egui_kittest`: the Jobs tab marks a code job, has no delete for it, "Duplicate" opens
  the editor on a saved copy; a saved job with the same name is listed beside it.

## Docs
Spec "Jobs" and "Exports of jobs", guide (a section with the example above), an example
in `examples/` (run by the `examples` check), a decision record (jobs in code: a call,
identified by name, problems on the job).

## Done
Built as planned; the decision record is 0033. What differs:

- **Scope**: a job of the code has `Job::scope = None` (the main scope, whatever it is
  called when the job runs, `ensure_main` makes one if it is gone) instead of being found
  by the path `/Default`. The main scope is kept by id (plan 08), so a renamed Default
  keeps the code jobs; a load looks for `/Default` by name again, and the code jobs
  follow. They are left out of `Jobs::using`, so they do not keep the main scope from
  being deleted.
- **Ids**: no separate range. A code job gets an id above those of every job in the list
  and of code jobs which went (`Jobs::set_code`), and **a changed definition keeps its id**
  (it starts over) instead of getting a new one: identification is by name.
- **Idle state**: a code job which is not automatic is listed as idle (`JobStatus::idle`,
  "not started") until run; the plan did not say how a code job is started. New:
  `UiAction::RunJob { id }`, `Jobs::run`, `Session::run_job`, and `plexure job run|pause|
  resume ID` (the command line had no pause or resume before). `Jobs::cancel` of a code
  job stops it and makes it idle instead of forgetting it (UI "Cancel", `plexure job
  --cancel`); `DeleteJob`/`SaveJob` are refused (`IN_THE_CODE`), also for a `Job` with
  `from_code` set. Cancel of one of the code is the only "end" there is; there is no
  Dismiss.
- **Where names are resolved**: not in `job()` but in `jobs_json()`, once the file has
  been imported, so a `Parameter` bound after the call, or a node defined after it, works.
  `job()` checks only Python's own types. Labels are resolved like `plexure job NAME=`
  does (`command::resolve_parameter`: the label, or `node.input`), a node defining a
  parameter may also be the key, and a value which is not of the parameter's type but is a
  `str` is passed on as typed (the core checks it against the limits and says so on the
  job). `plexure.Export` also takes both `width` and `height` (200 % dpi, as the export
  window), and `plexure.jobs()` returns what the worker reports.
- The plan's "fields read only" in the Jobs tab became a read-only summary of the
  definition under the row (what it computes, the axes and their values, the exports),
  since the editor is never opened on a code job; "Duplicate" gives "NAME (copy)", not
  automatic.
- The guide's test harness (`tests/lib/test_guide.py`) now gives parameters with choices
  (enums, `Literal`) their default, which the new example needs.
- `SCHEMA_VERSION` and `FORMAT` are unchanged: nothing of a code job is saved (and
  `Job::from_code` is not written when false).
- Plan 13 can show the previews of the exports of a code job from
  `JobStatus::job.exports` with `JobStatus::job.from_code`, read only.

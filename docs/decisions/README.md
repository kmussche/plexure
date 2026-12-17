# Decisions

Records of decisions about Plexure's design which are worth knowing before changing it:
what was decided, why, what else was considered and what follows from it. What Plexure
does is in `docs/specification.md`, how the code is cut in `docs/architecture.typ`; this
directory has the reasons.

A record is written once and not kept up to date: it says what was decided then. When a
decision changes, write a new record which says which one it replaces, and set the old
one's status to `replaced by NNNN`, changing nothing else in it. Where a record and the
code differ, the code is right.

## Writing one

A file `NNNN-short-title.md`, numbered on from the last, with:

```markdown
# NNNN Title: the decision in a few words

- Status: accepted | replaced by NNNN
- Date: YYYY-MM-DD
- Commit: the subject of the commit which built it

## Context
What had to be decided, and what constrained it.

## Decision
What was decided, as built.

## Alternatives
What else was considered, and why not (leave out if there was nothing).

## Consequences
What follows from it: rules others must keep, limits accepted, what was left for later.
```

Plans (`docs/plans/`) end in records: when a set of plans is finished, its decisions,
with what changed while building them, are recorded here.

## Records

| # | Decision |
|---|----------|
| [0001](0001-edge-kinds-describe-themselves.md) | What an edge kind means to the user is said by `EdgeKind` |
| [0002](0002-clear-replaces-a-table-that-no-longer-fits.md) | Clear replaces a `persist` table that no longer fits |
| [0003](0003-float-formats-in-rust.md) | Float formats are applied in Rust, to the cell text |
| [0004](0004-watched-files-are-the-imported-project-modules.md) | Reloading watches the project modules the import loaded |
| [0005](0005-plot-layout-is-kept-while-navigating.md) | Interactive plots keep their layout while navigating |
| [0006](0006-transforms-are-attributes-of-inputs.md) | Transforms are an attribute of an input |
| [0007](0007-an-unused-parameter-is-a-branch-not-chosen.md) | An unused optional parameter is a branch not chosen |
| [0008](0008-the-database-explorer-decides-from-names.md) | The database explorer decides from names and bookkeeping only |
| [0009](0009-contexts-with-results-shared-by-instance.md) | Contexts: one engine, results shared by instance (root part replaced by 0031) |
| [0010](0010-sweeps-are-background-contexts.md) | Sweeps are background contexts of the session (replaced by 0024) |
| [0011](0011-the-ui-derives-its-contexts-every-frame.md) | The UI derives its contexts every frame (fixed values replaced by 0031) |
| [0012](0012-overrides-are-hidden-contexts.md) | Overrides in bindings are hidden contexts |
| [0013](0013-scopes-are-contexts-of-the-ui.md) | Scopes are named contexts of the UI, not of the session (replaced by 0031) |
| [0014](0014-the-name-is-plexure-in-text.md) | The name is written Plexure in text |
| [0015](0015-column-widths-are-fitted-to-the-rows-in-view.md) | Column widths are kept per tab and fitted to the rows in view |
| [0016](0016-graph-marks-show-the-values-of-the-outputs.md) | Marks on graph nodes show the values of the Outputs |
| [0017](0017-plotnine-compositions-have-an-annotation-of-their-own.md) | plotnine compositions have an annotation of their own |
| [0018](0018-statistics-are-counted-by-the-ui.md) | Statistics of compute times are counted by the UI from run records |
| [0019](0019-tab-titles-are-short-with-details-on-hover.md) | Result tabs have short titles, details on hover, colours by scope |
| [0020](0020-temporal-values-are-formatted-in-rust-with-jiff.md) | Temporal values travel as integers and are formatted in Rust with jiff |
| [0021](0021-plot-overrides-apply-to-interactive-plots-only.md) | Layout and aspect overrides apply to interactive plots only |
| [0022](0022-graph-previews-are-opened-by-their-own-button.md) | Previews in the graph are opened by their own button |
| [0023](0023-metadata-tables-are-vertices-of-the-graph.md) | Metadata tables are vertices of the graph; stored results a row of their node |
| [0024](0024-jobs-are-background-contexts-and-write-exports.md) | Jobs are background contexts, kept in the database, and write exports (replaces 0010) |
| [0025](0025-exports-never-overwrite-silently.md) | Exports are relative to a base directory, unique by placeholders, never overwrite silently |
| [0026](0026-lost-runs-are-found-by-asking-the-worker.md) | Lost runs are found by asking the worker, not by a timeout |
| [0027](0027-tables-are-drawn-by-one-widget-over-a-trait-for-rows.md) | Tables are drawn by one widget over a trait for rows |
| [0028](0028-a-capped-queue-of-runs-ordered-by-what-is-in-front.md) | A capped queue of runs, ordered by what is in front |
| [0029](0029-the-graph-is-laid-out-in-layers-and-places-are-kept.md) | The graph is laid out in layers; the place of every box is kept |
| [0030](0030-several-boxes-are-selected-moved-and-reset-together-and-the-layout-can-be-locked.md) | Several boxes are selected, moved and reset together, and the layout can be locked |
| [0031](0031-scopes-are-a-tree-of-values-owned-by-the-session-and-tabs-are-leaves.md) | Scopes are a tree of values owned by the session, and tabs are leaves (replaces 0013, parts of 0009, 0011, 0024; paths and "↺" replaced by 0043, 0044; where tabs stay by 0054) |
| [0032](0032-control-is-one-tab-with-scopes-parameters-and-nodes.md) | Control is one tab with Scopes, Parameters and Nodes (tabs in the tree replaced by 0042) |
| [0033](0033-jobs-are-declared-in-code-by-a-call-identified-by-name-with-problems-on-the-job.md) | Jobs are declared in code by a call, identified by name, with problems on the job |
| [0034](0034-one-in-app-picker-of-our-own-for-every-path.md) | One in-app picker of our own for every path |
| [0035](0035-debug-display-is-turned-on-in-a-scope-and-holds-below-it.md) | Debug display is turned on in a scope and holds below it (replaces the main-scope part of 0031) |
| [0036](0036-gstreamer-enums-in-both-shapes-and-errors-stay-local.md) | GStreamer enumerations are read in both shapes, and an error stays where it is |
| [0037](0037-resizing-the-graph-tab-keeps-zoom-and-top-left.md) | Resizing the Graph tab keeps the zoom and the top-left corner |
| [0038](0038-an-export-of-a-tab-is-a-job-of-the-tabs-scope.md) | An export of a tab is a job of the tab's scope, not of the tab |
| [0039](0039-the-log-follows-the-selection-and-records-carry-their-run.md) | The Logging tab follows the selected node, and records carry their run |
| [0040](0040-plexure-parameters-is-the-parameter-set-of-the-run.md) | `plexure.Parameters` is the parameter set of the run |
| [0041](0041-a-default-of-a-dict-of-choices-may-be-its-key.md) | The default of a dict of choices may be its label, and a label wins |
| [0042](0042-the-scopes-tree-has-only-scopes-and-tabs-have-a-section.md) | The Scopes tree has only scopes, and tabs have a section of their own |
| [0043](0043-scope-paths-have-no-leading-slash.md) | Scope paths are written without a leading slash |
| [0044](0044-a-box-before-each-parameter-says-whether-the-scope-sets-it.md) | A box before each parameter says whether the scope sets it |
| [0045](0045-gstreamer-enum-choices-from-the-class-of-the-values-or-the-struct.md) | Enumeration choices come from the class of the values, else the struct |
| [0046](0046-a-node-may-name-a-worker-process-of-its-own.md) | A node may name a worker process of its own |
| [0048](0048-every-call-waiting-to-be-confirmed-has-a-button.md) | Every call waiting to be confirmed is offered, those of overrides too |
| [0049](0049-dataclasses-are-shown-but-not-stored.md) | Dataclasses are shown as structured values, but not stored |
| [0050](0050-durations-have-decimals-of-their-own-and-float-formats-reach-into-arrays.md) | Totals of durations have decimals of their own; the float format reaches into arrays |
| [0051](0051-instants-are-written-where-they-are-shown.md) | Times travel as instants and are written where they are shown |
| [0052](0052-the-runs-tab-lists-what-is-still-to-start.md) | The Runs tab lists what is still to start |
| [0054](0054-tabs-follow-the-selected-scope-or-are-pinned-to-one.md) | Tabs follow the selected scope until pinned to one (replaces part of 0031; pinned values replaced by 0059) |
| [0055](0055-settings-survive-another-schema-version.md) | Settings survive another schema version |
| [0056](0056-an-action-node-needs-no-return-annotation.md) | A `confirm=True` node needs no return annotation |
| [0057](0057-hangs-are-found-by-diagnosing.md) | A hang is found by a report Plexure makes itself |
| [0058](0058-one-guide-with-contents-and-search-of-its-own.md) | The documentation is one guide, with contents and a search of its own |
| [0059](0059-pinned-values-are-a-scope-plexure-makes.md) | Pinned values are a scope Plexure makes |
| [0060](0060-nodes-are-disabled-per-file.md) | Nodes are disabled for the whole file, and what takes from them too |
| [0061](0061-libraries-declare-nodes-and-with-inputs-uses-them.md) | A library declares nodes, `with_inputs` uses them, and names are unique |
| [0062](0062-notes-link-to-a-node-and-its-values.md) | A journal note keeps a node and its parameter values, not a picture |
| [0063](0063-the-worker-writes-the-files-of-tables.md) | The worker writes the files of tables, asked like a picture |
| [0064](0064-data-frames-of-other-libraries-go-through-narwhals.md) | Data frames of other libraries go through Narwhals, and are stored by their own |

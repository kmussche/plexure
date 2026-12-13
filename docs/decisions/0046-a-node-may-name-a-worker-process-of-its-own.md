# 0046 A node may name a worker process of its own

- Status: accepted
- Date: 2026-12-13
- Commit: feat: a node may name a worker process of its own

## Context
All nodes of a file ran in one Python process, so a crash in native code (a GStreamer
element, say) lost every result and pipeline of the file. A thread does not isolate that.

## Decision
- `@node(worker="NAME")`; nodes of a name share a process, a node is in exactly one. There
  is no selection of subgraphs and nothing to save.
- The session and its off button stay one per file.
- The engine is unchanged but for failing what a lost worker had: the driver routes its
  requests (`lanes.rs`) and copies results with the encoding of browser nodes.
- A named worker starts with its first run and imports the whole file.
- A lost one fails its nodes, which run again only for other values or on Recompute, so
  that what crashed it (also a view looking at a result) does not do so in a loop.

## Alternatives
- A worker thread for GStreamer: a segfault ends the process.
- A flag (`isolate=True`): nodes passing on objects need to say that they belong together.
- Selecting a subgraph in the UI: something to save and to keep right through reloads.
- Starting all of them at load: a load would wait for, or be undone by, several imports.
- Passing results through files or shared memory: the encoding was there; this may come.
- Trying element types in a throwaway process before reading their properties: only for
  GStreamer, and nothing for a crash while a pipeline runs.

## Consequences
Module globals are not shared, imports are paid once per worker, and objects which cannot
be encoded keep their nodes together. An import which fails in a named worker only shows
at its first run.

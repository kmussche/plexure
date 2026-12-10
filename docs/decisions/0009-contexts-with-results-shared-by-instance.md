# 0009 Contexts: one engine, results shared by instance

- Status: accepted; in part replaced by 0031 (the root as the inputs, "of the root only")
- Date: 2026-12-07
- Commit: feat: parameter contexts in the engine (plan 09, step 3), with the steps
  before and after it

## Context
Sweeps, tabs with values of their own, overrides in code and named scopes all need the
same thing: computing nodes of one file under more than one set of parameter values at
a time, without changing the inputs panel, and without computing twice what does not
depend on the values that differ.

## Decision
- **A tree of contexts as the interface, instances underneath.** The root (`ROOT`, 0)
  is the inputs panel; a context below it sets some parameters and inherits the rest.
  Requests, demand, actions and snapshots name a node and a context. Only the engine
  knows *instances*: a node with the `Key` of the values its result depends on (its
  parameter set under the branches those values choose, plus data digests). Each context
  resolves every node to an instance, and contexts resolving to the same one share its
  state, run, result, ticket of confirmation and Recompute.
- **One engine, one worker, one numbering of runs per file.** The driver and session
  hardly changed.
- **Same values, same result.** Recompute in one context refreshes every context sharing
  the instance; Recompute is for what the engine cannot see change.
- **Actions act where they come from**: setting values, selecting rows, setters of
  plots. Debug display, metadata editing and browser nodes in browsers are of the root
  only (v1).
- **Clear is per node**, as stored results belong to the node.
- **Contexts may choose other branches**: one graph in use per distinct choice
  (`engine/chosen.rs`), with no limit on their number; the memory indicator is the
  user's guard (maintainer's decision).
- **A value a context's limits refuse leaves the parameter without a value there**, as
  in the root; it is not clamped, nor is the parent's taken (maintainer's decision).
- **Below the root only what a context demands, and what that needs, is computed**,
  lazy or not; otherwise every node would be computed for every sweep combination.
- **Priority**: background contexts start nothing while a run a foreground context wants
  is underway; a background run already started is not cancelled (maintainer's
  decision). No memory budget beyond `cache`.
- Two ways to drop results: `let_go` when a context's values change (what no other
  context resolves to goes), `invalidate_in` when the result itself is outdated (for
  every context resolving to it).

## Alternatives
- An `Engine` per context following the root (as browsers' engines do): plumbing between
  engines (forgetting runs another uses, adopting cached results, refreshing the
  database), no sharing between siblings, and overrides in code would make the root
  depend on a context's engine.
- States per (node, context), inherited from the parent like values: shares only along
  the path to the root, and deciding that a node is unaffected needs comparing keys
  anyway, which is what instances are.
- A worker process per context: nothing shared in memory, an import per context. Still
  an option for background sweeps of `persist` nodes.
- Copies of nodes in the graph; switching values temporarily in one engine.

## Consequences
- Every engine input has a variant naming the context (`*_in`); those without mean the
  root. Parts of the engine are given a context, never the graph "in use".
- Contexts of frontends are mapped per client by the session (`ClientContexts`), dropped
  when the client goes and set again by parameter identity after a reload. Id ranges:
  clients from 1, hidden contexts from `3 << 30`, the session's from `1 << 31`.
- Contexts are not saved; whoever made them makes them again (0011).

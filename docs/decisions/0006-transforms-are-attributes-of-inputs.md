# 0006 Transforms are an attribute of an input

- Status: accepted
- Date: 2026-12-07
- Commit: feat: transform bindings, a function applied to what an input is given

## Context
Taking a property of a result (the number of rows of a data frame) needed a node of its
own. `transform(source, function)` was to make that a binding.

## Decision
A transform is an attribute of the input (`Input::transform`, its text only), not a new
`Binding` variant, not a new `EdgeKind` and not a hidden node. The binding and edge are
those of the source, so it works with nodes, parameters, `query(..., "history")` and
conditionals without new cases in the engine, which knows nothing of it. The worker
applies the function in the consumer's run, on its thread, just before the call; an
exception fails that run and names the input. Like the code of a node, it is not part of
cache keys; the persist fingerprint has its text, so a changed transform of a stored
node is a mismatch (see 0002).

## Alternatives
A hidden node per transform: its result would be cached and shown apart, for what is
meant to be a cheap property. It would only pay off to send less data to browsers, which
can be added then.

## Consequences
Refused as sources: setters, `Run`/`SetProgress`/`ShouldStop`, a transform of a
transform, and `query(Table)` (the engine picks the form of records from the input's
annotation, which with a transform describes the transformed value). Type checks between
an input's annotation and its source are skipped for transformed inputs.

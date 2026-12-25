# 08 Nodes tracked by value

**Needs plan 07.**

## Goal
`@node(tracked_by="value")`: what is downstream of the node is computed again only if
the value of the node changed, not whenever something it was computed from did.

## Decisions (the maintainer's)
- `tracked_by="inputs"` is the default and what there was. It is said per node and not
  inherited: with `load` (by value) → `clean` → `plot`, the keys of `clean` and `plot`
  both have the digest of `load`, but `plot` does not look at the value of `clean`.
- The digest of the node replaces, in the keys downstream, the parameters, files and code
  versions behind it. A parameter which also comes by another route still counts.
- Only nodes downstream with `cache` or `persist` reuse results; others run again as
  before. Keeping their last result too would be a later step.
- Everything `persist` can store can be tracked by value, as a loaded or fetched data
  frame is where it helps most. Another annotation is an error when the node is declared,
  as is a node returning a `Parameter`, which works by value already.
- A result which is not of the annotated type counts as a new value, with a warning.
- Recompute of such a node runs that node; downstream follows only if the value changed.
- It works for `pure=False` too: the node runs again, what follows can be kept.

## Design
- `graph/index.rs`: a key set which stops at such nodes; `parameter_set` stays complete.
- Engine: `TrackedData::Node`; downstream waits for the digest as for a decision.
- The worker makes the digest right after the run (`Output::digest`), kept with cached and
  stored results. `database.rs`: a column for it instead of the parameters behind it.

## Costs
A stored result downstream cannot be shown before the digest is known, so the node may
have to run first (not with `cache` or `persist` of its own). Hashing takes time. A stored
row downstream cannot restore the parameters behind the node.

## Tests
Engine: same and changed value, two routes, contexts, branches, overrides, the settling
property tests. Session: touched file, reload, `pure=False`, `persist`. Pytest: digests.

## Docs
Specification, guide, whitepaper, `AGENTS.md`, `examples/reloading.py`.

## Done
- As planned, but the digest of a stored result is not in the database: it is made again
  when the result is read. So a stored result of such a node has to be loaded before what
  is downstream is found. In return, saying `tracked_by="value"` of a node keeps what is
  stored of it, and a stored digest cannot disagree with the result. The digest of a type
  is therefore the same before and after storing (tested for each).
- `TrackedData::Value` has a tag beside the node, which tells apart the same node taken
  through `override` with other values.
- The digests of a node are put together from those of its inputs, not by walking up to
  the nodes themselves, as the hidden contexts of overrides do not last.
- A result which has no digest is unique to its run; what follows from it is not stored in
  the database.
- The settling property tests now also check that every result fits what its inputs have.

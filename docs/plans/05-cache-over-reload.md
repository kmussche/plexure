# 05 Keep the cache over a reload

**Needs plans 03, 04.**

## Goal
A `cache=True` node whose code, inputs, upstream nodes and files are unchanged is not
computed again after a reload.

## Decisions (the maintainer's)
- Only `cache=True` nodes. Their code version (03) of the node and of everything
  upstream has to be the same.
- The objects are copied from the old worker into the new one, as between named workers;
  re-executing the script in the old worker was turned down (stale classes, leftover
  state). What cannot be copied is computed again, as is a result holding an instance
  of a class of code which changed.
- Results of outdated versions are dropped at the reload, to limit memory.
- This changes what a reload does to the cache: a node reading a file it was not told
  about (04) keeps its old result until Recompute.

## Design
`engine/memory.rs` and `cache.rs` (entries by parameter identity over `set_graph`),
`driver.rs` (export before the old worker ends, import into the new one), `_worker.py`
(export says which project classes the object refers to).

## Tests
Engine and session tests, pytest.

## Docs
Guide, specification, architecture, a decision record, an example.

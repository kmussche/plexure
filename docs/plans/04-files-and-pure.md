# 04 Files and impure nodes

**Needs plans 03.**

## Goal
A node's result is reused only while everything it depends on is unchanged, and the
outside world can be said to be part of that.

## Decisions (the maintainer's)
- Nodes are taken to be pure (or predictable) unless said otherwise.
- A `pathlib.Path` a node takes which names a file is a dependency: its modification
  time and size are part of what results are kept by, and a change computes the node
  again without a reload.
- `plexure.file("data.csv")` binds an input to a fixed file.
- `@node(pure=False)` (network, clock, unseeded random): the result is never reused
  over a reload, nor is that of anything downstream.
- `confirm=True` stays apart: it is about permission to act. Its results are not reused
  either.
- Out of scope: directories, remote data, paths written in the body or passed as `str`.

## Design
The session looks at the files on a timer and tells the engine their stamps, which go
into `Key::data` like the digests of history queries.

## Tests
Engine tests for keys and invalidation, session tests with real files, pytest for the
binding.

## Docs
Guide, specification, whitepaper (what keys are made of), an example.

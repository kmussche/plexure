# 0036 GStreamer enumerations are read in both shapes, and an error stays where it is

- Status: replaced by 0045
- Date: 2026-12-09
- Commit: fix: gstreamer enum properties take both shapes of enum_class, one failing property spoils only itself, and the outline shows a failed query

## Context
In some environments the sidebar of a pipeline lost its properties and inputs to an
`AttributeError`: `spec.enum_class` was the C struct `GObject.EnumClass` where the dev
shell's PyGObject gives a Python enum class. The error was seen with GStreamer 1.28.1.
Besides, a pipeline control in the outputs whose query failed showed a spinner for good.

## Decision
- `_enum_nicks` (`_pipeline.py`) takes what `enum_class` is, duck-typed and not by version
  number: the struct (`values`, `n_values`), an iterable enum class, or `__enum_values__`
  (last, as PyGObject 3.58 deprecates it).
- A property whose reading or description raises is read-only text with the error as its
  tooltip (`Property::error`); the other properties and the inputs still show.
- The outline shows a warning sign with the error and the state "unknown" while there is
  no pipeline and an error. It goes on asking, so it recovers on its own.
- GStreamer in the flake stays the version of nixpkgs. The plan was to test against 1.28.1,
  but nixpkgs never had it (it went from 1.26.11 to 1.28.4), so the struct shape is
  covered by a fake in `tests/lib/test_pipeline.py`.

## Alternatives
- Requiring a minimum PyGObject: users install from pip or their distribution.
- The error as text under the header of the outline, which is one row in the outputs.
- Overriding the source of `gst_all_1` to get 1.28.1: GStreamer would be built locally.

## Consequences
The struct shape is not exercised by a real GStreamer in any check. A nixpkgs revision
with an older GStreamer could be pinned (1.28.4 is the first 1.28) if that is wanted.

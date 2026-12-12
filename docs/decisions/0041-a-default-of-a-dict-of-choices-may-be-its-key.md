# 0041 The default of a dict of choices may be its label, and a label wins

- Status: accepted
- Date: 2026-12-10
- Commit: feat: a parameter with choices given as a dict takes its default by key

## Context
With `choices={"fast": 1, "exact": 2}` the UI shows the labels, but `default="fast"` was
refused: the default was checked as a value.

## Decision
`default` may be a label or a value. A label wins where it is also the value of another
choice (possible with `str` values only). Anything else is refused, naming the labels.

## Alternatives
A second argument for the default by label: one argument says it.

## Consequences
`choices={"a": "b", "b": "c"}, default="b"` means the label `b`, the value `c`.

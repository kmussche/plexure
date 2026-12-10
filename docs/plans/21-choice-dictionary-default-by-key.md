# 21 A parameter with choices given as a dict takes its default by key

## Goal
`Parameter[int](choices={"fast": 1, "exact": 2}, default="fast")`: the default can be
given by the key, the label the UI shows, as one would write it.

## Findings
- `value_choices` (`plexure-py/src/lib.rs`) turns a dict into `ValueChoice { label,
  value }`; the UI and engine work with labels, the worker gets values. The default is
  checked as a value of the parameter's type (`entered`), so a key is refused (or, for
  `str` values, taken as a value).

## Decisions
(By convention, keeping what works today working.)
- `default` may be a key or a value of the choices. **A key wins** when it is both a key
  and the value of another choice (possible only with `str` values); the guide says so.
  Neither: the error of today, naming the keys.
- No new argument.

## Design
`plexure-py`: where the default is checked against `Limits::choices`, look the given
default up among the labels first (when `choices` was a dict), then among the values;
store it as the parameter's default as today (the label being what the engine uses).

## Tests
Python (`tests/lib`): default by key with `int` and `str` values; by value still works;
a key equal to another choice's value picks the key; an unknown default names the keys.
Engine: the default label is what a new session shows.

## Docs
Spec "Choices", guide (a tested example), `examples/parameters.py`.

## Done
As planned, in `limits_of` (`plexure-py/src/lib.rs`): with a dict of choices a `str`
default which is a label is taken as that label (so a key wins over a value), else the
default is looked up by value as before; the error now names the keys. The stub of
`Parameter` accepts `T | str` as `default`. The engine needed no change: the graph
already stores the label as the default (tested in `tests/lib/test_graph.py`, and
`plexure status` on `examples/parameters.py` shows `scale = Normal`). Spec, guide (its
example is run by `test_guide.py`) and `examples/parameters.py` are updated.

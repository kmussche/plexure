# 03 Dataclasses are shown as structured values

## Goal

A node returning a dataclass shows its value, like one returning a pydantic model:

```python
@dataclasses.dataclass
class Fit:
    slope: float
    residuals: list[float]

@plexure.node()
def fit(n: int = 10) -> Fit: ...
```

The row of `fit` shows `Fit(slope=…, residuals=[…])` with 🔍, which opens the tree.
Today it is an unsupported data type.

## Decisions

- A dataclass is a structured value wherever a pydantic model is one for showing: the
  result of a node, and nested in dicts, lists, models and other dataclasses.
  `plexure show`, `--tree` and debug display follow from that.
- Storing (`persist`) and sending to browser nodes are not part of this: it is a fix of
  showing. (Agent's; see "Out of scope".)

## Design

- `plexure-py/src/lib.rs`, `is_structured`: also a class which `dataclasses` calls a
  dataclass. It also decides `stored_as`, so keep `ResultKind::Structured` to what
  `_store.py` can write (a dataclass stays not storable, and says so as now).
- `python/plexure/_worker.py`:
  - `_is_structured`: an instance (not the class) of a dataclass. It is asked before
    pictures and tables in `_snapshot`, so the dataclasses which Plexure shows otherwise
    (shapes of `_shapes.py`, and whatever else of Plexure's own is one) must still be
    what they were.
  - `Struct`: a dataclass is of kind `model` (names of fields, "n fields"), its fields in
    the order of `dataclasses.fields`; one which cannot be read (`init=False` never set)
    is `Unreadable`, as with models.
  - `_return_check`: the mismatch warning also for dataclass annotations.

## Tests

- `tests/lib`: a dataclass result and one nested in a list; `slots=True`, `frozen=True`,
  a recursive one; a field never set; a shape result still drawn as before.
- Rust session test: the value tree of a dataclass node.

## Docs

Spec ("Structured values" and where pydantic models are listed for showing), guide.
Example: a dataclass node in `examples/`.

## Out of scope

`persist` and browser nodes with dataclasses. Both need the class found again and built
from its fields, which is a decision of its own.

## Done

As planned. `is_structured` still decides what is stored; a new `is_tree` what is shown.

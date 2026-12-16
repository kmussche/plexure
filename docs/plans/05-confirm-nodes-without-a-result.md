# 05 A `confirm=True` node need not return anything

## Goal
```python
@plexure.node(confirm=True)
def upload(table): ...          # or -> None
```
An action: confirmed, run, shown as done.

## Findings
A missing return annotation is refused for every node (`plexure-py/src/lib.rs`).

## Decisions
- No annotation is allowed only with `confirm=True`, and means `None`.
- No result tab. Recompute asks to be confirmed again, as do changed inputs.
- A node bound to it is given `None`, which orders actions.

## Design
The binding; `Node::displayable` and `view` for `None`; refused with `persist`.

## Tests
pytest of the decorator; an engine test of running and confirming again.

## Docs
Spec "Confirmation", guide, an example in `examples/long_running.py`.

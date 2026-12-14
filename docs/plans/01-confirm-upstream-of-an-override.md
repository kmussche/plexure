# 01 A confirmation asked for by an override has a button

## Goal

```python
@plexure.node(confirm=True)
def c(method: str = "fast") -> float: ...

@plexure.node()
@plexure.bind(x=c)
def b(x: float) -> float: ...

@plexure.node()
@plexure.bind(x=plexure.override(b, method="exact"))
def a(x: float) -> float: ...
```

`a` needs `c` computed with `method="exact"`, which has to be confirmed. The user can
give that confirmation in the Nodes list and the Runs tab. Today `c` and `b` show their
own results, `a` says it waits for the confirmation of `c`, and there is no button; the
maintainer had to take `confirm=True` out.

## Cause (reproduced in the engine)

`c` uses the overridden parameter, so there are two calls of it: the user's, and one in
the hidden context of the override. Confirming the first leaves the second blocked, in a
context no frontend shows: the states are `c` done, `b` done, `a` blocked on `c`. The
engine accepts that ticket (`Engine::confirm_in` looks in hidden contexts); nothing
offers it. The row offers the button only if the node's own shown state is blocked on
itself (`show_result_button`, `live_view.rs`), and so does the Runs tab, for the main
scope only (`blocked`, `runs_view.rs`).

If `c` does not use the overridden parameter there is one call, and it works.

## Decisions

- This is a bug (the maintainer asked; agent's reading of spec "Confirm" and
  overrides).
- Two calls with different values are two confirmations: confirming the user's does not
  confirm the override's. (Agent's.)
- The button is offered where the waiting shows: on the row of `c` as well as of `a`,
  saying for what and with which overridden values. (Agent's.)

## Design

- `plexure-ui/src/live_view.rs`: a row also offers Confirm if it is blocked on a node
  whose shown state does not hold that ticket, and the row of that node does too (found
  from the states of the others). The hint names the consumer and the values.
- `runs_view.rs`: every call waiting to be confirmed is listed, of every scope and of
  hidden contexts, with the parameters it would run with (overridden ones included).
  Today's rows take them from the main scope's parameters, so the snapshot probably has
  to carry them.
- `plexure confirm c` (`Session::act`) confirms such a call too. (From reading,
  `plexure confirm a` works today.)

## Tests

Engine: the example above, and `c` not using the override (one confirmation).
`egui_kittest`: the buttons on both rows and in Runs, in the main and in a child scope.

## Docs

Spec (confirm, overrides).

## Done

As planned. The snapshot carries the waiting calls (`Snapshot::confirmations`), which the
Runs view and the rows are made from; the row of the node to be confirmed has its button
beside the value, so that "Show result" stays.

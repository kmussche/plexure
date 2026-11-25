# Plexure functional specification

## Introduction
Plexure allows you to structure Python code as a parameterized compute graph, run the
computations and visualize the results.

Plexure works on Python files: the graph is determined by importing them
(`plexure ui|web FILE.py`, or `plexure.show()` in the script itself, which does not work
from a REPL or notebook). There is no other graph input format.

## Creating the compute graph
The compute graph is a directed graph where nodes represent operations and edges
represent data dependencies. An initial compute graph can be created as follows:
```python
from plexure import node, bind, Parameter

@node()
def compute() -> int:
    "Some very complex computation"
    return 42

@node()
@bind(value=compute)
def answer(value: int) -> str:
    "Formulate the answer to the ultimate question"
    return f"The answer is {value}"
```
In this graph there are two nodes (created using the `node` decorator) and one edge
(created with the `bind` decorator). The following conditions must hold when creating
compute graphs:
1. A `bind` decoration is only allowed after a `node` decoration (written below it)
2. Each `bind` decoration connects one or more input values, multiple `bind`
   decorations can be combined
3. Parameter and return type annotations are required
4. The resulting graph must be acyclic

In the above example the nodes are inserted into the *global* compute graph. Initially
this is the only supported way.

A parameterized compute graph allows node inputs from user-specified parameters. There
are several ways for using parameters:

```python
@node()
def foo(x: float) -> float:
    "Non-bound inputs result in implicit parameter definitions"
    return 2*x

param = Parameter(float)

@node()
@bind(x=param)
def bar(x: float) -> float:
    "Binding inputs to a Parameter results in explicit parameter definition"
    return 2*x

@node()
@bind(y=param, z=bar)
def baz(y: float, z: float) -> float:
    "The same explicit parameter can be bound in multiple nodes"
    return 3*y + z
```
An explicit parameter that is shared between multiple nodes can only have a single value
per execution. In the example above `bar` uses `param` as its input `x`, and `baz` uses
it as `y` while also depending on `bar`. So `z = 2*param` and `baz` returns
`3*param + 2*param`.

An explicit parameter can be given a name: `Parameter(float, name="scale")`. Unnamed ones
are shown as `parameter N`, implicit ones as `node.input`.

Connected items are not type checked: Python gets the value and succeeds or fails.

## User interface
Once the graph is loaded a graphical user interface is presented with these parts:
- The **graph view** shows the graph structure in a typical graph layout (like a node
  editor). Node positions are editable, but not persistent.
- The **live output view** shows two tables: an input table with per row a parameter
  input, and an output table with per row a node with its output value.
- The **running computations** view lists all running computations with the node name
  and elapsed time. There is no cancel button.

Clicking a parameter name in the live output view highlights its *downstream set* (the
nodes affected by it); clicking a node name highlights its *parameter set* (the
parameters affecting its result). Highlighting applies to graph and tables; clicking
again clears it.

Reloading keeps input values and node positions where name and type still match, and
recomputes everything. A file that fails to import leaves the previous graph working.

In the web UI all browser tabs share one session: they see the same inputs and results.
The web UI runs your code on request; it only listens on localhost unless `--host` says
otherwise, in which case anyone who can reach it can trigger computations.

## Computation
Functions run in a long-running Python worker process, which is replaced on reload.

Computation happens "live": a node runs as soon as everything in its parameter set has a
value (nodes without parameters run on load).

- An input is filled on Enter or when leaving the field.
- Every input has an explicit *unset* state; a `str` can also be set to `""`.
- Invalid input (such as `abc` for a `float`) marks the row red and counts as unset.
- Inputs with a Python default value are prefilled with it. A shared parameter is
  prefilled if the defaults of the inputs bound to it agree.

The user interface remains responsive during computation. While a computation is in
progress its previous output is cleared and a visual indication shows it is underway.
Independent nodes run in parallel threads. If an input changes during a run, that run
cannot be stopped: it stays listed as *stale* until it finishes, its result is
discarded and nothing downstream of it is started.

If a computation fails (an exception) the exception message is shown instead, in red,
with the details in a tooltip. Nodes downstream of a failed node do not run and show
which node failed.

If a computation succeeds but the result does not match the return type annotation, the
result is shown as normal with a warning symbol and an explaining tooltip. The value is
passed downstream unchanged. An `int` for a `float` is fine; a `bool` for an `int` or
`float` is not.

## Supported data types
Only `float`, `int`, `bool` and `str` are fully supported, plus Polars data frames
(`polars.DataFrame`) as node outputs. The graph view works with any type. In the live
output view, parameters and nodes of other (or unknown) types are listed grayed out with
the message "unsupported data type: X".

- Nodes of an unsupported type are still computed, so that nodes downstream of them
  work; their errors are shown.
- A parameter of an unsupported type cannot be filled. Nodes depending on it run only if
  Python has a default for each input bound to it; otherwise they are waiting for input.

## Data frames
A node can return a Polars data frame; downstream nodes receive it like any value. It
cannot be a parameter. Polars is an optional dependency (`plexure[polars]`).

The output table shows the size of the data frame and a "Show table" button, which opens
(or closes) a window with the table. Several can be open at once.

- Clicking a column header sorts by that column: ascending, then descending, then the
  original order again. Nulls come last. One column at a time.
- The "Columns" menu hides and unhides columns, one by one or all at once.
- Cells show the value as text, cut off after 200 characters; nulls show as `null`.
- Sort order and hidden columns are kept (by column name) when the node is recomputed or
  the file reloaded. They are per window, so each browser tab has its own.

The UI stays responsive however many rows there are: the data stays in the Python worker,
which sorts it, and only the rows around those in view are sent to the UI. Sorting a very
large data frame takes a moment, during which a spinner is shown.

# 0061 A library declares nodes, `with_inputs` uses them, and names are unique

- Status: accepted
- Date: 2026-12-17
- Commit: feat: libraries of nodes, used with with_inputs; node names are unique

## Context
Importing nodes from another module worked, but a node could not be used twice, and had no
inputs which are not parameters. The command line, stored results and saved places find
nodes by name, though two could share one.

## Decision
In a module which called `plexure.library()`, `@node()` only declares.
`node.with_inputs(name=, **inputs)` adds the node, and everything upstream of it in the
library, to the graph, named `module.function`. Uses share an upstream node while they take
the same; a use which needs its own gets a copy `NAME.function`. A second use of a node
passes `name=`. `plexure.Input()` is an input to connect, not a parameter: unconnected, the
node is shown disabled as "not connected" and is no error. Names are unique in every graph,
with libraries or without. A library is not opened by itself.

## Alternatives
- Changing a node's inputs in place: the graph would no longer be acyclic by construction.
- Adding every node of an imported library: unused ones would clutter the graph.

## Consequences
What a library is exists only in the binding (`plexure-py/src/library.rs`), so a mistake in a
library node shows when it is first used. Defining a second node of a name is an error. A
node with `name=` cannot connect an input called `name`. Installed libraries are not watched
for changes.

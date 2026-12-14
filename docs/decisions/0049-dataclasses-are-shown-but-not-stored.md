# 0049 Dataclasses are shown as structured values, but not stored

- Status: accepted
- Date: 2026-12-14
- Commit: feat: dataclasses are shown as structured values

## Context
A pydantic model was shown as a tree and a dataclass was an unsupported data type.

## Decision
- A dataclass is a structured value wherever a pydantic model is one for showing: the
  result of a node and nested in other values, with the fields of `dataclasses.fields`.
- Plexure's own dataclasses, such as its shapes, are not taken apart.
- It is not stored (`persist`) and not sent to browser nodes. `is_structured` (in
  `plexure-py`) still decides what is stored, `is_tree` what is shown.

## Alternatives
- Storing and sending them too: the class has to be found again and built from its fields,
  which is a decision of its own.

## Consequences
What can be shown is no longer the same as what can be stored: a change to one of the two
tests says nothing about the other.

# 0042 The Scopes tree has only scopes, and tabs have a section of their own

- Status: accepted
- Date: 2026-12-11
- Commit: feat: a Tabs section in Control lists the result tabs in their scope's colour
- Replaces: 0032, where it says that tabs are leaves of the tree

## Context
In use, the tree of 0032 with the tabs as its leaves was too busy.

## Decision
- The Scopes section has the whole tree of scopes and no tabs; single scopes do not
  collapse.
- A **Tabs** section below Nodes lists the table, image, plot and value tabs of this UI,
  each with a dot of its scope's colour, in the order of the tree and by title within a
  scope. A click brings a tab to the front, dragging it onto a scope moves it, and its
  menu has "Move to scope…" and "Close".

## Alternatives
- A "Values" section listing every value shown: inline values of the selected scope and
  tabs of several scopes in one list mean two things, and Nodes would be left with names.
- Tabs as rows under their nodes: busier, and no overview.

## Consequences
Control has four sections. The model is unchanged: a tab is still a leaf scope (0031).

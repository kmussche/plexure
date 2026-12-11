# 22 A Tabs section in Control

**Needs plan 09** (Control).

## Goal
Below Nodes, a section **Tabs** lists the result tabs of this UI, each in the colour of
its scope, so that they are found, moved and closed without the scopes tree being full of
them.

## Decisions
The maintainer's (2026-12-11), unless marked otherwise.
- **A "Tabs" section**, not a "Values" section listing every shown value (inline ones of
  the selected scope and those in tabs of several scopes in one list would mix two
  meanings, and Nodes would be left with names and buttons), and not tabs as rows under
  their nodes (busier, and no overview).
- By convention:
  - Table, image, plot and value tabs, those the tree had; not panels or pages of plugins.
  - A dot of the scope's colour and the title of the tab as the dock has it (which names
    the scope while there are several); the path of the scope on hover.
  - In the order of the scopes tree, by title within a scope. The tab in view is strong.
  - A click brings a tab to the front; dragging it onto a scope in the tree moves it; its
    context menu has "Move to scope…" and "Close".
  - Open at first, the state kept like that of the other sections.

## Tests
`egui_kittest`: the section lists the tabs with their scope; click, drag onto a scope,
the menu; closed state survives a restart.

## Docs
Spec ("Control", "Scopes", "Values per tab"), guide.

## Done
As planned.

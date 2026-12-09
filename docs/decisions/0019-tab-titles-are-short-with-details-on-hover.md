# 0019 Result tabs have short titles, details on hover, colours by scope

- Status: accepted
- Date: 2026-12-08
- Commit: feat: short tab titles with details on hover, custom titles and coloured tabs

## Context
Tabs of results with fixed values or of a scope (0011, 0013) had titles listing every
value, too long to read or tell apart.

## Decision
- A short title (maintainer's decision): icon and node, ` · scope` (the scope's own
  name), ` 📌n` for n fixed values, ` (k)` for a duplicate without either, cut at 40
  characters. The tooltip has the scope path, the values and which duplicate it is.
- A custom title (in the tab's context menu) replaces the node name only; the marks
  stay so tabs of other values are still told apart. It is `Fixed::title`, saved, and
  "Duplicate tab" does not copy it.
- Only result tabs; panels and plugin tabs keep their titles.
- A scope's colour is a hue from its id (golden angle, `Scopes::color`), blended into
  the theme's tab fills (`TabViewer::tab_style_override`) and shown as a dot in the
  breadcrumb of scopes; a tab with values and no scope gets one neutral accent.

## Alternatives
- Colours chosen per scope by the user: more UI and saved state for little gain.

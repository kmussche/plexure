# 05 Short tab titles, custom titles and coloured tabs

## Goal

Tabs of results (table, image and value tabs) have short titles: the icon, the node
(or a title the user gave the tab) and short marks, for example `📈 spectrum ·
tuning 📌3`. Hovering the tab shows everything:

```
spectrum (plot)
Scope: root › tuning
Fixed values: frequency=2, method=fft, window=hann
Duplicate 2 of this result
```

Right-clicking the tab offers "Rename tab…" (a text field in the menu; Enter applies)
and "Reset title", next to "Duplicate tab". Nice to have: the tab itself (only the tab,
not its contents) has a background tinted by its scope, or a neutral accent when it
only fixes values, so that tabs of one scope are recognised at a glance.

## Decisions

- **Short title** (maintainer's decision: shorten, details on hover): `icon name`,
  then ` · scope` (the scope's own name, not its path) if the tab is of a scope, then
  ` 📌n` (`icons::PIN`, the number of fixed values) if it fixes any, then ` (k)` for a
  duplicate without either. The whole title is cut at 40 characters with "…". The
  values themselves are only in the tooltip.
- **Custom titles** replace the name part only. The marks for the scope and fixed
  values stay, so that the title still tells tabs of other values apart. Kept per
  tab, saved. "Duplicate tab" does not copy a custom title: two tabs with one title
  would look the same.
- Only result tabs (`tab_values::tab_node(tab).is_some()`). Panels and plugin tabs
  keep their titles.
- **Colours** (nice to have, step 2): a scope gets a hue from its id (stable, spread
  around the colour circle), used as the tab background through
  `TabViewer::tab_style_override` (active and inactive fills, readable text in both
  themes). The breadcrumb of scopes in the inputs shows the same colour as a small
  swatch, so that the colour means something. A tab that fixes values but has no scope
  gets one neutral accent colour. Turned down: colours chosen by the user per scope
  (more UI and saved state, for little gain now).

## Steps

1. **Titles**: `tab_values::title_suffix` becomes the short form, and
   `tab_values::details(app, fixed, instance) -> String` gives the tooltip. In
   `dock.rs`, `title` uses the custom title if there is one, `on_tab_button` shows the
   details on hover (`response.on_hover_text`; check that the dock's own response
   does not swallow it), and `context_menu` gets the rename field and "Reset title".
   `TableView`, `ImageView` and `ValueView` get `title: Option<String>` next to
   `fixed`. `SCHEMA_VERSION` goes up. `app.tab_rects` (used by tests and the mirror)
   keeps the title as drawn.
2. **Colours**: `scopes.rs` `Scopes::color(id) -> Color32` (for example a golden-angle
   hue from the id, with lightness by theme). `dock.rs` implements
   `tab_style_override` for tabs of a scope or with fixed values. The scope breadcrumb
   draws the swatch.

## Tests

- kittest: a table tab with a scope and three fixed values has the title `📋 node ·
  scope 📌3`, and hovering it shows all values. A very long node name is cut with
  "…". Renaming through the context menu changes the title, which is kept after save
  and restore. "Reset title" brings back the name. A duplicate does not take the
  custom title.
- kittest (step 2): two tabs of one scope get the same tab colour, another scope a
  different one. A tab without scope or values gets none.
- e2e: check the Playwright tests that find tabs by title (values in brackets) and
  update them.

## Docs

- Spec, "Values per tab" and "Scopes": the short title, the tooltip, renaming,
  colours.
- Guide: one sentence in each of those sections.

## Done

As planned, with these differences:

- The custom title is a field `title` of `Fixed` (which every view already has and
  saves), not of each of the three views: the same, in one place.
- The colours came with step 1, in the same commit: `Scopes::color` (golden-angle hue),
  `TabViewer::tab_style_override` blending the theme's own tab fills with the tint (so
  the text stays readable in both themes), a dot in the breadcrumb of scopes.
- The rename field is in the tab's context menu with the title "Title"; its text
  restarts each time the menu is opened.
- No Playwright test used titles with values, so none changed; the kittest tests that did
  now expect `📌n`. No example: this is not something a script can use.

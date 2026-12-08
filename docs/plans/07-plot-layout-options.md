# 07 Layout and aspect of interactive plots, chosen in the tab

## Goal

The bar of a tab with an interactive plot gets two menus which override what the
Python code set up, for that tab only:

- **Layout**: as drawn (the code's layout engine, the default), tight, constrained.
- **Aspect**: as drawn (default), equal (axes shrink to a box of equal scales, which is
  matplotlib's `imshow` default), equal filling the area (equal scales, with the data
  limits extended instead, `adjustable="datalim"`), free (`aspect="auto"`, axes
  stretch to the area).

Example: an `imshow` of a 100×100 image in a wide tab leaves broad empty bands left
and right. With "equal, filling the area" the axes take the whole width and show more
of the x range around the image, still at equal scales.

Plots shown as pictures (not interactive: Agg or SVG at the figure's or a fixed size)
show exactly what the code draws: the menus are not offered there.

## Decisions

- **Only interactive plots** (maintainer's decision). Pictures must reliably show what
  the Python code produces, so overrides never apply to them, and a tab that switches
  to a picture ignores its overrides without losing them.
- **Per tab, saved**, in `PlotSettings` (`layout: PlotLayout`, `aspect: PlotAspect`,
  both defaulting to "as drawn"). They travel with each `InteractQuery`, not with
  `ImageQuery::plot`.
- **The figure is put back after every request**, like its size and dpi today
  (`Interaction.handle`): the figure is the node's own and downstream nodes have it. So
  the layout engine and each axes' `aspect`/`adjustable` are set before drawing and
  restored in the `finally`.
- **A change of an override lays the figure out again**, like a new size. Otherwise the
  layout is kept while navigating (decision 0005). With "equal, filling the area",
  zooming keeps equal scales by extending the other axis, as matplotlib does.
- **plotnine plots** have plotnine's own layout engine: the Layout menu is disabled for
  them (hint: "plotnine lays out its plots itself"). Aspect works on their axes, as
  for any figure. If tight or constrained turn out to work on plotnine figures, offer
  them and note it under Done.

## Design

- `crates/plexure-core/src/image.rs`: `enum PlotLayout { AsDrawn, Tight, Constrained }`,
  `enum PlotAspect { AsDrawn, Equal, EqualFill, Free }`, fields of `PlotSettings`
  (serde default). `ImageInfo` (or the frame of an interactive plot) says whether the
  plot is plotnine's, if the UI cannot tell already.
- `crates/plexure-core/src/interact.rs`: `InteractQuery` gets `layout` and `aspect`
  (left out of the JSON when "as drawn").
- `python/plexure/_interact.py`: `Interaction.handle` applies them before the size is
  set. `figure.set_layout_engine("tight" | "constrained")` with the original engine
  kept, and for every axes `set_aspect("equal" | "auto", adjustable="box" |
  "datalim")` with the originals kept. When they differ from those of the last
  request, `draw(relayout=True)`. `draw`/`_layout` keep working with the engine set
  for the request.
- `crates/plexure-ui/src/image_view.rs` / `plot_view.rs`: the two menus in the tab bar
  of interactive plots (next to the settings of pictures, which are hidden while
  interactive), written to the tab's `PlotSettings`. `SCHEMA_VERSION` goes up.

## Tests

- pytest (`_interact`): a figure with `imshow` drawn into a wide area. With `EqualFill`
  the axes span nearly the whole width, and with `AsDrawn` they do not. After the
  request the figure's layout engine and the aspect and adjustable of every axes are
  as before. `Tight` on a figure without a layout engine changes the position of the
  axes, and only for that request. Changing the override redraws, and zooming after
  `EqualFill` keeps equal scales.
- kittest: the menus are there for an interactive plot and not for a picture. Choosing
  one sends it in the next `InteractQuery` (the `Mock` records the query). The choice
  is kept after save and restore.

## Docs

- Spec, interactive plots: the overrides and that pictures never take them. Guide: one
  paragraph.
- Example: a note in `examples/plots.py` at a node with `imshow`.

## Out of scope

- Setting these from code (`@plot(...)`). Overrides for pictures.

## Done

As planned, with these details:

- The menus are menu buttons ("Layout: ...", "Aspect: ...") in the bar after the "Interactive" checkbox, and the figure says whether it lays itself out (`Frame::own_layout`, set by the worker for plotnine), which disables Layout with the hint. Tight and constrained were not tried on plotnine figures: plotnine sets its own layout engine, which is kept.
- Colour bars and axes which are not rectilinear keep their aspect. With both axes shared, "equal, filling the area" uses a box (matplotlib refuses `datalim` there).
- After "equal, filling the area" the data limits are extended by matplotlib at drawing; they are put back to what they were when it was chosen when another aspect is chosen (navigation done meanwhile is lost). Otherwise the limits are the figure's, as with any navigation.
- Positions of the axes made by an overriding layout are kept between requests and put back to the figure's own after each, so that the layout is not made again while navigating.
- `SCHEMA_VERSION` is 35.

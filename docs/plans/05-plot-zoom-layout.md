# 05 Stable layout of zoomed plotnine plots

## Goal

Zooming and panning an interactive plotnine plot no longer changes the size and shape
of its panel. (Reported on `lines` in `examples/plots.py`; `curves`, a plain matplotlib
figure, is fine.)

## Cause (verified)

`Interaction.draw` (`python/plexure/_interact.py`) draws with the figure's layout
engine on every navigation step but drags. plotnine's `PlotnineLayoutEngine` (0.15.9,
`plotnine/_mpl/layout_manager/_layout_items.py`) sizes the margins from all tick labels
of an axis, including those outside the view, and from where they were placed by the
*previous* draw (`axis_text_*_protrusion`). Matplotlib only moves the labels of ticks
in view, so labels just scrolled out keep stale positions far outside the panel, and
the next layout makes room for them. Reproduced with the `Interaction` API: five
scroll steps at 900×500 gave panels of 750×421, 750×421, 687×345, 531×278, 726×389,
293×131. Zooming with the rectangle tool did not show it in that test, but goes through
the same layout.

## Decisions

- Recompute the layout only when the size of the figure changes (tab size, HiDPI
  percentage), at the first draw, and on Home. Navigation keeps the layout. That also
  stops matplotlib's constrained and tight layouts from shifting the axes a little as
  tick label widths change, which is wanted for any figure.
- When a layout is computed, compute it from fresh label positions and only the labels
  in view, so that a resize after zooming is not off either.

## Design

In `Interaction`:

- `self.laid_out = None`: the `size` (width, height, dpi percent) the layout was last
  computed for.
- `draw(self, relayout: bool = False)`:
  - no layout engine → `canvas.draw()` as now;
  - `relayout or self.size != self.laid_out` → `self._layout()` then draw with the
    engine held (as the existing branch for `self.held` does), and set `laid_out`;
  - else draw with the engine held.
- `_layout()`: (1) draw with the engine held, which places the tick labels for the
  current limits; (2) for every axes and both axes' major and minor ticks whose
  location is outside the view interval, make `label1`/`label2` invisible, remembering
  which were visible; (3) `engine.execute(figure)`; (4) restore the visibility.
- `event()`: for `home` call the draw with `relayout=True` (Home returns to the view
  the layout was made for originally, but at the current size).
- Keep the existing `held` behaviour (it becomes the general case).

## Tests

`tests/lib/test_worker.py` (skip if plotnine is missing, like other plotnine tests):

- the `lines` plot of the example in an `Interaction` at 900×500, five `scroll` events
  at different points → the `axes` rect in the returned meta is identical after each;
- then a query at 700×500 → the rect changes once, and stays under more scrolling;
- a matplotlib figure with `layout="constrained"`: scrolling keeps its rect too.

## Docs

- Spec, interactive plots: the layout is made for the size of the tab and kept while
  navigating.

## Out of scope (follow-ups)

- plotnine sets fixed tick breaks when drawing, so zooming far in shows few or no
  ticks. Replacing them with matplotlib locators after drawing is a separate change.
- Reporting the protrusion of out-of-view labels to plotnine (maintainer's call).

## Done

As planned. One detail: Home sets `laid_out = None` (so the next draw lays out) instead of
passing `relayout=True`, since the draw after Home is the one the loop asks for with
`canvas.wanted`; `draw(relayout=True)` exists too. The layout engine is switched off for
the draw itself and the layout executed by `_layout`, for every draw.

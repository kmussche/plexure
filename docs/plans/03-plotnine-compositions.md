# 03 plotnine compositions

## Goal

A node may return a composition of plotnine plots (`p1 | p2`, `p1 / p2`, `(p1 | p2) /
p3`, `plotnine.composition.Beside`/`Stack`) annotated `-> plotnine.composition.Compose`.
It is shown like a `plotnine.ggplot`: interactive by default, or as a picture with the
plot settings of the tab (Agg or SVG, figure size, area or fixed size). It is drawn
dark in the dark theme, and drawn again at the size of the tab.

```python
from plotnine.composition import Compose

@plexure.node()
def overview(data: pl.DataFrame) -> Compose:
    scatter = p9.ggplot(data, p9.aes("x", "y")) + p9.geom_point()
    histogram = p9.ggplot(data, p9.aes("x")) + p9.geom_histogram()
    return scatter | histogram
```

## Decisions

- **An annotation of its own** in the graph, `plotnine.Compose` (a constant next to
  `PLOTNINE` in `image.rs`), for every class of `plotnine.composition` that subclasses
  `Compose`. The graph then says what the node returns. Turned down: mapping it to
  `plotnine.ggplot`, which would be wrong in the return type and in the checks of
  results against annotations.
- **Drawn like a ggplot**, by the same function: a deep copy (drawing changes the
  plot, which downstream nodes use), the size set for all plots at once with
  `composition & theme(figure_size=…, dpi=…)` (a composition takes its figure size
  from its last plot), and `_dark_geoms` applied to each plot in it, recursively.
- Needs plotnine ≥ 0.15, which `pyproject.toml` already asks for (nixpkgs has
  0.15.9).

## Design

- `crates/plexure-core/src/image.rs`: `pub const PLOTNINE_COMPOSE: &str =
  "plotnine.Compose"`. Everything that tests for `PLOTNINE` tests for both: the
  displayable annotations in `table.rs`, and wherever a plot is recognised. Grep for
  `PLOTNINE`.
- `crates/plexure-py/src/lib.rs`: `annotation_text` maps classes of module
  `plotnine…` whose MRO has `Compose` to `PLOTNINE_COMPOSE`. Check the MRO, not the
  name, because `Beside` and `Stack` are subclasses. The `ViewKind::Plot` lookup
  (`for (module, class) in …`) also checks `("plotnine.composition", "Compose")`.
- `python/plexure/_worker.py`: `_compose_class()` next to `_ggplot_class()`.
  `_is_ggplot` becomes `_is_plotnine` (a ggplot or a composition) wherever a plotnine
  plot is drawn. `_draw_ggplot` handles both: for a composition, `&` instead of `+`
  for the theme, and `_dark_geoms` over the plots it contains (iterating a
  composition gives plots and compositions). `_makes_figures` and the check of a
  result against the annotation `"plotnine.Compose"` do the same.
- The dark theme (`Theme._plotnine`) sets plotnine's default theme, which the plots of
  a composition use: check that it applies, and if it does not, apply the dark theme
  with `&` when drawing.

## Tests

- pytest: a node returning `p1 | p2` gives an image result marked as a figure. Drawing
  it again at a size (`ImageQuery::plot`) gives that size. An interactive query draws
  it and pans. Drawing in dark mode does not change the composition the node
  returned. A node returning a ggplot while annotated `Compose` is reported like any
  other mismatch.
- Rust (`plexure-py` tests or pytest via `plexure.graph()`): the annotation text is
  `plotnine.Compose` for `Compose`, `Beside` and `Stack`.

## Docs

- Guide and spec: where plotnine plots are listed among the outputs.
- Example: a composition in `examples/plots.py`.

## Out of scope

- Compositions inside structured values (dicts of plots) beyond what already works
  for ggplots there.

## Done

As planned. Details: the check for a composition is by `Compose` in the MRO of a class
whose module starts with `plotnine` (`is_plotnine_composition` in `plexure-py`); the
worker keeps `_is_ggplot` for ggplots only (a ggplot annotated `Compose`, or the other
way round, is a mismatch) and has `_is_compose` and `_is_plotnine`; `_dark_geoms` is
active if any plot in the composition has the dark theme. No change to
`Theme._plotnine` was needed: plots of a composition use the current theme.

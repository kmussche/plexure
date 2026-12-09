# 0017 plotnine compositions have an annotation of their own

- Status: accepted
- Date: 2026-12-08
- Commit: feat: plotnine compositions (p1 | p2) as plots

## Context
plotnine ≥ 0.15 composes plots (`p1 | p2`, `p1 / p2`) into a `plotnine.composition.Compose`,
which Plexure did not show.

## Decision
- A node annotated `-> plotnine.composition.Compose` has the annotation
  `plotnine.Compose` in the graph; any class with `Compose` in its MRO from a module of
  plotnine counts (`is_plotnine_composition` in `plexure-py`). A ggplot annotated
  `Compose`, or the other way round, is a mismatch.
- It is drawn like a ggplot by the same code: a deep copy, the size set for all plots at
  once (`composition & theme(figure_size=…, dpi=…)`, as a composition takes its size from
  its last plot), and the dark geoms applied to each plot in it, recursively.

## Alternatives
- Mapping compositions to `plotnine.ggplot`: wrong in the return type and in checking
  results against annotations.

## Consequences
- Compositions inside structured values are only as supported as ggplots there.

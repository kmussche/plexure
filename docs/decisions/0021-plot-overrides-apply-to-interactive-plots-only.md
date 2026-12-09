# 0021 Layout and aspect overrides apply to interactive plots only

- Status: accepted
- Date: 2026-12-08
- Commit: feat: layout and aspect of interactive plots chosen in the tab

## Context
An `imshow` in a wide tab leaves broad empty bands; users wanted to change the layout
engine and the aspect of a plot in the tab, without changing their code.

## Decision
- Only interactive plots take overrides (maintainer's decision): pictures show exactly
  what the code draws. A tab switched to a picture keeps its overrides unused.
- Per tab and saved, in `PlotSettings` (`layout`, `aspect`, "as drawn" by default), sent
  with each `InteractQuery`, never with `ImageQuery::plot`.
- The figure is the node's own: the overrides are applied before drawing and put back
  after every request, like size and dpi. Positions made by an overriding layout are
  kept between requests, so navigating does not lay out again (0005); a change of an
  override lays out again.
- Figures which lay themselves out (plotnine, `Frame::own_layout`) have the Layout menu
  disabled; aspect works on their axes. Colour bars and axes which are not rectilinear
  keep their aspect; with both axes shared "equal, filling the area" uses a box.

## Consequences
- Leaving "equal, filling the area" puts back the limits of when it was chosen, losing
  navigation done meanwhile.
- Not settable from code; no overrides for pictures or for exports (0024).

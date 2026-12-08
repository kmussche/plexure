# 0005 Interactive plots keep their layout while navigating

- Status: accepted
- Date: 2026-12-07
- Commit: fix: keep the layout of interactive plots while zooming

## Context
Zooming or panning a plotnine plot changed the size of its panel. plotnine's layout
engine sizes margins from all tick labels, also those outside the view, at the places
the previous draw left them; the next layout made room for labels just scrolled out.
Matplotlib's own constrained and tight layouts also shift axes a little as tick labels
change width.

## Decision
The layout is computed only for a new size of the figure (tab size, HiDPI), at the first
draw and after Home; navigating draws with the layout engine held. When it is computed,
labels are placed for the current view first and those outside it are hidden during the
layout, so that a resize after zooming is right too.

## Alternatives
Reporting the protrusion of out-of-view labels to plotnine: the maintainer's call, and
it would not stop the shifting of matplotlib's layouts, which is unwanted for any
figure.

## Consequences
Every interactive figure with a layout engine is drawn this way (`_interact.py`). Left
for later: plotnine fixes its tick breaks when drawing, so zooming far in shows few
ticks.

# 03 A paused animation which was zoomed leaves no ghost

## Goal
Pause, zoom, resume: only the moving line is seen.

## Findings
Reproduced with matplotlib 3.11.2 alone. `pause` draws the animated artists as ordinary
ones; after a zoom, the next blit takes what is on the canvas, the paused line with it,
as the background of the new view. In `examples/interactive.py` the click which zooms
also reaches the example's callback, which pauses.

## Design
- `_interact.py`: after events which resumed an animation, draw the figure in full and
  have the blit background taken again before the next tick. A full draw alone is not
  enough when a background for the view is cached already.
- `examples/interactive.py`: the click callback ignores clicks while a tool (pan, zoom)
  is on, as `picking` does.

## Tests
pytest of `_interact.py`: pause, zoom, resume, tick; the pixels of the line are those of
one line.

## Docs
None.

## Done
As planned, and one thing more: a release which zooms and a tick in one request left
the old view behind a running animation, so a drawing asked for now happens before a
tick.

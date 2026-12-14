# 02 Less space between a parameter's box and its name

## Goal

In the Parameters section of the Control tab the name of a parameter follows its box
closely, as a label follows a checkbox.

## Decisions

- Only the spacing changes here. Replacing the box altogether is a plan of its own
  (08); this fix is small and comes first. (Agent's.)

## Design

- `plexure-ui/src/live_view.rs`, `inputs`: the grid `inputs` has `egui`'s default
  `min_col_width`, `spacing().interact_size.x` (40 points), which the column of boxes is
  padded to. This is the likely cause (from reading, not measured): give the grid
  `min_col_width(0.0)`, and keep the other columns as wide as they were if the zero
  minimum narrows them.
- The gap left is the grid's item spacing.

## Tests

`egui_kittest`: the name's rectangle starts within the item spacing (with a point or two
of slack) of the box's right edge.

## Docs

None.

## Out of scope

Other grids of the Control tab, unless they have the same column of boxes.

## Done

As planned.

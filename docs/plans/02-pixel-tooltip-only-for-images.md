# 02 The pixel tooltip is for images only

## Goal
Plots have no "Tooltip" checkbox and no pixel tooltip: the colour of a pixel of a drawn
figure says nothing.

## Decisions
- Maintainer's decision: drop it for plots instead of fixing it.

## Design
`plexure-ui/src/image_view.rs`: show `pixel_tooltip_toggle` and pass `tooltip` to
`canvas` only when `!info.figure`. Arrays and images of plugins keep it.

## Tests
A UI test: a figure which is not interactive has no checkbox and no tooltip.

## Docs
Spec "Images" and "Plots", guide.

## Done
As planned, except that nothing changed for what is passed to `canvas`: it already asks
for no pixel of a figure, so only the checkbox was left to hide. The existing test of a
picture's missing tooltip now also checks for the checkbox.

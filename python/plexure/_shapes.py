"""The shapes drawn on images, in image pixels: ``(0, 0)`` is the top left corner
of the first pixel, ``x`` goes right and ``y`` down."""

import dataclasses
import math
from typing import Any

from ._plexure import _is_color


def _number(name: str, value: Any) -> float:
    # Also the scalars of numpy and torch; not text.
    if isinstance(value, (str, bytes, bytearray, bool)):
        raise TypeError(f"{name} must be a number, not {type(value).__name__}")
    try:
        number = float(value)
    except (TypeError, ValueError):
        raise TypeError(
            f"{name} must be a number, not {type(value).__name__}"
        ) from None
    if not math.isfinite(number):
        raise ValueError(f"{name} must be finite")
    return number


def _check_text(label: Any, color: Any) -> None:
    for name, value in [("label", label), ("color", color)]:
        if value is not None and not isinstance(value, str):
            raise TypeError(f"{name} must be a str or None, not {type(value).__name__}")
    if color is not None and not _is_color(color):
        raise ValueError(
            f"unknown color {color!r}: use '#rrggbb', '#rrggbbaa' or a name such as 'red'"
        )


@dataclasses.dataclass
class Rectangle:
    """A rectangle with its top left corner at ``x``, ``y``, ``w`` wide and ``h``
    high. ``color`` is written as in CSS (``"#ff0000"`` or ``"red"``); without
    one, rectangles are colored by their labels."""

    x: float
    y: float
    w: float
    h: float
    label: str | None = None
    color: str | None = None

    def __post_init__(self) -> None:
        for name in ["x", "y", "w", "h"]:
            setattr(self, name, _number(name, getattr(self, name)))
        if self.w < 0 or self.h < 0:
            raise ValueError("w and h must not be negative")
        _check_text(self.label, self.color)


@dataclasses.dataclass
class Point:
    """A point at ``x``, ``y``; ``label`` and ``color`` as of :class:`Rectangle`."""

    x: float
    y: float
    label: str | None = None
    color: str | None = None

    def __post_init__(self) -> None:
        self.x = _number("x", self.x)
        self.y = _number("y", self.y)
        _check_text(self.label, self.color)


@dataclasses.dataclass
class Polygon:
    """A closed polygon without holes, with at least three corners, ``points``, as
    ``(x, y)`` pairs (also an array of that shape); ``label`` and ``color`` as of
    :class:`Rectangle`."""

    points: list[tuple[float, float]]
    label: str | None = None
    color: str | None = None

    def __post_init__(self) -> None:
        points = []
        for point in self.points:
            if len(point) != 2:
                raise ValueError("the points of a polygon are (x, y) pairs")
            points.append((_number("x", point[0]), _number("y", point[1])))
        if len(points) < 3:
            raise ValueError("a polygon needs at least three points")
        self.points = points
        _check_text(self.label, self.color)


_SHAPES = (Rectangle, Point, Polygon)


MAX_TEXT = 300


def text_of(value: Any) -> str:
    """What ``str()`` says of ``value``, which the user lists it as; cut short."""
    try:
        text = str(value)
    except Exception as error:
        text = f"<str() failed: {type(error).__name__}: {error}>"
    text = " ".join(text.split())
    return text if len(text) <= MAX_TEXT else text[:MAX_TEXT] + "…"


def _shape(value: Any) -> dict:
    """``value`` as it is sent to be drawn: a shape, or an annotation model with
    one. ``text`` is what ``str()`` of it says."""
    text = text_of(value)
    if not isinstance(value, _SHAPES):
        from ._models import shape_field

        found = shape_field(value)
        value = value if found is None else found
    for cls in _SHAPES:
        if isinstance(value, cls):
            # Anew, so that what was changed since it was made is checked too.
            fields = {f.name: getattr(value, f.name) for f in dataclasses.fields(cls)}
            checked = cls(**fields)
            drawn = {"type": cls.__name__.lower(), **dataclasses.asdict(checked)}
            return {**drawn, "text": text}
    raise TypeError(f"{type(value).__name__} is not a shape that can be drawn")


def split(shapes: list) -> tuple[list, list]:
    """The shapes as they are drawn, and the texts which say what each is."""
    return (
        [{k: v for k, v in shape.items() if k != "text"} for shape in shapes],
        [shape.get("text", "") for shape in shapes],
    )


def shapes_of(value: Any):
    """What to draw for ``value``: a function from the index of an image in its
    batch to shapes, as they are sent. ``value`` is ``None``, a shape, a list of
    them for all images, or a list per image of such lists."""
    if value is None:
        return lambda index: []
    if not isinstance(value, (list, tuple)):
        shapes = [_shape(value)]
        return lambda index: shapes
    items = list(value)
    if not any(item is None or isinstance(item, (list, tuple)) for item in items):
        shapes = [_shape(item) for item in items]
        return lambda index: shapes
    per_image = []
    for item in items:
        if item is not None and not isinstance(item, (list, tuple)):
            raise TypeError("give either shapes, or a list of shapes per image")
        per_image.append([_shape(shape) for shape in item or []])
    return lambda index: per_image[index] if index < len(per_image) else []

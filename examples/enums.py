"""Enums, flags and `Literal`s: chosen from a dropdown, and shown as outputs.

Run `python examples/enums.py` to open it in the native UI, or
`python examples/enums.py --web` to serve it in the web UI.
"""

import enum
import sys
from typing import Literal

import plexure
from plexure import Parameter, bind, node


class Colour(enum.Enum):
    RED = "#ff0000"
    GREEN = "#00ff00"
    BLUE = "#0000ff"


class Style(enum.Flag):
    BOLD = enum.auto()
    ITALIC = enum.auto()
    UNDERLINE = enum.auto()


colour = Parameter(Colour, name="colour")


@node()
@bind(c=colour)
def hex_code(c: Colour) -> str:
    "An enum parameter is chosen from a dropdown"
    return c.value


@node()
def describe(
    style: Style = Style.BOLD, case: Literal["lower", "upper"] = "lower"
) -> str:
    "Any number of flags can be ticked; a Literal is like an enum"
    names = [flag.name for flag in style] or ["plain"]
    text = " and ".join(names)
    return text.upper() if case == "upper" else text.lower()


@node()
@bind(c=colour)
def next_colour(c: Colour) -> Colour:
    "Enums can be outputs too"
    colours = list(Colour)
    return colours[(colours.index(c) + 1) % len(colours)]


@node()
def parity(n: int = 3) -> Literal["even", "odd"]:
    return "odd" if n % 2 else "even"


if __name__ == "__main__":
    plexure.show(web="--web" in sys.argv)

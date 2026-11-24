"""An example compute graph.

Run `python examples/basic.py` to open it in the native UI, or
`python examples/basic.py --web` to serve it in the web UI.
"""

import sys

import plexure
from plexure import Parameter, bind, node


@node()
def compute() -> int:
    "Some very complex computation"
    return 42


@node()
@bind(value=compute)
def answer(value: int) -> str:
    "Formulate the answer to the ultimate question"
    return f"The answer is {value}"


@node()
def foo(x: float) -> float:
    "Non-bound inputs result in implicit parameter definitions"
    return 2 * x


param = Parameter(float, name="x")


@node()
@bind(x=param)
def bar(x: float) -> float:
    "Binding inputs to a Parameter results in explicit parameter definition"
    return 2 * x


@node()
@bind(y=param, z=bar)
def baz(y: float, z: float) -> float:
    "The same explicit parameter can be bound in multiple nodes"
    return 3 * y + z


if __name__ == "__main__":
    plexure.show(web="--web" in sys.argv)

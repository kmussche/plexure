"""Disabled nodes are not computed, and neither is what takes their results.

Disable `report` from its menu in the graph or the outputs (or with
`plexure disable report`): it is faded and its tab keeps what it showed, while
`total` is still computed when `count` changes. Disable `numbers` and everything
is faded, `count` too, as only disabled nodes take it. What is disabled so is
kept with the file, across reloads and restarts.

`upload` is disabled in the code, which cannot be undone in the UI.

Run `python examples/disabling.py` to open it in the native UI, or
`python examples/disabling.py --web` to serve it in the web UI.
"""

import sys

import plexure
from plexure import Parameter, bind, node

count = Parameter[int]("count", min=1, max=1_000, default=10)


@node()
@bind(count=count)
def numbers(count: int) -> list:
    return list(range(count))


@node()
@bind(values=numbers)
def total(values: list) -> int:
    return sum(values)


@node()
@bind(values=numbers)
def report(values: list) -> str:
    return f"{len(values)} numbers, the largest is {max(values)}"


@node(disable=True)
@bind(text=report)
def upload(text: str) -> str:
    "Would send the report somewhere: switched off in the code until that is done"
    return f"uploaded: {text}"


if __name__ == "__main__":
    plexure.show(web="--web" in sys.argv)

"""Metadata kept by a node: the key of a table is not only a `Parameter` but also a
node returning one, whose value is computed. Here `sample` offers the samples which
exist (the files of a folder, a database, ...) and notes are kept per sample.

Run `python examples/metadata_by_node.py` to open it in the native UI, or
`python examples/metadata_by_node.py --web` to serve it in the web UI.
"""

import dataclasses
import sys

import numpy as np

import plexure
from plexure import Parameter, Rectangle, bind, image, metadata, node


@node()
def sample() -> Parameter[str]:
    "Which sample is looked at: what the node says it can be is what is offered"
    return Parameter[str](choices=["alpha", "beta", "gamma"], default="alpha")


# The node comes first: the records follow the value it gives.
@metadata(keys=[sample], many=True)
@dataclasses.dataclass
class Spot:
    where: Rectangle
    note: str = ""


@node()
@image("HxW", annotate=Spot)
@bind(sample=sample)
def picture(sample: str) -> np.ndarray:
    "Noise which differs by sample: draw on it"
    rng = np.random.default_rng(sum(map(ord, sample)))
    return rng.integers(0, 255, (80, 120), dtype=np.uint8)


if __name__ == "__main__":
    plexure.show(web="--web" in sys.argv)

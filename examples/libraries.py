"""Using the nodes of a library, ``signal_lib.py``, which lies beside this file.

``with_inputs`` makes a node of the graph of a node of a library, with what it
takes from the library. A second use has a name of its own.
"""

import math

import signal_lib

import plexure


@plexure.node()
def recording(samples: int = 64, frequency: float = 3.0) -> list[float]:
    return [
        1.0 + math.sin(2 * math.pi * frequency * i / samples) for i in range(samples)
    ]


# The node `signal_lib.spectrum`, and `signal_lib.detrended` upstream of it.
spectrum = signal_lib.spectrum.with_inputs(data=recording)
# Takes the same from the library, so shares `signal_lib.detrended`.
coarse = signal_lib.spectrum.with_inputs(
    data=recording, bins=plexure.Parameter[int]("coarse", default=4), name="coarse"
)
peak = signal_lib.peak.with_inputs(values=spectrum)
# Nothing is connected to it: it is shown disabled, saying "not connected".
unused = signal_lib.peak.with_inputs(name="unconnected")

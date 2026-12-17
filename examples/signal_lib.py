"""A library of nodes: used by ``libraries.py``, not opened by itself.

``spectrum`` takes a signal through ``detrended``, which comes with it wherever
it is used. ``data`` is to be connected by whoever uses them.
"""

import cmath

import plexure

plexure.library()


@plexure.node()
@plexure.bind(data=plexure.Input())
def detrended(data: list, order: int = 1) -> list[float]:
    """The signal less its mean (``order`` 1), or as it is (0)."""
    mean = sum(data) / len(data) if order else 0.0
    return [value - mean for value in data]


@plexure.node()
@plexure.bind(signal=detrended)
def spectrum(signal: list, bins: int = 8) -> list[float]:
    """The sizes of the first ``bins`` frequencies of the signal."""
    n = len(signal)
    return [
        abs(
            sum(x * cmath.exp(-2j * cmath.pi * k * i / n) for i, x in enumerate(signal))
        )
        for k in range(bins)
    ]


@plexure.node()
@plexure.bind(values=plexure.Input())
def peak(values: list) -> int:
    """Where the largest value is."""
    return max(range(len(values)), key=lambda i: values[i])

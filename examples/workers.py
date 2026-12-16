"""Named workers: a node which may crash is kept apart from the others.

Set `crash` and `total` takes its worker down, as a faulty native library would. The
other nodes go on, `numbers` keeps its result, and setting `crash` back starts a new worker.
"""

import ctypes
import os

from plexure import bind, node


@node(cache=True)
def numbers(count: int = 5) -> list:
    return list(range(count))


@node(worker="risky")
@bind(values=numbers)
def total(values: list, crash: bool = False) -> int:
    if crash:
        ctypes.string_at(0)  # Reads address 0: a segmentation fault.
    return sum(values)


@node()
@bind(value=total)
def report(value: int) -> str:
    return f"{value}, reported by process {os.getpid()}"

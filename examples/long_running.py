"""Long computations: progress bars, cancelling, confirming and lazy nodes.

Run `python examples/long_running.py` to open it in the native UI, or
`python examples/long_running.py --web` to serve it in the web UI. Then:

1. `train` starts right away. The Runs tab and its row show how far it is and
   how long it will still take.
2. Press ⏹ in the row of `train`, or "Cancel" in the Runs tab: the node stops, `report` does not run, and
   ▶ in the row of `train` runs it again.
3. Change `epochs` while it runs: the run underway is told to stop, and another
   one starts.
4. `search` does not know how much there is to do, so it only counts.
5. Once `train` is done, `publish` waits to be confirmed: press "Confirm" in the
   Runs tab, or ✔ in its row. It asks again after every change.
6. `history` and `score` are lazy: nothing computes them yet. Open the value of
   `history` (🔍) and it is computed, and again after every change while its tab
   is open. `score` is only a number, which has no tab: ▶ in its row computes it.
7. The Runs tab keeps what ran, also what was cancelled or discarded as `epochs`
   changed, each with the parameter values it ran with.

It needs nothing besides plexure.
"""

import sys
import time
from collections.abc import Callable

import plexure
from plexure import bind, cancel, node, progress


@node()
@bind(set_progress=progress(), stop=cancel())
def train(
    set_progress: Callable[[float, float | None], None],
    stop: Callable[[], bool],
    epochs: int = 100,
    seconds_per_epoch: float = 0.1,
) -> float:
    """Pretends to train a model."""
    loss = 1.0
    for epoch in range(epochs):
        if stop():
            # Whatever happens from here on is discarded.
            raise RuntimeError("cancelled")
        time.sleep(seconds_per_epoch)
        loss *= 0.97
        set_progress(epoch + 1, epochs)
    return loss


@node()
@bind(loss=train)
def report(loss: float) -> str:
    return f"final loss: {loss:.4f}"


# For what should not happen by accident, such as what costs money.
@node(confirm=True)
@bind(loss=train)
def publish(loss: float) -> str:
    """Pretends to publish the model."""
    time.sleep(1)
    return f"published a model with a loss of {loss:.4f}"


# Only computed once something shows it.
@node(lazy=True)
@bind(loss=train)
def history(loss: float) -> dict:
    time.sleep(2)
    return {"final": loss, "halves": [loss * 2**i for i in range(5)]}


@node(lazy=True)
@bind(loss=train)
def score(loss: float) -> float:
    time.sleep(2)
    return 1 - loss


@node()
@bind(set_progress=progress(), stop=cancel())
def search(
    set_progress: Callable[[float, float | None], None],
    stop: Callable[[], bool],
    target: int = 3_000_000,
) -> int:
    """The first number whose square is at least `target`, found the slow way."""
    number = 0
    while number * number < target and not stop():
        number += 1
        if number % 100 == 0:
            time.sleep(0.1)
        set_progress(number, None)  # how far there is to go is unknown
    return number


if __name__ == "__main__":
    plexure.show(web="--web" in sys.argv)

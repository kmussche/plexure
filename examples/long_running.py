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
   `upload` is an action which returns nothing: once confirmed its row says
   "done", and `announce`, bound to it, runs after it.
6. `history` and `score` are lazy: nothing computes them yet. Open the value of
   `history` (🔍) and it is computed, and again after every change while its tab
   is open. `score` is only a number, which has no tab: ▶ in its row computes it.
7. The Runs tab keeps what ran, also what was cancelled or discarded as `epochs`
   changed, each with the parameter values it ran with.

It needs nothing besides Plexure.
"""

import sys
import time

import plexure
from plexure import Run, SetProgress, ShouldStop, bind, node


@node()
def train(run: Run, epochs: int = 100, seconds_per_epoch: float = 0.1) -> float:
    """Pretends to train a model."""
    loss = 1.0
    # Reports progress, and stops here once cancelled: whatever happens after
    # that is discarded.
    for _ in run.track(range(epochs)):
        time.sleep(seconds_per_epoch)
        loss *= 0.97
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


# An action: nothing to return, so no return annotation is needed with `confirm`.
@node(confirm=True)
@bind(loss=train)
def upload(loss: float):
    """Pretends to upload the model."""
    time.sleep(1)
    print(f"uploaded a model with a loss of {loss:.4f}")


# Bound to an action, it is given None once that ran.
@node()
@bind(uploaded=upload)
def announce(uploaded: None) -> str:
    return "the model is uploaded"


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
def search(
    set_progress: SetProgress,
    stop: ShouldStop,
    target: int = 3_000_000,
) -> int:
    """The first number whose square is at least `target`, found the slow way."""
    number = 0
    while number * number < target and not stop():
        number += 1
        if number % 100 == 0:
            time.sleep(0.1)
        set_progress(number)  # how far there is to go is unknown
    return number


if __name__ == "__main__":
    plexure.show(web="--web" in sys.argv)

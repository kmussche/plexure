"""GStreamer pipelines as results of nodes (a plugin, experimental): nodes
annotated ``-> Gst.Pipeline``, or decorated with :func:`pipeline`, show what they
return as a pipeline: a graph of elements which a UI looks at, plays and changes.

GStreamer (``gi``) is imported only once there is a pipeline: it is optional, and
comes from nix, not from PyPI. See ``docs/specification.md``.
"""

import threading
import traceback
from collections.abc import Callable
from typing import Any, TypeVar

import plexure
from plexure._plugin import Described, Reply, WorkerPlugin

__all__ = ["pipeline", "plugin"]

F = TypeVar("F", bound=Callable[..., Any])

#: What the actions of a view make the state of a pipeline.
STATES = {"play": "playing", "pause": "paused", "stop": "null"}


def pipeline() -> Callable[[F], F]:
    """Show what the decorated node returns, a description as ``gst-launch-1.0``
    takes it or a ``Gst.Pipeline``, as a GStreamer pipeline. Not needed for nodes
    annotated to return ``Gst.Pipeline``. Apply it below ``@node()``."""
    return plexure.view("gstreamer")  # pyright: ignore[reportAttributeAccessIssue, reportReturnType]


def _message(error: BaseException) -> str:
    return "".join(traceback.format_exception_only(error)).strip()


class Gstreamer(WorkerPlugin):
    def __init__(self) -> None:
        # The pipelines of unforgotten runs, with the node of each run.
        self.pipelines: dict[int, tuple[int, Any]] = {}
        # The state the user last chose for the pipeline of a node.
        self.wanted_states: dict[int, str] = {}
        # Serializes changes of the above, made from several threads.
        self.lock = threading.Lock()

    def describe(self, node: int, result: Any) -> Described:
        # Failing to show it is not a failure of the computation.
        try:
            view = self.make_view(result)
            count = view.count()
        except Exception as error:
            entry: dict = {"error": _message(error)}
            if findings := getattr(error, "findings", None):
                entry["findings"] = findings
            return Described(entry)
        return Described({"elements": count}, view, f"pipeline of {count} elements")

    def make_view(self, result: Any) -> Any:
        from plexure.ext.gstreamer import _pipeline

        if isinstance(result, str):
            return _pipeline.PipelineView(*_pipeline.parse(result))
        if not _pipeline.is_pipeline(result):
            raise TypeError(
                f"neither a description nor a Gst.Pipeline: {type(result).__qualname__}"
            )
        # The same object returned again: one view of it.
        for _, view in list(self.pipelines.values()):
            if view.pipeline is result:
                return view
        return _pipeline.PipelineView(result)

    def mismatch(self, node: int, result: Any) -> bool:
        from plexure.ext.gstreamer import _pipeline

        return not (isinstance(result, str) or _pipeline.is_pipeline(result))

    def keep(self, node: int, run: int, kept: Any) -> None:
        """Takes the pipeline of a new run, putting it into the state the user
        chose for the one it replaces."""
        # Only the newest of a node runs: older cached ones are stopped.
        for other, old in list(self.pipelines.values()):
            if other == node and old is not kept:
                old.stop()
        self.pipelines[run] = (node, kept)
        wanted = self.wanted_states.get(node)
        if wanted in ("playing", "paused"):
            try:
                kept.change(wanted)
            except Exception:
                traceback.print_exc()

    def handle(self, what: str, payload: Any) -> Reply:
        if what == "pipeline":
            return Reply(self.look(payload))
        if what == "pipelines":
            return Reply(self.listing(payload))
        if what == "tap":
            return self.tap(payload)
        return super().handle(what, payload)

    def found(self, run: int) -> tuple[int, Any]:
        found = self.pipelines.get(run)
        if found is None:
            raise LookupError("this result is no longer available")
        return found

    def look(self, query: dict) -> dict:
        """What the pipeline of a run is like, after doing what is asked."""
        node, view = self.found(query["run"])
        action = query.get("action")
        content = view.query(query.get("element"), action)
        if action is not None and action["do"] != "set" and not content["refused"]:
            self.wanted_states[node] = STATES[action["do"]]
        return content

    def listing(self, control: dict | None) -> list[dict]:
        """The pipelines of all runs, after doing something with one if asked."""
        refused = None
        if control is not None:
            node, view = self.found(control["run"])
            action = control["action"]
            refused = view.query(None, action)["refused"]
            if action["do"] != "set" and not refused:
                self.wanted_states[node] = STATES[action["do"]]
        return [
            {
                **view.summary(),
                "run": run,
                "node_index": node,
                "refused": refused
                if control is not None and control["run"] == run
                else None,
            }
            for run, (node, view) in sorted(self.pipelines.items())
        ]

    def tap(self, query: dict) -> Reply:
        """A buffer passing a pad; waits for one."""
        _, view = self.found(query["run"])
        tap = view.tap(query["element"], query["pad"])
        content, data = tap.query(
            query.get("hold", False), query.get("limit"), query.get("have", 0)
        )
        return Reply(content, data)

    def forget(self, run: int) -> None:
        found = self.pipelines.pop(run, None)
        if found is not None:
            view = found[1]
            if all(other is not view for _, other in self.pipelines.values()):
                view.close()

    def shutdown(self) -> None:
        # Before the process ends, so that e.g. files are closed.
        for _, view in list(self.pipelines.values()):
            view.close()


def plugin() -> WorkerPlugin:
    return Gstreamer()

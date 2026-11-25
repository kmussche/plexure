"""The process that runs node functions for ``plexure ui`` and ``plexure web``.

``python -m plexure._worker SCRIPT.py`` imports the script and then speaks JSON
lines (see ``plexure-core/src/protocol.rs``): events on stdout, requests on stdin.
Every run happens on its own thread. It exits when stdin is closed.
"""

import importlib.util
import inspect
import json
import os
import sys
import threading
import traceback
from pathlib import Path

import plexure
from plexure._plexure import node_functions

# Longer result texts are cut off.
MAX_TEXT = 10_000
# Longer table cells are cut off.
MAX_CELL = 200
# The most rows one page has (as in ``plexure-core/src/table.rs``).
MAX_PAGE = 1000
# How many sort orders are kept per data frame.
MAX_ORDERS = 4

CONVERT = {
    "float": float,
    "int": int,
    "bool": lambda text: text == "true",
    "str": str,
}


def _clean(text: str) -> str:
    """Replaces lone surrogates, which cannot be sent."""
    return text.encode("utf-8", "backslashreplace").decode("utf-8")


def _text(value: object) -> str:
    text = _clean(str(value))
    return text if len(text) <= MAX_TEXT else text[:MAX_TEXT] + "…"


def _is_dataframe(value: object) -> bool:
    # Polars is optional: without it having been imported there are no data frames.
    polars = sys.modules.get("polars")
    return polars is not None and isinstance(value, polars.DataFrame)


def _cell(value: object) -> str | None:
    if value is None:
        return None
    text = _clean(str(value))
    return text if len(text) <= MAX_CELL else text[:MAX_CELL] + "…"


class Table:
    """A data frame a node returned, from which the UI fetches pages of rows."""

    def __init__(self, frame) -> None:
        # A (cheap) copy, so that in-place changes downstream do not show up.
        self.frame = frame.clone()
        self.lock = threading.Lock()
        # Row indices in sorted order, by (column, descending); oldest first.
        self.orders: dict = {}

    def info(self) -> dict:
        return {
            "rows": self.frame.height,
            "columns": [
                {"name": _clean(name), "dtype": _clean(str(dtype))}
                for name, dtype in self.frame.schema.items()
            ],
        }

    def order(self, column: int, descending: bool):
        # Locked, so that quick successive requests do not sort the same twice.
        with self.lock:
            key = (column, descending)
            order = self.orders.pop(key, None)
            if order is None:
                series = self.frame.to_series(column)
                order = series.arg_sort(descending=descending, nulls_last=True)
            self.orders[key] = order
            while len(self.orders) > MAX_ORDERS:
                del self.orders[next(iter(self.orders))]
            return order

    def rows(self, sort: dict | None, offset: int, limit: int) -> list:
        limit = min(limit, MAX_PAGE)
        if sort is None:
            page = self.frame.slice(offset, limit)
        else:
            order = self.order(sort["column"], sort["descending"])
            page = self.frame[order.slice(offset, limit)]
        # Column by column: unlike ``page.rows()`` this also works for no columns.
        columns = [[_cell(v) for v in series.to_list()] for series in page]
        return [list(row) for row in zip(*columns)]


def _mismatch(value: object, annotation: str) -> bool:
    """Whether ``value`` is not what a (supported) return annotation promises."""
    if annotation == "float":
        return isinstance(value, bool) or not isinstance(value, (float, int))
    if annotation == "int":
        return isinstance(value, bool) or not isinstance(value, int)
    if annotation == "bool":
        return not isinstance(value, bool)
    if annotation == "str":
        return not isinstance(value, str)
    if annotation == "polars.DataFrame":
        return not _is_dataframe(value)
    return False


def _failure(error: BaseException) -> dict:
    # Leave out the worker's own frame.
    tb = error.__traceback__.tb_next if error.__traceback__ else None
    return {
        "message": _clean("".join(traceback.format_exception_only(error))).strip(),
        "details": _clean(
            "".join(traceback.format_exception(type(error), error, tb))
        ).strip(),
    }


class Worker:
    def __init__(self, out) -> None:
        self.out = out
        self.lock = threading.Lock()
        self.results: dict[int, object] = {}
        self.tables: dict[int, Table] = {}
        self.functions: list = []
        self.returns: list[str] = []

    def send(self, event: dict) -> None:
        line = json.dumps(event)
        with self.lock:
            self.out.write(line + "\n")
            self.out.flush()

    def load(self, script: Path) -> bool:
        try:
            sys.path[0] = str(script.parent)
            spec = importlib.util.spec_from_file_location("__plexure__", script)
            if spec is None or spec.loader is None:
                raise ImportError(f"{script} is not a Python file")
            module = importlib.util.module_from_spec(spec)
            sys.modules[spec.name] = module
            # Compiled from the source every time: the bytecode cache can miss an
            # edit made within a second of the previous one.
            exec(compile(script.read_bytes(), str(script), "exec"), module.__dict__)
            graph = plexure.graph()
            self.functions = node_functions()
            self.returns = [node["returns"] for node in graph["nodes"]]
        except BaseException as error:
            self.send({"event": "load_error", "error": _failure(error)["details"]})
            return False
        self.send({"event": "loaded", "graph": graph})
        return True

    def start(self, request: dict) -> None:
        """Gathers the arguments right away, then calls the function on a thread."""
        run, node = request["run"], request["node"]
        try:
            function = self.functions[node]
            values = {}
            for arg in request["args"]:
                if arg["kind"] == "result":
                    values[arg["name"]] = self.results[arg["run"]]
                else:
                    values[arg["name"]] = CONVERT[arg["ty"]](arg["text"])
            positional = []
            for name, parameter in inspect.signature(function).parameters.items():
                if parameter.kind is parameter.POSITIONAL_ONLY:
                    positional.append(values.pop(name, parameter.default))
        except Exception as error:
            self.send({"event": "failed", "run": run, "failure": _failure(error)})
            return
        threading.Thread(
            target=self.call, args=(run, node, function, positional, values), daemon=True
        ).start()

    def call(self, run, node, function, positional, keywords) -> None:
        try:
            result = function(*positional, **keywords)
            table = Table(result) if _is_dataframe(result) else None
            if table is None:
                text = _text(result)
            else:
                text = f"{result.height} rows × {result.width} columns"
            output = {
                "text": text,
                "ty": type(result).__qualname__,
                "mismatch": _mismatch(result, self.returns[node]),
            }
            if table is not None:
                output["table"] = table.info()
        except BaseException as error:
            self.send({"event": "failed", "run": run, "failure": _failure(error)})
            return
        # Stored before reporting, so that it is there when it gets used.
        self.results[run] = result
        if table is not None:
            self.tables[run] = table
        self.send({"event": "done", "run": run, "output": output})

    def forget(self, run: int) -> None:
        self.results.pop(run, None)
        self.tables.pop(run, None)

    def page(self, request: dict) -> None:
        """Answers on a thread: sorting a large data frame takes a while."""
        threading.Thread(target=self.send_page, args=(request,), daemon=True).start()

    def send_page(self, request: dict) -> None:
        query = request["query"]
        try:
            table = self.tables.get(query["run"])
            if table is None:
                raise LookupError("this result is no longer available")
            rows = table.rows(query["sort"], query["offset"], query["limit"])
            result = {"Ok": rows}
        except BaseException as error:
            result = {"Err": _failure(error)["message"]}
        self.send({"event": "page", "id": request["id"], "rows": result})


def main() -> None:
    # Keep the protocol channels to ourselves: what the script prints goes to
    # stderr, and it reads nothing from stdin.
    requests = os.fdopen(os.dup(0), "r", encoding="utf-8")
    events = os.fdopen(os.dup(1), "w", encoding="utf-8", errors="backslashreplace")
    null = os.open(os.devnull, os.O_RDONLY)
    os.dup2(null, 0)
    os.dup2(2, 1)
    sys.stdout = sys.stderr
    os.environ["PLEXURE_WORKER"] = "1"

    script = Path(sys.argv[1]).resolve()
    sys.argv = [str(script)]
    worker = Worker(events)
    if worker.load(script):
        for line in requests:
            request = json.loads(line)
            if request["op"] == "run":
                worker.start(request)
            elif request["op"] == "page":
                worker.page(request)
            else:
                for run in request["runs"]:
                    worker.forget(run)
    sys.stderr.flush()
    # Do not wait for computations that are still running.
    os._exit(0)


if __name__ == "__main__":
    main()

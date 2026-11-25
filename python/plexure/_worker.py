"""The process that runs node functions for ``plexure ui`` and ``plexure web``.

``python -m plexure._worker SCRIPT.py`` imports the script and then speaks JSON
lines (see ``plexure-core/src/protocol.rs``): events on stdout, requests on stdin.
Every run happens on its own thread. It exits when stdin is closed.
"""

import array
import base64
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
# The largest single image, in bytes of its values.
MAX_IMAGE_BYTES = 256 * 1024 * 1024

# Array data types sent as they are (as in ``plexure-core/src/image.rs``), and
# those converted without loss.
DTYPES = {
    "bool",
    *(f"{kind}{bits}" for kind in ("uint", "int") for bits in (8, 16, 32, 64)),
    "float32",
    "float64",
}
CONVERTED = {"float16": "float32", "bfloat16": "float32"}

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


def _is_pil_image(value: object) -> bool:
    # Like polars, PIL is optional.
    pil = sys.modules.get("PIL.Image")
    return pil is not None and isinstance(value, pil.Image)


def _check_size(width: int, height: int, channels: int, itemsize: int) -> None:
    if width == 0 or height == 0:
        raise ValueError("the image is empty")
    if width * height * channels * itemsize > MAX_IMAGE_BYTES:
        raise ValueError(f"the image of {width} × {height} pixels is too large to show")


def _pixels(dtype: str, width: int, height: int, channels: int, data: bytes) -> dict:
    return {
        "dtype": dtype,
        "width": width,
        "height": height,
        "channels": channels,
        "data": base64.b64encode(data).decode("ascii"),
    }


class ArrayImages:
    """The images in an array a node with ``@image`` returned.

    Any array that ``numpy.asarray`` takes will do, such as those of numpy, torch
    (on the CPU, without gradient) and jax.
    """

    def __init__(self, value: object, spec: dict) -> None:
        import numpy

        values = numpy.asarray(value)
        dims = spec["dims"]
        axes = dims.split("x")
        shape = " × ".join(map(str, values.shape)) or "()"
        channel = spec["channel"]
        if values.ndim != len(axes) or (
            channel is not None and values.shape[channel] != spec["channels"]
        ):
            raise ValueError(f"an array of shape {shape} does not match dims {dims}")
        name = values.dtype.name
        if name not in DTYPES and name not in CONVERTED:
            raise TypeError(f"arrays of {name} cannot be shown as images")
        sent = CONVERTED.get(name, name)

        # To (batch,) height, width, channels.
        order = [spec["height"], spec["width"]]
        if spec["batch"] is not None:
            order.insert(0, spec["batch"])
        if channel is not None:
            order.append(channel)
        values = values.transpose(order)
        batch = values.shape[0] if spec["batch"] is not None else None
        if batch == 0:
            raise ValueError("the batch is empty")
        height, width = values.shape[0 if batch is None else 1 :][:2]
        channels = spec["channels"]
        _check_size(width, height, channels, numpy.dtype(sent).itemsize)

        # A copy, so that in-place changes downstream do not show up.
        little = numpy.dtype(sent).newbyteorder("<")
        values = numpy.array(values, dtype=little, order="C", copy=True)
        self.values = values.reshape((batch or 1, height, width, channels))
        self.dtype = sent
        self.info = {
            "dims": dims,
            "batch": batch,
            "width": width,
            "height": height,
            "channels": channels,
            "dtype": name,
            "vmin": spec["vmin"],
            "vmax": spec["vmax"],
        }

    def pixels(self, index: int) -> dict:
        if not 0 <= index < len(self.values):
            raise IndexError(f"there is no image {index}")
        _, height, width, channels = self.values.shape
        data = self.values[index].tobytes()
        return _pixels(self.dtype, width, height, channels, data)


class PilImage:
    """A PIL image a node returned. Needs nothing but PIL itself."""

    # By mode: data type, channels and the values shown as black and white (None
    # for the limits of the data type).
    MODES = {
        "L": ("uint8", 1, None),
        "LA": ("uint8", 2, None),
        "RGB": ("uint8", 3, None),
        "RGBA": ("uint8", 4, None),
        "I;16": ("uint16", 1, None),
        "I;16L": ("uint16", 1, None),
        "I;16N": ("uint16", 1, None),
        "I;16B": ("uint16", 1, None),
        # Mostly used for 16 bit images; the limits of int32 would show black.
        "I": ("int32", 1, (0, 65535)),
        "F": ("float32", 1, None),
    }

    def __init__(self, image) -> None:
        mode = image.mode
        note = None if mode in ("L", "LA", "RGB", "RGBA") else f"PIL mode {mode}"
        if mode in self.MODES:
            image = image.copy()
        else:
            if mode == "1":
                target = "L"
            else:
                target = "RGBA" if image.has_transparency_data else "RGB"
            image = image.convert(target)
            note = f"{note}, shown as {target}"
        self.dtype, self.channels, limits = self.MODES[image.mode]
        itemsize = {"uint8": 1, "uint16": 2}.get(self.dtype, 4)
        _check_size(image.width, image.height, self.channels, itemsize)
        self.data = image.tobytes()
        if image.mode == "I;16B":
            swapped = array.array("H", self.data)
            swapped.byteswap()
            self.data = swapped.tobytes()
        self.size = image.size
        self.info = {
            "width": image.width,
            "height": image.height,
            "channels": self.channels,
            "dtype": self.dtype,
            "note": note,
            "vmin": limits[0] if limits else None,
            "vmax": limits[1] if limits else None,
        }

    def pixels(self, index: int) -> dict:
        if index != 0:
            raise IndexError(f"there is no image {index}")
        return _pixels(self.dtype, *self.size, self.channels, self.data)


def _image_text(info: dict) -> str:
    batch = info.get("batch")
    what = "image" if batch is None else f"batch of {batch} images"
    return f"{what} · {info['width']} × {info['height']} pixels"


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
    if annotation == "PIL.Image.Image":
        return not _is_pil_image(value)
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
        self.images: dict[int, ArrayImages | PilImage] = {}
        self.functions: list = []
        self.returns: list[str] = []
        # The ``@image`` of each node, if it has one.
        self.specs: list[dict | None] = []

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
            self.specs = [node.get("image") for node in graph["nodes"]]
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
            table = images = image_error = None
            spec = self.specs[node]
            if spec is not None or _is_pil_image(result):
                # Failing to show it is not a failure of the computation.
                try:
                    if spec is not None:
                        images = ArrayImages(result, spec)
                    else:
                        images = PilImage(result)
                except Exception as error:
                    image_error = _failure(error)["message"]
            elif _is_dataframe(result):
                table = Table(result)
            if table is not None:
                text = f"{result.height} rows × {result.width} columns"
            elif images is not None:
                text = _image_text(images.info)
            else:
                text = _text(result)
            output = {
                "text": text,
                "ty": type(result).__qualname__,
                "mismatch": _mismatch(result, self.returns[node]),
            }
            if table is not None:
                output["table"] = table.info()
            if images is not None:
                output["image"] = images.info
            if image_error is not None:
                output["image_error"] = image_error
        except BaseException as error:
            self.send({"event": "failed", "run": run, "failure": _failure(error)})
            return
        # Stored before reporting, so that it is there when it gets used.
        self.results[run] = result
        if table is not None:
            self.tables[run] = table
        if images is not None:
            self.images[run] = images
        self.send({"event": "done", "run": run, "output": output})

    def forget(self, run: int) -> None:
        self.results.pop(run, None)
        self.tables.pop(run, None)
        self.images.pop(run, None)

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

    def image(self, request: dict) -> None:
        """Answers on a thread: encoding a large image takes a while."""
        threading.Thread(target=self.send_image, args=(request,), daemon=True).start()

    def send_image(self, request: dict) -> None:
        query = request["query"]
        try:
            images = self.images.get(query["run"])
            if images is None:
                raise LookupError("this result is no longer available")
            result = {"Ok": images.pixels(query["index"])}
        except BaseException as error:
            result = {"Err": _failure(error)["message"]}
        self.send({"event": "image", "id": request["id"], "pixels": result})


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
            elif request["op"] == "image":
                worker.image(request)
            else:
                for run in request["runs"]:
                    worker.forget(run)
    sys.stderr.flush()
    # Do not wait for computations that are still running.
    os._exit(0)


if __name__ == "__main__":
    main()

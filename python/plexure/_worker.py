"""The process that runs node functions for ``plexure ui`` and ``plexure web``.

``python -m plexure._worker SCRIPT.py`` imports the script and then speaks JSON
lines (see ``plexure-core/src/protocol.rs``): events on stdout, requests on stdin.
Every run happens on its own thread. It exits when stdin is closed.
"""

import array
import base64
import collections
import contextlib
import copy
import csv
import dataclasses
import enum
import faulthandler
import importlib.util
import inspect
import io
import json
import math
import os
import pickle
import signal
import sys
import threading
import time
import tokenize
import traceback
import typing
from collections.abc import Callable
from pathlib import Path
from typing import Any, ClassVar

import plexure
from plexure import (
    _codec,
    _digest,
    _display,
    _frames,
    _logging,
    _plugin,
    _pyodide,
    _setter,
    _shapes,
    _spare,
    _store,
    _track,
    _version,
)
from plexure._plexure import (
    claimed_plugin,
    node_annotations,
    node_choices,
    node_decisions,
    node_functions,
    node_transforms,
    table_classes,
)
from plexure._types import Parameters, Run

# Longer result texts are cut off.
MAX_TEXT = 10_000
# Longer table cells are cut off.
MAX_CELL = 200
# The most columns of an array shown: a page has the cells of all of them.
MAX_ARRAY_COLUMNS = 1000
# The most rows one page has (as in ``plexure-core/src/table.rs``).
MAX_PAGE = 1000
# How many sort orders are kept per data frame.
MAX_ORDERS = 4
# The least seconds between two reports of progress of a run.
PROGRESS_INTERVAL = 0.1
# How many things a run keeps of what it displays; the rest is not kept.
MAX_DISPLAYS = 25
# The least seconds between two reports of what a run displays.
DISPLAY_INTERVAL = 0.25
# How long runs which can be told to stop get to do so when Plexure is gone.
EXIT_GRACE = 10.0
# The largest single image, in bytes of its values.
MAX_IMAGE_BYTES = 256 * 1024 * 1024
# The largest SVG drawing of a plot, which the UI has to draw itself.
MAX_SVG_BYTES = 32 * 1024 * 1024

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
    "pathlib.Path": Path,
}


def _clean(text: str) -> str:
    """Replaces lone surrogates, which cannot be sent."""
    return text.encode("utf-8", "backslashreplace").decode("utf-8")


def _query_frame(data: dict, library: str = _frames.POLARS):
    """The data frame of the stored results of a node (``QueryData``), of the
    library the input is annotated with."""
    columns = data["columns"]
    # The shape columns of metadata have types only Polars is given.
    if library != _frames.POLARS:
        values = [
            [float(v) for v in values] if column["dtype"] == "Float64" else values
            for column, values in zip(columns, data["values"])
        ]
        names = [c["name"] for c in columns]
        return _frames.build(names, [c["dtype"] for c in columns], values, library)
    import polars

    series = []
    for column, values in zip(data["columns"], data["values"]):
        if column["dtype"] == "Points":
            # The corners of polygons.
            dtype = polars.List(polars.List(polars.Float64))
        else:
            dtype = getattr(polars, column["dtype"])
        if dtype == polars.Float64:
            # Also those which are not finite, which are text.
            values = [float(value) for value in values]
        series.append(polars.Series(column["name"], values, dtype=dtype))
    return polars.DataFrame(series)


def _annotations(data: dict, form: str, layer: tuple | None, library: str):
    """What a node bound to a table of metadata is given: ``data`` has the
    columns of the records, ``layer`` says what they are (see
    ``node_annotations``)."""
    if layer is None:
        raise TypeError("there is no such table of metadata")
    cls, shape, fields = layer
    if form == "frame":
        if shape is None:
            return _query_frame(data, library)
        import polars

        frame = _query_frame(data)
        # What is of the shape is one column, as a struct.
        names = {
            plexure.Rectangle: ["x", "y", "w", "h"],
            plexure.Point: ["x", "y"],
            plexure.Polygon: ["points"],
        }[shape[2]] + ["label", "color"]
        # The fields come last; the columns before them are the rest.
        plain = len(data["values"]) - len(fields)
        columns = [c["name"] for c in data["columns"]][:plain]
        first = columns.index(names[0])
        struct = polars.struct([polars.col(name) for name in names]).alias(shape[0])
        order = [
            *columns[:first],
            shape[0],
            *[c["name"] for c in data["columns"]][plain:],
        ]
        return frame.with_columns(struct).drop(names).select(order)
    columns = {c["name"]: v for c, v in zip(data["columns"], data["values"])}
    # The values of the fields of a model are in the last columns; before them
    # there may be others of the same names.
    plain = data["values"][: len(data["values"]) - len(fields)]
    names = [c["name"] for c in data["columns"]][: len(plain)]
    of = dict(zip(names, plain))
    count = len(data["values"][0]) if data["values"] else 0
    shapes = None
    if shape is not None:
        geometry = {
            plexure.Rectangle: ["x", "y", "w", "h"],
            plexure.Point: ["x", "y"],
            plexure.Polygon: ["points"],
        }[shape[2]]
        rows = zip(*(of[name] for name in [*geometry, "label", "color"]))
        shapes = [shape[2](*row) for row in rows]
    values = data["values"][len(plain) :]
    records = []
    for i in range(count):
        arguments = {}
        if shapes is not None and shape is not None:
            arguments[shape[1]] = shapes[i]
        for (passed, choices, multiple), column in zip(fields, values):
            arguments[passed] = _field(column[i], choices, multiple)
        records.append(cls(**arguments))
    if form == "one":
        return records[0] if records else None
    if form == "list":
        return records
    # A list per image of the batch, up to the last one which has any.
    indices = columns["index"]
    nested = [[] for _ in range(max(indices, default=-1) + 1)]
    for index, record in zip(indices, records):
        nested[index].append(record)
    return nested


def _typed(text: str, annotation: Any) -> Any:
    """The value of a field as entered, of the type it has if that is a plain
    one."""
    if annotation is bool:
        return text == "true"
    if annotation in (int, float):
        return annotation(text)
    return text


def _describe(layer: tuple | None, item: dict) -> str:
    """``str()`` of the instance of a model which a record makes, or why there
    is none."""
    if layer is None:
        return ""
    cls, shape, fields = layer
    try:
        arguments = {}
        if shape is not None and item["shape"] is not None:
            given = {k: v for k, v in item["shape"].items() if k != "type"}
            given = {
                k: (v if k != "points" else [tuple(p) for p in v])
                for k, v in given.items()
            }
            arguments[shape[1]] = shape[2](**given)
        from plexure import _models

        types = {
            passed: annotation for _, passed, annotation, _ in _models.describe(cls)[1]
        }
        for (passed, choices, multiple), text in zip(fields, item["values"]):
            if choices is None:
                arguments[passed] = _typed(text, types.get(passed))
            else:
                arguments[passed] = _field(text, choices, multiple)
        return _shapes.text_of(cls(**arguments))
    except Exception as error:
        return f"<{type(error).__name__}: {error}>"


def _field(value: Any, choices: tuple | None, multiple: bool) -> Any:
    """The value of a field of an annotation model."""
    if choices is None:
        # Floats which are not finite are text.
        return float(value) if value in ("inf", "-inf", "Infinity") else value
    options, values = choices
    names = value.split("|") if multiple and value else [] if multiple else [value]
    for name in names:
        if name not in options:
            raise ValueError(
                f"an annotation has {name!r}, which is not a choice (any more)"
            )
    return _combine(values, [options.index(name) for name in names], multiple)


def _enum_text(value: enum.Enum) -> str:
    """E.g. ``Color.RED``, ``Mode.READ|WRITE`` or ``Mode(0)``, whatever the enum
    says of itself."""
    name = value.name
    cls = type(value).__qualname__
    return f"{cls}({value.value!r})" if name is None else f"{cls}.{name}"


def _str(value: Any) -> str:
    return _enum_text(value) if isinstance(value, enum.Enum) else str(value)


def _text(value: Any) -> str:
    text = _clean(_str(value))
    return text if len(text) <= MAX_TEXT else text[:MAX_TEXT] + "…"


def _decision(value: Any, spec: tuple[str, list[tuple[str, Any]] | None]) -> str | None:
    """The label of the branch which a result chooses in a conditional binding the node
    decides: ``true`` or ``false``, the text of a number or string, the name of an enum
    member or the text of a ``Literal`` value. ``None`` if it is none of those."""
    ty, options = spec
    if options is not None:
        for label, option in options:
            # Not ``True`` for ``1``.
            if type(option) is type(value) and option == value:
                return label
        return None
    if ty == "bool" and isinstance(value, bool):
        return "true" if value else "false"
    if ty == "int" and isinstance(value, int) and not isinstance(value, bool):
        return str(value)
    if ty == "str" and isinstance(value, str):
        return value
    return None


def _is_dataframe(value: Any) -> bool:
    # The libraries are optional: without one having been imported there are no
    # data frames of it.
    return _frames.library_of(value) is not None


def _cell(value: Any) -> str | None:
    if value is None:
        return None
    text = _clean(str(value))
    return text if len(text) <= MAX_CELL else text[:MAX_CELL] + "…"


def _physical(value: Any) -> str | None:
    """A cell of a date, time, datetime or duration column: the integer which the data
    keeps, which the UI writes in the format the user chose (``None`` is null)."""
    return None if value is None else str(int(value))


def _selected(value: Any) -> Any:
    """A cell of a selected row as it is sent: ``CellValue``."""
    if value is None or isinstance(value, bool):
        return value
    if isinstance(value, int):
        # What JSON numbers cannot hold exactly is text.
        return value if -(2**63) <= value < 2**64 else str(value)
    if isinstance(value, float):
        return value if value - value == 0 else str(value)
    return _clean(str(value))


def _write_frame(frame: Any, format: str) -> bytes:
    """A Polars data frame as the bytes of a file of ``format``."""
    buffer = io.BytesIO()
    if format == "csv":
        frame.write_csv(buffer)
    elif format == "tsv":
        frame.write_csv(buffer, separator="\t")
    elif format == "parquet":
        frame.write_parquet(buffer)
    elif format == "arrow":
        frame.write_ipc(buffer)
    elif format == "json":
        frame.write_json(buffer)
    elif format == "ndjson":
        frame.write_ndjson(buffer)
    elif format == "xlsx":
        try:
            import xlsxwriter  # noqa: F401  # pyright: ignore[reportMissingImports]
        except ImportError:
            raise RuntimeError(
                "writing Excel files needs the package xlsxwriter"
            ) from None
        frame.write_excel(buffer)
    else:
        raise ValueError(f"unknown format {format}")
    return buffer.getvalue()


def _write_array(names: list, columns: list, format: str) -> bytes:
    """The columns of an array as CSV, TSV, JSON or NDJSON, without Polars."""
    values = []
    for column in columns:
        # Dates and durations as text, as their integers say nothing.
        if column.dtype.kind in "mMcS":
            column = column.astype(str)
        values.append(column.tolist())
    rows = zip(*values)
    text = io.StringIO()
    if format in ("csv", "tsv"):
        writer = csv.writer(
            text, delimiter="," if format == "csv" else "\t", lineterminator="\n"
        )
        writer.writerow(names)
        writer.writerows(rows)
    else:
        # JSON has no NaN or infinity.
        records = [
            {
                name: None if isinstance(v, float) and not math.isfinite(v) else v
                for name, v in zip(names, row)
            }
            for row in rows
        ]
        if format == "json":
            json.dump(records, text)
        else:
            text.writelines(json.dumps(record) + "\n" for record in records)
    return text.getvalue().encode()


class Table:
    """A data frame a node returned, from which the UI fetches pages of rows."""

    def __init__(self, frame) -> None:
        # A (cheap) copy, so that in-place changes downstream do not show up.
        self.frame = frame.clone()
        self.lock = threading.Lock()
        # Row indices in sorted order, by (column, descending); oldest first.
        self.orders: dict = {}

    ty = "DataFrame"

    @property
    def height(self) -> int:
        return self.frame.height

    @property
    def width(self) -> int:
        return self.frame.width

    def text(self) -> str:
        return f"{self.height} rows × {self.width} columns"

    def preview(self) -> str:
        return f"DataFrame({self.height} × {self.width})"

    def info(self) -> dict:
        return {
            "rows": self.frame.height,
            "columns": [
                {"name": _clean(name), "dtype": _clean(str(dtype))}
                for name, dtype in self.frame.schema.items()
            ],
        }

    def file(self, format: str) -> bytes:
        """All of it, as the bytes of a file of ``format`` (``Format`` in
        ``plexure-core/src/job/export.rs``)."""
        return _write_frame(self.frame, format)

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

    def column(self, name: str):
        """The column the UI knows as ``name``."""
        for i, found in enumerate(self.frame.columns):
            if _clean(found) == name:
                return self.frame.to_series(i)
        raise LookupError(f"there is no column `{name}`")

    def pick(self, sort: dict | None, position: int, columns: list) -> dict:
        """The row at ``position`` of the sorted rows (``PickedRow``)."""
        if not 0 <= position < self.frame.height:
            raise LookupError("there is no such row")
        row = position
        if sort is not None:
            row = self.order(sort["column"], sort["descending"])[position]
        values = [_selected(self.column(name)[row]) for name in columns]
        return {"row": row, "values": values}

    def find_row(self, values: list) -> int | None:
        """The first row with these values, by column."""
        import polars

        mask = polars.Series([True] * self.frame.height, dtype=polars.Boolean)
        for name, value in values:
            series = self.column(name)
            if value is None:
                found = series.is_null()
            elif series.dtype.is_float():
                number = float(value)
                found = series.is_nan() if math.isnan(number) else series == number
            elif series.dtype.is_integer():
                found = series == int(value)
            else:
                found = series == value
            mask = mask & found.fill_null(False)
        found = mask.arg_true()
        return found[0] if len(found) else None

    def marked(self, query: dict) -> int | None:
        """Where the row of ``query["mark"]`` is after sorting."""
        mark = query.get("mark")
        if mark is None:
            return None
        try:
            row = mark["row"] if mark["run"] == query["run"] else None
            if row is None:
                row = self.find_row(mark["values"])
            sort = query["sort"]
            if row is None or sort is None:
                return row
            order = self.order(sort["column"], sort["descending"])
            found = (order == row).arg_true()
            return found[0] if len(found) else None
        except Exception:
            # Such as columns or categories it no longer has.
            return None

    def rows(self, sort: dict | None, offset: int, limit: int) -> list:
        limit = min(limit, MAX_PAGE)
        if sort is None:
            page = self.frame.slice(offset, limit)
        else:
            order = self.order(sort["column"], sort["descending"])
            page = self.frame[order.slice(offset, limit)]
        # Column by column: unlike ``page.rows()`` this also works for no columns.
        columns = [
            [_physical(v) for v in series.to_physical().to_list()]
            if series.dtype.is_temporal()
            else [_cell(v) for v in series.to_list()]
            for series in page
        ]
        return [list(row) for row in zip(*columns)]


# The libraries whose arrays are shown like those of numpy, found by the module of
# their classes, as none of them is to be imported for it.
ARRAY_LIBRARIES = {"torch", "jax", "jaxlib"}
# The kinds of data type (``numpy.dtype.kind``) shown in a grid: not objects or
# structures.
ARRAY_KINDS = "biufcUSmM"


class ArrayTable(Table):
    """A one or two dimensional array a node returned, shown as a table of its
    values: one column of a 1D array, a column per column of a 2D array."""

    def __init__(self, array) -> None:
        # A copy, so that in-place changes downstream do not show up.
        self.array = array
        self.lock = threading.Lock()
        self.orders: dict = {}
        self.cut = array.ndim == 2 and array.shape[1] > MAX_ARRAY_COLUMNS

    ty = "array"

    @property
    def height(self) -> int:
        return self.array.shape[0]

    @property
    def width(self) -> int:
        if self.array.ndim == 1:
            return 1
        return min(self.array.shape[1], MAX_ARRAY_COLUMNS)

    def text(self) -> str:
        shape = ", ".join(str(n) for n in self.array.shape)
        trailing = "," if self.array.ndim == 1 else ""
        text = f"array of shape ({shape}{trailing}) · {self.array.dtype}"
        if self.cut:
            text += f" · the first {MAX_ARRAY_COLUMNS} columns are shown"
        return text

    def preview(self) -> str:
        shape = ", ".join(str(n) for n in self.array.shape)
        return f"array({shape})"

    def info(self) -> dict:
        dtype = _clean(str(self.array.dtype))
        names = ["value"] if self.array.ndim == 1 else map(str, range(self.width))
        return {
            "rows": self.height,
            "columns": [{"name": name, "dtype": dtype} for name in names],
            "array": True,
        }

    def file(self, format: str) -> bytes:
        # All columns, also those which are not shown.
        array = sys.modules["numpy"].asarray(self.array)
        columns = [array] if array.ndim == 1 else list(array.T)
        names = ["value"] if array.ndim == 1 else [str(i) for i in range(len(columns))]
        if format in ("parquet", "arrow", "xlsx"):
            # Polars is not imported for the script.
            polars = sys.modules.get("polars")
            if polars is None:
                raise RuntimeError(
                    f"an array is written as {format} with Polars: import polars in "
                    "the script, or write it as CSV"
                )
            frame = polars.DataFrame(dict(zip(names, columns)))
            return _write_frame(frame, format)
        return _write_array(names, columns, format)

    def pick(self, sort: dict | None, position: int, columns: list) -> dict:
        raise LookupError("the rows of an array cannot be selected")

    def find_row(self, values: list) -> int | None:
        return None

    def marked(self, query: dict) -> int | None:
        return None

    def rows(self, sort: dict | None, offset: int, limit: int) -> list:
        # Not sorted: the order of an array is what it says.
        page = self.array[offset : offset + min(limit, MAX_PAGE)]
        if self.array.dtype.kind in "mM":
            # The integers of the dates and durations, where ``NaT`` is null.
            missing = sys.modules["numpy"].isnat(page)
            ints = page.astype("int64").tolist()
            nulls = missing.tolist()
            if self.array.ndim == 1:
                return [[None if n else _physical(v)] for v, n in zip(ints, nulls)]
            return [
                [None if n else _physical(v) for v, n in zip(r[: self.width], m)]
                for r, m in zip(ints, nulls)
            ]
        if self.array.ndim == 1:
            return [[_cell(v)] for v in page]
        return [[_cell(v) for v in row[: self.width]] for row in page]


class NarwhalsTable(Table):
    """A data frame of another library than Polars, looked at through Narwhals."""

    def __init__(self, frame, library: str) -> None:
        self.library = library
        self.native = _frames.copy(frame, library)
        self.frame = _frames.wrap(self.native, library)
        self.lock = threading.Lock()
        self.orders: dict = {}

    @property
    def height(self) -> int:
        return self.frame.shape[0]

    @property
    def width(self) -> int:
        return self.frame.shape[1]

    def info(self) -> dict:
        return {
            "rows": self.height,
            "columns": [
                {"name": _clean(name), "dtype": _clean(str(dtype))}
                for name, dtype in self.frame.schema.items()
            ],
        }

    def file(self, format: str) -> bytes:
        return _frames.write_file(self.native, self.library, format)

    def order(self, column: int, descending: bool):
        with self.lock:
            key = (column, descending)
            order = self.orders.pop(key, None)
            if order is None:
                nw = _frames.narwhals()
                name = self.frame.columns[column]
                # Names of their own, whatever the columns are called.
                order = (
                    self.frame.select(nw.col(name).alias("value"))
                    .with_row_index("row")
                    .sort(
                        "value", "row", descending=[descending, False], nulls_last=True
                    )
                    .get_column("row")
                )
            self.orders[key] = order
            while len(self.orders) > MAX_ORDERS:
                del self.orders[next(iter(self.orders))]
            return order

    def column(self, name: str):
        for found in self.frame.columns:
            if _clean(found) == name:
                return self.frame.get_column(found)
        raise LookupError(f"there is no column `{name}`")

    def pick(self, sort: dict | None, position: int, columns: list) -> dict:
        if not 0 <= position < self.height:
            raise LookupError("there is no such row")
        row = position
        if sort is not None:
            row = self.order(sort["column"], sort["descending"]).item(position)
        picked = []
        for name in columns:
            series = self.column(name)
            null = series.is_null().item(row)
            picked.append(None if null else _selected(_scalar(series.item(row))))
        return {"row": int(row), "values": picked}

    def find_row(self, values: list) -> int | None:
        mask = None
        for name, value in values:
            series = self.column(name)
            if value is None:
                found = series.is_null()
            elif series.dtype.is_float():
                number = float(value)
                found = series.is_nan() if math.isnan(number) else series == number
                if math.isnan(number):
                    # A missing value of pandas is a NaN.
                    found = found | series.is_null()
            elif series.dtype.is_integer():
                found = series == int(value)
            else:
                found = series == value
            found = found.fill_null(False)
            mask = found if mask is None else mask & found
        if mask is None:
            return 0 if self.height else None
        rows = mask.arg_true()
        return int(rows.item(0)) if len(rows) else None

    def marked(self, query: dict) -> int | None:
        mark = query.get("mark")
        if mark is None:
            return None
        try:
            row = mark["row"] if mark["run"] == query["run"] else None
            if row is None:
                row = self.find_row(mark["values"])
            sort = query["sort"]
            if row is None or sort is None:
                return row
            order = self.order(sort["column"], sort["descending"])
            found = (order == row).arg_true()
            return int(found.item(0)) if len(found) else None
        except Exception:
            return None

    def rows(self, sort: dict | None, offset: int, limit: int) -> list:
        limit = min(limit, MAX_PAGE)
        if sort is None:
            page = self.frame[offset : offset + limit]
        else:
            order = self.order(sort["column"], sort["descending"])
            page = self.frame[order[offset : offset + limit], :]
        columns = [_cells(page.get_column(name)) for name in page.columns]
        return [list(row) for row in zip(*columns)]


def _scalar(value: Any) -> Any:
    """A value of PyArrow or NumPy as the Python value it is."""
    for method in ("as_py", "item"):
        if callable(found := getattr(value, method, None)):
            return found()
    return value


# The nanoseconds in the units of the times of day of Arrow.
TIME_NANOSECONDS = {"s": 10**9, "ms": 10**6, "us": 10**3, "ns": 1}


def _cells(series: Any) -> list:
    """The cells of a column of a page, of a Narwhals series."""
    if series.dtype.is_temporal():
        import pyarrow

        # Through Arrow, which has the integers the data keeps.
        array = series.to_arrow()
        kind = array.type
        scale = 1
        if pyarrow.types.is_time(kind):
            # As those of Polars are.
            scale = TIME_NANOSECONDS[kind.unit]
        integer = pyarrow.int32() if kind.bit_width == 32 else pyarrow.int64()
        return [
            None if v is None else _physical(v * scale)
            for v in array.cast(integer).to_pylist()
        ]
    return [
        None if null else _cell(_scalar(value))
        for value, null in zip(series.to_list(), series.is_null().to_list())
    ]


def _table(value: Any) -> Table:
    library = _frames.library_of(value)
    assert library is not None
    if library == _frames.POLARS:
        return Table(value)
    return NarwhalsTable(value, library)


def _array_table(value: Any) -> ArrayTable | None:
    """The values of a numpy, torch or jax array of one or two axes, to be shown
    as a table; ``None`` for anything else, which includes failing to read it."""
    numpy = sys.modules.get("numpy")
    if numpy is None:
        return None
    if type(value) is not numpy.ndarray:
        # By the module of the class: they are not imported for this.
        roots = {c.__module__.split(".")[0] for c in type(value).__mro__}
        if not roots & ARRAY_LIBRARIES or not hasattr(value, "shape"):
            return None
        try:
            if len(value.shape) not in (1, 2):
                return None
            # What torch needs of a tensor which is not an array.
            if hasattr(value, "detach"):
                value = value.detach()
            if hasattr(value, "cpu"):
                value = value.cpu()
        except Exception:
            return None
    try:
        array = numpy.array(value, copy=True)
    except Exception:
        return None
    if array.ndim not in (1, 2) or array.dtype.kind not in ARRAY_KINDS:
        return None
    return ArrayTable(array)


def _is_pil_image(value: Any) -> bool:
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


# Figures are drawn at this many times their own resolution, to stay sharp when
# zoomed in and on high resolution screens.
FIGURE_SCALE = 2
# pyplot keeps global state (the current figure) and matplotlib is not thread
# safe: held while a node returning figures runs, and while drawing one.
PLOT_LOCK = threading.RLock()


def _figure_class() -> type | None:
    # Like polars, matplotlib is optional.
    figure = sys.modules.get("matplotlib.figure")
    return None if figure is None else figure.Figure


def _ggplot_class() -> type | None:
    # As is plotnine.
    plotnine = sys.modules.get("plotnine")
    return None if plotnine is None else plotnine.ggplot


def _compose_class() -> type | None:
    # A composition of plotnine plots (``p1 | p2``), which is no ggplot.
    composition = sys.modules.get("plotnine.composition")
    return None if composition is None else composition.Compose


def _is_figure(value: Any) -> bool:
    cls = _figure_class()
    return cls is not None and isinstance(value, cls)


def _is_ggplot(value: Any) -> bool:
    cls = _ggplot_class()
    return cls is not None and isinstance(value, cls)


def _is_compose(value: Any) -> bool:
    cls = _compose_class()
    return cls is not None and isinstance(value, cls)


def _is_plotnine(value: Any) -> bool:
    """A ggplot or a composition of them."""
    return _is_ggplot(value) or _is_compose(value)


def _is_plot(value: Any) -> bool:
    return _is_figure(value) or _is_plotnine(value)


def _makes_figures(annotation: object) -> bool:
    """Whether a return annotation is, or mentions, a plot."""
    classes = tuple(
        c for c in (_figure_class(), _ggplot_class(), _compose_class()) if c is not None
    )
    if not classes:
        return False
    if isinstance(annotation, type) and issubclass(annotation, classes):
        return True
    return any(_makes_figures(part) for part in typing.get_args(annotation))


# plotnine draws shapes without a color of their own in these, which cannot be
# seen on a dark background, so in dark mode others are used.
DARK_COLORS = {
    "color": {"black": "white", "#111111": "#eeeeee", "#333333": "#cccccc"},
    "fill": {"white": "black", "#333333": "#cccccc", "#595959": "#a6a6a6"},
}
# Set on plotnine themes made while dark; adding to a theme keeps it, replacing it
# (such as with ``theme_bw()``) does not.
DARK_MARK = "_plexure_dark"


def _dark_theme():
    """What plotnine's current theme becomes in dark mode."""
    from plotnine import element_line, element_rect, element_text, theme
    from plotnine.themes.theme import theme_get

    dark = theme_get() + theme(
        text=element_text(color="white"),
        axis_text=element_text(color="white"),
        strip_text=element_text(color="white"),
        axis_ticks=element_line(color="white"),
        panel_grid=element_line(color="#4d4d4d"),
        plot_background=element_rect(fill="black", color="black"),
        panel_background=element_rect(fill="#222222"),
        legend_background=element_rect(fill="black"),
        legend_key=element_rect(fill="#222222", color="#222222"),
        strip_background=element_rect(fill="#333333", color="#333333"),
    )
    setattr(dark, DARK_MARK, True)
    return dark


class Theme:
    """The colors plots are drawn in: matplotlib's ``dark_background`` style and a
    dark plotnine theme on top of what the script set up, or just that."""

    def __init__(self) -> None:
        # While dark: what the matplotlib settings it changes were.
        self.light: Any = None
        # While dark: what plotnine's default theme was, in a tuple.
        self.light_p9: Any = None
        # What was last applied.
        self.dark = False

    def apply(self, dark: bool) -> None:
        self.dark = dark
        # Both are optional: nothing to do until they are imported.
        if "matplotlib" in sys.modules and dark != (self.light is not None):
            self._matplotlib(dark)
        if "plotnine" in sys.modules and dark != (self.light_p9 is not None):
            self._plotnine(dark)

    def _matplotlib(self, dark: bool) -> None:
        import matplotlib.style

        rc = matplotlib.rcParams
        if dark:
            colors = matplotlib.style.library["dark_background"]
            self.light = {key: rc[key] for key in colors}
            rc.update(colors)
        else:
            rc.update(self.light)
            self.light = None

    def _plotnine(self, dark: bool) -> None:
        from plotnine.options import get_option, set_option

        if dark:
            old = get_option("current_theme")
            set_option("current_theme", _dark_theme())
            self.light_p9 = (old,)
        else:
            set_option("current_theme", self.light_p9[0])
            self.light_p9 = None


def _ggplots(plot):
    """The plots in a plotnine plot: itself, or those of a composition, however
    deeply nested."""
    if _is_compose(plot):
        for part in plot:
            yield from _ggplots(part)
    else:
        yield plot


@contextlib.contextmanager
def _dark_geoms(plot):
    """While drawing a plot with the dark theme, shapes get default colors that can
    be seen on it. Needs ``PLOT_LOCK``."""
    if not any(getattr(p.theme, DARK_MARK, False) for p in _ggplots(plot)):
        yield
        return
    from plotnine.geoms.geom import geom

    classes = [geom]
    changed = []
    try:
        while classes:
            cls = classes.pop()
            classes.extend(cls.__subclasses__())
            defaults = cls.__dict__.get("DEFAULT_AES", {})
            for aesthetic, colors in DARK_COLORS.items():
                old = defaults.get(aesthetic)
                if isinstance(old, str) and old in colors:
                    changed.append((defaults, aesthetic, old))
                    defaults[aesthetic] = colors[old]
        yield
    finally:
        for defaults, aesthetic, old in reversed(changed):
            defaults[aesthetic] = old


def _draw_ggplot(plot, size: dict | None):
    """The matplotlib figure of a plotnine plot or composition, at its own size or ``size``."""
    # Drawing changes the plot, which downstream nodes use.
    plot = copy.deepcopy(plot)
    if size is not None:
        from plotnine import theme

        dpi = _ggplots(plot).__next__().theme.getp("dpi") * size["dpi_percent"] / 100
        sized = theme(figure_size=_inches(size, dpi), dpi=dpi)
        # For all plots in a composition: it has the size of its last.
        plot = plot & sized if _is_compose(plot) else plot + sized
    with _dark_geoms(plot):
        return plot.draw()


def _inches(size: dict, dpi: float) -> tuple[float, float]:
    # A little more, so that rounding down does not lose a pixel.
    return ((size["width"] + 0.01) / dpi, (size["height"] + 0.01) / dpi)


def _close(figure) -> None:
    # pyplot would keep every figure of every run alive. It can still be used
    # afterwards.
    pyplot = sys.modules.get("matplotlib.pyplot")
    if pyplot is not None:
        pyplot.close(figure)


def _png(figure, dpi: float, **options):
    from PIL import Image  # matplotlib needs Pillow itself

    buffer = io.BytesIO()
    figure.savefig(buffer, format="png", dpi=dpi, **options)
    buffer.seek(0)
    return Image.open(buffer).convert("RGBA")


def _svg(figure) -> str:
    import matplotlib

    rc = matplotlib.rcParams
    # Text as outlines, which look the same everywhere.
    old = rc["svg.fonttype"]
    rc["svg.fonttype"] = "path"
    buffer = io.BytesIO()
    try:
        figure.savefig(buffer, format="svg")
    finally:
        rc["svg.fonttype"] = old
    data = buffer.getvalue()
    if len(data) > MAX_SVG_BYTES:
        raise ValueError(
            f"the SVG of this plot is too large to show ({len(data) >> 20} MiB); "
            "use the agg backend"
        )
    return data.decode("utf-8")


class ArrayImages:
    """The images in an array a node with ``@image`` returned.

    Any array that ``numpy.asarray`` takes will do, such as those of numpy, torch
    (on the CPU, without gradient) and jax.
    """

    overlays: Any = None

    def __init__(self, value: Any, spec: dict) -> None:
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
        self.dtype: Any = sent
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
        pixels = _pixels(self.dtype, width, height, channels, data)
        return _with_shapes(pixels, self.overlays(index) if self.overlays else [])


class PilImage:
    """A PIL image a node returned, or the drawing of a figure. Needs nothing but
    PIL itself."""

    overlays: Any = None

    # By mode: data type, channels and the values shown as black and white (None
    # for the limits of the data type).
    MODES: ClassVar = {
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
        width, height = self.size
        pixels = _pixels(self.dtype, width, height, self.channels, self.data)
        return _with_shapes(pixels, self.overlays(index) if self.overlays else [])


def _is_plexure_image(value: Any) -> bool:
    return isinstance(value, plexure.Image)


def _images(value: Any, spec: dict | None) -> "ArrayImages | PilImage":
    """What shows an array, PIL image or ``plexure.Image``, with the overlays of
    the last."""
    overlays: Any = None
    if _is_plexure_image(value):
        # Now, so that later changes do not show up and mistakes are told.
        overlays = _shapes.shapes_of(value.overlays)
        value = value.data
    if _is_pil_image(value):
        images = PilImage(value)
    elif spec is not None:
        images = ArrayImages(value, spec)
    else:
        raise TypeError("an array needs @image(dims=...) to be shown as an image")
    images.overlays = overlays
    return images


def _with_shapes(pixels: dict, shapes: list) -> dict:
    if not shapes:
        return pixels
    drawn, texts = _shapes.split(shapes)
    return {**pixels, "shapes": drawn, "texts": texts}


class FigureImage(PilImage):
    """The drawing of a matplotlib figure or plotnine plot a node returned, which
    can be drawn again in other ways."""

    def __init__(self, value: Any) -> None:
        with PLOT_LOCK:
            if _is_plotnine(value):
                figure = _draw_ggplot(value, None)
            else:
                figure = value
            try:
                width, height = (int(n * FIGURE_SCALE) for n in figure.bbox.size)
                _check_size(width, height, 4, 1)
                drawing = _png(figure, figure.dpi * FIGURE_SCALE)
            finally:
                _close(figure)
            # As it is now, so that changes downstream do not show up when drawn
            # again. Some figures cannot be copied, such as with lambdas in them.
            try:
                self.source = pickle.dumps(value)
            except Exception:
                self.source = value
        # The object itself, which interactive plots use: copies lose callbacks
        # and widgets.
        self.value = value
        self.interaction = None
        # The node being computed, for what its callbacks log.
        self.node: str | None = getattr(_logging.node, "name", None)
        self.run: int | None = getattr(_logging.node, "run", None)
        super().__init__(drawing)
        self.info["figure"] = True

    def interact(self, query: dict) -> tuple[dict, bytes]:
        """See :meth:`plexure._interact.Interaction.handle`."""
        from plexure import _interact

        with PLOT_LOCK:
            if self.interaction is None:
                figure = self.value
                if _is_plotnine(figure):
                    figure = _draw_ggplot(figure, None)
                    _close(figure)
                self.interaction = _interact.Interaction(
                    figure, own_layout=_is_plotnine(self.value)
                )
            _logging.node.name = self.node
            _logging.node.run = self.run
            try:
                with (
                    _dark_geoms(self.value)
                    if _is_plotnine(self.value)
                    else (contextlib.nullcontext())
                ):
                    return self.interaction.handle(query)
            finally:
                _logging.node.name = None
                _logging.node.run = None

    def render(self, plot: dict) -> dict:
        """What the UI shows when drawn as ``plot`` (a ``PlotRender``) says."""
        size = plot.get("size")
        if size is not None:
            _check_size(size["width"], size["height"], 4, 1)
        with PLOT_LOCK:
            source = self.source
            value = pickle.loads(source) if isinstance(source, bytes) else source
            if _is_plotnine(value):
                figure = _draw_ggplot(value, size)
            else:
                figure = value
            original = figure.get_size_inches().copy()
            try:
                if plot["backend"] == "svg":
                    return {"svg": _svg(figure)}
                if size is None:
                    drawing = _png(figure, figure.dpi * FIGURE_SCALE)
                else:
                    dpi = figure.dpi * size["dpi_percent"] / 100
                    if not _is_plotnine(value):
                        figure.set_size_inches(_inches(size, dpi), forward=False)
                    else:
                        dpi = figure.dpi
                    # The whole figure, even if ``savefig.bbox`` is set to cut.
                    drawing = _png(figure, dpi, bbox_inches=figure.bbox_inches)
            finally:
                # It may be the figure downstream nodes have.
                figure.set_size_inches(original, forward=False)
                _close(figure)
        return PilImage(drawing).pixels(0)


def _image_text(info: dict) -> str:
    batch = info.get("batch")
    what = "image" if batch is None else f"batch of {batch} images"
    if info.get("figure"):
        what = "plot"
    return f"{what} · {info['width']} × {info['height']} pixels"


def _mismatch(value: Any, annotation: str) -> bool:
    """Whether ``value`` is not what a (supported) return annotation promises."""
    if annotation == "float":
        return isinstance(value, bool) or not isinstance(value, (float, int))
    if annotation == "int":
        return isinstance(value, bool) or not isinstance(value, int)
    if annotation == "bool":
        return not isinstance(value, bool)
    if annotation == "str":
        return not isinstance(value, str)
    if annotation == "pathlib.Path":
        return not isinstance(value, Path)
    if annotation in _frames.ANNOTATIONS:
        return _frames.library_of(value) != _frames.ANNOTATIONS[annotation]
    if annotation == "PIL.Image.Image":
        return not _is_pil_image(value)
    if annotation == "plexure.Image":
        return not _is_plexure_image(value)
    if annotation == "matplotlib.figure.Figure":
        return not _is_figure(value)
    if annotation == "plotnine.ggplot":
        return not _is_ggplot(value)
    if annotation == "plotnine.Compose":
        return not _is_compose(value)
    return False


def _stored(value: Any, annotation: str) -> str | None:
    """A result as a database takes it (see ``plexure-core/src/database.rs``): of
    exactly the annotated type, which it matches. ``None`` if that cannot be."""
    try:
        if annotation == "float":
            return float.__repr__(float(value))
        if annotation == "int":
            return int.__repr__(value)
        if annotation == "bool":
            return "true" if value else "false"
        if annotation in ("str", "pathlib.Path"):
            text = str.__str__(value) if annotation == "str" else str(value)
            # Lone surrogates cannot be sent.
            return text if _clean(text) == text else None
    except (OverflowError, ValueError):
        pass
    return None


def _arguments(
    function: Callable,
    values: dict[str, Any],
    transforms: dict[str, Callable],
    frames: dict[str, str],
) -> tuple[list, dict[str, Any]]:
    """What ``function`` is called with: ``values``, by name, with the transforms
    of the inputs applied, and those which can only be passed by position apart."""
    for name, transform in transforms.items():
        try:
            values[name] = transform(values[name])
        except Exception as error:
            raise TypeError(f"the transform of input `{name}` failed") from error
    # After the transforms: the annotation is of what they return.
    for name, library in frames.items():
        if name in values:
            try:
                values[name] = _frames.convert(values[name], library)
            except Exception as error:
                raise TypeError(
                    f"input `{name}` cannot be converted to a {library} data frame"
                ) from error
    positional = []
    for name, parameter in inspect.signature(function).parameters.items():
        if parameter.kind is parameter.POSITIONAL_ONLY:
            positional.append(values.pop(name, parameter.default))
    return positional, values


def _failure(error: BaseException) -> dict:
    # Leave out the worker's own frame.
    tb = error.__traceback__.tb_next if error.__traceback__ else None
    return {
        "message": _clean("".join(traceback.format_exception_only(error))).strip(),
        "details": _clean(
            "".join(traceback.format_exception(type(error), error, tb))
        ).strip(),
    }


# Types whose values cannot contain others or be changed.
ATOMS = frozenset({int, float, complex, str, bytes, bool, type(None)})
# Deeper than this, structures are shown as text.
MAX_DEPTH = 100
# How many children one query returns (as in ``plexure-core/src/tree.rs``).
VALUE_PAGE = 100


def _model_class() -> type | None:
    # Like polars, pydantic is optional.
    pydantic = sys.modules.get("pydantic")
    return None if pydantic is None else pydantic.BaseModel


def _is_model(value: Any) -> bool:
    model = _model_class()
    return model is not None and isinstance(value, model)


def _is_dataclass_type(cls: Any) -> bool:
    """A dataclass of the user's. Those of Plexure, such as its shapes, are what
    they are and not their fields."""
    return (
        isinstance(cls, type)
        and dataclasses.is_dataclass(cls)
        and cls.__module__.partition(".")[0] != "plexure"
    )


class Unreadable:
    """A field that could not be read, and why."""

    def __init__(self, error: BaseException) -> None:
        self.text = _failure(error)["message"]


def _model_fields(value) -> tuple[list[str], list]:
    """The names and values of what the ``repr`` of a pydantic model shows."""
    cls = type(value)
    declared = {**cls.model_fields, **cls.model_computed_fields}
    names = [name for name, field in declared.items() if field.repr]
    names += list(value.model_extra or {})
    values = []
    for name in names:
        try:
            values.append(getattr(value, name))
        except Exception as error:
            values.append(Unreadable(error))
    return names, values


def _dataclass_fields(value) -> tuple[list[str], list]:
    """The names and values of what the ``repr`` of a dataclass shows."""
    names = [field.name for field in dataclasses.fields(value) if field.repr]
    values = []
    for name in names:
        try:
            values.append(getattr(value, name))
        except Exception as error:
            values.append(Unreadable(error))
    return names, values


class Struct:
    """A snapshot of a value with children: the result as it was, so that in-place
    changes downstream do not show up."""

    def __init__(self, value: Any) -> None:
        self.ty = type(value).__qualname__
        self.original = value
        # ``None``: the keys are the indices.
        self.keys: list | None = None
        # The keys are names of fields.
        self.field = False
        self.values: list = []
        if _is_model(value) or _is_dataclass_type(type(value)):
            self.kind = "model"
        elif isinstance(value, dict):
            self.kind = "dict"
        elif isinstance(value, tuple) and hasattr(value, "_fields"):
            self.kind = "record"
        elif isinstance(value, tuple):
            self.kind = "tuple"
        else:
            self.kind = "list"

    def fill(self) -> None:
        """Reads the children of the original."""
        value = self.original
        if self.kind == "model":
            fields = _model_fields if _is_model(value) else _dataclass_fields
            self.keys, self.values = fields(value)
            self.field = True
        elif self.kind == "dict":
            items = list(value.items())
            self.keys = [key for key, _ in items]
            self.values = [child for _, child in items]
        else:
            if self.kind == "record":
                self.keys = list(value._fields)
                self.field = True
            self.values = list(value)

    def key(self, index: int) -> str:
        if self.keys is None:
            return str(index)
        key = self.keys[index]
        if self.field:
            return _short(_clean(key))
        return (
            _leaf_text(key) if isinstance(key, enum.Enum) else _short(_clean(repr(key)))
        )

    def summary(self) -> str:
        count = len(self.values)
        what = "field" if self.kind == "model" else "item"
        return f"{count} {what}{'' if count == 1 else 's'}"


class Picture:
    """An image inside a structured result, or why it cannot be shown."""

    def __init__(self, value: Any, spec: dict | None) -> None:
        self.ty = type(value).__qualname__
        self.images = self.error = None
        try:
            if _is_plot(value):
                self.images = FigureImage(value)
            else:
                self.images = _images(value, spec)
        except Exception as error:
            self.error = _failure(error)["message"]
            self.text = _short(_text(value))


def _is_structured(value: Any) -> bool:
    # Enums can be tuples, but are single values.
    if isinstance(value, enum.Enum):
        return False
    return (
        isinstance(value, (dict, list, tuple))
        or _is_model(value)
        or _is_dataclass_type(type(value))
    )


def _is_array(value: Any) -> bool:
    # Anything like a numpy array, but not a scalar of one.
    return hasattr(value, "__array__") and bool(getattr(value, "shape", ()))


def _snapshot(result: Any, spec: dict | None):
    """The tree of a structured result. Shared and recursive values stay so."""
    root = Struct(result)
    structs = {id(result): root}
    others: dict = {}
    todo = [(root, 0)]

    def wrap(value: Any, depth: int):
        if type(value) in ATOMS:
            return value
        if _is_structured(value) and depth < MAX_DEPTH:
            struct = structs.get(id(value))
            if struct is None:
                struct = structs[id(value)] = Struct(value)
                todo.append((struct, depth))
            return struct
        shown = others.get(id(value))
        if shown is None:
            if _is_dataframe(value):
                shown = _table(value)
            elif (spec is None or not _is_array(value)) and (
                array := _array_table(value)
            ):
                shown = array
            elif (
                _is_pil_image(value)
                or _is_plexure_image(value)
                or _is_plot(value)
                or (spec is not None and _is_array(value))
            ):
                shown = Picture(value, spec)
            else:
                return value
            # With the value, so that its id is not used again.
            others[id(value)] = shown, value
            return shown
        return shown[0]

    # Not recursive: structures can be deeper than Python's stack.
    while todo:
        struct, depth = todo.pop()
        struct.fill()
        # Quick for large collections of plain values.
        if not set(map(type, struct.values)) <= ATOMS:
            struct.values = [wrap(child, depth + 1) for child in struct.values]
    return root


def _has_pictures(root: Struct, figures: bool = False) -> bool:
    """Whether there are images in a tree, or with ``figures``, drawings of
    figures."""
    seen = set()
    todo = [root]
    while todo:
        value = todo.pop()
        if (
            isinstance(value, Picture)
            and value.images is not None
            and (not figures or value.images.info.get("figure"))
        ):
            return True
        if isinstance(value, Struct) and id(value) not in seen:
            seen.add(id(value))
            todo.extend(value.values)
    return False


def _short(text: str, limit: int = 1000) -> str:
    return text if len(text) <= limit else text[:limit] + "…"


def _leaf_text(value: Any) -> str:
    try:
        # Quoted, to tell strings apart from other values.
        quoted = isinstance(value, (str, bytes)) and not isinstance(value, enum.Enum)
        text = repr(value) if quoted else _str(value)
    except Exception as error:
        text = f"<{_failure(error)['message']}>"
    return _short(_clean(text))


def _preview(value: Any, depth: int = 0) -> str:
    """A short one line rendering of a tree, like ``repr``."""
    if isinstance(value, Table):
        return value.preview()
    if isinstance(value, Picture):
        return value.ty
    if isinstance(value, Unreadable):
        return "<error>"
    if not isinstance(value, Struct):
        if isinstance(value, (str, bytes)) and not isinstance(value, enum.Enum):
            value = value[:40]
        # On one line, as e.g. arrays are not.
        return _short(" ".join(_leaf_text(value).split()), 40)
    parts = []
    if depth < 3:
        for i, child in enumerate(value.values[:6]):
            text = _preview(child, depth + 1)
            if value.field:
                text = f"{value.key(i)}={text}"
            elif value.kind == "dict":
                text = f"{_short(value.key(i), 40)}: {text}"
            parts.append(text)
    if len(parts) < len(value.values):
        parts.append("…")
    body = ", ".join(parts)
    if value.field:
        return f"{value.ty}({body})"
    if value.kind == "dict":
        return f"{{{body}}}"
    if value.kind == "tuple":
        return f"({body},)" if len(value.values) == 1 else f"({body})"
    return f"[{body}]"


def _item(value: Any, key: str = "", field: bool = False) -> dict:
    item = {"key": key, "field": field}
    if isinstance(value, Struct):
        return item | {
            "ty": value.ty,
            "text": value.summary(),
            "len": len(value.values),
        }
    if isinstance(value, Table):
        return item | {"ty": value.ty, "text": value.text(), "table": value.info()}
    if isinstance(value, Picture):
        if value.images is None:
            error = {"image_error": value.error}
            return item | {"ty": value.ty, "text": value.text} | error
        info = value.images.info
        return item | {"ty": value.ty, "text": _image_text(info), "image": info}
    if isinstance(value, Unreadable):
        return item | {"ty": "error", "text": _short(value.text)}
    return item | {"ty": type(value).__qualname__, "text": _leaf_text(value)}


def _follow(value: Any, path: list) -> Any:
    for index in path:
        if not isinstance(value, Struct) or index >= len(value.values):
            raise LookupError("there is no such value")
        value = value.values[index]
    return value


def _return_annotation(function) -> Any:
    """The evaluated return annotation, or ``None`` if it cannot be (any more): it
    could when the node was defined, but the script may have deleted what it
    names since."""
    try:
        return inspect.signature(function, eval_str=True).return_annotation
    except Exception:
        return None


def _return_check(annotation: object):
    """For return annotations that need the real object to be checked (structured
    types, enums and literals): whether a result matches it. Else ``None``."""
    origin = typing.get_origin(annotation)
    if origin is typing.Literal:
        values = typing.get_args(annotation)
        # By type too: ``True`` is not the literal ``1``.
        return lambda result: any(
            type(result) is type(value) and result == value for value in values
        )
    cls = origin or annotation
    if typing.is_typeddict(cls):
        cls = dict
    structures = (dict, list, tuple, enum.Enum, _model_class() or dict)
    if isinstance(cls, type) and (
        issubclass(cls, structures) or _is_dataclass_type(cls)
    ):
        return lambda result: isinstance(result, cls)
    return None


def _combine(values: list, indices: list, multiple: bool) -> Any:
    """The argument for what was chosen from ``values``."""
    if not multiple:
        return values[indices[0]]
    combined = type(values[0])(0)
    for index in indices:
        combined |= values[index]
    return combined


def _local_paths(script: Path) -> list[Path]:
    """The script and the modules it imported from its directory (the project's
    own: not hidden directories, nor what is installed), as absolute paths."""
    root = script.parent
    paths = [script]
    for name, module in list(sys.modules.items()):
        file = getattr(module, "__file__", None)
        if file and file.endswith(".py") and name.split(".")[0] != "plexure":
            paths.append(Path(file).resolve())
    selected = []
    for path in paths:
        if not path.is_relative_to(root):
            continue
        relative = path.relative_to(root)
        # Not what is installed, as in a virtual environment next to the script.
        if any(
            part.startswith(".") or part in ("site-packages", "dist-packages")
            for part in relative.parts
        ):
            continue
        if path not in selected:
            selected.append(path)
    return selected


def _local_sources(script: Path) -> dict:
    """The files of ``_local_paths``, by their paths relative to the script's
    directory."""
    files = {}
    for path in _local_paths(script):
        with tokenize.open(path) as file:
            files[path.relative_to(script.parent).as_posix()] = file.read()
    return files


def _library_sources(script: Path) -> dict:
    """The files of the packages of the libraries of nodes which were imported
    from elsewhere than the script's directory (installed ones), by the paths
    they are imported by from there."""
    modules = dict(sys.modules)
    packages = {
        name.split(".")[0]
        for name, module in modules.items()
        if getattr(module, "__plexure_library__", False)
    }
    local = set(_local_paths(script))
    files = {}
    for name, module in modules.items():
        file = getattr(module, "__file__", None)
        if name.split(".")[0] not in packages or not file or not file.endswith(".py"):
            continue
        if Path(file).resolve() in local:
            continue
        stem = name.replace(".", "/")
        path = f"{stem}/__init__.py" if hasattr(module, "__path__") else f"{stem}.py"
        with tokenize.open(file) as source:
            files[path] = source.read()
    return files


def _browser_sources(script: Path) -> dict:
    pyodide, pyodide_files = _pyodide.locate()
    return {
        "script": script.name,
        "files": _local_sources(script) | _library_sources(script),
        "pyodide": pyodide,
        "pyodide_files": pyodide_files,
    }


class Canceller:
    """What an input annotated ``ShouldStop`` gets: whether the run is to stop."""

    def __init__(self) -> None:
        self.requested = False
        # Whether the node was told, after which its result is not to be had.
        self.told = False

    def __repr__(self) -> str:
        return "<cancel of a run>"

    def __call__(self) -> bool:
        if self.requested:
            self.told = True
        return self.requested


def _amount(name: str, value: Any) -> float:
    kind = type(value)
    if isinstance(value, bool) or not (
        hasattr(kind, "__float__") or hasattr(kind, "__index__")
    ):
        raise TypeError(f"{name} must be a number, not {kind.__qualname__}")
    number = float(value)
    if not math.isfinite(number):
        raise ValueError(f"{name} must be finite, not {number}")
    return number


class Reporter:
    """What an input annotated ``SetProgress`` gets. Only so many reports are sent; the latest
    one follows, unless there are no threads to wait on."""

    def __init__(self, send, run: int, threads: bool) -> None:
        self.send = send
        self.run = run
        self.threads = threads
        self.lock = threading.Lock()
        self.last = -math.inf
        self.pending: tuple | None = None
        self.timer: threading.Timer | None = None
        self.closed = False

    def __repr__(self) -> str:
        return "<progress of a run>"

    def __call__(self, n: float, total: float | None = None) -> None:
        n = _amount("n", n)
        total = None if total is None else _amount("total", total)
        with self.lock:
            if self.closed:
                return
            self.pending = (n, total)
            wait = self.last + PROGRESS_INTERVAL - time.monotonic()
            if wait <= 0:
                self.flush()
            elif self.threads and self.timer is None:
                self.timer = threading.Timer(wait, self.later)
                self.timer.daemon = True
                self.timer.start()

    def later(self) -> None:
        with self.lock:
            self.timer = None
            if not self.closed:
                self.flush()

    def flush(self) -> None:
        """With the lock held."""
        if self.pending is None:
            return
        (n, total), self.pending = self.pending, None
        self.last = time.monotonic()
        self.send({"event": "progress", "run": self.run, "n": n, "total": total})

    def close(self) -> None:
        with self.lock:
            self.closed = True
            if self.timer is not None:
                self.timer.cancel()


def _display_spec(value: Any, spec: dict | None) -> dict | None:
    """The ``@image`` of a node, if it is for what the node displays: an array of
    as many axes as it says."""
    if spec is None or not _is_array(value):
        return spec
    shape = getattr(value, "shape", ())
    return spec if len(shape) == len(spec["dims"].split("x")) else None


class Displays:
    """What a run shows with :func:`plexure.display`, as one tree: the values are
    its children, named by their labels. The worker keeps it as ``trees[tree]``,
    where the UI fetches from it like from a result, while it changes. Only so many
    changes are reported (like progress): the latest follows."""

    def __init__(self, send, run: int, spec: dict | None, threads: bool) -> None:
        self.send = send
        self.run = run
        self.spec = spec
        self.threads = threads
        self.lock = threading.Lock()
        self.tree = Struct({})
        self.tree.ty = "displays"
        # The keys are names, which are shown as they are.
        self.tree.field = True
        self.tree.keys = []
        self.labels: list[str] = []
        self.figures: list[bool] = []
        # How many calls had no label, and how many things were not kept.
        self.unnamed = 0
        self.dropped = 0
        self.dirty = False
        self.last = -math.inf
        self.timer: threading.Timer | None = None
        self.closed = False

    def add(self, value: Any, label: str | None) -> None:
        """Describes ``value`` as it is now, so that changes the node makes to it
        later do not show up."""
        if label is None:
            self.unnamed += 1
            label = f"display {self.unnamed}"
        with self.lock:
            if self.closed:
                return
            known = label in self.labels
            if not known and len(self.labels) >= MAX_DISPLAYS:
                self.dropped += 1
                return
        # Not with the lock held: describing takes a while.
        shown, figures = self.describe(value)
        with self.lock:
            if self.closed:
                return
            if label in self.labels:
                at = self.labels.index(label)
                self.tree.values = [
                    shown if i == at else old for i, old in enumerate(self.tree.values)
                ]
                self.figures[at] = figures
            elif len(self.labels) < MAX_DISPLAYS:
                self.labels.append(label)
                self.figures.append(figures)
                # Keys before values, which are read without the lock.
                self.tree.keys = list(self.labels)
                self.tree.values = [*self.tree.values, shown]
            else:
                self.dropped += 1
                return
            self.dirty = True
            wait = self.last + DISPLAY_INTERVAL - time.monotonic()
            if wait <= 0:
                self.flush()
            elif self.threads and self.timer is None:
                self.timer = threading.Timer(wait, self.later)
                self.timer.daemon = True
                self.timer.start()

    def describe(self, value: Any) -> tuple[Any, bool]:
        """What the tree has of ``value``, and whether it has drawn figures."""
        spec = _display_spec(value, self.spec)
        # One at a time for plots, so that they can safely use pyplot.
        lock = PLOT_LOCK if _is_plot(value) or _is_structured(value) else None
        try:
            with lock or contextlib.nullcontext():
                shown = _snapshot([value], spec).values[0]
        except Exception as error:
            return Unreadable(error), False
        if isinstance(shown, Picture):
            figures = shown.images is not None and bool(shown.images.info.get("figure"))
        elif isinstance(shown, Struct):
            figures = _has_pictures(shown, figures=True)
        else:
            figures = False
        return shown, figures

    def later(self) -> None:
        with self.lock:
            self.timer = None
            if not self.closed:
                self.flush()

    def preview(self) -> str:
        parts = [
            f"{label}={_preview(child)}"
            for label, child in zip(self.labels, self.tree.values, strict=True)
        ]
        text = _short(", ".join(parts), 200)
        return f"{text} (+{self.dropped} not kept)" if self.dropped else text

    def flush(self) -> None:
        """With the lock held."""
        if not self.dirty:
            return
        self.dirty = False
        self.last = time.monotonic()
        shown = {
            "count": len(self.labels),
            "text": self.preview(),
            "figures": any(self.figures),
            "dropped": self.dropped,
        }
        self.send({"event": "debug", "run": self.run, "shown": shown})

    def close(self) -> None:
        with self.lock:
            if not self.closed:
                self.flush()
            self.closed = True
            if self.timer is not None:
                self.timer.cancel()


# Stands for a result which is not there.
_GONE = object()


class Worker:
    # Whether there are threads to run nodes on.
    threads = True

    def __init__(self, out) -> None:
        self.out = out
        # Reentrant, as Python may run a finalizer on the thread which holds it,
        # which may log, and so send.
        self.lock = threading.RLock()
        # Whether the thread holding the lock is in the middle of writing, and
        # what it was to send meanwhile.
        self.writing = False
        self.held: collections.deque[tuple[dict, str, bytes]] = collections.deque()
        self.results: dict[int, Any] = {}
        self.tables: dict[int, Table] = {}
        self.images: dict[int, ArrayImages | PilImage] = {}
        self.trees: dict[int, Struct] = {}
        # The runs which stand for what another one has, such as the displays of a
        # run as they were when the UI was told of them.
        self.aliases: dict[int, int] = {}
        self.functions: list = []
        self.returns: list[str] = []
        # Which nodes say what a parameter is like, and which of them may say
        # with ``None`` that it is not used.
        self.defines: set[int] = set()
        self.may_leave_unused: set[int] = set()
        # The ``@image`` of each node, if it has one.
        self.specs: list[dict | None] = []
        # The plugins in use, by name; and which plugin shows the results of
        # each node, if one does.
        self.plugins: dict[str, _plugin.WorkerPlugin] = {}
        self.plugin_nodes: list[_plugin.WorkerPlugin | None] = []
        # How to check each node's return annotation, where that takes more than
        # its text.
        self.checks: list = []
        # The values of each node's inputs with choices.
        self.choices: list[dict[str, list]] = []
        # What is applied to what each node's inputs are given (``transform``).
        self.transforms: list[dict[str, Callable[[Any], Any]]] = []
        # The inputs of each node which are annotated to be data frames, with the
        # library of each: what they are given is converted to it.
        self.frame_inputs: list[dict[str, str]] = []
        self.decisions: list[tuple[str, list[tuple[str, Any]] | None] | None] = []
        # What the annotations are which each node's inputs are bound to.
        self.annotated: list[dict[str, tuple]] = []
        # Whether each node's return annotation mentions figures.
        self.plots: list[bool] = []
        self.names: list[str] = []
        # Whether the results of each node go into a database.
        self.stored: list[bool] = []
        # Whether each node is tracked by value, so that its results need a digest.
        self.by_value: list[bool] = []
        # What :mod:`plexure._store` is told of each node whose results are not
        # primitive.
        self.objects: list[dict | None] = []
        self.theme = Theme()
        # Why imported values could not be decoded, by run.
        self.unimported: dict[int, BaseException] = {}
        # Of the unfinished runs which can be told to stop.
        self.cancellers: dict[int, Canceller] = {}
        self.finished = threading.Condition()
        # The runs received and not yet reported as done, failed or cancelled,
        # which the server asks for (``underway``) to find those it lost.
        self.underway: set[int] = set()

    def spawn(self, target, *args) -> None:
        """Calls ``target`` without waiting for it, so that requests go on being
        read."""
        threading.Thread(target=target, args=args, daemon=True).start()

    def handle(self, request: dict) -> None:
        op = request["op"]
        if op in ("run", "load"):
            # Before anything can end it.
            self.underway.add(request["run"])
        if op == "run":
            self.start(request)
        elif op == "underway":
            self.report_underway(request["id"])
        elif op == "load":
            self.load_result(
                request["run"],
                request["node"],
                request["value"],
                request.get("data"),
            )
        elif op == "row":
            self.row(request)
        elif op == "describe":
            self.describe_records(request)
        elif op == "page":
            self.page(request)
        elif op == "image":
            self.image(request)
        elif op == "value":
            self.value(request)
        elif op == "interact":
            self.interact(request)
        elif op == "plugin":
            self.plugin_request(request)
        elif op == "export":
            self.export(request)
        elif op == "adopt":
            self.adopt(request["run"], request["node"], request["data"])
        elif op == "import":
            self.import_result(request["run"], request["data"])
        elif op == "cancel":
            self.cancel(request["runs"])
        elif op == "diagnose":
            self.diagnose(request["id"])
        elif op == "alias":
            self.aliases[request["run"]] = request["of"]
        else:
            for run in request["runs"]:
                self.forget(run)

    def diagnose(self, id: int) -> None:
        """Answers ``diagnose``: the runs it has and where each of its threads
        is. Here, on the thread which reads requests, so that no new thread and no
        lock of a node's is needed."""
        runs = sorted(self.underway)
        frames = sys._current_frames()
        threads = {thread.ident: thread.name for thread in threading.enumerate()}
        lines = [f"Python {sys.version.split()[0]}"]
        if (polars := sys.modules.get("polars")) is not None:
            with contextlib.suppress(Exception):
                lines.append(
                    f"polars {polars.__version__}, {polars.thread_pool_size()} threads"
                )
        lines.append(f"runs underway: {', '.join(map(str, runs)) or 'none'}")
        if self.threads:
            for run in runs:
                if not any(name.startswith(f"run {run}:") for name in threads.values()):
                    lines.append(f"no thread computes run {run}")
        for ident, frame in frames.items():
            lines.append(f"thread {threads.get(ident, '(not started by Python)')!r}:")
            stack = traceback.format_stack(frame, limit=40)
            lines.extend(line.rstrip("\n") for line in stack)
        report = _clean("\n".join(lines))
        self.send({"event": "diagnosed", "id": id, "runs": runs, "report": report})

    def name_thread(self, run: int, node: int) -> None:
        """So that stacks say which run a thread computes."""
        if self.threads:
            threading.current_thread().name = f"run {run}: {self.names[node]}"

    def cancel(self, runs: list[int]) -> None:
        for run in runs:
            canceller = self.cancellers.get(run)
            if canceller is not None:
                canceller.requested = True

    def wind_down(self) -> None:
        """Tells the runs which can be to stop, and waits a while for them."""
        self.cancel(list(self.cancellers))
        # Before the process ends, so that e.g. files are closed.
        for plugin in list(self.plugins.values()):
            plugin.shutdown()
        with self.finished:
            self.finished.wait_for(lambda: not self.cancellers, EXIT_GRACE)

    def export(self, request: dict) -> None:
        """Answers on a thread: encoding a large value takes a while."""
        run = request["run"]
        # Taken now: the next request read may be to forget it.
        value = self.results.get(run, _GONE)
        self.spawn(self.send_export, request, value)

    def send_export(self, request: dict, value: Any) -> None:
        try:
            if value is _GONE:
                raise LookupError("this result is no longer available")
            result = {"Ok": _codec.encode(value)}
        except BaseException as error:
            result = {"Err": _failure(error)["message"]}
        self.send({"event": "export", "id": request["id"], "data": result})

    def import_result(self, run: int, data: str) -> None:
        try:
            self.results[run] = _codec.decode(data)
        except BaseException as error:
            # Reported by the runs which need it.
            self.unimported[run] = error

    def load_result(self, run: int, node: int, stored: dict, data: str | None) -> None:
        """Takes a result from the database. A primitive one right away, as what
        depends on it may be asked for next; others on a thread, as reading them
        takes a while."""
        if "value" not in stored:
            self.spawn(self.load_object, run, node, stored, data)
            return
        try:
            annotation = self.returns[node]
            value = CONVERT[annotation](stored["value"])
        except Exception as error:
            self.send({"event": "failed", "run": run, "failure": _failure(error)})
            return
        self.results[run] = value
        output = {"text": _text(value), "ty": annotation, "mismatch": False}
        self.add_digest(node, value, output)
        self.send({"event": "done", "run": run, "output": output})

    def load_object(self, run: int, node: int, stored: dict, data: str | None) -> None:
        self.name_thread(run, node)
        _logging.node.name = self.names[node]
        _logging.node.run = run
        try:
            about: Any = self.objects[node]
            result = _store.read(stored, about, data)
            kind = about["stored_as"]
            matches = {
                "frame": lambda value: _frames.library_of(value) == about["library"],
                # Not ``_is_array``: one without axes is a result too.
                "array": _store._is_array,
                "picture": _is_pil_image,
                "structured": lambda value: not self.mismatch(node, value),
            }[kind]
            if not matches(result):
                raise TypeError("the stored result is not of the annotated type")
            shown = self.describe(node, result)
            self.add_digest(node, result, shown[0])
        except BaseException as error:
            self.send({"event": "failed", "run": run, "failure": _failure(error)})
            return
        finally:
            _logging.node.name = None
            _logging.node.run = None
        self.report(run, result, *shown)

    def encode(self, event: dict) -> str:
        """The line of JSON an event is sent as. The server reads no ``NaN`` or
        ``Infinity``, which would make an answer which never arrives: a result
        which describes itself with one fails instead."""
        try:
            return json.dumps(event, allow_nan=False)
        except ValueError as error:
            if event.get("event") != "done":
                raise
            failure = _failure(error)
            failure["message"] = (
                f"the result cannot be described to the server: {failure['message']}"
            )
            return json.dumps(
                {"event": "failed", "run": event["run"], "failure": failure}
            )

    def sent(self, event: dict) -> None:
        """Notes that an event was written: from now on the run it ends is no
        longer underway."""
        if event["event"] in ("done", "failed", "cancelled"):
            self.underway.discard(event["run"])

    def report_underway(self, id: int) -> None:
        """Answers ``underway``. A run is only missing once the event which
        ended it was written, which is before this answer. The set is read under
        the lock of ``send``, which only lets go of it once the run is taken out:
        an event the server has read is never followed by an answer still
        listing its run."""
        with self.lock:
            runs = sorted(self.underway)
        self.send({"event": "underway", "id": id, "runs": runs})

    def send(self, event: dict, data: bytes = b"") -> None:
        """A line of JSON, followed by ``data`` if the line says how much."""
        if data:
            event = {**event, "bytes": len(data)}
        self.write(event, self.encode(event), data)
        # Only those there now: writing them may make more, without end.
        for _ in range(len(self.held)):
            try:
                later = self.held.popleft()
            except IndexError:
                break
            self.write(*later)

    def write(self, event: dict, line: str, data: bytes) -> None:
        with self.lock:
            # Only this thread can find it set: by a finalizer which ran while it
            # was writing. What that sends waits, so as not to get in between.
            if self.writing:
                self.held.append((event, line, data))
                return
            self.writing = True
            try:
                self.out.write(line + "\n")
                self.out.flush()
                if data:
                    self.out.buffer.write(data)
                    self.out.buffer.flush()
                self.sent(event)
            finally:
                self.writing = False

    def load(self, script: Path) -> bool:
        try:
            _logging.Capture(self.send, script).install()
            sys.path[0] = str(script.parent)
            spec = importlib.util.spec_from_file_location("__plexure__", script)
            if spec is None or spec.loader is None:
                raise ImportError(f"{script} is not a Python file")
            module = importlib.util.module_from_spec(spec)
            sys.modules[spec.name] = module
            # Compiled from the source every time: the bytecode cache can miss an
            # edit made within a second of the previous one.
            source = script.read_bytes()
            exec(compile(source, str(script), "exec"), module.__dict__)  # noqa: S102
            _restore_backend_variable()
            if module.__dict__.get("__plexure_library__"):
                raise ImportError(
                    f"{script.name} is a library of nodes (`plexure.library()`): "
                    "open a file which uses it"
                )
            graph = plexure.graph()
            self.functions = node_functions()
            versions = _version.Versions(script, source)
            for node, function in zip(graph["nodes"], self.functions):
                node["code"] = versions.of(function)
            self.returns = [node["returns"] for node in graph["nodes"]]
            self.names = [node["name"] for node in graph["nodes"]]
            self.defines = {p["source"] for p in graph["parameters"] if "source" in p}
            self.may_leave_unused = {
                p["source"] for p in graph["parameters"] if p.get("optional")
            }
            self.stored = [node.get("persist", False) for node in graph["nodes"]]
            self.by_value = [node.get("by_value", False) for node in graph["nodes"]]
            self.objects = [
                {
                    "stored_as": node["stored_as"],
                    "persist_mode": node.get("persist_mode", "auto"),
                    "image": node.get("image"),
                    "library": _frames.library_named(node["returns"]),
                }
                if node.get("stored_as") and node["returns"] not in CONVERT
                else None
                for node in graph["nodes"]
            ]
            self.specs = [node.get("image") for node in graph["nodes"]]
            self.plugin_nodes = [
                self.plugin(view["plugin"])
                if isinstance(view, dict)
                else self.claiming(node["returns"])
                for node, view in ((n, n.get("view")) for n in graph["nodes"])
            ]
            annotations = [_return_annotation(f) for f in self.functions]
            self.checks = [_return_check(a) for a in annotations]
            self.choices = node_choices()
            self.transforms = node_transforms()
            self.frame_inputs = [_frames.input_libraries(f) for f in self.functions]
            self.decisions = node_decisions()
            self.annotated = node_annotations()
            self.table_classes = table_classes()
            self.plots = [_makes_figures(a) for a in annotations]
            loaded = {
                "event": "loaded",
                "graph": graph,
                "sources": [str(path) for path in _local_paths(script)],
            }
            # For the spare worker of the next load.
            loaded["preload"] = _spare.preloadable()
            loaded["imports"] = _spare.imports(loaded["sources"])
            if declared := plexure.jobs():
                loaded["jobs"] = declared
            if any(node.get("browser") for node in graph["nodes"]):
                loaded["browser"] = _browser_sources(script)
        except BaseException as error:
            self.send({"event": "load_error", "error": _failure(error)["details"]})
            return False
        self.send(loaded)
        return True

    def parameters(self, entries: list[dict]) -> Parameters:
        """The values of ``entries`` (of a ``Parameters`` argument) as Python
        values, by label."""
        values = {}
        for entry in entries:
            if entry["kind"] == "choice":
                options = self.choices[entry["node"]][entry["input"]]
                values[entry["label"]] = _combine(
                    options, entry["indices"], entry["multiple"]
                )
            else:
                values[entry["label"]] = CONVERT[entry["ty"]](entry["text"])
        return Parameters(values)

    def start(self, request: dict) -> None:
        """Gathers the arguments right away, then calls the function on a thread."""
        run, node = request["run"], request["node"]
        reporter = canceller = displays = None
        try:
            self.theme.apply(request.get("dark", False))
            function = self.functions[node]
            values = {}
            # What is given nothing is not transformed.
            absent = set()
            for arg in request["args"]:
                if arg["kind"] == "result":
                    if arg["run"] in self.unimported:
                        raise TypeError(
                            f"input `{arg['name']}` could not be received from the "
                            "process which computed it"
                        ) from self.unimported[arg["run"]]
                    values[arg["name"]] = self.results[arg["run"]]
                elif arg["kind"] == "history":
                    library = self.frame_inputs[node].get(arg["name"], _frames.POLARS)
                    values[arg["name"]] = _query_frame(arg["data"], library)
                elif arg["kind"] == "annotations":
                    layer = self.annotated[node].get(arg["name"])
                    library = self.frame_inputs[node].get(arg["name"], _frames.POLARS)
                    values[arg["name"]] = _annotations(
                        arg["data"], arg["form"], layer, library
                    )
                elif arg["kind"] == "progress":
                    reporter = reporter or Reporter(self.send, run, self.threads)
                    values[arg["name"]] = reporter
                elif arg["kind"] == "cancel":
                    canceller = canceller or Canceller()
                    values[arg["name"]] = canceller
                elif arg["kind"] == "run":
                    reporter = reporter or Reporter(self.send, run, self.threads)
                    canceller = canceller or Canceller()
                    values[arg["name"]] = Run(reporter, canceller)
                elif arg["kind"] == "parameters":
                    values[arg["name"]] = self.parameters(arg["values"])
                elif arg["kind"] == "setter":
                    values[arg["name"]] = _setter.Setter(
                        arg["parameter"],
                        arg["ty"],
                        arg["choices"],
                        self.choices[node].get(arg["name"]),
                    )
                elif arg["kind"] == "constant":
                    values[arg["name"]] = self.choices[node][arg["name"]][arg["index"]]
                elif arg["kind"] == "absent":
                    absent.add(arg["name"])
                    # Nothing given: what the function says it has.
                    if inspect.signature(function).parameters[arg["name"]].default is (
                        inspect.Parameter.empty
                    ):
                        values[arg["name"]] = None
                elif arg["kind"] == "choice":
                    options = self.choices[node][arg["name"]]
                    values[arg["name"]] = _combine(
                        options, arg["indices"], arg["multiple"]
                    )
                else:
                    values[arg["name"]] = CONVERT[arg["ty"]](arg["text"])
            # Applied in the run, just before the function is called.
            transforms = {
                name: transform
                for name, transform in self.transforms[node].items()
                if name in values and name not in absent
            }
        except Exception as error:
            self.send({"event": "failed", "run": run, "failure": _failure(error)})
            return
        store = request.get("store")
        if (tree := request.get("debug")) is not None:
            displays = Displays(self.send, run, self.specs[node], self.threads)
            # Before the next request is read, which may be to look into it.
            self.trees[tree] = displays.tree
        # Before the next request is read, which may be to cancel it.
        if canceller is not None:
            self.cancellers[run] = canceller
        self.spawn(
            self.call,
            run,
            node,
            function,
            values,
            transforms,
            store,
            reporter,
            displays,
        )

    def call(
        self,
        run,
        node,
        function,
        values,
        transforms,
        store=None,
        reporter=None,
        displays=None,
    ) -> None:
        # One at a time for plots, so that nodes can safely use pyplot.
        lock = PLOT_LOCK if self.plots[node] else contextlib.nullcontext()
        self.name_thread(run, node)
        # What is logged meanwhile is of this node.
        _logging.node.name = self.names[node]
        _logging.node.run = run
        _display.current.displays = displays
        _track.current.files = files = _track.new_files()
        canceller = self.cancellers.get(run)
        try:
            try:
                with lock:
                    # Cancelled while waiting to start.
                    if canceller is not None and canceller.requested:
                        self.send({"event": "cancelled", "run": run})
                    else:
                        self.compute(
                            run,
                            node,
                            function,
                            values,
                            transforms,
                            store,
                            reporter,
                            displays,
                            files,
                        )
            except BaseException as error:
                # Whatever went wrong around the call, the server is told: a run
                # which says nothing is one it waits for for good.
                traceback.print_exc()
                if run in self.underway:
                    self.send(
                        {"event": "failed", "run": run, "failure": _failure(error)}
                    )
        finally:
            _logging.node.name = None
            _logging.node.run = None
            _display.current.displays = None
            _track.current.files = None
            if displays is not None:
                displays.close()
            with self.finished:
                self.cancellers.pop(run, None)
                self.finished.notify_all()

    def compute(
        self,
        run,
        node,
        function,
        values,
        transforms,
        store,
        reporter,
        displays,
        files,
    ) -> None:
        canceller = self.cancellers.get(run)

        def cancelled() -> bool:
            if canceller is None or not canceller.told:
                return False
            self.send({"event": "cancelled", "run": run})
            return True

        try:
            try:
                positional, keywords = _arguments(
                    function, values, transforms, self.frame_inputs[node]
                )
                result = function(*positional, **keywords)
            finally:
                if reporter is not None:
                    reporter.close()
                # Before the run is reported, also if it failed.
                if displays is not None:
                    displays.close()
            # Before anything is written.
            if cancelled():
                return
            output, table, images, tree = self.describe(node, result)
            self.add_digest(node, result, output)
            if any(files.values()):
                output["files"] = files
            _restore_backend_variable()
            # Last, so that nothing is written for a run which fails.
            if self.stored[node] and not output["mismatch"]:
                about = self.objects[node]
                if about is None:
                    value = _stored(result, self.returns[node])
                    if value is not None:
                        output["value"] = {"value": value}
                elif store is not None:
                    # Before reporting, so that nothing downstream changes it.
                    output["value"] = _store.write(result, about, store)
        except BaseException as error:
            if not cancelled():
                failure = _failure(error)
                if any(files.values()):
                    failure["files"] = files
                self.send({"event": "failed", "run": run, "failure": failure})
            return
        self.report(run, result, output, table, images, tree)

    def add_digest(self, node: int, result: Any, output: dict) -> None:
        """Says in ``output`` what tells ``result`` apart, of a node tracked by value."""
        if not self.by_value[node]:
            return
        if output["mismatch"]:
            returns = self.returns[node]
            output["digest"] = {"none": f"it is not of the annotated type {returns}"}
        else:
            output["digest"] = _digest.digest(result)

    def describe(self, node: int, result: Any) -> tuple:
        """What is said about a result of ``node``, and what its views show."""
        if node in self.defines:
            return self.describe_parameter(node, result), None, None, None
        if (plugin := self.plugin_nodes[node]) is not None:
            output, frames = self.describe_plugin(plugin, node, result)
            return output, None, frames, None
        spec = self.specs[node]
        table = images = image_error = tree = None
        if (
            spec is not None
            or _is_pil_image(result)
            or _is_plexure_image(result)
            or _is_plot(result)
        ):
            # Failing to show it is not a failure of the computation.
            try:
                if _is_plot(result):
                    images = FigureImage(result)
                else:
                    images = _images(result, spec)
            except Exception as error:
                image_error = _failure(error)["message"]
        elif _is_dataframe(result):
            table = _table(result)
        else:
            table = _array_table(result)
        if images is None and _is_structured(result):
            try:
                tree = _snapshot(result, spec)
            except Exception:
                traceback.print_exc()
            # ``@image`` was for the arrays inside it.
            if tree is not None and _has_pictures(tree):
                image_error = None
        if table is not None:
            text = table.text()
        elif images is not None:
            text = _image_text(images.info)
        elif tree is not None:
            text = _preview(tree)
        else:
            text = _text(result)
        output = {
            "text": text,
            "ty": type(result).__qualname__,
            "mismatch": self.mismatch(node, result),
        }
        if (decides := self.decisions[node]) is not None and (
            label := _decision(result, decides)
        ) is not None:
            output["decision"] = label
        if table is not None:
            output["table"] = table.info()
        if images is not None:
            output["image"] = images.info
        if image_error is not None:
            output["image_error"] = image_error
        if tree is not None:
            output["tree"] = True
        if (images is not None and images.info.get("figure")) or (
            tree is not None and _has_pictures(tree, figures=True)
        ):
            output["figures"] = True
        return output, table, images, tree

    def describe_parameter(self, node: int, result: Any) -> dict:
        """What is said about the ``Parameter`` a node returned."""
        if result is None and node in self.may_leave_unused:
            # Not used with the current settings: no ``parameter``.
            return {"text": "None", "ty": "NoneType", "mismatch": False}
        if not isinstance(result, plexure.Parameter):
            raise TypeError(
                f"the node is annotated to return {self.returns[node]}, but "
                f"returned {type(result).__qualname__}"
            )
        return {
            "text": _text(result),
            "ty": "Parameter",
            "mismatch": False,
            "parameter": json.loads(result._returned(self.returns[node])),  # pyright: ignore[reportAttributeAccessIssue]
        }

    def plugin(self, name: str) -> _plugin.WorkerPlugin:
        """The plugin of this name, imported when it is first wanted."""
        found = self.plugins.get(name)
        if found is None:
            found = self.plugins[name] = _plugin.load(name)
            found.worker = self
        return found

    def claiming(self, annotation: str) -> _plugin.WorkerPlugin | None:
        """The plugin which claims what a node is annotated to return."""
        name = claimed_plugin(annotation)
        return None if name is None else self.plugin(name)

    def describe_plugin(
        self, plugin: _plugin.WorkerPlugin, node: int, result: Any
    ) -> tuple[dict, Any]:
        output: dict = {
            "text": _text(result),
            "ty": type(result).__qualname__,
            "mismatch": plugin.mismatch(node, result),
        }
        try:
            described = plugin.describe(node, result)
        except Exception as error:
            output["plugin"] = {plugin.name: {"error": _failure(error)["message"]}}
            return output, None
        # What only draws frames has nothing to say apart from them.
        if described.entry or described.frames is None:
            output["plugin"] = {plugin.name: described.entry}
        if described.text is not None:
            output["text"] = described.text
        if described.frames is not None:
            output["image"] = described.frames.info
        # Taken by ``report``, which knows the run.
        if described.kept is not None:
            output["_kept"] = (plugin, node, described.kept)
        return output, described.frames

    def plugin_request(self, request: dict) -> None:
        """Answers what a plugin is asked, on a thread if it takes a while."""
        try:
            plugin = self.plugin(request["plugin"])
        except BaseException as error:
            self.send(
                {
                    "event": "plugin",
                    "id": request["id"],
                    "content": {"Err": _failure(error)["message"]},
                }
            )
            return
        if plugin.threaded:
            self.spawn(self.send_plugin, plugin, request)
        else:
            self.send_plugin(plugin, request)

    def send_plugin(self, plugin: _plugin.WorkerPlugin, request: dict) -> None:
        data = b""
        try:
            reply = plugin.handle(request["what"], request["payload"])
            result = {"Ok": reply.content}
            data = reply.data
        except BaseException as error:
            result = {"Err": _failure(error)["message"]}
        self.send({"event": "plugin", "id": request["id"], "content": result}, data)

    def report(self, run, result, output, table, images, tree) -> None:
        self.keep(run, result, output, table, images, tree)
        self.send({"event": "done", "run": run, "output": output})

    def adopt(self, run: int, node: int, data: str) -> None:
        """Takes the result the worker before this one had as that of ``run``,
        for what is shown of it. On the thread which reads requests, so that it
        is there for those which follow."""
        try:
            result = _codec.decode(data)
            output, table, images, tree = self.describe(node, result)
            self.keep(run, result, output, table, images, tree)
        except BaseException as error:
            # For the runs already asked for which take it.
            self.unimported[run] = error
            failure = _failure(error)["message"]
            self.send({"event": "not_adopted", "run": run, "error": failure})

    def keep(self, run, result, output, table, images, tree) -> None:
        # Stored before reporting, so that it is there when it gets used.
        self.results[run] = result
        if table is not None:
            self.tables[run] = table
        if images is not None:
            self.images[run] = images
        if tree is not None:
            self.trees[run] = tree
        kept = output.pop("_kept", None)
        if kept is not None:
            plugin, node, what = kept
            plugin.keep(node, run, what)

    def mismatch(self, node: int, result: Any) -> bool:
        if (plugin := self.plugin_nodes[node]) is not None:
            return plugin.mismatch(node, result)
        check = self.checks[node]
        if check is not None:
            return not check(result)
        return _mismatch(result, self.returns[node])

    def forget(self, run: int) -> None:
        self.aliases.pop(run, None)
        self.results.pop(run, None)
        self.tables.pop(run, None)
        self.images.pop(run, None)
        self.trees.pop(run, None)
        self.unimported.pop(run, None)
        for plugin in list(self.plugins.values()):
            plugin.forget(run)

    def resolve(self, run: int) -> int:
        """The run which keeps what ``run`` stands for."""
        return self.aliases.get(run, run)

    def find(self, query: dict, direct: dict, kind: type) -> Any:
        """What a query for a table or image is about: the result of its run, or
        with a path, something inside it."""
        run, path = self.resolve(query["run"]), query.get("path")
        if not path:
            found = direct.get(run)
        else:
            found = _follow(self.trees.get(run), path)
            if kind is Picture:
                found = found.images if isinstance(found, Picture) else None
            elif not isinstance(found, kind):
                found = None
        if found is None:
            raise LookupError("this result is no longer available")
        return found

    def value(self, request: dict) -> None:
        self.spawn(self.send_value, request)

    def send_value(self, request: dict) -> None:
        query = request["query"]
        try:
            tree = self.trees.get(self.resolve(query["run"]))
            if tree is None:
                raise LookupError("this result is no longer available")
            value = _follow(tree, query["path"])
            children = []
            if isinstance(value, Struct):
                start = query["offset"]
                for i, child in enumerate(value.values[start : start + VALUE_PAGE]):
                    children.append(_item(child, value.key(start + i), value.field))
            result = {"Ok": {"item": _item(value), "children": children}}
        except BaseException as error:
            result = {"Err": _failure(error)["message"]}
        self.send({"event": "value", "id": request["id"], "page": result})

    def page(self, request: dict) -> None:
        """Answers on a thread: sorting a large data frame takes a while."""
        self.spawn(self.send_page, request)

    def send_page(self, request: dict) -> None:
        query = request["query"]
        marked = None
        try:
            table = self.find(
                {"run": query["run"], "path": query.get("path")}, self.tables, Table
            )
            rows = table.rows(query["sort"], query["offset"], query["limit"])
            marked = table.marked(query)
            result = {"Ok": rows}
        except BaseException as error:
            result = {"Err": _failure(error)["message"]}
        self.send(
            {"event": "page", "id": request["id"], "rows": result, "marked": marked}
        )

    def describe_records(self, request: dict) -> None:
        """Says what ``str()`` is of the records which are given, which runs the
        code of the user: on a thread."""
        self.spawn(self.send_described, request)

    def send_described(self, request: dict) -> None:
        try:
            layer = self.table_classes[request["table"]]
            texts = [_describe(layer, item) for item in request["items"]]
            result = {"Ok": texts}
        except BaseException as error:
            result = {"Err": _failure(error)["message"]}
        self.send({"event": "described", "id": request["id"], "texts": result})

    def row(self, request: dict) -> None:
        """Answers on a thread, as it may have to sort."""
        self.spawn(self.send_row, request)

    def send_row(self, request: dict) -> None:
        query = request["query"]
        try:
            of = {"run": query["run"], "path": query["table"]["path"]}
            table = self.find(of, self.tables, Table)
            columns = request["columns"]
            result = {"Ok": table.pick(query["sort"], query["position"], columns)}
        except BaseException as error:
            result = {"Err": _failure(error)["message"]}
        self.send({"event": "row", "id": request["id"], "row": result})

    def interact(self, request: dict) -> None:
        """Answers on a thread: it waits while a node returning figures runs."""
        self.spawn(self.send_interact, request)

    def send_interact(self, request: dict) -> None:
        query, data = request["query"], b""
        try:
            images = self.find(query, self.images, Picture)
            # What has an ``interact``: plots and Dear ImGui views.
            if not hasattr(images, "interact"):
                raise TypeError("only plots can be interactive")
            meta, data = images.interact(query)
            result = {"Ok": meta}
        except BaseException as error:
            result = {"Err": _failure(error)["message"]}
        self.send({"event": "frame", "id": request["id"], "content": result}, data)

    def image(self, request: dict) -> None:
        """Answers on a thread: encoding a large image takes a while."""
        self.spawn(self.send_image, request)

    def send_image(self, request: dict) -> None:
        query = request["query"]
        try:
            if file_format := query.get("file"):
                table = self.find(query, self.tables, Table)
                data = base64.b64encode(table.file(file_format)).decode("ascii")
                content = {"data": data}
                self.send(
                    {"event": "image", "id": request["id"], "content": {"Ok": content}}
                )
                return
            if query.get("overlay"):
                # The result itself, which need not be an image.
                if query["run"] not in self.results:
                    raise LookupError("this result is no longer available")
                shapes = _shapes.shapes_of(self.results[query["run"]])
                drawn, texts = _shapes.split(shapes(query["index"]))
                content = {"overlay": drawn, "texts": texts}
                self.send(
                    {"event": "image", "id": request["id"], "content": {"Ok": content}}
                )
                return
            images = self.find(query, self.images, Picture)
            plot = query.get("plot")
            if plot is not None and isinstance(images, FigureImage):
                result = {"Ok": images.render(plot)}
            else:
                result = {"Ok": images.pixels(query["index"])}
        except BaseException as error:
            result = {"Err": _failure(error)["message"]}
        self.send({"event": "image", "id": request["id"], "content": result})


# Figures are only drawn into images: matplotlib's windows do not work from the
# threads nodes run on.
BACKEND = "module://plexure._backend"


def use_backend() -> None:
    """Before anything imports matplotlib, which reads this when it is."""
    os.environ["MPLBACKEND"] = BACKEND


def _restore_backend_variable() -> None:
    """Once matplotlib has read it, processes the script starts, which may not
    have Plexure, get plain Agg."""
    if "matplotlib" in sys.modules and os.environ.get("MPLBACKEND") == BACKEND:
        os.environ["MPLBACKEND"] = "Agg"


def _leave_interrupts_to_plexure() -> None:
    """Ctrl-C in a terminal reaches this process too, but when it ends is up to
    Plexure, which gives nodes the time to stop. Processes the script starts are
    interrupted as usual."""
    own = os.getpid()

    def interrupted(number, frame) -> None:
        if os.getpid() != own:
            signal.default_int_handler(number, frame)

    signal.signal(signal.SIGINT, interrupted)


def _print_stacks_on_signal() -> None:
    """``kill -USR1 PID`` prints where each thread is to stderr, also if none of
    them runs any more. Plexure does so to a worker which does not answer
    ``diagnose``."""
    if hasattr(signal, "SIGUSR1") and sys.__stderr__ is not None:
        faulthandler.register(signal.SIGUSR1, file=sys.__stderr__, all_threads=True)


def _wait_as_spare(requests: typing.TextIO, script: Path) -> bool:
    """Imports what Plexure says ahead of time, then waits to be told to load
    ``script``. Says whether this process can, else a fresh one has to."""
    line = requests.readline()
    if not line:
        os._exit(0)
    prepare = json.loads(line)
    # As the file will see them.
    sys.path[0] = str(script.parent)
    prepared = _spare.Prepared(
        prepare["modules"], prepare["sources"], prepare["imports"]
    )
    # Unless Plexure is gone before.
    while line := requests.readline():
        if json.loads(line)["op"] == "begin":
            return not prepared.stale(script)
    os._exit(0)


def main() -> None:
    # Keep the protocol channels to ourselves: what the script prints goes to
    # stderr, and it reads nothing from stdin.
    stdin, stdout = os.dup(0), os.dup(1)
    requests = os.fdopen(stdin, "r", encoding="utf-8")
    events = os.fdopen(stdout, "w", encoding="utf-8", errors="backslashreplace")
    null = os.open(os.devnull, os.O_RDONLY)
    os.dup2(null, 0)
    os.dup2(2, 1)
    sys.stdout = sys.stderr
    os.environ["PLEXURE_WORKER"] = "1"
    use_backend()
    _leave_interrupts_to_plexure()
    _print_stacks_on_signal()

    script = Path(sys.argv[1]).resolve()
    spare = "--spare" in sys.argv[2:]
    sys.argv = [str(script)]
    if spare and not _wait_as_spare(requests, script):
        # A fresh process, with the pipes as this one was given them.
        sys.stderr.flush()
        os.dup2(stdin, 0)
        os.dup2(stdout, 1)
        os.execv(sys.executable, [sys.executable, "-m", "plexure._worker", str(script)])
    worker = Worker(events)
    if worker.load(script):
        for line in requests:
            worker.handle(json.loads(line))
        worker.wind_down()
    sys.stderr.flush()
    # Do not wait for computations that are still running.
    os._exit(0)


if __name__ == "__main__":
    main()

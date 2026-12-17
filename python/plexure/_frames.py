"""Data frames of libraries other than Polars: telling them apart, converting
them to what a node's input is annotated with, and reading and writing them with
the functions of their own library.

None of these libraries is imported before a value of it (or an annotation naming
it) shows that the script has done so. Narwhals is what looks at and converts
them."""

from __future__ import annotations

import inspect
import io
import json
import sys
import types
import typing
from typing import Any

POLARS = "polars"
PANDAS = "pandas"
PYARROW = "pyarrow"
MODIN = "modin"
CUDF = "cudf"

# For each library the module which has the class of its data frames, and the
# name of that class.
CLASSES = {
    POLARS: ("polars", "DataFrame"),
    PANDAS: ("pandas", "DataFrame"),
    PYARROW: ("pyarrow", "Table"),
    MODIN: ("modin.pandas", "DataFrame"),
    CUDF: ("cudf", "DataFrame"),
}


# How an annotation of each appears in the graph (as in
# ``plexure-core/src/table.rs``).
ANNOTATIONS = {f"{module}.{name}": lib for lib, (module, name) in CLASSES.items()}


def library_named(annotation: str) -> str:
    """The library of a return annotation as the graph has it; Polars for what
    names none."""
    return ANNOTATIONS.get(annotation, POLARS)


def _class(library: str) -> type | None:
    module, name = CLASSES[library]
    found = sys.modules.get(module)
    # ``None`` while the module is being imported.
    return getattr(found, name, None)


def library_of(value: Any) -> str | None:
    """The library of which ``value`` is a data frame."""
    for library in CLASSES:
        cls = _class(library)
        if cls is not None and isinstance(value, cls):
            return library
    return None


def _annotated(annotation: Any) -> str | None:
    """The library of the data frames ``annotation`` asks for; also when it is
    optional."""
    if typing.get_origin(annotation) in (typing.Union, types.UnionType):
        args = [a for a in typing.get_args(annotation) if a is not type(None)]
        if len(args) != 1:
            return None
        annotation = args[0]
    for library in CLASSES:
        if annotation is not None and annotation is _class(library):
            return library
    return None


def input_libraries(function) -> dict[str, str]:
    """The inputs of ``function`` which are annotated to be data frames, by name,
    with the library of each."""
    try:
        parameters = inspect.signature(function, eval_str=True).parameters
    except Exception:
        return {}
    found = ((name, _annotated(p.annotation)) for name, p in parameters.items())
    return {name: library for name, library in found if library is not None}


def narwhals():
    try:
        import narwhals.stable.v2 as nw
    except ImportError:
        raise ImportError(
            "data frames other than those of Polars need the package narwhals",
            name="narwhals",
        ) from None
    return nw


def _unique(names: list[str]) -> list[str]:
    taken: set[str] = set()
    result = []
    for name in names:
        unique, n = name, 1
        while unique in taken:
            n += 1
            unique = f"{name} ({n})"
        taken.add(unique)
        result.append(unique)
    return result


def flatten(frame: Any, library: str) -> Any:
    """``frame`` with everything it holds in columns with text as their names,
    which is what other libraries have: an index of pandas which says something
    becomes columns."""
    if library not in (PANDAS, MODIN, CUDF):
        return frame
    index = frame.index
    plain = (
        type(index).__name__ == "RangeIndex"
        and index.start == 0
        and index.step == 1
        and index.name is None
    )
    if not plain:
        # cuDF takes no ``allow_duplicates``; a column of the same name as the
        # index fails there.
        if library == CUDF:
            frame = frame.reset_index()
        else:
            frame = frame.reset_index(allow_duplicates=True)
    names = _unique([str(name) for name in frame.columns])
    if list(frame.columns) != names:
        frame = frame.copy(deep=False)
        frame.columns = names
    return frame


def wrap(frame: Any, library: str) -> Any:
    """``frame`` as a Narwhals data frame."""
    return narwhals().from_native(flatten(frame, library), eager_only=True)


def convert(value: Any, target: str) -> Any:
    """A data frame as one of the library ``target``; anything else, and what is
    one already, as it is."""
    library = library_of(value)
    if library is None or library == target:
        return value
    frame = wrap(value, library)
    if target == POLARS:
        return frame.to_polars()
    if target == PANDAS:
        return frame.to_pandas()
    if target == PYARROW:
        return frame.to_arrow()
    if target == MODIN:
        import modin.pandas  # pyright: ignore[reportMissingImports]

        return modin.pandas.DataFrame(frame.to_pandas())
    import cudf  # pyright: ignore[reportMissingImports]

    return cudf.from_pandas(frame.to_pandas())


def build(columns: list[str], dtypes: list[str], values: list, library: str) -> Any:
    """A data frame of ``library`` from columns, with Polars' names of their data
    types."""
    nw = narwhals()
    schema = {name: getattr(nw, dtype)() for name, dtype in zip(columns, dtypes)}
    # Narwhals does not build those of Modin and cuDF itself.
    backend = "pyarrow" if library == PYARROW else "pandas"
    frame = nw.from_dict(
        dict(zip(columns, values)), schema=schema, backend=backend
    ).to_native()
    return convert(frame, library)


def copy(frame: Any, library: str) -> Any:
    """A (cheap) copy, so that in-place changes do not show up in it."""
    if library == PYARROW:
        # It cannot be changed.
        return frame
    return frame.copy()


def write_parquet(frame: Any, library: str, file: Any) -> None:
    """Writes ``frame`` with its own library, which keeps what only it knows, such
    as the index of pandas."""
    if library == POLARS:
        frame.write_parquet(file)
    elif library == PYARROW:
        import pyarrow.parquet

        pyarrow.parquet.write_table(frame, file)
    else:
        frame.to_parquet(file)


def read_parquet(data: bytes, library: str) -> Any:
    buffer = io.BytesIO(data)
    if library == POLARS:
        import polars

        return polars.read_parquet(buffer)
    if library == PYARROW:
        import pyarrow.parquet

        return pyarrow.parquet.read_table(buffer)
    if library == PANDAS:
        import pandas

        return pandas.read_parquet(buffer)
    if library == MODIN:
        import modin.pandas  # pyright: ignore[reportMissingImports]

        return modin.pandas.read_parquet(buffer)
    import cudf  # pyright: ignore[reportMissingImports]

    return cudf.read_parquet(buffer)


def to_ipc(frame: Any, library: str) -> bytes:
    """The bytes a data frame which is not of Polars is sent to another process
    as: an Arrow file, with what pandas says about itself."""
    import pyarrow

    if library == PYARROW:
        table = frame
    elif library == CUDF:
        table = pyarrow.Table.from_pandas(frame.to_pandas())
    elif library == MODIN:
        table = pyarrow.Table.from_pandas(frame._to_pandas())
    else:
        table = pyarrow.Table.from_pandas(frame)
    sink = pyarrow.BufferOutputStream()
    with pyarrow.ipc.new_file(sink, table.schema) as writer:
        writer.write_table(table)
    return sink.getvalue().to_pybytes()


def from_ipc(data: bytes, library: str) -> Any:
    import pyarrow

    table = pyarrow.ipc.open_file(pyarrow.BufferReader(data)).read_all()
    if library == PYARROW:
        return table
    frame = table.to_pandas()
    if library == PANDAS:
        return frame
    if library == MODIN:
        import modin.pandas  # pyright: ignore[reportMissingImports]

        return modin.pandas.DataFrame(frame)
    import cudf  # pyright: ignore[reportMissingImports]

    return cudf.from_pandas(frame)


def write_file(frame: Any, library: str, format: str) -> bytes:
    """A data frame which is not of Polars as the bytes of a file of
    ``format``."""
    buffer = io.BytesIO()
    # Which Arrow and Parquet do not take.
    if library != PYARROW and not frame.columns.is_unique:
        frame = flatten(frame, library)
    if format == "parquet":
        write_parquet(frame, library, buffer)
    elif format == "arrow":
        return to_ipc(frame, library)
    elif library == PYARROW and format != "xlsx":
        _write_table(frame, format, buffer)
    else:
        # pandas and what behaves like it, and Excel files of PyArrow tables.
        if library == PYARROW:
            frame, library = frame.to_pandas(), PANDAS
        frame = flatten(frame, library)
        if format in ("csv", "tsv"):
            frame.to_csv(buffer, sep="," if format == "csv" else "\t", index=False)
        elif format in ("json", "ndjson"):
            lines = format == "ndjson"
            frame.to_json(buffer, orient="records", lines=lines, date_format="iso")
        elif format == "xlsx":
            try:
                frame.to_excel(buffer, index=False)
            except ImportError as error:
                raise RuntimeError(
                    f"writing Excel files needs the package {error.name or 'xlsxwriter'}"
                ) from None
        else:
            raise ValueError(f"unknown format {format}")
    return buffer.getvalue()


def _write_table(table: Any, format: str, buffer: io.BytesIO) -> None:
    """A PyArrow table as CSV, TSV, JSON or NDJSON, without pandas."""
    if format in ("csv", "tsv"):
        from pyarrow import csv

        options = csv.WriteOptions(delimiter="," if format == "csv" else "\t")  # pyright: ignore[reportPrivateImportUsage]
        csv.write_csv(table, buffer, options)  # pyright: ignore[reportPrivateImportUsage]
    elif format == "json":
        buffer.write(json.dumps(table.to_pylist(), default=str).encode())
    elif format == "ndjson":
        buffer.writelines(
            (json.dumps(row, default=str) + "\n").encode() for row in table.to_pylist()
        )
    else:
        raise ValueError(f"unknown format {format}")

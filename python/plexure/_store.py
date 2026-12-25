"""Writing and reading the results of ``persist`` nodes which are not primitive, for the
worker. Where they go is decided in Rust (``plexure-core/src/database.rs``), which
also keeps track of the files and removes them.

A result comes back with the same type and value, or it is not stored. Nothing is
pickled, and reading imports no modules but the libraries of the formats.

Data frames are Parquet files, images TIFF files, other arrays NPY (or NPZ) files
and structured values JSON. What JSON has no way to say is an object with a
``$plexure`` key naming what it is; arrays, data frames and images inside are
files of their own, named in such an object.
"""

import base64
import enum
import io
import json
import math
import os
import secrets
import shutil
import sys
from pathlib import Path
from typing import Any

from plexure import _frames

# The largest value kept in the database itself; a larger one goes into a file.
MAX_INLINE = 64 << 20
# The deepest structure stored, and how deep its JSON may be: what reads it in
# Rust has a limit of 128.
MAX_DEPTH = 100
MAX_JSON_DEPTH = 120
# The data types of images, which TIFF files keep (``float16`` is shown as
# ``float32``, but stays what it is).
IMAGE_DTYPES = {
    "bool",
    *(f"{kind}{bits}" for kind in ("uint", "int") for bits in (8, 16, 32, 64)),
    "float16",
    "float32",
    "float64",
}
# The modes of PIL images which TIFF files give back exactly.
PICTURE_MODES = {
    "1",
    "L",
    "LA",
    "P",
    "PA",
    "RGB",
    "RGBA",
    "CMYK",
    "LAB",
    "I",
    "F",
    "I;16",
}
# The TIFF tag of the description of an image.
DESCRIPTION = 270
TAG = "$plexure"


class Unstorable(Exception):
    """Why a value cannot be stored."""


def _name(value: Any) -> str:
    cls = type(value)
    name = cls.__qualname__
    return name if cls.__module__ == "builtins" else f"{cls.__module__}.{name}"


# Like in the worker, these libraries are optional: without them having been
# imported there are no values of them.


def _numpy() -> Any:
    return sys.modules.get("numpy")


def _is_array(value: Any) -> bool:
    numpy = _numpy()
    return numpy is not None and isinstance(value, numpy.ndarray)


def _is_frame(value: Any) -> bool:
    return _frames.library_of(value) is not None


def _is_picture(value: Any) -> bool:
    image = sys.modules.get("PIL.Image")
    return image is not None and isinstance(value, image.Image)


def _model_class():
    pydantic = sys.modules.get("pydantic")
    return None if pydantic is None else pydantic.BaseModel


# Each of these returns the extension of the file for a value, and what writes it.


def _frame(value: Any):
    library = _frames.library_of(value)
    # Not subclasses, which would not come back as what they are.
    if library is None or type(value) is not _frames._class(library):
        raise Unstorable(f"a {_name(value)} cannot be stored")
    return "parquet", lambda file: _frames.write_parquet(value, library, file)


def _check_array(value) -> None:
    # Not subclasses, such as masked arrays, which would silently lose data.
    if type(value) is not _numpy().ndarray:
        raise Unstorable(f"a {_name(value)} cannot be stored")
    if value.dtype.hasobject:
        raise Unstorable("an array of objects cannot be stored")


def _fits_image(value, spec: dict) -> bool:
    """Whether the array is the image(s) ``spec`` (of ``@image``) says it is."""
    channel = spec["channel"]
    return (
        value.ndim == len(spec["dims"].split("x"))
        and value.size > 0
        and value.dtype.name in IMAGE_DTYPES
        and (channel is None or value.shape[channel] == spec["channels"])
    )


def _image_array(value, spec: dict, compress: bool):
    """A TIFF with the axes in the order others expect: (batch,) height, width,
    channels. A batch has a page per image."""
    import tifffile

    order = [spec["height"], spec["width"]]
    if spec["batch"] is not None:
        order.insert(0, spec["batch"])
    if spec["channel"] is not None:
        order.append(spec["channel"])
    data = value.transpose(order)
    channels = spec["channels"]
    if spec["channel"] is not None and channels == 1:
        data = data[..., 0]
    if data.dtype == bool:
        data = data.astype("uint8")
    color = channels in (3, 4)
    about = {"shape": list(value.shape), "order": order, "dtype": value.dtype.str}

    def write(file) -> None:
        tifffile.imwrite(
            file,
            _numpy().ascontiguousarray(data),
            photometric="rgb" if color else "minisblack",
            planarconfig="contig" if color else None,
            extrasamples=["unassalpha"] if channels == 4 else None,
            compression="deflate" if compress else None,
            metadata={"plexure": about},
        )

    return "tiff", write


def _array(value, spec: dict | None, compress: bool):
    numpy = _numpy()
    _check_array(value)
    if spec is not None and _fits_image(value, spec):
        return _image_array(value, spec, compress)
    if compress:

        def write(file) -> None:
            numpy.savez_compressed(file, result=value)

        return "npz", write

    def write(file) -> None:
        numpy.save(file, value, allow_pickle=False)

    return "npy", write


def _plain_picture(value) -> tuple:
    """A copy of a PIL image which has only what is stored of it, and what is said
    about it beside its pixels."""
    from PIL import Image

    if getattr(value, "n_frames", 1) > 1:
        raise Unstorable("an image of several frames cannot be stored")
    if value.mode not in PICTURE_MODES:
        raise Unstorable(f"an image of mode {value.mode} cannot be stored")
    about = {}
    # Anew: without what is in ``info``, which can change how it is saved.
    image = Image.frombytes(value.mode, value.size, value.tobytes())
    if value.mode in ("P", "PA"):
        mode = value.palette.mode
        palette = bytes(value.getpalette(mode))
        image.putpalette(palette, mode)
        about["palette"] = [mode, base64.b64encode(palette).decode("ascii")]
    if "transparency" in value.info:
        transparency = value.info["transparency"]
        if type(transparency) is bytes:
            data = base64.b64encode(transparency).decode("ascii")
            about["transparency"] = ["bytes", data]
        elif type(transparency) is int:
            about["transparency"] = ["int", transparency]
        elif type(transparency) is tuple:
            about["transparency"] = ["tuple", list(transparency)]
        else:
            raise Unstorable("the transparency of the image cannot be stored")
    return image, about


def _picture(value, compress: bool):
    image, about = _plain_picture(value)

    def write(file) -> None:
        image.save(
            file,
            format="TIFF",
            compression="tiff_adobe_deflate" if compress else "raw",
            description=json.dumps({"plexure": about}),
        )

    return "tiff", write


def _find(reference: list) -> Any:
    """The class ``[module, qualified name]`` refers to, in a module which has
    been imported."""
    module, name = reference
    found = sys.modules.get(module)
    for part in name.split("."):
        found = getattr(found, part, None)
    if found is None:
        raise LookupError(f"there is no class {name} in module {module}")
    return found


def _reference(cls: type) -> list:
    reference = [cls.__module__, cls.__qualname__]
    try:
        found = _find(reference)
    except LookupError:
        found = None
    if found is not cls:
        raise Unstorable(
            f"the class {cls.__qualname__} cannot be found again: define it at the "
            "top level of a module"
        )
    return reference


class _Encoder:
    """Turns a structured value into what is written as JSON, collecting the files
    of what is in it."""

    def __init__(self, spec: dict | None, compress: bool, prefix: str) -> None:
        self.spec = spec
        self.compress = compress
        # What the names of files in the JSON start with.
        self.prefix = prefix
        self.files: list = []
        # The containers being encoded, to notice those containing themselves.
        self.inside: set[int] = set()
        self.depth = 0

    def file(self, kind: str, extension: str, write) -> dict:
        name = f"{len(self.files)}.{extension}"
        self.files.append((name, write))
        return {TAG: kind, "file": self.prefix + name}

    def encode(self, value: Any, depth: int = 0) -> Any:
        """``value``, inside ``depth`` levels of JSON."""
        cls = type(value)
        if value is None or cls is bool or cls is str:
            return value
        if cls is int:
            # Beyond 64 bits not every reader of JSON gets a number right.
            if -(2**63) <= value < 2**63:
                return value
            return {TAG: "int", "v": str(value)}
        if cls is float:
            if math.isfinite(value):
                return value
            return {TAG: "float", "v": str(value)}
        if cls is bytes:
            return {TAG: "bytes", "v": base64.b64encode(value).decode("ascii")}
        if isinstance(value, enum.Enum):
            return self.enum(value, depth)
        numpy = _numpy()
        if numpy is not None and isinstance(value, numpy.generic):
            return self.scalar(value)
        if _is_array(value):
            return self.array(value)
        if _is_frame(value):
            # Read back with Polars: what is in a structure has no annotation
            # which says which library it is of.
            if _frames.library_of(value) != _frames.POLARS:
                raise Unstorable(
                    f"a {_name(value)} inside another value cannot be stored"
                )
            return self.frame(value)
        if _is_picture(value):
            return self.picture(value)
        return self.container(value, depth)

    def array(self, value: Any) -> dict:
        _check_array(value)
        return self.file("array", *_array(value, self.spec, self.compress))

    def frame(self, value: Any) -> dict:
        return self.file("frame", *_frame(value))

    def picture(self, value: Any) -> dict:
        return self.file("picture", *_picture(value, self.compress))

    def enum(self, value: enum.Enum, depth: int) -> dict:
        cls = type(value)
        if cls(value.value) is not value:
            raise Unstorable(f"{_name(value)} members cannot be rebuilt")
        return {
            TAG: "enum",
            "class": _reference(cls),
            "v": self.encode(value.value, depth + 1),
        }

    def scalar(self, value) -> dict:
        numpy = _numpy()
        array = numpy.asarray(value)
        if array.dtype.hasobject:
            raise Unstorable("an array of objects cannot be stored")
        buffer = io.BytesIO()
        numpy.save(buffer, array, allow_pickle=False)
        return {TAG: "scalar", "v": base64.b64encode(buffer.getvalue()).decode()}

    def container(self, value: Any, depth: int) -> Any:
        cls = type(value)
        model = _model_class()
        named = isinstance(value, tuple) and hasattr(cls, "_fields")
        is_model = model is not None and isinstance(value, model)
        if not (cls in (list, dict, tuple) or named or is_model):
            raise Unstorable(f"values of type {_name(value)} cannot be stored")
        if id(value) in self.inside:
            raise Unstorable("a value which contains itself cannot be stored")
        # At most this many levels of JSON are added below ``depth``.
        if len(self.inside) >= MAX_DEPTH or depth + 3 > MAX_JSON_DEPTH:
            raise Unstorable("the value is nested too deeply to be stored")
        self.inside.add(id(value))
        try:
            if is_model:
                return self.model(value, depth)
            if cls is dict:
                if all(type(key) is str for key in value) and TAG not in value:
                    return {
                        key: self.encode(item, depth + 1)
                        for key, item in value.items()  # pyright: ignore[reportAttributeAccessIssue]
                    }
                pairs = [
                    [self.encode(key, depth + 3), self.encode(item, depth + 3)]
                    for key, item in value.items()  # pyright: ignore[reportAttributeAccessIssue]
                ]
                return {TAG: "dict", "v": pairs}
            if cls is list:
                return [self.encode(item, depth + 1) for item in value]
            items = [self.encode(item, depth + 2) for item in value]
            if cls is tuple:
                return {TAG: "tuple", "v": items}
            if getattr(value, "__dict__", None):
                raise Unstorable(f"a {_name(value)} with attributes cannot be stored")
            return {TAG: "named", "class": _reference(cls), "v": items}
        finally:
            self.inside.remove(id(value))

    def model(self, value, depth: int) -> dict:
        cls = type(value)
        if value.__pydantic_private__:
            raise Unstorable(
                f"a {_name(value)} with private attributes cannot be stored"
            )

        def encoded(values: dict) -> dict:
            return {name: self.encode(item, depth + 2) for name, item in values.items()}

        return {
            TAG: "model",
            "class": _reference(cls),
            "fields": encoded(
                {name: value.__dict__[name] for name in cls.model_fields}
            ),
            "extra": encoded(value.model_extra or {}),
            "set": sorted(value.model_fields_set),
        }


def _create(path: Path, write) -> None:
    with path.open("xb") as file:
        write(file)


def _write_file(folder: Path, identifier: str, extension: str, write) -> str:
    """Writes a file of its own, complete or not at all; its name."""
    folder.mkdir(parents=True, exist_ok=True)
    name = f"{identifier}.{extension}"
    temporary = folder / f"{name}.tmp"
    try:
        _create(temporary, write)
        os.replace(temporary, folder / name)
    finally:
        temporary.unlink(missing_ok=True)
    return name


def _write_directory(folder: Path, identifier: str, files: list) -> None:
    """The same for a directory of several."""
    folder.mkdir(parents=True, exist_ok=True)
    temporary = folder / f"{identifier}.tmp"
    temporary.mkdir()
    try:
        for name, write in files:
            _create(temporary / name, write)
        os.replace(temporary, folder / identifier)
    finally:
        shutil.rmtree(temporary, ignore_errors=True)


def _json(encoded: Any) -> bytes:
    try:
        text = json.dumps(encoded, ensure_ascii=False, allow_nan=False)
        return text.encode("utf-8")
    except UnicodeError:
        raise Unstorable("text with lone surrogates cannot be stored") from None


def _write_structured(value: Any, node: dict, target: dict) -> dict:
    mode, spec = node["persist_mode"], node["image"]
    compress = mode == "compress"
    folder = Path(target["data"]) / target["folder"]
    identifier = secrets.token_hex(16)
    if mode == "inline":
        prefix = f"{target['folder']}/{identifier}/"
        encoder = _Encoder(spec, compress, prefix)
        text = _json(encoder.encode(value))
        if len(text) <= MAX_INLINE:
            if encoder.files:
                _write_directory(folder, identifier, encoder.files)
            return {"json": text.decode("utf-8")}
    encoder = _Encoder(spec, compress, "")
    text = _json(encoder.encode(value))

    def write(file) -> None:
        file.write(text)

    if encoder.files:
        _write_directory(folder, identifier, [*encoder.files, ("value.json", write)])
        name = f"{identifier}/value.json"
    else:
        name = _write_file(folder, identifier, "json", write)
    return {"file": f"{target['folder']}/{name}"}


def _write(value: Any, node: dict, target: dict) -> dict:
    kind, mode = node["stored_as"], node["persist_mode"]
    if kind == "structured":
        return _write_structured(value, node, target)
    expected, check = {
        "frame": ("a data frame", _is_frame),
        "array": ("a numpy array", _is_array),
        "picture": ("a PIL image", _is_picture),
    }[kind]
    if not check(value):
        raise Unstorable(f"the result is not {expected}")
    compress = mode == "compress"
    if kind == "frame":
        extension, write = _frame(value)
    elif kind == "picture":
        extension, write = _picture(value, compress)
    else:
        _check_array(value)
        if mode == "inline" and value.nbytes <= MAX_INLINE:
            buffer = io.BytesIO()
            _array(value, None, False)[1](buffer)
            return {"npy": base64.b64encode(buffer.getvalue()).decode("ascii")}
        extension, write = _array(value, node["image"], compress)
    folder = Path(target["data"]) / target["folder"]
    name = _write_file(folder, secrets.token_hex(16), extension, write)
    return {"file": f"{target['folder']}/{name}"}


def write(value: Any, node: dict, target: dict) -> dict:
    """Writes the result of a node, of which ``node`` says what it is stored as
    (``stored_as``), how (``persist_mode``) and its ``@image``, if it has one; with
    ``target``, the data storage and the folder in it. Returns what the database
    is to keep, or why there is nothing (see ``Written`` in
    ``plexure-core/src/protocol.rs``)."""
    try:
        return _write(value, node, target)
    except Unstorable as error:
        return {"error": str(error)}
    except ImportError as error:
        return {"error": f"it needs {error.name}, which is not installed"}
    except BaseException as error:
        message = f"{type(error).__name__}: {error}"
        return {"error": message.encode("utf-8", "backslashreplace").decode()}


def _inside(base: Path | None, name: str) -> Path:
    """The file ``name`` below ``base``."""
    path = Path(name)
    if base is None or path.is_absolute() or ".." in path.parts:
        raise ValueError(f"`{name}` is not a file of the data storage")
    return base / path


def _read_npy(source) -> Any:
    import numpy

    return numpy.load(source, allow_pickle=False)


def _read_array(path: Path) -> Any:
    if path.suffix == ".npy":
        return _read_npy(path)
    if path.suffix == ".npz":
        with _read_npy(path) as archive:
            return archive["result"]
    import numpy
    import tifffile

    with tifffile.TiffFile(path) as file:
        about = file.shaped_metadata[0]["plexure"]  # pyright: ignore[reportOptionalSubscript]
        data = file.asarray()
    shape, order = about["shape"], about["order"]
    data = data.reshape([shape[axis] for axis in order])
    data = data.transpose([order.index(axis) for axis in range(len(order))])
    return numpy.array(data, dtype=numpy.dtype(about["dtype"]), order="C")


def _read_frame(path: Path, library: str = _frames.POLARS) -> Any:
    # From memory: a path would be taken as a pattern.
    return _frames.read_parquet(path.read_bytes(), library)


def _read_picture(path: Path) -> Any:
    from PIL import Image, TiffImagePlugin

    # Not ``Image.open``, which refuses very large images.
    with TiffImagePlugin.TiffImageFile(path) as file:
        about = json.loads(file.tag_v2[DESCRIPTION])["plexure"]
        image = Image.frombytes(file.mode, file.size, file.tobytes())
    if "palette" in about:
        mode, palette = about["palette"]
        image.putpalette(base64.b64decode(palette), mode)
    if "transparency" in about:
        kind, value = about["transparency"]
        if kind == "bytes":
            value = base64.b64decode(value)
        elif kind == "tuple":
            value = tuple(value)
        image.info["transparency"] = value
    return image


def _subclass(reference: list, base: type) -> type:
    cls = _find(reference)
    if not (isinstance(cls, type) and issubclass(cls, base)):
        raise TypeError(f"{reference[1]} is not a {base.__name__} any more")
    return cls


def _decode(data: Any, base: Path | None) -> Any:
    def decode(item):
        return _decode(item, base)

    if isinstance(data, list):
        return [decode(item) for item in data]
    if not isinstance(data, dict):
        return data
    kind = data.get(TAG)
    if kind is None:
        return {key: decode(item) for key, item in data.items()}
    if kind in ("array", "frame", "picture"):
        reader = {"array": _read_array, "frame": _read_frame, "picture": _read_picture}
        return reader[kind](_inside(base, data["file"]))
    if kind == "model":
        model = _model_class()
        if model is None:
            raise LookupError("pydantic is not imported")
        cls = _subclass(data["class"], model)
        if set(data["fields"]) != set(cls.model_fields):
            raise TypeError(f"the fields of {cls.__name__} changed")
        values = data["fields"] | data["extra"]
        # Not validated again: it is the value the node returned.
        return cls.model_construct(
            set(data["set"]), **{name: decode(item) for name, item in values.items()}
        )
    value = data["v"]
    if kind == "int":
        return int(value)
    if kind == "float":
        return float(value)
    if kind == "bytes":
        return base64.b64decode(value)
    if kind == "tuple":
        return tuple(decode(item) for item in value)
    if kind == "dict":
        return {decode(key): decode(item) for key, item in value}
    if kind == "enum":
        return _subclass(data["class"], enum.Enum)(decode(value))
    if kind == "named":
        return _subclass(data["class"], tuple)._make(decode(item) for item in value)
    if kind == "scalar":
        return _read_npy(io.BytesIO(base64.b64decode(value)))[()]
    raise ValueError(f"unknown kind of value: {kind}")


def read(stored: dict, node: dict, data: str | None) -> Any:
    """What :func:`write` returned ``stored`` for; ``data`` is the data
    storage."""
    base = None if data is None else Path(data)
    if "npy" in stored:
        return _read_npy(io.BytesIO(base64.b64decode(stored["npy"])))
    if "json" in stored:
        return _decode(json.loads(stored["json"]), base)
    path = _inside(base, stored["file"])
    kind = node["stored_as"]
    if kind == "frame":
        return _read_frame(path, node.get("library", _frames.POLARS))
    if kind == "array":
        return _read_array(path)
    if kind == "picture":
        return _read_picture(path)
    return _decode(json.loads(path.read_bytes()), path.parent)

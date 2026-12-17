"""How results are sent from a worker to another process, as inputs of nodes: to a
browser for browser nodes, or to another named worker.

Only the types below can be sent; they are rebuilt from the classes the browser has
itself, after importing the same files. The encoding is JSON: ``None``, booleans,
strings, ``int``, ``float`` and lists as themselves, everything else as an object
``{"t": kind, ...}``. Shared values are sent once per use, so aliasing is lost.
"""

import base64
import enum
import importlib
import io
import json
import sys
from pathlib import Path, PurePath
from typing import Any

from plexure import _frames

# The most bytes one result may encode to.
MAX_BYTES = 256 * 1024 * 1024


class _Encoder:
    def __init__(self) -> None:
        self.size = 0

    def add(self, size: int) -> None:
        self.size += size
        if self.size > MAX_BYTES:
            raise ValueError(
                f"the value is too large to send to another process (over "
                f"{MAX_BYTES >> 20} MiB)"
            )

    def blob(self, data: bytes) -> str:
        self.add(len(data) * 4 // 3)
        return base64.b64encode(data).decode("ascii")

    def many(self, values) -> list:
        return [self.encode(value) for value in values]

    def encode(self, value: Any) -> Any:
        cls = type(value)
        if value is None or cls in (bool, int, float):
            self.add(8)
            return value
        if cls is str:
            self.add(len(value))
            return value
        if cls is list:
            return self.many(value)
        if cls is tuple:
            return {"t": "tuple", "v": self.many(value)}
        if cls is dict:
            return {"t": "dict", "v": [self.many(item) for item in value.items()]}
        if cls is bytes:
            return {"t": "bytes", "v": self.blob(value)}
        # The browser makes one of its own kind, whatever kind the server's is.
        if isinstance(value, PurePath):
            text = str(value)
            self.add(len(text))
            return {"t": "path", "v": text}
        if isinstance(value, enum.Enum):
            return {"t": "enum", "cls": _reference(cls), "v": self.encode(value.value)}
        if isinstance(value, tuple) and hasattr(cls, "_fields"):
            return {"t": "named", "cls": _reference(cls), "v": self.many(value)}
        for kind in (self.model, self.numpy, self.polars, self.other_frame, self.pil):
            encoded = kind(value)
            if encoded is not None:
                return encoded
        name = cls.__qualname__
        if cls.__module__ != "builtins":
            name = f"{cls.__module__}.{name}"
        raise TypeError(f"values of type {name} cannot be sent to another process")

    # Like in the worker, these libraries are optional: without them having been
    # imported there are no values of them.

    def model(self, value: Any) -> dict | None:
        pydantic = sys.modules.get("pydantic")
        if pydantic is None or not isinstance(value, pydantic.BaseModel):
            return None
        fields = dict(value.__dict__)
        fields.update(value.model_extra or {})
        return {
            "t": "model",
            "cls": _reference(type(value)),
            "v": {name: self.encode(field) for name, field in fields.items()},
            "set": sorted(value.model_fields_set),
        }

    def numpy(self, value: Any) -> dict | None:
        numpy = sys.modules.get("numpy")
        if numpy is None:
            return None
        scalar = isinstance(value, numpy.generic)
        # Not subclasses, such as masked arrays, which would silently lose data.
        if not scalar and type(value) is not numpy.ndarray:
            return None
        array = numpy.asarray(value)
        if array.dtype.hasobject:
            raise TypeError("an array of objects cannot be sent to another process")
        self.add(array.nbytes * 4 // 3)
        buffer = io.BytesIO()
        numpy.save(buffer, array, allow_pickle=False)
        data = base64.b64encode(buffer.getvalue()).decode("ascii")
        return {"t": "scalar" if scalar else "array", "v": data}

    def polars(self, value: Any) -> dict | None:
        polars = sys.modules.get("polars")
        if polars is None or not isinstance(value, polars.DataFrame):
            return None
        buffer = io.BytesIO()
        # The oldest layout, which the older Polars of Pyodide reads too.
        value.write_ipc(buffer, compat_level=polars.CompatLevel.oldest())
        return {"t": "frame", "v": self.blob(buffer.getvalue())}

    def other_frame(self, value: Any) -> dict | None:
        library = _frames.library_of(value)
        if library is None or library == _frames.POLARS:
            return None
        data = self.blob(_frames.to_ipc(value, library))
        return {"t": "frame", "library": library, "v": data}

    def pil(self, value: Any) -> dict | None:
        image = sys.modules.get("PIL.Image")
        if image is None or not isinstance(value, image.Image):
            return None
        encoded = {
            "t": "image",
            "mode": value.mode,
            "size": list(value.size),
            "v": self.blob(value.tobytes()),
        }
        if value.mode in ("P", "PA"):
            encoded["palette_mode"] = value.palette.mode
            encoded["palette"] = self.blob(bytes(value.getpalette(value.palette.mode)))
        if "transparency" in value.info:
            encoded["transparency"] = self.encode(value.info["transparency"])
        return encoded


def _reference(cls: type) -> list:
    if "<locals>" in cls.__qualname__:
        raise TypeError(
            f"a {cls.__qualname__} cannot be sent to another process: define its class "
            "at the top level of a module"
        )
    return [cls.__module__, cls.__qualname__]


def _class(reference: list) -> Any:
    module, name = reference
    found = sys.modules.get(module) or importlib.import_module(module)
    for part in name.split("."):
        found = getattr(found, part)
    return found


def encode(value: Any) -> str:
    """``value`` as text; fails for what cannot be sent."""
    try:
        return json.dumps(_Encoder().encode(value))
    except RecursionError:
        raise ValueError(
            "the value is nested too deeply (or contains itself) to be sent to "
            "another process"
        ) from None


def decode(data: str) -> Any:
    """What :func:`encode` encoded."""
    return _decode(json.loads(data))


def _decode(data: Any) -> Any:
    if isinstance(data, list):
        return [_decode(item) for item in data]
    if not isinstance(data, dict):
        return data
    kind, value = data["t"], data["v"]
    if kind == "tuple":
        return tuple(_decode(item) for item in value)
    if kind == "dict":
        return {_decode(key): _decode(item) for key, item in value}
    if kind == "bytes":
        return base64.b64decode(value)
    if kind == "path":
        return Path(value)
    if kind == "enum":
        return _class(data["cls"])(_decode(value))
    if kind == "named":
        return _class(data["cls"])._make(_decode(item) for item in value)
    if kind == "model":
        fields = {name: _decode(field) for name, field in value.items()}
        # Not validated again: it is the value the node returned.
        return _class(data["cls"]).model_construct(set(data["set"]), **fields)
    if kind in ("array", "scalar"):
        import numpy

        array = numpy.load(io.BytesIO(base64.b64decode(value)), allow_pickle=False)
        return array[()] if kind == "scalar" else array
    if kind == "frame":
        if "library" in data:
            return _frames.from_ipc(base64.b64decode(value), data["library"])
        import polars

        return polars.read_ipc(io.BytesIO(base64.b64decode(value)))
    if kind == "image":
        from PIL import Image

        image = Image.frombytes(data["mode"], data["size"], base64.b64decode(value))
        if "palette" in data:
            palette = base64.b64decode(data["palette"])
            image.putpalette(palette, data["palette_mode"])
        if "transparency" in data:
            image.info["transparency"] = _decode(data["transparency"])
        return image
    raise ValueError(f"unknown kind of value: {kind}")

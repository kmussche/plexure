"""What tells the result of a node tracked by value (``tracked_by="value"``) apart from
others: a digest of exactly what it holds, for all that ``persist`` can store.

Two results of the same digest are the same. The other way round a value may have
another digest where it is only laid out differently, which costs a run more: so
nothing is rounded, and the order of the keys of a dict counts, as it does to a
function going over them. A result read back from the database has the digest it had
when it was computed.
"""

import hashlib
import io
import json
from pathlib import PurePath
from typing import Any

from plexure import _frames, _store


class _Hashing(io.RawIOBase):
    """A file of which only the digest is kept."""

    def __init__(self) -> None:
        self.hash = hashlib.blake2b(digest_size=16)
        self.size = 0

    def writable(self) -> bool:
        return True

    def write(self, data: Any) -> int:
        data = memoryview(data).cast("B")
        self.hash.update(data)
        self.size += len(data)
        return len(data)

    def tell(self) -> int:
        return self.size


def _frame(value: Any) -> list:
    library = _frames.library_of(value)
    if library == _frames.POLARS:
        # Which is written in as many parts as it has.
        value = value.rechunk()
    # As it would be stored, which leaves out what is no part of its contents, such as
    # what is under a missing value.
    _, write = _store._frame(value)
    file = _Hashing()
    write(file)
    return [library, file.hash.hexdigest()]


def _array(value: Any) -> list:
    _store._check_array(value)
    numpy: Any = _store._numpy()
    digest = hashlib.blake2b(digest_size=16)
    if value.size > 0:
        # Row by row, however it is laid out in memory.
        flat = numpy.ascontiguousarray(value).reshape(-1)
        digest.update(memoryview(flat.view(numpy.uint8)))
    dtype = numpy.lib.format.dtype_to_descr(value.dtype)
    return [repr(dtype), list(value.shape), digest.hexdigest()]


def _picture(value: Any) -> list:
    image, about = _store._plain_picture(value)
    digest = hashlib.blake2b(image.tobytes(), digest_size=16)
    return [value.mode, list(value.size), about, digest.hexdigest()]


class _Encoder(_store._Encoder):
    """What is stored as files is told by its digest."""

    def array(self, value: Any) -> dict:
        return {_store.TAG: "array", "v": _array(value)}

    def frame(self, value: Any) -> dict:
        return {_store.TAG: "frame", "v": _frame(value)}

    def picture(self, value: Any) -> dict:
        return {_store.TAG: "picture", "v": _picture(value)}


def digest(value: Any) -> dict:
    """The digest of ``value``, or why it has none (see ``Digest`` in
    ``plexure-core/src/protocol.rs``)."""
    try:
        # A data frame by itself may be of any library.
        if _store._is_frame(value):
            encoded: Any = {_store.TAG: "frame", "v": _frame(value)}
        elif isinstance(value, PurePath):
            encoded = {_store.TAG: "path", "v": str(value)}
        else:
            encoded = _Encoder(None, False, "").encode(value)
        # In ASCII, so that there is a text for every ``str``.
        text = json.dumps(encoded, allow_nan=False).encode("ascii")
        return {"of": hashlib.blake2b(text, digest_size=16).hexdigest()}
    except _store.Unstorable as error:
        return {"none": str(error)}
    except Exception as error:
        message = f"{type(error).__name__}: {error}"
        return {"none": message.encode("utf-8", "backslashreplace").decode()}

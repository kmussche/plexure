"""The metadata of a GStreamer buffer, as text (a spike).

The Python bindings cannot list the metadata of a buffer (``Gst.Buffer.foreach_meta``
crashes the interpreter), so this goes through the C library, whose structures
below are part of its public ABI. It must be called while the buffer is alive.
"""

import ctypes as C

NONE = 2**64 - 1


class _Meta(C.Structure):
    _fields_ = [("flags", C.c_int), ("info", C.POINTER(C.c_size_t))]


class _VideoMeta(C.Structure):
    _fields_ = [
        ("meta", _Meta),
        ("buffer", C.c_void_p),
        ("flags", C.c_int),
        ("format", C.c_int),
        ("id", C.c_int),
        ("width", C.c_uint),
        ("height", C.c_uint),
        ("n_planes", C.c_uint),
        ("offset", C.c_size_t * 4),
        ("stride", C.c_int * 4),
    ]


class _Crop(C.Structure):
    _fields_ = [
        ("meta", _Meta),
        ("x", C.c_uint),
        ("y", C.c_uint),
        ("width", C.c_uint),
        ("height", C.c_uint),
    ]


class _Region(C.Structure):
    _fields_ = [
        ("meta", _Meta),
        ("roi_type", C.c_uint32),
        ("id", C.c_int),
        ("parent_id", C.c_int),
        ("x", C.c_uint),
        ("y", C.c_uint),
        ("w", C.c_uint),
        ("h", C.c_uint),
        ("params", C.c_void_p),
    ]


class _List(C.Structure):
    _fields_ = [("data", C.c_void_p), ("next", C.c_void_p), ("prev", C.c_void_p)]


class _Reference(C.Structure):
    _fields_ = [
        ("meta", _Meta),
        ("reference", C.c_void_p),
        ("timestamp", C.c_uint64),
        ("duration", C.c_uint64),
    ]


class _TimeCode(C.Structure):
    _fields_ = [
        ("meta", _Meta),
        ("fps_n", C.c_uint),
        ("fps_d", C.c_uint),
        ("flags", C.c_int),
        ("latest_daily_jam", C.c_void_p),
        ("hours", C.c_uint),
        ("minutes", C.c_uint),
        ("seconds", C.c_uint),
        ("frames", C.c_uint),
        ("field_count", C.c_uint),
    ]


class _Custom(C.Structure):
    _fields_ = [("meta", _Meta), ("structure", C.c_void_p)]


def _function(library: C.CDLL, name: str, result, *arguments):
    function = getattr(library, name)
    function.restype = result
    function.argtypes = list(arguments)
    return function


class _Library:
    def __init__(self) -> None:
        # Loaded already, as GStreamer is in use.
        gst = C.CDLL("libgstreamer-1.0.so.0")
        gobject = C.CDLL("libgobject-2.0.so.0")
        glib = C.CDLL("libglib-2.0.so.0")
        pointer = C.c_void_p
        self.iterate = _function(
            gst,
            "gst_buffer_iterate_meta",
            C.POINTER(_Meta),
            pointer,
            C.POINTER(pointer),
        )
        self.type_name = _function(gobject, "g_type_name", C.c_char_p, C.c_size_t)
        self.quark = _function(glib, "g_quark_to_string", C.c_char_p, C.c_uint32)
        self.free = _function(glib, "g_free", None, pointer)
        self.structure = _function(gst, "gst_structure_to_string", pointer, pointer)
        self.caps = _function(gst, "gst_caps_to_string", pointer, pointer)

    def text(self, allocated: int | None) -> str:
        """The string C allocated, which is freed."""
        if not allocated:
            return ""
        try:
            return C.string_at(allocated).decode(errors="replace")
        finally:
            self.free(allocated)


_library: _Library | None = None


def time_text(nanoseconds: int) -> str:
    return "none" if nanoseconds == NONE else f"{nanoseconds / 1e9:.6f} s"


def _fields(library: _Library, name: str, address: int) -> list[tuple[str, str]]:
    """What is in the metadata of type ``name``, if it is one known here."""
    if name == "GstVideoMeta":
        m = _VideoMeta.from_address(address)
        planes = range(min(m.n_planes, 4))
        return [
            ("size", f"{m.width} × {m.height}"),
            ("planes", str(m.n_planes)),
            ("offsets", ", ".join(str(m.offset[i]) for i in planes)),
            ("strides", ", ".join(str(m.stride[i]) for i in planes)),
            ("id", str(m.id)),
        ]
    if name == "GstVideoCropMeta":
        m = _Crop.from_address(address)
        return [("x, y", f"{m.x}, {m.y}"), ("size", f"{m.width} × {m.height}")]
    if name == "GstVideoRegionOfInterestMeta":
        m = _Region.from_address(address)
        found = [
            ("type", (library.quark(m.roi_type) or b"").decode(errors="replace")),
            ("x, y", f"{m.x}, {m.y}"),
            ("size", f"{m.w} × {m.h}"),
            ("id", str(m.id)),
            ("parent id", str(m.parent_id)),
        ]
        node = m.params
        # A bound, in case this is not the list expected.
        for _ in range(100):
            if not node:
                break
            entry = _List.from_address(node)
            found.append(("parameters", library.text(library.structure(entry.data))))
            node = entry.next
        return found
    if name == "GstReferenceTimestampMeta":
        m = _Reference.from_address(address)
        return [
            ("reference", library.text(library.caps(m.reference))),
            ("timestamp", time_text(m.timestamp)),
            ("duration", time_text(m.duration)),
        ]
    if name == "GstVideoTimeCodeMeta":
        m = _TimeCode.from_address(address)
        code = f"{m.hours:02}:{m.minutes:02}:{m.seconds:02}:{m.frames:02}"
        return [("time code", code), ("rate", f"{m.fps_n}/{m.fps_d}")]
    return []


def metas(buffer) -> list[dict]:
    """A section per piece of metadata of ``buffer``."""
    global _library
    if _library is None:
        _library = _Library()
    library = _library
    # The address of the GstBuffer, which PyGObject hashes it by.
    address = hash(buffer)
    state = C.c_void_p()
    found = []
    while meta := library.iterate(address, C.byref(state)):
        info = meta.contents.info
        api = (library.type_name(info[0]) or b"?").decode(errors="replace")
        name = (library.type_name(info[1]) or b"?").decode(errors="replace")
        at = C.addressof(meta.contents)
        if api == f"{name}-api":
            # Registered by name by a script or plugin, with a structure.
            custom = _Custom.from_address(at)
            fields = [("fields", library.text(library.structure(custom.structure)))]
        else:
            fields = _fields(library, name, at)
        found.append({"title": name, "fields": fields})
    return found

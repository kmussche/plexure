"""Looking at the buffers passing a pad of a pipeline (a spike).

A pad probe is on the pad while a UI asks about it. It does nothing with buffers
but when one is asked for: then it copies that one, if it is a picture plexure can
show, and describes its metadata. What a pipeline or a script does with the
buffers is not affected.
"""

import threading
import time
from typing import Any

from plexure.ext.gstreamer import _gstmeta
from plexure.ext.gstreamer._pipeline import _gst, _repository

# How long a question waits for a buffer, and after how long without questions the
# probe is removed.
WAIT = 0.2
IDLE = 5.0


def _flags(buffer: Any) -> str:
    Gst = _gst()
    names = []
    for name in ("LIVE", "DISCONT", "RESYNC", "CORRUPTED", "MARKER", "HEADER"):
        flag = getattr(Gst.BufferFlags, name, None)
        if flag is not None and buffer.has_flags(flag):
            names.append(name.lower())
    if buffer.has_flags(Gst.BufferFlags.GAP):
        names.append("gap")
    if buffer.has_flags(Gst.BufferFlags.DELTA_UNIT):
        names.append("delta unit")
    return ", ".join(names) or "none"


def _why_not(caps: Any) -> str | None:
    """Why buffers of these caps cannot be shown as pictures."""
    if caps is None:
        return "there are no caps"
    media = caps.get_structure(0).get_name()
    if media != "video/x-raw":
        return f"not raw video: {media}"
    features = caps.get_features(0)
    if features is None:
        return None
    for i in range(features.get_size()):
        feature = features.get_nth(i)
        if feature.startswith("memory:") and feature != "memory:SystemMemory":
            return f"it is in {feature}, which cannot be viewed yet"
    return None


def _describe(pad: Any, buffer: Any) -> list[dict]:
    """The metadata of a buffer on ``pad``, and of its stream."""
    Gst = _gst()
    Time = _gstmeta.time_text
    fields = [
        ("PTS", Time(buffer.pts)),
        ("DTS", Time(buffer.dts)),
        ("duration", Time(buffer.duration)),
    ]
    stream = []
    event = pad.get_sticky_event(Gst.EventType.SEGMENT, 0)
    if event is not None:
        segment = event.parse_segment()
        if segment.format == Gst.Format.TIME and buffer.pts != _gstmeta.NONE:
            running = segment.to_running_time(Gst.Format.TIME, buffer.pts)
            fields.append(("running time", Time(running)))
            stream.append(("segment start", Time(segment.start)))
            stream.append(("segment rate", f"{segment.rate:g}"))
    offsets = [
        "none" if n == _gstmeta.NONE else str(n)
        for n in (buffer.offset, buffer.offset_end)
    ]
    memories = []
    for i in range(buffer.n_memory()):
        memory = buffer.peek_memory(i)
        allocator = memory.allocator
        kind = allocator.mem_type if allocator is not None else "?"
        memories.append(f"{kind} ({memory.size} bytes)")
    fields += [
        ("offset", offsets[0]),
        ("offset end", offsets[1]),
        ("flags", _flags(buffer)),
        ("bytes", str(buffer.get_size())),
        ("memory", ", ".join(memories)),
    ]
    event = pad.get_sticky_event(Gst.EventType.STREAM_START, 0)
    if event is not None:
        stream.insert(0, ("stream id", event.parse_stream_start()))
    for i in range(8):
        event = pad.get_sticky_event(Gst.EventType.TAG, i)
        if event is None:
            break
        stream.append(("tags", event.parse_tag().to_string()))
    sections = [{"title": "Buffer", "fields": fields}]
    if stream:
        sections.append({"title": "Stream", "fields": stream})
    try:
        sections += _gstmeta.metas(buffer)
    except Exception as error:
        sections.append({"title": "Metadata", "fields": [("error", str(error))]})
    return sections


def _take(pad: Any, buffer: Any, caps: Any) -> dict:
    """What is kept of a buffer: its description and, to show it, a copy."""
    why = _why_not(caps)
    return {
        "buffer": buffer.copy_deep() if why is None else None,
        "pts": buffer.pts,
        "caps": caps,
        "why": why,
        "metadata": _describe(pad, buffer),
    }


def _picture(held: dict, limit: list | None) -> tuple[dict, tuple, bytes]:
    """The picture of a held buffer, no larger than ``limit``: what it is like,
    the size of the buffer's, and its values."""
    Gst = _gst()
    GstVideo = _repository("GstVideo")
    caps, buffer = held["caps"], held["buffer"]
    info = GstVideo.VideoInfo.new_from_caps(caps)
    width, height = info.width, info.height
    name = caps.get_structure(0).get_string("format")
    if name == "GRAY8":
        wanted, channels, dtype = "GRAY8", 1, "uint8"
    elif name.startswith("GRAY"):
        wanted, channels, dtype = "GRAY16_LE", 1, "uint16"
    elif info.finfo.flags & GstVideo.VideoFormatFlags.ALPHA:
        wanted, channels, dtype = "RGBA", 4, "uint8"
    else:
        wanted, channels, dtype = "RGB", 3, "uint8"
    scale = 1.0
    if limit is not None:
        scale = min(1.0, limit[0] / width, limit[1] / height)
    size = (max(1, round(width * scale)), max(1, round(height * scale)))
    if wanted != name or size != (width, height):
        out = Gst.Caps.from_string(
            f"video/x-raw,format={wanted},width={size[0]},height={size[1]},"
            f"pixel-aspect-ratio={info.par_n}/{info.par_d}"
        )
        sample = Gst.Sample.new(buffer, caps, None, None)
        converted = GstVideo.video_convert_sample(sample, out, 2 * Gst.SECOND)
        buffer = converted.get_buffer()
        info = GstVideo.VideoInfo.new_from_caps(converted.get_caps())
    meta = GstVideo.buffer_get_video_meta(buffer)
    source = meta if meta is not None else info
    offset, stride = source.offset[0], source.stride[0]
    row = size[0] * channels * (2 if dtype == "uint16" else 1)
    mapped, data = buffer.map(Gst.MapFlags.READ)
    if not mapped:
        raise RuntimeError("the memory of the buffer cannot be read")
    try:
        whole = bytes(data.data)
    finally:
        buffer.unmap(data)
    # Rows are padded to multiples of four bytes.
    values = b"".join(
        whole[offset + y * stride : offset + y * stride + row] for y in range(size[1])
    )
    if len(values) != row * size[1]:
        raise RuntimeError("the buffer is smaller than its caps say")
    picture = {
        "width": size[0],
        "height": size[1],
        "channels": channels,
        "dtype": dtype,
    }
    return picture, (width, height), values


class Tap:
    """One pad, as far as UIs look at it."""

    def __init__(self, pad: Any) -> None:
        self.pad = pad
        self.changed = threading.Condition()
        self.probe: int | None = None
        # A question waits for a buffer.
        self.wanted = False
        self.asked = 0.0
        # A buffer which came, and the one last answered with, with its number.
        self.came: dict | None = None
        self.held: dict | None = None
        self.serial = 0

    def _on_buffer(self, pad: Any, info: Any) -> Any:
        Gst = _gst()
        try:
            with self.changed:
                if not self.wanted:
                    if time.monotonic() - self.asked < IDLE:
                        return Gst.PadProbeReturn.OK
                    self.probe = None
                    return Gst.PadProbeReturn.REMOVE
                buffer = info.get_buffer()
                if buffer is None:
                    many = info.get_buffer_list()
                    buffer = many.get(0) if many is not None else None
                if buffer is not None:
                    self.came = _take(pad, buffer, pad.get_current_caps())
                    self.wanted = False
                    self.changed.notify_all()
        except Exception as error:
            print(f"plexure: cannot look at a buffer: {error}")
        return Gst.PadProbeReturn.OK

    def close(self) -> None:
        with self.changed:
            if self.probe is not None:
                self.pad.remove_probe(self.probe)
                self.probe = None
            self.came = self.held = None

    def _advance(self) -> bool:
        """Waits a moment for a buffer; whether there is a new one."""
        Gst = _gst()
        with self.changed:
            self.asked = time.monotonic()
            if self.probe is None:
                kind = Gst.PadProbeType.BUFFER | Gst.PadProbeType.BUFFER_LIST
                self.probe = self.pad.add_probe(kind, self._on_buffer)
            if self.came is None:
                self.wanted = True
                self.changed.wait_for(lambda: self.came is not None, WAIT)
            if self.came is None:
                return False
            self.held, self.came = self.came, None
            self.serial += 1
            return True

    def _last_sample(self) -> None:
        """What a sink last rendered, which it has also while paused, when
        nothing passes."""
        Gst = _gst()
        element = self.pad.get_parent_element()
        if element is None or self.pad.direction != Gst.PadDirection.SINK:
            return
        if element.find_property("last-sample") is None:
            return
        if element.get_state(0)[1] == Gst.State.PLAYING:
            return
        sample = element.get_property("last-sample")
        if sample is None:
            return
        buffer = sample.get_buffer()
        if self.held is not None and self.held["pts"] == buffer.pts:
            return
        self.held = _take(self.pad, buffer, sample.get_caps())
        self.serial += 1

    def query(self, hold: bool, limit: list | None, have: int) -> tuple[dict, bytes]:
        """The latest buffer, or with ``hold`` the one answered with before. Its
        values are left out if they are number ``have``."""
        flowing = False
        if not hold:
            flowing = self._advance()
            if not flowing:
                self._last_sample()
        held = self.held
        picture = source = form = caps = why = None
        data = b""
        metadata: list = []
        if held is not None:
            metadata, why = held["metadata"], held["why"]
            if held["caps"] is not None:
                caps = held["caps"].to_string()
                form = held["caps"].get_structure(0).get_string("format")
            if why is None:
                try:
                    picture, source, values = _picture(held, limit)
                    data = values if have != self.serial else b""
                except Exception as error:
                    why = f"cannot convert it: {error}"
        content = {
            "serial": self.serial if held is not None else 0,
            "flowing": flowing,
            "picture": picture,
            "source": list(source) if source else None,
            "format": form,
            "caps": caps,
            "metadata": metadata,
            "reason": why,
        }
        return content, data

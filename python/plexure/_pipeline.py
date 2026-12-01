"""GStreamer pipelines nodes return (a spike): describing them, changing their
state and the properties of their elements. Imports ``gi`` only once there is a
pipeline: GStreamer is optional.

Nothing here needs a GLib main loop: GStreamer streams on threads of its own, and
the bus is read when a UI asks.
"""

import importlib
import threading
import time
from collections import deque
from typing import Any

# Properties which say nothing to a user.
HIDDEN = {"parent"}
# Enough to see what led to an error: info and warnings come first.
KEPT_MESSAGES = 200


def _repository(name: str) -> Any:
    """A module of ``gi.repository``, which has no types."""
    import gi  # pyright: ignore[reportMissingImports]

    if name not in ("GObject", "GLib"):
        gi.require_version(name, "1.0")
    return importlib.import_module(f"gi.repository.{name}")


def _gst() -> Any:
    import gi  # pyright: ignore[reportMissingImports]

    gi.require_version("Gst", "1.0")
    Gst = _repository("Gst")
    if not Gst.is_initialized():
        Gst.init(None)
    return Gst


def parse(description: str) -> Any:
    """The pipeline ``description`` says, as ``gst-launch-1.0`` takes it."""
    Gst = _gst()
    # Else missing links and the like are only warned about.
    made = Gst.parse_launch_full(description, None, Gst.ParseFlags.FATAL_ERRORS)
    if isinstance(made, Gst.Pipeline):
        return made
    # A single element.
    pipeline = Gst.Pipeline()
    pipeline.add(made)
    return pipeline


def is_pipeline(value: Any) -> bool:
    cls = type(value)
    return cls.__module__.startswith("gi.") and isinstance(value, _gst().Pipeline)


def _leaves(bin_: Any, prefix: str = ""):
    """The elements which are not bins, with their paths."""
    Gst = _gst()
    # Reversed: elements are mostly listed newest first.
    for element in reversed(list(bin_.iterate_elements())):
        path = prefix + element.get_name()
        if isinstance(element, Gst.Bin):
            yield from _leaves(element, path + "/")
        else:
            yield path, element


def _peer(pad: Any) -> Any:
    """The pad of an element (not a bin) a source pad is linked to, through the
    ghost pads of bins; ``None`` if it is not."""
    Gst = _gst()
    peer = pad.get_peer()
    # A bound, in case of what is not expected here.
    for _ in range(64):
        if peer is None:
            return None
        if isinstance(peer, Gst.GhostPad):
            # Into a bin.
            peer = peer.get_target()
        elif isinstance(peer, Gst.ProxyPad):
            # The inside of a ghost pad: out of a bin.
            outside = peer.get_internal()
            peer = outside.get_peer() if outside is not None else None
        else:
            return peer
    return None


def _path_of(obj: Any, pipeline: Any) -> tuple[str | None, str | None]:
    """The path (see ``_leaves``) of the element ``obj``, an element or one of its
    pads, belongs to, and the pad's name if it is one. A bin or the pipeline
    itself has its own path, and ``None`` if it is the pipeline."""
    Gst = _gst()
    pad = None
    if isinstance(obj, Gst.Pad):
        pad = obj.get_name()
        obj = obj.get_parent()
    names = []
    # A bound, in case of what is not expected here.
    for _ in range(64):
        if obj is None or obj == pipeline:
            break
        names.append(obj.get_name())
        obj = obj.get_parent()
    else:
        return None, pad
    return "/".join(reversed(names)) or None, pad


def _error_kind(error: Any) -> tuple[str | None, int | None, str | None]:
    """The domain, code and name of the code of a ``GLib.Error`` of GStreamer."""
    Gst = _gst()
    GLib = _repository("GLib")
    # PyGObject gives the domain as text.
    kinds = {
        GLib.quark_to_string(kind.quark()): kind
        for kind in (
            Gst.CoreError,
            Gst.LibraryError,
            Gst.ResourceError,
            Gst.StreamError,
        )
    }
    kind = kinds.get(error.domain)
    name = None
    if kind is not None:
        try:
            name = kind(error.code).value_nick
        except ValueError:
            pass
    return error.domain, error.code, name


def _only(structure: Any, field: str) -> Any:
    """A copy of ``structure`` with nothing but ``field``."""
    only = structure.copy()
    for name in [only.nth_field_name(i) for i in range(only.n_fields())]:
        if name != field:
            only.remove_field(name)
    return only


def _field_text(structure: Any, field: str) -> str:
    """The value of a field of caps, as ``gst-launch-1.0`` writes it."""
    return _only(structure, field).to_string().rstrip(";").partition("=")[2].strip()


def _structure_conflicts(a: Any, b: Any) -> list[dict]:
    """What keeps two structures of caps from having anything in common."""
    Gst = _gst()
    if a.get_name() != b.get_name():
        return [
            {
                "field": "media type",
                "upstream": a.get_name(),
                "downstream": b.get_name(),
            }
        ]
    found = []
    for i in range(a.n_fields()):
        field = a.nth_field_name(i)
        if not b.has_field(field):
            continue
        # Each field by itself, to say which of them it is.
        one, other = Gst.Caps.new_empty(), Gst.Caps.new_empty()
        one.append_structure(_only(a, field))
        other.append_structure(_only(b, field))
        if one.intersect(other).is_empty():
            found.append(
                {
                    "field": field,
                    "upstream": _field_text(a, field),
                    "downstream": _field_text(b, field),
                }
            )
    return found


def _conflicts(up: Any, down: Any) -> list[dict]:
    """Of the pair of structures which come closest to fitting, the fields in
    which they differ. Empty if some pair fits (or either side is ``ANY``)."""
    if up.is_any() or down.is_any():
        return []
    best = None
    for i in range(up.get_size()):
        for j in range(down.get_size()):
            found = _structure_conflicts(up.get_structure(i), down.get_structure(j))
            # Caps features, such as the memory type, are no field.
            if not up.get_features(i).is_equal(down.get_features(j)):
                found.append(
                    {
                        "field": "memory",
                        "upstream": up.get_features(i).to_string(),
                        "downstream": down.get_features(j).to_string(),
                    }
                )
            if best is None or len(found) < len(best):
                best = found
    return best or []


def negotiation(source: Any, sink: Any) -> dict:
    """What the pad ``source`` could produce, what ``sink`` accepts, and how
    those meet: the keys ``status`` (``negotiated``, ``pending`` or
    ``incompatible``), ``upstream``, ``downstream``, ``common`` and ``conflicts``."""
    current = source.get_current_caps()
    if current is not None:
        return {"status": "negotiated", "caps": current.to_string()}
    up, down = source.query_caps(None), sink.query_caps(None)
    common = up.intersect(down)
    fits = not common.is_empty()
    return {
        "status": "pending" if fits else "incompatible",
        "upstream": up.to_string(),
        "downstream": down.to_string(),
        "common": common.to_string() if fits else None,
        "conflicts": [] if fits else _conflicts(up, down),
    }


def _presence(value: Any) -> str:
    return value.value_nick


def _pads(element: Any) -> list[dict]:
    """The pads of an element: what their template promises, what they answer
    to a query now (which follows the properties of the element and what is
    linked), and what was negotiated."""
    Gst = _gst()
    found = []
    for pad in element.iterate_pads():
        template = pad.get_pad_template()
        current = pad.get_current_caps()
        peer = pad.get_peer()
        other = peer.get_parent_element() if peer is not None else None
        found.append(
            {
                "name": pad.get_name(),
                "source": pad.direction == Gst.PadDirection.SRC,
                "template": template.name_template if template else None,
                "presence": _presence(template.presence) if template else None,
                "template_caps": template.get_caps().to_string() if template else None,
                "answers": pad.query_caps(None).to_string(),
                "current": current.to_string() if current is not None else None,
                "linked": peer is not None,
                "peer": f"{other.get_name()}.{peer.get_name()}"
                if peer is not None and other is not None
                else None,
            }
        )
    return sorted(found, key=lambda p: (p["source"], p["name"]))


def _templates(element: Any) -> list[dict]:
    """The pad templates of an element's factory, with how many pads there are
    of each: those which only come when needed (``sometimes``, ``request``) are
    not pads yet, which is why an element can lack one."""
    factory = element.get_factory()
    if factory is None:
        return []
    Gst = _gst()
    made: dict[str, int] = {}
    for pad in element.iterate_pads():
        template = pad.get_pad_template()
        if template is not None:
            made[template.name_template] = made.get(template.name_template, 0) + 1
    return [
        {
            "name": template.name_template,
            "source": template.direction == Gst.PadDirection.SRC,
            "presence": _presence(template.presence),
            "caps": template.get_caps().to_string(),
            "pads": made.get(template.name_template, 0),
        }
        for template in factory.get_static_pad_templates()
    ]


def _value_text(value: Any) -> str | None:
    Gst = _gst()
    GObject = _repository("GObject")
    if value is None:
        return None
    if isinstance(value, bool):
        return "true" if value else "false"
    if isinstance(value, GObject.GFlags):
        return "+".join(value.value_nicks) or "0"
    if isinstance(value, GObject.GEnum):
        return value.value_nick
    if isinstance(value, (Gst.Caps, Gst.Structure)):
        return value.to_string()
    if isinstance(value, GObject.Object):
        return f"<{type(value).__name__}>"
    return str(value)


def _kind(spec: Any) -> tuple[str, list[str]]:
    """How a property is entered, and its choices."""
    GObject = _repository("GObject")
    if spec.value_type == GObject.TYPE_BOOLEAN:
        return "bool", []
    if GObject.type_is_a(spec.value_type, GObject.TYPE_ENUM):
        values = getattr(spec, "enum_class", None)
        if values is not None:
            members = values.__enum_values__.values()
            return "choice", [member.value_nick for member in members]
    return "text", []


def _properties(element: Any) -> list[dict]:
    GObject = _repository("GObject")
    found = []
    for spec in element.list_properties():
        if spec.name in HIDDEN:
            continue
        value = None
        if spec.flags & GObject.ParamFlags.READABLE:
            try:
                value = _value_text(element.get_property(spec.name))
            except Exception:  # Types without a Python counterpart.
                value = None
        kind, choices = _kind(spec)
        writable = bool(spec.flags & GObject.ParamFlags.WRITABLE) and not (
            spec.flags & GObject.ParamFlags.CONSTRUCT_ONLY
        )
        # Objects and the like cannot be given as text, and elements are known by
        # their names.
        if spec.name == "name" or GObject.type_is_a(
            spec.value_type, GObject.TYPE_OBJECT
        ):
            writable = False
        found.append(
            {
                "name": spec.name,
                "ty": spec.value_type.name,
                "value": value,
                "writable": writable,
                "kind": kind,
                "choices": choices,
                "blurb": spec.blurb or "",
            }
        )
    return found


def _set(element: Any, name: str, text: str) -> None:
    """Sets a property from text, raising if that is not a value of it.
    ``Gst.util_set_object_arg`` alone would only warn on stderr."""
    GObject = _repository("GObject")
    Gst = _gst()
    spec = element.find_property(name)
    if spec is None:
        raise ValueError(f"{element.get_name()} has no property {name}")
    if name == "name" or not spec.flags & GObject.ParamFlags.WRITABLE:
        raise ValueError(f"{name} cannot be set")
    kind, choices = _kind(spec)
    invalid = ValueError(f"{text!r} is not a value of {name} ({spec.value_type.name})")
    if kind == "bool":
        if text not in ("true", "false"):
            raise invalid
    elif kind == "choice":
        if text not in choices:
            raise invalid
    elif spec.value_type in (GObject.TYPE_STRING, Gst.Caps.__gtype__):
        if (
            spec.value_type != GObject.TYPE_STRING
            and Gst.Caps.from_string(text) is None
        ):
            raise invalid
    elif hasattr(spec, "minimum") and hasattr(spec, "maximum"):
        number = float(text) if "." in text or "e" in text else int(text, 0)
        if not spec.minimum <= number <= spec.maximum:
            raise ValueError(f"{name} is between {spec.minimum} and {spec.maximum}")
    Gst.util_set_object_arg(element, name, text)


def _seconds(nanoseconds: int) -> float | None:
    """Seconds of a time of GStreamer; ``None`` for no time."""
    Gst = _gst()
    if nanoseconds == Gst.CLOCK_TIME_NONE:
        return None
    return nanoseconds / Gst.SECOND


def _lagging(pipeline: Any, target: Any) -> list[dict]:
    """The elements which have not reached ``target`` (the state the pipeline is
    changing to), and the result of asking them. A sink waiting for its first
    buffer says ``async``: it is what a state change which hangs waits for."""
    Gst = _gst()
    found = []
    for path, element in _leaves(pipeline):
        result, state, pending = element.get_state(0)
        if state == target and result == Gst.StateChangeReturn.SUCCESS:
            continue
        found.append(
            {
                "element": path,
                "state": state.value_nick,
                "pending": None
                if pending == Gst.State.VOID_PENDING
                else pending.value_nick,
                "result": result.value_nick,
            }
        )
    return found


def _latency(pipeline: Any) -> dict | None:
    """What the pipeline says to a latency query: whether it is live, and the
    least and most latency (``None``: no limit) its elements add up to."""
    Gst = _gst()
    query = Gst.Query.new_latency()
    if not pipeline.query(query):
        return None
    live, least, most = query.parse_latency()
    return {"live": live, "min": _seconds(least) or 0.0, "max": _seconds(most)}


class PipelineView:
    """One pipeline, as UIs see it."""

    def __init__(self, pipeline: Any) -> None:
        self.pipeline = pipeline
        self.messages: deque[dict] = deque(maxlen=KEPT_MESSAGES)
        self.started = time.monotonic()
        # Since when a change of state has been under way.
        self.changing_since: float | None = None
        self.lock = threading.Lock()
        self.closed = threading.Event()
        # Of the pads looked at, by element and pad.
        self.taps: dict[tuple[str, str], Any] = {}
        # Also while no UI looks: messages, such as those of ``level``, would
        # pile up on the bus.
        threading.Thread(target=self._watch_bus, daemon=True).start()

    def count(self) -> int:
        return sum(1 for _ in _leaves(self.pipeline))

    def state(self) -> str:
        """The state it is in or on its way to."""
        _, state, pending = self.pipeline.get_state(0)
        Gst = _gst()
        return (state if pending == Gst.State.VOID_PENDING else pending).value_nick

    def change(self, state: str) -> None:
        Gst = _gst()
        target = {
            "playing": Gst.State.PLAYING,
            "paused": Gst.State.PAUSED,
            "null": Gst.State.NULL,
        }[state]
        if self.pipeline.set_state(target) == Gst.StateChangeReturn.FAILURE:
            self.read_bus()
            raise RuntimeError(f"cannot change the state to {state}")

    def stop(self) -> None:
        """Frees what it holds, such as devices."""
        with self.lock:
            self.pipeline.set_state(_gst().State.NULL)

    def close(self) -> None:
        """Stops it for good."""
        self.closed.set()
        for tap in list(self.taps.values()):
            tap.close()
        self.taps.clear()
        self.stop()

    def _watch_bus(self) -> None:
        bus = self.pipeline.get_bus()
        while not self.closed.is_set():
            message = bus.timed_pop(_gst().SECOND // 4)
            if message is not None:
                self._safely_note(message)

    def tap(self, element: str, pad: str) -> Any:
        """The :class:`plexure._tap.Tap` of a pad of an element."""
        from plexure import _tap

        with self.lock:
            found = dict(_leaves(self.pipeline)).get(element)
            if found is None:
                raise LookupError(f"there is no element {element} now")
            pads = {p.get_name(): p for p in found.iterate_pads()}
            if pad not in pads:
                raise LookupError(f"{element} has no pad {pad} now")
            tap = self.taps.get((element, pad))
            # Elements such as ``decodebin`` make pads anew.
            if tap is None or tap.pad != pads[pad]:
                if tap is not None:
                    tap.close()
                tap = self.taps[element, pad] = _tap.Tap(pads[pad])
            return tap

    def read_bus(self) -> None:
        """Takes what is on the bus now."""
        bus = self.pipeline.get_bus()
        while (message := bus.pop()) is not None:
            self._safely_note(message)

    def _safely_note(self, message: Any) -> None:
        """What goes wrong in telling of a message is no reason to stop reading
        the bus, nor to lose the message."""
        try:
            self._note(message)
        except Exception as error:
            self.messages.append(
                {
                    "severity": "error",
                    "text": f"plexure could not read a message of the bus: {error}",
                    "at": time.monotonic() - self.started,
                }
            )

    def _note(self, message: Any) -> None:
        """Keeps what the bus says of how it goes: errors, warnings, information
        and the end of the stream, each with the element it comes from."""
        Gst = _gst()
        kinds = {
            Gst.MessageType.ERROR: "error",
            Gst.MessageType.WARNING: "warning",
            Gst.MessageType.INFO: "info",
            Gst.MessageType.EOS: "eos",
        }
        severity = kinds.get(message.type)
        if severity is None:
            return
        source, pad = (
            _path_of(message.src, self.pipeline)
            if message.src is not None
            else (None, None)
        )
        found = {
            "severity": severity,
            "source": source,
            "pad": pad,
            "text": "end of stream",
            "at": time.monotonic() - self.started,
        }
        if severity != "eos":
            parse = {
                "error": message.parse_error,
                "warning": message.parse_warning,
                "info": message.parse_info,
            }[severity]
            error, debug = parse()
            domain, code, name = _error_kind(error)
            found.update(
                text=error.message,
                debug=debug,
                domain=domain,
                code=code,
                kind=name,
                # What the elements say of negotiation failing: not-negotiated
                # as a flow return, or a stream error of the format.
                negotiation=name == "format" or "not-negotiated" in (debug or ""),
            )
        self.messages.append(found)

    def query(self, element: str | None, action: dict | None) -> dict:
        """Does ``action``, then says what the pipeline is like, with the
        properties of ``element``."""
        with self.lock:
            return self._query(element, action)

    def _query(self, element: str | None, action: dict | None) -> dict:
        Gst = _gst()
        refused = None
        if action is not None:
            try:
                if action["do"] == "set":
                    target = dict(_leaves(self.pipeline)).get(action["element"])
                    if target is None:
                        raise ValueError(f"there is no element {action['element']}")
                    _set(target, action["property"], action["value"])
                else:
                    if action["do"] == "play":
                        # What happened before is over.
                        self.messages.clear()
                    states = {"play": "playing", "pause": "paused", "stop": "null"}
                    self.change(states[action["do"]])
            except Exception as error:
                refused = str(error)
        self.read_bus()
        leaves = list(_leaves(self.pipeline))
        index = {leaf: i for i, (_, leaf) in enumerate(leaves)}
        elements, links = [], []
        properties = pad_infos = templates = None
        for i, (path, leaf) in enumerate(leaves):
            pads = list(leaf.iterate_pads())
            sinks = [p.get_name() for p in pads if p.direction == Gst.PadDirection.SINK]
            sources = [p for p in pads if p.direction == Gst.PadDirection.SRC]
            factory = leaf.get_factory()
            elements.append(
                {
                    "path": path,
                    "factory": factory.get_name() if factory else type(leaf).__name__,
                    "sinks": sorted(sinks),
                    "sources": sorted(p.get_name() for p in sources),
                }
            )
            for pad in sorted(sources, key=lambda p: p.get_name()):
                peer = _peer(pad)
                other = peer.get_parent_element() if peer is not None else None
                if peer is None or other not in index:
                    continue
                found = negotiation(pad, peer)
                links.append(
                    {
                        "from": i,
                        "from_pad": pad.get_name(),
                        "to": index[other],
                        "to_pad": peer.get_name(),
                        "caps": found.pop("caps", None),
                        **found,
                    }
                )
            if path == element:
                properties = _properties(leaf)
                pad_infos, templates = _pads(leaf), _templates(leaf)
        _, state, pending = self.pipeline.get_state(0)
        changing = pending != Gst.State.VOID_PENDING
        if not changing:
            self.changing_since = None
        elif self.changing_since is None:
            self.changing_since = time.monotonic()
        found_position, position = self.pipeline.query_position(Gst.Format.TIME)
        found_duration, duration = self.pipeline.query_duration(Gst.Format.TIME)
        return {
            "state": state.value_nick,
            "pending": None
            if pending == Gst.State.VOID_PENDING
            else pending.value_nick,
            "elements": elements,
            "links": links,
            "lagging": _lagging(self.pipeline, pending) if changing else [],
            "waiting": time.monotonic() - self.changing_since
            if self.changing_since is not None
            else None,
            "latency": _latency(self.pipeline)
            if state in (Gst.State.PAUSED, Gst.State.PLAYING)
            else None,
            "properties": properties,
            "pads": pad_infos,
            "templates": templates,
            "messages": list(self.messages),
            "position": position / Gst.SECOND if found_position else None,
            # Live sources say zero, or -1 for none.
            "duration": duration / Gst.SECOND
            if found_duration and duration > 0
            else None,
            "refused": refused,
        }

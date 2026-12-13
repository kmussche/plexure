"""GStreamer pipelines nodes return: describing them, changing their
state and the properties of their elements. Imports ``gi`` only once there is a
pipeline: GStreamer is optional.

Nothing here needs a GLib main loop: GStreamer streams on threads of its own, and
the bus is read when a UI asks.
"""

import difflib
import importlib
import itertools
import re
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


class DescriptionError(Exception):
    """A description which cannot be parsed, with what is wrong with it
    (``findings``, in the shape of :func:`_finding`)."""

    def __init__(self, message: str, findings: list[dict]) -> None:
        super().__init__(message)
        self.findings = findings


def _strict(description: str) -> Any:
    """The pipeline ``description`` says; raises ``GLib.Error``, with the missing
    elements as ``missing`` on it."""
    Gst = _gst()
    GLib = _repository("GLib")
    context = Gst.ParseContext.new()
    try:
        # Else missing links and the like are only warned about.
        return Gst.parse_launch_full(description, context, Gst.ParseFlags.FATAL_ERRORS)
    except GLib.Error as error:
        error.missing = context.get_missing_elements() or []
        raise


def _ranges(tokens: list[str]) -> list[tuple[int, int]]:
    """Where the elements of a description are in its tokens, as start and end
    (the ``!`` is not part of one)."""
    found, start = [], 0
    # An empty token is a link which was taken out: the elements stay apart.
    for i, token in enumerate(tokens + ["!"]):
        if token in ("!", ""):
            found.append((start, i))
            start = i + 1
    return found


def _text(tokens: list[str]) -> str:
    """The description of the tokens. A caps filter which is no longer linked to
    what came before is read as an element, ``capsfilter``."""
    words = []
    for i, token in enumerate(tokens):
        alone = i == 0 or tokens[i - 1] == ""
        if alone and token and _factory_in([token]) == "capsfilter":
            words += ["capsfilter", f"caps={token}"]
        elif token:
            words.append(token)
    return " ".join(words)


def _factory_in(tokens: list[str]) -> str:
    first = tokens[0].strip("()") if tokens else ""
    return "capsfilter" if "/" in first.split("=")[0].split(",")[0] else first


def _repaired(tokens: list[str], error: Any) -> list[str] | None:
    """The tokens without what ``error`` is about, so that the rest can be built:
    the failing link becomes none, a property or an element is left out. ``None``
    if it is not known where it is."""
    Gst = _gst()
    try:
        code = Gst.ParseError(error.code).value_nick
    except ValueError:
        return None
    ranges = _ranges(tokens)
    factories = [_factory_in(tokens[a:b]) for a, b in ranges]
    if code == "no-such-element":
        for name in error.missing:
            # Two filters in a row are read as an element named by the media type.
            for (a, b), factory in reversed(list(zip(ranges, factories, strict=True))):
                if (
                    factory == "capsfilter"
                    and name in _MEDIA
                    and tokens[a].startswith(f"{name}/")
                    and a >= 2
                    and _factory_in(tokens[a - 2 : a - 1]) == "capsfilter"
                ):
                    # The second of two filters in a row: the first one stays.
                    return tokens[:a] + tokens[b + 1 :]
                if factory == name:
                    # Its links go too: what was around it is left alone.
                    before = a - 1 if a > 0 else a
                    after = b + 1 if b < len(tokens) else b
                    middle = [""] if a > 0 and b < len(tokens) else []
                    return tokens[:before] + middle + tokens[after:]
        return None
    if code in ("no-such-property", "could-not-set-property"):
        match = re.search(r'property "(.+?)" in element "(.+?)"', error.message)
        if match is None:
            return None
        factory = re.sub(r"\d+$", "", match[2])
        for (a, b), found in zip(ranges, factories, strict=True):
            for i in range(a, b):
                if (found == factory or found == match[2]) and tokens[i].startswith(
                    match[1] + "="
                ):
                    return tokens[:i] + tokens[i + 1 :]
        return None
    if code == "link":
        link = re.match(
            r"could not link ([^\s,]+) to ([^\s,]+)(?:, ([^\s,]+) can't handle caps)?",
            error.message,
        )
        if link is None:
            return None
        one, other = link.group(1, 2)

        def is_it(i: int, word: str) -> bool:
            """Whether element ``i`` is called ``word``, by name or by GStreamer."""
            a, b = ranges[i]
            names = {
                m["name"] for t in tokens[a:b] if (m := _NAMED.match(t)) is not None
            }
            return word in names or re.sub(r"\d+$", "", word) == factories[i]

        for i in range(len(ranges) - 1):
            gap = 2 if factories[i + 1] == "capsfilter" and link[3] else 1
            if i + gap < len(ranges) and is_it(i, one) and is_it(i + gap, other):
                # Not linked, and not filtered: a filter stays out of it.
                first = ranges[i][1]
                if gap == 2:
                    return tokens[:first] + [""] + tokens[ranges[i + 1][1] + 1 :]
                return tokens[:first] + [""] + tokens[first + 1 :]
    return None


def parse(description: str) -> tuple[Any, list[dict]]:
    """The pipeline ``description`` says, as ``gst-launch-1.0`` takes it, with
    what is wrong with it. GStreamer gives up at the first error, so for those it
    can be told where it is (a link, a property, an element) the rest is built
    without it, and the pipeline has elements which are not linked: the findings
    say why. Raises :class:`DescriptionError` if nothing is left to show."""
    GLib = _repository("GLib")
    Gst = _gst()
    tokens = _TOKEN.findall(description)
    findings: list[dict] = []
    first: DescriptionError | None = None
    # Every repair takes something out, so this ends.
    for _ in range(len(tokens) + 1):
        text = _text(tokens)
        try:
            made = _strict(text)
        except GLib.Error as error:
            findings += [
                f for f in diagnose(text, error, error.missing) if f not in findings
            ]
            first = first or DescriptionError(error.message, findings)
            if (tokens := _repaired(tokens, error)) is None:
                break
            continue
        if not isinstance(made, Gst.Pipeline):
            # A single element.
            pipeline = Gst.Pipeline()
            pipeline.add(made)
            made = pipeline
        if first is not None and not any(True for _ in _leaves(made)):
            break
        return made, findings
    assert first is not None
    first.findings = findings
    raise first


def _finding(
    severity: str, message: str, hint: str | None = None, element: str | None = None
) -> dict:
    return {"severity": severity, "message": message, "hint": hint, "element": element}


def _factory_names() -> list[str]:
    Gst = _gst()
    found = Gst.Registry.get().get_feature_list(Gst.ElementFactory)
    return sorted(factory.get_name() for factory in found)


def _close(word: str, choices: list[str]) -> list[str]:
    """What ``word`` may have been meant to be."""
    # A hyphen for an underscore, or the other way round, is the most likely.
    flat = {c.replace("_", "-").lower(): c for c in choices}
    near = difflib.get_close_matches(word.replace("_", "-").lower(), list(flat), 3, 0.6)
    return [flat[n] for n in near]


_TOKEN = re.compile(r"""(?:[^\s"'!]|"(?:\\.|[^"\\])*"|'[^']*')+|!""")
_NAMED = re.compile(r"^name=(?P<q>[\"']?)(?P<name>.*)(?P=q)$")


_MEDIA = ("video", "audio", "application", "text", "image")


def _segments(description: str) -> list[tuple[str | None, str, str | None]]:
    """The elements of a description in order, as ``(name, factory, caps)``:
    ``name`` is the one it was given, if any, and ``caps`` is that of a caps
    filter such as ``video/x-raw,width=64``, which is a ``capsfilter``."""
    found: list[tuple[str | None, str, str | None]] = []
    segment: list[str] = []

    def end() -> None:
        tokens = [t.strip("()") for t in segment]
        segment.clear()
        tokens = [t for t in tokens if t and not re.fullmatch(r"[\w-]+\.[\w%-]*", t)]
        if not tokens or "=" in tokens[0].split("/")[0]:
            return
        caps = None
        factory = tokens[0]
        if "/" in tokens[0].split("=")[0].split(",")[0]:
            factory, caps = "capsfilter", tokens[0].strip("\"'")
        name = None
        for token in tokens[1:]:
            if (named := _NAMED.match(token)) is not None:
                name = named["name"]
        found.append((name, factory, caps))

    for token in _TOKEN.findall(description):
        if token == "!":
            end()
        else:
            segment.append(token)
    end()
    return found


def _factory_of(found: list, name: str) -> str:
    """The factory of an element named ``name``, which GStreamer may have named
    itself (``videotestsrc0``)."""
    for given, factory, _ in found:
        if given == name:
            return factory
    return re.sub(r"\d+$", "", name)


def _missing_element(name: str, description: str) -> dict:
    """What the registry, which ``gst-inspect-1.0`` lists too, says of a name
    which is no element."""
    Gst = _gst()
    if name in _MEDIA and f"{name}/" in description:
        return _finding(
            "error",
            f"two caps filters in a row, as in {name}/..., ! {name}/..., are read as "
            f"an element named {name!r}",
            "merge them into one filter, or put an element such as identity between them",
        )
    hints = []
    plugin = Gst.Registry.get().find_plugin(name)
    if plugin is not None:
        factories = [
            f.get_name()
            for f in Gst.Registry.get().get_feature_list_by_plugin(name)
            if isinstance(f, Gst.ElementFactory)
        ]
        hints.append(
            f"{name} is a plugin, not an element; its elements: "
            + (", ".join(sorted(factories)) or "none")
        )
    elif near := _close(name, _factory_names()):
        hints.append("did you mean " + " or ".join(near) + "?")
    if not hints:
        hints.append(
            "no installed plugin has it (see gst-inspect-1.0): it may need another "
            "plugin package, or its plugin failed to load"
        )
    return _finding("error", f"there is no element {name!r}", " ".join(hints))


def _side_caps(factory: str, caps: str | None, source: bool) -> Any:
    """What an element of a description could produce (``source``) or accept,
    by its templates, or the caps of a filter."""
    Gst = _gst()
    if caps is not None:
        return Gst.Caps.from_string(caps)
    wanted = Gst.PadDirection.SRC if source else Gst.PadDirection.SINK
    made = Gst.ElementFactory.find(factory)
    if made is None:
        return None
    combined = Gst.Caps.new_empty()
    for template in made.get_static_pad_templates():
        if template.direction == wanted:
            combined.append(template.get_caps())
    return combined


_CONVERTERS = {
    "video/x-raw": "videoconvert (for the format) or videoscale (for the size)",
    "audio/x-raw": "audioconvert (for the format) or audioresample (for the rate)",
}


def _link_finding(
    found: list, one: str, other: str, handler: str | None, filtered: str | None
) -> dict:
    """Why ``one`` cannot be linked to ``other``. With a caps filter between them
    GStreamer links them with it and says which of the two cannot handle it."""
    Gst = _gst()
    first, second = _factory_of(found, one), _factory_of(found, other)
    if filtered is not None and handler is not None:
        where = f"{handler} cannot work with the caps {filtered}"
        wanted = Gst.Caps.from_string(filtered)
        if handler == one:
            up, down = _side_caps(first, None, True), wanted
        else:
            up, down = wanted, _side_caps(second, None, False)
    else:
        where = f"{one} cannot be linked to {other}"
        # Which of the pairs it is, if the factory is used more than once: the first.
        pair = next(
            (
                (a, b)
                for a, b in itertools.pairwise(found)
                if (a[1], b[1]) == (first, second)
            ),
            None,
        )
        caps = (pair[0][2], pair[1][2]) if pair else (None, None)
        up = _side_caps(first, caps[0], True)
        down = _side_caps(second, caps[1], False)
    if up is None or down is None:
        return _finding("error", where)
    conflicts = _conflicts(up, down) if up.intersect(down).is_empty() else []
    if not conflicts:
        return _finding(
            "error", where, "their caps fit, so look at the properties around them"
        )
    fields = ", ".join(
        f"{c['field']} ({c['upstream']} against {c['downstream']})" for c in conflicts
    )
    hint = None
    media = {up.get_structure(0).get_name(), down.get_structure(0).get_name()}
    if len(media) == 1 and (converter := _CONVERTERS.get(next(iter(media)))):
        hint = f"an element in between may convert them: {converter}"
    elif len(media) == 2:
        hint = "they are not of the same media type: something has to decode or encode in between"
    return _finding("error", f"{where}: {fields} differ", hint)


def diagnose(description: str, error: Any, missing: list[str]) -> list[dict]:
    """What is wrong with a description which cannot be parsed, as findings: for
    each element that is not there what it may have been, for properties what
    they are called and what values they take, and for links where the caps
    differ. Parsing stops at the first error, so what follows it may well be
    wrong too."""
    Gst = _gst()
    try:
        code = Gst.ParseError(error.code).value_nick
    except ValueError:
        code = "syntax"
    if code == "no-such-element":
        return [_missing_element(name, description) for name in missing] or [
            _finding("error", error.message)
        ]
    found = _segments(description)
    text = error.message
    if code in ("no-such-property", "could-not-set-property"):
        match = re.search(r'property "(.+?)" in element "(.+?)"', text)
        if match:
            return [_property_finding(found, text, match[1], match[2], code)]
    elif code == "link":
        match = re.match(
            r"could not link ([^\s,]+) to ([^\s,]+)"
            r"(?:, ([^\s,]+) can't handle caps (.+))?$",
            text,
        )
        if match:
            return [_link_finding(found, *match.groups())]
    return [_finding("error", text)]


def _property_finding(
    found: list, text: str, prop: str, element: str, code: str
) -> dict:
    GObject = _repository("GObject")
    Gst = _gst()
    factory = _factory_of(found, element)
    made = Gst.ElementFactory.make(factory, None)
    if made is None:
        return _finding("error", text)
    if code == "no-such-property":
        names = [spec.name for spec in made.list_properties()]
        near = _close(prop, names)
        hint = (
            "did you mean " + " or ".join(near) + "?"
            if near
            else f"{factory} has: " + ", ".join(names)
        )
        return _finding("error", text, hint)
    spec = made.find_property(prop)
    kind, choices = _kind(spec)
    if kind == "choice":
        hint = "it takes one of " + ", ".join(choices)
    elif kind == "bool":
        hint = "it takes true or false"
    elif hasattr(spec, "minimum") and hasattr(spec, "maximum"):
        hint = f"it takes a {spec.value_type.name} between {spec.minimum} and {spec.maximum}"
    elif spec.value_type == GObject.TYPE_STRING:
        hint = "it takes text"
    else:
        hint = f"it takes a value of type {spec.value_type.name}"
    return _finding("error", text, hint)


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


def _structure_findings(leaves: list[tuple[str, Any]]) -> list[dict]:
    """What is wrong with how a pipeline is put together, which GStreamer only
    notices when it runs: pads which are always there but linked to nothing."""
    Gst = _gst()

    def adds_pads(element: Any) -> bool:
        """Whether the element makes source pads by itself, once it knows what
        it is given (``decodebin``, demuxers): what is linked to them is not
        there yet."""
        factory = element.get_factory()
        if factory is None:
            return False
        return any(
            t.direction == Gst.PadDirection.SRC
            and t.presence == Gst.PadPresence.SOMETIMES
            for t in factory.get_static_pad_templates()
        )

    def inside_dynamic(element: Any) -> bool:
        parent = element.get_parent()
        while parent is not None:
            if adds_pads(parent):
                return True
            parent = parent.get_parent()
        return False

    # Nothing says which element will feed a sink pad, if some can add pads.
    dynamic = any(
        adds_pads(element) or inside_dynamic(element) for _, element in leaves
    )
    found = []
    for path, element in leaves:
        # What a bin of that kind does inside is its own business.
        if inside_dynamic(element):
            continue
        for pad in element.iterate_pads():
            template = pad.get_pad_template()
            if template is None or template.presence != Gst.PadPresence.ALWAYS:
                continue
            if pad.get_peer() is not None:
                continue
            if dynamic and pad.direction == Gst.PadDirection.SINK:
                continue
            if pad.direction == Gst.PadDirection.SINK:
                what = "nothing feeds it, so the element has nothing to work on"
            else:
                what = "what it produces goes nowhere (not-linked)"
            found.append(
                _finding(
                    "warning",
                    f"pad {pad.get_name()} of {path} is not linked: {what}",
                    "link it, or if linking returned False look at the caps of both sides",
                    path,
                )
            )
    return found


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


def _enum_nicks(enum_class: Any) -> list[str] | None:
    """The nicks of an enumeration. What a property's ``enum_class`` is depends on
    PyGObject: a Python enum class (iterable; before 3.50 not, but with
    ``__enum_values__``), or from 3.50 on up to 3.54 the C struct
    ``GObject.EnumClass``."""
    if enum_class is None:
        return None
    if hasattr(enum_class, "g_type_class"):
        return _struct_nicks(enum_class)
    try:
        return [member.value_nick for member in enum_class]
    except TypeError:
        pass
    values = getattr(enum_class, "__enum_values__", None)
    if values is not None:
        return [member.value_nick for member in values.values()]
    return None


def _struct_nicks(enum_class: Any) -> list[str] | None:
    """The nicks of the C struct of an enumeration. Its ``values`` is a C array of
    which PyGObject gives the first entry only, so they are asked for by number."""
    GObject = _repository("GObject")
    low, high = enum_class.minimum, enum_class.maximum
    if high - low >= 1 << 16:  # Too sparse to try every number: entered as text.
        return None
    values = (GObject.enum_get_value(enum_class, n) for n in range(low, high + 1))
    return [value.value_nick for value in values if value is not None]


def _kind(spec: Any) -> tuple[str, list[str]]:
    """How a property is entered, and its choices."""
    GObject = _repository("GObject")
    if spec.value_type == GObject.TYPE_BOOLEAN:
        return "bool", []
    if GObject.type_is_a(spec.value_type, GObject.TYPE_ENUM):
        # The class of the values, which PyGObject has once it gave one, has all
        # of them, however sparse; before that there is what the spec says.
        choices = _enum_nicks(spec.value_type.pytype) or _enum_nicks(
            getattr(spec, "enum_class", None)
        )
        if choices:
            return "choice", choices
    return "text", []


def _properties(element: Any) -> list[dict]:
    GObject = _repository("GObject")
    found = []
    for spec in element.list_properties():
        if spec.name in HIDDEN:
            continue
        value = None
        try:
            if spec.flags & GObject.ParamFlags.READABLE:
                try:
                    value = _value_text(element.get_property(spec.name))
                except TypeError:  # Types without a Python counterpart.
                    value = None
            kind, choices = _kind(spec)
            writable = bool(spec.flags & GObject.ParamFlags.WRITABLE) and not (
                spec.flags & GObject.ParamFlags.CONSTRUCT_ONLY
            )
            # Objects and the like cannot be given as text, and elements are known
            # by their names.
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
        except Exception as error:  # One property must not spoil the others.
            found.append(
                {
                    "name": spec.name,
                    "ty": "",
                    "value": value,
                    "writable": False,
                    "kind": "text",
                    "choices": [],
                    "blurb": "",
                    "error": f"{type(error).__name__}: {error}",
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

    def __init__(self, pipeline: Any, findings: list[dict] | None = None) -> None:
        self.pipeline = pipeline
        # What was wrong with the description it was made from.
        self.findings = findings or []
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

    def summary(self) -> dict:
        """How it is, in a few numbers: for a list of all pipelines."""
        _, state, pending = self.pipeline.get_state(0)
        Gst = _gst()
        kinds = [m["severity"] for m in list(self.messages)]
        return {
            "state": state.value_nick,
            "pending": None
            if pending == Gst.State.VOID_PENDING
            else pending.value_nick,
            "elements": self.count(),
            "errors": kinds.count("error"),
            "warnings": kinds.count("warning"),
        }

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
        from plexure.ext.gstreamer import _tap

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
            "findings": self.findings + _structure_findings(leaves),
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

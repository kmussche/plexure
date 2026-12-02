"""GStreamer pipelines (experimental): nodes returning one, as a description or as
a ``Gst.Pipeline``. Press the pipeline button of a node, then play, and click an
element to see and change its properties. Click the caps of a link, or "View" at
a pad of an element, to see what passes there: the picture of raw video, live or
frozen, and the metadata.

Needs GStreamer and PyGObject, which come with plexure from nix.
"""

import enum

import gi

import plexure
from plexure.ext import gstreamer

gi.require_version("Gst", "1.0")
from gi.repository import (
    Gst,  # pyright: ignore[reportAttributeAccessIssue]
)

Gst.init(None)

pattern = plexure.Parameter[str](
    "pattern", choices=["smpte", "ball", "snow"], default="smpte"
)
width = plexure.Parameter[int]("width", min=16, max=1920, default=320)


@plexure.node()
@plexure.bind(pattern=pattern, width=width)
@gstreamer.pipeline()
def video(pattern: str, width: int) -> str:
    """A description, as `gst-launch-1.0` takes it. The caps of each link show
    what was negotiated, once the pipeline is paused or playing."""
    return (
        f"videotestsrc name=source pattern={pattern} is-live=true "
        f"! video/x-raw,width={width},height=240,framerate=30/1 "
        "! tee name=split "
        "split. ! queue ! videoconvert ! videoscale ! video/x-raw,width=160 "
        "! fakesink name=small sync=true "
        "split. ! queue ! videoflip name=flip method=rotate-180 "
        "! fakesink name=flipped sync=true "
        # To only look at an appsink: else it queues what nobody takes.
        "split. ! queue ! appsink name=preview max-buffers=1 drop=true sync=true"
    )


@plexure.node()
def audio(frequency: float = 440.0) -> Gst.Pipeline:
    """A `Gst.Pipeline` made in Python. `decodebin` adds its elements, and links
    them, only once it knows what it is given."""
    pipeline = Gst.Pipeline.new("audio")
    elements = [
        Gst.ElementFactory.make(factory, name)
        for factory, name in [
            ("audiotestsrc", "tone"),
            ("wavenc", "encoder"),
            ("decodebin", "decoder"),
            ("audioconvert", "converter"),
            ("level", "level"),
            ("fakesink", "sink"),
        ]
    ]
    for element in elements:
        pipeline.add(element)
    tone, encoder, decoder, converter, level, sink = elements
    tone.set_property("freq", frequency)
    tone.set_property("is-live", True)
    sink.set_property("sync", True)
    tone.link(encoder)
    encoder.link(decoder)
    converter.link(level)
    level.link(sink)
    decoder.connect(
        "pad-added", lambda _, pad: pad.link(converter.get_static_pad("sink"))
    )
    return pipeline


class Fault(enum.Enum):
    """Ways to break a pipeline."""

    NONE = "none"
    NO_ELEMENT = "no element"
    NO_PROPERTY = "no property"
    WRONG_TYPE = "wrong type"
    OUT_OF_RANGE = "out of range"
    NO_LINK = "no link"
    NO_NEGOTIATION = "no negotiation"


@plexure.node()
@gstreamer.pipeline()
def broken(fault: Fault = Fault.NONE) -> str:
    """A pipeline with the fault chosen, to see how errors are reported; with
    `NONE` it works. The first five stop the description from parsing: an element
    which does not exist, a property which does not exist, a value of the wrong type
    for a property, a value outside what a property takes, two elements which cannot
    be linked. GStreamer gives up at the first error, but the pipeline tab shows
    what is left (the elements, not linked or without what was wrong) and says what
    is wrong with it in the findings, so it can be looked at and debugged. The last
    one parses with some versions of GStreamer, and cannot negotiate, as two caps
    filters in a row do not overlap."""
    properties = {
        Fault.NO_PROPERTY: "no-such-property=1",
        Fault.WRONG_TYPE: "pattern=not-a-pattern",  # an enum
        Fault.OUT_OF_RANGE: "motion=99",  # an enum with 3 values
    }.get(fault, "")
    parts = [f"videotestsrc is-live=true {properties}".strip()]
    if fault is Fault.NO_ELEMENT:
        parts.append("no-such-element name=missing")
    if fault is Fault.NO_LINK:
        parts.append("audioconvert")
    parts.append("video/x-raw,width=320,height=240")
    if fault is Fault.NO_NEGOTIATION:
        parts.append("capsfilter caps=video/x-raw,width=640,height=480")
    parts.append("fakesink name=end sync=true")
    return " ! ".join(parts)

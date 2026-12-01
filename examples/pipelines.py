"""GStreamer pipelines (experimental): nodes returning one, as a description or as
a ``Gst.Pipeline``. Press the pipeline button of a node, then play, and click an
element to see and change its properties.

Needs GStreamer and PyGObject, which come with plexure from nix.
"""

import gi

import plexure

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
@plexure.pipeline()
def video(pattern: str, width: int) -> str:
    """A description, as `gst-launch-1.0` takes it. The caps of each link show
    what was negotiated, once the pipeline is paused or playing."""
    return (
        f"videotestsrc name=source pattern={pattern} is-live=true "
        f"! video/x-raw,width={width},height=240,framerate=30/1 "
        "! tee name=split "
        "split. ! queue ! videoconvert ! videoscale ! video/x-raw,width=160 "
        "! fakesink name=small sync=true "
        "split. ! queue ! videoflip method=rotate-180 ! fakesink name=flipped"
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

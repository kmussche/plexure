"""Nodes returning GStreamer pipelines, as the worker deals with them."""

import time

import pytest
from test_worker import Interactive, receive, require, send, start

__all__ = ["start"]

SCRIPT = """
import time

import plexure
from plexure.ext import gstreamer

@plexure.node()
@gstreamer.pipeline()
def described(buffers: int) -> str:
    return (
        f"videotestsrc name=source num-buffers={buffers} is-live=true "
        "! video/x-raw,width=64,height=48 ! fakesink name=sink sync=true"
    )

@plexure.node()
@gstreamer.pipeline()
def broken() -> str:
    return "nosuchelement ! fakesink"

import gi
gi.require_version("Gst", "1.0")
from gi.repository import Gst
Gst.init(None)

@plexure.node()
def built() -> Gst.Pipeline:
    return Gst.parse_launch("audiotestsrc ! wavenc ! decodebin ! fakesink name=end")

@plexure.node()
@gstreamer.pipeline()
def tapped(format: str, width: int) -> str:
    return (
        f"videotestsrc name=source is-live=true pattern=white "
        f"! video/x-raw,format={format},width={width},height=6,framerate=30/1 "
        "! identity name=mid ! fakesink name=sink sync=true "
    )

gi.require_version("GstVideo", "1.0")
from gi.repository import GstVideo

@plexure.node()
def annotated() -> Gst.Pipeline:
    pipeline = Gst.parse_launch(
        "appsrc name=source is-live=true format=time do-timestamp=true "
        "caps=video/x-raw,format=GRAY8,width=8,height=4,framerate=30/1 "
        "! identity name=mid ! fakesink name=sink"
    )
    Gst.Meta.register_custom_simple("MyMeta")

    def push(source, _):
        # A new one is writable, so that metadata can be added.
        buffer = Gst.Buffer.new_wrapped(bytes(32))
        for kind in ("face", "car"):
            GstVideo.buffer_add_video_region_of_interest_meta(buffer, kind, 1, 2, 3, 4)
        # Values cannot be set from Python, which gets a copy of the structure.
        buffer.add_custom_meta("MyMeta")
        time.sleep(0.03)
        source.emit("push-buffer", buffer)

    pipeline.get_by_name("source").connect("need-data", push)
    return pipeline

@plexure.node()
@gstreamer.pipeline()
def nonsense() -> str:
    return "videotestsrc ! ! fakesink"
"""


@pytest.fixture
def pipelines(start):
    require("gi")
    worker, loaded = start(SCRIPT)
    assert loaded["event"] == "loaded", loaded
    views = [node.get("view") for node in loaded["graph"]["nodes"]]
    assert views == [{"plugin": "gstreamer"}] * 6
    assert loaded["graph"]["nodes"][2]["returns"] == "Gst.Pipeline"
    return worker


def run(worker, run, node, *args):
    send(worker, op="run", run=run, node=node, args=list(args))
    answer = receive(worker)
    assert answer["event"] == "done", answer
    return answer["output"]


def ask(worker, run, element=None, action=None):
    query = {"run": run, "element": element, "action": action}
    send(worker, op="plugin", plugin="gstreamer", what="pipeline", id=7, payload=query)
    answer = receive(worker)
    assert answer["event"] == "plugin" and answer["id"] == 7, answer
    return answer["content"]


def wait_for(worker, run, condition):
    content = None
    for _ in range(200):
        content = ask(worker, run)["Ok"]
        if condition(content):
            return content
        time.sleep(0.02)
    raise AssertionError(content)


BUFFERS = {"kind": "value", "name": "buffers", "ty": "int", "text": "-1"}


def test_describes_a_pipeline_and_negotiates_when_played(pipelines):
    output = run(pipelines, 1, 0, BUFFERS)
    assert output["plugin"]["gstreamer"] == {"elements": 3}
    assert not output["mismatch"]

    content = ask(pipelines, 1)["Ok"]
    assert content["state"] == "null"
    factories = [e["factory"] for e in content["elements"]]
    assert sorted(factories) == ["capsfilter", "fakesink", "videotestsrc"]

    def linked(content):
        return {
            (factories[link["from"]], factories[link["to"]]): link["caps"]
            for link in content["links"]
        }

    assert linked(content) == {
        ("videotestsrc", "capsfilter"): None,
        ("capsfilter", "fakesink"): None,
    }

    ask(pipelines, 1, action={"do": "play"})
    content = wait_for(pipelines, 1, lambda c: c["state"] == "playing")
    assert "width=(int)64" in linked(content)["capsfilter", "fakesink"]
    assert ask(pipelines, 1, action={"do": "pause"})["Ok"]["refused"] is None
    wait_for(pipelines, 1, lambda c: c["state"] == "paused")
    ask(pipelines, 1, action={"do": "stop"})
    wait_for(pipelines, 1, lambda c: c["state"] == "null")


def test_reads_and_sets_properties(pipelines):
    run(pipelines, 1, 0, BUFFERS)

    def properties(**action):
        content = ask(pipelines, 1, "source", action or None)["Ok"]
        return content, {p["name"]: p for p in content["properties"]}

    _, found = properties()
    assert found["pattern"]["kind"] == "choice"
    assert "ball" in found["pattern"]["choices"]
    assert found["is-live"] == found["is-live"] | {"kind": "bool", "value": "true"}
    assert "parent" not in found

    def set_(name, value):
        return {"do": "set", "element": "source", "property": name, "value": value}

    content, found = properties(**set_("pattern", "ball"))
    assert content["refused"] is None
    assert found["pattern"]["value"] == "ball"
    for name, value in [("pattern", "cat"), ("num-buffers", "-2"), ("is-live", "1")]:
        content, after = properties(**set_(name, value))
        assert content["refused"], (name, value)
        assert after[name]["value"] == found[name]["value"]


def test_a_new_result_takes_over_the_state(pipelines):
    run(pipelines, 1, 0, BUFFERS)
    ask(pipelines, 1, action={"do": "play"})
    send(pipelines, op="forget", runs=[1])
    run(pipelines, 2, 0, BUFFERS)
    wait_for(pipelines, 2, lambda c: c["state"] == "playing")
    assert "Err" in ask(pipelines, 1)


def test_tells_of_the_end_of_the_stream(pipelines):
    run(pipelines, 1, 0, {**BUFFERS, "text": "3"})
    ask(pipelines, 1, action={"do": "play"})
    content = wait_for(
        pipelines, 1, lambda c: any(m["severity"] == "eos" for m in c["messages"])
    )
    eos = content["messages"][-1]
    assert (eos["text"], eos["source"]) == ("end of stream", None)


def test_an_error_while_playing_is_told(pipelines):
    run(pipelines, 1, 0, BUFFERS)

    action = {
        "do": "set",
        "element": "sink",
        "property": "state-error",
        "value": "paused-to-playing",
    }
    assert ask(pipelines, 1, action=action)["Ok"]["refused"] is None
    ask(pipelines, 1, action={"do": "play"})
    content = wait_for(
        pipelines, 1, lambda c: any(m["severity"] == "error" for m in c["messages"])
    )
    (error,) = [m for m in content["messages"] if m["severity"] == "error"]
    # It is told which element said it, and what GStreamer adds.
    assert error["source"] == "sink"
    assert error["domain"] == "gst-core-error-quark"
    assert error["kind"] == "state-change"
    assert "state-error" in error["debug"] or error["debug"]


def test_a_wrong_description_is_not_a_failure(pipelines):
    output = run(pipelines, 1, 1)
    # What is left of it can be looked at, with what was wrong.
    assert output["plugin"]["gstreamer"]["elements"] == 1
    findings = ask(pipelines, 1)["Ok"]["findings"]
    assert "nosuchelement" in findings[0]["message"]
    output = run(pipelines, 2, 5)
    assert "syntax" in output["plugin"]["gstreamer"]["error"]
    assert "elements" not in output["plugin"]["gstreamer"]


def test_a_wrong_description_leaves_nothing_to_list_or_trip_over(pipelines):
    run(pipelines, 1, 5)
    send(
        pipelines, op="plugin", plugin="gstreamer", what="pipelines", id=3, payload=None
    )
    answer = receive(pipelines)
    assert answer["content"] == {"Ok": []}, answer
    # Another pipeline looks for one of the same object among those kept.
    run(pipelines, 2, 0, BUFFERS)
    send(
        pipelines, op="plugin", plugin="gstreamer", what="pipelines", id=4, payload=None
    )
    assert len(receive(pipelines)["content"]["Ok"]) == 1


def test_follows_links_through_bins(pipelines):
    assert not run(pipelines, 1, 2)["mismatch"]
    ask(pipelines, 1, action={"do": "pause"})
    content = wait_for(pipelines, 1, lambda c: c["state"] == "paused")
    paths = [e["path"] for e in content["elements"]]
    inside = [p for p in paths if "/" in p]
    assert inside, paths
    # One chain from the source to the sink, into and out of `decodebin`.
    follows = {link["from"]: link["to"] for link in content["links"]}
    at = next(i for i, e in enumerate(content["elements"]) if not e["sinks"])
    seen = [at]
    while at in follows:
        at = follows[at]
        seen.append(at)
    assert paths[seen[-1]] == "end"
    assert len(seen) == len(paths), content


@pytest.fixture
def looking(tmp_path):
    """A worker read as bytes, as pictures follow their line."""
    require("gi")
    worker = Interactive(tmp_path, SCRIPT)
    yield worker
    worker.process.kill()
    worker.process.wait()


def run_bytes(worker, run, node, *args):
    worker.send(op="run", run=run, node=node, args=list(args), dark=False)
    answer, _ = worker.receive()
    assert answer["event"] == "done", answer


def play(worker, run, action="play"):
    query = {"run": run, "element": None, "action": {"do": action}}
    worker.send(op="plugin", plugin="gstreamer", what="pipeline", id=1, payload=query)
    answer, _ = worker.receive()
    return answer["content"]["Ok"]


def tap(worker, run, element, pad, hold=False, limit=None, have=0):
    query = {
        "run": run,
        "element": element,
        "pad": pad,
        "hold": hold,
        "limit": limit,
        "have": have,
    }
    worker.send(op="plugin", plugin="gstreamer", what="tap", id=9, payload=query)
    answer, data = worker.receive()
    assert answer["event"] == "plugin" and answer["id"] == 9, answer
    return answer["content"], data


def tapped(format, width):
    return [
        {"kind": "value", "name": "format", "ty": "str", "text": format},
        {"kind": "value", "name": "width", "ty": "int", "text": str(width)},
    ]


def until_buffer(worker, run, element, pad, **query):
    content = None
    for _ in range(50):
        content, data = tap(worker, run, element, pad, **query)
        if content["Ok"]["serial"]:
            return content["Ok"], data
    raise AssertionError(content)


def buffer_fields(content):
    sections = {s["title"]: dict(s["fields"]) for s in content["metadata"]}
    return sections["Buffer"]


@pytest.mark.parametrize("element, pad", [("mid", "src"), ("sink", "sink")])
def test_looks_at_the_buffers_of_a_pad(looking, element, pad):
    # Rows of 5 RGB pixels are padded in GStreamer.
    run_bytes(looking, 1, 3, *tapped("RGB", 5))
    content, data = tap(looking, 1, element, pad)
    assert content["Ok"]["serial"] == 0 and not data
    play(looking, 1)
    found, data = until_buffer(looking, 1, element, pad)
    assert found["picture"] == {
        "width": 5,
        "height": 6,
        "channels": 3,
        "dtype": "uint8",
    }
    assert found["source"] == [5, 6] and found["format"] == "RGB"
    assert found["flowing"] and data == b"\xff" * 90
    assert buffer_fields(found)["PTS"].endswith(" s")

    # Held: the same one again, without the values the asker has.
    again, data = tap(looking, 1, element, pad, hold=True, have=found["serial"])
    assert again["Ok"]["serial"] == found["serial"] and not data
    assert buffer_fields(again["Ok"]) == buffer_fields(found)


def test_scales_pictures_down_and_converts_them(looking):
    run_bytes(looking, 1, 3, *tapped("I420", 64))
    play(looking, 1)
    found, data = until_buffer(looking, 1, "mid", "src", limit=[16, 100])
    assert found["source"] == [64, 6] and found["format"] == "I420"
    assert (found["picture"]["width"], found["picture"]["height"]) == (16, 2)
    assert len(data) == 16 * 2 * 3
    full, data = tap(looking, 1, "mid", "src", hold=True)
    assert full["Ok"]["serial"] == found["serial"]
    assert len(data) == 64 * 6 * 3


def test_keeps_gray_values(looking):
    run_bytes(looking, 1, 3, *tapped("GRAY16_LE", 3))
    play(looking, 1)
    found, data = until_buffer(looking, 1, "mid", "src")
    assert found["picture"]["dtype"] == "uint16"
    assert found["picture"]["channels"] == 1
    assert len(data) == 3 * 6 * 2


def test_a_paused_sink_shows_what_it_has(looking):
    run_bytes(looking, 1, 0, BUFFERS)
    play(looking, 1)
    play(looking, 1)
    play(looking, 1, "pause")
    found, _ = until_buffer(looking, 1, "sink", "sink")
    assert found["picture"] and not found["flowing"]


def test_tells_the_metadata_of_buffers(looking):
    run_bytes(looking, 1, 4)
    play(looking, 1)
    found, _ = until_buffer(looking, 1, "mid", "src")
    sections = [(s["title"], dict(s["fields"])) for s in found["metadata"]]
    regions = [f for t, f in sections if t == "GstVideoRegionOfInterestMeta"]
    assert [r["type"] for r in regions] == ["face", "car"]
    assert regions[0]["x, y"] == "1, 2" and regions[0]["size"] == "3 × 4"
    custom = dict(sections)["MyMeta"]
    assert custom["fields"].startswith("MyMeta")
    assert "running time" in dict(sections)["Buffer"]
    assert dict(sections)["Stream"]["stream id"]


def test_what_is_not_raw_video_has_metadata_only(looking):
    run_bytes(looking, 1, 2)
    play(looking, 1)
    paths = [e["path"] for e in play(looking, 1)["elements"]]
    name = next(p for p in paths if p.startswith("audiotestsrc"))
    found, data = until_buffer(looking, 1, name, "src")
    assert found["picture"] is None and not data
    assert found["reason"] == "not raw video: audio/x-raw"
    assert buffer_fields(found)["bytes"]
    content, _ = tap(looking, 1, name, "nopad")
    assert "no pad" in content["Err"]


def test_a_probe_goes_when_nobody_asks(monkeypatch):
    require("gi")
    from plexure.ext.gstreamer import _pipeline, _tap

    monkeypatch.setattr(_tap, "IDLE", 0.2)
    view = _pipeline.PipelineView(
        *_pipeline.parse(
            "videotestsrc is-live=true ! video/x-raw,width=8,height=8 "
            "! fakesink name=sink sync=true"
        )
    )
    try:
        view.change("playing")
        element = view.query(None, None)["elements"][0]["path"]
        tap = view.tap(element, "src")
        content, data = tap.query(False, None, 0)
        assert content["serial"] == 1 and data
        assert tap.probe is not None
        time.sleep(0.6)
        assert tap.probe is None
        # Asked again, it is back.
        assert tap.query(False, None, 0)[0]["serial"] == 2 and tap.probe is not None
    finally:
        view.close()


NEGOTIATION = """
import gi
gi.require_version("Gst", "1.0")
from gi.repository import Gst
Gst.init(None)

import plexure
from plexure.ext import gstreamer

@plexure.node()
def refused() -> Gst.Pipeline:
    # Linked while they accept anything, which they stop doing after.
    pipeline = Gst.Pipeline.new("refused")
    names = [("videotestsrc", "source"), ("capsfilter", "first"),
             ("capsfilter", "second"), ("fakesink", "sink")]
    elements = [Gst.ElementFactory.make(factory, name) for factory, name in names]
    for element in elements:
        pipeline.add(element)
    for one, other in zip(elements, elements[1:]):
        one.link(other)
    source, first, second, sink = elements
    source.set_property("num-buffers", 3)
    first.set_property("caps", Gst.Caps.from_string("video/x-raw,format=I420"))
    second.set_property("caps", Gst.Caps.from_string("video/x-raw,format=RGBA"))
    return pipeline
"""


def test_a_failure_of_negotiation_is_told_with_its_element(start):
    require("gi")
    worker, loaded = start(NEGOTIATION)
    assert loaded["event"] == "loaded", loaded
    output = run(worker, 1, 0)
    assert output["plugin"]["gstreamer"] == {"elements": 4}, output
    ask(worker, 1, action={"do": "play"})
    content = wait_for(
        worker, 1, lambda c: any(m["severity"] == "error" for m in c["messages"])
    )
    error = next(m for m in content["messages"] if m["severity"] == "error")
    assert error["negotiation"] is True
    assert error["source"] in {"source", "first", "second"}


def test_links_which_cannot_be_negotiated_say_where_pads_differ(start):
    require("gi")
    worker, _ = start(NEGOTIATION)
    run(worker, 1, 0)
    content = ask(worker, 1)["Ok"]
    paths = [e["path"] for e in content["elements"]]
    links = {(paths[l["from"]], paths[l["to"]]): l for l in content["links"]}
    # Where the caps are at odds, with the fields in which they are.
    middle = links["first", "second"]
    assert middle["status"] == "incompatible" and middle["caps"] is None
    assert middle["common"] is None
    (conflict,) = middle["conflicts"]
    assert conflict == {
        "field": "format",
        "upstream": "(string)I420",
        "downstream": "(string)RGBA",
    }
    assert "I420" in middle["upstream"] and "RGBA" in middle["downstream"]
    # What is next to it is left with nothing, which is no conflict of its own.
    for neighbour in [("source", "first"), ("second", "sink")]:
        assert links[neighbour]["status"] == "incompatible"
        assert links[neighbour]["conflicts"] == []
    assert "EMPTY" in (
        links["source", "first"]["downstream"] + links["second", "sink"]["upstream"]
    )


def test_negotiated_and_pending_links_are_told_apart(pipelines):
    run(pipelines, 1, 0, BUFFERS)
    content = ask(pipelines, 1)["Ok"]
    assert [l["status"] for l in content["links"]] == ["pending", "pending"]
    # Before playing, what the pads can do is what is told.
    assert all(l["common"] and "video/x-raw" in l["common"] for l in content["links"])
    ask(pipelines, 1, action={"do": "play"})
    content = wait_for(pipelines, 1, lambda c: c["state"] == "playing")
    assert [l["status"] for l in content["links"]] == ["negotiated", "negotiated"]
    assert all("conflicts" not in l or not l["conflicts"] for l in content["links"])


def test_pads_say_what_their_template_promises_and_what_they_answer(pipelines):
    run(pipelines, 1, 0, BUFFERS)
    content = ask(pipelines, 1, "source")["Ok"]
    (pad,) = content["pads"]
    assert (pad["name"], pad["source"], pad["presence"]) == ("src", True, "always")
    assert pad["linked"] and pad["peer"].endswith(".sink")
    assert pad["current"] is None and pad["template_caps"] == pad["answers"]
    (template,) = content["templates"]
    assert (template["name"], template["pads"]) == ("src", 1)
    # The template of a capsfilter promises anything; what it answers is the
    # caps it was told to pass.
    content = ask(pipelines, 1, "capsfilter0")["Ok"]
    sink, src = content["pads"]
    assert (sink["template_caps"], src["template_caps"]) == ("ANY", "ANY")
    assert "width=(int)64" in sink["answers"] and "width=(int)64" in src["answers"]


def test_request_and_sometimes_pads_are_told_before_they_exist(start):
    require("gi")
    worker, _ = start(
        """
import plexure
from plexure.ext import gstreamer

@plexure.node()
@gstreamer.pipeline()
def forked() -> str:
    return "videotestsrc ! tee name=t ! queue ! fakesink t. ! queue ! fakesink"

@plexure.node()
@gstreamer.pipeline()
def decoding() -> str:
    return "fakesrc ! oggdemux name=d ! fakesink"
"""
    )
    run(worker, 1, 0)
    run(worker, 2, 1)
    tee = ask(worker, 1, "t")["Ok"]
    templates = {t["name"]: t for t in tee["templates"]}
    assert templates["src_%u"]["presence"] == "request"
    assert templates["src_%u"]["pads"] == 2
    assert [p["name"] for p in tee["pads"] if p["source"]] == ["src_0", "src_1"]
    # `oggdemux` makes its pads only once it knows what it is given.
    decoder = ask(worker, 2, "d")["Ok"]
    templates = {t["name"]: t for t in decoder["templates"]}
    (later,) = [t for t in templates.values() if t["source"]]
    assert (later["presence"], later["pads"]) == ("sometimes", 0)


HANGING = """
import plexure
from plexure.ext import gstreamer

@plexure.node()
@gstreamer.pipeline()
def hanging() -> str:
    # Its sink waits for a first buffer, which nothing makes.
    return "appsrc name=nothing ! queue name=buffer ! fakesink name=sink sync=false"

@plexure.node()
@gstreamer.pipeline()
def live() -> str:
    return "videotestsrc name=source is-live=true ! fakesink name=sink sync=true"
"""


def test_a_change_of_state_which_hangs_says_what_it_waits_for(start):
    require("gi")
    worker, _ = start(HANGING)
    run(worker, 1, 0)
    assert ask(worker, 1)["Ok"]["lagging"] == []
    ask(worker, 1, action={"do": "pause"})
    content = wait_for(worker, 1, lambda c: (c["waiting"] or 0) > 0.3)
    assert content["pending"] == "paused"
    waited = {l["element"]: l for l in content["lagging"]}
    assert waited["sink"]["result"] == "async"
    assert "nothing" not in waited or waited["nothing"]["result"] != "success"
    # Neither state nor time moved on.
    assert content["state"] != "paused"
    ask(worker, 1, action={"do": "stop"})
    content = wait_for(worker, 1, lambda c: c["state"] == "null")
    assert content["waiting"] is None and content["lagging"] == []


def test_the_latency_of_a_live_pipeline_is_told(start):
    require("gi")
    worker, _ = start(HANGING)
    run(worker, 1, 1)
    assert ask(worker, 1)["Ok"]["latency"] is None
    ask(worker, 1, action={"do": "play"})
    content = wait_for(worker, 1, lambda c: c["state"] == "playing")
    latency = content["latency"]
    assert latency["live"] is True
    assert latency["min"] >= 0 and (
        latency["max"] is None or latency["max"] >= latency["min"]
    )


MISTAKES = """
import plexure
from plexure.ext import gstreamer

def described(text):
    return text

@plexure.node()
@gstreamer.pipeline()
def missing() -> str:
    return "videotestsrc ! x264enc ! vidoeconvert ! fakesink"

@plexure.node()
@gstreamer.pipeline()
def typo() -> str:
    return "videotestsrc name=a num_buffer=3 ! fakesink"

@plexure.node()
@gstreamer.pipeline()
def value() -> str:
    return "videotestsrc pattern=cat ! fakesink"

@plexure.node()
@gstreamer.pipeline()
def unlinkable() -> str:
    return "audiotestsrc ! video/x-raw,format=I420 ! fakesink name=sink"

@plexure.node()
@gstreamer.pipeline()
def mismatch() -> str:
    return "audiotestsrc ! videoconvert ! fakesink"

@plexure.node()
@gstreamer.pipeline()
def plugin() -> str:
    return "videotestsrc ! coreelements ! fakesink"

@plexure.node()
@gstreamer.pipeline()
def twice() -> str:
    return "videotestsrc ! video/x-raw,format=I420 ! video/x-raw,format=RGBA ! fakesink"
"""


def test_a_wrong_description_says_what_is_wrong_with_it(start):
    require("gi")
    worker, loaded = start(MISTAKES)
    assert loaded["event"] == "loaded", loaded

    def findings(node):
        output = run(worker, node, node)
        # What could be built is there to look at, with the findings.
        assert output["plugin"]["gstreamer"]["elements"] >= 1
        return ask(worker, node)["Ok"]["findings"]

    # Every element which is missing, and what may have been meant or is where.
    missing = findings(0)
    assert [f["severity"] for f in missing][:2] == ["error", "error"]
    # Not from a list of what is usually where: nothing is installed under it.
    assert (
        "x264enc" in missing[0]["message"] and "gst-plugins" not in missing[0]["hint"]
    )
    assert missing[0]["hint"].startswith("did you mean ")
    assert "videoconvert" in missing[1]["hint"]

    (typo,) = findings(1)
    assert typo["hint"] == "did you mean num-buffers?"

    (value,) = findings(2)
    assert "pattern" in value["message"] and "smpte" in value["hint"]

    unlinkable = findings(3)[0]
    assert "format" in unlinkable["message"] or "media type" in unlinkable["message"]

    mismatch = findings(4)[0]
    assert "media type" in mismatch["message"]
    assert "decode or encode" in mismatch["hint"]

    # A plugin is no element, and says which elements it has.
    plugin = findings(5)[0]
    assert "is a plugin" in plugin["hint"] and "fakesink" in plugin["hint"]

    twice = findings(6)[0]
    assert "two caps filters" in twice["message"]


def test_pads_which_are_linked_to_nothing_are_warned_of(start):
    require("gi")
    worker, _ = start(
        """
import gi
gi.require_version("Gst", "1.0")
from gi.repository import Gst
Gst.init(None)

import plexure
from plexure.ext import gstreamer

@plexure.node()
def forgotten() -> Gst.Pipeline:
    pipeline = Gst.Pipeline.new("forgotten")
    source = Gst.ElementFactory.make("videotestsrc", "source")
    convert = Gst.ElementFactory.make("videoconvert", "convert")
    sink = Gst.ElementFactory.make("fakesink", "sink")
    for element in (source, convert, sink):
        pipeline.add(element)
    source.link(convert)
    return pipeline

@plexure.node()
@gstreamer.pipeline()
def fine() -> str:
    return "videotestsrc ! tee name=t ! queue ! fakesink t. ! queue ! fakesink"

@plexure.node()
def dynamic() -> Gst.Pipeline:
    pipeline = Gst.parse_launch("audiotestsrc ! wavenc ! decodebin name=d")
    convert = Gst.ElementFactory.make("audioconvert", "convert")
    end = Gst.ElementFactory.make("fakesink", "end")
    pipeline.add(convert)
    pipeline.add(end)
    convert.link(end)
    return pipeline
"""
    )
    run(worker, 1, 0)
    run(worker, 2, 1)
    run(worker, 3, 2)
    found = ask(worker, 1)["Ok"]["findings"]
    assert sorted((f["severity"], f["element"]) for f in found) == [
        ("warning", "convert"),
        ("warning", "sink"),
    ]
    assert any("not linked" in f["message"] for f in found)
    # Pads of `tee` which are made on request are no fault.
    assert ask(worker, 2)["Ok"]["findings"] == []
    # What a `decodebin` will add, or feed, is not there yet: not a fault either.
    assert ask(worker, 3)["Ok"]["findings"] == []


def test_what_a_wrong_description_leaves_is_a_pipeline_to_look_at(start):
    require("gi")
    worker, loaded = start(MISTAKES)
    assert loaded["event"] == "loaded", loaded
    # An unlinkable link: both elements are there, not linked, and it says why.
    run(worker, 3, 3)
    answer = ask(worker, 3)["Ok"]
    assert len(answer["elements"]) == 2 and answer["links"] == []
    assert any("media type" in f["message"] for f in answer["findings"])


class _Nick:
    def __init__(self, nick):
        self.value_nick = nick


class _Spec:
    def __init__(self, enum_class, value_type):
        self.enum_class = enum_class
        self.value_type = value_type


def test_enumeration_choices_of_the_struct_older_pygobject_gives():
    gi = pytest.importorskip("gi")
    gi.require_version("Gst", "1.0")
    from gi.repository import GObject, Gst  # pyright: ignore[reportAttributeAccessIssue]

    from plexure.ext.gstreamer import _pipeline

    Gst.init(None)
    element = Gst.ElementFactory.make("videotestsrc")
    assert element is not None
    spec = element.find_property("pattern")
    # The real struct: what PyGObject 3.50 to 3.54 gives as `enum_class`, and
    # later ones only underneath the override which makes a Python class of it.
    struct = spec.enum_class
    if not hasattr(struct, "g_type_class"):
        struct = super(type(spec), spec).enum_class  # pyright: ignore[reportAttributeAccessIssue]
    assert hasattr(struct, "g_type_class")

    nicks = _pipeline._enum_nicks(struct)
    assert nicks is not None
    assert nicks[:3] == ["smpte", "snow", "black"]
    assert len(nicks) == struct.n_values
    kind = _pipeline._kind(_Spec(struct, GObject.TYPE_ENUM))
    assert kind == ("choice", nicks)
    assert kind == _pipeline._kind(spec)
    # A value was read, so the class of the values is there and is enough.
    element.get_property("pattern")
    assert _pipeline._kind(_Spec(None, spec.value_type)) == kind


def test_enumeration_choices_of_an_enum_class_which_is_not_iterable():
    gi = pytest.importorskip("gi")
    gi.require_version("GObject", "2.0")
    from gi.repository import GObject  # pyright: ignore[reportAttributeAccessIssue]

    from plexure.ext.gstreamer import _pipeline

    class Members:
        """Shaped like the classes of PyGObject before 3.50."""

        def __init__(self):
            self.__enum_values__ = {0: _Nick("x"), 1: _Nick("y")}

    kind = _pipeline._kind(_Spec(Members(), GObject.TYPE_ENUM))
    assert kind == ("choice", ["x", "y"])
    assert _pipeline._kind(_Spec(None, GObject.TYPE_ENUM)) == ("text", [])


def test_a_property_which_cannot_be_described_spoils_only_itself():
    gi = pytest.importorskip("gi")
    gi.require_version("Gst", "1.0")
    from gi.repository import Gst  # pyright: ignore[reportAttributeAccessIssue]

    from plexure.ext.gstreamer import _pipeline

    Gst.init(None)
    element = Gst.ElementFactory.make("videotestsrc", "source")
    assert element is not None
    good = {p["name"] for p in _pipeline._properties(element)}
    assert {"pattern", "is-live"} <= good
    assert all("error" not in p for p in _pipeline._properties(element))

    class Broken:
        def __init__(self, inner):
            self.inner = inner

        def list_properties(self):
            return self.inner.list_properties()

        def get_property(self, name):
            if name == "pattern":
                raise RuntimeError("cannot read")
            return self.inner.get_property(name)

    original = _pipeline._kind

    def kind(spec):
        if spec.name == "pattern":
            raise AttributeError("no choices")
        return original(spec)

    _pipeline._kind = kind
    try:
        found = {p["name"]: p for p in _pipeline._properties(Broken(element))}
    finally:
        _pipeline._kind = original
    assert found["pattern"]["error"] == "RuntimeError: cannot read"
    assert found["pattern"]["kind"] == "text" and not found["pattern"]["writable"]
    assert "error" not in found["is-live"]

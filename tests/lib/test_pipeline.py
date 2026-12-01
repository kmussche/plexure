"""Nodes returning GStreamer pipelines, as the worker deals with them."""

import time

import pytest
from test_worker import receive, require, send, start

__all__ = ["start"]

SCRIPT = """
import plexure

@plexure.node()
@plexure.pipeline()
def described(buffers: int) -> str:
    return (
        f"videotestsrc name=source num-buffers={buffers} is-live=true "
        "! video/x-raw,width=64,height=48 ! fakesink name=sink sync=true"
    )

@plexure.node()
@plexure.pipeline()
def broken() -> str:
    return "nosuchelement ! fakesink"

import gi
gi.require_version("Gst", "1.0")
from gi.repository import Gst
Gst.init(None)

@plexure.node()
def built() -> Gst.Pipeline:
    return Gst.parse_launch("audiotestsrc ! wavenc ! decodebin ! fakesink name=end")
"""


@pytest.fixture
def pipelines(start):
    require("gi")
    worker, loaded = start(SCRIPT)
    assert loaded["event"] == "loaded", loaded
    views = [node.get("view") for node in loaded["graph"]["nodes"]]
    assert views == ["pipeline"] * 3
    assert loaded["graph"]["nodes"][2]["returns"] == "Gst.Pipeline"
    return worker


def run(worker, run, node, *args):
    send(worker, op="run", run=run, node=node, args=list(args))
    answer = receive(worker)
    assert answer["event"] == "done", answer
    return answer["output"]


def ask(worker, run, element=None, action=None):
    query = {"run": run, "element": element, "action": action}
    send(worker, op="pipeline", id=7, query=query)
    answer = receive(worker)
    assert answer["event"] == "pipeline" and answer["id"] == 7, answer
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
    assert output["pipeline"] == {"elements": 3}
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
    wait_for(pipelines, 1, lambda c: "end of stream" in c["messages"])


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
    wait_for(pipelines, 1, lambda c: any("error from sink" in m for m in c["messages"]))


def test_a_wrong_description_is_not_a_failure(pipelines):
    output = run(pipelines, 1, 1)
    assert "nosuchelement" in output["pipeline_error"]
    assert "pipeline" not in output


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

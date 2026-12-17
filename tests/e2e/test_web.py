import json
import re
import socket
from datetime import datetime, timedelta
from pathlib import Path
from zoneinfo import ZoneInfo

import pytest
from conftest import serve
from playwright.sync_api import Page, expect


def open_app(page: Page, base_url: str, query: str = "?mirror") -> list[str]:
    """Opens the web UI; `query` asks it to mirror its state into `data-` attributes."""
    errors: list[str] = []
    page.on("console", lambda m: errors.append(m.text) if m.type == "error" else None)
    page.on("pageerror", lambda e: errors.append(str(e)))
    page.goto(f"{base_url}/{query}")
    expect(page.locator("canvas#plexure_canvas")).to_have_attribute(
        "data-state", "running", timeout=30_000
    )
    return errors


def test_app_starts(page: Page, base_url: str):
    errors = open_app(page, base_url)
    expect(page).to_have_title("Plexure - nodebook.py")
    expect(page.locator("canvas#plexure_canvas")).to_be_visible()
    assert errors == []


def test_state_is_only_mirrored_when_asked(page: Page, base_url: str):
    canvas = page.locator("canvas#plexure_canvas")
    errors = open_app(page, base_url, query="")
    page.wait_for_timeout(500)  # some frames
    assert canvas.get_attribute("data-nodes") is None
    open_app(page, base_url)
    expect(canvas).to_have_attribute("data-nodes", "2")
    assert errors == []


def test_unknown_asset_is_404(page: Page, base_url: str):
    response = page.request.get(f"{base_url}/nope.js")
    assert response.status == 404


def test_serves_state(page: Page, base_url: str):
    state = page.request.get(f"{base_url}/state.json").json()
    assert [n["name"] for n in state["graph"]["nodes"]] == ["compute", "answer"]


def test_graph_is_drawn_and_pannable(page: Page, base_url: str):
    errors = open_app(page, base_url)
    canvas = page.locator("canvas#plexure_canvas")
    page.wait_for_timeout(500)  # let the first frames settle
    before = canvas.screenshot()
    assert len(before) > 1000  # not a blank/empty image

    # Dragging the scene pans the graph, which changes what is drawn.
    box = canvas.bounding_box()
    x, y = box["x"] + 40, box["y"] + box["height"] * 0.7
    page.mouse.move(x, y)
    page.mouse.down()
    page.mouse.move(x + 80, y + 40, steps=5)
    page.mouse.up()
    page.wait_for_timeout(500)
    assert canvas.screenshot() != before
    assert errors == []


# --- Reloading -------------------------------------------------------------------


def nodebook(*names, extra=""):
    """Source of a nodebook.py defining one node per name."""
    nodes = "".join(
        f"\n@plexure.node()\ndef {name}() -> int:\n    return 1\n" for name in names
    )
    return f"import plexure\n{nodes}{extra}"


def canvas_of(page: Page, url: str):
    open_app(page, url)
    return page.locator("canvas#plexure_canvas")


def click(page: Page, canvas, widget: str):
    """Clicks a toolbar widget (such as "reload" or "change-reload"), found through the canvas's
    `data-<widget>-pos` attribute (the center of the widget in CSS pixels)."""
    x, y = map(float, canvas.get_attribute(f"data-{widget}-pos").split(","))
    canvas.click(position={"x": x, "y": y})


def toggle_setting(page: Page, canvas, name: str):
    """Clicks "change-ignore", "-highlight" or "-reload", or "pyodide-off", "-one" or "-two" in the session settings,
    which it opens and closes again."""
    click(page, canvas, "settings")
    expect(canvas).to_have_attribute(f"data-{name}-pos", re.compile(","))
    page.wait_for_timeout(500)  # the window settles
    click(page, canvas, name)
    click(page, canvas, "settings")
    expect(canvas).not_to_have_attribute(f"data-{name}-pos", re.compile(","))


def test_graph_is_not_reloaded_by_default(page: Page, serve_script):
    script, url = serve_script(nodebook("one"))
    canvas = canvas_of(page, url)
    expect(canvas).to_have_attribute("data-nodes", "1")
    expect(canvas).to_have_attribute("data-on-change", "ignore")

    script.write_text(nodebook("one", "two"))
    page.wait_for_timeout(1500)
    expect(canvas).to_have_attribute("data-nodes", "1")
    # The server did not reload it either.
    state = page.request.get(f"{url}/state.json").json()
    assert len(state["graph"]["nodes"]) == 1


def test_reload_button(page: Page, serve_script):
    script, url = serve_script(nodebook("one"))
    canvas = canvas_of(page, url)
    expect(canvas).to_have_attribute("data-nodes", "1")
    expect(canvas).to_have_attribute("data-reload-enabled", "true")

    script.write_text(nodebook("one", "two", "three"))
    click(page, canvas, "reload")
    expect(canvas).to_have_attribute("data-nodes", "3")


def test_watch_reloads_on_every_change(page: Page, serve_script):
    script, url = serve_script(nodebook("one"))
    canvas = canvas_of(page, url)
    expect(canvas).to_have_attribute("data-on-change", "ignore")

    toggle_setting(page, canvas, "change-reload")
    expect(canvas).to_have_attribute("data-on-change", "reload")
    # The reload button is disabled while watching.
    expect(canvas).to_have_attribute("data-reload-enabled", "false")

    script.write_text(nodebook("one", "two"))
    expect(canvas).to_have_attribute("data-nodes", "2")
    script.write_text(nodebook("one", "two", "three", "four"))
    expect(canvas).to_have_attribute("data-nodes", "4")

    # Unchecking stops watching and enables the button again.
    toggle_setting(page, canvas, "change-ignore")
    expect(canvas).to_have_attribute("data-on-change", "ignore")
    expect(canvas).to_have_attribute("data-reload-enabled", "true")
    script.write_text(nodebook("one"))
    page.wait_for_timeout(1500)
    expect(canvas).to_have_attribute("data-nodes", "4")


def test_a_change_highlights_the_reload_button(page: Page, serve_script):
    script, url = serve_script(nodebook("one"))
    canvas = canvas_of(page, url)
    toggle_setting(page, canvas, "change-highlight")
    expect(canvas).to_have_attribute("data-on-change", "highlight")
    expect(canvas).to_have_attribute("data-reload-highlighted", "false")

    script.write_text(nodebook("one", "two"))
    expect(canvas).to_have_attribute("data-reload-highlighted", "true")
    expect(canvas).to_have_attribute("data-nodes", "1")

    click(page, canvas, "reload")
    expect(canvas).to_have_attribute("data-nodes", "2")
    expect(canvas).to_have_attribute("data-reload-highlighted", "false")


def test_import_error_is_shown_with_the_python_traceback(page: Page, serve_script):
    # A script that cannot be imported at startup does not stop Plexure.
    script, url = serve_script(
        nodebook("one", extra="\nraise RuntimeError('kaboom')\n")
    )
    canvas = canvas_of(page, url)
    expect(canvas).to_have_attribute("data-nodes", "0")
    expect(canvas).to_have_attribute("data-error", re.compile("Traceback"))
    expect(canvas).to_have_attribute("data-error", re.compile("nodebook.py"))
    expect(canvas).to_have_attribute("data-error", re.compile("RuntimeError: kaboom"))

    # Fixing it and reloading brings the graph.
    script.write_text(nodebook("one", "two"))
    click(page, canvas, "reload")
    expect(canvas).to_have_attribute("data-nodes", "2")
    expect(canvas).not_to_have_attribute("data-error", re.compile("."))


def test_broken_edit_while_watching_keeps_the_graph_and_recovers(
    page: Page, serve_script
):
    script, url = serve_script(nodebook("one", "two"))
    canvas = canvas_of(page, url)
    expect(canvas).to_have_attribute("data-nodes", "2")
    toggle_setting(page, canvas, "change-reload")
    expect(canvas).to_have_attribute("data-on-change", "reload")

    script.write_text("def broken(:\n")
    expect(canvas).to_have_attribute("data-error", re.compile("SyntaxError"))
    expect(canvas).to_have_attribute("data-nodes", "2")  # previous graph stays

    script.write_text(nodebook("one", "two", "three"))
    expect(canvas).to_have_attribute("data-nodes", "3")
    expect(canvas).not_to_have_attribute("data-error", re.compile("."))


# --- Computing -------------------------------------------------------------------

MATHS = """
import time
from plexure import bind, node

@node()
def double(x: float) -> float:
    return 2 * x

@node()
@bind(v=double)
def label(v: float) -> str:
    return f"got {v}"

@node()
def slow(seconds: int) -> int:
    time.sleep(seconds)
    return seconds
"""


def expect_output(canvas, node: str, text: str, timeout: float | None = None):
    entry = f"{json.dumps(node)}:{json.dumps(text, ensure_ascii=False)}"
    expect(canvas).to_have_attribute(
        "data-outputs", re.compile(re.escape(entry)), timeout=timeout
    )


def tick(page: Page, canvas, parameter: str):
    """Has the scope set a parameter, if it does not: its field is disabled without."""
    field = re.compile(re.escape(f'"{parameter}"'))
    expect(canvas).to_have_attribute("data-inputs", field)
    button = f"set {parameter}"
    # Mirrored only while the parameter is not set.
    if button in json.loads(canvas.get_attribute("data-inputs")):
        click_at(page, canvas, "data-inputs", button)
        click_at(page, canvas, "data-choices", f"{parameter}: set a value")
        inherited = re.compile(re.escape(f'"{button}"'))
        expect(canvas).not_to_have_attribute("data-inputs", inherited)
        page.wait_for_timeout(200)  # the field is enabled on the next frame


def enter(page: Page, canvas, parameter: str, text: str):
    """Types into a parameter field, found through `data-inputs`, and presses Enter."""
    tick(page, canvas, parameter)
    x, y = json.loads(canvas.get_attribute("data-inputs"))[parameter]
    canvas.click(position={"x": x, "y": y})
    page.wait_for_timeout(200)  # egui focuses the field on the next frame
    page.keyboard.press("Control+a")
    page.keyboard.type(text, delay=20)
    page.keyboard.press("Enter")


def test_values_are_computed_live(page: Page, serve_script):
    _, url = serve_script(MATHS)
    canvas = canvas_of(page, url)
    expect_output(canvas, "double", "waiting for input")

    enter(page, canvas, "double.x", "21")
    expect_output(canvas, "double", "42.0")
    expect_output(canvas, "label", "got 42.0")

    # A long computation is underway while the UI stays usable.
    enter(page, canvas, "slow.seconds", "30")
    expect_output(canvas, "slow", "computing…")
    enter(page, canvas, "double.x", "1")
    expect_output(canvas, "label", "got 2.0")


def test_runs_start_at_the_time_of_the_browser(browser, serve_script):
    _, url = serve_script(MATHS)
    # A zone no machine running this is in by chance: 5:45 ahead of UTC.
    zone = "Asia/Kathmandu"
    context = browser.new_context(timezone_id=zone)
    try:
        page = context.new_page()
        canvas = canvas_of(page, url)
        before = datetime.now(ZoneInfo(zone))
        enter(page, canvas, "double.x", "21")
        expect_output(canvas, "double", "42.0")
        expect(canvas).to_have_attribute("data-runs", re.compile('"double"'))
        after = datetime.now(ZoneInfo(zone))
        started = json.loads(canvas.get_attribute("data-runs"))["double"]
        # Seconds are cut off, and the start is worked out from how long it ran.
        first = (before - timedelta(seconds=1)).replace(microsecond=0)
        span = int((after - first).total_seconds()) + 1
        within = {f"{first + timedelta(seconds=s):%H:%M:%S}" for s in range(span)}
        assert started in within, (started, before, after)
    finally:
        context.close()


def test_tabs_share_the_session(page: Page, serve_script):
    _, url = serve_script(MATHS)
    canvas = canvas_of(page, url)
    key = {"kind": "implicit", "node": 0, "input": 0}
    graph_version = page.request.get(f"{url}/state.json").json()["graph_version"]
    action = {"action": "set_parameter", "key": key, "text": "5"}
    page.request.post(
        f"{url}/action",
        data={"graph_version": graph_version, "client": 0, "action": action},
    )
    expect_output(canvas, "double", "10.0")


FRAME = """
import polars as pl
from plexure import node

@node()
def frame() -> pl.DataFrame:
    return pl.DataFrame({"n": pl.int_range(1_000_000, eager=True)})
"""


def test_data_frames_are_shown_as_sortable_tables(page: Page, serve_script):
    _, url = serve_script(FRAME)
    canvas = canvas_of(page, url)
    expect_output(canvas, "frame", "1000000 rows × 1 columns")

    expect(canvas).to_have_attribute("data-table-buttons", re.compile("frame"))
    x, y = json.loads(canvas.get_attribute("data-table-buttons"))["frame"]
    canvas.click(position={"x": x, "y": y})
    expect(canvas).to_have_attribute("data-tables", re.compile(r'\["0"\],\["1"\]'))

    # Sort descending: two clicks on the header.
    for first in ["0", "999999"]:
        page.wait_for_timeout(500)  # the window settles
        headers = json.loads(canvas.get_attribute("data-tables"))["frame"]["headers"]
        x, y = headers["n"]
        canvas.click(position={"x": x, "y": y})
        expect(canvas).to_have_attribute(
            "data-tables", re.compile(rf'"rows":\[\["{first}"\]')
        )
    expect(canvas).to_have_attribute(
        "data-tables", re.compile(r'\["999999"\],\["999998"\]')
    )


IMAGES = """
import numpy as np
from plexure import image, node

@node()
@image(dims="BxHxWx3")
def batch() -> np.ndarray:
    values = np.zeros((3, 3000, 4000, 3), dtype=np.uint8)
    for i in range(3):
        values[i] = [200, 10 * i, 0]
    return values
"""


def test_images_are_shown_with_exact_values_on_hover(page: Page, serve_script):
    _, url = serve_script(IMAGES)
    errors = []
    page.on("pageerror", lambda e: errors.append(str(e)))
    canvas = canvas_of(page, url)
    # A lot of data to compute on a busy machine.
    expect_output(
        canvas, "batch", "batch of 3 images · 4000 × 3000 pixels", timeout=30_000
    )

    expect(canvas).to_have_attribute("data-image-buttons", re.compile("batch"))
    x, y = json.loads(canvas.get_attribute("data-image-buttons"))["batch"]
    canvas.click(position={"x": x, "y": y})
    # Larger than a texture, so it is drawn in tiles. That much data takes a few
    # seconds, more on a busy machine.
    expect(canvas).to_have_attribute(
        "data-images", re.compile(r'"size":\[4000,3000\]'), timeout=30_000
    )
    page.wait_for_timeout(500)  # the window settles

    left, top, width, height = json.loads(canvas.get_attribute("data-images"))["batch"][
        "rect"
    ]
    page.mouse.move(left + width / 2, top + height / 2)
    expect(canvas).to_have_attribute("data-images", re.compile("R: 200   G: 0   B: 0"))
    assert errors == []


# --- Choosing files ---------------------------------------------------------------


def click_row(page: Page, canvas, path: str):
    """Clicks a row of the file browser, found through `data-files`."""
    expect(canvas).to_have_attribute("data-files", re.compile(re.escape(f'"{path}"')))
    page.wait_for_timeout(500)  # the window settles into its place
    x, y = json.loads(canvas.get_attribute("data-files"))[path]
    canvas.click(position={"x": x, "y": y})


def test_files_are_chosen_in_the_browser(page: Page, tmp_path):
    (tmp_path / "project" / "sub").mkdir(parents=True)
    (tmp_path / "project" / "top.py").write_text(nodebook("one"))
    (tmp_path / "project" / "sub" / "inner.py").write_text(nodebook("two", "three"))
    with serve("--root", tmp_path / "project") as url:
        errors = open_app(page, url)
        canvas = page.locator("canvas#plexure_canvas")
        # No file is loaded at first.
        expect(canvas).to_have_attribute("data-nodes", "0")
        assert canvas.get_attribute("data-file") is None
        expect(page).to_have_title("Plexure")

        click_row(page, canvas, "top.py")
        expect(canvas).to_have_attribute("data-file", "top.py")
        expect(canvas).to_have_attribute("data-nodes", "1")
        # The browser stays, to choose another one.
        click_row(page, canvas, "sub/")
        click_row(page, canvas, "sub/inner.py")
        expect(canvas).to_have_attribute("data-file", "sub/inner.py")
        expect(canvas).to_have_attribute("data-nodes", "2")
        expect(page).to_have_title("Plexure - inner.py")
        assert errors == []


# --- Structured results ---------------------------------------------------------


STRUCTURES = """
# numpy before polars: importing them the other way round crashes with nixpkgs.
import numpy
import polars as pl
from plexure import node

@node()
def config() -> dict:
    return {"name": "demo", "sizes": [1, 2], "frame": pl.DataFrame({"n": [7]})}
"""


def click_at(page: Page, canvas, attribute: str, *keys: str):
    """Clicks where the (nested) entry `keys` of a JSON `data-` attribute says,
    once it is there."""
    expect(canvas).to_have_attribute(
        attribute, re.compile(re.escape(json.dumps(keys[-1], ensure_ascii=False)))
    )
    page.wait_for_timeout(500)  # windows settle into their place
    value = json.loads(canvas.get_attribute(attribute))
    for key in keys:
        value = value[key]
    canvas.click(position={"x": value[0], "y": value[1]})


def test_structured_results_are_shown_as_trees(page: Page, serve_script):
    _, url = serve_script(STRUCTURES)
    errors = open_app(page, url)
    canvas = page.locator("canvas#plexure_canvas")

    click_at(page, canvas, "data-value-buttons", "config")
    items = re.compile(r"config\['sizes'\]\[1\]: 2")
    expect(canvas).to_have_attribute("data-values", items)
    rows = json.loads(canvas.get_attribute("data-values"))["config"]["rows"]
    assert rows[0] == "config['name']: 'demo'"

    # Closing a list hides its items.
    click_at(page, canvas, "data-values", "config", "toggles", "config['sizes']")
    expect(canvas).not_to_have_attribute("data-values", items)

    # A data frame inside opens like one that is a result.
    click_at(page, canvas, "data-table-buttons", "config['frame']")
    expect(canvas).to_have_attribute("data-tables", re.compile('"7"'))
    assert errors == []


# --- Choices ----------------------------------------------------------------------


CHOICES = """
import enum
from typing import Literal
from plexure import node

class Mode(enum.Flag):
    READ = enum.auto()
    WRITE = enum.auto()

@node()
def pick(case: Literal["lower", "upper"], mode: Mode) -> str:
    return f"{case} {mode.value}"
"""


def test_choices_are_made_in_dropdowns(page: Page, serve_script):
    _, url = serve_script(CHOICES)
    errors = open_app(page, url)
    canvas = page.locator("canvas#plexure_canvas")

    tick(page, canvas, "pick.case")
    click_at(page, canvas, "data-inputs", "pick.case")
    click_at(page, canvas, "data-choices", "pick.case: upper")
    tick(page, canvas, "pick.mode")
    click_at(page, canvas, "data-inputs", "pick.mode")
    click_at(page, canvas, "data-choices", "pick.mode: WRITE")
    expect(canvas).to_have_attribute("data-outputs", re.compile('"upper 2"'))
    click_at(page, canvas, "data-choices", "pick.mode: READ")
    expect(canvas).to_have_attribute("data-outputs", re.compile('"upper 3"'))
    assert errors == []


# --- Plots ------------------------------------------------------------------------


PLOT = """
import matplotlib.pyplot as plt
from plexure import node
from plexure import plot as plot_settings

@node()
@plot_settings(interactive=False)
def plot() -> plt.Figure:
    fig, axes = plt.subplots(figsize=(2, 1.5))
    axes.plot([1, 3, 2])
    return fig
"""


def test_plots_are_shown(page: Page, serve_script):
    _, url = serve_script(PLOT)
    errors = open_app(page, url)
    canvas = page.locator("canvas#plexure_canvas")

    click_at(page, canvas, "data-image-buttons", "plot")
    shown = re.compile(r'"size":\[400,300\]')
    expect(canvas).to_have_attribute("data-images", shown, timeout=30_000)

    # The SVG backend, chosen in the bar of the tab, rendered by the page.
    click_at(page, canvas, "data-plot-settings", "backend svg plot")
    # 2 × 1.5 inches at 96 pixels per inch.
    svg = re.compile(r'"size":\[192,144\],"svg":\[\d+,\d+\]')
    expect(canvas).to_have_attribute("data-images", svg, timeout=30_000)
    assert errors == []


def copied_image(page: Page) -> list[int] | None:
    """The size of the picture on the clipboard, if there is one."""
    return page.evaluate("""async () => {
        for (const item of await navigator.clipboard.read()) {
            if (item.types.includes("image/png")) {
                const bitmap = await createImageBitmap(await item.getType("image/png"));
                return [bitmap.width, bitmap.height];
            }
        }
        return null;
    }""")


def test_a_plot_is_copied_to_the_clipboard(page: Page, serve_script):
    _, url = serve_script(PLOT)
    page.context.grant_permissions(["clipboard-read", "clipboard-write"])
    errors = open_app(page, url)
    canvas = page.locator("canvas#plexure_canvas")

    click_at(page, canvas, "data-image-buttons", "plot")
    shown = re.compile(r'"size":\[400,300\]')
    expect(canvas).to_have_attribute("data-images", shown, timeout=30_000)
    click_at(page, canvas, "data-plot-settings", "copy image of plot")
    # The picture as shown: an interactive plot at the size of its tab.
    wait_copied(page, "image/png")
    size = copied_image(page)
    assert size and min(size) > 100
    assert errors == []


TABLE = """
import polars as pl
from plexure import node

@node()
def frame() -> pl.DataFrame:
    return pl.DataFrame({"n": pl.int_range(150, eager=True)})
"""


def wait_copied(page: Page, mime: str):
    """Waits until the clipboard has something of the type ``mime``."""
    found = """async mime => (await navigator.clipboard.read())
        .some(item => item.types.includes(mime))"""
    # Polled here, as in ``wait_saved``.
    for _ in range(300):
        if page.evaluate(found, mime):
            return
        page.wait_for_timeout(100)
    raise AssertionError(f"nothing of the type {mime} on the clipboard")


def copied_table(page: Page) -> dict[str, str]:
    """The text on the clipboard, by its type."""
    wait_copied(page, "text/html")
    return page.evaluate("""async () => {
        const [item] = await navigator.clipboard.read();
        const found = {};
        for (const type of item.types) {
            found[type] = await (await item.getType(type)).text();
        }
        return found;
    }""")


def test_a_table_is_copied_to_the_clipboard(page: Page, serve_script):
    _, url = serve_script(TABLE)
    page.context.grant_permissions(["clipboard-read", "clipboard-write"])
    errors = open_app(page, url)
    canvas = page.locator("canvas#plexure_canvas")

    click_at(page, canvas, "data-table-buttons", "frame")
    click_at(page, canvas, "data-plot-settings", "copy table of frame")
    # More than 100 rows ask first.
    click_at(page, canvas, "data-plot-settings", "copy the rows")
    copied = copied_table(page)
    assert copied["text/plain"].splitlines() == ["n", *map(str, range(150))]
    assert "<table>" in copied["text/html"]
    assert errors == []


# --- Keeping state ----------------------------------------------------------------


def free_port() -> int:
    """A port to serve on again later: the browser keeps state per address."""
    with socket.socket() as s:
        s.bind(("127.0.0.1", 0))
        return s.getsockname()[1]


def wait_saved(page: Page, text: str):
    """Waits until the browser has stored an entry with ``text`` in it: how long
    that takes depends on how busy the machine is."""
    stored = """text => new Promise(resolve => {
        const request = indexedDB.open("plexure");
        request.onsuccess = () => {
            const db = request.result;
            const all = db.transaction("entries").objectStore("entries").getAll();
            all.onsuccess = () => {
                db.close();
                resolve(all.result.some(value => value.includes(text)));
            };
        };
    })"""
    # Polled here: ``wait_for_function`` does not wait for what a promise says.
    for _ in range(300):
        if page.evaluate(stored, text):
            return
        page.wait_for_timeout(100)
    raise AssertionError(f"nothing stored with {text}")


STATEFUL = """
import polars as pl
from plexure import node

@node()
def frame(rows: int = 1) -> pl.DataFrame:
    return pl.DataFrame({"n": range(rows)})
"""


def test_everything_is_as_it_was_after_a_restart(page: Page, tmp_path):
    (tmp_path / "state.py").write_text(STATEFUL)
    port = free_port()
    with serve("--root", tmp_path, port=port) as url:
        canvas = canvas_of(page, url)
        click_row(page, canvas, "state.py")
        enter(page, canvas, "frame.rows", "3")
        expect_output(canvas, "frame", "3 rows × 1 columns")
        # The toggle is below the graph, which the table's tab then covers.
        click(page, canvas, "highlight")
        expect(canvas).to_have_attribute("data-highlighting", "true")
        click_at(page, canvas, "data-table-buttons", "frame")
        expect(canvas).to_have_attribute("data-tables", re.compile(r'\["2"\]'))
        toggle_setting(page, canvas, "change-reload")
        wait_saved(page, '"on_change":"reload"')  # the last change

    def check():
        canvas = canvas_of(page, url)
        expect(canvas).to_have_attribute("data-file", "state.py")
        expect(canvas).to_have_attribute("data-on-change", "reload")
        expect(canvas).to_have_attribute("data-highlighting", "true")
        # The value is entered again, the table open again. A new server imports
        # Polars first, which takes a while on a busy machine.
        expect_output(canvas, "frame", "3 rows × 1 columns", timeout=30_000)
        expect(canvas).to_have_attribute("data-tables", re.compile(r'\["2"\]'))
        return canvas

    with serve("--root", tmp_path, port=port) as url:
        errors = []
        page.on("pageerror", lambda e: errors.append(str(e)))
        canvas = check()
        page.wait_for_timeout(1000)
        check()  # reloading the page
        assert errors == []


@pytest.mark.parametrize("version", [1, 1000], ids=["older", "newer"])
def test_another_schema_version_keeps_the_settings_only(
    page: Page, serve_script, version: int
):
    _, url = serve_script(nodebook("one"))
    canvas = canvas_of(page, url)
    expect(canvas).to_have_attribute("data-nodes", "1")
    toggle_setting(page, canvas, "change-reload")
    expect(canvas).to_have_attribute("data-on-change", "reload")
    wait_saved(page, '"on_change":"reload"')
    expect(canvas_of(page, url)).to_have_attribute("data-on-change", "reload")

    # As another Plexure would leave the database, with something of its own.
    page.goto(f"{url}/nope")
    page.evaluate(
        """version => new Promise((resolve, reject) => {
            const wait = request => new Promise((done, failed) => {
                request.onsuccess = () => done(request.result);
                request.onerror = () => failed(request.error);
            });
            (async () => {
                let db = await wait(indexedDB.open("plexure"));
                const entries = () => db.transaction("entries", "readwrite").objectStore("entries");
                const settings = await wait(entries().get("settings"));
                db.close();
                await wait(indexedDB.deleteDatabase("plexure"));
                const request = indexedDB.open("plexure", version);
                request.onupgradeneeded = () => request.result.createObjectStore("entries");
                db = await wait(request);
                await wait(entries().put(settings, "settings"));
                await wait(entries().put("another-plexure", "marker"));
                db.close();
            })().then(resolve, reject);
        })""",
        version,
    )
    errors = open_app(page, url)
    canvas = page.locator("canvas#plexure_canvas")
    expect(canvas).to_have_attribute("data-on-change", "reload")
    keys = page.evaluate(
        """() => new Promise(resolve => {
            const request = indexedDB.open("plexure");
            request.onsuccess = () => {
                const db = request.result;
                const all = db.transaction("entries").objectStore("entries").getAllKeys();
                all.onsuccess = () => { db.close(); resolve(all.result); };
            };
        })"""
    )
    assert "settings" in keys and "marker" not in keys
    assert errors == []


# --- Theme -----------------------------------------------------------------------


def test_the_theme_is_kept_and_plots_follow_it(page: Page, serve_script):
    _, url = serve_script(PLOT)
    canvas = canvas_of(page, url)
    # Chromium prefers light colors by default.
    expect(canvas).to_have_attribute("data-dark", "false")
    click_at(page, canvas, "data-image-buttons", "plot")
    expect(canvas).to_have_attribute(
        "data-images", re.compile(r'"size":\[400,300\]'), timeout=30_000
    )

    def theme():
        return page.request.get(f"{url}/state.json").json()["dark"]

    assert theme() is False
    light = canvas.screenshot()
    click(page, canvas, "dark")
    expect(canvas).to_have_attribute("data-dark", "true")
    expect(canvas).to_have_attribute(
        "data-images", re.compile(r'"size":\[400,300\]'), timeout=30_000
    )
    assert theme() is True
    assert canvas.screenshot() != light

    wait_saved(page, '"dark":true')
    canvas = canvas_of(page, url)
    expect(canvas).to_have_attribute("data-dark", "true")


# --- Memory -----------------------------------------------------------------------


def test_the_memory_used_is_broken_down(page: Page, base_url: str):
    headers = page.request.get(base_url).headers
    assert headers["cross-origin-opener-policy"] == "same-origin"
    assert headers["cross-origin-embedder-policy"] == "require-corp"
    errors = open_app(page, base_url)
    assert page.evaluate("crossOriginIsolated")
    canvas = page.locator("canvas#plexure_canvas")
    for line in [
        r"Plexure server \(Rust\): \d",
        r"Python session: \d",
        # All the browser says, or only the WebAssembly memory.
        r"Browser page.*: \d",
    ]:
        expect(canvas).to_have_attribute("data-memory", re.compile(line))
    assert errors == []


# --- Page and server of different builds ------------------------------------------


def other_commit(route):
    """Answers the stream of events as a server built from another commit would."""
    route.fulfill(
        content_type="text/event-stream", body="event: commit\ndata: another\n\n"
    )


def count_loads(page: Page) -> list[None]:
    loads: list[None] = []
    page.on("load", lambda _: loads.append(None))
    return loads


def test_server_states_its_commit(page: Page, base_url: str):
    for path in ["/", "/plexure_web_bg.wasm", "/state.json"]:
        headers = page.request.get(f"{base_url}{path}").headers
        assert headers["x-plexure-commit"]
        assert headers["cache-control"] == "no-cache"


def test_page_reloads_when_the_server_was_replaced(page: Page, base_url: str):
    loads = count_loads(page)
    # The first stream of events is from another server.
    page.route("**/events*", other_commit, times=1)
    canvas = canvas_of(page, base_url)
    expect(canvas).to_have_attribute("data-state", "running", timeout=30_000)
    expect(canvas).to_have_attribute("data-nodes", "2")
    page.wait_for_timeout(2000)
    assert len(loads) == 2  # not again: page and server match


def test_page_does_not_keep_reloading(page: Page, base_url: str):
    loads = count_loads(page)
    page.route("**/events*", other_commit)
    canvas = canvas_of(page, base_url)
    expect(canvas).to_have_attribute(
        "data-error", re.compile("does not match"), timeout=30_000
    )
    page.wait_for_timeout(2000)
    assert len(loads) == 2
    expect(canvas).to_have_attribute("data-nodes", "2")


# --- Being told of changes --------------------------------------------------------


def test_the_server_is_not_polled(page: Page, base_url: str):
    canvas = canvas_of(page, base_url)
    expect(canvas).to_have_attribute("data-nodes", "2")
    page.wait_for_timeout(500)
    requests: list[str] = []
    page.on("request", lambda r: requests.append(r.url.removeprefix(base_url)))
    page.wait_for_timeout(2000)
    # Only what the memory shown is asked with.
    assert set(requests) <= {"/stats"}


def test_changes_made_elsewhere_are_shown_and_a_lost_server_found_again(
    page: Page, tmp_path
):
    script = tmp_path / "nodebook.py"
    script.write_text(nodebook("one"))
    port = free_port()
    with serve(script, port=port) as url:
        canvas = canvas_of(page, url)
        expect(canvas).to_have_attribute("data-nodes", "1")
        # Not by this page.
        script.write_text(nodebook("one", "two"))
        page.request.post(
            f"{url}/action",
            data={"graph_version": 0, "client": 0, "action": {"action": "reload"}},
        )
        expect(canvas).to_have_attribute("data-nodes", "2")

    expect(canvas).to_have_attribute("data-offline", "true")
    # Said by that alone: what was there stays, without an error.
    expect(canvas).not_to_have_attribute("data-error", re.compile("."))
    expect(canvas).to_have_attribute("data-nodes", "2")
    script.write_text(nodebook("one", "two", "three"))
    with serve(script, port=port):
        expect(canvas).to_have_attribute("data-offline", "false")
        expect(canvas).to_have_attribute("data-nodes", "3")
        expect(canvas).not_to_have_attribute("data-error", re.compile("."))


BROWSER = """
import sys

import matplotlib.pyplot as plt
import polars as pl
from plexure import Parameter, bind, node

from helpers import Colour, Row, shout

count = Parameter[int]("count")

@node()
@bind(n=count)
def data(n: int) -> pl.DataFrame:
    return pl.DataFrame({"n": range(n), "name": [f"row {i}" for i in range(n)]})

@node()
def mixed() -> dict:
    return {"colour": Colour.RED, "rows": [Row(1, (2.5, b"x"))]}

@node(browser=True)
@bind(frame=data)
def kept(frame: pl.DataFrame, least: int = 1) -> pl.DataFrame:
    return frame.filter(pl.col("n") >= least)

@node(browser=True)
@bind(frame=kept)
def where(frame: pl.DataFrame) -> str:
    return f"{sys.platform}: {frame['n'].sum()} {shout(frame['name'][-1])}"

@node(browser=True)
@bind(value=mixed)
def received(value: dict) -> str:
    return f"{value['colour']} {value['rows'][0]}"

@node(browser=True)
@bind(frame=kept)
def info(frame: pl.DataFrame) -> dict:
    return {"names": frame["name"].to_list()}

@node(browser=True)
@bind(frame=kept)
def plot(frame: pl.DataFrame) -> plt.Figure:
    figure, axes = plt.subplots()
    axes.plot(frame["n"])
    return figure
"""

HELPERS = """
import enum
from typing import NamedTuple

class Colour(enum.Enum):
    RED = 1

class Row(NamedTuple):
    id: int
    data: tuple

def shout(text):
    return text.upper()
"""


def test_browser_nodes_are_computed_in_the_browser(page: Page, serve_script, tmp_path):
    (tmp_path / "helpers.py").write_text(HELPERS)
    _, url = serve_script(BROWSER)
    canvas = canvas_of(page, url)
    # The server does not compute them.
    state = page.request.get(f"{url}/state.json").json()
    assert [n["state"] for n in state["nodes"]][2:] == ["browser"] * 5

    enter(page, canvas, "count", "4")
    expect_output(canvas, "where", "emscripten: 6 ROW 3", timeout=120_000)
    expect_output(canvas, "received", "Colour.RED Row(id=1, data=(2.5, b'x'))")
    expect_output(canvas, "kept", "3 rows × 2 columns")

    # Its table and plot stay in the browser.
    click_at(page, canvas, "data-table-buttons", "kept")
    expect(canvas).to_have_attribute("data-tables", re.compile('"row 3"'))
    # Sorted by the worker in the browser: two clicks for descending.
    for first in ["1", "3"]:
        page.wait_for_timeout(500)  # the window settles
        headers = json.loads(canvas.get_attribute("data-tables"))["kept"]["headers"]
        x, y = headers["n"]
        canvas.click(position={"x": x, "y": y})
        expect(canvas).to_have_attribute(
            "data-tables", re.compile(rf'"rows":\[\["{first}",')
        )
    click_at(page, canvas, "data-value-buttons", "info")
    expect(canvas).to_have_attribute("data-values", re.compile(r"info\['names'\]"))
    click_at(page, canvas, "data-image-buttons", "plot")
    expect(canvas).to_have_attribute("data-images", re.compile(r'"size":\[\d+,\d+\]'))

    # A parameter of a browser node, and one upstream of it on the server.
    enter(page, canvas, "kept.least", "2")
    expect_output(canvas, "where", "emscripten: 5 ROW 3")
    enter(page, canvas, "count", "6")
    expect_output(canvas, "where", "emscripten: 14 ROW 5")


def test_errors_of_browser_nodes_are_shown(page: Page, serve_script):
    source = """
import sys
from plexure import bind, node

@node()
def thing() -> object:
    return object()

@node(browser=True)
@bind(value=thing)
def cannot(value: object) -> str:
    return "unreachable"

@node(browser=True)
def boom() -> str:
    raise ValueError(f"boom in {sys.platform}")
"""
    _, url = serve_script(source)
    canvas = canvas_of(page, url)
    expect_output(
        canvas,
        "cannot",
        "input `value`: TypeError: values of type object cannot be sent to another process",
        timeout=120_000,
    )
    expect_output(canvas, "boom", "ValueError: boom in emscripten")


def test_pyodide_is_not_served_outside_its_directory(page: Page, base_url: str):
    for path in ("pyodide/..%2Fplexure", "pyodide/.hidden"):
        assert page.request.get(f"{base_url}/{path}").status == 404


def browser_nodebook(text):
    return f"""
from plexure import node

@node(browser=True)
def greet() -> str:
    return "{text}"
"""


def test_browser_nodes_are_computed_again_after_reload(page: Page, serve_script):
    script, url = serve_script(browser_nodebook("one"))
    canvas = canvas_of(page, url)
    expect_output(canvas, "greet", "one", timeout=120_000)
    script.write_text(browser_nodebook("two"))
    click(page, canvas, "reload")
    expect_output(canvas, "greet", "two", timeout=120_000)


def test_says_when_pyodide_is_not_installed(page: Page, serve_script, monkeypatch):
    monkeypatch.setenv("PLEXURE_PYODIDE", "")
    _, url = serve_script(browser_nodebook("one"))
    canvas = canvas_of(page, url)
    expect_output(
        canvas,
        "greet",
        "cannot compute in the browser: Pyodide is not there: run "
        "`plexure pyodide fetch`, or set PLEXURE_PYODIDE",
    )


def test_the_browser_example_runs(page: Page):
    # Next to the tests in the nix check, else at the root of the repository.
    parents = Path(__file__).parents
    examples = next(p for p in (parents[1], parents[2]) if (p / "examples").is_dir())
    with serve(examples / "examples" / "browser.py") as url:
        canvas = canvas_of(page, url)
        shown = re.compile(r'"selected":"\d+ rows × 2 columns"')
        expect(canvas).to_have_attribute("data-outputs", shown, timeout=120_000)
        click_at(page, canvas, "data-image-buttons", "scatter")
        expect(canvas).to_have_attribute(
            "data-images", re.compile(r'"size":\[\d+,\d+\]'), timeout=60_000
        )


def web_workers(page: Page, count: int) -> list:
    """The web workers of the page, once there are ``count``."""
    for _ in range(600):
        if len(page.workers) == count:
            return list(page.workers)
        page.wait_for_timeout(100)
    raise AssertionError(f"{len(page.workers)} web workers instead of {count}")


def memory_lines(canvas, pattern: str):
    expect(canvas).to_have_attribute(
        "data-memory", re.compile(pattern, re.MULTILINE), timeout=60_000
    )


def test_a_spare_pyodide_worker_takes_over_on_reload(page: Page, serve_script):
    script, url = serve_script(browser_nodebook("one"))
    canvas = canvas_of(page, url)
    expect_output(canvas, "greet", "one", timeout=120_000)
    # There is no spare unless asked for.
    expect(canvas).to_have_attribute("data-pyodide", "one")
    page.wait_for_timeout(1000)
    (used,) = web_workers(page, 1)
    memory_lines(canvas, r"^(of which )?Pyodide worker .*: \d+ MB$")
    assert "pare Pyodide" not in canvas.get_attribute("data-memory")

    with page.expect_worker():
        toggle_setting(page, canvas, "pyodide-two")
    used, spare = web_workers(page, 2)
    memory_lines(canvas, r"^(of which s|S)pare Pyodide worker .*: \d+ MB$")

    for text in ["two", "three"]:
        script.write_text(browser_nodebook(text))
        with page.expect_worker() as new:
            click(page, canvas, "reload")
        expect_output(canvas, "greet", text, timeout=120_000)
        workers = web_workers(page, 2)
        assert used not in workers
        assert workers == [spare, new.value]
        used, spare = workers

    # The choice is kept, and giving up the spare drops it.
    wait_saved(page, '"pyodide":"two"')
    toggle_setting(page, canvas, "pyodide-one")
    assert web_workers(page, 1) == [used]
    expect(canvas).not_to_have_attribute("data-memory", re.compile("pare Pyodide"))

    # Switched off, the server computes the node.
    toggle_setting(page, canvas, "pyodide-off")
    web_workers(page, 0)
    expect_output(canvas, "greet", "three", timeout=60_000)
    state = page.request.get(f"{url}/state.json").json()
    assert all(node["state"] == "done" for node in state["nodes"])


# --- Interactive plots ------------------------------------------------------------

INTERACTIVE = """
import matplotlib.pyplot as plt
from plexure import node

@node(OPTION)
def curve() -> plt.Figure:
    figure, axes = plt.subplots()
    axes.plot([0, 10], [0, 10])
    figure.canvas.mpl_connect(
        "key_press_event", lambda event: print(1 / 0) if event.key == "e" else None
    )
    return figure
"""


def interactive_plot(canvas) -> dict | None:
    images = json.loads(canvas.get_attribute("data-images") or "{}")
    return images.get("curve")


def check_interactive_plot(page: Page, canvas, timeout: int):
    click_at(page, canvas, "data-image-buttons", "curve")
    expect(canvas).to_have_attribute(
        "data-images", re.compile(r'"frames":1,'), timeout=timeout
    )
    left, top, width, height = interactive_plot(canvas)["rect"]
    middle = (left + width / 2, top + height / 2)

    def at(x, y):
        box = canvas.bounding_box()
        return box["x"] + x, box["y"] + y

    # What matplotlib says about what is under the pointer.
    page.mouse.move(*at(*middle))
    expect(canvas).to_have_attribute("data-images", re.compile(r"\(x, y\) = \("))
    before = interactive_plot(canvas)["plot"]["frames"]
    page.mouse.wheel(0, -200)
    expect(canvas).not_to_have_attribute(
        "data-images", re.compile(rf'"frames":{before},')
    )
    # A callback which fails.
    page.keyboard.press("e")
    expect(canvas).to_have_attribute("data-images", re.compile("ZeroDivisionError"))


@pytest.mark.parametrize("option", ["", "browser=True"], ids=["server", "browser"])
def test_interactive_plots_follow_the_mouse(page: Page, serve_script, option):
    _, url = serve_script(INTERACTIVE.replace("OPTION", option))
    errors = open_app(page, url)
    canvas = page.locator("canvas#plexure_canvas")
    check_interactive_plot(page, canvas, 120_000)
    assert errors == []


def test_the_interactive_example_runs(page: Page):
    parents = Path(__file__).parents
    examples = next(p for p in (parents[1], parents[2]) if (p / "examples").is_dir())
    with serve(examples / "examples" / "interactive.py") as url:
        errors = open_app(page, url)
        canvas = page.locator("canvas#plexure_canvas")
        # Animations go on by themselves.
        click_at(page, canvas, "data-image-buttons", "animation")
        expect(canvas).to_have_attribute(
            "data-images", re.compile(r'"frames":\d\d,'), timeout=60_000
        )
        assert errors == []

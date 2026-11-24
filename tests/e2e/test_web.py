import re

from playwright.sync_api import Page, expect


def open_app(page: Page, base_url: str) -> list[str]:
    errors: list[str] = []
    page.on("console", lambda m: errors.append(m.text) if m.type == "error" else None)
    page.on("pageerror", lambda e: errors.append(str(e)))
    page.goto(base_url)
    expect(page.locator("canvas#plexure_canvas")).to_have_attribute(
        "data-state", "running", timeout=30_000
    )
    return errors


def test_app_starts(page: Page, base_url: str):
    errors = open_app(page, base_url)
    expect(page).to_have_title("plexure")
    expect(page.locator("canvas#plexure_canvas")).to_be_visible()
    assert errors == []


def test_unknown_asset_is_404(page: Page, base_url: str):
    response = page.request.get(f"{base_url}/nope.js")
    assert response.status == 404


def test_serves_graph(page: Page, base_url: str):
    graph = page.request.get(f"{base_url}/graph.json").json()
    assert [n["name"] for n in graph["nodes"]] == ["compute", "answer"]


def test_graph_is_drawn_and_pannable(page: Page, base_url: str):
    errors = open_app(page, base_url)
    canvas = page.locator("canvas#plexure_canvas")
    page.wait_for_timeout(500)  # let the first frames settle
    before = canvas.screenshot()
    assert len(before) > 1000  # not a blank/empty image

    # Dragging the scene pans the graph, which changes what is drawn.
    box = canvas.bounding_box()
    x, y = box["x"] + box["width"] / 2, box["y"] + box["height"] / 2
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
    """Clicks a toolbar widget ("reload" or "watch"), found through the canvas's
    `data-<widget>-pos` attribute (the center of the widget in CSS pixels)."""
    x, y = map(float, canvas.get_attribute(f"data-{widget}-pos").split(","))
    canvas.click(position={"x": x, "y": y})


def test_graph_is_not_reloaded_by_default(page: Page, serve_script):
    script, url = serve_script(nodebook("one"))
    canvas = canvas_of(page, url)
    expect(canvas).to_have_attribute("data-nodes", "1")
    expect(canvas).to_have_attribute("data-watch", "false")

    script.write_text(nodebook("one", "two"))
    page.wait_for_timeout(1500)
    expect(canvas).to_have_attribute("data-nodes", "1")
    # The server did not reload it either.
    assert len(page.request.get(f"{url}/graph.json").json()["nodes"]) == 1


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
    expect(canvas).to_have_attribute("data-watch", "false")

    click(page, canvas, "watch")
    expect(canvas).to_have_attribute("data-watch", "true")
    # The reload button is disabled while watching.
    expect(canvas).to_have_attribute("data-reload-enabled", "false")

    script.write_text(nodebook("one", "two"))
    expect(canvas).to_have_attribute("data-nodes", "2")
    script.write_text(nodebook("one", "two", "three", "four"))
    expect(canvas).to_have_attribute("data-nodes", "4")

    # Unchecking stops watching and enables the button again.
    click(page, canvas, "watch")
    expect(canvas).to_have_attribute("data-watch", "false")
    expect(canvas).to_have_attribute("data-reload-enabled", "true")
    script.write_text(nodebook("one"))
    page.wait_for_timeout(1500)
    expect(canvas).to_have_attribute("data-nodes", "4")


def test_watch_flag_starts_out_watching(page: Page, serve_script):
    script, url = serve_script(nodebook("one"), "--watch")
    canvas = canvas_of(page, url)
    expect(canvas).to_have_attribute("data-watch", "true")
    expect(canvas).to_have_attribute("data-reload-enabled", "false")

    script.write_text(nodebook("one", "two"))
    expect(canvas).to_have_attribute("data-nodes", "2")


def test_import_error_is_shown_with_the_python_traceback(page: Page, serve_script):
    # A script that cannot be imported at startup does not stop plexure.
    script, url = serve_script(nodebook("one", extra="\nraise RuntimeError('kaboom')\n"))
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
    script, url = serve_script(nodebook("one", "two"), "--watch")
    canvas = canvas_of(page, url)
    expect(canvas).to_have_attribute("data-nodes", "2")

    script.write_text("def broken(:\n")
    expect(canvas).to_have_attribute("data-error", re.compile("SyntaxError"))
    expect(canvas).to_have_attribute("data-nodes", "2")  # previous graph stays

    script.write_text(nodebook("one", "two", "three"))
    expect(canvas).to_have_attribute("data-nodes", "3")
    expect(canvas).not_to_have_attribute("data-error", re.compile("."))

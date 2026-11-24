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

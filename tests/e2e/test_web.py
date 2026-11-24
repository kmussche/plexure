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


def test_button_click_redraws_canvas(page: Page, base_url: str):
    open_app(page, base_url)
    canvas = page.locator("canvas#plexure_canvas")
    page.wait_for_timeout(500)  # let the first frames settle
    before = canvas.screenshot()
    assert len(before) > 1000  # not a blank/empty image

    # The button sits below the heading, horizontally centered.
    box = canvas.bounding_box()
    page.mouse.click(box["x"] + box["width"] / 2, box["y"] + BUTTON_Y)
    page.wait_for_timeout(500)
    assert canvas.screenshot() != before


BUTTON_Y = 100

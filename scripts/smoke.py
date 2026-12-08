"""Drive the browser in a private headless seat and capture evidence.

usage: python scripts/smoke.py OUT_DIR [--binary PATH] [--scale S]
Build first: cargo build --bins --examples

Runs inside a nested niri (scale 1 by default): cage alone has no implicit
pointer grab, so a drag released outside the page would never report its
release there.

Writes numbered screenshots, app.log and results.json to OUT_DIR. Each
check records the OCR text it judged. Coordinates assume the seat's
1280x720 output and the layout of scripts/fixtures/input.html.
"""

import argparse
import io
import json
import re
import subprocess
import time
import tomllib
from pathlib import Path

from PIL import Image, ImageOps

from layout import (
    ROOT, PAGE_X, PAGE_Y, PROBE_FIELD, PROBE_LINK, PAGE_MIDDLE, SIDEBAR_EMPTY,
    FIRST_TAB_ROW, SECOND_TAB_ROW, PANEL_TABS, PANEL_REDDIT, REDDIT_NEW_TAB,
    SETTINGS_BUTTON, CONFIG_FILTER, CONFIG_ROW_ACTION, CONFIG_WIKIPEDIA_CHOICE, CONFIG_NAME_ROWS,
    ADDRESS_REGION, SEARCH_ROW, TAB_LIST_REGION, PROBE_FIELD_TEXT,
    SCREEN_WIDTH, SCREEN_HEIGHT, page_crop,
)
from perf import browser_executable
from seat import TARGET, Seat, read_image_text, serve_fixtures

PROBE = (ROOT / "scripts/fixtures/input.html").as_uri()


class Smoke:
    def __init__(self, seat: Seat):
        self.seat = seat
        self.results = []
        self.n = 0

    def capture(self, name):
        self.n += 1
        self.image = self.seat.screenshot(f"{self.n:02d}-{name}")

    def look(self, name: str, wait=1.5) -> str:
        time.sleep(wait)
        self.capture(name)
        # Lower-cased: OCR mixes up the case of letters like W/w.
        return self.seat.text(self.image).lower()

    def wait_for(self, label, observe, timeout=8):
        deadline = time.monotonic() + timeout
        while True:
            time.sleep(0.25)
            self.capture(label)
            ok, seen = observe()
            if ok or time.monotonic() >= deadline:
                self.check(label, ok, seen)
                return

    def region(self, bounds, psm=6) -> str:
        # The full-screen OCR misses small, dim text in the dark chrome.
        with Image.open(self.image) as image:
            crop = ImageOps.autocontrast(image.crop(bounds).convert("L"))
        crop = crop.resize((crop.width * 2, crop.height * 2))
        data = io.BytesIO()
        crop.save(data, format="PNG")
        return read_image_text(self.image, "--psm", str(psm), crop=data.getvalue()).lower().strip()

    def address(self) -> str:
        return self.region(ADDRESS_REGION, psm=7)

    def tabs(self) -> str:
        return self.region(TAB_LIST_REGION)

    def prefs(self) -> dict:
        path = self.seat.out / "config/browser/prefs.toml"
        return tomllib.loads(path.read_text()) if path.exists() else {}

    def check(self, name: str, ok: bool, seen: str):
        self.results.append({"step": name, "ok": bool(ok), "seen": seen.strip()[:500]})
        print(("PASS " if ok else "FAIL ") + name)

    @staticmethod
    def line(text: str, label: str) -> str:
        """The first OCR line starting with `label`, else all the text."""
        return next((l for l in text.splitlines() if l.strip().startswith(label.lower())), text)


def address_text(seat: Seat, text: str):
    seat.key("l", ("ctrl",))
    time.sleep(0.3)
    seat.type(text)


def leave_config(seat: Seat):
    seat.click(*FIRST_TAB_ROW)
    # After the config view disappears, the browser loses its keyboard
    # focus until a page click. Exercise the address shortcut with focus.
    time.sleep(0.5)
    seat.click(*PAGE_MIDDLE)
    time.sleep(0.3)


def navigate(seat: Seat, url: str):
    address_text(seat, url)
    seat.key("Return")


def filter_config(seat: Seat, name: str):
    seat.click(*CONFIG_FILTER)
    seat.key("a", ("ctrl",))
    seat.type(name)


def check_page_click_focus(s):
    seat = s.seat
    address_text(seat, "focus control")
    s.wait_for(
        "keyboard input starts in the address field",
        lambda: ("focus control" in (seen := s.address()), seen),
    )
    seat.click(*PROBE_FIELD)
    seat.type("Hello World")
    text = s.look("typed")
    field = s.region(PROBE_FIELD_TEXT, psm=7)
    s.check(
        "clicking the page returns keyboard input to the field",
        "hello world" in field,
        field,
    )
    return text


def run(seat: Seat, fixtures: str) -> list:
    s = Smoke(seat)

    seat.wait_for_window("browser")
    s.look("start")
    tabs = s.tabs()
    s.check("window opens with one new tab", tabs.count("new tab") == 1, tabs)

    seat.click(*FIRST_TAB_ROW, button="middle")
    text = s.look("close-last-tab")
    tabs = s.tabs()
    s.check("the last tab cannot be closed", tabs.count("new tab") == 1 and "webkit engine failed" not in text, tabs)

    navigate(seat, "example.com")
    text = s.look("example", wait=6)
    address = s.address()
    log = (seat.out / "app.log").read_text(errors="replace")
    https = re.search(r'Uri \{ tab: 0, uri: "https://example\.com/?"', log)
    s.check("typed URL gets https and renders", "documentation" in text and "example.com" in address and https, address + "\n" + text)
    tabs = s.tabs()
    s.check("tab title follows the page", "example domain" in tabs, tabs)

    seat.key("t", ("ctrl",))
    navigate(seat, PROBE)
    text = s.look("probe", wait=4)
    tabs = s.tabs()
    s.check("ctrl+t opens a second tab", "input probe" in tabs and "example domain" in tabs, tabs)
    s.check("page has focus after loading", "focus yes" in text, s.line(text, "FOCUS"))

    text = check_page_click_focus(s)
    local_x, local_y = PROBE_FIELD[0] - PAGE_X, PROBE_FIELD[1] - PAGE_Y
    s.check("click reaches the page at page coordinates", re.search(fr"click b0 {local_x},{local_y} n1", text), s.line(text, "CLICK"))
    s.check("keydown reports the key", "key d" in text, s.line(text, "KEY"))
    s.check("keydown reports the physical code", "code keyd" in text, s.line(text, "KEY"))

    seat.key("BackSpace")
    text = s.look("backspace")
    field = s.region(PROBE_FIELD_TEXT, psm=7)
    s.check("backspace edits the field", field.rstrip("|") == "hello worl", field)

    seat.key("a", ("ctrl",))
    seat.type("x")
    text = s.look("select-all")
    field = s.region(PROBE_FIELD_TEXT, psm=7)
    s.check("ctrl+a then typing replaces the field text", field.rstrip("|") == "x", field)

    seat.click(*PROBE_FIELD, button="right")
    text = s.look("right-click", wait=1)
    s.check("right button reports button 2", "click b2" in text, s.line(text, "CLICK"))
    # The right click opened the page context menu; close it so the page gets the wheel and drag.
    seat.key("Escape")
    s.wait_for("escape closes the page context menu", lambda: (
        "focus yes" in (text := seat.text(s.image).lower()), s.line(text, "FOCUS")))

    seat.move(*PAGE_MIDDLE)
    seat.scroll(2)
    text = s.look("scroll-down")
    s.check("wheel down scrolls down", "wheel 1" in text, s.line(text, "WHEEL"))
    scrolled = re.search(r"scrolly (\d+)", text)
    s.check("two notches move the page 100-300 px", scrolled and 100 <= int(scrolled.group(1)) <= 300, s.line(text, "SCROLLY"))
    seat.scroll(-2)
    text = s.look("scroll-up")
    s.check("wheel up scrolls back to the top", "scrolly 0" in text, s.line(text, "SCROLLY"))

    seat.drag(PAGE_MIDDLE, SIDEBAR_EMPTY)
    text = s.look("drag-out")
    # OCR can miss the minus sign on the negative page-local x.
    drag_x = PAGE_X - SIDEBAR_EMPTY[0]
    s.check("a drag that leaves the page still reports its release", re.search(fr"up -?{drag_x},", text), s.line(text, "DRAG"))

    seat.click(*PROBE_LINK)
    s.look("link")
    address = s.address()
    s.check("clicking a link navigates and updates the URL bar", "input.html#linked" in address, address)

    # New tabs are appended, so example.com is still the first row.
    seat.click(*FIRST_TAB_ROW)
    text = s.look("select-example-tab")
    address = s.address()
    s.check("clicking a tab row switches page and URL", "documentation" in text and "example.com" in address, address + "\n" + text)
    seat.click(*SECOND_TAB_ROW)
    text = s.look("select-probe-tab")
    s.check("switching back shows the probe again", "scrolly" in text, text)

    seat.click(*FIRST_TAB_ROW, button="middle")
    s.look("middle-close")
    tabs = s.tabs()
    s.check("middle-click closes a tab", "example domain" not in tabs and "input probe" in tabs, tabs)

    address_text(seat, "y cats")
    s.look("search-prefix")
    suggestion = s.region(SEARCH_ROW, psm=7)
    s.check("address suggestions name the engine for the y prefix", "youtube search: cats" in suggestion, suggestion)
    address_text(seat, "Paris")
    s.look("search-default")
    suggestion = s.region(SEARCH_ROW, psm=7)
    s.check("an unprefixed query uses the default engine (Brave)", "brave search: paris" in suggestion, suggestion)
    seat.key("Escape")
    seat.key("Escape")
    s.look("address-revert")
    address = s.address()
    s.check("escape reverts the address to the current page", "input.html#linked" in address, address)

    check_config_filter(s)
    seat.click(*CONFIG_ROW_ACTION)
    s.look("config-engine-choices")
    seat.click(*CONFIG_WIKIPEDIA_CHOICE)
    text = s.look("config-engine-changed")
    prefs = s.prefs()
    s.check("about:config saves only the changed preference", prefs == {"search.default_engine": "w"}, repr(prefs))

    # Leave this config tab available for the panel visibility setup below.
    leave_config(seat)
    address_text(seat, "Paris")
    s.look("search-wikipedia")
    suggestion = s.region(SEARCH_ROW, psm=7)
    s.check("the address suggestions use the changed default engine", "wikipedia search: paris" in suggestion, suggestion)
    seat.key("Return")
    text = s.look("searched", wait=7)
    address = s.address()
    s.check("search loads the default engine in the active tab", "en.wikipedia.org" in address and "paris" in text, address + "\n" + text)

    check_shared_session(s, fixtures)
    return s.results


def check_config_filter(s: Smoke):
    bounds = (PAGE_X, PAGE_Y, SCREEN_WIDTH, SCREEN_HEIGHT)

    def config_open():
        text, address, tabs = s.region(bounds), s.address(), s.tabs()
        ready = "about:config" in address and "preference name" in text and "input probe" in tabs
        return ready, f"{address}\n{tabs}\n{text}"

    def config_filtered():
        text = s.region(CONFIG_NAME_ROWS)
        return re.findall(r"^[a-z]\w*(?:\.\w+)+$", text, re.M) == ["search.default_engine"], text

    s.seat.click(*SETTINGS_BUTTON)
    s.wait_for("settings opens about:config in a new tab", config_open)
    filter_config(s.seat, "search.default_engine")
    s.wait_for("about:config filters by preference name", config_filtered)


def check_shared_session(s: Smoke, fixtures: str):
    """Set a cookie in Tabs, open a Reddit tab, then return to Tabs."""
    seat = s.seat
    navigate(seat, f"{fixtures}/cookie.html?set=default")
    # Leaving the Wikipedia page can take longer than a fixed delay on a busy host, and
    # full-screen OCR can miss the probe line, so wait for the cookie line itself.
    s.wait_for("a Tabs panel tab stores a cookie", lambda: (
        (text := s.region(page_crop(8, 12, 440, 65), psm=7).strip()) == "cookie who=default", text))

    seat.click(*SECOND_TAB_ROW)
    filter_config(seat, "sidebar.hide_empty_panels")
    s.look("config-show-panels")
    # Show empty panels so this test can use the panel buttons directly.
    seat.click(*CONFIG_ROW_ACTION)
    s.look("config-panels-visible")
    prefs = s.prefs()
    s.check("about:config shows empty panels", prefs.get("sidebar.hide_empty_panels") is False, repr(prefs))

    # Select the empty panel while about:config covers the WebKit surface.
    # Switching from a live page can put that surface over the sidebar.
    seat.click(*PANEL_REDDIT)
    s.look("reddit-panel")
    tabs = s.tabs()
    s.check("Reddit panel hides Tabs panel rows", "about:config" not in tabs and "cookie" not in tabs and "about:config" in s.address(), tabs)
    seat.click(*REDDIT_NEW_TAB)
    s.look("reddit-new-tab")
    tabs = s.tabs()
    s.check("the Reddit panel new-tab bar opens a tab", "new tab" in tabs, tabs)
    navigate(seat, f"{fixtures}/cookie.html")
    s.wait_for("a no-container Reddit tab shares the Tabs cookie", lambda: (
        (text := s.region(page_crop(8, 12, 440, 65), psm=7).strip()) == "cookie who=default", text))

    seat.click(*PANEL_TABS)
    s.look("restore-tabs-panel")
    tabs = s.tabs()
    s.check("switching panels restores the Tabs panel's last tab", "about:config" in s.address() and "cookie probe" in tabs, tabs)
    leave_config(seat)
    navigate(seat, f"{fixtures}/cookie.html")
    s.look("cookie-tabs", wait=3)
    text = s.region(page_crop(8, 12, 440, 65), psm=7)
    s.check("the Tabs panel tab still gets its cookie", text.strip() == "cookie who=default", text)

    # Restore panel visibility and prove the only saved change is the engine.
    seat.click(*SECOND_TAB_ROW)
    s.look("config-reset-panel-visibility")
    seat.click(*CONFIG_ROW_ACTION)
    s.look("config-panel-visibility-reset")
    prefs = s.prefs()
    s.check("reset removes the panel visibility override", prefs == {"search.default_engine": "w"}, repr(prefs))


def check_browser_window(seat):
    browser_ids = seat.window_ids("browser")
    return {
        "step": "browser window still open at the end",
        "ok": bool(browser_ids),
        "seen": ", ".join(map(str, browser_ids)) or "no browser window",
    }


def check_gtk_linkage(binary):
    step = "binary links no GTK"
    linked = subprocess.run(["ldd", binary], capture_output=True, text=True)
    if linked.returncode:
        detail = (linked.stderr or linked.stdout).strip()
        return {
            "step": step,
            "ok": False,
            "seen": f"ldd exited {linked.returncode}: {detail}",
        }
    problems = []
    for line in linked.stdout.splitlines():
        dependency, _, location = line.strip().partition(" => ")
        name = Path(dependency.rsplit(" (0x", 1)[0]).name
        if location == "not found" or re.search(r"gtk|gdk|adwaita", name, re.I):
            problems.append(line.strip())
    return {"step": step, "ok": not problems, "seen": "\n".join(problems)}


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("out", type=Path)
    parser.add_argument("--binary", default=str(TARGET / "debug/browser"))
    parser.add_argument("--scale", type=float, default=1.0, help="nested niri output scale")
    args = parser.parse_args()
    binary = browser_executable(parser, args.binary)
    with (
        serve_fixtures() as server,
        Seat([binary], args.out, env={"RUST_LOG": "browser=debug,warn"}, scale=args.scale) as seat,
    ):
        results = run(seat, f"http://127.0.0.1:{server.server_port}")
        results.append(check_browser_window(seat))
    log = (args.out / "app.log").read_text(errors="replace")
    problems = [
        l
        for l in log.splitlines()
        if "CRITICAL" in l or "panicked" in l or "ERROR browser" in l
    ]
    results.append(
        {
            "step": "no CRITICAL, panic or error in the log",
            "ok": not problems,
            "seen": "\n".join(problems[:5]),
        }
    )
    results.append(check_gtk_linkage(binary))
    imports = [l for l in log.splitlines() if "browser::presenter] imported" in l]
    results.append(
        {
            "step": "frames reach the surface as imported DMA-BUFs",
            "ok": bool(imports),
            "seen": "\n".join(imports[:2]),
        }
    )
    (args.out / "results.json").write_text(json.dumps(results, indent=2))
    failed = [r["step"] for r in results if not r["ok"]]
    print(f"{len(results) - len(failed)}/{len(results)} passed")
    raise SystemExit(1 if failed else 0)


if __name__ == "__main__":
    main()

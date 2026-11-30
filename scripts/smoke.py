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
import json
import re
import subprocess
import time
from pathlib import Path

from seat import Seat, serve_fixtures

ROOT = Path(__file__).resolve().parent.parent
PROBE = (ROOT / "scripts/fixtures/input.html").as_uri()

URL_BAR = (700, 23)
PROBE_FIELD = (450, 312)
PROBE_LINK = (330, 371)
PAGE_MIDDLE = (700, 500)
SIDEBAR_EMPTY = (100, 500)
FIRST_TAB_ROW = (100, 66)
SECOND_TAB_ROW = (100, 102)
CONTAINER_ALL = (22, 22)
CONTAINER_DEFAULT = (58, 22)
CONTAINER_WORK = (94, 22)
SETTINGS_BUTTON = (145, 700)
WIKIPEDIA_DEFAULT_BUTTON = (975, 114)


class Smoke:
    def __init__(self, seat: Seat):
        self.seat = seat
        self.results = []
        self.n = 0

    def look(self, name: str, wait=1.5) -> str:
        time.sleep(wait)
        self.n += 1
        # Lower-cased: OCR mixes up the case of letters like W/w.
        return self.seat.text(self.seat.screenshot(f"{self.n:02d}-{name}")).lower()

    def check(self, name: str, ok: bool, seen: str):
        self.results.append({"step": name, "ok": bool(ok), "seen": seen.strip()[:500]})
        print(("PASS " if ok else "FAIL ") + name)

    @staticmethod
    def line(text: str, label: str) -> str:
        """The first OCR line starting with `label`, else all the text."""
        return next((l for l in text.splitlines() if l.strip().startswith(label.lower())), text)


def navigate(seat: Seat, url: str):
    seat.click(*URL_BAR)
    seat.key("a", ("ctrl",))
    seat.type(url)
    seat.key("Return")


def run(seat: Seat, fixtures: str) -> list:
    s = Smoke(seat)

    text = s.look("start", wait=5)
    s.check("window opens with one new tab", "new tab" in text, text)

    seat.click(*FIRST_TAB_ROW, button="middle")
    text = s.look("close-last-tab")
    s.check("the last tab cannot be closed", "new tab" in text and "webkit engine failed" not in text, text)

    navigate(seat, "example.com")
    text = s.look("example", wait=6)
    s.check("typed URL gets https and renders", "documentation" in text and "https://example.com" in text, text)
    s.check("tab title follows the page", "example domain" in text, text)

    seat.key("t", ("ctrl",))
    seat.type(PROBE)
    seat.key("Return")
    text = s.look("probe", wait=4)
    s.check("ctrl+t opens a second tab", "input probe" in text and "example domain" in text, text)
    s.check("page has focus after loading", "focus yes" in text, s.line(text, "FOCUS"))

    seat.click(*PROBE_FIELD)
    seat.type("Hello World")
    text = s.look("typed")
    s.check("click reaches the page at page coordinates", re.search(r"click b0 2\d\d,2\d\d n1", text), s.line(text, "CLICK"))
    s.check("typed text lands in the field", "hello world" in text, text)
    s.check("keydown reports the key", "key d" in text, s.line(text, "KEY"))
    s.check("keydown reports the physical code", "code keyd" in text, s.line(text, "KEY"))

    seat.key("BackSpace")
    text = s.look("backspace")
    s.check("backspace edits the field", "hello worl" in text and "hello world" not in text, text)

    seat.key("a", ("ctrl",))
    seat.type("x")
    text = s.look("select-all")
    s.check("ctrl+a then typing replaces the field text", "hello" not in text, text)

    seat.click(*PROBE_FIELD, button="right")
    text = s.look("right-click", wait=1)
    s.check("right button reports button 2", "click b2" in text, s.line(text, "CLICK"))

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
    # Page-local x of the sidebar point is 100 - 228 = -128.
    s.check("a drag that leaves the page still reports its release", re.search(r"up -?128,", text), s.line(text, "DRAG"))

    seat.click(*PROBE_LINK)
    text = s.look("link")
    s.check("clicking a link navigates and updates the URL bar", "linked" in text, s.line(text, "file://"))

    seat.click(*FIRST_TAB_ROW)
    text = s.look("select-first-tab")
    s.check("clicking a tab row switches page and URL", "documentation" in text and "https://example.com" in text, text)
    seat.click(*SECOND_TAB_ROW)
    text = s.look("select-second-tab")
    s.check("switching back shows the probe again", "scrolly" in text, text)

    seat.click(*CONTAINER_WORK)
    text = s.look("work-container")
    s.check("Work container hides Default tabs", "example domain" not in text and "input probe" not in text, text)
    seat.key("t", ("ctrl",))
    text = s.look("work-new-tab")
    s.check("new tab opens in the selected container", "new tab" in text, text)
    seat.click(*CONTAINER_ALL)
    text = s.look("all-containers")
    s.check("All shows every tab", all(t in text for t in ("example domain", "input probe", "new tab")), text)

    seat.click(*FIRST_TAB_ROW, button="middle")
    text = s.look("middle-close")
    s.check("middle-click closes a tab", "example domain" not in text and "input probe" in text, text)

    seat.key("f", ("ctrl",))
    seat.type("y cats")
    text = s.look("search-prefix")
    s.check("search bar names the engine for the y prefix", "[youtube]" in text, s.line(text, "Search"))
    seat.key("a", ("ctrl",))
    seat.type("Paris")
    text = s.look("search-default")
    s.check("an unprefixed query uses the default engine (Brave)", "[brave]" in text, s.line(text, "Search"))
    seat.key("Escape")

    seat.click(*SETTINGS_BUTTON)
    text = s.look("settings")
    s.check("settings button opens the settings panel", "default engine" in text, text)
    seat.click(*WIKIPEDIA_DEFAULT_BUTTON)
    seat.key("Escape")
    text = s.look("settings-escape")
    s.check("escape closes the settings panel", "default engine" not in text, text)

    seat.key("f", ("ctrl",))
    seat.key("a", ("ctrl",))
    seat.type("Paris")
    text = s.look("search-bar")
    s.check("the settings panel changes the default engine", "[wikipedia]" in text, s.line(text, "Search"))
    seat.key("Return")
    text = s.look("searched", wait=7)
    s.check("search loads the default engine in the active tab", "en.wikipedia.org" in text and "paris" in text, text)

    check_cookie_isolation(s, fixtures)
    return s.results


def check_cookie_isolation(s: Smoke, fixtures: str):
    """The Default tab sets a cookie; the Work tab must not see it, and the
    Default tab must still have it (so cookies do work)."""
    seat = s.seat
    seat.click(*CONTAINER_DEFAULT)
    seat.click(*FIRST_TAB_ROW)
    navigate(seat, f"{fixtures}/cookie.html?set=default")
    text = s.look("cookie-set", wait=3)
    s.check("a Default tab stores a cookie", "who=default" in text, s.line(text, "COOKIE"))

    seat.click(*CONTAINER_WORK)
    seat.click(*FIRST_TAB_ROW)
    navigate(seat, f"{fixtures}/cookie.html")
    text = s.look("cookie-work", wait=3)
    s.check("a Work tab does not get the Default cookie", "cookie none" in text, s.line(text, "COOKIE"))

    seat.click(*CONTAINER_ALL)
    seat.click(*FIRST_TAB_ROW)
    navigate(seat, f"{fixtures}/cookie.html")
    text = s.look("cookie-default", wait=3)
    s.check("the Default tab still gets its cookie", "who=default" in text, s.line(text, "COOKIE"))


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("out", type=Path)
    parser.add_argument("--binary", default=str(ROOT / "target/debug/browser"))
    parser.add_argument("--scale", type=float, default=1.0, help="nested niri output scale")
    args = parser.parse_args()
    server = serve_fixtures()
    fixtures = f"http://127.0.0.1:{server.server_address[1]}"
    with Seat([args.binary], args.out, env={"RUST_LOG": "browser=info,warn"}, scale=args.scale) as seat:
        results = run(seat, fixtures)
        results.append({"step": "app still running at the end", "ok": seat.alive(), "seen": ""})
    server.shutdown()
    log = (args.out / "app.log").read_text(errors="replace")
    problems = [l for l in log.splitlines() if "CRITICAL" in l or "panicked" in l or "ERROR browser" in l]
    results.append({"step": "no CRITICAL, panic or error in the log", "ok": not problems, "seen": "\n".join(problems[:5])})
    linked = subprocess.run(["ldd", args.binary], capture_output=True, text=True).stdout
    gtk = [l.strip() for l in linked.splitlines() if re.search(r"gtk|gdk|adwaita", l, re.I)]
    results.append({"step": "binary links no GTK", "ok": not gtk, "seen": "\n".join(gtk)})
    imports = [l for l in log.splitlines() if "browser::presenter] imported" in l]
    results.append({"step": "frames reach the surface as imported DMA-BUFs", "ok": bool(imports), "seen": "\n".join(imports[:2])})
    (args.out / "results.json").write_text(json.dumps(results, indent=2))
    failed = [r["step"] for r in results if not r["ok"]]
    print(f"{len(results) - len(failed)}/{len(results)} passed")
    raise SystemExit(1 if failed else 0)


if __name__ == "__main__":
    main()

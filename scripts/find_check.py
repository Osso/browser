"""Check that Ctrl+F finds text in the page, in a private seat.

Run: python scripts/find_check.py FRESH_OUT [--binary PATH]
"""

import argparse
import time
from pathlib import Path

from seat import TARGET, Seat, serve_fixtures
from zoom_keys_check import seed_tabs

PAGE = """<!doctype html><meta charset=utf-8><title>{name}</title>
<body style="margin:40px;font:28px sans-serif;background:white;color:black">
<p>This domain is for use in documentation examples.</p>
<div style="height:3000px"></div>
<p>The second Documentation line is far below.</p>
<p>orchard</p></body>"""


def wait_for_text(seat, name, inside=(), outside=(), limit=10):
    deadline = time.monotonic() + limit
    while True:
        image = seat.screenshot(name)
        text = "".join(seat.text(image).split())
        if all(word.replace(" ", "") in text for word in inside) and all(
            word.replace(" ", "") not in text for word in outside
        ):
            print("PASS", name, flush=True)
            return
        if time.monotonic() > deadline:
            raise AssertionError(f"{name}: expected {inside}, not {outside}; got {text!r}; {image}")
        time.sleep(0.3)


def check(out, binary):
    pages = out / "pages"
    pages.mkdir(parents=True)
    for name in ("first", "second"):
        (pages / f"{name}.html").write_text(PAGE.format(name=name))
    with serve_fixtures(pages) as server:
        seed_tabs(out, f"http://127.0.0.1:{server.server_port}")
        with Seat([str(binary)], out, scale=1.0) as seat:
            seat.wait_for_window("browser")
            wait_for_text(seat, "page-loaded", ["documentation examples"], ["orchard"], limit=60)
            seat.key("f", ("ctrl",))
            seat.type("doc")
            wait_for_text(seat, "part-of-a-word-is-found", ["2 matches", "documentation examples"])
            seat.key("Return")
            wait_for_text(seat, "enter-scrolls-to-the-next-match", ["far below"])
            seat.key("Return", ("shift",))
            wait_for_text(seat, "shift-enter-goes-back", ["documentation examples"], ["far below"])
            seat.key("g", ("ctrl",))
            wait_for_text(seat, "ctrl-g-finds-the-next-match", ["far below"])
            seat.key("a", ("ctrl",))
            seat.type("zebra")
            wait_for_text(seat, "missing-text-is-reported", ["No matches"])
            seat.key("Escape")
            wait_for_text(seat, "escape-closes-the-bar", [], ["No matches"])
            seat.key("f", ("ctrl", "shift"))
            seat.type("second")
            wait_for_text(seat, "ctrl-shift-f-searches-the-sidebar", ["second"], ["first", "match"])


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("out", type=Path)
    parser.add_argument("--binary", type=Path, default=TARGET / "release/browser")
    args = parser.parse_args()
    check(args.out.resolve(), args.binary.resolve())

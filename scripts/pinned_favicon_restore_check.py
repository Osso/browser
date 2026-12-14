"""Check a pinned icon against a late native lookup, URL change and lazy restart."""

import argparse
import json
from http.server import ThreadingHTTPServer
from pathlib import Path
from threading import Event, Thread

from favicon_replacement_check import (
    REPLACEMENT,
    PageHandler,
    raster_data,
    wait_for_painted_icon,
    wait_for_pixels,
)
from layout import FIRST_PINNED_TILE, ROOT
from PIL import Image
from seat import Seat
from session_check import (
    close_window,
    profile_env,
    session_path,
    wait_until,
    window_state,
)


class Handler(PageHandler):
    def do_GET(self):
        if self.path == "/favicon.ico":
            self.server.requested.set()
            self.server.release.wait(timeout=20)
            self.send_error(404)
            self.server.finished.set()
        elif self.path == "/select":
            self.server.requested.wait(timeout=10)
            self.respond("text/plain", b"ok")
        elif self.path == "/route":
            self.server.finished.wait(timeout=20)
            self.respond("text/plain", b"ok")
        elif self.path == "/other":
            self.respond("text/html", b"<title>Other</title>")
        else:
            self.server.pin_requests.append(self.path)
            self.respond(
                "text/html",
                f"""<!doctype html><title>Pin</title>
<script>onload = async () => {{
    await fetch('/select');
    const icon = document.createElement('link');
    icon.rel = 'icon';
    icon.href = 'data:image/png;base64,{raster_data(REPLACEMENT, "PNG")}';
    document.head.append(icon);
    await fetch('/route');
    history.replaceState(null, '', '/changed#/route');
}};</script>""".encode(),
            )


def restored_blue_pin(seat):
    x, y = FIRST_PINNED_TILE
    with Image.open(seat.screenshot("restored-pin")) as image:
        red, green, blue = image.convert("RGB").getpixel((x, y))
    # Unloaded tiles are dimmed. The globe and background are neutral.
    return blue > green + 40 and green > red + 15


def check(out, binary, server):
    profile = out / "profile"
    session = session_path(profile)
    session.parent.mkdir(parents=True, exist_ok=True)
    origin = f"http://127.0.0.1:{server.server_port}"
    pin = {
        "id": 1,
        "panel": "tabs",
        "pinned": True,
        "url": origin + "/pin",
        "title": "Pin",
    }
    other = {"id": 2, "panel": "tabs", "url": origin + "/other", "title": "Other"}
    window = {
        "active_panel": "tabs",
        "active_tab": 1,
        "panels": [{"id": "tabs", "active_tab": 1}],
        "tabs": [pin, other],
    }
    session.write_text(json.dumps({"windows": [window]}))
    changed = origin + "/changed#/route"
    with Seat([str(binary)], out / "before", env=profile_env(profile), scale=1) as seat:
        seat.wait_for_window("browser")
        key = wait_for_pixels(session, pin["url"], REPLACEMENT, "inline")
        wait_for_painted_icon(seat, REPLACEMENT, "inline")
        assert server.requested.is_set(), "no native icon request"
        server.release.set()
        assert wait_for_pixels(session, changed, REPLACEMENT, "changed") == key
        wait_for_painted_icon(seat, REPLACEMENT, "changed")
        seat.key("Tab", ("ctrl",))

        def other_active():
            saved = window_state(profile)
            return saved["active_tab"] == saved["tabs"][1]["id"]

        wait_until(other_active, "other tab did not activate")
        close_window(seat)
    with Seat([str(binary)], out / "after", env=profile_env(profile), scale=1) as seat:
        seat.wait_for_window("browser")
        wait_until(lambda: restored_blue_pin(seat), "unloaded pin lost its blue icon")
        assert wait_for_pixels(session, changed, REPLACEMENT, "restored") == key
        assert server.pin_requests == ["/pin"], server.pin_requests
        close_window(seat)
    print(
        "PASS inline pin survived delayed native 404, route change and unloaded restart"
    )


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("out", type=Path)
    parser.add_argument("--binary", type=Path, default=ROOT / "target/debug/browser")
    args = parser.parse_args()
    with ThreadingHTTPServer(("127.0.0.1", 0), Handler) as server:
        server.requested, server.release, server.finished = Event(), Event(), Event()
        server.pin_requests = []
        Thread(target=server.serve_forever, daemon=True).start()
        try:
            check(args.out.resolve(), args.binary.resolve(), server)
        finally:
            server.release.set()
            server.shutdown()


if __name__ == "__main__":
    main()

"""Check that a pinned tab keeps its saved icon across a URL-only change and restart.

Run: python scripts/pinned_favicon_restore_check.py OUT [--binary PATH]
"""

import argparse
import base64
from collections import Counter
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import io
import json
from pathlib import Path
from threading import Event, Lock, Thread
import time

from PIL import Image

from favicon_replacement_check import raster_data, wait_for_painted_icon
from layout import ROOT
from seat import Seat
from session_check import close_window, profile_env, session_path
from session_store import read_session

COLOR = (24, 96, 232)
ICON = "data:image/png;base64," + raster_data(COLOR, "PNG")


class Handler(BaseHTTPRequestHandler):
    def do_GET(self):
        counts = self.server.counts
        with self.server.lock:
            counts[self.path.split("?")[0].split("#")[0]] += 1
        if self.path == "/checked":
            self.server.icon_checked.wait(timeout=25)
            return self.respond("text/plain", b"", 204)
        if self.path == "/changed-checked":
            self.server.changed_checked.wait(timeout=25)
            return self.respond("text/plain", b"", 204)
        if self.path == "/pin.html":
            return self.respond(
                "text/html; charset=utf-8",
                f"""<!doctype html><title>Pinned restore</title>
<link rel="icon" type="image/png" href="{ICON}">
<script>window.addEventListener('load', async () => {{
  await fetch('/checked');
  history.replaceState(null, '', '/changed.html#/route');
  await fetch('/changed-checked');
}});</script><p>Pinned fixture</p>""".encode(),
            )
        if self.path == "/other.html":
            return self.respond(
                "text/html", b"<!doctype html><title>Other</title><p>Other</p>"
            )
        if self.path == "/changed.html":
            return self.respond(
                "text/html",
                b"<!doctype html><title>Changed</title><p>Changed</p>",
            )
        return self.send_error(404)

    def respond(self, content_type, body, status=200):
        self.send_response(status)
        self.send_header("Content-Type", content_type)
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def log_message(self, *_args):
        pass


def pin_tab(profile):
    return next(
        tab
        for tab in read_session(session_path(profile))["windows"][0]["tabs"]
        if tab["pinned"]
    )


def icon_matches(profile, key):
    icon = session_path(profile).parent / "session-icons" / f"{key}.png"
    with Image.open(icon) as image:
        colors = image.convert("RGB").getcolors(32 * 32) or []
    return any(color == COLOR and count >= 32 * 32 * 0.9 for count, color in colors)


def wait_until(predicate, message, timeout=15):
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        try:
            if result := predicate():
                return result
        except (FileNotFoundError, IndexError, KeyError, StopIteration, OSError):
            pass
        time.sleep(0.1)
    raise AssertionError(message)


def wait_saved_icon(profile, expected_url):
    def saved():
        tab = pin_tab(profile)
        if tab["pinned"] and tab["url"] == expected_url and tab.get("favicon_key"):
            key = tab["favicon_key"]
            return key if icon_matches(profile, key) else None
        return None

    return wait_until(
        saved, f"pinned icon not saved for {expected_url}; see {session_path(profile)}"
    )


def check(out, binary):
    profile = out / "profile"
    initial = session_path(profile)
    initial.parent.mkdir(parents=True, exist_ok=True)
    image_bytes = base64.b64decode(ICON.split(",", 1)[1])
    assert Image.open(io.BytesIO(image_bytes)).getpixel((0, 0)) == COLOR

    with ThreadingHTTPServer(("127.0.0.1", 0), Handler) as server:
        server.counts = Counter()
        server.lock = Lock()
        server.icon_checked = Event()
        server.changed_checked = Event()
        Thread(target=server.serve_forever, daemon=True).start()
        try:
            origin = f"http://127.0.0.1:{server.server_port}"
            pin_url = origin + "/pin.html"
            changed_url = origin + "/changed.html#/route"
            other_url = origin + "/other.html"
            initial.write_text(
                json.dumps(
                    {
                        "windows": [
                            {
                                "active_panel": "tabs",
                                "active_tab": 1,
                                "panels": [{"id": "tabs", "active_tab": 1}],
                                "tabs": [
                                    {
                                        "id": 1,
                                        "panel": "tabs",
                                        "pinned": True,
                                        "url": pin_url,
                                        "title": "Pinned restore",
                                    }
                                ],
                            }
                        ]
                    }
                )
            )
            with Seat(
                [str(binary)], out / "before", env=profile_env(profile), scale=1
            ) as seat:
                seat.wait_for_window("browser")
                key = wait_saved_icon(profile, pin_url)
                wait_for_painted_icon(seat, COLOR, "initial-pin")
                server.icon_checked.set()
                wait_until(
                    lambda: (
                        pin_tab(profile)["url"] == changed_url
                        and pin_tab(profile)["favicon_key"] == key
                    ),
                    "replaceState did not save the new URL with the same icon key",
                )
                wait_for_painted_icon(seat, COLOR, "route-changed-pin")
                assert icon_matches(profile, key), (
                    "saved icon changed after route change"
                )
                assert (
                    server.counts["/pin.html"] == 1
                    and not server.counts["/changed.html"]
                ), f"route change reloaded the pin: {dict(server.counts)}"
                server.changed_checked.set()

                seat.key("t", ("ctrl",))
                seat.navigate(other_url)
                window = read_session(session_path(profile))["windows"][0]
                other = next(
                    tab
                    for tab in window["tabs"]
                    if tab["url"] == other_url and not tab["pinned"]
                )
                wait_until(
                    lambda: (
                        read_session(session_path(profile))["windows"][0]["active_tab"]
                        == other["id"]
                        and pin_tab(profile)["favicon_key"] == key
                    ),
                    "the other tab did not become active with the pin icon intact",
                )
                wait_for_painted_icon(seat, COLOR, "inactive-pin")
                before_restart = dict(server.counts)
                close_window(seat)

            with Seat(
                [str(binary)], out / "after", env=profile_env(profile), scale=1
            ) as seat:
                seat.wait_for_window("browser")
                wait_for_painted_icon(seat, COLOR, "restored-unloaded-pin")
                tab = pin_tab(profile)
                assert tab["pinned"] and tab["url"] == changed_url, tab
                assert tab["favicon_key"] == key, (key, tab)
                assert icon_matches(profile, key), "restored saved icon pixels differ"
                assert (
                    dict(server.counts)["/pin.html"]
                    == before_restart.get("/pin.html", 0)
                    and not server.counts["/changed.html"]
                ), (
                    f"restart reloaded the pin: before={before_restart} "
                    f"now={dict(server.counts)}"
                )
        finally:
            server.icon_checked.set()
            server.changed_checked.set()
            server.shutdown()
    print(f"PASS pinned icon {key} survived replaceState and unloaded restart")


def default_binary():
    release = ROOT / "target/release/browser"
    return release if release.is_file() else ROOT / "target/debug/browser"


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("out", type=Path)
    parser.add_argument("--binary", type=Path, default=default_binary())
    args = parser.parse_args()
    check(args.out.resolve(), args.binary.resolve())


if __name__ == "__main__":
    main()

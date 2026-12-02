"""Check that a pinned tab stores the pixels from a replaced data-URL favicon.

Run: python scripts/favicon_replacement_check.py OUT [--binary PATH]
Build the browser and scripts/vpointer example first.
"""

import argparse
import base64
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import io
import json
from pathlib import Path
import threading
import time
from urllib.parse import quote

from PIL import Image

from layout import FIRST_PINNED_TILE, ROOT
from seat import Seat

SVG_COLOR = (17, 156, 87)
INITIAL = (232, 48, 48)
REPLACEMENT = (24, 96, 232)


JPEG_COLOR = (64, 64, 64)


def raster_data(color, format):
    image = Image.new("RGB", (32, 32), color)
    output = io.BytesIO()
    image.save(output, format=format)
    return base64.b64encode(output.getvalue()).decode("ascii")


class PageHandler(BaseHTTPRequestHandler):
    def do_GET(self):
        if self.path in self.server.checked:
            self.server.checked[self.path].wait(timeout=25)
            self.send_response(204)
            self.end_headers()
            return
        svg = '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 32 32"><path fill="#119c57" d="M0 0h32v32H0z"/></svg>'
        body = f"""<!doctype html>
<title>Favicon replacement</title>
<link rel="icon" type="image/svg+xml" href="data:image/svg+xml,{quote(svg, safe="")}">
<script>
window.addEventListener('load', async () => {{
  await fetch('/svg-checked');
  const original = document.querySelector('link[rel="icon"]');
  original.type = 'image/jpeg';
  original.href = 'data:image/jpeg;base64,{raster_data(JPEG_COLOR, "JPEG")}';
  history.replaceState(null, '', '#/login');
  await fetch('/jpeg-checked');
  const link = document.createElement('link');
  link.rel = 'icon';
  link.href = 'data:image/png;base64,{raster_data(INITIAL, "PNG")}';
  document.head.append(link);
  await fetch('/png-checked');
  link.href = 'data:image/png;base64,{raster_data(REPLACEMENT, "PNG")}';
}});
</script>
<p>Favicon replacement fixture</p>""".encode()
        self.send_response(200)
        self.send_header("Content-Type", "text/html; charset=utf-8")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def log_message(self, *_args):
        pass


def wait_for_pixels(session_path, expected, label, timeout=15):
    deadline = time.monotonic() + timeout
    last_key = None
    while time.monotonic() < deadline:
        try:
            saved = json.loads(session_path.read_text())
            tab = saved["windows"][0]["tabs"][0]
            last_key = tab.get("favicon_key")
            if tab.get("pinned") and last_key:
                icon = session_path.parent / "session-icons" / f"{last_key}.png"
                with Image.open(icon) as image:
                    colors = image.convert("RGB").getcolors(32 * 32) or []
                if any(
                    color == expected and count >= 32 * 32 * 0.9
                    for count, color in colors
                ):
                    return last_key
        except (FileNotFoundError, json.JSONDecodeError, KeyError):
            pass
        time.sleep(0.1)
    raise AssertionError(f"{label} favicon pixels not saved; last key: {last_key}")


def wait_for_painted_icon(seat, expected, label):
    x, y = FIRST_PINNED_TILE
    deadline = time.monotonic() + 8
    while True:
        screenshot = seat.screenshot(f"{label}-tab")
        with Image.open(screenshot) as screen:
            center = screen.crop((x - 3, y - 3, x + 3, y + 3)).convert("RGB")
            if center.getcolors() == [(36, expected)]:
                return
        if time.monotonic() >= deadline:
            raise AssertionError(
                f"expected {expected} at the center of the pin; see {screenshot}"
            )
        time.sleep(0.1)


def check(out, binary):
    out.mkdir(parents=True, exist_ok=True)
    with ThreadingHTTPServer(("127.0.0.1", 0), PageHandler) as server:
        server.checked = {
            path: threading.Event()
            for path in ("/svg-checked", "/jpeg-checked", "/png-checked")
        }
        thread = threading.Thread(target=server.serve_forever, daemon=True)
        thread.start()
        url = f"http://127.0.0.1:{server.server_port}/management.html#/"
        session_path = out / "data/browser/session.json"
        session_path.parent.mkdir(parents=True, exist_ok=True)
        session_path.write_text(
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
                                    "url": url,
                                    "title": "Favicon replacement",
                                }
                            ],
                        }
                    ]
                }
            )
        )
        try:
            with Seat([str(binary)], out, scale=1.0) as seat:
                seat.wait_for_window("browser")
                wait_for_pixels(session_path, SVG_COLOR, "static SVG")
                wait_for_painted_icon(seat, SVG_COLOR, "svg")
                server.checked["/svg-checked"].set()
                wait_for_pixels(session_path, JPEG_COLOR, "script-selected JPEG")
                server.checked["/jpeg-checked"].set()
                initial_key = wait_for_pixels(session_path, INITIAL, "initial")
                wait_for_painted_icon(seat, INITIAL, "initial-png")
                server.checked["/png-checked"].set()
                replacement_key = wait_for_pixels(
                    session_path, REPLACEMENT, "replacement"
                )
                wait_for_painted_icon(seat, REPLACEMENT, "replacement-png")
                if initial_key == replacement_key:
                    raise AssertionError(
                        "replacing the favicon did not update the saved icon"
                    )
        finally:
            for event in server.checked.values():
                event.set()
            server.shutdown()
    print(
        f"PASS pinned favicon pixels changed; session icon keys: {initial_key} -> {replacement_key}"
    )


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("out", type=Path)
    parser.add_argument("--binary", type=Path, default=ROOT / "target/debug/browser")
    args = parser.parse_args()
    check(args.out.resolve(), args.binary.resolve())


if __name__ == "__main__":
    main()

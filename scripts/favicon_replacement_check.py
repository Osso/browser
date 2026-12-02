"""Check that a pinned tab stores the pixels from a replaced data-URL favicon.

Run: python scripts/favicon_replacement_check.py OUT [--binary PATH]
Build the browser and scripts/vpointer example first.
"""

import argparse
import base64
from contextlib import closing
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import io
import json
from pathlib import Path
import threading
import time

from PIL import Image

from layout import ROOT
from seat import Seat

INITIAL = (232, 48, 48)
REPLACEMENT = (24, 96, 232)


def png_data(color):
    image = Image.new("RGBA", (32, 32), (*color, 255))
    output = io.BytesIO()
    image.save(output, format="PNG")
    return base64.b64encode(output.getvalue()).decode("ascii")


class PageHandler(BaseHTTPRequestHandler):
    def do_GET(self):
        body = f"""<!doctype html>
<title>Favicon replacement</title>
<script>
window.addEventListener('load', () => setTimeout(() => {{
  const link = document.createElement('link');
  link.rel = 'icon';
  link.href = 'data:image/png;base64,{png_data(INITIAL)}';
  document.head.append(link);
  setTimeout(() => {{
    link.href = 'data:image/png;base64,{png_data(REPLACEMENT)}';
  }}, 1200);
}}, 500));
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
                    pixels = list(image.convert("RGB").getdata())
                if len(pixels) >= 16 and pixels.count(expected) >= len(pixels) * 0.9:
                    return last_key
        except (FileNotFoundError, json.JSONDecodeError, KeyError):
            pass
        time.sleep(0.1)
    raise AssertionError(f"{label} favicon pixels not saved; last key: {last_key}")


def check(out, binary):
    out.mkdir(parents=True, exist_ok=True)
    with closing(ThreadingHTTPServer(("127.0.0.1", 0), PageHandler)) as server:
        thread = threading.Thread(target=server.serve_forever, daemon=True)
        thread.start()
        url = f"http://127.0.0.1:{server.server_port}/"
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
                initial_key = wait_for_pixels(session_path, INITIAL, "initial")
                replacement_key = wait_for_pixels(
                    session_path, REPLACEMENT, "replacement"
                )
                if initial_key == replacement_key:
                    raise AssertionError(
                        "replacing the favicon did not update the saved icon"
                    )
        finally:
            server.shutdown()
            server.server_close()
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

"""Send SIGTERM while a synthetic page cannot respond to WebKit's input ping."""

import argparse
import json
import os
import signal
import tempfile
import time
from pathlib import Path

from seat import Seat, executable_path, serve_fixtures
from session_store import read_session

PAGE = """<!doctype html><script>
addEventListener('load', () => setTimeout(() => {
    document.title = 'Busy fixture';
    const end = performance.now() + 30000;
    while (performance.now() < end) {}
}, 100));
</script>"""


def wait_for_busy_page(seat):
    deadline = time.monotonic() + 10
    while time.monotonic() < deadline:
        window = json.loads(seat.run("niri", "msg", "--json", "focused-window"))
        if (
            window
            and window["app_id"] == "browser"
            and "Busy fixture" in window["title"]
        ):
            return window["pid"]
        time.sleep(0.1)
    raise AssertionError("busy fixture did not load")


def check(binary, root):
    site = root / "site"
    site.mkdir()
    (site / "index.html").write_text(PAGE)
    with (
        serve_fixtures(site) as server,
        Seat(
            [str(binary)], root, env={"HOME": str(root)}, renderer="pixman", scale=1
        ) as seat,
    ):
        seat.wait_for_window("browser")
        url = f"http://127.0.0.1:{server.server_port}/"
        seat.navigate(url)
        pid = wait_for_busy_page(seat)
        seat.key("a")
        # Give WPE's input responsiveness timer time to mark the process unresponsive.
        time.sleep(5)
        started = time.monotonic()
        os.kill(pid, signal.SIGTERM)
        seat.wait_for_app_exit()
        elapsed = time.monotonic() - started
        session = read_session(root / "data/browser")
        if session["windows"][0]["tabs"][0]["url"] != url:
            raise AssertionError("quit lost the busy tab")
        print(f"SIGTERM: exit 0 after {elapsed:.3f}s; busy tab saved")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=executable_path)
    args = parser.parse_args()
    with tempfile.TemporaryDirectory() as directory:
        check(args.binary, Path(directory))

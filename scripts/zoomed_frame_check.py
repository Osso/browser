"""A frame that a script adds with `position: absolute` must get its size at a larger text scale.

The text scale is the page zoom.
Run: BROWSER_SEAT_TEXT_SCALE=1.35 python scripts/zoomed_frame_check.py OUT [--binary PATH]
"""

import argparse
import json
from pathlib import Path

from background_tab_check import Signer
from layout import TEXT_SCALE
from seat import TARGET, Seat, serve_fixtures
from tab_owner_check import Sessions

PAGE = """<!doctype html><title>Loading</title>
<div id=box style="position:relative;width:400px;height:300px"></div>
<script>
setTimeout(() => {
  const frame = document.createElement('iframe');
  frame.style = 'position:absolute;left:0;top:0;width:100%;height:100%;border:0';
  box.append(frame);
  frame.srcdoc = 'Bank';
  setTimeout(() => {
    document.body.dataset.size = `${frame.clientWidth}x${frame.clientHeight}`;
    document.title = 'Measured';
  }, 500);
}, 300);
</script>"""


def check(out, binary):
    web = out / "web"
    web.mkdir(parents=True)
    (web / "frame.html").write_text(PAGE)
    signer = Signer(out, out / "config")
    with (
        serve_fixtures(web) as server,
        Seat([str(binary)], out, renderer="gles2", scale=1) as seat,
    ):
        sessions = Sessions(seat.runtime / "browser/shared-tab.sock", signer)
        url = f"http://localhost:{server.server_port}/frame.html"
        tab = json.loads(sessions.call("a", "new", 0, url))["id"]
        sessions.wait_title("a", tab, "Measured")
        ratio = float(sessions.call("a", "eval", tab, "devicePixelRatio"))
        assert abs(ratio - TEXT_SCALE) < 0.01, f"the page is not zoomed: {ratio}"
        size = sessions.call("a", "eval", tab, "document.body.dataset.size")
        assert "400x300" in size, f"the frame has the size {size}"
        print("PASS a positioned frame has its size in a zoomed page", flush=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("out", type=Path)
    parser.add_argument("--binary", type=Path, default=TARGET / "release/browser")
    args = parser.parse_args()
    if TEXT_SCALE == 1.0:
        parser.error("use BROWSER_SEAT_TEXT_SCALE=1.35")
    check(args.out.resolve(), args.binary.resolve())


if __name__ == "__main__":
    main()

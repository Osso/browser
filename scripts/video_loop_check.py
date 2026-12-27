"""Verify that a page stays responsive when a muted, looping video starts out of view and moves in,
and that such a video plays again after its end.

From scripts/: python video_loop_check.py OUT [--binary BROWSER] [--engine HALCYON] [--no-loop]
HALCYON is mounted over the installed engine for the browser under test only. A hang leaves the
stacks of all threads of the page process in OUT.
"""

import argparse
import json
import os
import re
import subprocess
from contextlib import contextmanager
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from queue import Empty, Queue
from threading import Thread

from print_check import INSTALLED_ENGINE
from seat import Seat
from session_check import profile_env
from sidebar_check import require
from site_data_check import process_tree

ROOT = Path(__file__).resolve().parent.parent
ATTEMPTS = 40
CLIP_SECONDS = 6
PAGE = """<!DOCTYPE html><title>Video</title>
<video id="v" muted %s playsinline preload="auto" src="/clip.mp4"
 style="position:absolute;top:5000px;left:0;width:320px;height:180px"></video>
<script>
const attempt = Number(new URLSearchParams(location.search).get("attempt") ?? 0);
const report = (state) => fetch("/report", { method: "POST", body: JSON.stringify({ attempt, state }) });
v.addEventListener("canplay", () => {
  v.play().catch(() => {});
  const end = performance.now() + (attempt %% 8) * 10;
  while (performance.now() < end);
  v.style.top = "0";
  v.offsetHeight;
  setTimeout(() => {
    v.style.top = "5000px";
    setTimeout(() => {
      v.style.top = "0";
      setTimeout(async () => {
        await report(v.currentTime > 0 ? "plays" : "stands");
        if (attempt + 1 < %d) location.replace(`/?attempt=${attempt + 1}`);
      }, 400);
    }, 150);
  }, 250);
}, { once: true });
</script>"""
LOOPS = """<!DOCTYPE html><title>Loops</title>
<video id="v" muted loop autoplay playsinline src="/clip.mp4" style="width:320px;height:180px"></video>
<script>
let last = 0, restarts = 0, late = 0;
const timer = setInterval(() => {
  if (v.currentTime < last - 1) restarts++;
  last = v.currentTime;
  late = Math.max(late, last);
  if (restarts < 3) return;
  clearInterval(timer);
  fetch("/report", { method: "POST", body: JSON.stringify({ restarts, late, state: v.paused ? "paused" : "plays" }) });
}, 50);
</script>"""


class Handler(BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"

    def do_GET(self):
        if self.path.startswith("/clip.mp4"):
            self.send_clip()
        elif self.path == "/loops":
            self.send_body(200, "text/html; charset=utf-8", LOOPS.encode())
        elif self.path == "/" or self.path.startswith("/?"):
            self.send_body(200, "text/html; charset=utf-8", self.server.page.encode())
        else:
            self.send_body(404, "text/plain", b"")

    def send_clip(self):
        clip = self.server.clip
        span = re.fullmatch(r"bytes=(\d+)-(\d*)", self.headers.get("Range", ""))
        if span is None:
            self.send_body(200, "video/mp4", clip)
            return
        start = int(span[1])
        end = min(int(span[2] or len(clip) - 1), len(clip) - 1)
        self.send_body(206, "video/mp4", clip[start:end + 1], f"bytes {start}-{end}/{len(clip)}")

    def send_body(self, status, kind, body, content_range=None):
        self.send_response(status)
        self.send_header("Content-Type", kind)
        self.send_header("Content-Length", str(len(body)))
        self.send_header("Accept-Ranges", "bytes")
        self.send_header("Cache-Control", "no-store")
        if content_range:
            self.send_header("Content-Range", content_range)
        self.end_headers()
        self.wfile.write(body)

    def do_POST(self):
        self.server.reports.put(json.loads(self.rfile.read(int(self.headers["Content-Length"]))))
        self.send_body(204, "text/plain", b"")

    def log_message(self, *_):
        return


@contextmanager
def video_site(clip, loop):
    with ThreadingHTTPServer(("127.0.0.1", 0), Handler) as server:
        server.clip, server.page, server.reports = clip, PAGE % ("loop" if loop else "", ATTEMPTS), Queue()
        server.daemon_threads = True
        Thread(target=server.serve_forever, daemon=True).start()
        try:
            yield server
        finally:
            server.shutdown()


def make_clip(path):
    subprocess.run(["ffmpeg", "-v", "error", "-y", "-f", "lavfi", "-i", f"testsrc2=size=640x360:rate=30:duration={CLIP_SECONDS}",
                    "-c:v", "libx264", "-pix_fmt", "yuv420p", "-movflags", "+faststart", str(path)], check=True)
    return path.read_bytes()


def record_stacks(private, out):
    """Writes the stacks of the page processes and returns the files."""
    (browser,) = {window["pid"] for window in json.loads(private.run("niri", "msg", "--json", "windows"))
                  if window["app_id"] == "browser"}
    files = []
    for pid in process_tree(browser):
        if Path(f"/proc/{pid}/comm").read_text().startswith("WPEWebProcess"):
            files.append(out / f"stacks-{pid}.txt")
            with files[-1].open("w") as file:
                subprocess.run(["eu-stack", "-p", str(pid)], stdout=file, stderr=subprocess.STDOUT, timeout=120)
    return files


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("out", type=Path)
    target = Path(os.environ.get("CARGO_TARGET_DIR", ROOT / "target"))
    parser.add_argument("--binary", type=Path, default=target / "debug/browser")
    parser.add_argument("--engine", type=Path, default=INSTALLED_ENGINE)
    parser.add_argument("--no-loop", action="store_true", help="play the video once, as a control")
    args = parser.parse_args()
    out = args.out.resolve()
    out.mkdir(parents=True)
    clip = make_clip(out / "clip.mp4")
    command = ["bwrap", "--dev-bind", "/", "/", "--bind", str(args.engine.resolve()), str(INSTALLED_ENGINE),
               str(args.binary.resolve())]
    env = {**profile_env(out / "profile"), "LD_LIBRARY_PATH": str(INSTALLED_ENGINE / "lib")}
    with video_site(clip, not args.no_loop) as server, Seat(command, out / "seat", env=env, scale=1) as private:
        private.wait_for_window("browser")
        private.navigate(f"http://127.0.0.1:{server.server_port}/")
        states = []
        for attempt in range(ATTEMPTS):
            try:
                states.append(server.reports.get(timeout=15)["state"])
            except Empty:
                raise AssertionError(f"attempt {attempt}: the page hangs; {record_stacks(private, out)}") from None
        private.navigate(f"http://127.0.0.1:{server.server_port}/loops")
        try:
            loops = server.reports.get(timeout=6 * CLIP_SECONDS)
        except Empty:
            raise AssertionError("the video did not play again three times") from None
    require(loops["state"] == "plays" and loops["late"] > CLIP_SECONDS - 0.5, f"the end is missing: {loops}")
    require(states.count("plays") == ATTEMPTS, f"the video did not play: {states}")
    print(f"PASS {ATTEMPTS} videos start in view")
    print("PASS a looping video plays to its end and starts again")


if __name__ == "__main__":
    main()

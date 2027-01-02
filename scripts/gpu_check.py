"""GPU features and hardware video decode, in the private seat.

Checks that WebGL, WebGL2 and WebGPU are available in the installed
Halcyon engine, and that H.264, VP9 and AV1 clips play through VA-API decoders (`va*dec`, from the gst-plugin-va package).
Prints the web process CPU while a clip plays.

    python scripts/gpu_check.py /tmp/browser-gpu [binary]

Needs ffmpeg with libx264, libvpx and libsvtav1 to make the clips.
"""

import argparse
import re
import subprocess
import tempfile
import time
from pathlib import Path

from halcyon import ENGINE_ENV
from layout import ROOT
from perf import browser_executable, find_app, sample_cpu
from seat import Seat, serve_fixtures
CLIPS = {
    "h264.mp4": ["-c:v", "libx264"],
    "vp9.webm": ["-c:v", "libvpx-vp9", "-b:v", "1M", "-deadline", "realtime"],
    "av1.webm": ["-c:v", "libsvtav1"],
}
DECODERS = {"h264.mp4": "vah264dec", "vp9.webm": "vavp9dec", "av1.webm": "vaav1dec"}


def make_clips(directory: Path):
    directory.mkdir(parents=True, exist_ok=True)
    source = ["-f", "lavfi", "-i", "testsrc2=size=1280x720:rate=30", "-t", "20", "-pix_fmt", "yuv420p"]
    for name, codec in CLIPS.items():
        destination = directory / name
        if destination.exists():
            continue
        with tempfile.TemporaryDirectory(dir=directory) as staging:
            pending = Path(staging) / name
            subprocess.run(
                ["ffmpeg", "-loglevel", "error", "-y", *source, *codec, str(pending)],
                check=True,
            )
            pending.replace(destination)


class Checks:
    def __init__(self):
        self.failed = 0

    def check(self, name: str, ok: bool, detail: str = ""):
        print(("PASS " if ok else "FAIL ") + name + ("" if ok else f"  [{detail[:200]!r}]"))
        self.failed += not ok


parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument(
    "out", type=Path, help="directory for clips, screenshots, and the app log"
)
parser.add_argument(
    "binary",
    nargs="?",
    default=str(ROOT / "target/release/browser"),
    help="browser executable (default: target/release/browser)",
)
args = parser.parse_args()
out = args.out
binary = browser_executable(parser, args.binary)
make_clips(out / "clips")
env = {**ENGINE_ENV, "RUST_LOG": "browser=info,warn", "GST_DEBUG": "GST_ELEMENT_FACTORY:4", "GST_DEBUG_NO_COLOR": "1"}
checks = Checks()
with (
    serve_fixtures() as fixtures,
    serve_fixtures(out / "clips") as clips,
    Seat([binary], out, env=env, scale=1.0) as seat,
):
    seat.wait_for_window("browser")
    seat.navigate(f"http://127.0.0.1:{fixtures.server_port}/gpu.html")
    time.sleep(4)
    text = seat.text(seat.screenshot("gpu")).upper()
    checks.check("WebGL is available", "WEBGL YES" in text, text)
    checks.check("WebGL2 is available", "WEBGL2 YES" in text, text)
    checks.check("WebGPU is available", "WEBGPU YES" in text, text)
    browser_pid = find_app(seat, binary)
    for clip, decoder in DECODERS.items():
        log = out / "app.log"
        offset = log.stat().st_size
        # A distinct document replaces the previous player instead of leaving it looping in another tab.
        seat.navigate(
            f"http://127.0.0.1:{fixtures.server_port}/video.html?clip={clip}#http://127.0.0.1:{clips.server_port}/{clip}"
        )
        time.sleep(6)
        usage = sample_cpu(browser_pid, 3.0)
        if "WPEWebProcess" not in usage:
            raise RuntimeError(
                f"no web process CPU sample for {clip} in this test browser"
            )
        cpu = usage["WPEWebProcess"]
        text = seat.text(seat.screenshot(clip))
        checks.check(f"{clip} plays at 1280x720", "STATE PLAYING" in text.upper(), text)
        print(f"     web process CPU while playing {clip}: {cpu:.1f}% of one core")
        with log.open("rb") as stream:
            stream.seek(offset)
            created = set(
                re.findall(
                    r'creating element "([^"]+)"',
                    stream.read().decode(errors="replace"),
                )
            )
        checks.check(
            f"{clip} decodes with {decoder}",
            decoder in created,
            " ".join(sorted(created)),
        )
raise SystemExit(1 if checks.failed else 0)

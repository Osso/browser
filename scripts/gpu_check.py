"""GPU features and hardware video decode, in the private seat.

Checks that WebGL and WebGL2 are available, that `navigator.gpu` is absent
(this WebKit build has no WebGPU backend), and that H.264, VP9 and AV1 clips
play through VA-API decoders (`va*dec`, from the gst-plugin-va package).
Prints the web process CPU while a clip plays.

    python scripts/gpu_check.py /tmp/browser-gpu [binary]

Needs ffmpeg with libx264, libvpx and libsvtav1 to make the clips.
"""

import os
import re
import subprocess
import sys
import tempfile
import time
from pathlib import Path

from layout import ROOT
from seat import Seat, serve_fixtures
CLIPS = {
    "h264.mp4": ["-c:v", "libx264"],
    "vp9.webm": ["-c:v", "libvpx-vp9", "-b:v", "1M", "-deadline", "realtime"],
    "av1.webm": ["-c:v", "libsvtav1"],
}
DECODERS = {"h264.mp4": "vah264dec", "vp9.webm": "vavp9dec", "av1.webm": "vaav1dec"}
HZ = os.sysconf("SC_CLK_TCK")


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


def process_ticks(pid: str) -> int:
    fields = Path(f"/proc/{pid}/stat").read_bytes().rsplit(b")", 1)[1].split()
    return int(fields[11]) + int(fields[12])


def web_process_cpu(seconds: float) -> float:
    """Percent of one core used by every WPEWebProcess started by this check."""
    pids = [p.name for p in Path("/proc").iterdir() if p.name.isdigit() and is_new_web_process(p)]
    started = time.monotonic()
    before = {pid: process_ticks(pid) for pid in pids}
    time.sleep(seconds)
    spent_ticks = sum(process_ticks(pid) - before[pid] for pid in pids)
    elapsed = time.monotonic() - started
    return spent_ticks / HZ / elapsed * 100


def is_new_web_process(proc: Path) -> bool:
    try:
        if b"WPEWebProcess" not in (proc / "cmdline").read_bytes():
            return False
        started = int((proc / "stat").read_bytes().rsplit(b")", 1)[1].split()[19]) / HZ
    except OSError:
        return False
    uptime = float(Path("/proc/uptime").read_text().split()[0])
    return uptime - started < time.time() - START


class Checks:
    def __init__(self):
        self.failed = 0

    def check(self, name: str, ok: bool, detail: str = ""):
        print(("PASS " if ok else "FAIL ") + name + ("" if ok else f"  [{detail[:200]!r}]"))
        self.failed += not ok


START = time.time()
out = Path(sys.argv[1])
binary = sys.argv[2] if len(sys.argv) > 2 else str(ROOT / "target/release/browser")
make_clips(out / "clips")
fixtures, clips = serve_fixtures(), serve_fixtures(out / "clips")
env = {"RUST_LOG": "browser=info,warn", "GST_DEBUG": "GST_ELEMENT_FACTORY:4", "GST_DEBUG_NO_COLOR": "1"}
checks = Checks()
with Seat([binary], out, env=env, scale=1.0) as seat:
    time.sleep(4)
    seat.type(f"http://127.0.0.1:{fixtures.server_port}/gpu.html")
    seat.key("Return")
    time.sleep(4)
    text = seat.text(seat.screenshot("gpu")).upper()
    checks.check("WebGL is available", "WEBGL YES" in text, text)
    checks.check("WebGL2 is available", "WEBGL2 YES" in text, text)
    checks.check("navigator.gpu is absent", "WEBGPU NO" in text, text)
    for clip in CLIPS:
        seat.key("t", ("ctrl",))
        time.sleep(1)
        seat.type(f"http://127.0.0.1:{fixtures.server_port}/video.html#http://127.0.0.1:{clips.server_port}/{clip}")
        seat.key("Return")
        time.sleep(6)
        cpu = web_process_cpu(3.0)
        text = seat.text(seat.screenshot(clip))
        checks.check(f"{clip} plays at 1280x720", "STATE PLAYING" in text.upper(), text)
        print(f"     web process CPU while playing {clip}: {cpu:.1f}% of one core")
fixtures.shutdown()
clips.shutdown()
created = set(re.findall(r'creating element "([^"]+)"', (out / "app.log").read_text(errors="replace")))
for clip, decoder in DECODERS.items():
    checks.check(f"{clip} decodes with {decoder}", decoder in created, " ".join(sorted(created)))
sys.exit(1 if checks.failed else 0)

"""Exercise WebAudio and the tab-row audio control in a private seat.

usage: python scripts/audio_check.py OUT_DIR [--binary PATH]
Build first: cargo build --release --bins; cargo build --bins --examples
Each check saves its final screenshot and the engine's Audio event readback.
"""

import argparse
import io
import json
import re
import subprocess
import time
from pathlib import Path

from PIL import Image

from layout import (
    ROOT, AUDIO_BADGE, AUDIO_BADGE_CLICK, AUDIO_BACKGROUND, AUDIO_ICON_SIZE,
    PAGE_X, PAGE_MIDDLE,
)
from seat import Seat, serve_fixtures

AUDIO_EVENT = re.compile(r"Audio \{ tab: 0, playing: (true|false), muted: (true|false) \}")


def icon_mask(name: str) -> list[float]:
    """Rasterize the actual 12px icon; compare its alpha mask to the screenshot."""
    svg = ROOT / "assets/icons" / f"{name}-badge.svg"
    png = subprocess.run(
        ["rsvg-convert", "-w", str(AUDIO_ICON_SIZE), "-h", str(AUDIO_ICON_SIZE), str(svg)],
        capture_output=True, check=True,
    ).stdout
    with Image.open(io.BytesIO(png)) as image:
        return [value / 255 for value in image.convert("RGBA").getchannel("A").tobytes()]


class AudioCheck:
    def __init__(self, seat: Seat):
        self.seat = seat
        self.log = seat.out / "app.log"
        self.masks = {name: icon_mask(name) for name in ("loud", "mute")}
        self.results = []
        self.image = None

    def offset(self) -> int:
        return len(self.log.read_text(errors="replace"))

    def state(self, offset: int) -> tuple[str, str] | None:
        events = AUDIO_EVENT.findall(self.log.read_text(errors="replace")[offset:])
        return events[-1] if events else None

    def badge(self) -> tuple[str, dict[str, float]]:
        with Image.open(self.image) as image:
            gray = image.convert("L")
            background = gray.getpixel(AUDIO_BACKGROUND)
            samples = gray.crop(AUDIO_BADGE).tobytes()
            actual = [max(0, (value - background) / (255 - background)) for value in samples]
        errors = {
            name: round(sum(abs(a - b) for a, b in zip(actual, mask)) / len(mask), 3)
            for name, mask in self.masks.items()
        }
        best, other = sorted(errors, key=errors.get)
        # Permit antialiasing differences, but reject ambiguous matches.
        match = errors[best] < 0.15 and errors[other] - errors[best] > 0.04
        return best if match else "none", errors

    def observe(self, offset: int) -> dict:
        badge, errors = self.badge()
        return {
            "text": self.seat.text(self.image).upper(),
            "audio_event": self.state(offset),
            "badge": badge,
            "icon_errors": errors,
        }

    def check(self, name, predicate, *, offset=0, timeout=15):
        deadline = time.monotonic() + timeout
        while True:
            self.image = self.seat.screenshot(name)
            seen = self.observe(offset)
            ok = bool(predicate(seen))
            if ok or time.monotonic() >= deadline:
                break
            time.sleep(0.25)
        self.results.append({"step": name, "ok": ok, "seen": seen, "screenshot": str(self.image)})
        print(f"{'PASS' if ok else 'FAIL'} {name}: {seen['audio_event']}, "
              f"badge={seen['badge']}, errors={seen['icon_errors']}; {self.image}", flush=True)
        return ok

    def click_word(self, word: str):
        position = self.seat.find_text(self.image, word)
        if position and position[0] >= PAGE_X:
            self.seat.click(*position)
        else:
            print(f"Page control {word!r} not found in {self.image}", flush=True)
        self.seat.move(*PAGE_MIDDLE)

    def toggle(self, muted: bool, enabled: bool):
        name = "mute" if muted else "unmute"
        offset = self.offset()
        if enabled:
            self.seat.click(*AUDIO_BADGE_CLICK)
            self.seat.move(*PAGE_MIDDLE)
        return self.check(
            name,
            lambda seen: enabled and seen["audio_event"] is not None
            and seen["audio_event"][1] == str(muted).lower()
            and seen["badge"] == ("mute" if muted else "loud"),
            offset=offset, timeout=15 if enabled else 0,
        )


def run(seat: Seat, url: str) -> list:
    check = AudioCheck(seat)
    check.check("window-ready", lambda seen: "NEW TAB" in seen["text"])
    seat.key("l", ("ctrl",))
    seat.type(url)
    seat.key("Return")
    ready = check.check(
        "fixture-ready", lambda seen: "AUDIO READY" in seen["text"]
        and seen["audio_event"] == ("false", "false") and seen["badge"] == "none",
    )
    offset = check.offset()
    if ready:
        check.click_word("Start")
    running = check.check(
        "playback-loud-badge", lambda seen: "AUDIO RUNNING" in seen["text"]
        and seen["audio_event"] == ("true", "false") and seen["badge"] == "loud",
        offset=offset,
    )
    muted = check.toggle(True, running)
    check.toggle(False, muted)
    offset = check.offset()
    check.click_word("Stop")
    check.check(
        "stop-removes-badge", lambda seen: "AUDIO STOPPED" in seen["text"]
        and seen["audio_event"] == ("false", "false") and seen["badge"] == "none",
        offset=offset, timeout=20,
    )
    return check.results


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("out", type=Path)
    parser.add_argument("--binary", default=str(ROOT / "target/release/browser"))
    args = parser.parse_args()
    out = args.out.resolve()
    server = serve_fixtures()
    url = f"http://127.0.0.1:{server.server_address[1]}/audio.html"
    try:
        with Seat([args.binary], out, env={"RUST_LOG": "browser=debug,warn", "GST_DEBUG": "2"}, scale=1.0) as seat:
            results = run(seat, url)
    finally:
        server.shutdown()
        server.server_close()
    (out / "results.json").write_text(json.dumps(results, indent=2))
    passed = sum(result["ok"] for result in results)
    print(f"{passed}/{len(results)} passed; log: {out / 'app.log'}")
    raise SystemExit(0 if passed == len(results) else 1)


if __name__ == "__main__":
    main()

"""Verify the public Halcyon homepage renders and responds to wheel input in WPE."""

import argparse
import json
import re
import subprocess
from pathlib import Path
from tempfile import TemporaryDirectory, mkdtemp
import time

from probe_adapter import ROOT, Seat, check_engine_processes, navigate, require_file

URL = "https://halcyon-framework.org/"
HOME = ("the future, rendered", "feature-rich applications in rust")
EXAMPLES = ("classic todo", "fractal fun", "3d viewer")


def read_bright_text(seat, image):
    """The page sets white text on a photo, which the OCR cannot separate."""
    bright = image.with_name(f"{image.stem}-text.png")
    subprocess.run(
        ["magick", image, "-colorspace", "gray", "-threshold", "80%"]
        + ["-negate", "-resize", "200%", bright],
        check=True,
    )
    return seat.text(bright)


def wait_for_content(seat, name, expected, excluded, timeout):
    deadline = time.monotonic() + timeout
    while True:
        image = seat.screenshot(name)
        text = read_bright_text(seat, image)
        normalized = " ".join(text.lower().split())
        if all(marker in normalized for marker in expected) and not any(
            marker in normalized for marker in excluded
        ):
            return text
        if not seat.alive() or time.monotonic() >= deadline:
            raise RuntimeError(
                f"{name}: expected {expected}, saw {text!r}; see {image}"
            )
        time.sleep(0.4)


def probe(engine):
    prefix = engine / "prefix"
    lib = prefix / "lib"
    binary = require_file(ROOT / "target/release/browser")
    library = require_file(lib / "libWPEWebKit-2.0.so.1")
    out = Path(mkdtemp(dir=engine, prefix="halcyon-public-"))
    print(f"Evidence: {out}", flush=True)
    result = {"url": URL, "wheel_steps": [8, -8]}
    with TemporaryDirectory(dir=engine, prefix="halcyon-profile-") as profile:
        sentinel = Path(profile) / "private-profile-sentinel"
        sentinel.write_text("WPE GPU sandbox check\n")
        env = {
            f"XDG_{key.upper()}_HOME": str(Path(profile) / key)
            for key in ("data", "config", "cache", "state")
        }
        env.update(HOME=profile, RUST_LOG="browser=debug,warn")
        with Seat(
            [
                "/usr/bin/env",
                "WPE_WEBGPU_PROBE_CONSOLE=1",
                f"LD_LIBRARY_PATH={lib}",
                str(binary),
            ],
            out,
            scale=1,
            env=env,
        ) as seat:
            seat.wait_for_window("browser")
            navigate(seat, URL)
            result["home"] = wait_for_content(seat, "home", HOME, EXAMPLES, 60)
            result["gpu_before"] = check_engine_processes(
                seat, binary, prefix, library, sentinel
            )
            seat.move(775, 476)
            seat.scroll(8)
            result["scrolled"] = wait_for_content(seat, "scrolled", EXAMPLES, HOME, 15)
            seat.scroll(-8)
            result["returned"] = wait_for_content(seat, "return", HOME, EXAMPLES, 15)
            result["gpu_after"] = check_engine_processes(
                seat, binary, prefix, library, sentinel
            )
            if result["gpu_before"] != result["gpu_after"]:
                raise RuntimeError(
                    "GPU process or sandbox changed during site interaction"
                )
    handoff = re.search(
        r"^WPE WebGPU HTML canvas display handoff: ([1-9]\d*)x([1-9]\d*) fourcc=(0x[0-9a-f]+)$",
        (out / "app.log").read_text(errors="replace"),
        re.MULTILINE,
    )
    if not handoff:
        raise RuntimeError(
            f"no GPU-backed HTML canvas handoff during the site run; see {out / 'app.log'}"
        )
    result["html_canvas_handoff"] = {
        "width": int(handoff[1]),
        "height": int(handoff[2]),
        "fourcc": handoff[3],
    }
    (out / "interaction.json").write_text(json.dumps(result, indent=2) + "\n")
    print(
        "PASS: public Halcyon overview → example cards → overview in the same confined WPE browser"
    )


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("engine_dir", type=Path)
    probe(parser.parse_args().engine_dir.resolve())

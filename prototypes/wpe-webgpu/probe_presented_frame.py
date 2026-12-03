"""Verify a WPE Wayland surface shows the producer's DMA-BUF, not a CPU image."""

import argparse
import json
from pathlib import Path
import socket
import struct
import sys
from tempfile import TemporaryDirectory, mkdtemp
import time

from PIL import Image, ImageChops

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "scripts"))
from seat import Seat

PRODUCER = ROOT / "target/halcyon-engine/build/bin/WPEWebGPUFrameTest"
PRESENTER = ROOT / "target/wpe-present/present"
NATIVE_LIBRARY = ROOT / "target/halcyon-engine/native/debug/libwpe_webgpu_native.so"
SIZE = (96, 64)
MAGENTA = (255, 0, 255)
QUADRANTS = ((255, 0, 0), (0, 255, 0), (0, 0, 255), (255, 255, 0))
FORMATS = {"rgba8": b"AB24", "bgra8": b"AR24"}


def color_bounds(image, color):
    channels = [
        band.point([255 if value == target else 0 for value in range(256)])
        for band, target in zip(image.split(), color)
    ]
    return ImageChops.darker(
        ImageChops.darker(channels[0], channels[1]), channels[2]
    ).getbbox()


def expected_frame(pattern):
    image = Image.new("RGB", SIZE, MAGENTA)
    if pattern:
        width, height = SIZE
        for i, color in enumerate(QUADRANTS):
            x, y = (i % 2) * (width // 2), (i // 2) * (height // 2)
            image.paste(color, (x, y, x + width // 2, y + height // 2))
    return image


def locate_frame(screen, expected, pattern):
    # Locate by color, then compare all pixels at the original size. A single
    # center pixel would not catch a flipped frame or swapped color channels.
    box = color_bounds(screen, QUADRANTS[0] if pattern else MAGENTA)
    if box is None:
        return None
    left, top, _, _ = box
    frame = (left, top, left + SIZE[0], top + SIZE[1])
    if not ImageChops.difference(screen.crop(frame), expected).getbbox():
        return frame
    return None


def wait_for_presenter(listener, seat):
    deadline = time.monotonic() + 25
    while time.monotonic() < deadline:
        try:
            connection, _ = listener.accept()
            return connection
        except TimeoutError:
            status = seat._app_exit_status()
            if not seat.alive() or status is not None:
                raise RuntimeError(
                    f"producer exited before presentation (status {status}); see {seat.out / 'app.log'}"
                )
    raise TimeoutError(
        f"no WPE buffer-rendered notification; see {seat.out / 'app.log'}"
    )


def presented_fourcc(peer, texture_format):
    # The presenter receives the actual exported DRM fourcc as argv[4].
    # Check the running process rather than copying the requested format into
    # the evidence. The producer independently checks both exported frames.
    args = (peer / "cmdline").read_bytes().rstrip(b"\0").split(b"\0")
    if len(args) != 10:
        raise RuntimeError(f"unexpected presenter arguments: {args!r}")
    fourcc = int(args[4])
    expected = int.from_bytes(FORMATS[texture_format], "little")
    if fourcc != expected:
        raise RuntimeError(
            f"presenter DRM fourcc {fourcc}, expected {expected} for {texture_format}"
        )
    return {
        "format": texture_format,
        "drm_fourcc": fourcc,
        "drm_fourcc_name": fourcc.to_bytes(4, "little").decode("ascii"),
    }


def presenter_window(seat, connection, texture_format):
    peer_pid, _, _ = struct.unpack(
        "3i",
        connection.getsockopt(
            socket.SOL_SOCKET, socket.SO_PEERCRED, struct.calcsize("3i")
        ),
    )
    peer = Path("/proc") / str(peer_pid)
    if (peer / "exe").resolve(strict=True) != PRESENTER.resolve(strict=True):
        raise RuntimeError(
            f"frame notification did not come from the WPE presenter: PID {peer_pid}"
        )
    windows = json.loads(seat.run("niri", "msg", "--json", "windows"))
    if len(windows) != 1 or windows[0]["pid"] != peer_pid:
        raise RuntimeError(f"expected only the presenter's window; got {windows!r}")
    # Verify the running producer, not just the program named at launch. The
    # child stays alive while its parent waits for the compositor checks.
    status = (peer / "status").read_text().splitlines()
    parent_pid = int(
        next(line.split()[1] for line in status if line.startswith("PPid:"))
    )
    parent = Path("/proc") / str(parent_pid)
    executable = (parent / "exe").resolve(strict=True)
    if executable != PRODUCER.resolve(strict=True):
        raise RuntimeError(f"unexpected frame producer: {executable}")
    library = NATIVE_LIBRARY.resolve(strict=True)
    if not any(
        line.split(maxsplit=5)[-1] == str(library)
        for line in (parent / "maps").read_text().splitlines()
    ):
        raise RuntimeError(f"WebCore frame producer did not map {library}")
    return {
        "pid": peer_pid,
        "window": windows[0]["id"],
        "producer_pid": parent_pid,
        "producer": str(executable),
        "native_library": str(library),
        **presented_fourcc(peer, texture_format),
    }


def capture_frame(seat, listener, name, pattern, texture_format):
    expected = expected_frame(pattern)
    with wait_for_presenter(listener, seat) as connection:
        connection.settimeout(5)
        with connection.makefile("rb") as reader:
            if reader.readline(16) != b"READY\n":
                raise RuntimeError("invalid presenter notification")
        deadline = time.monotonic() + 5
        while True:
            path = seat.screenshot(name)
            with Image.open(path) as screen:
                frame = locate_frame(screen.convert("RGB"), expected, pattern)
            if frame is not None:
                identity = presenter_window(seat, connection, texture_format)
                print(
                    f"{name}: {SIZE[0] * SIZE[1]} matching compositor pixels at {frame}; PID {identity['pid']}, window {identity['window']}; {identity['drm_fourcc_name']}; {path}",
                    flush=True,
                )
                connection.sendall(b"OK\n")
                return {**identity, "bounds": frame}
            if time.monotonic() >= deadline:
                raise RuntimeError(
                    f"{name}: compositor pixels did not match; see {path}"
                )
            time.sleep(0.1)


def check(out, node, texture_format):
    for tool in (PRODUCER, PRESENTER, NATIVE_LIBRARY):
        if not tool.is_file():
            raise FileNotFoundError(tool)
    with (
        TemporaryDirectory(prefix="wpe-present-") as private,
        socket.socket(socket.AF_UNIX) as listener,
    ):
        path = str(Path(private) / "capture.sock")
        listener.bind(path)
        listener.listen(2)
        listener.settimeout(0.25)
        env = {"HOME": private, "WPE_PRESENT_SOCKET": path}
        with Seat(
            [
                str(PRODUCER),
                str(node),
                "--present-pair",
                str(PRESENTER),
                "--format",
                texture_format,
            ],
            out,
            scale=1,
            env=env,
        ) as seat:
            control = capture_frame(seat, listener, "control", False, texture_format)
            pattern = capture_frame(seat, listener, "pattern", True, texture_format)
            if control != pattern:
                raise RuntimeError(
                    f"presenter, window or bounds changed: {control} -> {pattern}"
                )
            seat.wait_for_app_exit()
            (out / "frames.json").write_text(
                json.dumps({"control": control, "pattern": pattern}, indent=2) + "\n"
            )


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--render-node", type=Path, default=Path("/dev/dri/renderD128"))
    parser.add_argument("--format", choices=FORMATS, required=True)
    options = parser.parse_args()
    evidence = Path(mkdtemp(prefix=f"wpe-visible-{options.format}-", dir=ROOT / "target"))
    print(f"Evidence: {evidence}", flush=True)
    check(evidence, options.render_node, options.format)

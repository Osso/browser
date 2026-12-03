"""Verify a WPE Wayland surface shows the producer's DMA-BUF, not a CPU image."""

import argparse
from pathlib import Path
import socket
import sys
from tempfile import TemporaryDirectory, mkdtemp
import time

from PIL import Image, ImageChops

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "scripts"))
from seat import Seat

PRODUCER = ROOT / "target/halcyon-engine/dmabuf-frame/debug/wpe-webgpu-dmabuf-frame"
PRESENTER = ROOT / "target/wpe-present/present"
SIZE = (96, 64)
MAGENTA = (255, 0, 255)
QUADRANTS = ((255, 0, 0), (0, 255, 0), (0, 0, 255), (255, 255, 0))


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


def capture_frame(seat, listener, name, pattern):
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
                print(
                    f"{name}: {SIZE[0] * SIZE[1]} matching compositor pixels at {frame}; {path}",
                    flush=True,
                )
                connection.sendall(b"OK\n")
                return
            if time.monotonic() >= deadline:
                raise RuntimeError(
                    f"{name}: compositor pixels did not match; see {path}"
                )
            time.sleep(0.1)


def check(out, node):
    for tool in (PRODUCER, PRESENTER):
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
            [str(PRODUCER), str(node), str(PRESENTER)], out, scale=1, env=env
        ) as seat:
            capture_frame(seat, listener, "control", False)
            capture_frame(seat, listener, "pattern", True)
            seat.wait_for_app_exit()


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--render-node", type=Path, default=Path("/dev/dri/renderD128"))
    options = parser.parse_args()
    evidence = Path(mkdtemp(prefix="wpe-visible-", dir=ROOT / "target"))
    print(f"Evidence: {evidence}", flush=True)
    check(evidence, options.render_node)

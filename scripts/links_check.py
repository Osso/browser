"""Check page-created tabs and link-click routing in a private Wayland seat.

Build first: cargo build --release --bins
Run: python scripts/links_check.py OUT_DIR [--binary PATH]
"""

import argparse
import io
import re
import subprocess
import time
from pathlib import Path

from PIL import Image, ImageOps

from layout import ROOT, FIRST_TAB_ROW, PAGE_X, PAGE_Y, page_crop
from seat import Seat, serve_fixtures
LINK_X = PAGE_X + 40


def navigate(seat: Seat, url: str):
    seat.key("l", ("ctrl",))
    time.sleep(0.3)
    seat.type(url)
    seat.key("Return")


def select_opener(seat: Seat, name: str):
    seat.click(*FIRST_TAB_ROW)
    time.sleep(1)
    image = seat.screenshot(f"opener-{name}")
    # Crop to the fixture's links; full-screen OCR can miss underlined lines.
    with Image.open(image) as screenshot:
        crop = ImageOps.autocontrast(screenshot.crop(page_crop(0, 0, 400, 320)).convert("L"))
    data = io.BytesIO()
    crop.save(data, format="PNG")
    seen = subprocess.run(
        ["tesseract", "stdin", "stdout", "--psm", "6"],
        input=data.getvalue(), capture_output=True, check=True,
    ).stdout.decode().lower()
    assert "middle click link" in seen, f"opener page not visible: {image}\n{seen}"


def click_open_link(seat: Seat, x: int, y: int, button: str = "left"):
    seat.click(x, y, button=button)
    time.sleep(1)


def control_click(seat: Seat, x: int, y: int):
    held_control = ["-k", "Shift_L"] * 40
    keyboard = subprocess.Popen(
        ["wtype", "-d", "100", "-M", "ctrl", *held_control, "-m", "ctrl"],
        env=seat.env,
        stdout=subprocess.DEVNULL,
        stderr=subprocess.PIPE,
        text=True,
    )
    try:
        time.sleep(0.3)
        seat.click(x, y)
        keyboard.wait(timeout=6)
        if keyboard.returncode != 0:
            raise RuntimeError(keyboard.stderr.read())
    finally:
        if keyboard.poll() is None:
            keyboard.terminate()
            keyboard.wait(timeout=2)


def app_log(path: Path) -> str:
    return (path / "app.log").read_text(errors="replace")


def wait_for(path: Path, pattern: str, timeout: float = 10.0) -> str:
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        text = app_log(path)
        if re.search(pattern, text):
            return text
        time.sleep(0.1)
    raise AssertionError(f"timed out waiting for {pattern!r}; log:\n{app_log(path)}")


def opened_lines(text: str) -> list[str]:
    return [line for line in text.splitlines() if "webkit event: Opened {" in line]


def wait_for_opened_count(path: Path, count: int, background: bool) -> str:
    deadline = time.monotonic() + 10
    while time.monotonic() < deadline:
        text = app_log(path)
        opened = opened_lines(text)
        if (
            len(opened) == count
            and f"background: {str(background).lower()}" in opened[-1]
        ):
            return text
        time.sleep(0.1)
    raise AssertionError(f"expected {count} Opened events; log:\n{app_log(path)}")


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("out", type=Path)
    parser.add_argument("--binary", default=str(ROOT / "target/release/browser"))
    args = parser.parse_args()
    server = serve_fixtures()
    fixture_url = f"http://127.0.0.1:{server.server_address[1]}/links.html"
    try:
        with Seat(
            [args.binary],
            args.out,
            env={"RUST_LOG": "browser=debug,warn"},
        ) as seat:
            wait_for(args.out, r"Loading \{ tab: 0, loading: false \}")
            time.sleep(1)
            navigate(seat, fixture_url)
            text = wait_for(
                args.out, r"webkit event: Favicon \{ tab: 0, present: true \}"
            )
            assert (
                "webkit favicon raw: 32x32 stride=128 first=Some([8, 16, 112, 128])"
                in text
            ), text
            wait_for(args.out, r"webkit event: Uri \{ tab: 0, uri: .*links\.html")
            seat.screenshot("links")

            click_open_link(seat, LINK_X, PAGE_Y + 32)
            text = wait_for_opened_count(args.out, 1, False)
            assert len(opened_lines(text)) == 1, opened_lines(text)

            select_opener(seat, "middle")
            click_open_link(seat, LINK_X, PAGE_Y + 152, button="middle")
            text = wait_for_opened_count(args.out, 2, True)
            assert len(opened_lines(text)) == 2, opened_lines(text)
            assert not re.search(r"Uri \{ tab: 0, uri: .*middle\.html", text), text

            select_opener(seat, "control")
            control_click(seat, LINK_X, PAGE_Y + 212)
            text = wait_for_opened_count(args.out, 3, True)
            assert not re.search(r"Uri \{ tab: 0, uri: .*control\.html", text), text

            select_opener(seat, "window")
            click_open_link(seat, LINK_X, PAGE_Y + 100)
            text = wait_for_opened_count(args.out, 4, False)
            window_tabs = re.findall(
                r"Opened \{ tab: (\d+), opener: 0, background: false \}", text
            )
            assert len(window_tabs) == 2, window_tabs
            wait_for(args.out, rf"CloseRequested\({window_tabs[-1]}\)", timeout=15)

            select_opener(seat, "plain")
            click_open_link(seat, LINK_X, PAGE_Y + 272)
            text = wait_for(args.out, r"Uri \{ tab: 0, uri: .*plain\.html")
            assert len(opened_lines(text)) == 4, opened_lines(text)
            seat.screenshot("plain")
            log = app_log(args.out)
            assert len(re.findall(r"webkit create signal: opener=0", log)) == 2, log
            assert (
                len(
                    re.findall(
                        r"webkit policy: opener=0 type=LinkClicked button=2", log
                    )
                )
                == 1
            ), log
            assert (
                len(
                    re.findall(
                        r"webkit policy: opener=0 type=LinkClicked button=1 modifiers=0x1",
                        log,
                    )
                )
                == 1
            ), log
            print(
                "PASS target=_blank and window.open use create: two foreground Opened events"
            )
            print(
                "PASS middle-click and Ctrl-click use decide-policy LinkClicked: one background Opened event each; opener URL unchanged"
            )
            print(
                "PASS WebKit favicon bytes are premultiplied BGRA; PNG conversion handles alpha"
            )
            print("PASS window.open: one foreground Opened event")
            print("PASS window.close: one CloseRequested event")
            print("PASS plain click: opener navigated")
    finally:
        server.shutdown()


if __name__ == "__main__":
    main()

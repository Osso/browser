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
from seat import Seat, read_image_text, serve_fixtures
from sidebar_check import words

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
        crop = ImageOps.autocontrast(
            screenshot.crop(page_crop(0, 0, 400, 320)).convert("L")
        )
    data = io.BytesIO()
    crop.save(data, format="PNG")
    seen = read_image_text(image, "--psm", "6", crop=data.getvalue()).lower()
    if "middle click link" not in seen:
        raise AssertionError(f"opener page not visible: {image}\n{seen}")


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


def uri_event(tab: int, url: str) -> str:
    return f'webkit event: Uri {{ tab: {tab}, uri: "{url}" }}'


def wait_for_opened_url(path: Path, count: int, background: bool, url: str) -> int:
    opened_tab = re.compile(
        rf"Opened \{{ tab: (\d+), opener: 0, background: {str(background).lower()} \}}$"
    )
    deadline = time.monotonic() + 10
    while time.monotonic() < deadline:
        text = app_log(path)
        opened = opened_lines(text)
        if len(opened) == count and (match := opened_tab.search(opened[-1])):
            tab = int(match[1])
            if tab != 0 and uri_event(tab, url) in text:
                return tab
        time.sleep(0.1)
    raise AssertionError(
        f"expected Opened event {count} to navigate its tab to {url}; see {path / 'app.log'}"
    )


def click_menu_row(seat: Seat, x: int, y: int, name: str):
    """Right-click at a point and click the menu row that ends with `name`."""
    seat.click(x, y, button="right")
    time.sleep(1)
    image = seat.screenshot("link-menu")
    region = (x, y, 300, 170)
    rows = [
        (left, top)
        for label, left, top in words(image, region, factor=3, psm=6)
        if label == name
    ]
    if len(rows) != 1:
        raise AssertionError(f"expected one menu row with {name!r}: {rows}; {image}")
    seat.click(*rows[0])
    time.sleep(1)


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("out", type=Path)
    parser.add_argument("--binary", default=str(ROOT / "target/release/browser"))
    args = parser.parse_args()
    server = serve_fixtures()
    origin = f"http://127.0.0.1:{server.server_port}"
    fixture_url = origin + "/links.html"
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
            if (
                "webkit favicon raw: 32x32 stride=128 first=Some([8, 16, 112, 128])"
                not in text
            ):
                raise AssertionError(
                    f"unexpected favicon bytes; see {args.out / 'app.log'}"
                )
            wait_for(args.out, re.escape(uri_event(0, fixture_url)))
            seat.screenshot("links")

            click_open_link(seat, LINK_X, PAGE_Y + 32)
            wait_for_opened_url(args.out, 1, False, origin + "/target.html")

            select_opener(seat, "middle")
            click_open_link(seat, LINK_X, PAGE_Y + 152, button="middle")
            wait_for_opened_url(args.out, 2, True, origin + "/middle.html")
            if uri_event(0, origin + "/middle.html") in app_log(args.out):
                raise AssertionError("middle click navigated the opener")

            select_opener(seat, "control")
            control_click(seat, LINK_X, PAGE_Y + 212)
            wait_for_opened_url(args.out, 3, True, origin + "/control.html")
            if uri_event(0, origin + "/control.html") in app_log(args.out):
                raise AssertionError("Ctrl-click navigated the opener")

            select_opener(seat, "menu")
            click_menu_row(seat, LINK_X, PAGE_Y + 152, "Tab")
            wait_for_opened_url(args.out, 4, True, origin + "/middle.html")
            if uri_event(0, origin + "/middle.html") in app_log(args.out):
                raise AssertionError("the menu navigated the opener")

            select_opener(seat, "window")
            click_open_link(seat, LINK_X, PAGE_Y + 100)
            window_tab = wait_for_opened_url(
                args.out, 5, False, origin + "/window.html"
            )
            wait_for(args.out, rf"CloseRequested\({window_tab}\)", timeout=15)

            select_opener(seat, "plain")
            click_open_link(seat, LINK_X, PAGE_Y + 272)
            text = wait_for(args.out, re.escape(uri_event(0, origin + "/plain.html")))
            if len(opened_lines(text)) != 5:
                raise AssertionError(
                    f"unexpected tabs after plain click: {opened_lines(text)}"
                )
            seat.screenshot("plain")
            log = app_log(args.out)
            for marker, expected in (
                ("webkit create signal: opener=0", 2),
                ("webkit policy: opener=0 type=LinkClicked button=2", 1),
                ("webkit policy: opener=0 type=LinkClicked button=1 modifiers=0x1", 1),
            ):
                count = log.count(marker)
                if count != expected:
                    raise AssertionError(
                        f"expected {expected} occurrences of {marker!r}; saw {count}"
                    )
            print(
                "PASS target=_blank and window.open use create: two foreground Opened events"
            )
            print(
                "PASS middle-click and Ctrl-click use decide-policy LinkClicked: one background Opened event each; opener URL unchanged"
            )
            print("PASS Open Link in New Tab: one background Opened event; opener URL unchanged")
            print("PASS WebKit favicon has the expected first premultiplied BGRA pixel")
            print("PASS window.open: one foreground Opened event")
            print("PASS window.close: one CloseRequested event")
            print("PASS plain click: opener navigated")
    finally:
        server.shutdown()


if __name__ == "__main__":
    main()

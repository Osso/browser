"""Check that Browser's own controls follow the desktop's light or dark scheme, and that the
sidebar stays dark.

Run: python scripts/theme_check.py OUT_DIR [--binary PATH]
OUT_DIR must be empty. It gets a picture of each part in both schemes: window, Settings,
menu and dialog. Each part stays open while the scheme changes.
Requires system Python PyGObject, gdbus, and the existing private-seat tools.
"""

import argparse
import json
import os
import subprocess
import sys
import threading
import time
import tomllib
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path

from PIL import Image

from color_scheme_check import set_scheme
from layout import (NAV_HEIGHT, PAGE_MIDDLE, SCREEN_WIDTH, SIDEBAR_WIDTH, TAB_HEIGHT,
                    config_page_button)
from seat import TARGET, Seat

SIDEBAR = (0x28, 0x28, 0x28)
TOOLBAR = {"dark": (0x39, 0x38, 0x3C), "light": (0xF6, 0xF6, 0xF8)}
WEBSITE = {"dark": (0x10, 0x20, 0x30), "light": (0xF0, 0xE0, 0xD0)}
# Ayu, whose own light foreground is hard to read on its orange.
ACCENTS = {"dark": ("#e6b450", "#0b0e14"), "light": ("#ff8f40", "#f8f9fa")}
PORTAL = Path(__file__).with_name("color_scheme_check.py")
PAGE = (
    "<!doctype html><title>Sample</title><style>body{height:90vh;background:rgb(240,224,208)}"
    "@media(prefers-color-scheme:dark){body{background:rgb(16,32,48)}}</style>"
    "<body onclick=confirm('Question')>"
)
# Below the tabs, where the sidebar is empty.
SIDEBAR_POINT = (SIDEBAR_WIDTH // 2, 500)
# The toolbar, between its upper edge and the address field.
TOOLBAR_POINT = (SCREEN_WIDTH // 2, 2)
FIRST_TAB = (SIDEBAR_WIDTH // 2, NAV_HEIGHT + TAB_HEIGHT // 2)
BEHIND_DIALOG = 1 - 0x60 / 0xFF
SETTING = "appearance.color_scheme"


def wait_pixel(seat, name, point, expected, timeout=15):
    deadline = time.monotonic() + timeout
    while True:
        with Image.open(seat.screenshot(name)) as screen:
            pixel = screen.convert("RGB").getpixel(point)
        if all(abs(a - b) <= 2 for a, b in zip(pixel, expected)):
            print(f"PASS {name}", flush=True)
            return
        if time.monotonic() >= deadline:
            raise AssertionError(f"{name}: {point} is {pixel}, not {expected}")
        time.sleep(0.2)


def wait_scheme(seat, name, scheme, light=1.0):
    """The toolbar has the scheme, and the sidebar is dark."""
    wait_pixel(seat, name, TOOLBAR_POINT, [light * channel for channel in TOOLBAR[scheme]])
    wait_pixel(seat, f"{name}-sidebar", SIDEBAR_POINT, [light * channel for channel in SIDEBAR])


def wait_text(seat, word, timeout=15):
    deadline = time.monotonic() + timeout
    while True:
        found = seat.find_text(seat.screenshot("search"), word)
        if found:
            return found
        if time.monotonic() >= deadline:
            raise AssertionError(f"{word!r} is not on the screen")
        time.sleep(0.2)


def write_system_scheme(out, scheme):
    """The setting that Browser reads before its first window."""
    subprocess.run(
        ["gsettings", "set", "org.gnome.desktop.interface", "color-scheme", f"prefer-{scheme}"],
        env={**os.environ, "XDG_CONFIG_HOME": str(out / "config"), "GSETTINGS_BACKEND": "keyfile"},
        check=True,
    )


def write_accent(home, scheme):
    """The desktop shell changes its accent with the scheme."""
    path = home / ".config/noctalia/colors.json"
    path.parent.mkdir(parents=True, exist_ok=True)
    primary, foreground = ACCENTS[scheme]
    path.write_text(json.dumps({"mPrimary": primary, "mOnPrimary": foreground}))


def check_start(binary, out, scheme):
    """Without a portal GPUI reports light, as it does before the portal answers."""
    out.mkdir(parents=True)
    write_system_scheme(out, scheme)
    with Seat([str(binary)], out, env={"HOME": str(out)}) as seat:
        wait_scheme(seat, f"start-{scheme}", scheme)


class Website(BaseHTTPRequestHandler):
    def do_GET(self):
        self.send_response(200)
        self.send_header("Content-Type", "text/html")
        self.end_headers()
        self.wfile.write(PAGE.encode())

    def log_message(self, *_):
        pass


class Desktop:
    def __init__(self, seat, out, website):
        self.seat = seat
        self.home = out
        self.website = website
        self.address = (out / "bus-address").read_text()

    def show(self, part, scheme, light=1.0):
        """Changes the scheme while `part` is open. A dialog lets less `light` through."""
        set_scheme(self.address, scheme)
        write_accent(self.home, scheme)
        wait_scheme(self.seat, f"{part}-{scheme}", scheme, light)
        # Browser reads the accent once per second.
        time.sleep(1.5)
        self.seat.screenshot(f"{part}-{scheme}")


def check_parts(desktop, seat):
    seat.navigate(desktop.website)
    wait_pixel(seat, "website-dark", PAGE_MIDDLE, WEBSITE["dark"])
    desktop.show("window", "dark")
    desktop.show("window", "light")
    wait_pixel(seat, "website-light", PAGE_MIDDLE, WEBSITE["light"])

    seat.click(*FIRST_TAB, button="right")
    time.sleep(1)
    desktop.show("menu", "light")
    desktop.show("menu", "dark")
    seat.key("Escape")

    seat.click(*PAGE_MIDDLE)
    wait_text(seat, "Question")
    desktop.show("dialog", "dark", BEHIND_DIALOG)
    desktop.show("dialog", "light", BEHIND_DIALOG)
    seat.key("Escape")

    seat.key("t", ("ctrl",))
    seat.navigate("about:config")
    for index, page in enumerate(("preferences", "appearance", "shortcuts")):
        time.sleep(1)
        seat.click(*config_page_button(index))
        time.sleep(1)
        desktop.show(page, "dark")
        desktop.show(page, "light")


def check_choice(desktop, seat, out):
    """The user's choice holds against the desktop, but websites follow the desktop."""
    seat.click(*config_page_button(1))
    set_scheme(desktop.address, "dark")
    seat.click(*wait_text(seat, "Light"))
    wait_scheme(seat, "choice-light", "light")
    set_scheme(desktop.address, "light")
    seat.click(*wait_text(seat, "Dark"))
    wait_scheme(seat, "choice-dark", "dark")
    (path,) = (out / "config").glob("browser*/prefs.toml")
    saved = tomllib.loads(path.read_text()).get(SETTING)
    assert saved == "dark", saved
    set_scheme(desktop.address, "dark")
    set_scheme(desktop.address, "light")
    seat.key("t", ("ctrl",))
    seat.navigate(desktop.website)
    wait_pixel(seat, "choice-website-light", PAGE_MIDDLE, WEBSITE["light"])
    wait_scheme(seat, "choice-holds", "dark")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("out", type=Path)
    parser.add_argument("--binary", type=Path, default=TARGET / "debug/browser")
    args = parser.parse_args()
    out = args.out.resolve()
    if out.exists() and any(out.iterdir()):
        parser.error("OUT_DIR must be empty")
    binary = args.binary.resolve()
    for scheme in TOOLBAR:
        check_start(binary, out / f"start-{scheme}", scheme)
    parts = out / "parts"
    parts.mkdir()
    write_system_scheme(parts, "dark")
    write_accent(parts, "dark")
    command = [sys.executable, str(PORTAL), "--portal", str(parts), str(binary)]
    server = ThreadingHTTPServer(("127.0.0.1", 0), Website)
    threading.Thread(target=server.serve_forever, daemon=True).start()
    with Seat(command, parts, env={"HOME": str(parts)}) as seat:
        wait_scheme(seat, "start", "dark")
        time.sleep(3)
        desktop = Desktop(seat, parts, f"http://127.0.0.1:{server.server_port}/")
        check_parts(desktop, seat)
        check_choice(desktop, seat, parts)


if __name__ == "__main__":
    main()

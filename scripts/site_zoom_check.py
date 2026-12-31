"""Check per-host page zoom on a private Wayland seat.

Build the browser and vpointer first. Run:
    python scripts/site_zoom_check.py OUT [--binary PATH]
OUT must be new. Only loopback pages and the profile under OUT are used.
"""

import argparse
import json
import time
from pathlib import Path

from chrome_scale_check import color_box, image_at
from layout import PAGE_X, PAGE_Y, TEXT_SCALE, tab_row
from seat import TARGET, Seat, serve_fixtures
from windows_check import browser_windows, close, focus, wait_for

MARKERS = {
    "first": (255, 0, 255),
    "second": (0, 255, 255),
    "next": (255, 0, 0),
    "other": (0, 0, 255),
    "new": (0, 255, 0),
    "private": (255, 165, 0),
    "after-private": (128, 0, 128),
    "restart-other": (128, 128, 0),
}
DEFAULT = 100
ZOOMED = 120
PRIVATE_ZOOM = 144
CTRL = ("ctrl",)


def make_fixtures(directory):
    directory.mkdir()
    for name, color in MARKERS.items():
        (directory / f"{name}.html").write_text(
            f"""<!doctype html><meta charset=utf-8><title>{name}</title>
<body style="margin:0;background:white">
<div style="margin:40px;width:{DEFAULT}px;height:24px;background:rgb{color}"></div>
</body>"""
        )


def prepare_profile(profile):
    config = profile / "config/browser"
    config.mkdir(parents=True)
    (config / "prefs.toml").write_text(
        '"session.restore" = true\n"tabs.auto_sleep_minutes" = 0\n'
    )
    return {
        f"XDG_{key.upper()}_HOME": str(profile / key)
        for key in ("data", "config", "cache", "state")
    }


class ZoomCheck:
    def __init__(self, port):
        self.port = port
        self.failures = []

    def go(self, seat, page, *, other=False, new=False):
        if new:
            seat.key("t", CTRL)
        host = "127.0.0.1" if other else "localhost"
        seat.navigate(f"http://{host}:{self.port}/{page}.html")

    def width(self, seat, label, page, expected):
        """Measure the rendered marker, not the DOM or a stored zoom value.

        Distinct colors identify each page. Wait for the expected width to
        remain stable across frames, or report the observed width on timeout.
        """
        deadline = time.monotonic() + 15
        mismatch_deadline = None
        stable_since = None
        width = None
        while time.monotonic() < deadline:
            image = image_at(seat, label)
            bounds = color_box(
                image.crop((PAGE_X, PAGE_Y, image.width, image.height)), MARKERS[page]
            )
            now = time.monotonic()
            if bounds:
                width = bounds[2] - bounds[0]
                mismatch_deadline = mismatch_deadline or now + 5
                if abs(width - expected) <= 1:
                    stable_since = stable_since or now
                    if now - stable_since >= 0.5:
                        print(f"PASS {label}: {width} physical px", flush=True)
                        return (
                            PAGE_X + (bounds[0] + bounds[2]) // 2,
                            PAGE_Y + (bounds[1] + bounds[3]) // 2,
                        )
                else:
                    stable_since = None
                    if now >= mismatch_deadline:
                        break
            else:
                stable_since = None
            time.sleep(0.15)
        assert bounds, f"{label}: {page!r} marker not visible; see {seat.out}"
        message = f"{label}: {width} physical px, expected {expected} ±1"
        print(f"FAIL {message}", flush=True)
        self.failures.append(message)
        return (
            PAGE_X + (bounds[0] + bounds[2]) // 2,
            PAGE_Y + (bounds[1] + bounds[3]) // 2,
        )

    def check_navigation(self, seat):
        self.go(seat, "first")
        self.width(seat, "first-before", "first", DEFAULT)
        self.go(seat, "second", new=True)
        point = self.width(seat, "second-before", "second", DEFAULT)
        seat.click(*point)
        seat.key("equal", CTRL)
        self.width(seat, "second-zoomed", "second", ZOOMED)

        seat.click(*tab_row(0))
        self.width(seat, "already-open-same-host", "first", DEFAULT)
        self.go(seat, "next")
        self.width(seat, "same-host-next-navigation", "next", ZOOMED)

        # Navigate from the tab that was physically zoomed, even on a release
        # that has no saved site preference. This also exposes carryover to B.
        seat.click(*tab_row(1))
        self.width(seat, "zoomed-tab-still-zoomed", "second", ZOOMED)
        self.go(seat, "other", other=True)
        point = self.width(seat, "different-host", "other", DEFAULT)
        seat.click(*point)
        seat.key("Left", ("alt",))
        self.width(seat, "back-to-first-host", "second", ZOOMED)
        self.go(seat, "new", new=True)
        self.width(seat, "new-tab-first-host", "new", ZOOMED)
        seat.click(*tab_row(1))
        self.width(seat, "original-tab-still-open", "second", ZOOMED)
        seat.click(*tab_row(2))
        self.width(seat, "new-tab-still-open", "new", ZOOMED)

    def check_private(self, seat):
        normal = json.loads(seat.run("niri", "msg", "--json", "focused-window"))["id"]
        seat.key("p", ("ctrl", "shift"))
        private = wait_for(
            "private window did not open",
            lambda: next(
                (
                    w["id"]
                    for w in browser_windows(seat)
                    if (w["title"] or "").startswith("Private window — ")
                ),
                None,
            ),
        )
        focus(seat, private)
        self.go(seat, "private")
        point = self.width(seat, "private-does-not-read-normal", "private", DEFAULT)
        seat.click(*point)
        seat.key("equal", CTRL)
        self.width(seat, "private-zoom-once", "private", ZOOMED)
        seat.key("equal", CTRL)
        self.width(seat, "private-zoom-twice", "private", PRIVATE_ZOOM)
        close(seat, private)
        wait_for(
            "private window did not close",
            lambda: (
                True
                if not any(w["id"] == private for w in browser_windows(seat))
                else None
            ),
        )
        focus(seat, normal)
        self.go(seat, "after-private")
        self.width(seat, "private-does-not-overwrite-normal", "after-private", ZOOMED)

    def check_restart(self, seat):
        self.width(seat, "restored-first-host", "after-private", ZOOMED)
        self.go(seat, "restart-other", other=True, new=True)
        self.width(seat, "different-host-after-restart", "restart-other", DEFAULT)
        self.go(seat, "new", new=True)
        self.width(seat, "new-tab-after-restart", "new", ZOOMED)


def close_browser(seat):
    seat.run("niri", "msg", "action", "close-window")
    seat.wait_for_app_exit()


def check(out, binary):
    out.mkdir(parents=True)
    fixtures = out / "fixtures"
    make_fixtures(fixtures)
    env = prepare_profile(out / "profile")
    with serve_fixtures(fixtures) as server:
        probe = ZoomCheck(server.server_port)
        with Seat([str(binary)], out / "before", scale=1, env=env) as seat:
            seat.wait_for_window("browser")
            probe.check_navigation(seat)
            probe.check_private(seat)
            close_browser(seat)
        with Seat([str(binary)], out / "restart", scale=1, env=env) as seat:
            seat.wait_for_window("browser")
            probe.check_restart(seat)
            close_browser(seat)
    assert not probe.failures, "Site zoom mismatches:\n" + "\n".join(probe.failures)
    print("PASS isolated-seat site zoom checks", flush=True)


def check_osso(out, binary):
    from osso_engine_check import engines

    out.mkdir(parents=True)
    fixtures = out / "fixtures"
    make_fixtures(fixtures)
    env = prepare_profile(out / "profile")
    with serve_fixtures(fixtures) as server, Seat(
        [str(binary)], out / "osso", scale=1, env=env
    ) as seat:
        seat.wait_for_window("browser")
        probe = ZoomCheck(server.server_port)
        probe.go(seat, "first")
        default = round(DEFAULT * TEXT_SCALE)
        zoomed = round(ZOOMED * TEXT_SCALE)
        probe.width(seat, "webkit-default", "first", default)
        seat.click(*tab_row(0), button="right")
        point = wait_for("Osso menu", lambda: seat.find_text(seat.screenshot("menu"), "Osso"))
        seat.click(*point)
        wait_for("Osso process", lambda: engines(seat) or None)
        probe.go(seat, "second")
        point = probe.width(seat, "osso-default", "second", default)
        seat.click(*point)
        seat.key("equal", CTRL)
        probe.width(seat, "osso-zoomed", "second", zoomed)
        probe.go(seat, "other", other=True)
        probe.width(seat, "osso-other-host", "other", default)
        probe.go(seat, "next")
        probe.width(seat, "osso-restored", "next", zoomed)
        close_browser(seat)
    assert not probe.failures, probe.failures


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("out", type=Path)
    parser.add_argument("--binary", type=Path, default=TARGET / "debug/browser")
    parser.add_argument("--osso", action="store_true", help="compare WebKit and Osso page zoom")
    args = parser.parse_args()
    run = check_osso if args.osso else check
    run(args.out.resolve(), args.binary.resolve())


if __name__ == "__main__":
    main()

"""Check manual reload after losing only the private seat's WebKit page process."""

import json
import os
import re
import select
import signal
import tempfile
import time
import unittest
from pathlib import Path

from layout import PAGE_MIDDLE
from links_check import navigate
from seat import Seat, TARGET, seat_processes, serve_fixtures


def stop_fixture_page(seat):
    def is_web_process(pid):
        try:
            return Path(f"/proc/{pid}/comm").read_bytes().rstrip() == b"WPEWebProcess"
        except FileNotFoundError:
            return False

    (pid,) = [pid for pid in seat_processes(seat.runtime) if is_web_process(pid)]
    fd = os.pidfd_open(pid)
    try:
        if pid not in seat_processes(seat.runtime) or not is_web_process(pid):
            raise AssertionError("fixture page process changed before termination")
        signal.pidfd_send_signal(fd, signal.SIGKILL)
        if not select.select([fd], [], [], 5)[0]:
            raise AssertionError("fixture page process did not exit")
    finally:
        os.close(fd)


def wait_for_page(seat, label, *, scroll=False):
    deadline = time.monotonic() + 8
    while True:
        if scroll:
            seat.move(*PAGE_MIDDLE)
            seat.scroll(2)
        text = seat.text(seat.screenshot(label))
        match = re.search(r"SCROLLY\s+(\d+)", text, re.I)
        if match and (not scroll or int(match[1]) > 0):
            return
        if time.monotonic() >= deadline:
            raise AssertionError(f"{label}: no matching scroll position; saw {text!r}")
        time.sleep(0.15)


@unittest.skipUnless((TARGET / "release/browser").is_file(), "release browser required")
class PageExitTest(unittest.TestCase):
    def test_session_keeps_page_after_process_exit(self):
        binary = (TARGET / "release/browser").resolve()
        with (
            tempfile.TemporaryDirectory(dir=TARGET) as directory,
            serve_fixtures() as server,
            Seat(
                [str(binary)],
                Path(directory),
                scale=1,
            ) as seat,
        ):
            seat.wait_for_window("browser")
            url = f"http://127.0.0.1:{server.server_port}/input.html"
            navigate(seat, url)
            wait_for_page(seat, "loaded")
            stop_fixture_page(seat)
            deadline = time.monotonic() + 8
            while "web process terminated:" not in (seat.out / "app.log").read_text(
                errors="replace"
            ):
                self.assertLess(
                    time.monotonic(), deadline, "browser did not report the page exit"
                )
                time.sleep(0.1)
            # A normal window close flushes the current session immediately.
            seat.run("niri", "msg", "action", "close-window")
            seat.wait_for_app_exit()
            session = json.loads((seat.out / "data/browser/session.json").read_bytes())
            (tab,) = session["windows"][0]["tabs"]
            self.assertEqual((tab["url"], tab["title"]), (url, "Input Probe"))
            self.assertTrue(tab["history"])

    def test_manual_reload_after_exit(self):
        binary = (TARGET / "release/browser").resolve()
        with (
            tempfile.TemporaryDirectory(dir=TARGET) as directory,
            serve_fixtures() as server,
            Seat([str(binary)], Path(directory), scale=1) as seat,
        ):
            seat.wait_for_window("browser")
            navigate(seat, f"http://127.0.0.1:{server.server_port}/input.html")
            wait_for_page(seat, "loaded")
            stop_fixture_page(seat)
            seat.key("r", ("ctrl",))
            wait_for_page(seat, "after-reload", scroll=True)

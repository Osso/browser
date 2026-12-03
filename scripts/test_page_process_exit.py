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
from ca_ui_check import wait_for_text
from links_check import navigate, wait_for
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
        ):
            profile = Path(directory)
            base = f"http://127.0.0.1:{server.server_port}"
            url = f"{base}/input.html"
            with Seat([str(binary)], profile, scale=1) as seat:
                seat.wait_for_window("browser")
                navigate(seat, f"{base}/history-cedar.html")
                wait_for_text(seat, "LANDING THREE")
                navigate(seat, url)
                wait_for_page(seat, "loaded")
                stop_fixture_page(seat)
                wait_for(profile, "web process terminated:")
                seat.run("niri", "msg", "action", "close-window")
                seat.wait_for_app_exit()
            session = json.loads((profile / "data/browser/session.json").read_bytes())
            (tab,) = session["windows"][0]["tabs"]
            self.assertEqual((tab["url"], tab["title"]), (url, "Input Probe"))
            self.assertTrue(tab["history"])
            with Seat([str(binary)], profile, scale=1) as seat:
                seat.wait_for_window("browser")
                wait_for_page(seat, "restored", scroll=True)
                seat.key("Left", ("alt",))
                wait_for_text(seat, "LANDING THREE")

    def test_navigation_to_untitled_document_replaces_previous_identity(self):
        binary = (TARGET / "release/browser").resolve()
        with tempfile.TemporaryDirectory(dir=TARGET) as directory:
            root = Path(directory)
            pages = root / "pages"
            pages.mkdir()
            (pages / "first.html").write_text(
                "<title>Original title</title><h1>FIRST DOCUMENT</h1>"
            )
            (pages / "next.html").write_text("<!doctype html><h1>NEXT DOCUMENT</h1>")
            profile = root / "profile"
            with (
                serve_fixtures(pages) as server,
                Seat([str(binary)], profile, scale=1) as seat,
            ):
                seat.wait_for_window("browser")
                base = f"http://127.0.0.1:{server.server_port}"
                navigate(seat, f"{base}/first.html")
                wait_for_text(seat, "FIRST DOCUMENT")
                navigate(seat, f"{base}/next.html")
                wait_for_text(seat, "NEXT DOCUMENT")
                seat.run("niri", "msg", "action", "close-window")
                seat.wait_for_app_exit()
            session = json.loads((profile / "data/browser/session.json").read_bytes())
            (tab,) = session["windows"][0]["tabs"]
            self.assertEqual((tab["url"], tab["title"]), (f"{base}/next.html", ""))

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

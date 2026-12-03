"""Check manual reload after losing only the private seat's WebKit page process."""

import json
import os
import re
import select
import signal
import tempfile
import time
import unittest
from collections import Counter
from http.server import BaseHTTPRequestHandler
from pathlib import Path
from threading import Lock, Thread

from PIL import Image

from layout import FIRST_TAB_ROW, PAGE_MIDDLE, PAGE_X, PAGE_Y, SECOND_TAB_ROW
from ca_ui_check import wait_for_text
from history_check import history_path, read_visit_titles
from links_check import navigate, wait_for
from seat import FixtureServer, Seat, TARGET, seat_processes, serve_fixtures
from sidebar_check import words


def is_web_process(pid):
    try:
        return Path(f"/proc/{pid}/comm").read_bytes().rstrip() == b"WPEWebProcess"
    except (FileNotFoundError, ProcessLookupError):
        return False


def web_processes(seat):
    return {pid for pid in seat_processes(seat.runtime) if is_web_process(pid)}


def stop_fixture_page(seat, pid=None):
    if pid is None:
        processes = web_processes(seat)
        if len(processes) != 1:
            raise AssertionError(f"expected one private web process; found {processes}")
        (pid,) = processes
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


DOCUMENTS = {
    "/victim.html": ("VICTIM DOCUMENT", (241, 0, 215)),
    "/survivor.html": ("SURVIVOR DOCUMENT", (0, 224, 117)),
}
QUIET_SECONDS = 5


class ExitFixtureHandler(BaseHTTPRequestHandler):
    def do_GET(self):
        if self.path not in DOCUMENTS:
            self.send_error(404)
            return
        heading, color = DOCUMENTS[self.path]
        receipt = self.server.record_load(self.path)
        body = f"""<!doctype html><title>{heading}</title>
<style>
body {{ margin: 0; height: 4000px; background: white; color: black; }}
main {{ position: fixed; top: 20px; left: 20px; font: bold 32px sans-serif; }}
aside {{ width: 180px; height: 100px; background: rgb{color}; }}
</style>
<main>{heading}<p>RECEIPT {receipt}</p><p id="scroll">SCROLL ZERO</p><aside></aside></main>
<script>
addEventListener('scroll', () => {{
    document.getElementById('scroll').textContent = scrollY > 0 ? 'SCROLL MOVED' : 'SCROLL ZERO';
}});
</script>""".encode()
        self.send_response(200)
        self.send_header("Content-Type", "text/html; charset=utf-8")
        self.send_header("Cache-Control", "no-store")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def log_message(self, *_):
        pass


class ExitFixtureServer(FixtureServer):
    def __init__(self):
        super().__init__(("127.0.0.1", 0), ExitFixtureHandler)
        self.loads = Counter()
        self.lock = Lock()
        Thread(target=self.serve_forever, daemon=True).start()

    def url(self, path):
        return f"http://127.0.0.1:{self.server_port}{path}"

    def record_load(self, path):
        with self.lock:
            self.loads[path] += 1
            return self.loads[path]

    def counts(self):
        with self.lock:
            return dict(self.loads)


def page_observation(seat, label):
    """Inspect only the content viewport, not the sidebar title or toolbar."""
    image = seat.screenshot(label)
    with Image.open(image) as source:
        bounds = (PAGE_X, PAGE_Y, source.width, source.height)
        viewport = source.crop(bounds).convert("RGB")
        colors = Counter(
            {
                rgb: count
                for count, rgb in viewport.getcolors(viewport.width * viewport.height)
            }
        )
    entries = words(
        image, (PAGE_X, PAGE_Y, bounds[2] - PAGE_X, bounds[3] - PAGE_Y), factor=2
    )
    text = " ".join(word.upper() for word, _, _ in entries)
    return text, entries, colors


def wait_for_document(seat, path, receipt, *, scroll=False):
    heading, color = DOCUMENTS[path]
    deadline = time.monotonic() + 12
    while True:
        if scroll:
            seat.move(*PAGE_MIDDLE)
            seat.scroll(2)
        position = "SCROLL MOVED" if scroll else "SCROLL ZERO"
        label = f"{heading.lower().replace(' ', '-')}-{receipt}-{position.lower().replace(' ', '-')}"
        text, _, colors = page_observation(seat, label)
        if (
            heading in text
            and f"RECEIPT {receipt}" in text
            and position in text
            and colors[color] >= 1000
            and "PAGE STOPPED" not in text
        ):
            return
        if time.monotonic() >= deadline:
            raise AssertionError(
                f"{heading}, receipt {receipt}, {position}: saw {text!r}; "
                f"marker pixels={colors[color]}"
            )
        time.sleep(0.2)


def stopped_page(seat, server, expected):
    """Require the replacement to remain visible without a new document request."""
    deadline = time.monotonic() + 12
    quiet_since = None
    while True:
        text, entries, colors = page_observation(seat, "stopped-page")
        loads = server.counts()
        if loads != expected:
            raise AssertionError(
                f"unexpected request before Reload: {loads}, expected {expected}"
            )
        buttons = [(x, y) for word, x, y in entries if word.lower() == "reload"]
        if (
            "PAGE STOPPED" in text
            and len(buttons) == 1
            and all(
                heading not in text and colors[color] == 0
                for heading, color in DOCUMENTS.values()
            )
        ):
            now = time.monotonic()
            if quiet_since is None:
                quiet_since = now
            if now - quiet_since >= QUIET_SECONDS:
                return buttons[0]
        else:
            quiet_since = None
        if time.monotonic() >= deadline:
            markers = {heading: colors[color] for heading, color in DOCUMENTS.values()}
            raise AssertionError(
                f"no stable stopped page with Reload: saw {text!r}; "
                f"marker pixels={markers}, Reload labels={buttons}"
            )
        time.sleep(0.2)


def seed_two_tabs(profile, server):
    config = profile / "config/browser"
    config.mkdir(parents=True)
    (config / "containers.toml").write_text(
        '[[container]]\nid = "work"\nname = "Work"\ncolor = "orange"\nicon = "briefcase"\n'
    )
    tabs = [
        {
            "id": index,
            "panel": "tabs",
            "title": DOCUMENTS[path][0],
            "url": server.url(path),
            "container": container,
        }
        for index, (path, container) in enumerate(
            [("/victim.html", None), ("/survivor.html", "work")], start=1
        )
    ]
    session = profile / "data/browser/session.json"
    session.parent.mkdir(parents=True)
    session.write_text(
        json.dumps(
            {
                "windows": [
                    {
                        "active_panel": "tabs",
                        "active_tab": 1,
                        "panels": [{"id": "tabs", "active_tab": 1}],
                        "tabs": tabs,
                    }
                ]
            }
        )
    )


@unittest.skipUnless((TARGET / "release/browser").is_file(), "release browser required")
class PageExitTest(unittest.TestCase):
    def test_stopped_page_reload_button(self):
        binary = (TARGET / "release/browser").resolve()
        path = "/victim.html"
        with (
            tempfile.TemporaryDirectory(dir=TARGET) as directory,
            ExitFixtureServer() as server,
            Seat(
                [str(binary)], Path(directory), scale=1, env={"RUST_LOG": "warn"}
            ) as seat,
        ):
            seat.wait_for_window("browser")
            url = server.url(path) + "#feed-position"
            navigate(seat, url)
            wait_for_document(seat, path, 1)
            self.assertEqual(server.counts(), {path: 1})
            deadline = time.monotonic() + 5
            while read_visit_titles(seat.out)[1].get(url) != DOCUMENTS[path][0]:
                self.assertLess(
                    time.monotonic(), deadline, "visit title was not recorded"
                )
                time.sleep(0.1)
            history = history_path(seat.out)
            before_exit = history.read_bytes()
            stop_fixture_page(seat)
            wait_for(seat.out, "web process terminated:")
            reload_button = stopped_page(seat, server, {path: 1})
            self.assertEqual(history.read_bytes(), before_exit)
            seat.key("l", ("ctrl",))
            seat.key("c", ("ctrl",))
            self.assertEqual(seat.run("wl-paste", "--no-newline"), url)
            seat.key("Escape")
            self.assertEqual(server.counts(), {path: 1})
            seat.click(*reload_button)
            wait_for_document(seat, path, 2)
            wait_for_document(seat, path, 2, scroll=True)
            self.assertEqual(server.counts(), {path: 2})

    def test_navigating_away_from_stopped_page_does_not_reload_it(self):
        victim, destination = "/victim.html", "/survivor.html"
        binary = (TARGET / "release/browser").resolve()
        with (
            tempfile.TemporaryDirectory(dir=TARGET) as directory,
            ExitFixtureServer() as server,
            Seat([str(binary)], Path(directory), scale=1) as seat,
        ):
            seat.wait_for_window("browser")
            navigate(seat, server.url(victim))
            wait_for_document(seat, victim, 1)
            stop_fixture_page(seat)
            stopped_page(seat, server, {victim: 1})
            navigate(seat, server.url(destination))
            wait_for_document(seat, destination, 1, scroll=True)
            self.assertEqual(server.counts(), {victim: 1, destination: 1})
            seat.run("niri", "msg", "action", "close-window")
            seat.wait_for_app_exit()
            session = json.loads((seat.out / "data/browser/session.json").read_bytes())
            (tab,) = session["windows"][0]["tabs"]
            self.assertEqual(tab["url"], server.url(destination))

    def test_stopped_page_is_local_to_its_tab(self):
        binary = (TARGET / "release/browser").resolve()
        victim = "/victim.html"
        survivor = "/survivor.html"
        with (
            tempfile.TemporaryDirectory(dir=TARGET) as directory,
            ExitFixtureServer() as server,
        ):
            profile = Path(directory)
            seed_two_tabs(profile, server)
            with Seat(
                [str(binary)], profile, scale=1, env={"RUST_LOG": "warn"}
            ) as seat:
                seat.wait_for_window("browser")
                wait_for_document(seat, victim, 1)
                initial = web_processes(seat)
                if len(initial) != 1:
                    self.skipTest(f"cannot identify the victim process: {initial}")
                (pid,) = initial
                seat.click(*SECOND_TAB_ROW)
                seat.move(*PAGE_MIDDLE)
                wait_for_document(seat, survivor, 1)
                expected = {victim: 1, survivor: 1}
                self.assertEqual(server.counts(), expected)
                processes = web_processes(seat)
                if pid not in processes or len(processes) != 2:
                    self.skipTest(
                        f"cannot isolate two web processes: {initial} -> {processes}"
                    )
                stop_fixture_page(seat, pid)
                wait_for(seat.out, "web process terminated:")
                # Do not reselect the foreground tab: it must stay usable without intervention.
                wait_for_document(seat, survivor, 1, scroll=True)
                self.assertEqual(server.counts(), expected)
                seat.click(*FIRST_TAB_ROW)
                seat.move(*PAGE_MIDDLE)
                stopped_page(seat, server, expected)
                seat.click(*SECOND_TAB_ROW)
                seat.move(*PAGE_MIDDLE)
                wait_for_document(seat, survivor, 1, scroll=True)
                self.assertEqual(server.counts(), expected)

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

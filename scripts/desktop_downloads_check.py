"""Check downloads from ordinary desktop tabs on a private Wayland seat.

Run: python3 -B scripts/desktop_downloads_check.py OUT --binary PATH [--case NAME]
Each case uses a fresh profile, a private download directory and a local server.
"""

import argparse
import http.server
import subprocess
import threading
import time
from pathlib import Path

from layout import PAGE_X, ROOT, SCREEN_HEIGHT, SCREEN_WIDTH, page_point
from links_check import navigate
from seat import FixtureServer, Seat
from session_store import database_path, read_session
from sidebar_check import words

BODY = b"synthetic download " * 1000
SLOW_SECONDS = 4
LINK = page_point(100, 60)
SIDEBAR = (0, 0, PAGE_X, SCREEN_HEIGHT)
PAGE_AREA = (PAGE_X, 0, SCREEN_WIDTH - PAGE_X, SCREEN_HEIGHT)
WINDOW = (0, 0, SCREEN_WIDTH, SCREEN_HEIGHT)
PAGE = """<!doctype html><title>Start page</title><style>body{margin:0}
a{display:block;width:600px;height:200px;font-size:40px}</style>%s"""
WRITTEN = """<a href="#" onclick="const w=window.open('');w.document.write('<title>Written</title>'
+'<p>Written page');w.location='/attached.pdf';return false">write</a>"""


class Handler(http.server.BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"

    def log_message(self, *_):
        pass

    def answer(self, body, kind, *, length=None, attachment=None, delay=0):
        self.send_response(200)
        self.send_header("Content-Type", kind)
        self.send_header("Content-Length", str(length or len(body)))
        self.send_header("Connection", "close")
        if attachment:
            self.send_header(
                "Content-Disposition", f'attachment; filename="{attachment}"'
            )
        self.end_headers()
        half = len(body) // 2
        self.wfile.write(body[:half])
        self.wfile.flush()
        time.sleep(delay)
        self.wfile.write(body[half:])
        self.close_connection = True

    def do_GET(self):
        match self.path:
            case "/attached.pdf":
                self.answer(
                    BODY, "application/pdf", attachment="built.pdf", delay=SLOW_SECONDS
                )
            case "/plain.zip":
                self.answer(BODY, "application/zip")
            case "/cut.bin":
                self.answer(
                    BODY, "application/octet-stream", length=9_000_000, attachment="cut.bin"
                )
            case "/start":
                self.answer((PAGE % "Start").encode(), "text/html")
            case "/written":
                self.answer((PAGE % WRITTEN).encode(), "text/html")
            case path if path.startswith("/blank"):
                target = path.partition("?")[2]
                link = f'<a target="_blank" href="/{target}">open</a>'
                self.answer((PAGE % link).encode(), "text/html")
            case _:
                self.send_error(404)


def wait_for(predicate, description, timeout=12):
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        if result := predicate():
            return result
        time.sleep(0.2)
    raise AssertionError(f"timed out: {description}")


class Probe:
    def __init__(self, seat, out, origin, binary):
        self.seat, self.origin, self.binary = seat, origin, binary
        self.saved = out / "home/Downloads"
        self.session = out / "data/browser/session.json"
        self.shots = 0

    def urls(self):
        if not database_path(self.session).exists():
            return []
        windows = read_session(self.session)["windows"]
        return [tab["url"] for window in windows for tab in window["tabs"]]

    def open(self, path):
        navigate(self.seat, self.origin + path)
        self.wait_urls([path], f"{path} is open")
        self.wait_text(SIDEBAR, "Start page")
        time.sleep(0.5)  # the first frame follows the title

    def wait_urls(self, paths, description):
        expected = [self.origin + path for path in paths]
        try:
            wait_for(lambda: self.urls() == expected, description)
        except AssertionError as error:
            raise AssertionError(f"{error}; tabs={self.urls()}") from None

    def notice(self, *expected, area=None):
        self.wait_text(area or SIDEBAR, *expected)

    def wait_text(self, area, *expected):
        def shown():
            self.shots += 1
            image = self.seat.screenshot(f"notice-{self.shots}")
            text = "".join(word for word, *_ in words(image, area, factor=3, psm=11))
            return all(item.replace(" ", "") in text for item in expected)

        wait_for(shown, f"text {expected}")

    def files(self):
        return {p.name: p.stat().st_size for p in self.saved.glob("*")}

    def wait_saved(self, name):
        wait_for(lambda: self.files() == {name: len(BODY)}, f"{name} is saved")


def blank_target(probe):
    probe.open("/blank?attached.pdf")
    probe.seat.click(*LINK)
    probe.notice("Downloading", "built.pdf")
    probe.wait_urls(["/blank?attached.pdf"], "the blank tab closed")
    probe.notice("Download finished", "built.pdf")
    probe.wait_saved("built.pdf")


def desktop_link(probe):
    probe.open("/start")
    command = [probe.binary, probe.origin + "/attached.pdf"]
    subprocess.run(command, env=probe.seat.env, timeout=10, check=True)
    probe.notice("Downloading", "built.pdf")
    probe.wait_urls(["/start"], "the blank tab closed")
    probe.notice("Download finished", "built.pdf")
    probe.wait_saved("built.pdf")


def displayed_page(probe):
    probe.open("/start")
    navigate(probe.seat, probe.origin + "/plain.zip")
    probe.notice("Download finished", "plain.zip")
    probe.wait_saved("plain.zip")
    probe.wait_urls(["/start"], "the page and its address stay")


def failure(probe):
    probe.open("/blank?cut.bin")
    probe.seat.click(*LINK)
    probe.notice("Download failed", "cut.bin")
    probe.wait_urls(["/blank?cut.bin"], "the blank tab closed")
    time.sleep(7)
    probe.notice("Download failed", "cut.bin")
    assert probe.files() == {}, probe.files()


def hidden_sidebar(probe):
    probe.open("/blank?attached.pdf")
    probe.seat.key("e", ("ctrl",))
    time.sleep(0.5)
    probe.seat.click(200, LINK[1])
    probe.notice("Downloading", "built.pdf", area=WINDOW)
    probe.notice("Download finished", "built.pdf", area=WINDOW)
    probe.wait_saved("built.pdf")


def written_popup(probe):
    probe.open("/written")
    probe.seat.click(*LINK)
    probe.notice("Download finished", "built.pdf")
    probe.wait_text(PAGE_AREA, "Written page")
    assert len(probe.urls()) == 2, probe.urls()


CASES = {
    "desktop-link": desktop_link,
    "blank-target": blank_target,
    "displayed-page": displayed_page,
    "failure": failure,
    "hidden-sidebar": hidden_sidebar,
    "written-popup": written_popup,
}


def run_case(binary, out, origin, check):
    home = out / "home"
    (home / "Downloads").mkdir(parents=True)
    (out / "config").mkdir()
    (out / "config/user-dirs.dirs").write_text('XDG_DOWNLOAD_DIR="$HOME/Downloads"\n')
    with Seat([binary], out, scale=1, env={"HOME": str(home)}) as seat:
        seat.wait_for_window("browser")
        try:
            check(Probe(seat, out, origin, binary))
        finally:
            seat.screenshot("final")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("out", type=Path)
    parser.add_argument("--binary", type=Path, default=ROOT / "target/release/browser")
    parser.add_argument("--case", choices=CASES)
    args = parser.parse_args()
    out = args.out.resolve()
    failed = False
    with FixtureServer(("127.0.0.1", 0), Handler) as server:
        threading.Thread(target=server.serve_forever, daemon=True).start()
        origin = f"http://127.0.0.1:{server.server_port}"
        for name, check in CASES.items():
            if args.case in (None, name):
                try:
                    run_case(str(args.binary.resolve()), out / name, origin, check)
                    print(f"PASS {name}", flush=True)
                except (AssertionError, RuntimeError) as error:
                    failed = True
                    print(f"FAIL {name}: {error}", flush=True)
    return int(failed)


if __name__ == "__main__":
    raise SystemExit(main())

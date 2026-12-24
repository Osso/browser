"""Check printing on a private Wayland seat with a fake print portal; nothing reaches a printer.

Run: python3 -B scripts/print_check.py OUT --binary PATH --engine HALCYON [--case NAME]
HALCYON is an engine built with print.patch. It is mounted over the installed engine for the
browser under test only, because the library has fixed process paths.
"""

import argparse
import http.server
import json
import re
import subprocess
import sys
import threading
import time
from pathlib import Path

from desktop_downloads_check import SIDEBAR, TOP, wait_for
from layout import ROOT, page_point
from links_check import navigate
from seat import FixtureServer, Seat
from sidebar_check import words

INSTALLED_ENGINE = Path("/home/osso/.local/libexec/browser/halcyon")
BUTTON = page_point(100, 60)
LINES = 150
PAGE = """<!doctype html><title>Print fixture</title><style>
body{margin:0;font:16px sans-serif} button{display:block;width:400px;height:200px;font-size:40px}
.paper{display:none} @media print{button{display:none} .paper{display:block}} %s</style>
<button onclick="%s">button</button><p class="paper">Only on paper</p>
<img src="/photo.jpg" width="96" height="96">%s"""
TEXT = "".join(f"<p>Line {number:03} ends</p>" for number in range(LINES))
PAGES = {
    "/text": PAGE % ("", "print()", TEXT),
    "/margins": PAGE % ("@page{margin:2in}", "", TEXT),
    "/later": PAGE % ("", "setTimeout(print, 4000)", TEXT),
    "/frame": PAGE % ("", "frames[0].print()", "<iframe srcdoc='Inner'></iframe>"),
}
PORTAL = "org.freedesktop.portal.Desktop"
PORTAL_PATH = "/org/freedesktop/portal/desktop"
PORTAL_XML = """<node><interface name="org.freedesktop.portal.Print">
<method name="PreparePrint"><arg type="s" direction="in"/><arg type="s" direction="in"/>
<arg type="a{sv}" direction="in"/><arg type="a{sv}" direction="in"/>
<arg type="a{sv}" direction="in"/><arg type="o" direction="out"/></method>
<method name="Print"><arg type="s" direction="in"/><arg type="s" direction="in"/>
<arg type="h" direction="in"/><arg type="a{sv}" direction="in"/>
<arg type="o" direction="out"/></method></interface></node>"""
TOKEN = 4711
LETTER = {"Width": 215.9, "Height": 279.4, "Orientation": "portrait"}
A4_LANDSCAPE = {"Width": 210.0, "Height": 297.0, "Orientation": "landscape"}


def serve_portal(out, answers):
    """`answers`: seconds before the dialog closes, both response codes and the paper."""
    import os

    from gi.repository import Gio, GLib

    bus = Gio.bus_get_sync(Gio.BusType.SESSION, None)

    def respond(sender, handle, code, results):
        body = GLib.Variant("(ua{sv})", (code, results))
        bus.emit_signal(sender, handle, "org.freedesktop.portal.Request", "Response", body)
        return False

    def called(_bus, sender, _path, _interface, method, parameters, invocation):
        arguments = parameters.unpack()
        options = arguments[-1]
        if method == "Print":
            files = invocation.get_message().get_unix_fd_list()
            with os.fdopen(files.get(arguments[2]), "rb") as document:
                (out / "printed.pdf").write_bytes(document.read())
        with (out / "calls.jsonl").open("a") as log:
            call = {"method": method, "title": arguments[1], "token": options.get("token")}
            print(json.dumps(call), file=log)
        name = sender[1:].replace(".", "_")
        handle = f"{PORTAL_PATH}/request/{name}/{options['handle_token']}"
        invocation.return_value(GLib.Variant("(o)", (handle,)))
        if method == "Print":
            respond(sender, handle, answers["print"], {})
            return
        setup = {
            key: GLib.Variant("s" if isinstance(value, str) else "d", value)
            for key, value in answers["paper"].items()
        }
        setup |= {f"Margin{side}": GLib.Variant("d", 5) for side in ("Top", "Right", "Bottom", "Left")}
        results = {"page-setup": GLib.Variant("a{sv}", setup), "token": GLib.Variant("u", TOKEN)}
        GLib.timeout_add(
            int(answers["seconds"] * 1000), respond, sender, handle, answers["dialog"], results
        )

    interface = Gio.DBusNodeInfo.new_for_xml(PORTAL_XML).interfaces[0]
    bus.register_object(PORTAL_PATH, interface, called, None, None)
    Gio.bus_own_name_on_connection(bus, PORTAL, Gio.BusNameOwnerFlags.NONE, None, None)
    GLib.MainLoop().run()


class Handler(http.server.BaseHTTPRequestHandler):
    photo = b""

    def log_message(self, *_):
        pass

    def do_GET(self):
        is_photo = self.path == "/photo.jpg"
        body = self.photo if is_photo else PAGES.get(self.path, "").encode()
        self.send_response(200 if body else 404)
        self.send_header("Content-Type", "image/jpeg" if is_photo else "text/html")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)


class Probe:
    def __init__(self, seat, out, origin):
        self.seat, self.out, self.origin = seat, out, origin
        self.shots = 0

    def open(self, path):
        navigate(self.seat, self.origin + path)
        self.wait_text(SIDEBAR, "Print fixture")
        time.sleep(1)  # the first frame follows the title

    def text(self, area):
        self.shots += 1
        image = self.seat.screenshot(f"shot-{self.shots}")
        return "".join(word for word, *_ in words(image, area, factor=3, psm=11))

    def wait_text(self, area, *expected):
        wanted = [item.replace(" ", "") for item in expected]
        wait_for(lambda: all(item in self.text(area) for item in wanted), f"text {expected}")

    def print_with_key(self):
        self.seat.key("p", ("ctrl",))

    def calls(self):
        log = self.out / "calls.jsonl"
        return [json.loads(line) for line in log.read_text().splitlines()] if log.exists() else []

    def methods(self):
        return [call["method"] for call in self.calls()]

    def wait_printed(self):
        wait_for(lambda: self.methods() == ["PreparePrint", "Print"], "the page is printed")
        assert [call["title"] for call in self.calls()] == ["Print fixture"] * 2, self.calls()
        assert self.calls()[1]["token"] == TOKEN, self.calls()

    def stays_quiet(self, methods, seconds=5):
        time.sleep(seconds)
        assert self.methods() == methods, self.calls()
        assert "failed" not in self.text(SIDEBAR)

    def document(self, width, height):
        """The text of each page of the printed document."""
        path = str(self.out / "printed.pdf")
        info = output("pdfinfo", path)
        size = re.search(r"Page size: +([\d.]+) x ([\d.]+)", info).groups()
        assert [round(float(side)) for side in size] == [width, height], info
        pages = output("pdftotext", "-layout", path, "-").split("\f")[:-1]
        assert len(pages) == int(re.search(r"Pages: +(\d+)", info)[1]), info
        return pages

    def check_document(self, width, height):
        pages = self.document(width, height)
        numbers = [int(n) for n in re.findall(r"Line (\d+) ends", "".join(pages))]
        assert numbers == list(range(LINES)), numbers
        assert len(pages) > 2 and all("Line" in page for page in pages), pages
        assert "Only on paper" in pages[0] and "button" not in pages[0], pages[0]
        images = output("pdfimages", "-list", str(self.out / "printed.pdf"))
        assert re.search(r"image +96 +96 ", images), images
        return pages


def output(*command):
    return subprocess.run(command, capture_output=True, text=True, check=True).stdout


def first_text_position(pdf):
    boxes = output("pdftotext", "-bbox", "-l", "1", str(pdf), "-")
    word = re.search(r'xMin="([\d.]+)" yMin="([\d.]+)"[^>]*>Only', boxes)
    return [float(side) for side in word.groups()]


def page_focus(probe):
    probe.open("/text")
    probe.seat.click(BUTTON[0] + 500, BUTTON[1])  # beside the button
    probe.print_with_key()
    probe.wait_printed()
    probe.check_document(612, 792)
    left, _ = first_text_position(probe.out / "printed.pdf")
    assert 27 < left < 30, left
    probe.stays_quiet(["PreparePrint", "Print"], 1)


def landscape(probe):
    probe.open("/text")
    probe.print_with_key()
    probe.wait_printed()
    probe.check_document(842, 595)


def page_margins(probe):
    probe.open("/margins")
    probe.print_with_key()
    probe.wait_printed()
    probe.check_document(612, 792)
    left, top = first_text_position(probe.out / "printed.pdf")
    assert 143 < left < 146 and top > 143, (left, top)


def private_window(probe):
    probe.seat.key("p", ("ctrl", "shift"))
    wait_for(lambda: len(probe.seat.window_ids("browser")) == 2, "the private window is open")
    time.sleep(2)
    probe.open("/text")
    probe.print_with_key()
    probe.wait_printed()
    probe.check_document(612, 792)


def page_script(probe):
    probe.open("/text")
    probe.seat.click(*BUTTON)
    probe.wait_printed()
    probe.check_document(612, 792)


def background_script(probe):
    probe.open("/later")
    probe.seat.click(*BUTTON)
    probe.seat.key("t", ("ctrl",))
    probe.stays_quiet([], 7)


def frame_script(probe):
    probe.open("/frame")
    probe.seat.click(*BUTTON)
    probe.stays_quiet([])


def one_dialog(probe):
    probe.open("/text")
    probe.print_with_key()
    wait_for(lambda: probe.methods() == ["PreparePrint"], "the dialog is open")
    probe.print_with_key()
    probe.stays_quiet(["PreparePrint"], 1)
    probe.wait_printed()
    probe.stays_quiet(["PreparePrint", "Print"], 2)


def cancel(probe):
    probe.open("/text")
    probe.print_with_key()
    wait_for(lambda: probe.methods() == ["PreparePrint"], "the dialog is open")
    probe.stays_quiet(["PreparePrint"])


def refused(probe):
    probe.open("/text")
    probe.print_with_key()
    probe.wait_text(SIDEBAR, "Printing failed", "did not accept")
    time.sleep(7)
    probe.wait_text(SIDEBAR, "Printing failed")


def hidden_sidebar(probe):
    probe.open("/text")
    probe.seat.key("e", ("ctrl",))
    time.sleep(0.5)
    probe.print_with_key()
    probe.wait_text(TOP, "Printing failed", "did not accept")


ACCEPT = {"seconds": 0.2, "dialog": 0, "print": 0, "paper": LETTER}
CASES = {
    "page-focus": (page_focus, {}),
    "landscape": (landscape, {"paper": A4_LANDSCAPE}),
    "page-margins": (page_margins, {}),
    "private-window": (private_window, {}),
    "page-script": (page_script, {}),
    "background-script": (background_script, {}),
    "frame-script": (frame_script, {}),
    "one-dialog": (one_dialog, {"seconds": 6}),
    "cancel": (cancel, {"dialog": 1}),
    "refused": (refused, {"print": 2}),
    "hidden-sidebar": (hidden_sidebar, {"print": 2}),
}


def browser_command(binary, engine, out, answers):
    """Starts the portal on the seat's bus, then the browser with the engine under test."""
    script = 'python3 -B "$1" "$2" --portal "$3" & shift 3; exec "$@"'
    portal = [__file__, str(out), json.dumps(answers)]
    mount = ["bwrap", "--dev-bind", "/", "/", "--bind", str(engine), str(INSTALLED_ENGINE)]
    return ["sh", "-c", script, "sh", *portal, *mount, binary]


def run_case(binary, engine, out, origin, check, answers):
    home = out / "home"
    home.mkdir(parents=True)
    env = {"HOME": str(home), "LD_LIBRARY_PATH": str(INSTALLED_ENGINE / "lib")}
    command = browser_command(binary, engine, out, ACCEPT | answers)
    with Seat(command, out, scale=1, env=env) as seat:
        seat.wait_for_window("browser")
        try:
            check(Probe(seat, out, origin))
        finally:
            seat.screenshot("final")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("out", type=Path)
    parser.add_argument("--binary", type=Path, default=ROOT / "target/debug/browser")
    parser.add_argument("--engine", type=Path, default=INSTALLED_ENGINE)
    parser.add_argument("--case", choices=CASES)
    parser.add_argument("--portal", type=json.loads, help=argparse.SUPPRESS)
    args = parser.parse_args()
    out = args.out.resolve()
    if args.portal:
        serve_portal(out, args.portal)
    photo = ["magick", "-size", "96x96", "gradient:red-blue", "jpeg:-"]
    Handler.photo = subprocess.run(photo, capture_output=True, check=True).stdout
    failed = False
    with FixtureServer(("127.0.0.1", 0), Handler) as server:
        threading.Thread(target=server.serve_forever, daemon=True).start()
        origin = f"http://127.0.0.1:{server.server_port}"
        for name, (check, answers) in CASES.items():
            if args.case in (None, name):
                try:
                    binary, engine = str(args.binary.resolve()), args.engine.resolve()
                    run_case(binary, engine, out / name, origin, check, answers)
                    print(f"PASS {name}", flush=True)
                except (AssertionError, RuntimeError) as error:
                    failed = True
                    print(f"FAIL {name}: {error}", flush=True)
    return int(failed)


if __name__ == "__main__":
    sys.exit(main())
